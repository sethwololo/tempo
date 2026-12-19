//! NVIDIA NVAPI CPU-Visible VRAM (CVV) heaps for cards without D3D12 GPU upload heaps.
//!
//! `D3D12_FEATURE_DATA_D3D12_OPTIONS16::GPUUploadHeapSupported` requires WDDM 3.2 (Windows 11 24H2)
//! on Ampere+ (RTX 30/40/50) and is always reported as `false` on Turing (RTX 20), even when the
//! PCIe BAR1 / Resizable BAR aperture exceeds 256 MiB. NVAPI CVV (`NvAPI_D3D12_CreateHeap2` with
//! `NV_D3D12_HEAP_FLAG_CPUVISIBLE_VIDMEM = 1`, available since driver R465) provides an
//! independent CPU-visible VRAM path for those NVIDIA configurations.
//!
//! Opt-in via the F10 menu (`nvapi_cvv = on` in `settings.ini`, takes effect on next start) or
//! `TEMPO_CVV=1` (off by default; when off, `nvapi64.dll` is not loaded for it).
//!
//! And NVIDIA's ray-tracing entry points for structures whose triangles shaders read
//! ([`structures_read`], `crate::rt`'s positions): the builds that allow it, and the slot its
//! shader extensions are given while a pipeline is made. Their IDs, structures and values
//! are those of NVIDIA's public NVAPI headers (github.com/NVIDIA/nvapi, MIT:
//! `nvapi_interface.h`, `nvapi.h`, `nvShaderExtnEnums.h`).

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC, D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE,
    D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT, D3D12_ELEMENTS_LAYOUT_ARRAY, D3D12_HEAP_DESC,
    D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_CUSTOM,
    D3D12_MEMORY_POOL_L0, D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC,
    D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO,
    D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL, D3D12_RAYTRACING_GEOMETRY_DESC,
    D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC, D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
    ID3D12Device, ID3D12Device5, ID3D12GraphicsCommandList4, ID3D12Heap,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{GUID, Interface, PCSTR, w};

/// Function IDs from NVIDIA's `nvapi_interface.h`.
const ID_INITIALIZE: u32 = 0x0150_E828;
const ID_QUERY_CPU_VISIBLE_VIDMEM: u32 = 0x2632_2BC3;
const ID_CREATE_HEAP2: u32 = 0x924B_E9D6;

/// `NV_D3D12_HEAP_FLAG_CPUVISIBLE_VIDMEM` from `nvapi.h`.
const NV_D3D12_HEAP_FLAG_CPUVISIBLE_VIDMEM: u32 = 1;

/// Stock non-ReBAR RTX 20/30 cards report 200-256 MiB of CVV; only treat CVV as a
/// Resizable-BAR-class mapped VRAM pool when the aperture exceeds 256 MiB.
pub(crate) const MIN_EXPANDED_BAR_BYTES: u64 = 256 << 20;

/// Whether CVV was requested via `settings.ini` / F10 (`nvapi_cvv = on`) at boot.
static ASKED: AtomicBool = AtomicBool::new(false);

/// Live status line for the F10 settings menu.
static STATUS: Mutex<Option<String>> = Mutex::new(None);

/// Sets whether NVAPI CVV is requested for this run (called by `tempo-hle::settings::load`
/// before D3D12 device initialization). Off by default.
pub fn ask(on: bool) {
    ASKED.store(on, Ordering::Relaxed);
}

/// Records the probed mapped-card-memory backend status for the F10 menu.
pub(crate) fn note_status(text: impl Into<String>) {
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = Some(text.into());
}

/// Current CVV status line shown in the F10 menu.
pub fn status() -> String {
    if let Some(s) = STATUS.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return s.clone();
    }
    if cvv_asked() {
        "enabled (awaiting GPU probe)".to_owned()
    } else {
        "off (default)".to_owned()
    }
}

/// `NV_HEAP_PARAMS_V1` from `nvapi.h`.
#[repr(C)]
struct NvHeapParams {
    version: u32,
    nv_heap_flags: u32,
}

/// `MAKE_NVAPI_VERSION(NV_HEAP_PARAMS_V1, 1)`.
const NV_HEAP_PARAMS_VER1: u32 = (size_of::<NvHeapParams>() as u32) | (1 << 16);

const _: () = assert!(size_of::<NvHeapParams>() == 8);
const _: () = assert!(NV_HEAP_PARAMS_VER1 == 0x0001_0008);

type QueryInterfaceFn = unsafe extern "C" fn(u32) -> *mut c_void;
type InitializeFn = unsafe extern "C" fn() -> i32;
type QueryCvvFn = unsafe extern "C" fn(*mut c_void, *mut u64, *mut u64) -> i32;
type CreateHeap2Fn = unsafe extern "C" fn(
    *mut c_void,
    *const D3D12_HEAP_DESC,
    *const NvHeapParams,
    *const GUID,
    *mut *mut c_void,
) -> i32;

struct NvApi {
    query_cvv: QueryCvvFn,
    create_heap2: CreateHeap2Fn,
}

fn parse_env_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

fn cvv_asked() -> bool {
    if let Ok(v) = std::env::var("TEMPO_CVV")
        && let Some(parsed) = parse_env_bool(&v)
    {
        return parsed;
    }
    ASKED.load(Ordering::Relaxed)
}

/// Dynamically load `nvapi64.dll` from `System32` and initialise NVAPI once: the function that
/// gives an entry point by its ID. The module handle is intentionally kept loaded for the
/// lifetime of the process.
fn interface() -> Option<QueryInterfaceFn> {
    static QI: OnceLock<Option<QueryInterfaceFn>> = OnceLock::new();
    *QI.get_or_init(|| {
        // SAFETY: `LoadLibraryExW` with `LOAD_LIBRARY_SEARCH_SYSTEM32` and a NUL-terminated static
        // wide literal; `GetProcAddress` with a NUL-terminated ASCII literal. Function pointers are
        // checked for null before transmuting to the exact signatures published in `nvapi.h`.
        unsafe {
            let dll = LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let qi_raw = GetProcAddress(
                dll,
                PCSTR::from_raw(c"nvapi_QueryInterface".as_ptr().cast()),
            )?;
            let qi = std::mem::transmute::<unsafe extern "system" fn() -> isize, QueryInterfaceFn>(
                qi_raw,
            );
            let init_raw = qi(ID_INITIALIZE);
            if init_raw.is_null() {
                tracing::warn!("nvapi64.dll has no NvAPI_Initialize");
                return None;
            }
            let init = std::mem::transmute::<*mut c_void, InitializeFn>(init_raw);
            let init_status = init();
            if init_status != 0 {
                tracing::warn!(status = init_status, "NvAPI_Initialize failed");
                return None;
            }
            Some(qi)
        }
    })
}

/// The CVV entry points.
fn api() -> Option<&'static NvApi> {
    static API: OnceLock<Option<NvApi>> = OnceLock::new();
    API.get_or_init(|| {
        let qi = interface()?;
        // SAFETY: the IDs name the signatures published in `nvapi.h`; null is checked.
        unsafe {
            let query_raw = qi(ID_QUERY_CPU_VISIBLE_VIDMEM);
            let heap2_raw = qi(ID_CREATE_HEAP2);
            if query_raw.is_null() || heap2_raw.is_null() {
                tracing::warn!("nvapi64.dll is missing required CVV entry points");
                return None;
            }
            Some(NvApi {
                query_cvv: std::mem::transmute::<*mut c_void, QueryCvvFn>(query_raw),
                create_heap2: std::mem::transmute::<*mut c_void, CreateHeap2Fn>(heap2_raw),
            })
        }
    })
    .as_ref()
}

/// Align a requested byte size up to D3D12's 64 KiB placement alignment (at least one alignment unit).
fn heap_size_bytes(size: u64) -> Option<u64> {
    let align = u64::from(D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT);
    size.max(1).checked_next_multiple_of(align)
}

/// Whether a reported CVV total represents an expanded BAR1 aperture (> 256 MiB).
pub(crate) fn has_expanded_bar(total: u64) -> bool {
    total > MIN_EXPANDED_BAR_BYTES
}

/// Total bytes of NVAPI CPU-visible video memory reported for `device`, cached once per process.
/// Opt-in via F10 (`nvapi_cvv = on`) or `TEMPO_CVV=1`.
pub(crate) fn cpu_visible_vidmem(device: &ID3D12Device) -> Option<u64> {
    static TOTAL: OnceLock<Option<u64>> = OnceLock::new();
    *TOTAL.get_or_init(|| {
        if !cvv_asked() {
            return None;
        }
        let api = api()?;
        let mut total = 0u64;
        let mut free = 0u64;
        // SAFETY: `device.as_raw()` is a live `ID3D12Device` pointer and `total`/`free` are valid
        // writable out-parameters matching `NvAPI_D3D12_QueryCpuVisibleVidmem`.
        let status = unsafe { (api.query_cvv)(device.as_raw(), &raw mut total, &raw mut free) };
        if status != 0 || total == 0 {
            tracing::warn!(
                status,
                total,
                "NvAPI_D3D12_QueryCpuVisibleVidmem unavailable"
            );
            return None;
        }
        tracing::info!(
            total_mib = total >> 20,
            free_mib = free >> 20,
            "NVAPI CPU-visible vidmem"
        );
        Some(total)
    })
}

/// Create a CPU-visible VRAM heap via `NvAPI_D3D12_CreateHeap2` (`CUSTOM` + `WRITE_COMBINE` + `L0`,
/// which honours `NV_D3D12_HEAP_FLAG_CPUVISIBLE_VIDMEM` while permitting UAV + `COMMON`).
pub(crate) fn create_cpu_visible_heap(
    device: &ID3D12Device,
    size: u64,
) -> windows::core::Result<ID3D12Heap> {
    let api = api().ok_or_else(|| windows::core::Error::from(E_FAIL))?;
    let bytes = heap_size_bytes(size).ok_or_else(|| windows::core::Error::from(E_INVALIDARG))?;
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: bytes,
        Properties: D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        },
        Alignment: u64::from(D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT),
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let params = NvHeapParams {
        version: NV_HEAP_PARAMS_VER1,
        nv_heap_flags: NV_D3D12_HEAP_FLAG_CPUVISIBLE_VIDMEM,
    };
    let iid = ID3D12Heap::IID;
    let mut raw: *mut c_void = std::ptr::null_mut();
    // SAFETY: `device.as_raw()` is a live `ID3D12Device`; `desc`, `params` and `iid` point to valid
    // structures for the duration of the call. On success (`status == 0` and non-null `raw`), NVAPI
    // returns an owning COM reference to `ID3D12Heap`, which `from_raw` adopts.
    let status = unsafe {
        (api.create_heap2)(
            device.as_raw(),
            &raw const desc,
            &raw const params,
            &raw const iid,
            &raw mut raw,
        )
    };
    if status != 0 || raw.is_null() {
        tracing::warn!(status, bytes, "NvAPI_D3D12_CreateHeap2 failed");
        return Err(windows::core::Error::from(E_FAIL));
    }
    // SAFETY: `raw` is a non-null owning `ID3D12Heap` COM pointer returned by `CreateHeap2`.
    Ok(unsafe { ID3D12Heap::from_raw(raw) })
}

/// IDs of the ray-tracing and shader-extension entry points, from NVIDIA's public
/// `nvapi_interface.h`.
const ID_SET_EXTENSION_SLOT_LOCAL_THREAD: u32 = 0x43D8_67C0;
const ID_IS_EXTENSION_OPCODE_SUPPORTED: u32 = 0x3DFA_CEC8;
const ID_GET_RTAS_PREBUILD_INFO_EX: u32 = 0x8D02_5B77;
const ID_BUILD_RTAS_EX: u32 = 0xE24E_AD45;

/// `NV_EXTN_OP_RT_COMMITTED_TRIANGLE_OBJECT_POSITIONS` from the public `nvShaderExtnEnums.h`:
/// the shader extension that gives the positions of the triangle a ray query committed.
const OP_COMMITTED_TRIANGLE_POSITIONS: u32 = 98;

/// `NVAPI_D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_ALLOW_DATA_ACCESS_EX` from the
/// public `nvapi.h`: the structure lets shader extensions read its triangles.
const BUILD_FLAG_ALLOW_DATA_ACCESS_EX: u32 = 1 << 9;

/// `NVAPI_D3D12_RAYTRACING_GEOMETRY_DESC_EX` (`nvapi.h`) as far as triangles need it: the
/// type, the flags and D3D12's triangles description; the stride the inputs carry tells the
/// driver the size of the whole.
#[repr(C)]
#[derive(Clone, Copy)]
struct GeometryEx {
    kind: u32,
    flags: u32,
    data: GeometryExData,
}

#[repr(C)]
#[derive(Clone, Copy)]
union GeometryExData {
    triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC,
    raw: [u8; 240],
}

/// `NVAPI_D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_EX` (`nvapi.h`).
#[repr(C)]
#[derive(Clone, Copy)]
struct InputsEx {
    kind: i32,
    flags: u32,
    count: u32,
    layout: i32,
    stride: u32,
    descs: u64,
}

/// `NVAPI_GET_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO_EX_PARAMS_V1` (`nvapi.h`).
#[repr(C)]
struct PrebuildExParams {
    version: u32,
    desc: *const InputsEx,
    info: *mut D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO,
}

/// `NVAPI_D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC_EX` (`nvapi.h`).
#[repr(C)]
struct BuildDescEx {
    dest: u64,
    inputs: InputsEx,
    source: u64,
    scratch: u64,
}

/// `NVAPI_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_EX_PARAMS_V1` (`nvapi.h`).
#[repr(C)]
struct BuildExParams {
    version: u32,
    desc: *const BuildDescEx,
    posts: u32,
    post: *const D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC,
}

/// `MAKE_NVAPI_VERSION(.._PREBUILD_INFO_EX_PARAMS_V1, 1)`.
const PREBUILD_EX_VER1: u32 = (size_of::<PrebuildExParams>() as u32) | (1 << 16);
/// `MAKE_NVAPI_VERSION(NVAPI_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_EX_PARAMS_V1, 1)`.
const BUILD_EX_VER1: u32 = (size_of::<BuildExParams>() as u32) | (1 << 16);

const _: () = assert!(size_of::<GeometryEx>() == 248);
const _: () = assert!(size_of::<InputsEx>() == 32);
const _: () = assert!(size_of::<BuildDescEx>() == 56);
const _: () = assert!(PREBUILD_EX_VER1 == 0x0001_0018);
const _: () = assert!(BUILD_EX_VER1 == 0x0001_0020);

type SetExtensionSlotFn = unsafe extern "C" fn(*mut c_void, u32, u32) -> i32;
type IsOpcodeSupportedFn = unsafe extern "C" fn(*mut c_void, u32, *mut u8) -> i32;
type PrebuildExFn = unsafe extern "C" fn(*mut c_void, *mut PrebuildExParams) -> i32;
type BuildExFn = unsafe extern "C" fn(*mut c_void, *const BuildExParams) -> i32;

/// The entry points a structure read by shaders needs.
struct Structures {
    slot: SetExtensionSlotFn,
    supported: IsOpcodeSupportedFn,
    prebuild: PrebuildExFn,
    build: BuildExFn,
}

fn structures() -> Option<&'static Structures> {
    static API: OnceLock<Option<Structures>> = OnceLock::new();
    API.get_or_init(|| {
        let qi = interface()?;
        // SAFETY: the IDs name the signatures published in `nvapi.h`; null is checked.
        unsafe {
            let raw = [
                qi(ID_SET_EXTENSION_SLOT_LOCAL_THREAD),
                qi(ID_IS_EXTENSION_OPCODE_SUPPORTED),
                qi(ID_GET_RTAS_PREBUILD_INFO_EX),
                qi(ID_BUILD_RTAS_EX),
            ];
            if raw.iter().any(|p| p.is_null()) {
                return None;
            }
            Some(Structures {
                slot: std::mem::transmute::<*mut c_void, SetExtensionSlotFn>(raw[0]),
                supported: std::mem::transmute::<*mut c_void, IsOpcodeSupportedFn>(raw[1]),
                prebuild: std::mem::transmute::<*mut c_void, PrebuildExFn>(raw[2]),
                build: std::mem::transmute::<*mut c_void, BuildExFn>(raw[3]),
            })
        }
    })
    .as_ref()
}

/// Whether the driver of `device` (NVIDIA's) lets a program read a hit triangle's positions
/// from the structure: its ray-tracing entry points are there and it says the shader
/// extension is supported on this card.
pub(crate) fn structures_read(device: &ID3D12Device) -> bool {
    let Some(api) = structures() else {
        return false;
    };
    let mut supported = 0u8;
    // SAFETY: a live device; `supported` is the out-parameter (a C++ `bool`).
    let status = unsafe {
        (api.supported)(
            device.as_raw(),
            OP_COMMITTED_TRIANGLE_POSITIONS,
            &raw mut supported,
        )
    };
    status == 0 && supported != 0
}

/// While it lives, the pipelines this thread makes on its device take the root views'
/// `u<slot>` for NVIDIA's shader extensions ([`extension_slot`]).
pub(crate) struct ExtensionSlot<'a> {
    device: &'a ID3D12Device,
    set: SetExtensionSlotFn,
    /// (the slot is the thread's: taken back on the thread that set it)
    _thread: std::marker::PhantomData<*const ()>,
}

impl Drop for ExtensionSlot<'_> {
    fn drop(&mut self) {
        // SAFETY: a live device; all ones is "no slot" (`nvapi.h`).
        unsafe { (self.set)(self.device.as_raw(), u32::MAX, 0) };
    }
}

/// Tells the driver that the pipelines this thread makes from here on read NVIDIA's shader
/// extensions through `u<slot>` of `space` (`NvAPI_D3D12_SetNvShaderExtnSlotSpaceLocalThread`),
/// until the answer is dropped. `None` where the driver refuses.
// Adapted from larp-more-better (GPL-3.0-or-later), crates/larp-gpu/src/nvapi.rs
// (`enter_extn_slot_space`).
pub(crate) fn extension_slot(
    device: &ID3D12Device,
    slot: u32,
    space: u32,
) -> Option<ExtensionSlot<'_>> {
    let set = structures()?.slot;
    // SAFETY: a live device.
    let status = unsafe { set(device.as_raw(), slot, space) };
    if status != 0 {
        tracing::warn!(
            status,
            "NvAPI_D3D12_SetNvShaderExtnSlotSpaceLocalThread failed"
        );
        return None;
    }
    Some(ExtensionSlot {
        device,
        set,
        _thread: std::marker::PhantomData,
    })
}

/// D3D12's descriptions of a bottom level's triangles as the driver's entry points take
/// them; `None` for inputs that are not all triangles.
fn geometries_ex(geometries: &[D3D12_RAYTRACING_GEOMETRY_DESC]) -> Option<Vec<GeometryEx>> {
    if geometries.is_empty()
        || geometries
            .iter()
            .any(|g| g.Type != D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES)
    {
        return None;
    }
    Some(
        geometries
            .iter()
            .map(|g| {
                let mut data = GeometryExData { raw: [0; 240] };
                // SAFETY: a triangles description (checked above).
                data.triangles = unsafe { g.Anonymous.Triangles };
                GeometryEx {
                    kind: g.Type.0 as u32,
                    flags: g.Flags.0 as u32,
                    data,
                }
            })
            .collect(),
    )
}

fn inputs_ex(flags: u32, descs: &[GeometryEx]) -> InputsEx {
    InputsEx {
        kind: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL.0,
        flags: flags | BUILD_FLAG_ALLOW_DATA_ACCESS_EX,
        count: descs.len() as u32,
        layout: D3D12_ELEMENTS_LAYOUT_ARRAY.0,
        stride: size_of::<GeometryEx>() as u32,
        descs: descs.as_ptr() as u64,
    }
}

/// The driver's sizes of a bottom level of triangles built with `flags` (D3D12's build
/// flags) and so that shaders can read its triangles, through
/// `NvAPI_D3D12_GetRaytracingAccelerationStructurePrebuildInfoEx`. `None` where the driver
/// has no such entry point or refuses the inputs.
// Adapted from larp-more-better (GPL-3.0-or-later), crates/larp-gpu/src/nvapi.rs
// (`prebuild_blas_ex`).
pub(crate) fn bottom_sizes_read(
    device: &ID3D12Device5,
    flags: u32,
    geometries: &[D3D12_RAYTRACING_GEOMETRY_DESC],
) -> Option<D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO> {
    let prebuild = structures()?.prebuild;
    let descs = geometries_ex(geometries)?;
    let inputs = inputs_ex(flags, &descs);
    let mut info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
    let mut params = PrebuildExParams {
        version: PREBUILD_EX_VER1,
        desc: &raw const inputs,
        info: &raw mut info,
    };
    // SAFETY: a live device; the descriptions, inputs and result live through the call.
    let status = unsafe { prebuild(device.as_raw(), &raw mut params) };
    (status == 0).then_some(info)
}

/// Records the build `desc` of a bottom level of triangles (its descriptions an array) on
/// `list` so that shaders can read its triangles
/// (`NvAPI_D3D12_BuildRaytracingAccelerationStructureEx`), with the post-build information
/// `post` asks. False where the driver refuses, and nothing is recorded.
// Adapted from larp-more-better (GPL-3.0-or-later), crates/larp-gpu/src/nvapi.rs
// (`build_blas_ex`).
pub(crate) fn build_bottom_read(
    list: &ID3D12GraphicsCommandList4,
    desc: &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC,
    post: Option<&D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC>,
) -> bool {
    let Some(build) = structures().map(|s| s.build) else {
        return false;
    };
    let i = &desc.Inputs;
    // SAFETY: a bottom level's inputs name their descriptions (the caller's contract).
    let first = unsafe { i.Anonymous.pGeometryDescs };
    if i.Type != D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL
        || i.DescsLayout != D3D12_ELEMENTS_LAYOUT_ARRAY
        || first.is_null()
    {
        return false;
    }
    // SAFETY: an array of `NumDescs` descriptions that lives through the call.
    let geometries = unsafe { std::slice::from_raw_parts(first, i.NumDescs as usize) };
    let Some(descs) = geometries_ex(geometries) else {
        return false;
    };
    let desc = BuildDescEx {
        dest: desc.DestAccelerationStructureData,
        inputs: inputs_ex(desc.Inputs.Flags.0 as u32, &descs),
        source: desc.SourceAccelerationStructureData,
        scratch: desc.ScratchAccelerationStructureData,
    };
    let params = BuildExParams {
        version: BUILD_EX_VER1,
        desc: &raw const desc,
        posts: u32::from(post.is_some()),
        post: post.map_or(std::ptr::null(), std::ptr::from_ref),
    };
    // SAFETY: an open list; the descriptions and parameters live through the call.
    unsafe { build(list.as_raw(), &raw const params) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heap_params_layout_and_version_match_nvapi() {
        assert_eq!(size_of::<NvHeapParams>(), 8);
        assert_eq!(NV_HEAP_PARAMS_VER1, 0x0001_0008);
    }

    #[test]
    fn expanded_bar_requires_more_than_256_mib() {
        assert!(!has_expanded_bar(0));
        assert!(!has_expanded_bar(200 << 20));
        assert!(!has_expanded_bar(256 << 20));
        assert!(has_expanded_bar((256 << 20) + 1));
        assert!(has_expanded_bar(16 << 30));
    }

    #[test]
    fn heap_size_rounds_up_to_placement_alignment() {
        let align = u64::from(D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT);
        assert_eq!(heap_size_bytes(0), Some(align));
        assert_eq!(heap_size_bytes(1), Some(align));
        assert_eq!(heap_size_bytes(4096), Some(align));
        assert_eq!(heap_size_bytes(align), Some(align));
        assert_eq!(heap_size_bytes(align + 1), Some(2 * align));
        assert_eq!(heap_size_bytes(u64::MAX), None);
    }

    #[test]
    fn env_bool_parses_standard_tokens() {
        assert_eq!(parse_env_bool("1"), Some(true));
        assert_eq!(parse_env_bool("on"), Some(true));
        assert_eq!(parse_env_bool("0"), Some(false));
        assert_eq!(parse_env_bool("off"), Some(false));
        assert_eq!(parse_env_bool(""), None);
    }
}
