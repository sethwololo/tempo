//! NVIDIA DLSS in place of the title's FidelityFX upscaler: one of the
//! runtimes [`crate::upscale`] hands the title's calls to, as Super
//! Resolution or, with it asked for, as Ray Reconstruction. A dispatch is a
//! DLSS evaluation recorded into the title's host list where the dispatch
//! stands.
//!
//! NGX is called by function pointer from the driver's core library
//! (`_nvngx.dll`), not linked: nothing of NVIDIA's is part of this program.
//! Its parameter maps are a C++ interface, called through its table of
//! virtual functions, whose layout is checked at start ([`Layout`]).

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::core::Interface;

use crate::draw::State;
use crate::host::HostList;
use crate::upscale::{
    self, Asked, FFX_AUTO_EXPOSURE, FFX_DEPTH_INVERTED, FFX_DISPLAY_RESOLUTION_MV, FFX_HDR,
    FFX_MV_JITTERED, FFX_OK, Frame, Runtime, in_use, input, not_available, output,
};

// NGX constants (`nvsdk_ngx_defs.h`).
const NGX_VERSION_API: u32 = 0x15;
const NGX_ENGINE_CUSTOM: i32 = 0;
const NGX_FEATURE_SUPER_SAMPLING: i32 = 1;
/// `NVSDK_NGX_Feature_RayReconstruction`.
const NGX_FEATURE_RAY_RECONSTRUCTION: i32 = 13;
const DLSS_IS_HDR: i32 = 1 << 0;
const DLSS_MV_LOW_RES: i32 = 1 << 1;
const DLSS_MV_JITTERED: i32 = 1 << 2;
const DLSS_DEPTH_INVERTED: i32 = 1 << 3;
const DLSS_AUTO_EXPOSURE: i32 = 1 << 6;
/// `NVSDK_NGX_DLSS_Hint_Render_Preset_M`: the second transformer model,
/// tempo's preset for every mode but DLAA.
const PRESET_M: u32 = 13;
/// `NVSDK_NGX_DLSS_Hint_Render_Preset_K`: NVIDIA's transformer preset for
/// DLAA (M is made for the smaller render sizes); unless `TEMPO_DLSS_PRESET`
/// names one.
const PRESET_K: u32 = 11;

/// `NVSDK_NGX_SUCCEED`.
pub(crate) fn succeeded(result: u32) -> bool {
    result & 0xFFF0_0000 != 0xBAD0_0000
}

// The core's exports (`nvsdk_ngx.h`; `__cdecl`, the Win64 convention).
type InitProjectId = unsafe extern "C" fn(
    project: *const u8,
    engine: i32,
    engine_version: *const u8,
    data_path: *const u16,
    device: *mut c_void,
    version: u32,
    info: *const CommonInfo,
) -> u32;
pub(crate) type GetParams = unsafe extern "C" fn(out: *mut *mut Params) -> u32;
pub(crate) type DestroyParams = unsafe extern "C" fn(params: *mut Params) -> u32;
pub(crate) type CreateFeature = unsafe extern "C" fn(
    list: *mut c_void,
    feature: i32,
    params: *mut Params,
    handle: *mut *mut c_void,
) -> u32;
pub(crate) type EvaluateFeature = unsafe extern "C" fn(
    list: *mut c_void,
    handle: *const c_void,
    params: *const Params,
    progress: *const c_void,
) -> u32;
pub(crate) type ReleaseFeature = unsafe extern "C" fn(handle: *mut c_void) -> u32;
type LogCallback = unsafe extern "C" fn(message: *const u8, level: u32, feature: i32);

/// `NVSDK_NGX_FeatureCommonInfo`.
#[repr(C)]
struct CommonInfo {
    paths: *const *const u16,
    path_count: u32,
    internal: *mut c_void,
    log: Option<LogCallback>,
    log_level: u32,
    other_sinks_off: bool,
}

/// `NVSDK_NGX_Parameter`: a C++ object, its virtual function table first.
#[repr(C)]
pub(crate) struct Params {
    vtable: *const usize,
}

/// Where each `Set` and `Get` overload of `NVSDK_NGX_Parameter` is in its
/// table. Declared: `Set` for u64, f32, f64, u32, i32, D3D11, D3D12,
/// pointer, the same eight `Get`, then `Reset`. MSVC places the overloads
/// of one name in reverse order of declaration; which layout the core has
/// is found at start ([`probe`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    set_u32: usize,
    set_i32: usize,
    set_f32: usize,
    set_d3d12: usize,
    set_pointer: usize,
    get_u32: usize,
    get_i32: usize,
    get_f32: usize,
    name: &'static str,
}

const LAYOUTS: [Layout; 2] = [
    Layout {
        set_u32: 4,
        set_i32: 3,
        set_f32: 6,
        set_d3d12: 1,
        set_pointer: 0,
        get_u32: 12,
        get_i32: 11,
        get_f32: 14,
        name: "overloads in reverse order",
    },
    Layout {
        set_u32: 3,
        set_i32: 4,
        set_f32: 1,
        set_d3d12: 6,
        set_pointer: 7,
        get_u32: 11,
        get_i32: 12,
        get_f32: 9,
        name: "overloads in declared order",
    },
];

/// A parameter map of NGX's and the layout of its table.
#[derive(Clone, Copy)]
pub(crate) struct Map {
    pub(crate) params: *mut Params,
    pub(crate) layout: Layout,
}

impl Map {
    fn slot(&self, index: usize) -> usize {
        // SAFETY: a live map from the core; its table has 17 entries and
        // every index here is below that.
        unsafe { (*self.params).vtable.add(index).read() }
    }

    pub(crate) fn set_u32(&self, name: &std::ffi::CStr, value: u32) {
        // SAFETY: the table's entry for this overload ([`Layout`]).
        let f: unsafe extern "C" fn(*mut Params, *const u8, u32) =
            unsafe { std::mem::transmute(self.slot(self.layout.set_u32)) };
        // SAFETY: a live map and a terminated name.
        unsafe { f(self.params, name.as_ptr().cast(), value) };
    }

    pub(crate) fn set_i32(&self, name: &std::ffi::CStr, value: i32) {
        // SAFETY: as `set_u32`.
        let f: unsafe extern "C" fn(*mut Params, *const u8, i32) =
            unsafe { std::mem::transmute(self.slot(self.layout.set_i32)) };
        // SAFETY: as `set_u32`.
        unsafe { f(self.params, name.as_ptr().cast(), value) };
    }

    pub(crate) fn set_f32(&self, name: &std::ffi::CStr, value: f32) {
        // SAFETY: as `set_u32`.
        let f: unsafe extern "C" fn(*mut Params, *const u8, f32) =
            unsafe { std::mem::transmute(self.slot(self.layout.set_f32)) };
        // SAFETY: as `set_u32`.
        unsafe { f(self.params, name.as_ptr().cast(), value) };
    }

    pub(crate) fn set_resource(&self, name: &std::ffi::CStr, value: *mut c_void) {
        // SAFETY: as `set_u32`.
        let f: unsafe extern "C" fn(*mut Params, *const u8, *mut c_void) =
            unsafe { std::mem::transmute(self.slot(self.layout.set_d3d12)) };
        // SAFETY: as `set_u32`; NGX holds no reference to the resource.
        unsafe { f(self.params, name.as_ptr().cast(), value) };
    }

    /// `Set(name, void*)`: NGX reads what it points at while it evaluates.
    pub(crate) fn set_pointer(&self, name: &std::ffi::CStr, value: *mut c_void) {
        // SAFETY: as `set_u32`.
        let f: unsafe extern "C" fn(*mut Params, *const u8, *mut c_void) =
            unsafe { std::mem::transmute(self.slot(self.layout.set_pointer)) };
        // SAFETY: as `set_u32`.
        unsafe { f(self.params, name.as_ptr().cast(), value) };
    }

    /// A `Get` overload into eight bytes (wider than any of the kinds read).
    fn get(&self, index: usize, name: &std::ffi::CStr) -> Option<u64> {
        let mut out = 0u64;
        // SAFETY: the table's entry; every overload takes a pointer to at
        // most eight bytes.
        let f: unsafe extern "C" fn(*const Params, *const u8, *mut u64) -> u32 =
            unsafe { std::mem::transmute(self.slot(index)) };
        // SAFETY: a live map, a terminated name and eight writable bytes.
        let result = unsafe { f(self.params, name.as_ptr().cast(), &mut out) };
        succeeded(result).then_some(out)
    }

    pub(crate) fn get_i32(&self, name: &std::ffi::CStr) -> Option<i32> {
        self.get(self.layout.get_i32, name).map(|v| v as u32 as i32)
    }

    pub(crate) fn get_u32(&self, name: &std::ffi::CStr) -> Option<u32> {
        self.get(self.layout.get_u32, name).map(|v| v as u32)
    }
}

/// The core's functions and what init gave.
pub(crate) struct Ngx {
    pub(crate) allocate: GetParams,
    pub(crate) destroy: DestroyParams,
    pub(crate) create: CreateFeature,
    pub(crate) evaluate: EvaluateFeature,
    pub(crate) release: ReleaseFeature,
    pub(crate) layout: Layout,
    preset: u32,
    /// The preset for DLAA (100%): `TEMPO_DLSS_PRESET`'s, else K.
    dlaa_preset: u32,
    negate_jitter: bool,
    /// Ray reconstruction is there (the capability parameters say so), and
    /// its preset (`TEMPO_DLSS_RR_PRESET`).
    rr: bool,
    rr_preset: u32,
    /// DLSS frame generation by NGX (`nvngx_dlssg.dll`): the most frames
    /// it generates to one of the title's (`DLSSG.MultiFrameCountMax`), or
    /// why it is not there ([`crate::dlssfg`]).
    pub(crate) fg: Result<u32, String>,
}

// SAFETY: function pointers into the core, and plain values.
unsafe impl Send for Ngx {}
// SAFETY: as above; calls into NGX go under [`LOCK`].
unsafe impl Sync for Ngx {}

static NGX: OnceLock<Ngx> = OnceLock::new();

/// NGX, once [`prepare`] made it ready.
pub(crate) fn ngx() -> Option<&'static Ngx> {
    NGX.get()
}

/// NGX's calls are not thread-safe: every one goes under this.
static LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// A UTF-16 string, terminated.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The folders the registry names for NGX's core, in the order NVIDIA's
/// own loader reads them (`nvsdk_ngx_loader.h`): the driver's keys (a
/// driver installed into the driver store), then the older location, which
/// is the one Wine and Proton set. The loader's first source, a query of
/// the adapter for the same path, is not made.
fn core_folders() -> Vec<String> {
    [
        (
            r"SYSTEM\CurrentControlSet\Services\nvlddmkm\Parameters\NGXCore",
            "NGXPath",
        ),
        (
            r"SYSTEM\CurrentControlSet\Services\nvlddmkm\NGXCore",
            "NGXPath",
        ),
        (r"SOFTWARE\NVIDIA Corporation\Global\NGXCore", "FullPath"),
    ]
    .into_iter()
    .filter_map(|(key, value)| registry_text(key, value))
    .collect()
}

/// A text value under `HKEY_LOCAL_MACHINE`.
fn registry_text(key: &str, value: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let key = wide(key);
    let value = wide(value);
    let mut buffer = vec![0u16; 1024];
    let mut bytes = (buffer.len() * 2) as u32;
    // SAFETY: terminated strings and a buffer of `bytes` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != 0 {
        return None;
    }
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len]))
}

/// Loads NGX's core: from the registry's folders, else by name.
fn load_core() -> Result<(usize, String), String> {
    use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;
    let mut tried = Vec::new();
    let named = core_folders()
        .into_iter()
        .map(|folder| format!(r"{}\_nvngx.dll", folder.trim_end_matches('\\')));
    for path in named.chain(["_nvngx.dll".to_owned(), "nvngx.dll".to_owned()]) {
        let w = wide(&path);
        // SAFETY: a terminated path.
        let module = unsafe { LoadLibraryW(w.as_ptr()) };
        if !module.is_null() {
            return Ok((module as usize, path));
        }
        tried.push(path);
    }
    Err(format!("no NGX core ({})", tried.join(", ")))
}

fn export(module: usize, name: &std::ffi::CStr) -> Result<usize, String> {
    use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
    // SAFETY: a loaded module and a terminated name.
    match unsafe { GetProcAddress(module as _, name.as_ptr().cast()) } {
        Some(f) => Ok(f as usize),
        None => Err(format!("the NGX core has no {}", name.to_string_lossy())),
    }
}

/// NGX's own log lines (`TEMPO_DLSS_LOG=1`).
unsafe extern "C" fn ngx_log(message: *const u8, _level: u32, _feature: i32) {
    if message.is_null() {
        return;
    }
    // SAFETY: NGX passes a terminated string, valid for the call.
    let text = unsafe { std::ffi::CStr::from_ptr(message.cast()) };
    tracing::debug!(
        "NGX: the library says: {}",
        text.to_string_lossy().trim_end()
    );
}

/// Which layout the core's parameter maps have: an integer and a float set
/// and read back on a map of its own. None if neither layout reads them.
fn probe(allocate: GetParams, destroy: DestroyParams) -> Option<Layout> {
    for layout in LAYOUTS {
        let mut params = std::ptr::null_mut();
        // SAFETY: the core's export; it writes the map's pointer.
        if !succeeded(unsafe { allocate(&mut params) }) || params.is_null() {
            return None;
        }
        let map = Map { params, layout };
        map.set_u32(c"tempo.probe.u32", 0x1234_5678);
        map.set_f32(c"tempo.probe.f32", 2.5);
        let whole = map.get_u32(c"tempo.probe.u32") == Some(0x1234_5678)
            && map
                .get(layout.get_f32, c"tempo.probe.f32")
                .map(|v| v as u32)
                == Some(2.5f32.to_bits());
        // SAFETY: a map from `allocate`.
        unsafe { destroy(params) };
        if whole {
            return Some(layout);
        }
    }
    None
}

/// The preset asked (`TEMPO_DLSS_PRESET`: a letter or the number), else M.
fn preset() -> u32 {
    match std::env::var("TEMPO_DLSS_PRESET") {
        Ok(v) => {
            let v = v.trim();
            match v.parse::<u32>() {
                Ok(n) => n,
                Err(_) => match v.to_ascii_uppercase().as_bytes() {
                    [c @ b'A'..=b'O'] => u32::from(c - b'A') + 1,
                    _ => PRESET_M,
                },
            }
        }
        Err(_) => PRESET_M,
    }
}

/// `TEMPO_DLSS_RR_PRESET`: ray reconstruction's model (`default`, `d`, `e`,
/// `f`; `NVSDK_NGX_RayReconstruction_Hint_Render_Preset`: A to C are gone,
/// G on revert to the default).
fn rr_preset(name: &str) -> Option<u32> {
    Some(match name.trim().to_ascii_lowercase().as_str() {
        "" | "default" | "0" => 0,
        "d" | "4" => 4,
        "e" | "5" => 5,
        "f" | "6" => 6,
        _ => return None,
    })
}

fn preset_name(preset: u32) -> String {
    match preset {
        1..=15 => char::from(b'A' + (preset - 1) as u8).to_string(),
        n => n.to_string(),
    }
}

/// Makes NGX ready on the host device, before the title runs: loads the
/// core, initialises it with a project identifier, asks whether DLSS is
/// there and checks the parameter maps' layout. Ok: the line to print;
/// Err: why DLSS is not used.
pub fn prepare() -> Result<String, String> {
    let _zone = tempo_tracy::zone!("upscaler: prepare");
    let host = crate::host::host().ok_or("no host D3D12 device")?;
    if false {
        return Err("TEMPO_PRETEND_GPU=pascal: a GeForce GTX card has no DLSS".to_owned());
    }
    let (module, core) = load_core()?;
    let init = export(module, c"NVSDK_NGX_D3D12_Init_ProjectID")?;
    let get_capability = export(module, c"NVSDK_NGX_D3D12_GetCapabilityParameters")?;
    let allocate = export(module, c"NVSDK_NGX_D3D12_AllocateParameters")?;
    let destroy = export(module, c"NVSDK_NGX_D3D12_DestroyParameters")?;
    let create = export(module, c"NVSDK_NGX_D3D12_CreateFeature")?;
    let evaluate = export(module, c"NVSDK_NGX_D3D12_EvaluateFeature")?;
    let release = export(module, c"NVSDK_NGX_D3D12_ReleaseFeature")?;
    // SAFETY: the core's exports, of these signatures (`nvsdk_ngx.h`).
    let (init, get_capability, allocate, destroy, create, evaluate, release): (
        InitProjectId,
        GetParams,
        GetParams,
        DestroyParams,
        CreateFeature,
        EvaluateFeature,
        ReleaseFeature,
    ) = unsafe {
        (
            std::mem::transmute::<usize, InitProjectId>(init),
            std::mem::transmute::<usize, GetParams>(get_capability),
            std::mem::transmute::<usize, GetParams>(allocate),
            std::mem::transmute::<usize, DestroyParams>(destroy),
            std::mem::transmute::<usize, CreateFeature>(create),
            std::mem::transmute::<usize, EvaluateFeature>(evaluate),
            std::mem::transmute::<usize, ReleaseFeature>(release),
        )
    };
    // The model's folder (`dlss` beside the program, or `TEMPO_DLSS_PATH`),
    // searched after the program's own.
    let model = tempo_core::vendor::DLSS
        .of_this_run()
        .map(|p| p.to_string_lossy().into_owned());
    // Kept for the run: NGX may look in the folder after init returns.
    let paths: &'static [*const u16] = Box::leak(
        model
            .as_deref()
            .map(|p| Box::leak(wide(p).into_boxed_slice()).as_ptr())
            .into_iter()
            .collect(),
    );
    let log = tempo_switch::flag!("TEMPO_DLSS_LOG");
    let info: &'static CommonInfo = Box::leak(Box::new(CommonInfo {
        paths: if paths.is_empty() {
            std::ptr::null()
        } else {
            paths.as_ptr()
        },
        path_count: paths.len() as u32,
        internal: std::ptr::null_mut(),
        log: log.then_some(ngx_log as LogCallback),
        log_level: u32::from(log),
        other_sinks_off: false,
    }));
    // NGX writes its own files (logs) under this folder.
    let data = wide(&std::env::temp_dir().to_string_lossy());
    // A project identifier of ours (GUID form), engine "custom".
    const PROJECT: &std::ffi::CStr = c"6e0c1f52-5b0a-4c1e-9d63-2f1a7c9b4d10";
    // SAFETY: the export, with terminated strings, the live host device and
    // an information block that outlives the call.
    let result = unsafe {
        init(
            PROJECT.as_ptr().cast(),
            NGX_ENGINE_CUSTOM,
            c"1.0".as_ptr().cast(),
            data.as_ptr(),
            host.device.as_raw(),
            NGX_VERSION_API,
            info,
        )
    };
    if !succeeded(result) {
        return Err(format!("NGX init refused ({result:#x}; core {core})"));
    }
    let layout =
        probe(allocate, destroy).ok_or("NGX's parameter maps have neither known layout")?;
    let mut caps = std::ptr::null_mut();
    // SAFETY: the export; it writes the map's pointer.
    let result = unsafe { get_capability(&mut caps) };
    if !succeeded(result) || caps.is_null() {
        return Err(format!("NGX gave no capability parameters ({result:#x})"));
    }
    let map = Map {
        params: caps,
        layout,
    };
    let available = map.get_i32(c"SuperSampling.Available");
    let old_driver = map.get_i32(c"SuperSampling.NeedsUpdatedDriver");
    let init_result = map.get_i32(c"SuperSampling.FeatureInitResult");
    // `nvsdk_ngx_defs_dlssd.h`: ray reconstruction (`nvngx_dlssd.dll`).
    let rr_available = map.get_i32(c"SuperSamplingDenoising.Available");
    let rr_old_driver = map.get_i32(c"SuperSamplingDenoising.NeedsUpdatedDriver");
    let rr_init_result = map.get_i32(c"SuperSamplingDenoising.FeatureInitResult");
    // `nvsdk_ngx_defs_dlssg.h`: frame generation (`nvngx_dlssg.dll`).
    let (fg_available, fg_old_driver, fg_init_result, fg_most) = (
        map.get_i32(c"FrameGeneration.Available"),
        map.get_i32(c"FrameGeneration.NeedsUpdatedDriver"),
        map.get_i32(c"FrameGeneration.FeatureInitResult"),
        map.get_u32(c"DLSSG.MultiFrameCountMax"),
    );
    let fg_driver = (
        map.get_u32(c"FrameGeneration.MinDriverVersionMajor"),
        map.get_u32(c"FrameGeneration.MinDriverVersionMinor"),
    );
    // As NGX says it, with MFG Unlocker loaded or not (it is what that changes).
    tracing::info!(
        available = ?fg_available,
        needs_updated_driver = ?fg_old_driver,
        feature_init_result = ?fg_init_result,
        multi_frame_count_max = ?fg_most,
        mfg_unlocker = MFG_UNLOCKER.get().map_or("not loaded", String::as_str),
        "DLSS: NGX's frame generation capability"
    );
    let fg = fg_capability(
        fg_available,
        fg_old_driver,
        fg_init_result,
        fg_driver,
        fg_most,
    );
    // SAFETY: a map from `get_capability`, which the caller destroys.
    unsafe { destroy(caps) };
    if old_driver.is_some_and(|v| v != 0) {
        return Err("DLSS needs a newer driver".to_owned());
    }
    if available != Some(1) {
        return Err(format!(
            "DLSS is not available (SuperSampling.Available {available:?}, FeatureInitResult {init_result:?}; \
             model folder {})",
            model.as_deref().unwrap_or("none")
        ));
    }
    let preset = preset();
    let dlaa_preset = if std::env::var_os("TEMPO_DLSS_PRESET").is_some() {
        preset
    } else {
        PRESET_K
    };
    let negate_jitter = std::env::var("TEMPO_DLSS_JITTER").as_deref() == Ok("negate");
    let rr_why = if rr_old_driver.is_some_and(|v| v != 0) {
        Some("DLSS Ray Reconstruction needs a newer driver".to_owned())
    } else if rr_available != Some(1) {
        Some(format!(
            "DLSS Ray Reconstruction is not available (SuperSamplingDenoising.Available {rr_available:?}, \
             FeatureInitResult {rr_init_result:?}; nvngx_dlssd.dll in the model folder?)"
        ))
    } else {
        None
    };
    let rr_preset = match std::env::var("TEMPO_DLSS_RR_PRESET") {
        Ok(name) => rr_preset(&name).unwrap_or_else(|| {
            tracing::warn!(
                "TEMPO_DLSS_RR_PRESET={name}: not one of default, d, e, f; the default taken"
            );
            0
        }),
        Err(_) => 0,
    };
    let _ = NGX.set(Ngx {
        allocate,
        destroy,
        create,
        evaluate,
        release,
        layout,
        preset,
        dlaa_preset,
        negate_jitter,
        rr: rr_why.is_none(),
        rr_preset,
        fg,
    });
    Ok(format!(
        "NGX core {core}, model folder {}, preset {}, parameter maps with {}{}; {}",
        model.as_deref().unwrap_or("none (the program's own)"),
        preset_name(preset),
        layout.name,
        if negate_jitter {
            ", jitter negated (TEMPO_DLSS_JITTER=negate)"
        } else {
            ""
        },
        match &rr_why {
            None => format!(
                "Ray Reconstruction available (dlss-rr; preset {})",
                if rr_preset == 0 {
                    "default".to_owned()
                } else {
                    preset_name(rr_preset)
                }
            ),
            Some(why) => why.clone(),
        }
    ))
}

/// MFG Unlocker (or another `winmm.dll` proxy), from the path `apps/larp`
/// loaded it from before NGX was set up; said with NGX's frame generation
/// capability, which it may change. Nothing of tempo's refuses what NGX
/// then says it offers.
static MFG_UNLOCKER: OnceLock<String> = OnceLock::new();

pub fn mfg_unlocker(path: &str) {
    let _ = MFG_UNLOCKER.set(path.to_owned());
}

/// What NGX's capability parameters say of its frame generation: the most
/// frames it generates to one of the title's (1 where it does not say:
/// a model before multi frame generation), or why it is not there.
fn fg_capability(
    available: Option<i32>,
    old_driver: Option<i32>,
    init_result: Option<i32>,
    driver: (Option<u32>, Option<u32>),
    most: Option<u32>,
) -> Result<u32, String> {
    if old_driver.is_some_and(|v| v != 0) {
        return Err(format!(
            "DLSS frame generation needs a newer driver (at least {:?}.{:?})",
            driver.0, driver.1
        ));
    }
    if available != Some(1) {
        return Err(format!(
            "DLSS frame generation is not available (FrameGeneration.Available {available:?}, FeatureInitResult              {init_result:?}; an RTX 40 or 50 card, and the model nvngx_dlssg.dll in the model folder TEMPO_DLSS_PATH)"
        ));
    }
    Ok(most.unwrap_or(1).max(1))
}

/// A DLSS feature and the parameter map it is evaluated with. Released
/// when the last share goes: the context's, and each host list's that
/// evaluated it ([`crate::host::HostList::hold`]), let go once it has run.
struct Feature {
    handle: usize,
    params: usize,
    made_for: Wanted,
    /// The camera Ray Reconstruction's map points at (world to view, view to
    /// clip), kept while the feature lives.
    camera: Mutex<[[[f32; 4]; 4]; 2]>,
}

impl Drop for Feature {
    fn drop(&mut self) {
        let Some(ngx) = NGX.get() else { return };
        let _held = lock();
        // SAFETY: a handle and a map from the core, used by nothing that is
        // still to run (every list that evaluated it held a share).
        unsafe {
            let result = (ngx.release)(self.handle as *mut c_void);
            if !succeeded(result) {
                tracing::warn!(
                    result = format_args!("{result:#x}"),
                    "DLSS: a feature could not be released"
                );
            }
            (ngx.destroy)(self.params as *mut Params);
        }
        RELEASED.fetch_add(1, Relaxed);
    }
}

/// DLSS as the title's upscaler: Super Resolution, or Ray Reconstruction
/// (`rr`), whose frames without guides or camera Super Resolution does.
pub(crate) struct Dlss {
    rr: bool,
}

pub(crate) static SUPER_RESOLUTION: Dlss = Dlss { rr: false };
pub(crate) static RAY_RECONSTRUCTION: Dlss = Dlss { rr: true };

impl Runtime for Dlss {
    fn name(&self) -> &'static str {
        if self.rr {
            "DLSS Ray Reconstruction"
        } else {
            "DLSS"
        }
    }

    fn prepare(&self) -> Result<String, String> {
        prepare()
    }

    fn ready(&self) -> bool {
        NGX.get().is_some_and(|ngx| ngx.rr || !self.rr)
    }

    fn status(&self) -> String {
        let fell_back = RR_FELL_BACK
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some();
        if self.rr && fell_back {
            let instead = in_use(SUPER_RESOLUTION.name());
            format!("{instead} {}", not_available("Ray Reconstruction"))
        } else {
            in_use(self.name())
        }
    }

    fn create(&self, asked: &Asked) -> (Box<dyn upscale::Context>, u32) {
        if self.rr {
            crate::rrdecode::prepare();
        }
        let context = Context {
            rr: self.rr,
            flags: asked.flags,
            max_render: asked.max_render,
            feature: Mutex::new(None),
            refused: Mutex::new(None),
        };
        (Box::new(context), FFX_OK)
    }
}

/// DLSS's side of a context the title made.
struct Context {
    rr: bool,
    /// The title's create flags and largest render size.
    flags: u32,
    max_render: [u32; 2],
    feature: Mutex<Option<Arc<Feature>>>,
    refused: Mutex<Option<Wanted>>,
}

/// What a feature is made for: its render and output size, whether it finds
/// the exposure itself, and Ray Reconstruction's or Super Resolution's. One
/// that could not be made is not tried again as long as the title asks the
/// same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Wanted {
    render: [u32; 2],
    output: [u32; 2],
    auto_exposure: bool,
    rr: bool,
}

/// Since the start: features made and released.
static CREATED: AtomicU64 = AtomicU64::new(0);
static RELEASED: AtomicU64 = AtomicU64::new(0);
/// Since the last report: evaluations, failed evaluations or creations,
/// dispatches with a resource that has no host copy, and dispatches without
/// an exposure texture.
static EVALUATED: AtomicU64 = AtomicU64::new(0);
static FAILED: AtomicU64 = AtomicU64::new(0);
static SKIPPED: AtomicU64 = AtomicU64::new(0);
static NO_EXPOSURE: AtomicU64 = AtomicU64::new(0);

fn once_failed(what: &str, result: u32) {
    FAILED.fetch_add(1, Relaxed);
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::error!(
            what,
            result = format_args!("{result:#x}"),
            "DLSS: a call failed; the title's upscaled picture is not written (said once; counted)"
        );
    }
}

/// The perf-quality value for a render-to-output ratio. A size on the
/// title's grid ([`GRID`]) lies a little to either side of its mode's
/// ratio.
fn perf_quality(ratio: f32) -> i32 {
    match ratio {
        r if r >= 0.98 => 5, // DLAA
        r if r >= 0.65 => 2, // MaxQuality (0.667)
        r if r >= 0.57 => 1, // Balanced (0.58)
        r if r >= 0.49 => 0, // MaxPerf (0.5)
        _ => 3,              // UltraPerformance (0.333)
    }
}

/// Makes a feature on `list` for what is `wanted`, by the title's create
/// flags.
fn make_feature(ngx: &Ngx, title_flags: u32, list: *mut c_void, wanted: Wanted) -> Option<Feature> {
    let Wanted {
        render,
        output,
        auto_exposure,
        rr,
    } = wanted;
    let _zone = tempo_tracy::zone!("upscaler: make the feature");
    let mut params = std::ptr::null_mut();
    // SAFETY: the export; it writes the map's pointer.
    let result = unsafe { (ngx.allocate)(&mut params) };
    if !succeeded(result) || params.is_null() {
        once_failed("allocating a parameter map", result);
        return None;
    }
    let map = Map {
        params,
        layout: ngx.layout,
    };
    let quality = perf_quality(render[0] as f32 / output[0].max(1) as f32);
    let mut flags = 0;
    if title_flags & FFX_HDR != 0 {
        flags |= DLSS_IS_HDR;
    }
    if title_flags & FFX_DISPLAY_RESOLUTION_MV == 0 {
        flags |= DLSS_MV_LOW_RES;
    }
    if title_flags & FFX_MV_JITTERED != 0 {
        flags |= DLSS_MV_JITTERED;
    }
    if title_flags & FFX_DEPTH_INVERTED != 0 {
        flags |= DLSS_DEPTH_INVERTED;
    }
    if auto_exposure {
        flags |= DLSS_AUTO_EXPOSURE;
    }
    map.set_u32(c"CreationNodeMask", 1);
    map.set_u32(c"VisibilityNodeMask", 1);
    map.set_u32(c"Width", render[0]);
    map.set_u32(c"Height", render[1]);
    map.set_u32(c"OutWidth", output[0]);
    map.set_u32(c"OutHeight", output[1]);
    map.set_i32(c"PerfQualityValue", quality);
    map.set_i32(c"DLSS.Feature.Create.Flags", flags);
    map.set_i32(c"DLSS.Enable.Output.Subrects", 0);
    map.set_i32(c"FreeMemOnReleaseFeature", 1);
    let hints = if rr {
        // `NGX_D3D12_CREATE_DLSSD_EXT` (`nvsdk_ngx_helpers_dlssd_d3d.h`):
        // denoising on, roughness in the normals' alpha, the title's depth
        // as the card wrote it.
        map.set_i32(c"DLSS.Denoise.Mode", 1);
        map.set_u32(c"DLSS.Roughness.Mode", 1);
        map.set_u32(c"DLSS.Use.HW.Depth", 1);
        [
            c"RayReconstruction.Hint.Render.Preset.DLAA",
            c"RayReconstruction.Hint.Render.Preset.Quality",
            c"RayReconstruction.Hint.Render.Preset.Balanced",
            c"RayReconstruction.Hint.Render.Preset.Performance",
            c"RayReconstruction.Hint.Render.Preset.UltraPerformance",
            c"RayReconstruction.Hint.Render.Preset.UltraQuality",
        ]
    } else {
        [
            c"DLSS.Hint.Render.Preset.DLAA",
            c"DLSS.Hint.Render.Preset.Quality",
            c"DLSS.Hint.Render.Preset.Balanced",
            c"DLSS.Hint.Render.Preset.Performance",
            c"DLSS.Hint.Render.Preset.UltraPerformance",
            c"DLSS.Hint.Render.Preset.UltraQuality",
        ]
    };
    let preset = if rr { ngx.rr_preset } else { ngx.preset };
    for hint in hints {
        map.set_u32(hint, preset);
    }
    // NGX takes the hint of the mode `PerfQualityValue` names: DLAA's (the
    // first) has a preset of its own.
    if !rr {
        map.set_u32(hints[0], ngx.dlaa_preset);
    }
    let preset = if !rr && quality == 5 {
        ngx.dlaa_preset
    } else {
        preset
    };
    let mut handle = std::ptr::null_mut();
    // (What the feature takes of the card is in no pool of the account:
    // the system's figures around its making say it.)
    let memory = |when| {
        if let Some(host) = crate::host::host() {
            host.log_video_memory(when);
        }
    };
    memory("right before the DLSS feature is made");
    // SAFETY: an open host list, a map of the core's and its out pointer.
    let feature = if rr {
        NGX_FEATURE_RAY_RECONSTRUCTION
    } else {
        NGX_FEATURE_SUPER_SAMPLING
    };
    let result = unsafe { (ngx.create)(list, feature, params, &mut handle) };
    memory("right after the DLSS feature is made");
    if !succeeded(result) || handle.is_null() {
        // SAFETY: a map from `allocate`.
        unsafe { (ngx.destroy)(params) };
        once_failed("creating the feature", result);
        return None;
    }
    CREATED.fetch_add(1, Relaxed);
    tracing::info!(
        render = format_args!("{}x{}", render[0], render[1]),
        output = format_args!("{}x{}", output[0], output[1]),
        perf_quality = quality,
        preset = preset_name(preset),
        flags = format_args!("{flags:#x}"),
        ray_reconstruction = rr,
        "DLSS: feature made"
    );
    Some(Feature {
        handle: handle as usize,
        params: params as usize,
        made_for: wanted,
        camera: Mutex::new([[[0.0; 4]; 4]; 2]),
    })
}

/// The render size a feature is made for: the context's largest, held to
/// the output size (NGX refuses a feature whose render size is past its
/// output's), and no less than what this dispatch renders.
///
/// From Clancy (ka1qux, clancy-larp b601c23, `crates/clancy-gpu/src/dlss.rs`;
/// GPL-3.0-or-later).
fn feature_render_size(max_render: [u32; 2], render: [u32; 2], upscale: [u32; 2]) -> [u32; 2] {
    [
        max_render[0].min(upscale[0]).max(render[0]),
        max_render[1].min(upscale[1]).max(render[1]),
    ]
}

/// The legacy state a compute pass reads a texture in.
const MASK_READ: u32 = 0x40;

/// The title's reactive mask handed back to the layout its producer left
/// it in when the evaluation's borrow ends, an early return included.
struct RestoreMask<F: Fn(u32, u32)> {
    transition: F,
    before: u32,
}

impl<F: Fn(u32, u32)> Drop for RestoreMask<F> {
    fn drop(&mut self) {
        (self.transition)(MASK_READ, self.before);
    }
}

/// The title's reactive mask for an evaluation, where the dispatch names
/// one in `state` (None: no mask, or no host copy of it): the title may
/// leave it in the layout its producer wrote it in, so it is moved to the
/// one a compute pass reads (`transition`, from and to legacy states)
/// before `input` states its use, and the guard given moves it back. No
/// move where the state already reads, or for a format alias, whose copy
/// the state does not describe; a state no texture can hold gives no mask.
///
/// From Clancy (ka1qux, clancy-larp 42c7341, `crates/clancy-gpu/src/dlss.rs`;
/// GPL-3.0-or-later), after funk-larp 32cefbc (funkyraptorzz) and LarpCity's
/// pull request #1558 (ZerefDragnee1l) as VODKA 0585b408 carries it.
fn reactive_input<T, F: Fn(u32, u32)>(
    state: Option<u32>,
    placed_alias: bool,
    transition: F,
    input: impl FnOnce() -> Option<T>,
) -> (Option<T>, Option<RestoreMask<F>>) {
    let Some(state) = state else {
        return (None, None);
    };
    let Some(before) = crate::ffx::texture_legacy_state(state) else {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(
                state = format_args!("{state:#x}"),
                "DLSS: the title's reactive mask is in a state no texture holds; the evaluation goes without it (said once)"
            );
        }
        return (None, None);
    };
    let restore = (!placed_alias && before & MASK_READ == 0).then(|| {
        transition(before, MASK_READ);
        RestoreMask { transition, before }
    });
    match input() {
        Some(resource) => (Some(resource), restore),
        // Not found: the guard drops here and undoes the move.
        None => (None, None),
    }
}

impl upscale::Context for Context {
    /// A DLSS evaluation where the dispatch stands.
    fn record(&self, list: &HostList, state: &mut State, frame: &Frame) -> Result<(), ()> {
        let ngx = NGX.get().ok_or(())?;
        if frame.flags != 0 {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(
                    flags = format_args!("{:#x}", frame.flags),
                    "DLSS: a dispatch has FidelityFX flags DLSS has no input for (said once)"
                );
            }
        }
        let found = (
            input(list, frame.color),
            input(list, frame.depth),
            input(list, frame.vectors),
            output(list, frame.output),
        );
        let (Some(color), Some(depth), Some(vectors), Some(out)) = found else {
            SKIPPED.fetch_add(1, Relaxed);
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(
                    colour = found.0.is_some(),
                    depth = found.1.is_some(),
                    motion_vectors = found.2.is_some(),
                    output = found.3.is_some(),
                    "DLSS: a dispatch recorded nothing; a resource the title named has no host copy (false), and the \
                     output keeps what it had (said once; counted)"
                );
            }
            return Err(());
        };
        let exposure = input(list, frame.exposure);
        if exposure.is_none() {
            NO_EXPOSURE.fetch_add(1, Relaxed);
        }
        let (reactive, restore_mask) = reactive_mask(list, frame);
        // Ray reconstruction where its guides and the title's camera are
        // there, else Super Resolution. A change of kind is a feature made
        // anew: its history starts over (the camera came or went).
        let rr_inputs = self.rr.then(|| {
            let inverted = self.flags & FFX_DEPTH_INVERTED != 0;
            rr_inputs(frame.render, frame.planes, frame.fov, inverted)
        });
        if let Some(inputs) = &rr_inputs {
            rr_fell_back(inputs.as_ref().err().copied());
        }
        let rr_inputs = rr_inputs.and_then(Result::ok);
        let wanted = Wanted {
            render: feature_render_size(self.max_render, frame.render, frame.upscale),
            output: frame.upscale,
            // With no exposure texture the feature finds the exposure.
            auto_exposure: self.flags & FFX_AUTO_EXPOSURE != 0 || exposure.is_none(),
            rr: rr_inputs.is_some(),
        };
        let rr = wanted.rr;
        let feature = self.feature(ngx, list, state, frame.render, wanted)?;
        // Its own zone in the `TEMPO_CARD_TIMES` sums, as the other upscalers' (its time was
        // counted as the draw's before it).
        crate::cardzones::own(
            list,
            if rr {
                "layer: upscaler (DLSS, Ray Reconstruction)"
            } else {
                "layer: upscaler (DLSS)"
            },
        );
        // The guides, decoded on this list right before the evaluation.
        let guides = match &rr_inputs {
            Some((guides, camera)) => match self.rr_guides(list, guides, frame, camera) {
                Ok(outputs) => Some(outputs),
                Err(why) => {
                    // An RR feature without guides is not evaluated: this
                    // frame keeps the last picture, the next ones go to
                    // Super Resolution.
                    rr_broke(why);
                    state.after_foreign(list);
                    return Err(());
                }
            },
            None => None,
        };
        let map = Map {
            params: feature.params as *mut Params,
            layout: ngx.layout,
        };
        let raw = |resource: Option<&ID3D12Resource>| {
            resource.map_or(std::ptr::null_mut(), ID3D12Resource::as_raw)
        };
        let result = {
            let _held = lock();
            if let (Some(outputs), Some((_, camera))) = (&guides, &rr_inputs) {
                map.set_resource(c"DLSS.Input.DiffuseAlbedo", outputs.albedo.as_raw());
                map.set_resource(c"DLSS.Input.SpecularAlbedo", outputs.specular.as_raw());
                // Normals with roughness in their alpha (made packed).
                map.set_resource(c"GBuffer.Normals", outputs.normal_roughness.as_raw());
                // The reflections' hit distance (`crate::rrhit`), only while
                // one is taken: a guide of a flat 64 m everywhere (no
                // snapshot: the title's reflections run another resolve)
                // moved the reflections by a wrong depth and smeared the
                // picture (larp-frontier `crates/larp-gpu/src/dlss.rs`, its
                // note of 10 Dec).
                let hit = crate::rrhit::wanted() && crate::rrhit::newest().is_some();
                map.set_resource(
                    c"DLSSD.SpecularHitDistance",
                    raw(hit.then_some(&outputs.hit_distance)),
                );
                HIT_DISTANCES.fetch_add(u64::from(hit), Relaxed);
                RR_FRAME.store(crate::frame::current() + 1, Relaxed);
                let mut kept = feature.camera.lock().unwrap_or_else(|e| e.into_inner());
                *kept = *camera;
                // The feature's own copy: it lives as long as the map.
                let [to_view, to_clip] = &mut *kept;
                map.set_pointer(c"WorldToViewMatrix", to_view.as_mut_ptr().cast());
                map.set_pointer(c"ViewToClipMatrix", to_clip.as_mut_ptr().cast());
            }
            map.set_resource(c"Color", color.as_raw());
            map.set_resource(c"Output", out.as_raw());
            map.set_resource(c"Depth", depth.as_raw());
            map.set_resource(c"MotionVectors", vectors.as_raw());
            map.set_resource(c"ExposureTexture", raw(exposure));
            map.set_resource(c"DLSS.Input.Bias.Current.Color.Mask", raw(reactive));
            // ZerefDragnee1l 3c88d8940 / 1fd05bbf0: no NaN or infinity reaches NGX (one spreads as pink/white blobs).
            let sign = if ngx.negate_jitter { -1.0 } else { 1.0 };
            let jitter = sanitize_jitter(frame.jitter.map(|j| j * sign));
            let scale = sanitize_mv_scale(frame.vectors_scale);
            let (pre_exposure, frame_ms) = sanitize_scalars(frame.pre_exposure, frame.frame_ms);
            map.set_f32(c"Jitter.Offset.X", jitter[0]);
            map.set_f32(c"Jitter.Offset.Y", jitter[1]);
            map.set_f32(c"MV.Scale.X", scale[0]);
            map.set_f32(c"MV.Scale.Y", scale[1]);
            map.set_i32(c"Reset", i32::from(frame.reset));
            map.set_f32(c"Sharpness", 0.0);
            map.set_u32(c"DLSS.Render.Subrect.Dimensions.Width", frame.render[0]);
            map.set_u32(c"DLSS.Render.Subrect.Dimensions.Height", frame.render[1]);
            map.set_f32(c"DLSS.Pre.Exposure", pre_exposure);
            map.set_f32(c"DLSS.Exposure.Scale", 1.0);
            map.set_f32(c"FrameTimeDeltaInMsec", frame_ms);
            // SAFETY: an open host list, a live feature and its map.
            unsafe {
                (ngx.evaluate)(
                    list.list.as_raw(),
                    feature.handle as *const c_void,
                    map.params,
                    std::ptr::null(),
                )
            }
        };
        // The evaluation is recorded: the mask goes back to its producer's
        // layout before anything else of the frame is.
        drop(restore_mask);
        // NGX left the list in a state of its own.
        state.after_foreign(list);
        // The list's run needs the feature: released only after it.
        list.hold(Box::new(feature));
        if succeeded(result) {
            EVALUATED.fetch_add(1, Relaxed);
            RECONSTRUCTED.fetch_add(u64::from(rr), Relaxed);
            crate::sharpen::record(list, state, out.as_raw(), self.flags & FFX_HDR != 0);
            return Ok(());
        }
        if rr {
            rr_broke("an evaluation failed");
        } else {
            once_failed("evaluating", result);
        }
        Err(())
    }
}

impl Context {
    /// The feature for what is `wanted`, made on `list` if it is not yet.
    fn feature(
        &self,
        ngx: &Ngx,
        list: &HostList,
        state: &mut State,
        render: [u32; 2],
        wanted: Wanted,
    ) -> Result<Arc<Feature>, ()> {
        // NGX's creation records into the list (`make_feature`), failed or
        // not: the list's state is NGX's from then on.
        let mut made_here = false;
        let (feature, old) = {
            let mut slot = self.feature.lock().unwrap_or_else(|e| e.into_inner());
            let fits = slot.as_ref().is_some_and(|f| {
                let made = f.made_for;
                made.output == wanted.output
                    && render[0] <= made.render[0]
                    && render[1] <= made.render[1]
                    && (made.auto_exposure || !wanted.auto_exposure)
                    && made.rr == wanted.rr
            });
            let mut refused = self.refused.lock().unwrap_or_else(|e| e.into_inner());
            if fits {
                (slot.clone(), None)
            } else if *refused == Some(wanted) {
                (None, slot.take())
            } else {
                made_here = true;
                let made = {
                    let _held = lock();
                    make_feature(ngx, self.flags, list.list.as_raw(), wanted)
                };
                *refused = made.is_none().then_some(wanted);
                let feature = made.map(Arc::new);
                let old = std::mem::replace(&mut *slot, feature.clone());
                (feature, old)
            }
        };
        // The context's share of a feature replaced goes outside the lock.
        drop(old);
        if feature.is_none() {
            if wanted.rr {
                // Super Resolution from the next frame on, not no picture.
                rr_broke("its feature could not be made");
            }
            if made_here {
                // A failed creation may have set heaps, a root signature or
                // a pipeline of NGX's: the title's next draw sets its own.
                state.after_foreign(list);
            }
        }
        feature.ok_or(())
    }

    /// The guides decoded on `list` from the G-buffer's targets, seen by
    /// `camera`.
    fn rr_guides(
        &self,
        list: &HostList,
        guides: &crate::gbuffer::Guides,
        frame: &Frame,
        camera: &[[[f32; 4]; 4]; 2],
    ) -> Result<Arc<crate::rrdecode::Outputs>, &'static str> {
        let [albedo, normals, specular] = guides.targets.map(|t| input(list, t));
        let (Some(albedo), Some(normals), Some(specular)) = (albedo, normals, specular) else {
            return Err("a G-buffer target has no host copy");
        };
        crate::rrdecode::record(
            list,
            [albedo, normals, specular],
            guides.albedo_srgb,
            frame.render,
            input(list, frame.depth),
            frame.planes,
            self.flags & FFX_DEPTH_INVERTED != 0,
            camera,
        )
    }
}

/// The title's reactive mask (where its picture should follow the current
/// frame: what FSR is given), in the layout a compute pass reads until the
/// evaluation is recorded.
fn reactive_mask<'a>(
    list: &'a HostList,
    frame: &Frame,
) -> (
    Option<&'a ID3D12Resource>,
    Option<RestoreMask<impl Fn(u32, u32) + use<'a>>>,
) {
    let mask = frame.reactive;
    let state = (tempo_switch::flag!("TEMPO_DLSS_REACTIVE_MASK", on)
        && !mask.is_null()
        && crate::resource::host_side(mask).is_some())
    .then_some(frame.reactive_state);
    let alias = state.and_then(|_| crate::resource::alias_of(mask));
    let of = mask as usize;
    let (reactive, restore) = reactive_input(
        state,
        alias.is_some(),
        move |from, to| crate::barriers::title_transition(list, of, u32::MAX, from, to),
        || input(list, mask),
    );
    if reactive.is_some() {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::info!(
                state = ?state.map(|s| format!("{s:#x}")),
                moved = restore.is_some(),
                alias = alias.is_some(),
                "DLSS: the title's reactive mask is given to the evaluation (TEMPO_DLSS_REACTIVE_MASK=0 leaves it out; said at the first one given)"
            );
        }
    } else if !mask.is_null() {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::info!(
                host_copy = crate::resource::host_side(mask).is_some(),
                state = ?state.map(|s| format!("{s:#x}")),
                "DLSS: a dispatch names a reactive mask the evaluation is not given (no host copy, a state no texture holds, or TEMPO_DLSS_REACTIVE_MASK=0; said once)"
            );
        }
    }
    (reactive, restore)
}

/// Why the last dispatch of a ray reconstruction context went to Super
/// Resolution (`None`: it did not), for [`status`].
static RR_FELL_BACK: Mutex<Option<&'static str>> = Mutex::new(None);
/// A ray reconstruction call failed: Super Resolution for the rest of the run.
static RR_BROKEN: AtomicBool = AtomicBool::new(false);
/// Since the last report: evaluations by ray reconstruction.
static RECONSTRUCTED: AtomicU64 = AtomicU64::new(0);
/// Since the last report: of them, those given the reflections' hit distance.
static HIT_DISTANCES: AtomicU64 = AtomicU64::new(0);

/// Ray reconstruction denoises this run's picture: its context watches the
/// G-buffer and has not given up.
pub(crate) fn rr_active() -> bool {
    crate::gbuffer::watching() && !RR_BROKEN.load(Relaxed)
}

/// The frame after the last one ray reconstruction evaluated in (0: none yet).
static RR_FRAME: AtomicU64 = AtomicU64::new(0);

/// Ray reconstruction did the upscaling of the last frames, so the title's
/// own denoising of what it is given can be held back
/// (`crate::pipeline::rr_pipeline`). Not where Super Resolution takes its
/// place (a guide missing, a failed call): the title's denoiser runs then,
/// from a few frames after the last evaluation.
pub(crate) fn rr_denoising() -> bool {
    let last = RR_FRAME.load(Relaxed);
    rr_active() && last != 0 && crate::frame::current() < last + crate::gbuffer::FRESH_FRAMES
}

/// Notes why this dispatch is not ray reconstruction's; a line when that
/// changes.
fn rr_fell_back(why: Option<&'static str>) {
    let was = std::mem::replace(
        &mut *RR_FELL_BACK.lock().unwrap_or_else(|e| e.into_inner()),
        why,
    );
    if was != why {
        match why {
            Some(why) => {
                tracing::info!("DLSS Ray Reconstruction: Super Resolution in its place ({why})")
            }
            None => tracing::info!("DLSS Ray Reconstruction: it does the upscaling"),
        }
    }
}

fn rr_broke(why: &'static str) {
    if !RR_BROKEN.swap(true, Relaxed) {
        tracing::warn!(
            "DLSS Ray Reconstruction failed ({why}); DLSS Super Resolution does the upscaling from now on"
        );
    }
}

/// The G-buffer's guide targets and the title's camera (world to view, view
/// to clip) for a `render`-sized dispatch, or why ray reconstruction cannot
/// do it.
fn rr_inputs(
    render: [u32; 2],
    planes: [f32; 2],
    fov: f32,
    depth_inverted: bool,
) -> Result<(crate::gbuffer::Guides, [[[f32; 4]; 4]; 2]), &'static str> {
    if RR_BROKEN.load(Relaxed) {
        return Err("a ray reconstruction call failed earlier in the run");
    }
    if !crate::rrdecode::ready() {
        return Err("the guide decode pass is not made (yet)");
    }
    let guides = crate::gbuffer::guides(render)?;
    let camera = crate::dlssfg::camera_matrices(planes, fov, depth_inverted)
        .ok_or("no title camera that fits the dispatch (the camera hook)")?;
    Ok((guides, camera))
}

// SAFETY: two integers that name NGX objects; they are used under `LOCK`.
unsafe impl Send for Feature {}
// SAFETY: as above.
unsafe impl Sync for Feature {}

/// The DLSS part of the upscaler's report line (diagnostics builds).
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) -> String {
    let per = |v: &AtomicU64| v.swap(0, Relaxed) as f64 / frames;
    format!(
        "DLSS {:.2} evaluated ({:.2} by Ray Reconstruction, {:.2} with the reflections' hit distance), {:.2} failed, \
         {:.2} with nothing recorded (no resource), {:.2} without an exposure texture, {:.2} dispatches of a denoiser \
         left out for Ray Reconstruction; since the start {} features made, {} released",
        per(&EVALUATED),
        per(&RECONSTRUCTED),
        per(&HIT_DISTANCES),
        per(&FAILED),
        per(&SKIPPED),
        per(&NO_EXPOSURE),
        crate::rrsignal::take_left_out() as f64 / frames,
        CREATED.load(Relaxed),
        RELEASED.load(Relaxed),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upscale::render_side;

    #[test]
    fn rr_presets_follow_the_header() {
        assert_eq!(rr_preset("default"), Some(0));
        assert_eq!(rr_preset(""), Some(0));
        assert_eq!(rr_preset("D"), Some(4));
        assert_eq!(rr_preset(" f "), Some(6));
        // A to C are gone, G on revert to the default: refused.
        assert_eq!(rr_preset("a"), None);
        assert_eq!(rr_preset("g"), None);
    }

    #[test]
    fn the_pointer_overload_is_last_declared() {
        // `nvsdk_ngx_params.h` declares Set for u64, f32, f64, u32, i32,
        // D3D11, D3D12, void*: the pointer's slot is the last in declared
        // order and the first in reverse.
        let [reverse, declared] = LAYOUTS;
        assert_eq!(
            (reverse.set_pointer, reverse.set_d3d12, reverse.set_i32),
            (0, 1, 3)
        );
        assert_eq!(
            (declared.set_pointer, declared.set_d3d12, declared.set_i32),
            (7, 6, 4)
        );
    }

    #[test]
    fn dlaa_renders_at_the_output_size_on_the_grid() {
        // 100%: the output itself where it is on the grid of 16, else the
        // grid line below it; NGX is told DLAA for both.
        for (output, render) in [
            (2560, 2560),
            (1440, 1440),
            (1920, 1920),
            (1080, 1072),
            (2160, 2160),
        ] {
            assert_eq!(render_side(output, 1.0), render);
            assert_eq!(perf_quality(render as f32 / output as f32), 5, "{output}");
        }
        // The other modes keep theirs.
        assert_eq!(
            perf_quality(render_side(1440, 2.0 / 3.0) as f32 / 1440.0),
            2
        );
        assert_eq!(perf_quality(render_side(1440, 0.5) as f32 / 1440.0), 0);
        assert_eq!(
            perf_quality(render_side(1440, 1.0 / 3.0) as f32 / 1440.0),
            3
        );
    }

    #[test]
    fn frame_generation_capability_from_ngx() {
        let ok = |most| fg_capability(Some(1), Some(0), Some(1), (None, None), most);
        // RTX 50: 3 (4x) or more; RTX 40: 1 (2x); an old model says nothing: 1.
        assert_eq!(ok(Some(3)), Ok(3));
        assert_eq!(ok(Some(1)), Ok(1));
        assert_eq!(ok(None), Ok(1));
        assert_eq!(ok(Some(0)), Ok(1));
        // RTX 30 and older, or no model: not there, with why.
        assert!(
            fg_capability(Some(0), Some(0), Some(0), (None, None), None)
                .unwrap_err()
                .contains("not available")
        );
        assert!(
            fg_capability(Some(1), Some(1), None, (Some(570), Some(0)), Some(3))
                .unwrap_err()
                .contains("newer driver")
        );
    }
}

/// Non-finite jitter offsets become 0 before NGX (ZerefDragnee1l 3c88d8940).
fn sanitize_jitter(jitter: [f32; 2]) -> [f32; 2] {
    jitter.map(|v| if v.is_finite() { v } else { 0.0 })
}

/// Zero or non-finite motion-vector scales become 1, valid negative ones stay (ZerefDragnee1l 1fd05bbf0).
fn sanitize_mv_scale(scale: [f32; 2]) -> [f32; 2] {
    scale.map(|v| if v.is_finite() && v != 0.0 { v } else { 1.0 })
}

/// A non-positive or non-finite pre-exposure becomes 1, a negative or non-finite frame delta 16.667 ms (3c88d8940).
fn sanitize_scalars(pre_exposure: f32, frame_ms: f32) -> (f32, f32) {
    let pre = if pre_exposure.is_finite() && pre_exposure > 0.0 {
        pre_exposure
    } else {
        1.0
    };
    let delta = if frame_ms.is_finite() && frame_ms >= 0.0 {
        frame_ms
    } else {
        16.667
    };
    (pre, delta)
}

#[cfg(test)]
mod nan_guard_tests {
    use super::{sanitize_jitter, sanitize_mv_scale, sanitize_scalars};

    #[test]
    fn sanitizes_nonfinite_and_out_of_range_dlss_scalars() {
        assert_eq!(sanitize_jitter([0.25, -0.5]), [0.25, -0.5]);
        assert_eq!(sanitize_jitter([f32::NAN, f32::INFINITY]), [0.0, 0.0]);
        assert_eq!(sanitize_mv_scale([-1.0, -0.5]), [-1.0, -0.5]);
        assert_eq!(sanitize_mv_scale([0.0, -0.0]), [1.0, 1.0]);
        assert_eq!(sanitize_mv_scale([f32::NAN, f32::INFINITY]), [1.0, 1.0]);
        assert_eq!(sanitize_scalars(2.5, 8.3), (2.5, 8.3));
        assert_eq!(sanitize_scalars(0.0, -1.0), (1.0, 16.667));
        assert_eq!(sanitize_scalars(f32::NAN, f32::INFINITY), (1.0, 16.667));
    }
}

/// From Clancy (ka1qux, clancy-larp 42c7341 and b601c23,
/// `crates/clancy-gpu/src/dlss.rs`; GPL-3.0-or-later), the first after
/// funk-larp 32cefbc.
#[cfg(test)]
mod reactive_mask_tests {
    use super::{feature_render_size, reactive_input};

    #[test]
    fn a_feature_is_made_no_larger_than_its_output_and_covers_the_render() {
        assert_eq!(
            feature_render_size([2560, 1440], [1706, 960], [2560, 1440]),
            [2560, 1440]
        );
        assert_eq!(
            feature_render_size([3840, 2160], [1920, 1080], [2560, 1440]),
            [2560, 1440]
        );
        assert_eq!(
            feature_render_size([1920, 1080], [2560, 1440], [2560, 1440]),
            [2560, 1440]
        );
        assert_eq!(
            feature_render_size([3840, 2160], [2600, 1480], [2560, 1440]),
            [2600, 1480]
        );
    }

    #[test]
    fn no_mask_or_a_state_no_texture_holds_gives_no_input_and_no_move() {
        // None is a null resource or one with no host copy; a state that is
        // not a texture's must not become the common state.
        for state in [
            None,
            Some(0),
            Some(1 << 7),
            Some(1 << 6),
            Some(0x8000_0004),
            Some(2 | 4),
        ] {
            let (input, restore) = reactive_input::<u32, _>(
                state,
                false,
                |_, _| panic!("a barrier for {state:?}"),
                || panic!("an input for {state:?}"),
            );
            assert_eq!(input, None);
            assert!(restore.is_none());
        }
    }

    #[test]
    fn a_format_alias_is_not_moved() {
        let (input, restore) = reactive_input(
            Some(crate::ffx::STATE_UNORDERED_ACCESS),
            true,
            |_, _| panic!("the producer's state does not describe the alias's copy"),
            || Some(7),
        );
        assert_eq!(input, Some(7));
        assert!(restore.is_none());
    }

    #[test]
    fn a_mask_a_compute_pass_already_reads_is_not_moved() {
        for state in [4, 4 | 8, 4 | 16] {
            let (input, restore) =
                reactive_input(Some(state), false, |_, _| panic!("a barrier"), || Some(7));
            assert_eq!(input, Some(7));
            assert!(restore.is_none());
        }
    }

    #[test]
    fn a_moved_mask_goes_back_when_the_borrow_ends_or_the_dispatch_leaves_early() {
        use std::cell::RefCell;
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Step {
            Barrier(u32, u32),
            Lookup,
            Evaluate,
        }
        use Step::*;
        for (state, before) in [
            (1, 0),
            (2, 8),
            (8, 0x80),
            (16, 0x800),
            (32, 0x400),
            (256, 4),
            (512, 0x10),
        ] {
            for (found, feature) in [(false, false), (true, false), (true, true)] {
                let trace = RefCell::new(Vec::new());
                let dispatch = || {
                    let (input, restore) = reactive_input(
                        Some(state),
                        false,
                        |from, to| trace.borrow_mut().push(Barrier(from, to)),
                        || {
                            trace.borrow_mut().push(Lookup);
                            found.then_some(7)
                        },
                    );
                    if !found {
                        assert_eq!(input, None);
                        assert!(restore.is_none());
                        return;
                    }
                    assert_eq!(input, Some(7));
                    if !feature {
                        return; // no feature could be made
                    }
                    trace.borrow_mut().push(Evaluate);
                    drop(restore);
                };
                dispatch();
                let mut expected = vec![Barrier(before, 0x40), Lookup];
                if feature {
                    expected.push(Evaluate);
                }
                expected.push(Barrier(0x40, before));
                assert_eq!(trace.into_inner(), expected);
            }
        }
    }
}
