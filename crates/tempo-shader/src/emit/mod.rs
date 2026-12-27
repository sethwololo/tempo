//! DXIL emission (decision 0003, step 3): a console vertex, pixel, compute
//! or mesh shader as a PC DXIL container (SM 6.6) that host D3D12 accepts.
//! Compute shaders keep the console's thread-group size; one that depends
//! on the lane layout (cross-lane operations) declares the console's wave
//! size (`WaveSize`), so the host device must support it.
//!
//! What the host binds for a translated shader ([`HostShader`]):
//!
//! * **User data** at `b0, space 0` (32-bit root constants or a constant
//!   buffer, per stage): dword `index` holds a root parameter's value, as
//!   [`UserData`] lists. A root-constant dword is the constant. A view
//!   table (CBV/SRV/UAV) is the byte offset of its list in
//!   `t<`[`SLOT_TABLES`]`>` times 8 (below); a sampler table is the byte
//!   offset of its first descriptor in its heap, the descriptor index times
//!   16 (the console's descriptor size). The code adds offsets in the
//!   console's units (32 bytes a view descriptor, 16 a sampler). The heap
//!   bases of dynamic resources are 0 and not listed.
//! * **Descriptors** through SM 6.6 `ResourceDescriptorHeap[]` and
//!   `SamplerDescriptorHeap[]`. The root signature needs
//!   `CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED` and `SAMPLER_HEAP_DIRECTLY_INDEXED`.
//!   - A view descriptor loaded through a root parameter of type `Table` is
//!     the view at the heap slot the host wrote in dword (address / 32) of
//!     the raw buffer `t<`[`SLOT_TABLES`]`>` in [`ROOT_CBV_SPACE`] (listed
//!     in [`HostShader::root_srvs`]): the stage's lists of host view slots,
//!     one per view table.
//!   - A table's constant view is no descriptor of its own: the dword of
//!     its list says where its constants lie, in the raw view of the title
//!     memory the card reads in place ([`heap_view_slot`], by offset:
//!     [`CONSTANTS_IN_HEAP`]) or at the start of a raw view the host made
//!     for them, and the scalar loads of the console code read raw bytes
//!     there.
//!   - A sampler descriptor through a table, and any descriptor through the
//!     heap itself (root types `ResourceHeap`, `SamplerHeap`: an index the
//!     program computes), is at the index the console address gives: the
//!     host heaps keep the title's order for the title's own slots. A
//!     computed view index is clamped to [`view_title_limit`], the null
//!     slot that ends the title's slots in the host heap.
//! * **Immediate samplers** as static samplers `s<n>, space 0`, `n` the
//!   position in [`HostShader::samplers`] (the console sampler words) and
//!   [`HostShader::static_samplers`] (the same decoded into a D3D12 static
//!   sampler description). Comparison sampling: an
//!   immediate sampler it uses has a comparison filter there (bit 0x80);
//!   a heap sampler it uses must be a comparison sampler on the host.
//! * **Root CBVs and root SRVs** (raw buffers) as root descriptors
//!   `b<i>` / `t<i>` in [`ROOT_CBV_SPACE`], `i` the title's root parameter
//!   index ([`HostShader::root_cbvs`], [`HostShader::root_srvs`]); the
//!   address the title sets is the buffer's.
//! * **Vertex fetch**. The title's mesh and
//!   vertex programs fetch vertices themselves with typed-format loads
//!   (`tbuffer_load_format_*`): the format (8_8_8_8 unorm, 16_16 snorm,
//!   2_10_10_10 unorm, 8_8_8_8 and 16_16_16_16 uint...) is in the
//!   instruction, so the translation reads raw bytes and converts them
//!   itself. Their descriptors are built around a root SRV (stride 1, no
//!   record limit): the host binds the root SRV `t<slot>` above with the
//!   address the title sets, nothing more. The vertex index, the stride
//!   and the attribute offset are the shader's own arithmetic on data in
//!   that buffer (per-stream headers), not descriptor fields.
//! * **Buffer views in the heap** are declared by how the shader reads
//!   them: raw (ByteAddressBuffer) for dword loads and stores, atomics and
//!   typed-format loads without an index; structured with the used-resource
//!   entry's stride when indexed; typed with four 32-bit float channels for
//!   `buffer_load_format_*` and `buffer_store_format_*`. The host's view at
//!   that index must be of that kind and start at the console descriptor's
//!   base address (raw: `R32_TYPELESS` with the raw flag), whatever kind the
//!   title's view description says. Typed-format loads from heap
//!   descriptors (1,024 world compute programs, ray-tracing material
//!   resolves) read raw views this way.
//!
//! * **Texture atomics** use a scalar integer UAV. The host binds R32_UINT
//!   for 32-bit operations and R32G32_UINT for 64-bit operations. The latter
//!   require SM 6.6 atomic support on typed and descriptor-heap resources.
//!
//! Entry points: [`translate`] (container bytes as the title passes them
//! at pipeline creation → [`HostShader`]), [`emit`] (the same with the
//! earlier stages already run). The root constants of each stage must
//! cover [`HostShader::user_data_dwords`]. Stability: these types and the
//! binding scheme are what pipeline creation builds on; changes are
//! announced.
//! * **Signatures** as the console container has them (same semantics,
//!   registers and masks), so the input layout and stage linking are the
//!   title's; pixel outputs are plain 32-bit values.
//! * **Mesh shaders** ([`HwStage::Ms`], `ms_6_6`): user data and
//!   descriptors as above (the root constants visible to the mesh stage);
//!   the pipeline is a mesh pipeline (pipeline-state stream, no input
//!   layout) with the title's pixel shader. The thread group is the
//!   console's in lanes (`[numthreads]` in the DXIL), the vertex and
//!   primitive maxima its own, triangles only, no wave size required. The
//!   console numbers groups in x only: the draw path passes the title's
//!   count as `DispatchMesh(x, 1, 1)`. Per-primitive outputs (`PSG1`) are
//!   the console's, without `SV_PrimitiveID` and `SV_CullPrimitive` (the
//!   console never exports them).
//! * **Rectangle lists** ([`rect_list_gs`], `gs_6_6`): the console draws a
//!   rectangle from three vertices; the host has no such topology. A
//!   pipeline the title makes for rectangles (topology type 19) gets a
//!   geometry shader of ours between the translated vertex and pixel
//!   shaders and draws triangle lists with the title's own vertex counts.
//!   It binds nothing.

mod alike;
mod bitcode;
/// Typed buffer accesses run on the host GPU (normalized codes, d16 data).
#[cfg(test)]
mod buffer_tests;
pub(crate) mod by_hash;
pub(crate) mod hit_cells;
#[cfg(all(test, windows))]
mod reference_tests;
pub use by_hash::{code_key, rules_for};
mod container;
mod counted;
mod f16native;
pub mod handed;
mod held;
#[cfg(any(feature = "host", all(test, windows)))]
pub mod host;
mod interphigh;
mod joined;
mod lower;
mod made;
mod own_bits;
mod postfx;
mod rect;
pub mod renderer;
mod sampler;
mod shader;
pub mod sites;
mod threading;
pub mod validator;
mod wave;
mod young_light;

use crate::dxbc::{Container, FourCC};
use crate::native::{HwStage, NativeProgram, RootType};
use crate::{ShaderError, io, ir, resource, structure};

pub use interphigh::{
    InterpHigh, interp_high_half, interp_high_half_setting, summary as interp_high_half_summary,
};
pub use lower::{
    STRUCTURE_CHECK_DWORDS, host_nvidia, host_uses_wave32, set_host_max_wave, set_host_nvidia,
    structure_check,
};
pub use rect::rect_list_gs;
pub use renderer::as_renderer_form;
pub use sampler::StaticSampler;
pub use shader::{
    BYTES_IN_HEAP, CONSTANTS_IN_HEAP, CONSTANTS_REACH, MEMORY_FAULTS, MEMORY_PAGES,
    PROMOTED_CBV_BASE, PROMOTED_CBV_MOST, PROMOTED_IMAGE_BASE, PROMOTED_IMAGE_MOST,
    PROMOTED_UAV_BASE, PROMOTED_UAV_MOST, ROOT_CBV_SPACE, SAMPLER_SPACE, SLOT_FAULTS, SLOT_MEMORY,
    SLOT_SHIFTS, SLOT_STRIDES, SLOT_STRIDES_COUNT, SLOT_TABLES, USER_DATA_SPACE, USER_GROUP_BASE,
    USER_MEMORY_BASE, USER_PROMOTED_SHIFTS, USER_PROMOTED_SLOT, USER_QUAD_MASK, USER_VIEW_ADDRESS,
    USER_VIEW_BIAS, USER_ZERO, VIEW_INTEGER, VIEW_SIGNED, VIEW_STRIDE_BITS, heap_view_slot,
    set_view_heap_limit, set_view_title_limit, view_heap_limit, view_title_limit,
};
pub use shader::{LOOP_REPORT_ENTRIES, loop_report_read, loop_report_slot};

/// The loop limit without an override: 2^20.
pub const DEFAULT_LOOP_LIMIT: u32 = lower::LOOP_LIMIT;

/// The iteration count after which a translated loop is left, per lane and
/// per entry into the loop: [`DEFAULT_LOOP_LIMIT`].
///
/// With the `diagnostics` feature, `TEMPO_SHADER_LOOP_LIMIT` (decimal or
/// `0x` hex, at least 1) sets it instead. A loop that hits the limit in
/// every lane of a full-screen pass still runs for seconds (2^20 times a
/// 4K screen is about 10^13 iterations); a much lower limit shows whether
/// such loops are what makes a frame slow. The value is part of the
/// translation, so the shader cache must key on it (`tempo-gpu`'s does).
pub fn loop_limit() -> u32 {
    static LIMIT: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        if cfg!(feature = "diagnostics") {
            parse_loop_limit(std::env::var("TEMPO_SHADER_LOOP_LIMIT").ok().as_deref())
        } else {
            lower::LOOP_LIMIT
        }
    })
}

/// Whether a lane stopped by the iteration limit ([`loop_limit`]) says so:
/// with the `diagnostics` feature and `TEMPO_LOOP_REPORT` set (not `0`),
/// the back edge that stops it stores the program's hash and the loop
/// header's console offset into the host's report buffer
/// ([`loop_report_slot`], `shader::Shader::report_loop`), and the host says
/// each loop once (`tempo-gpu`'s `loopreport`). So one run names every
/// program whose loop ends at the limit and not by its own test: a
/// translation that does not end (a value two host waves do not share), or
/// a count read from data the host has not got. The store changes the
/// translation, so the switch is part of the shader cache's key
/// ([`crate::SWITCHES`]); a pixel program with it writes a view, which the
/// card may run without early depth tests.
pub fn loop_report() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| cfg!(feature = "diagnostics") && tempo_switch::flag!("TEMPO_LOOP_REPORT"))
}

/// Whether this process runs under Wine (ntdll exports `wine_get_version`), as `tempo-gpu`'s
/// `host::on_wine` tells: the AMD switches below were measured on Windows only.
fn on_wine() -> bool {
    static WINE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WINE.get_or_init(|| {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
            // SAFETY: plain lookups in ntdll, always loaded.
            unsafe {
                let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
                !ntdll.is_null()
                    && GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()).is_some()
            }
        }
        #[cfg(not(windows))]
        {
            false
        }
    })
}

/// AMD's PCI vendor id.
const AMD: u32 = 0x1002;

/// The host GPU's PCI vendor id (0x1002 AMD, 0x10DE NVIDIA, 0x8086 Intel; 0 not known): set by
/// `tempo-gpu` when the host device is made, before the first translation.
static HOST_VENDOR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Tells the translator the host GPU's PCI vendor id, for the AMD switches below.
pub fn set_host_vendor(id: u32) {
    HOST_VENDOR.store(id, std::sync::atomic::Ordering::Relaxed);
}

/// The default of a switch for AMD's D3D12 shader compiler: what is asked (`1` / `0`), else on
/// where the host GPU is AMD's on Windows (never measured under vkd3d-proton), off elsewhere.
fn amd_default(asked: Option<bool>, vendor: u32, wine: bool) -> bool {
    asked.unwrap_or(vendor == AMD && !wine)
}

/// A switch for AMD's compiler ([`amd_default`]); `asked` keeps what the environment says.
fn amd_switch(asked: &std::sync::OnceLock<Option<bool>>, name: &str) -> bool {
    let asked = *asked.get_or_init(
        || match std::env::var(name).ok().as_deref().map(str::trim) {
            Some("1") => Some(true),
            Some("0") => Some(false),
            _ => None,
        },
    );
    amd_default(
        asked,
        HOST_VENDOR.load(std::sync::atomic::Ordering::Relaxed),
        on_wine(),
    )
}

/// `TEMPO_JOIN_EDGES`: empty edge blocks are left out of the module
/// ([`bitcode::Module::skip_empty_edges`]), so that a loop whose exits all lead to one join
/// has one exit block, as DXC's code has, not one empty block per exit, which the AMD
/// compiler joined behind per-lane flags (CS 8cb27ccf 144 -> 72 VGPRs, 57724872 96 -> 45).
/// Exact: no instruction moves. On by default on AMD cards on Windows (measured on an RX
/// 7900 XT; [`amd_default`]); `0` / `1` say otherwise. Part of the translation: the shader
/// cache keys on it. Ported from cool_fox 1e316adbe (homie amd-test ca64b8f7f).
pub fn join_edges() -> bool {
    static ASKED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    amd_switch(&ASKED, "TEMPO_JOIN_EDGES")
}

/// `TEMPO_MAD64_CARRY_DWORDS`: the carry out of `v_mad_u64_u32` (`r < c` unsigned, `r` the low
/// 64 bits of `a * b + c`) compared dword by dword, high first. As one 64-bit compare AMD's
/// D3D12 compiler answered wrong where the addend shares a register with the second factor
/// (124 of 324 cases on an RX 7900 XT; WARP is right either way). Exact on every host; on by
/// default on AMD cards ([`amd_default`]). Ported from DILIH 79c0c93f9.
pub fn mad64_carry_dwords() -> bool {
    static ASKED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    amd_switch(&ASKED, "TEMPO_MAD64_CARRY_DWORDS")
}

/// `TEMPO_I64_COMPARE_DWORDS`: `v_cmp_*_u64`/`_i64` compared dword by dword (the high dwords
/// decide, equal ones leave it to the low dwords, unsigned), not as one 64-bit compare, which
/// AMD's D3D12 compiler orders as if the dwords were swapped when the operands share a dword
/// (an RX 9070, a gfx1036 iGPU and an R9700; WARP and NVIDIA are right). Exact on every host;
/// on by default on AMD cards ([`amd_default`]). Ported from tomasoft/larp 1c7f13e89 (Tom
/// Stefanou).
pub fn i64_compare_dwords() -> bool {
    static ASKED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    amd_switch(&ASKED, "TEMPO_I64_COMPARE_DWORDS")
}

/// `TEMPO_BVH_FENCES`: in the console's ray-tracing structure builder (the programs that read a
/// spilled user-data table, `crate::spill::is_spilled`), a device memory fence before each
/// buffer or global atomic, so the node writes before it are seen by other groups first. On by
/// default on AMD cards ([`amd_default`]; Belobug's AMD fork 72e748ea, Darner
/// `builder_fences`, homie amd-test 63a8adf4b).
pub fn bvh_fences() -> bool {
    static ASKED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    amd_switch(&ASKED, "TEMPO_BVH_FENCES")
}

#[cfg(test)]
#[test]
fn amd_switches_default_on_amd_windows_only() {
    assert!(amd_default(None, AMD, false));
    assert!(!amd_default(None, AMD, true));
    assert!(!amd_default(None, 0x10DE, false));
    assert!(!amd_default(None, 0x8086, false));
    assert!(!amd_default(None, 0, false));
    assert!(amd_default(Some(true), 0x10DE, false));
    assert!(!amd_default(Some(false), AMD, false));
}

/// The clean-up passes that run over a translated program before it is
/// written (`bitcode::opt`): a set of that module's pass bits. Every pass
/// is exact, so the switch is for telling a translator fault from a
/// clean-up fault, and for measuring what the clean-up is worth.
/// `TEMPO_SHADER_OPT`:
/// - unset: every pass; on an AMD host every pass but the two that are not
///   exact, 2097152 and 4194304 ([`passes_for`]).
/// - `0`: none (the module as the lowering made it).
/// - a number (decimal or `0x` hex): those passes; 1 dead code, 2 constants
///   and identities, 4 one instruction for one value, 8 what a branch taken
///   says about its condition, 16 one read for one place within a block,
///   32 a first-lane read of two host waves without the round that asks
///   which half has a lane (where every lane has one).
///   64 one read for one place of a buffer the program cannot change,
///   over the blocks above it, 128 a clamp, mask or test of wrapping the
///   bounds of an integer make needless, and one cast for a chain of
///   integer casts, 256 what a loop computes the same each time round out
///   of it, and the draw's heap handles and host table reads made once,
///   above every place they are made, 512 a pixel program's inputs read
///   where their uses meet, and values sunk, made again and reads started
///   early where a thread holds many values (register pressure), 4096
///   reads of a raw view next to each other as one wider read, constant
///   reads of one row as one, and a view's shift added as
///   `UMax(offset, offset + shift)`, 8192 one raw read of a read-only view
///   for one place over the blocks above it while no path between writes,
///   32768 the passes run as the program's profile says (the table by
///   hash, `TEMPO_SHADER_PROFILES`, or by how many values its threads
///   hold at once), 1024 bitfield, lane-count, first-lane, quad and vote
///   idioms as the host's own instructions and float bits kept floats from
///   join to join, 2048 selects, branches and blocks that guard what their
///   uses already guard, the exact integer folds, and a compute program's
///   private work gated by the lanes that take it, 16384 the reads of
///   another lane's value, turns of a loop and barriers that what the
///   lanes of a wave share makes needless, 65536 float maxima, minima and
///   multiply-adds folded where the fold holds for every operand, 131072
///   what a branch taken says about a select of bits and about the two
///   terms of an `or` (with 8), 262144 a float class test with a constant
///   mask as the host's test of a special float or a compare of the bits,
///   524288 reads through views taken from the heap joined by the terms of
///   their address (with 4096),
///   1048576 the outputs each input of a vertex or pixel program reaches in
///   its view-id state and `PSV0` part, not every output for every input,
///   2097152 a legacy product as the host's plain product where neither
///   factor comes straight from a division, a reciprocal root, a logarithm
///   or a power of two, and, in a program that tests float classes, where
///   no such test and no position or depth is computed from it (not exact
///   where a factor is not finite by another way), 4194304 fast float math:
///   float arithmetic flagged `fast`, float identities folded, a product and
///   a sum as one multiply-add, maxima and minima without the test of two
///   zeros and a half narrowed by the host's own conversion, all but the
///   folds kept away from what a position, a depth or a float class test is
///   computed from (not exact in a zero's sign, a last place, and what an
///   infinity or a NaN gives).
///
/// Part of the translation: the shader cache keys on it (`tempo-gpu`'s
/// does).
pub fn shader_opt() -> u32 {
    static PASSES: std::sync::OnceLock<(u32, bool)> = std::sync::OnceLock::new();
    let (all, asked) =
        *PASSES.get_or_init(|| parse_shader_opt(std::env::var("TEMPO_SHADER_OPT").ok().as_deref()));
    let all = passes_for(
        all,
        asked,
        HOST_VENDOR.load(std::sync::atomic::Ordering::Relaxed),
    );
    // The tests compare a translation with what the hardware computes, bit
    // for bit: fast float math is off in them unless one asks ([`with_fast`]).
    #[cfg(test)]
    let all = if TEST_FAST.get() {
        all
    } else {
        all & !bitcode::opt::FAST
    };
    // A program [`by_hash`]'s `OPT_PASSES` names: held to its entry's passes too.
    match by_hash::opt_passes_of(by_hash::current_hash()) {
        Some(passes) => all & passes,
        None => all,
    }
}

#[cfg(test)]
thread_local! {
    /// [`with_fast`].
    static TEST_FAST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// For a test: runs `f` with fast float math (`bitcode::opt::FAST`) as
/// `TEMPO_SHADER_OPT` has it, on by default, on this thread.
#[cfg(test)]
pub(crate) fn with_fast<R>(f: impl FnOnce() -> R) -> R {
    let before = TEST_FAST.replace(true);
    let r = f();
    TEST_FAST.set(before);
    r
}

/// `TEMPO_SHADER_OPT`'s value, and whether it gave one; every pass when it
/// is unset or unreadable.
fn parse_shader_opt(value: Option<&str>) -> (u32, bool) {
    let parsed = value
        .map(str::trim)
        .and_then(|v| match v.strip_prefix("0x") {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => v.parse().ok(),
        });
    (
        parsed.map_or(bitcode::opt::ALL, |n| n & bitcode::opt::ALL),
        parsed.is_some(),
    )
}

/// The passes that run on a host whose GPU is `vendor`'s, of `all` that
/// `TEMPO_SHADER_OPT` gives (`asked`: it named them). On an AMD host the two
/// passes that are not exact, the plain legacy product and fast float math,
/// are off unless asked for: vodka found that fast math there spreads NaNs
/// and infinities through the indirect lighting (its `shader_passes`, adapted
/// from VGLALALA/vodka-rdna 91aa79c), and neither was run on such a card
/// here. Known once the host device is made, as the shader cache's key is.
fn passes_for(all: u32, asked: bool, vendor: u32) -> u32 {
    if vendor == AMD && !asked {
        all & !(bitcode::opt::MUL | bitcode::opt::FAST)
    } else {
        all
    }
}

#[cfg(test)]
#[test]
fn the_inexact_float_passes_are_off_on_an_amd_host_unless_asked_for() {
    use bitcode::opt::{ALL, FAST, MUL};
    assert_eq!(parse_shader_opt(None), (ALL, false));
    assert_eq!(parse_shader_opt(Some("junk")), (ALL, false));
    assert_eq!(parse_shader_opt(Some("0x400000")), (FAST, true));
    assert_eq!(passes_for(ALL, false, 0x10de), ALL);
    assert_eq!(passes_for(ALL, false, 0), ALL);
    assert_eq!(passes_for(ALL, false, AMD), ALL & !(MUL | FAST));
    assert_eq!(passes_for(ALL, true, AMD), ALL);
}

/// `TEMPO_SHADER_LOOP_LIMIT`'s value; the default when it is unset,
/// unreadable or 0.
fn parse_loop_limit(value: Option<&str>) -> u32 {
    let parsed = value
        .map(str::trim)
        .and_then(|v| match v.strip_prefix("0x") {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => v.parse().ok(),
        });
    match parsed {
        Some(n) if n > 0 => n,
        _ => lower::LOOP_LIMIT,
    }
}

/// The digest D3D12 checks in a DXBC container's header (bytes 4..20): the
/// hash of the container's bytes from 20 on, as translations carry it
/// (`container::hash`). For containers made elsewhere (shader replacement).
pub fn container_digest(container: &[u8]) -> [u8; 16] {
    container::hash(container.get(20..).unwrap_or_default())
}

/// A translated shader and what the host binds for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostShader {
    pub stage: HwStage,
    /// The DXIL container, hashed as D3D12 expects.
    pub dxil: Vec<u8>,
    /// The user-data dwords the shader reads.
    pub user_data: Vec<UserData>,
    /// Immediate samplers: the four sampler words of `s<n>`.
    pub samplers: Vec<[u32; 4]>,
    /// The same samplers decoded, `s<n>` at position n: the static sampler
    /// descriptions the host's root signature declares.
    pub static_samplers: Vec<StaticSampler>,
    /// Root CBVs the shader reads: root parameter indices, each bound as
    /// `b<index>` in [`ROOT_CBV_SPACE`].
    pub root_cbvs: Vec<u8>,
    /// Root SRVs (raw buffers) the shader reads: `t<index>` in
    /// [`ROOT_CBV_SPACE`].
    pub root_srvs: Vec<u8>,
    /// Root UAVs (raw buffers) the shader reads or writes: `u<index>` in
    /// [`ROOT_CBV_SPACE`].
    pub root_uavs: Vec<u8>,
    /// Heap descriptors that can be selected from root state at bind time.
    pub root_indexed_views: Vec<crate::resource::RootIndexedView>,
    /// Table descriptors (root parameter, dword in the table), in order,
    /// whose buffer the shader moves sixteen bits a channel through as
    /// unsigned integers, through an unsigned handle: every access through
    /// the place is a d16
    /// typed access (`buffer_load_format_d16_*`, `buffer_store_format_d16_*`)
    /// or a format load whose result the code reads only as halves, and the
    /// program picks nothing from that table at run time. On the console
    /// those 16 bits move as they are through a 16-bit integer view (the
    /// title's `R16G16B16A16_UINT` and `R16_UINT` buffers) and a 16-bit
    /// float one alike; an unsigned view carries them unchanged, and the
    /// host shows a 16-bit float or signed buffer view at these places as
    /// the unsigned format of the same layout.
    pub half_views: Vec<(u8, u32)>,
    /// The accesses lowered so, for the log.
    pub half_accesses: u32,
    /// A console wave64 compute program run as two host waves of 32 that meet at a group
    /// barrier around its LDS accesses (`lower::Lower::split_lds`): the meetings made, and
    /// those left out where no LDS write can lie since the halves last met
    /// (`lower::lds_left_out`). Zero for every other program.
    pub lds_meetings: [u32; 2],
    /// The tables' constant views the program reads, each one it loads from
    /// a fixed place in a table ([`SLOT_TABLES`]): root parameter, dword of
    /// the view in its table, the end of the bytes it reads there at
    /// offsets fixed in its code, and the number of its reads at offsets
    /// the code computes. For the host's diagnostics: the reads past a
    /// view's size.
    pub constant_reads: Vec<(u8, u32, u32, u32)>,
    /// The table entries (root parameter, entry) whose dword the program
    /// takes as a view's heap slot alone: it reads the view's descriptor as
    /// numbers (its size), reads or writes the view through a handle that
    /// is no raw shader view's, or (for the programs
    /// `by_hash::BOUNDED_SCALAR_READS` names) needs its bounds for a scalar
    /// buffer read at an offset the code computes. With
    /// [`EVERY_ENTRY`] for the entry: any entry of the table (it reaches
    /// the table for such a use at a place its code does not fix). At
    /// every other entry the host may name a buffer view's bytes where they
    /// lie in place of a view ([`BYTES_IN_HEAP`]): the program makes only
    /// raw handles of it, which take the dword either way, or none.
    pub slot_views: Vec<(u8, u32)>,
    /// The tables' views the program reads through root CBVs of their own
    /// ([`PROMOTED_CBV_BASE`] on, among [`Self::root_cbvs`]), each only by
    /// scalar loads at offsets its code fixes: constant views, and buffer
    /// views it reads as constants. The host binds each on the 256 bytes
    /// before the card address of the bytes the view's descriptor names, with
    /// the rows it begins early by in [`USER_PROMOTED_SHIFTS`], and at least
    /// [`PromotedCbv::reach`] bytes from the view's start it may read: a root
    /// CBV has no bounds.
    pub promoted_cbvs: Vec<PromotedCbv>,
    /// The tables' images the program reads through one-view tables of their
    /// own ([`PROMOTED_IMAGE_BASE`] on, among [`Self::root_srvs`]): the host
    /// points each at the heap slot the word of its entry in the stage's list
    /// names ([`SLOT_TABLES`]). Where that slot is a user-data dword instead
    /// ([`USER_PROMOTED_SLOT`]) there is no such table: it is not among
    /// [`Self::root_srvs`].
    pub promoted_images: Vec<PromotedImage>,
    /// The tables' texture UAVs the program reads and writes through one-view
    /// tables of their own ([`PROMOTED_UAV_BASE`] on, among
    /// [`Self::root_uavs`]), likewise.
    pub promoted_uavs: Vec<PromotedImage>,
    /// How [`emit`] took the program, for `translate --list`. Not kept by the shader cache.
    pub form: Form,
}

/// How [`emit`] took a program: which of its forms translated, how the console's waves sit
/// in the host's, and where a value of the console's whole wave was taken over a host wave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Form {
    /// The form [`emit_forms`] returned: "as is" for the program as it is, else the name of
    /// the form tried ("" where `emit` was not the way).
    pub name: &'static str,
    /// How the console's waves sit in the host's: "console waves" (the host's waves are the
    /// console's), "host waves" (a console wave64 program that declares no wave size, in
    /// whatever waves the host makes), "halves" (a console wave64 in two host waves of 32 that exchange
    /// nothing), "halves exchanging" (the two exchange through group memory), "halves,
    /// local" (each a wave of its own where the program's wave values are the allocation
    /// idiom's), "halves, local, any" (each a wave of its own whatever the values), "one host
    /// wave" (a group of 32 threads or fewer), "lane pairs" (two console lanes per host
    /// thread).
    pub layout: &'static str,
    /// The wave size the translation requires of the host, if any.
    pub wave: Option<u32>,
    /// The cross-lane instructions (console offsets) whose value was taken over the host
    /// wave where the console's is over its whole wave of 64, with what was taken.
    pub per_host_wave: Vec<(usize, &'static str)>,
    /// The loops that count their passes against the iteration limit (`lower::LOOP_LIMIT`),
    /// by the console offset of their header: those whose end the code does not state.
    pub limited: Vec<usize>,
    /// The regions only the group's first thread runs, alone in its console wave, lowered as
    /// that thread's own branch (`lower::first_thread_regions`), by the console offset of
    /// their first block.
    pub first_thread: Vec<usize>,
}

/// The entry of [`HostShader::slot_views`] that stands for every entry of
/// its table.
pub const EVERY_ENTRY: u32 = u32::MAX;

impl HostShader {
    /// Size of the user-data buffer the shader declares, in dwords (a
    /// multiple of 4; 0 when it reads none). Root constants must cover it.
    /// The root signature dwords the host spends on the stage
    /// ([`root_dwords`]).
    pub fn root_dwords(&self) -> u32 {
        root_dwords(
            &self.user_data,
            &self.root_cbvs,
            &self.root_srvs,
            &self.root_uavs,
        )
    }

    pub fn user_data_dwords(&self) -> u32 {
        let n = self
            .user_data
            .iter()
            .map(|u| u.index + 1)
            .max()
            .unwrap_or(0);
        n.next_multiple_of(4)
    }
}

/// The root signature dwords a stage may take with tables' constant views
/// read through root CBVs of their own ([`HostShader::promoted_cbvs`]): the
/// whole 64 for a compute pipeline, which has the one stage; a graphics
/// pipeline's pixel stage and its vertex or mesh stage share the 64 as 36
/// and 28 (vodka's split). A stage that takes more without them reads none
/// so.
pub fn root_budget(stage: HwStage) -> u32 {
    match stage {
        HwStage::Cs => 64,
        HwStage::Ps => 36,
        HwStage::Vs | HwStage::Ms => 28,
        _ => 0,
    }
}

/// The root signature dwords the host spends on a translated stage with
/// this user data and these root views (`tempo-gpu` `pipeline::host`): its
/// user data's root constants; two for each root descriptor, one for each
/// one-view table (the lists, the promoted images and texture UAVs, the
/// title's root UAVs). Our UAVs (from
/// [`sites::SLOT_RTAS`] on) are counted as root descriptors, which most of
/// them are.
pub fn root_dwords(user_data: &[UserData], cbvs: &[u8], srvs: &[u8], uavs: &[u8]) -> u32 {
    let user = user_data.iter().map(|u| u.index + 1).max().unwrap_or(0);
    let srvs: u32 = srvs
        .iter()
        .map(|&s| {
            if s == SLOT_TABLES || is_promoted_image(s) {
                1
            } else {
                2
            }
        })
        .sum();
    let uavs: u32 = uavs
        .iter()
        .map(|&s| if s >= sites::SLOT_RTAS { 2 } else { 1 })
        .sum();
    user.next_multiple_of(4) + 2 * cbvs.len() as u32 + srvs + uavs
}

/// A table's view read through a root CBV ([`HostShader::promoted_cbvs`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromotedCbv {
    /// The root CBV's register (in [`ROOT_CBV_SPACE`]).
    pub register: u8,
    /// The view's place: the table's root parameter and its entry (of
    /// eight dwords) in the table.
    pub slot: u8,
    pub entry: u32,
    /// The end of the bytes the code reads of it.
    pub reach: u32,
    /// Whether its binding may begin early ([`USER_PROMOTED_SHIFTS`]); else
    /// it begins at the view's bytes, which are on 256 bytes or copied.
    pub early: bool,
}

/// A table's image (or texture UAV) read through a one-view table of its
/// own ([`HostShader::promoted_images`], [`HostShader::promoted_uavs`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromotedImage {
    /// The table's register (`t<register>`, or `u<register>` for a UAV, in
    /// [`ROOT_CBV_SPACE`]).
    pub register: u8,
    /// The image's place: the table's root parameter and its entry (of
    /// eight dwords) in the table.
    pub slot: u8,
    pub entry: u32,
}

/// Whether root SRV `slot` is a promoted image's one-view table
/// ([`PROMOTED_IMAGE_BASE`]).
pub fn is_promoted_image(slot: u8) -> bool {
    (PROMOTED_IMAGE_BASE..PROMOTED_IMAGE_BASE + PROMOTED_IMAGE_MOST).contains(&slot)
}

/// Whether root UAV `slot` is a promoted texture UAV's one-view table
/// ([`PROMOTED_UAV_BASE`]).
pub fn is_promoted_uav(slot: u8) -> bool {
    (PROMOTED_UAV_BASE..PROMOTED_UAV_BASE + PROMOTED_UAV_MOST).contains(&slot)
}

/// One dword of user data and the root parameter that fills it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UserData {
    /// Dword in the user-data buffer (the console's user-data index).
    pub index: u32,
    /// Root parameter index in the title's root signature.
    pub slot: u8,
    /// `Constants` or `Table` (see the module notes for the value).
    pub root: RootType,
    /// Dword within the parameter.
    pub dword: u32,
}

/// Translates the vertex, pixel, compute or mesh program of a console
/// shader container.
pub fn translate(container: &[u8]) -> Result<HostShader, ShaderError> {
    let _zone = tempo_tracy::zone!("shader: translate");
    let c = Container::parse(container)?;
    let native = translated_program(&c)?;
    let p = crate::spill::build(&native)?;
    // Host ray queries in place of listed structure walks ([`sites`]); as before if that
    // form does not translate.
    if let Some(q) = sites::substituted(&c, &native, &p) {
        match sites::with_own_lanes(&c, || translate_built(&c, &native, &q)) {
            Ok(shader) => return Ok(shader),
            Err(e) => sites::note(
                by_hash::hash(&c),
                &format!("translated with its walks: {e}"),
            ),
        }
    }
    translate_built(&c, &native, &p)
}

/// [`translate`] of a pixel program's container, as the variant that takes the
/// quad sample mask: the program begins by killing every pixel whose bit of the
/// [`USER_QUAD_MASK`] dword is clear, and is depth-tested after it runs
/// (`lower::with_quad_mask`). Programs of other stages translate as by [`translate`].
pub fn translate_quad_masked(container: &[u8]) -> Result<HostShader, ShaderError> {
    lower::with_quad_mask(|| translate(container))
}

/// Whether the program whose hash is `hash` (the first 8 bytes of its
/// container's BLAKE3, big-endian) has a Ray Reconstruction variant
/// ([`translate_rr_variant`]).
pub fn has_rr_variant(hash: u64) -> bool {
    by_hash::rr_variant_of(hash) != by_hash::RrReflections::default()
}

pub use by_hash::RrSignal;
pub use joined::{GROUPS as JOINED_GROUPS, as_joined, has_joined};

/// The ray-traced signal the program whose hash is `hash` denoises, if it is
/// one whose denoiser can be held back while DLSS Ray Reconstruction denoises:
/// by a variant of its translation ([`has_rr_variant`]), or by leaving its
/// dispatches out ([`RrSignal::left_out`]).
pub fn rr_signal_of(hash: u64) -> Option<RrSignal> {
    by_hash::rr_signal_of(hash)
}

/// [`translate`] of a container as its Ray Reconstruction variant: a temporal
/// resolve of the title's ray-traced reflections ([`has_rr_variant`]: the
/// opaque ones' and the glass's)
/// with its history held to fewer frames, for the frames DLSS Ray
/// Reconstruction denoises (`bitcode::opt`'s `rr_reflections`,
/// `docs/notes/rt-reflection-denoiser.md`). Any other program translates as by
/// [`translate`].
pub fn translate_rr_variant(container: &[u8]) -> Result<HostShader, ShaderError> {
    as_rr_variant(|| translate(container))
}

/// Runs `f` (a [`translate`] or [`emit`]) as the translation of a program's Ray
/// Reconstruction variant ([`translate_rr_variant`]).
pub fn as_rr_variant<R>(f: impl FnOnce() -> R) -> R {
    by_hash::as_rr_variant(f)
}

/// Runs `f` (a [`translate`] or [`emit`]) with no table view or image read
/// through a binding of its own (`lower::without_promotion`): the
/// translation's user data and root views are those it had before promoted
/// bindings, which a replacement made against them reads.
pub fn without_promotion<R>(f: impl FnOnce() -> R) -> R {
    lower::without_promotion(f)
}

/// The pixel stage of the quad mask variant of a pipeline that has none (depth or
/// stencil only): it reads the position the first stage writes (`first`, its
/// translation's container, at the same row of its signature), kills the pixels
/// whose bit of the [`USER_QUAD_MASK`] dword is clear and writes no target.
pub fn quad_mask_ps(first: &[u8]) -> Result<HostShader, ShaderError> {
    let c = Container::parse(first)?;
    let outputs = match c.part(FourCC::OSG1) {
        Some(part) => signature(part.data)?,
        None => Vec::new(),
    };
    let mut position = outputs
        .into_iter()
        .find(|e| e.kind == 3)
        .ok_or(ShaderError::Malformed(
            "a first stage that writes no position",
        ))?;
    position.interp = 4;
    position.usage = 0;
    let mut s = shader::Shader::new(true);
    s.inputs = vec![position];
    let b = s.entry;
    let h = s.user_data_handle();
    s.user_data = 1;
    let row = s.m.i32(0);
    let r = s.op(
        b,
        "cbufferLoadLegacy.i32",
        bitcode::Attr::ReadOnly,
        s.t.cbuf_ret,
        59,
        &[h, row],
    );
    let mask = s.m.extract(b, r, 0);
    s.kill_by_quad_mask(b, 0, mask);
    s.m.terminate(b, bitcode::Term::Ret);
    Ok(HostShader {
        stage: HwStage::Ps,
        dxil: s.finish(),
        user_data: vec![UserData {
            index: 0,
            slot: 0,
            root: RootType::Other(USER_QUAD_MASK),
            dword: 0,
        }],
        samplers: Vec::new(),
        static_samplers: Vec::new(),
        root_cbvs: Vec::new(),
        root_srvs: Vec::new(),
        root_uavs: Vec::new(),
        root_indexed_views: Vec::new(),
        half_views: Vec::new(),
        half_accesses: 0,
        constant_reads: Vec::new(),
        slot_views: Vec::new(),
        promoted_cbvs: Vec::new(),
        promoted_images: Vec::new(),
        promoted_uavs: Vec::new(),
        lds_meetings: [0; 2],
        form: Form::default(),
    })
}

/// The program of `c` that [`translate`] translates: its vertex, pixel, compute or mesh
/// program.
fn translated_program(c: &Container) -> Result<NativeProgram, ShaderError> {
    let dxil = c
        .part(FourCC::DXIL)
        .ok_or(ShaderError::Malformed("no DXIL part"))?;
    let mut native = crate::native_programs(dxil.data)?
        .into_iter()
        .find(|p| {
            matches!(
                p.stage,
                HwStage::Vs | HwStage::Ps | HwStage::Cs | HwStage::Ms
            )
        })
        .ok_or(ShaderError::Unsupported {
            offset: 0,
            what: "a container without a vertex, pixel, compute or mesh program",
        })?;
    native.postfx = postfx::words_for(c.raw, &native);
    Ok(native)
}

/// Whether [`translate`] of `container` can differ between builds with and without the
/// `diagnostics` feature: in a diagnostics build, for a program with a site with a candidate body
/// in [`sites`]' table, which such a build counts ([`sites::counted`], for no other program).
/// The translation reads the feature nowhere else but in [`loop_limit`], whose value is a setting
/// of its own. The shader cache keys on it.
pub fn differs_by_diagnostics(container: &[u8]) -> bool {
    sites::counted()
        && Container::parse(container).is_ok_and(|c| sites::has_bodies(by_hash::hash(&c)))
}

/// [`translate`] of the program built. A pixel program whose killed lanes go on with their
/// quad ([`structure::live_quad_sources`]) and does not translate so is translated with them
/// leaving at the kill ([`structure::without_live_quads`]), as before they went on.
fn translate_built(
    c: &Container,
    native: &NativeProgram,
    p: &ir::Program,
) -> Result<HostShader, ShaderError> {
    FELL_BACK.with(|f| f.set(None));
    if native.stage != HwStage::Ps {
        // Whole-quad mode is a pixel program's: no other stage has a kill that goes on.
        return structure::without_live_quads(|| translate_structured(c, native, p));
    }
    match translate_structured(c, native, p) {
        Err(e) if !structure::live_quad_sources(p).is_empty() => {
            FELL_BACK.with(|f| f.set(Some(e)));
            structure::without_live_quads(|| translate_structured(c, native, p))
        }
        r => r,
    }
}

thread_local! {
    /// Why the last [`translate_built`] on this thread left its killed lanes leaving at the
    /// kill, if it did ([`live_quads_fell_back`]).
    static FELL_BACK: std::cell::Cell<Option<ShaderError>> = const { std::cell::Cell::new(None) };
}

/// Whether the last translation on this thread fell back to killed lanes leaving at the kill,
/// with the error of the attempt that had them go on; taken once.
pub fn live_quads_fell_back() -> Option<ShaderError> {
    FELL_BACK.take()
}

/// Of the last pixel program emitted on this thread ([`emit`]): whether the
/// host tests depth and stencil before it because the console does, and
/// whether because it has no effect the test could come after
/// (`TEMPO_EARLY_DEPTH`).
pub fn early_depth_lowered() -> [bool; 2] {
    shader::take_early_depth()
}

/// The instructions of the last program emitted on this thread ([`emit`])
/// after the clean-up, and its raw buffer loads among them.
pub fn size_emitted() -> [u32; 2] {
    shader::take_size()
}

/// Of the last program emitted on this thread ([`emit`]): the profile its
/// clean-up ran as (0 none: the profiles are off; 1 `Standard`, 2
/// `WideLoads`, 3 `Balanced`, 4 one named for the program), the most values
/// a thread held at once before the clean-up where the profile was chosen
/// by it, and after it where [`measure_pressure`] is on.
pub fn pressure_seen() -> [u32; 3] {
    shader::take_pressure()
}

/// Whether the clean-up also counts the values a thread holds at once when
/// it is done ([`pressure_seen`]): a walk of each module more, for a census.
pub fn measure_pressure(on: bool) {
    bitcode::opt::measure_pressure(on);
}

/// What the clean-up's integer bounds (`bitcode::opt::INT_RANGE`) did in
/// the last program emitted on this thread ([`emit`]): the instructions
/// whose value they gave (a clamp, mask, maximum or test of wrapping made
/// needless), and those made one cast or clamp for two.
pub fn int_range_done() -> [u32; 2] {
    shader::take_int_range()
}

/// `TEMPO_F16_MATH`: which programs do colour and light math in 16 bits
/// ([`bitcode::opt::half_math`]): `1` those that trace rays, `all` every one; `bold` and
/// `all-bold` as those, with the values no bound is known of as well. For a program, `rays` if it
/// traces them: `None` it does none, else whether it is bold.
fn half_math(rays: bool) -> Option<bool> {
    static WHICH: std::sync::OnceLock<Option<(bool, bool)>> = std::sync::OnceLock::new();
    let which = WHICH.get_or_init(|| {
        let v = std::env::var("TEMPO_F16_MATH").ok()?;
        match v.trim().to_ascii_lowercase().as_str() {
            "1" | "on" => Some((false, false)),
            "all" => Some((true, false)),
            "bold" => Some((false, true)),
            "all-bold" => Some((true, true)),
            _ => None,
        }
    });
    which.and_then(|(all, bold)| (all || rays).then_some(bold))
}

/// What `TEMPO_F16_MATH` did in the last program emitted on this thread
/// ([`emit`]): the float operations of the kinds it takes, those of them that go into a place, a
/// direction or a distance, those with no bound known, those done in 16 bits, and the conversions
/// that costs.
pub fn half_math_done() -> [u32; 5] {
    let h = bitcode::opt::half_math::take_halved();
    [h.floats, h.full, h.unbound, h.done, h.conversions]
}

/// The raw loads of 4 and of 2 dwords the last emission on this thread
/// ([`emit`]) made for scalar buffer loads (`TEMPO_SMEM_CHUNKS`).
pub fn smem_chunks_lowered() -> [u32; 2] {
    lower::take_smem_chunks()
}

/// The kills of the last emission on this thread ([`emit`]) whose branch a lane takes by its
/// quad ([`structure::live_quad_sources`]): those where a quad with no live lane leaves, and
/// those where every lane goes on (the kill sits where a quad's lanes may be apart).
pub fn live_quads_lowered() -> [u32; 2] {
    lower::take_live_quads()
}

/// The kills of `container`'s pixel program whose killed lanes go on with their quad
/// ([`structure::live_quad_sources`]): mask operations whose result an `s_wqm` reads and whose
/// SCC a branch reads. Zero for any other program, and for one that does not build.
pub fn live_quad_kills(container: &[u8]) -> usize {
    let Ok(c) = Container::parse(container) else {
        return 0;
    };
    let Ok(native) = translated_program(&c) else {
        return 0;
    };
    if native.stage != HwStage::Ps {
        return 0;
    }
    let Ok(p) = crate::spill::build(&native) else {
        return 0;
    };
    let sources = structure::live_quad_sources(&p);
    let read: std::collections::HashSet<_> = p
        .blocks
        .iter()
        .flat_map(|b| &b.insts)
        .filter(|i| i.name().starts_with("s_cbranch_scc"))
        .filter_map(|i| i.read(ir::Reg::Scc))
        .collect();
    p.blocks
        .iter()
        .flat_map(|b| &b.insts)
        .filter(|i| i.write(ir::Reg::Scc).is_some_and(|s| read.contains(&s)))
        .filter(|i| {
            i.writes
                .iter()
                .any(|&(r, v)| matches!(r, ir::Reg::S(_)) && sources.contains(&v))
        })
        .count()
}

/// The instructions of `container`'s program that read other lanes as the console's lanes:
/// [pixel reads within a quad, compute samples with implicit derivatives, `ds_bpermute_b32` in a
/// compute wave of 64] ([`lower::lane_reads`]). Zeros for a program that does not build.
pub fn lane_reads(container: &[u8]) -> [usize; 3] {
    let Ok(c) = Container::parse(container) else {
        return [0; 3];
    };
    let Ok(native) = translated_program(&c) else {
        return [0; 3];
    };
    let Ok(p) = crate::spill::build(&native) else {
        return [0; 3];
    };
    lower::lane_reads(&p, native.stage, native.wave64)
}

/// [`translate_built`] of one structurisation.
fn translate_structured(
    c: &Container,
    native: &NativeProgram,
    p: &ir::Program,
) -> Result<HostShader, ShaderError> {
    // Structurisation first: tracing per-lane descriptors needs it (its
    // failure is reported after the earlier stages').
    let st = structure::structure(p);
    let res = resource::track(p, &native.layout, native.stage, st.as_ref().ok())?;
    let io = io::raise(p, native)?;
    let st = st?;
    emit(c, native, p, &st, &io, &res)
}

/// Emits a program whose earlier stages already ran.
pub fn emit(
    c: &Container,
    native: &NativeProgram,
    p: &ir::Program,
    st: &structure::Structured,
    io: &io::Io,
    res: &resource::Resources,
) -> Result<HostShader, ShaderError> {
    let _zone = tempo_tracy::zone!("shader: emit");
    // `TEMPO_INTERP_HIGH_HALF` (report or 1): the program's f16 interpolations counted once.
    if interphigh::interp_high_half() != interphigh::InterpHigh::Off {
        interphigh::scan(by_hash::hash(c), native.stage, p);
    }
    ir::with_gone(by_hash::stripped_gone(c), || {
        let (rejoined, structured, tracked, raised);
        let (p, st, io, res) = if native.stage == HwStage::Cs
            && let Some(program) = ir::reconverge_entry_barrier(p)
        {
            rejoined = program;
            structured = structure::structure(&rejoined)?;
            tracked = resource::track(&rejoined, &native.layout, native.stage, Some(&structured))?;
            raised = io::raise(&rejoined, native)?;
            (&rejoined, &structured, &raised, &tracked)
        } else {
            (p, st, io, res)
        };
        match emit_forms(c, native, p, st, io, res) {
            // A descriptor only measured: once more with eight-dword loads taken for 2D
            // images ([`lower::with_measured_descriptors`]).
            Err(ShaderError::Unsupported { what, .. }) if what == lower::ONLY_DATA => {
                lower::with_measured_descriptors(|| emit_forms(c, native, p, st, io, res))
            }
            r => r,
        }
    })
}

/// [`emit`]: the forms tried.
fn emit_forms(
    c: &Container,
    native: &NativeProgram,
    p: &ir::Program,
    st: &structure::Structured,
    io: &io::Io,
    res: &resource::Resources,
) -> Result<HostShader, ShaderError> {
    // (what an earlier program's lowering on this thread left behind)
    lower::take_needs();
    lower::take_live_quads();
    // the rules of this one program, for every form of it tried below
    let _rules = by_hash::enter(by_hash::rules(c));
    let _hash = by_hash::enter_hash(by_hash::hash(c));
    // and its lowering details by its own hash ([`by_hash::Lowering`])
    let _lowering = by_hash::enter_lowering(by_hash::lowering(c));
    if let crate::native::StageIo::Cs(compute) = native.io {
        let wide = lower::escaping_execz_branches(p, st);
        if !wide.is_empty() {
            if native.wave64
                && host_uses_wave32()
                && compute.threads.iter().product::<u32>() > 64
                && wide.iter().any(|&block| block != 0)
                && lower::branch_regions(st, true).is_none_or(|regions| {
                    regions
                        .iter()
                        .any(|(_, region)| wide.iter().any(|&block| region[block]))
                })
            {
                return Err(ShaderError::Unsupported {
                    offset: 0,
                    what: "a split-wave scalar vote without group convergence",
                });
            }
            // (As in `widen`: in a group of several console waves no group barrier may stand
            // in a widened branch's region; an entry skip's barrier routed through both paths
            // (`ir::reconverge_entry_barrier`) is outside it.)
            let several_waves =
                compute.threads.iter().product::<u32>() > if native.wave64 { 64 } else { 32 };
            if several_waves && barrier_in_wide(p, st, &wide) {
                return Err(BARRIER_IN_WIDE);
            }
            let exact = structure::structure_wide(p, &wide)?;
            let tracked = resource::track(p, &native.layout, native.stage, Some(&exact))?;
            #[cfg(test)]
            WIDENED.set(wide.len());
            return named(
                "wave-wide scalar votes",
                emit_program(c, native, p, &exact, io, &tracked),
            );
        }
    }
    // A program named in [`by_hash`]: each host wave as a wave of its own, where its wave-wide
    // values are the allocation idiom's ([`lower::wave_local`]), before the form that has the
    // two host waves exchange them.
    if by_hash::rule(c) == Some(by_hash::Rule::LocalWaves)
        && native.stage == HwStage::Cs
        && native.wave64
        && host_uses_wave32()
        && lower::wave_local(p, st).is_ok()
    {
        let local = lower::with_local_waves(|| emit_program(c, native, p, st, io, res));
        if matches!(&local, Ok((_, wave)) if *wave != Some(64)) {
            return named("local waves (by hash)", local);
        }
    }
    let original = emit_program(c, native, p, st, io, res);
    // A console wave64 compute program on a host of 32-lane waves that
    // still needs 64 lanes, or whose cross-lane code sits where not every
    // lane runs: once more with its early-outs left out
    // ([`ir::without_early_outs`]), which is what usually keeps the whole
    // body from being a block every lane runs.
    let stuck = match &original {
        Ok((_, wave)) => *wave == Some(64),
        Err(ShaderError::Unsupported { what, .. }) => lower::needs_every_lane(what),
        Err(_) => false,
    };
    // (a mask with lanes elsewhere is only helped by the exact forms: not by each half-wave
    // on its own)
    let exact_only = matches!(&original, Err(ShaderError::Unsupported { what, .. }) if *what == lower::MASK_ELSEWHERE);
    if stuck && native.stage == HwStage::Cs && native.wave64 && host_uses_wave32() {
        let done = |r: &Result<(HostShader, Option<u32>), ShaderError>| matches!(r, Ok((_, wave)) if *wave != Some(64));
        // A program named in [`by_hash`]: as the console runs it, two console lanes to a
        // host thread ([`lane_pairs`]).
        if by_hash::rule(c) == Some(by_hash::Rule::LanePairs) {
            let paired = lane_pairs(c, native, p);
            if done(&paired) {
                return named("lane pairs (by hash)", paired);
            }
        }
        // Each host wave as a wave of its own (`lower::with_local_waves`),
        // for programs still stopped where not every lane runs. Where the
        // wave operations are the allocation idiom ([`lower::wave_local`])
        // that is exact. Other programs are taken the same way last of all,
        // each half-wave giving its own results (approximate: a tile-wide
        // result becomes two half-tile ones).
        let idiom = |p: &ir::Program, st: &structure::Structured| match lower::wave_local(p, st) {
            Ok(()) => true,
            Err(_) => false,
        };
        // The program in two other forms: without its early-outs, and
        // without any branch that only skips code no lane is left for.
        let form = |p: Option<ir::Program>| {
            p.and_then(|p| {
                let st = structure::structure(&p).ok()?;
                let io = io::raise(&p, native).ok()?;
                let res = resource::track(&p, &native.layout, native.stage, Some(&st)).ok()?;
                Some((p, st, io, res))
            })
        };
        // A program named in [`by_hash`]: as the console runs it. No skip is left out (a
        // lane the console keeps out of a region stays out of it), the per-lane branches
        // around its cross-lane code are the whole wave's ([`widen`]), and the two host
        // waves exchange there.
        if by_hash::rule(c) == Some(by_hash::Rule::WaveWide) {
            let again = widen(c, native, p, st, io, res, false);
            if done(&again) {
                return named("wave-wide (by hash)", again);
            }
        }
        // A program named in [`by_hash`]: as the console runs it. No skip is left out (a
        // lane the console keeps out of a region stays out of it), the per-lane branches
        // around its cross-lane code are the whole wave's ([`widen`]), the two host waves
        // exchange there, and first-lane reads of values made of scalars need no exchange
        // ([`lower::with_made`]).
        if by_hash::rule(c) == Some(by_hash::Rule::WaveWideMade) {
            let again = lower::with_made(|| widen(c, native, p, st, io, res, false));
            if done(&again) {
                return named("wave-wide made (by hash)", again);
            }
        }
        // A program named in [`by_hash`]: as the console runs it. The branches around its
        // wave-wide values are taken by the whole console wave ([`widen`], on the program as
        // it is: no skip is left out, so a wave with no lane left for a region stays out of it
        // as on the console), and the two host waves exchange those values there. Before the
        // stripped forms below: one of them can translate such a program and still not run it
        // as the console does (CS_ProjDecalResolve_Scalarized, e4a9f58e3acfcf7b, translated
        // without its early-outs: half tiles, one host wave each, lost their decals in play).
        if by_hash::rule(c) == Some(by_hash::Rule::ConsoleBranches) {
            let again = lower::with_console_branches(|| widen(c, native, p, st, io, res, true));
            if done(&again) {
                return named("console branches (by hash)", again);
            }
        }
        // A program named in [`by_hash`]: as above, with its first-lane reads of values made of
        // scalars given as each thread's scalars make them ([`lower::with_made`]).
        if by_hash::rule(c) == Some(by_hash::Rule::ConsoleBranchesMade) {
            let again = lower::with_made(|| {
                lower::with_console_branches(|| widen(c, native, p, st, io, res, true))
            });
            if done(&again) {
                return named("console branches made (by hash)", again);
            }
        }
        let forms = [
            form(ir::without_early_outs(p)),
            form(ir::without_skips(p, false)),
        ];
        const FORMS: [[&str; 3]; 2] = [
            [
                "without early-outs",
                "local waves without early-outs",
                "APPROXIMATE local waves, any, without early-outs",
            ],
            [
                "without skips",
                "local waves without skips",
                "APPROXIMATE local waves, any, without skips",
            ],
        ];
        for (f, names) in forms.iter().zip(FORMS) {
            if let Some((p, st, io, res)) = f {
                let again = emit_program(c, native, p, st, io, res);
                if done(&again) {
                    return named(names[0], again);
                }
            }
        }
        // Every skip left out that the code after it cannot see ([`ir::without_skips`],
        // `deep`), made once for the two places below that try it.
        let deep = std::cell::OnceCell::new();
        let deep = || deep.get_or_init(|| form(ir::without_skips(p, true)));
        // exact first: each host wave on its own where that is exact (the idiom, every
        // form; no barriers), then the other exact forms; then approximate
        for exact in [true, false] {
            if !exact {
                // Before anything approximate, the exact forms that cost group barriers.
                // Every skip left out that the code after it cannot see (`deep`): most of
                // the body is then code every lane runs, where the two host waves can
                // exchange.
                if let Some((p, st, io, res)) = deep() {
                    let again = emit_program(c, native, p, st, io, res);
                    if done(&again) {
                        return named("without deep skips", again);
                    }
                }
            }
            if exact_only {
                continue;
            }
            // The program as it is before its other forms: a host wave on
            // its own may leave at an early-out as the console's wave does,
            // so nothing is gained by leaving the early-outs out, and
            // without them the lanes and groups the console drops after a
            // few loads walk every loop on whatever their records hold
            // (CS_Prop_BatchCull and CS_Tree_BatchCull: counts and offsets
            // read from the heap, in loops nested three deep).
            // (not the idiom: each half's own wave values, approximate)
            let local_name = |name: &'static str| {
                if exact {
                    name
                } else {
                    match name {
                        "local waves" => "APPROXIMATE local waves, not the idiom",
                        "local waves without early-outs" => {
                            "APPROXIMATE local waves, not the idiom, without early-outs"
                        }
                        _ => "APPROXIMATE local waves, not the idiom, without skips",
                    }
                }
            };
            if idiom(p, st) == exact {
                let local = lower::with_local_waves(|| emit_program(c, native, p, st, io, res));
                if done(&local) {
                    return named(local_name("local waves"), local);
                }
            }
            for (f, names) in forms.iter().zip(FORMS) {
                if let Some((p, st, io, res)) = f
                    && idiom(p, st) == exact
                {
                    let local = lower::with_local_waves(|| emit_program(c, native, p, st, io, res));
                    if done(&local) {
                        return named(local_name(names[1]), local);
                    }
                }
            }
        }
        if !exact_only {
            // Last: every mask and lane read per host wave.
            for (f, names) in forms.iter().zip(FORMS) {
                if let Some((p, st, io, res)) = f {
                    let local =
                        lower::with_local_waves_any(|| emit_program(c, native, p, st, io, res));
                    if done(&local) {
                        return named(names[2], local);
                    }
                }
            }
            let local = lower::with_local_waves_any(|| emit_program(c, native, p, st, io, res));
            if done(&local) {
                return named("APPROXIMATE local waves, any", local);
            }
        }
        // Last of all: the per-lane branches around the places still stopped taken as the
        // console takes them, by the whole wave at once ([`widen`]), at two group barriers per
        // such branch, for a program every other form left at 64 lanes. It comes after every
        // other form because it puts group barriers inside branches and loops, and such
        // programs lost the card in a submission of two programs that had just moved to it
        // (`ptfx_CS_lightAtlas_Sprite` and `_Trail`); those programs are taken by an earlier
        // form and never get here. A program left at 64 lanes is refused by a host of 32-lane
        // waves (its pipeline fails, E_INVALIDARG on an RTX 5070), so it never runs either
        // way. On an RTX 5070 this brings `CS_Tiling_Generate_Opaque` and `CS_Visibility` to
        // 32 lanes.
        let (base, base_st, base_io, base_res) =
            [deep().as_ref(), forms[1].as_ref(), forms[0].as_ref()]
                .into_iter()
                .flatten()
                .map(|(p, st, io, res)| (p, st, io, res))
                .next()
                .unwrap_or((p, st, io, res));
        let again = widen(c, native, base, base_st, base_io, base_res, false);
        if done(&again) {
            return named("widened, last", again);
        }
        // Still at 64 lanes: the host refuses the pipeline (E_INVALIDARG) and the program
        // never runs. Once more without the cautious half of the stall guard of
        // `ir::without_skips` (a skip kept in front of any region that reads lanes and has a
        // loop; one in front of a loop that provably never ends for an empty wave stays): with
        // it CS_CalcRasterClassificationListCounts (eae3498e6553afa8) and its two variants
        // (67353810417f6c19, 4e9b58cc637d9272) keep the skip in front of the thread-0 prefix
        // sum over the group's waves, whose two loops are bounded by scalar counters and end
        // on any wave, and an RTX 4090 refused all three (one dispatch a frame dropped, the
        // tile lists the shadow and lighting passes read left stale). From larp (CNF),
        // crates/larp-shader/src/emit/mod.rs, commit 101e63b9. (Those four, with
        // CS_WriteRasterClassificationResults, no longer come here: their thread-0 regions are
        // the first thread's own, `lower::first_thread_regions`, and they translate without
        // early-outs.)
        if matches!(&original, Ok((_, Some(64)))) {
            if ir::stall_guard_off() {
                ir::note_still_wide();
            } else {
                let (again, wide) =
                    ir::without_stall_guard(|| emit_forms(c, native, p, st, io, res));
                if again.is_ok() && !wide {
                    return again;
                }
            }
        }
    }
    // SCC of a mask operation joined with a scalar test behind a per-lane skip (the 32-lane
    // trace programs), or a scalar descriptor joined there (`lower::Lower::split_join`): right
    // once the wave takes that skip together ([`widen`]; the lowering has named the skipped
    // blocks).
    let original = match original {
        Err(ShaderError::Unsupported { what, .. })
            if native.stage == HwStage::Cs && what == lower::LANE_MASK =>
        {
            let again = widen(c, native, p, st, io, res, false);
            match again {
                Ok(_) => named("widened at a lane mask", again),
                // (a descriptor joined after a per-lane skip: each lane's own, non-uniform,
                // rather than no translation)
                Err(_) => named(
                    "split joins",
                    lower::with_split_joins(|| emit_program(c, native, p, st, io, res)),
                ),
            }
        }
        other => named("as is", other),
    };
    // Retry unsupported programs only. Threading can separate an unknown
    // register value from its apparent use on a mutually exclusive path.
    if !matches!(original, Err(ShaderError::Unsupported { .. })) {
        return original;
    }
    let edges = threading::constant_edges(p, st);
    if edges.is_empty() {
        return original;
    }
    let p = ir::thread_edges(p, &edges)?;
    let st = structure::structure(&p)?;
    let io = io::raise(&p, native)?;
    let res = resource::track(&p, &native.layout, native.stage, Some(&st))?;
    match emit_program(c, native, &p, &st, &io, &res) {
        // (a descriptor joined after a per-lane skip, as above: each lane's own rather than
        // no translation)
        Err(ShaderError::Unsupported { what, .. }) if what == lower::LANE_MASK => named(
            "threaded edges, split joins",
            lower::with_split_joins(|| emit_program(c, native, &p, &st, &io, &res)),
        ),
        r => named("threaded edges", r),
    }
}

/// `r`'s shader, named as the form of [`emit_forms`] it is ([`Form::name`]).
fn named(
    name: &'static str,
    r: Result<(HostShader, Option<u32>), ShaderError>,
) -> Result<HostShader, ShaderError> {
    r.map(|(mut shader, _)| {
        shader.form.name = name;
        shader
    })
}

#[cfg(test)]
thread_local! {
    /// How many branches the last [`widen`] on this thread took wave-wide, for tests.
    pub(super) static WIDENED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The refusal text of [`BARRIER_IN_WIDE`].
const BARRIER_IN_WIDE_WHAT: &str =
    "a group barrier in a wave-wide branch in a thread group of several console waves";

/// What [`widen`] stops with for a group barrier in a widened branch's region in a thread group
/// of several console waves.
const BARRIER_IN_WIDE: ShaderError = ShaderError::Unsupported {
    offset: 0,
    what: BARRIER_IN_WIDE_WHAT,
};

/// Whether a group barrier (`s_barrier`) is in a widened branch's region or its loop header
/// reached again from that region. With an indirect exit, any group barrier is considered guarded.
fn barrier_in_wide(
    p: &ir::Program,
    st: &structure::Structured,
    wide: &std::collections::HashSet<usize>,
) -> bool {
    let barrier = |blk: &ir::Block| blk.insts.iter().any(|i| i.name() == "s_barrier");
    if wide.is_empty() || !p.blocks.iter().any(barrier) {
        return false;
    }
    let Some(regions) = lower::branch_regions(st, true) else {
        return true;
    };
    let reaches = |from: usize, to: usize| match st.exits[from] {
        structure::LaneExit::Jump(target) => target == to,
        structure::LaneExit::Branch {
            taken, not_taken, ..
        } => taken == to || not_taken == to,
        _ => false,
    };
    regions
        .into_iter()
        .filter(|(b, _)| wide.contains(b))
        .any(|(d, region)| {
            region
                .iter()
                .enumerate()
                .any(|(blk, &inside)| inside && p.blocks.get(blk).is_some_and(barrier))
                || (p.blocks.get(d).is_some_and(barrier)
                    && (region[d]
                        || (0..st.exits.len()).any(|b| (b == d || region[b]) && reaches(b, d))))
        })
}

/// `p` (a console wave64 compute program on a host of 32-lane waves) with the per-lane
/// branches around its cross-lane code taken wave-wide ([`structure::structure_wide`]): the
/// lowering names the blocks where the two host waves must meet and could not
/// (`lower::take_needs`), the branches whose regions hold them are widened, and so on until
/// it translates or a branch cannot be widened. Only where a thread group is one console
/// wave: with several, the waves of a group would decide differently and a barrier inside
/// such a branch would wait for threads that never come.
///
/// A program whose console waves are the host's (the first arm of [`widen_with`]) is taken
/// wave-wide in a group of several waves too: each wave then takes a widened branch on its
/// own, as the console's waves do, and nothing has the waves meet. That holds only while no
/// group barrier (`s_barrier`) stands in a widened branch's region or a loop header it can
/// reach again. A wave that skips the region or exits the loop could leave the others waiting.
/// Widening then stops with [`BARRIER_IN_WIDE`] and `emit_forms` tries the program's other forms.
///
/// `per_lane_resources`: the resources are tracked on the per-lane form of the program
/// instead of the widened one. A waterfall loop is proven on what a lane knows where it
/// enters the loop ([`resource::track`]); inside a widened branch a lane knows nothing of
/// its own EXEC bit, the proof fails, and the loop's first-lane read would be exchanged
/// between the host waves inside a loop each lane leaves on its own. The loop is the same
/// console code either way: a lane in EXEC is served on the pass that reads its own value,
/// and a lane outside EXEC (which the per-lane form does not bring there) has every
/// instruction of the loop masked off and leaves after one pass.
///
/// `st`, `io` and `res` are `p`'s structure, I/O and resources (tracked on `st`) as the caller
/// made them: the first round, no branch yet wave-wide, is `p` as it is, and the I/O does not
/// change with the branches taken.
fn widen(
    c: &Container,
    native: &NativeProgram,
    p: &ir::Program,
    st: &structure::Structured,
    io: &io::Io,
    res: &resource::Resources,
    per_lane_resources: bool,
) -> Result<(HostShader, Option<u32>), ShaderError> {
    const NOT: ShaderError = ShaderError::Unsupported {
        offset: 0,
        what: "wave-wide branches in a thread group of several console waves",
    };
    #[cfg(test)]
    WIDENED.set(0);
    match native.io {
        // (a program whose waves are the host's meets no one: no barrier, any group)
        crate::native::StageIo::Cs(_) if !(native.wave64 && host_uses_wave32()) => {}
        crate::native::StageIo::Cs(cs) if cs.threads.iter().product::<u32>() == 64 => {}
        _ => return Err(NOT),
    }
    // (a thread group of several console waves: see `widen`)
    let several_waves = match native.io {
        crate::native::StageIo::Cs(cs) => {
            cs.threads.iter().product::<u32>() > if native.wave64 { 64 } else { 32 }
        }
        _ => false,
    };
    let mut wide = std::collections::HashSet::new();
    loop {
        let (widened, tracked);
        let (st, res) = if wide.is_empty() {
            (st, res)
        } else {
            widened = structure::structure_wide(p, &wide)?;
            let res = if per_lane_resources {
                res
            } else {
                tracked = resource::track(p, &native.layout, native.stage, Some(&widened))?;
                &tracked
            };
            (&widened, res)
        };
        if several_waves && barrier_in_wide(p, st, &wide) {
            #[cfg(test)]
            WIDENED.set(0);
            return Err(BARRIER_IN_WIDE);
        }
        lower::take_needs();
        let r = emit_program(c, native, p, st, io, res);
        let needs = lower::take_needs();
        // (or translated for 64-lane waves still: shared memory read and written where not
        // every lane runs, whose blocks the lowering names too)
        let stuck = matches!(&r, Err(ShaderError::Unsupported { what, .. })
                if lower::needs_every_lane(what) || *what == lower::LANE_MASK && !needs.is_empty())
            || matches!(&r, Ok((_, Some(64)))) && !needs.is_empty();
        if !stuck {
            // The console-wave form ([`lower::with_made`]) gives every thread the console
            // wave's scalars only if none written where some lanes run is read where the
            // others run too (a thread that skipped the writer would hold another value).
            // The branches whose regions hold such a writer and not its reader are taken by
            // the whole wave, as the console takes them, and the program is tried again;
            // refused where that cannot be done.
            if lower::made_on() && r.is_ok() {
                const ESCAPES: ShaderError = ShaderError::Unsupported {
                    offset: 0,
                    what: "a scalar written where some lanes run, read where the others run",
                };
                let escapes = lower::scalar_escapes(p, st).ok_or(ESCAPES)?;
                if !escapes.is_empty() {
                    let block = |offset: usize| p.blocks.iter().position(|b| b.offset == offset);
                    let regions = lower::lane_regions(st).ok_or(ESCAPES)?;
                    let more: Vec<usize> = regions
                        .iter()
                        .filter(|(d, region)| {
                            !wide.contains(d)
                                && escapes.iter().any(|&(w, u)| {
                                    block(w).is_some_and(|w| region[w])
                                        && block(u).is_some_and(|u| !region[u])
                                })
                        })
                        .map(|(d, _)| *d)
                        .collect();
                    if more.is_empty() {
                        return Err(ESCAPES);
                    }
                    wide.extend(more);
                    continue;
                }
            }
            #[cfg(test)]
            WIDENED.set(wide.len());
            return r;
        }
        let more: Vec<usize> = lower::branches_around_of(p, st, res, &needs)
            .unwrap_or_default()
            .into_iter()
            .filter(|b| !wide.contains(b))
            .collect();
        if more.is_empty() {
            #[cfg(test)]
            WIDENED.set(wide.len());
            return r;
        }
        wide.extend(more);
    }
}

/// The bits of a corner's vertex index in a mesh primitive export. The hardware's export
/// gives each corner ten bits: a 9-bit index and above it the corner's edge flag (bits 9,
/// 19 and 29), which is no part of the index. `TEMPO_MESH_EDGE_FLAGS=1` reads it so;
/// without it all ten bits are taken as the index, and a primitive with an edge flag set
/// names a vertex past the declared count and is culled.
fn corner_index_mask() -> u32 {
    if tempo_switch::flag!("TEMPO_MESH_EDGE_FLAGS") {
        0x1FF
    } else {
        0x3FF
    }
}

/// A console wave64 compute program for a host of 32-lane waves, exact and without a group
/// barrier in its body: the program as the console runs it, each host thread running two
/// console lanes.
///
/// Every branch on a lane mask is taken by the whole wave ([`structure::structure_wide`]
/// with all of them), so the lanes of a wave stay together from the first instruction to the
/// last as on the console, EXEC is a guard on each vector instruction, and a scalar register
/// holds the wave's one value. Lowered as for a host of 64-lane waves, that is the console's
/// program lane for lane. [`lower::with_lane_pairs`] then gives each host thread lanes `n` and
/// `n + 32` of a console wave: a host wave of 32 holds all 64, and a ballot, a reduction, a
/// first-lane read is the console wave's without anything crossing between host waves.
///
/// For a thread group of whole console waves that uses no group memory (the console waves of
/// a group then share nothing; each is a host wave of the group's `threads / 2` host
/// threads), or of one console wave, whose group memory is its own.
fn lane_pairs(
    c: &Container,
    native: &NativeProgram,
    p: &ir::Program,
) -> Result<(HostShader, Option<u32>), ShaderError> {
    let per_lane = structure::structure(p)?;
    let wide: std::collections::HashSet<usize> = (0..p.blocks.len())
        .filter(|&b| per_lane.wave_any.get(b).copied().flatten().is_some())
        .collect();
    let st = structure::structure_wide(p, &wide)?;
    let io = io::raise(p, native)?;
    let res = resource::track(p, &native.layout, native.stage, Some(&st))?;
    lower::take_needs();
    let r = lower::with_lane_pairs(|| emit_program(c, native, p, &st, &io, &res));
    lower::take_needs();
    r
}

/// The translated program, and the wave size it requires of the host.
fn emit_program(
    c: &Container,
    native: &NativeProgram,
    p: &ir::Program,
    st: &structure::Structured,
    io: &io::Io,
    res: &resource::Resources,
) -> Result<(HostShader, Option<u32>), ShaderError> {
    let sig = |fourcc| -> Result<Vec<container::SigElement>, ShaderError> {
        match c.part(fourcc) {
            Some(part) => signature(part.data),
            None => Ok(Vec::new()),
        }
    };
    let pixel = native.stage == HwStage::Ps;
    let mut inputs = sig(FourCC::ISG1)?;
    let mut outputs = sig(FourCC::OSG1)?;
    // Interpolation as the console container's PSV0 declares it, falling back
    // to DXC's defaults when no PSV0 is present; pixel inputs that are read
    // also get the mode their barycentrics say.
    let psv_modes = c
        .part(FourCC::PSV0)
        .and_then(|p| psv_interps(p.data, pixel));
    let interpolated = if pixel { &mut inputs } else { &mut outputs };
    for e in interpolated {
        let from_psv = psv_modes.as_ref().and_then(|m| {
            let key = match e.row {
                Some(r) => (true, r, e.col, 0),
                None => (false, 0, 0, e.kind),
            };
            m.get(&key).copied().filter(|&mode| mode != 0)
        });
        e.interp = from_psv.unwrap_or(match (e.kind, e.comp) {
            (3, _) => 4,
            // Constant, as DXC declares it (the AMD compiler crashed on a
            // front face without a mode).
            (13, _) => 1,
            // Until a read says which mode (`lower`).
            (28, _) => 2,
            (0 | 6 | 7, 9) => 2,
            (0, _) => 1,
            _ => 0,
        });
    }
    // With a conservative depth output (SV_DepthLessEqual, GreaterEqual) DXIL
    // wants the position centroid (or per sample), as DXC declares it then.
    if pixel && outputs.iter().any(|e| matches!(e.kind, 18 | 19)) {
        for e in inputs.iter_mut().filter(|e| e.kind == 3) {
            if !matches!(e.interp, 5 | 7) {
                e.interp = 5;
            }
        }
    }
    handed::declare_pairs(if pixel { &mut inputs } else { &mut outputs });
    // Per-primitive outputs are constant. The console never exports a
    // primitive id or cull flag a mesh shader writes (it culls with the
    // primitive export), so those rows are left out.
    let mut prims = sig(FourCC::PSG1)?;
    prims.retain(|e| !matches!(e.kind, 10 | 30));
    for e in &mut prims {
        e.interp = 1;
    }
    // A mesh group's id arrives multiplied by max(threads, vertices,
    // primitives) (the code divides by that); the thread count is in PSV0
    // from runtime info version 2 on.
    // shortcut: older containers fall back to the group's lane count, right
    // when the HLSL group fills its waves (the title's do).
    let mesh_stride = match &native.io {
        crate::native::StageIo::Ms(ms) => {
            let psv = c.part(FourCC::PSV0).map(|p| p.data);
            let threads = psv
                .filter(|d| crate::dxbc::u32_at(d, 0).is_ok_and(|n| n >= 48))
                .and_then(|d| crate::dxbc::u32_at(d, 4 + 36).ok());
            threads.map_or(ms.threads, |t| {
                t.max(ms.max_vertices).max(ms.max_primitives)
            })
        }
        _ => 0,
    };
    let parts = lower::Parts {
        native,
        p,
        st,
        io,
        res,
        inputs,
        outputs,
        prims,
        mesh_stride,
    };
    let l = lower::with_idle_lds_reads(by_hash::idle_lds_reads(c), || lower::lower(&parts))?;
    let wave_size = l.wave_size;
    let shader = HostShader {
        stage: native.stage,
        dxil: l.dxil,
        user_data: l.user_data,
        static_samplers: l
            .samplers
            .iter()
            .enumerate()
            .map(|(n, &w)| {
                let mut s = StaticSampler::from_words(w);
                if l.cmp_samplers >> n & 1 != 0 {
                    s.filter = comparison_filter(s.filter, !host_nvidia());
                }
                s
            })
            .collect(),
        samplers: l.samplers,
        root_cbvs: l.root_cbvs,
        root_srvs: l.root_srvs,
        root_uavs: l.root_uavs,
        root_indexed_views: res.root_indexed_views.clone(),
        half_views: l.half_views,
        half_accesses: l.half_accesses,
        lds_meetings: l.lds_meetings,
        constant_reads: l.constant_reads,
        slot_views: l.slot_views,
        promoted_cbvs: l.promoted_cbvs,
        promoted_images: l.promoted_images,
        promoted_uavs: l.promoted_uavs,
        form: Form {
            name: "as is",
            layout: l.layout,
            wave: wave_size,
            per_host_wave: l.per_host_wave,
            limited: l.limited,
            first_thread: l.first_thread,
        },
    };
    Ok((shader, wave_size))
}

/// A static sampler's filter with the comparison reduction (D3D12's filter bits 7 and 8:
/// 0x80 comparison, 0x100 minimum, 0x180 maximum). `fixed` clears the sampler's own
/// reduction first; without it 0x80 is ORed in, which makes a maximum sampler of a minimum
/// one. An NVIDIA host keeps the ORed form, the one its pictures were checked with (the
/// host's maker is in the shader cache's key).
///
/// Ported from funk-larp `crates/larp-shader/src/emit/mod.rs` (its 81e07f1, which names
/// Victory Bogdy V2.5.0; GPL-3.0-or-later).
fn comparison_filter(filter: u32, fixed: bool) -> u32 {
    if fixed {
        (filter & !0x180) | 0x80
    } else {
        filter | 0x80
    }
}

#[test]
fn comparison_filter_replaces_the_reduction_only_when_fixed() {
    // Minimum reduction (0x100) of a linear filter (0x15).
    assert_eq!(comparison_filter(0x115, true), 0x95);
    assert_eq!(comparison_filter(0x115, false), 0x195);
    // A maximum sampler compares too.
    assert_eq!(comparison_filter(0x195, true), 0x95);
    assert_eq!(comparison_filter(0x15, true), 0x95);
    assert_eq!(comparison_filter(0x15, false), 0x95);
}

/// Per-element interpolation modes from a console container's `PSV0` part,
/// keyed by `(allocated, row, col, unallocated_kind)`.
fn psv_interps(
    d: &[u8],
    inputs: bool,
) -> Option<std::collections::HashMap<(bool, u32, u8, u8), u8>> {
    use crate::dxbc::u32_at;
    let info_sz = u32_at(d, 0).ok()? as usize;
    if info_sz < 36 || 4 + info_sz > d.len() {
        return None;
    }
    let in_el = usize::from(*d.get(4 + 28)?);
    let out_el = usize::from(*d.get(4 + 29)?);
    let mut pos = 4 + info_sz;
    let res_cnt = u32_at(d, pos).ok()? as usize;
    pos += 4;
    if res_cnt > 0 {
        let res_sz = u32_at(d, pos).ok()? as usize;
        pos = pos
            .checked_add(4)?
            .checked_add(res_cnt.checked_mul(res_sz)?)?;
    }
    let str_len = u32_at(d, pos).ok()? as usize;
    pos = pos.checked_add(4)?.checked_add(str_len)?;
    let idx_cnt = u32_at(d, pos).ok()? as usize;
    pos = pos.checked_add(4)?.checked_add(idx_cnt.checked_mul(4)?)?;
    if pos >= d.len() {
        return Some(std::collections::HashMap::new());
    }
    let el_sz = u32_at(d, pos).ok()? as usize;
    pos += 4;
    if el_sz < 14 {
        return None;
    }
    let (start, count) = if inputs { (0, in_el) } else { (in_el, out_el) };
    let end = start.checked_add(count)?;
    if pos.checked_add(end.checked_mul(el_sz)?)? > d.len() {
        return None;
    }
    let mut out = std::collections::HashMap::with_capacity(count);
    for k in start..end {
        let e = &d[pos + k * el_sz..pos + (k + 1) * el_sz];
        let alloc = e[10] >> 6 & 1 != 0;
        let key = if alloc {
            (true, u32::from(e[9]), (e[10] >> 4) & 3, 0)
        } else {
            (false, 0, 0, e[11])
        };
        out.insert(key, e[13]);
    }
    Some(out)
}

/// The rows of an `ISG1`/`OSG1` part.
fn signature(part: &[u8]) -> Result<Vec<container::SigElement>, ShaderError> {
    use crate::dxbc::u32_at;
    let count = u32_at(part, 0)? as usize;
    let base = u32_at(part, 4)? as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let at = base + 32 * i;
        let name_at = u32_at(part, at + 4)? as usize;
        let name = part
            .get(name_at..)
            .and_then(|s| s.split(|&b| b == 0).next())
            .ok_or(ShaderError::Malformed("signature name out of bounds"))?;
        let mask = *part
            .get(at + 24)
            .ok_or(ShaderError::Malformed("truncated"))?;
        if u32_at(part, at + 28)? != 0 {
            return Err(ShaderError::Unsupported {
                offset: 0,
                what: "a minimum-precision signature element",
            });
        }
        if u32_at(part, at)? != 0 {
            return Err(ShaderError::Unsupported {
                offset: 0,
                what: "a signature element of another stream",
            });
        }
        let kind = match u32_at(part, at + 12)? {
            0 => 0,
            1 => 3,
            2 => 6,
            3 => 7,
            4 => 4,
            5 => 5,
            6 => 1,
            7 => 10,
            8 => 2,
            9 => 13,
            10 => 12,
            64 => 16,
            65 => 17,
            66 => 14,
            67 => 19,
            68 => 18,
            69 => 20,
            70 => 15,
            23 => 28, // barycentrics
            25 => 30, // cull primitive
            _ => {
                return Err(ShaderError::Unsupported {
                    offset: 0,
                    what: "a system value in the signature",
                });
            }
        };
        // 16-bit elements are declared 32-bit; reading or writing one
        // converts (16-bit values travel packed on the console).
        let raw = u32_at(part, at + 16)?;
        let comp = match (kind, raw) {
            // DXIL declares the front face a uint (the validator insists).
            (13, _) => 5,
            (_, 1 | 4) => 5,
            (_, 2 | 5) => 4,
            (_, 3 | 6) => 9,
            (_, c) => {
                return Err(ShaderError::Unsupported {
                    offset: 0,
                    what: match c {
                        0 => "a signature element of unknown type",
                        _ => "a 64-bit signature element",
                    },
                });
            }
        };
        let register = u32_at(part, at + 20)?;
        out.push(container::SigElement {
            name: String::from_utf8_lossy(name).into_owned(),
            index: u32_at(part, at + 8)?,
            kind,
            comp,
            interp: 0,
            row: (register != u32::MAX).then_some(register),
            col: mask.trailing_zeros().min(3) as u8,
            cols: mask.count_ones().max(1) as u8,
            usage: 0,
            half: (4..=6).contains(&raw),
        });
    }
    Ok(out)
}

/// The wave-wide retry ([`widen`]) of SCC of a mask operation joined with a scalar test behind a
/// per-lane skip (`lower.rs`: "SCC of a mask operation ... joined with a scalar test"), in thread
/// groups of one console wave and of several, with and without a group barrier in the skipped
/// region.
#[cfg(test)]
mod widen_tests {
    use super::{HostShader, ShaderError};
    use crate::native::{
        ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource,
    };
    use crate::{io, ir, resource, structure};

    const S_ENDPGM: u32 = 0xBF81_0000;
    const S_BARRIER: u32 = 0xBF8A_0000;
    const VCC_LO: u32 = 106;
    const EXEC_LO: u32 = 126;

    /// SOP1 `s_mov_b32 sdst, src0`.
    const fn s_mov_b32(sdst: u32, src0: u32) -> u32 {
        0xBE80_0000 | sdst << 16 | 0x03 << 8 | src0
    }

    /// SMEM `s_load_dwordx4 s[dst:dst+3], s[base:base+1], 0`.
    const fn s_load_dwordx4(dst: u32, base: u32) -> [u32; 2] {
        [0x3D << 26 | 0x02 << 18 | dst << 6 | (base >> 1), 125 << 25]
    }

    /// The per-lane skip around a mask operation whose SCC ("some lane is left") is read after
    /// the join, as the compiler writes it: `v_cmp_eq_u32 vcc, 0, v0` (lane 0), `s_and_saveexec`
    /// into `s[20..]` (its SCC, no lane, is what the skip brings), `s_cbranch_execz` over the
    /// region, in the region `s_and` of VCC and EXEC into `s[22..]` (its SCC: some lane), then
    /// `s_cselect_b32 s23, 1, 0` after the join, EXEC restored, and `v0 = s23`. `barrier`: an
    /// `s_barrier` in the region after the `s_and`.
    fn scc_after_skip(wave64: bool, barrier: bool) -> Vec<u32> {
        let (saveexec, and, or) = if wave64 {
            (0x24, 0x0F, 0x11)
        } else {
            (0x3C, 0x0E, 0x10)
        };
        let mut body = vec![
            // v_cmp_eq_u32 vcc, 0, v0
            0x7C00_0000 | 0xC2 << 17 | 128,
            // s_and_saveexec s20, vcc
            0xBE80_0000 | 20 << 16 | saveexec << 8 | VCC_LO,
            // s_cbranch_execz over the region
            0xBF80_0000 | 8 << 16 | (1 + u32::from(barrier)),
            // s_and s22, vcc, exec
            0x8000_0000 | and << 23 | 22 << 16 | EXEC_LO << 8 | VCC_LO,
        ];
        if barrier {
            body.push(S_BARRIER);
        }
        body.extend([
            // s_cselect_b32 s23, 1, 0
            0x8000_0000 | 0x0A << 23 | 23 << 16 | 128 << 8 | 129,
            // s_or exec, exec, s20
            0x8000_0000 | or << 23 | EXEC_LO << 16 | 20 << 8 | EXEC_LO,
            // v_mov_b32 v0, s23
            0x7E00_0000 | 0x001 << 9 | 23,
        ]);
        body
    }

    /// A loop that shrinks EXEC on each backedge, with a barrier in its header or at its exit.
    fn scc_in_loop(wave64: bool, barrier_in_header: bool) -> Vec<u32> {
        let mov = if wave64 { 0x04 } else { 0x03 };
        let and = if wave64 { 0x0F } else { 0x0E };
        let inner = scc_after_skip(wave64, false);
        let mut body = vec![
            // Save the original EXEC in s[24..].
            0xBE80_0000 | 24 << 16 | mov << 8 | EXEC_LO,
        ];
        let header = body.len();
        if barrier_in_header {
            body.push(S_BARRIER);
        }
        // s_cbranch_execz to the exit, past the inner skip, the EXEC update and the backedge.
        body.push(0xBF88_0000 | (inner.len() as u32 + 3));
        body.extend(inner);
        body.extend([
            // v_cmp_eq_u32 vcc, 1, v0; s_and exec, vcc, exec
            0x7C00_0000 | 0xC2 << 17 | 129,
            0x8000_0000 | and << 23 | EXEC_LO << 16 | EXEC_LO << 8 | VCC_LO,
        ]);
        // s_branch back to the header.
        let backedge = header as i32 - (body.len() as i32 + 1);
        body.push(0xBF82_0000 | u32::from(backedge as u16));
        // Restore the original EXEC at reconvergence.
        body.push(0xBE80_0000 | EXEC_LO << 16 | mov << 8 | 24);
        if !barrier_in_header {
            body.push(S_BARRIER);
        }
        body
    }

    struct Built {
        native: NativeProgram,
        p: ir::Program,
        st: structure::Structured,
        res: resource::Resources,
        io: io::Io,
    }

    fn empty_container() -> crate::dxbc::Container<'static> {
        crate::dxbc::Container {
            digest: [0; 16],
            version: (0, 0),
            size: 0,
            parts: Vec::new(),
            raw: &[],
        }
    }

    fn build_fixture(body: &[u32], threads: u32, wave64: bool) -> Built {
        build_fixture_rsrc2(body, threads, wave64, 5 << 1)
    }

    /// [`build_fixture`] with the program's `COMPUTE_PGM_RSRC2` given (its user SGPRs, group ids
    /// and LDS).
    fn build_fixture_rsrc2(body: &[u32], threads: u32, wave64: bool, rsrc2: u32) -> Built {
        let mut words = vec![s_mov_b32(5, 0x80)];
        words.extend_from_slice(&s_load_dwordx4(8, 4));
        words.extend_from_slice(body);
        // buffer_store_dword v0, off, s[8:11], 0
        words.extend([0x38 << 26 | 0x1C << 18, 0x80 << 24 | (8 >> 2) << 16]);
        words.push(S_ENDPGM);
        let native = NativeProgram {
            stage: HwStage::Cs,
            wave64,
            vgprs: 8,
            layout: vec![
                RootParam {
                    root: RootType::Constants,
                    table_offset_dwords: 0,
                    sgprs: 4,
                    base_register: 0,
                    user_data: 0,
                    slot: 0,
                },
                RootParam {
                    root: RootType::Table,
                    table_offset_dwords: 0,
                    sgprs: 1,
                    base_register: 0,
                    user_data: 4,
                    slot: 1,
                },
            ],
            used: vec![UsedResource {
                kind: ResourceType::Uav,
                root: RootType::Table,
                table_offset_dwords: 0,
                lower_bound: 0,
                stride: 0,
                dwords: 4,
                user_data: 4,
                slot: 1,
            }],
            io: StageIo::Cs(ComputeIo {
                rsrc2,
                threads: [threads, 1, 1],
            }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
            postfx: Vec::new(),
        };
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res =
            resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, &native).expect("io::raise");
        Built {
            native,
            p,
            st,
            res,
            io,
        }
    }

    fn validate_dxil(dxil: &[u8]) {
        static LOGGED: std::sync::Once = std::sync::Once::new();
        static VALIDATED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let default = super::validator::Validator::default_path();
        match super::validator::Validator::load(default.as_deref()) {
            Ok(mut v) => {
                let mut copy = dxil.to_vec();
                v.validate(&mut copy).expect("DXIL validation failed");
                let count = VALIDATED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                LOGGED.call_once(|| {
                    eprintln!("widen_tests: dxil.dll validator loaded and active (check #{count})");
                });
            }
            Err(err) => {
                assert!(
                    !(cfg!(windows) && default.is_some()),
                    "dxil.dll exists at {default:?} but Validator::load failed: {err}",
                );
            }
        }
    }

    fn with_host_wave32<T>(host_wave32: bool, f: impl FnOnce() -> T) -> T {
        struct Restore(Option<bool>);
        impl Drop for Restore {
            fn drop(&mut self) {
                super::lower::TEST_HOST_WAVE32.set(self.0);
            }
        }
        let _restore = Restore(super::lower::TEST_HOST_WAVE32.replace(Some(host_wave32)));
        f()
    }

    /// Translates `body` in a group of `threads` as [`super::emit`] does, its retries included.
    fn emitted(body: &[u32], threads: u32, wave64: bool) -> Result<HostShader, ShaderError> {
        let b = build_fixture(body, threads, wave64);
        let c = empty_container();
        super::WIDENED.set(0);
        let shader = super::emit(&c, &b.native, &b.p, &b.st, &b.io, &b.res)?;
        validate_dxil(&shader.dxil);
        Ok(shader)
    }

    /// [`super::held::group_made_lds`]: in a group of 32 with 512 bytes of LDS and the group's
    /// id in s6 (six user SGPRs, `COMPUTE_PGM_RSRC2` bit 7), an LDS write and read at `v1 = s6`
    /// are held to the program's LDS as the console holds them (a read past it gives 0, a write
    /// is dropped); a write at the thread's index (v0) is not, nor one at `v2 = 64 & v1`, made
    /// from the group's id but never past 68 bytes. The program translates and validates with
    /// the held accesses.
    #[test]
    fn lds_addresses_made_from_the_group_id_are_held_to_the_program_lds() {
        const DS: u32 = 0x36 << 26;
        let body = [
            // v_mov_b32 v1, s6
            0x7E00_0000 | 1 << 17 | 0x01 << 9 | 6,
            // ds_write_b32 v1, v0
            DS | 0x0D << 18,
            1,
            // ds_write_b32 v0, v0
            DS | 0x0D << 18,
            0,
            // v_and_b32 v2, 64, v1
            0x1B << 25 | 2 << 17 | 1 << 9 | 192,
            // ds_write_b32 v2, v0
            DS | 0x0D << 18,
            2,
            // ds_read_b32 v0, v1
            DS | 0x36 << 18,
            1,
        ];
        let rsrc2 = 6 << 1 | 1 << 7 | 1 << 15;
        let b = build_fixture_rsrc2(&body, 32, false, rsrc2);
        let held = super::held::group_made_lds(&b.p, &b.st, &b.io.inputs, [32, 1, 1], 512);
        let read = b.p.blocks.iter().flat_map(|blk| &blk.insts);
        let at_v1 = read
            .filter(|i| i.name() == "ds_read_b32")
            .find_map(|i| i.read(ir::Reg::V(1)))
            .expect("the read's address");
        assert_eq!(held, std::collections::HashSet::from([at_v1]));
        let c = empty_container();
        super::WIDENED.set(0);
        let shader =
            super::emit(&c, &b.native, &b.p, &b.st, &b.io, &b.res).expect("the program translates");
        validate_dxil(&shader.dxil);
    }

    /// Calls [`super::widen`] directly.
    fn widened(body: &[u32], threads: u32, wave64: bool) -> Result<HostShader, ShaderError> {
        let b = build_fixture(body, threads, wave64);
        let c = empty_container();
        super::WIDENED.set(0);
        let (shader, _) = super::widen(&c, &b.native, &b.p, &b.st, &b.io, &b.res, false)?;
        validate_dxil(&shader.dxil);
        Ok(shader)
    }

    /// [`super::Form`]: a first-lane read of a value of each lane's own (its thread index) in a
    /// console wave of 64, in a program that declares no wave size, is the host wave's on a
    /// host of 32-lane waves and is listed so; on a host of 64-lane waves it is the console's.
    #[test]
    fn a_first_lane_read_in_a_console_wave_cut_in_two_is_listed() {
        let body = [
            // v_readfirstlane_b32 s20, v0
            0x7E00_0000 | 20 << 17 | 0x02 << 9 | 256,
            // v_mov_b32 v0, s20
            0x7E00_0000 | 0x001 << 9 | 20,
        ];
        let cases: [(bool, &str, &[(usize, &str)]); 2] = [
            (true, "host waves", &[(0xc, "first lane of the host wave")]),
            (false, "console waves", &[]),
        ];
        for (host_wave32, layout, listed) in cases {
            let shader = with_host_wave32(host_wave32, || emitted(&body, 64, true))
                .expect("the program translates");
            assert_eq!(shader.form.name, "as is", "host_wave32 {host_wave32}");
            assert_eq!(shader.form.layout, layout, "host_wave32 {host_wave32}");
            assert_eq!(shader.form.wave, None, "host_wave32 {host_wave32}");
            assert_eq!(
                shader.form.per_host_wave, listed,
                "host_wave32 {host_wave32}"
            );
        }
    }

    /// The console's lane loop that also ends on a count of its passes, as the title's
    /// compiler writes it: the lanes still in the loop kept in `s[78:79]`, a counter `s20`
    /// from 0 stepped once a pass, and each pass the lanes that leave (`v0 == v1`, `v1`
    /// stepped) ORed with every lane once the counter compares (`s_cselect_b64 s[2:3], exec,
    /// 0`), EXEC set to them, the leavers taken out of `s[78:79]` and the back edge taken
    /// while some lane is left, through a block of its own that sets EXEC to those lanes.
    /// `literal`: the counter is compared with 9999 (`s_cmpk_gt_i32`), else with `s21`. The
    /// loop's header is at 0x20.
    fn lane_loop_with_a_count(literal: bool) -> Vec<u32> {
        let compare = if literal {
            // s_cmpk_gt_i32 s20, 0x270f
            0xB000_0000 | 0x05 << 23 | 20 << 16 | 0x270F
        } else {
            // s_cmp_gt_i32 s20, s21
            0xBF00_0000 | 0x02 << 16 | 21 << 8 | 20
        };
        vec![
            s_mov_b32(20, 128),
            // s_mov_b64 s[74:75], exec; s_mov_b64 s[78:79], exec
            0xBE80_0000 | 74 << 16 | 0x04 << 8 | EXEC_LO,
            0xBE80_0000 | 78 << 16 | 0x04 << 8 | EXEC_LO,
            // s_branch to the header
            0xBF82_0001,
            // the back edge's block: s_and_b64 exec, s[0:1], s[78:79]
            0x8000_0000 | 0x0F << 23 | EXEC_LO << 16 | 78 << 8,
            // the header (0x20): v_add_nc_u32 v1, 1, v1; v_cmp_eq_u32 vcc, v0, v1
            0x4A00_0000 | 1 << 17 | 1 << 9 | 129,
            0x7C00_0000 | 0xC2 << 17 | 1 << 9 | 256,
            // s_add_i32 s20, s20, 1
            0x8000_0000 | 0x02 << 23 | 20 << 16 | 129 << 8 | 20,
            compare,
            // s_cselect_b64 s[2:3], exec, 0; s_or_b64 s[0:1], s[2:3], vcc
            0x8000_0000 | 0x0B << 23 | 2 << 16 | 128 << 8 | EXEC_LO,
            0x8000_0000 | 0x11 << 23 | VCC_LO << 8 | 2,
            // s_and_saveexec_b64 s[0:1], s[0:1]; s_andn2_b64 s[78:79], s[78:79], exec
            0xBE80_0000 | 0x24 << 8,
            0x8000_0000 | 0x15 << 23 | 78 << 16 | EXEC_LO << 8 | 78,
            // s_cbranch_scc1 to the back edge's block
            0xBF85_0000 | u32::from(-10i16 as u16),
            // s_mov_b64 exec, s[74:75]
            0xBE80_0000 | EXEC_LO << 16 | 0x04 << 8 | 74,
        ]
    }

    /// [`super::Form::limited`]: the loop of [`lane_loop_with_a_count`] keeps no iteration
    /// limit where it counts to a literal, whether each lane leaves on its own or the whole
    /// console wave takes the back edge while some lane is left (the masks then data: a lane
    /// of `s[78:79]` is one of EXEC's at every pass); it keeps it where the counter is
    /// compared with a register.
    #[test]
    fn a_lane_loop_that_ends_on_a_count_keeps_no_limit() {
        for literal in [true, false] {
            let limited: &[usize] = if literal { &[] } else { &[0x20] };
            let body = lane_loop_with_a_count(literal);
            let shader = with_host_wave32(true, || emitted(&body, 64, true))
                .expect("the program translates");
            assert_eq!(shader.form.limited, limited, "literal {literal}, per lane");
            // The back edge taken by the whole wave, as `widen` leaves it.
            let b = build_fixture(&body, 64, true);
            let latch =
                b.p.blocks
                    .iter()
                    .position(|block| {
                        block
                            .insts
                            .last()
                            .is_some_and(|i| i.name() == "s_cbranch_scc1")
                    })
                    .expect("the back edge's branch");
            let st = structure::structure_wide(&b.p, &std::iter::once(latch).collect())
                .expect("structure_wide");
            let shader = with_host_wave32(true, || {
                super::lower::with_console_branches(|| {
                    super::emit_program(&empty_container(), &b.native, &b.p, &st, &b.io, &b.res)
                })
            })
            .expect("the program translates")
            .0;
            assert_eq!(shader.form.limited, limited, "literal {literal}, wave-wide");
        }
    }

    /// A select on a lane mask chosen by a compare of scalars, read from its first lane inside
    /// a per-lane branch: `v_readlane_b32 s25, v0, 33` (a read across the console wave's
    /// halves, which the host waves exchange), `v_cmp_gt_u32 vcc, s25, v0`,
    /// `s_and_saveexec_b64 s[0:1], vcc`, `s_cbranch_execz` over the region; in it
    /// `s_cmp_gt_i32 s20, s21`, `s_cselect_b64 s[2:3], exec, 0` (or, `exec` false, `vcc, 0`),
    /// `v1 = s22`, `v2 = s23`, `v_cndmask_b32 v3, v1, v2, s[2:3]`, `v_readfirstlane_b32 s24,
    /// v3` (at 0x38) and `v0 = s24`; EXEC restored after.
    fn select_on_a_chosen_mask(exec: bool) -> Vec<u32> {
        let mask = if exec { EXEC_LO } else { VCC_LO };
        vec![
            // v_readlane_b32 s25, v0, 33 (VOP3)
            0xD760_0000 | 25,
            256 | 161 << 9,
            // v_cmp_gt_u32 vcc, s25, v0
            0x7C00_0000 | 0xC4 << 17 | 25,
            // s_and_saveexec_b64 s[0:1], vcc
            0xBE80_0000 | 0x24 << 8 | VCC_LO,
            // s_cbranch_execz over the region
            0xBF88_0000 | 8,
            // s_cmp_gt_i32 s20, s21
            0xBF00_0000 | 0x02 << 16 | 21 << 8 | 20,
            // s_cselect_b64 s[2:3], exec (or vcc), 0
            0x8000_0000 | 0x0B << 23 | 2 << 16 | 128 << 8 | mask,
            // v_mov_b32 v1, s22; v_mov_b32 v2, s23
            0x7E00_0000 | 1 << 17 | 0x001 << 9 | 22,
            0x7E00_0000 | 2 << 17 | 0x001 << 9 | 23,
            // v_cndmask_b32 v3, v1, v2, s[2:3] (VOP3)
            0xD501_0003,
            257 | 258 << 9 | 2 << 18,
            // v_readfirstlane_b32 s24, v3
            0x7E00_0000 | 24 << 17 | 0x02 << 9 | 259,
            // v_mov_b32 v0, s24
            0x7E00_0000 | 0x001 << 9 | 24,
            // s_or_b64 exec, exec, s[0:1]
            0x8000_0000 | 0x11 << 23 | EXEC_LO << 16 | EXEC_LO,
        ]
    }

    /// [`super::made`]: in a console wave of 64 on a host of 32-lane waves whose branches are
    /// the console's ([`super::lower::with_console_branches`]), the first-lane read of a select
    /// on `s_cselect_b64 d, exec, 0` inside a per-lane branch ([`select_on_a_chosen_mask`]) is
    /// the host wave's own first lane, listed, unless the lowering gives what each thread's
    /// scalars make ([`super::lower::with_made`]): in every lane of EXEC the mask's bit is the
    /// SCC, so the read is the console's, with nothing listed. A mask chosen between VCC and
    /// nothing is not proved so: the read stays listed.
    #[test]
    fn a_select_on_exec_chosen_by_a_scalar_compare_is_made_of_scalars() {
        let point: &[(usize, &str)] = &[(0x38, "first lane of the host wave, not every lane here")];
        let cases: [(bool, bool, &[(usize, &str)]); 3] = [
            (true, false, point),
            (true, true, &[]),
            (false, true, point),
        ];
        for (exec, made, listed) in cases {
            let b = build_fixture(&select_on_a_chosen_mask(exec), 64, true);
            let c = empty_container();
            super::WIDENED.set(0);
            let wide = || {
                super::lower::with_console_branches(|| {
                    super::widen(&c, &b.native, &b.p, &b.st, &b.io, &b.res, true)
                })
            };
            let (shader, _) = with_host_wave32(true, || {
                if made {
                    super::lower::with_made(wide)
                } else {
                    wide()
                }
            })
            .unwrap_or_else(|e| panic!("exec {exec}, made {made}: {e:?}"));
            validate_dxil(&shader.dxil);
            assert_eq!(
                shader.form.per_host_wave, listed,
                "exec {exec}, made {made}"
            );
        }
    }

    /// [`super::Form::limited`]: a loop that counts `s20` from 0 to 4 (`s_cmp_eq_u32 s20, 4`,
    /// `s_cbranch_scc0` back) keeps no iteration limit where its back edge goes through a
    /// block of its own that does the end of a pass (a `v_add_nc_u32` before the header, at
    /// 0x18); it keeps it where the counter is compared with `s21`.
    #[test]
    fn a_loop_that_counts_to_a_literal_through_a_block_of_its_own_keeps_no_limit() {
        for literal in [true, false] {
            let limited: &[usize] = if literal { &[] } else { &[0x18] };
            let body = loop_through_a_block_of_its_own(literal);
            let shader = with_host_wave32(true, || emitted(&body, 64, true))
                .expect("the program translates");
            assert_eq!(shader.form.limited, limited, "literal {literal}");
        }
    }

    /// A loop that counts `s20` from 0 to 4 (`s_cmp_eq_u32 s20, 4`, or with `s21`,
    /// `s_cbranch_scc0` back) whose back edge goes through a block of its own before the
    /// header (a `v_add_nc_u32`, then on into the header at 0x18).
    fn loop_through_a_block_of_its_own(literal: bool) -> [u32; 6] {
        let to = if literal { 132 } else { 21 };
        [
            s_mov_b32(20, 128),
            // s_branch to the header
            0xBF82_0001,
            // the back edge's block: v_add_nc_u32 v0, 1, v0
            0x4A00_0000 | 129,
            // the header (0x18): s_add_i32 s20, s20, 1; s_cmp_eq_u32 s20, 4 (or s21)
            0x8000_0000 | 0x02 << 23 | 20 << 16 | 129 << 8 | 20,
            0xBF06_0000 | to << 8 | 20,
            // s_cbranch_scc0 to the back edge's block
            0xBF84_0000 | u32::from(-4i16 as u16),
        ]
    }

    /// The loop of [`loop_through_a_block_of_its_own`] compared with `s21` keeps its limit,
    /// tested on the header's branch into the block before it (`Lower::jump_latch`): a lane at
    /// the limit leaves by the loop's way out, so the loop has that one way out and no way to
    /// the program's end is made, in a console wave of 64 on 32-lane host waves or not.
    #[test]
    fn a_loop_closed_by_a_block_of_its_own_is_left_at_the_limit_by_its_way_out() {
        for wave32 in [true, false] {
            let body = loop_through_a_block_of_its_own(false);
            super::lower::TEST_ABORTS.set(0);
            let shader = with_host_wave32(wave32, || emitted(&body, 64, true))
                .expect("the program translates");
            assert_eq!(shader.form.limited, [0x18], "wave32 {wave32}");
            assert_eq!(super::lower::TEST_ABORTS.get(), 0, "wave32 {wave32}");
        }
    }

    /// Derives the initial widening set the same way as `emit_forms`.
    fn initial_wide(c: &crate::dxbc::Container<'_>, b: &Built) -> Vec<usize> {
        super::lower::take_needs();
        let initial = super::emit_program(c, &b.native, &b.p, &b.st, &b.io, &b.res);
        assert!(
            matches!(
                &initial,
                Err(ShaderError::Unsupported { what, .. }) if *what == super::lower::LANE_MASK
            ),
            "expected LANE_MASK before seeded widen, got {:?}",
            initial.map(|_| "translated"),
        );
        let initial_needs = super::lower::take_needs();
        assert!(
            !initial_needs.is_empty(),
            "LANE_MASK produced no initial_needs"
        );
        let initial_wide = super::lower::branches_around_of(&b.p, &b.st, &b.res, &initial_needs)
            .unwrap_or_default();
        assert!(!initial_wide.is_empty(), "no branches around initial_needs");
        initial_wide
    }

    type Translate = fn(&[u32], u32, bool) -> Result<HostShader, ShaderError>;

    const ENTRY_POINTS: [(&str, Translate); 2] = [("emit", emitted), ("widen", widened)];

    /// The test program is the case the retry is for: SCC of a mask operation
    /// ([`structure::Structured::scc_some`]) joined behind the per-lane skip.
    #[test]
    fn the_test_program_joins_an_scc_of_a_mask_operation() {
        let body = scc_after_skip(false, false);
        let p = {
            let mut words = vec![s_mov_b32(5, 0x80)];
            words.extend_from_slice(&s_load_dwordx4(8, 4));
            words.extend_from_slice(&body);
            words.push(S_ENDPGM);
            words
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<u8>>()
        };
        let p = ir::build(&p, false, 8).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        assert!(
            !st.scc_some.is_empty(),
            "no SCC of a mask operation in the test program"
        );
    }

    /// In a group of one console wave the retry takes the skip wave-wide and the program
    /// translates, a barrier in the region or not (the whole group is the wave, which enters or
    /// does not).
    #[test]
    fn an_scc_join_in_a_group_of_one_wave_is_taken_wave_wide() {
        for host_wave32 in [false, true] {
            with_host_wave32(host_wave32, || {
                for (threads, wave64) in [(32, false), (64, true)] {
                    for barrier in [false, true] {
                        let body = scc_after_skip(wave64, barrier);
                        for (entry, translate) in ENTRY_POINTS {
                            let result = translate(&body, threads, wave64);
                            assert_eq!(
                                super::WIDENED.get(),
                                1,
                                "host_wave32 {host_wave32}, {entry}, {threads} threads, wave64 {wave64}, barrier {barrier}",
                            );
                            assert!(
                                result.is_ok(),
                                "host_wave32 {host_wave32}, {entry}, {threads} threads, wave64 {wave64}, barrier {barrier}: {:?}",
                                result.err(),
                            );
                        }
                    }
                }
            });
        }
    }

    /// In a group of several console waves without a barrier in the region each wave takes the
    /// skip on its own, as on the console: still taken wave-wide, as before.
    #[test]
    fn an_scc_join_in_a_group_of_several_waves_without_a_barrier_is_taken_wave_wide() {
        for host_wave32 in [false, true] {
            with_host_wave32(host_wave32, || {
                for (threads, wave64) in [(64, false), (128, false), (128, true)] {
                    if super::host_uses_wave32() && wave64 {
                        continue;
                    }
                    let body = scc_after_skip(wave64, false);
                    for (entry, translate) in ENTRY_POINTS {
                        let result = translate(&body, threads, wave64);
                        assert_eq!(
                            super::WIDENED.get(),
                            1,
                            "host_wave32 {host_wave32}, {entry}, {threads} threads, wave64 {wave64}",
                        );
                        assert!(
                            result.is_ok(),
                            "host_wave32 {host_wave32}, {entry}, {threads} threads, wave64 {wave64}: {:?}",
                            result.err(),
                        );
                    }
                }
            });
        }
    }

    /// A barrier after the join, outside the region, in a group of several console waves: every
    /// wave reaches it whichever way it went, so the skip is still taken wave-wide.
    #[test]
    fn an_scc_join_before_a_group_barrier_in_several_waves_is_taken_wave_wide() {
        for host_wave32 in [false, true] {
            with_host_wave32(host_wave32, || {
                for (threads, wave64) in [(64, false), (128, false), (128, true)] {
                    if super::host_uses_wave32() && wave64 {
                        continue;
                    }
                    let mut body = scc_after_skip(wave64, false);
                    body.push(S_BARRIER);
                    for (entry, translate) in ENTRY_POINTS {
                        let result = translate(&body, threads, wave64);
                        assert_eq!(
                            super::WIDENED.get(),
                            1,
                            "host_wave32 {host_wave32}, {entry}, {threads} threads, wave64 {wave64}",
                        );
                        assert!(
                            result.is_ok(),
                            "host_wave32 {host_wave32}, {entry}, {threads} threads, wave64 {wave64}: {:?}",
                            result.err(),
                        );
                    }
                }
            });
        }
    }

    /// With an `s_barrier` in the region, in a group of several console waves: a wave with no
    /// lane in the region would not reach the barrier the others wait at. Not taken wave-wide
    /// (both [`super::widen`] and seeded [`super::widen_with`] stop with
    /// [`super::BARRIER_IN_WIDE`]); the per-lane form cannot read the SCC either, so the program
    /// is refused, not translated into a group barrier only some waves reach.
    #[test]
    fn an_scc_join_around_a_group_barrier_in_several_waves_is_refused_not_widened() {
        for host_wave32 in [false, true] {
            with_host_wave32(host_wave32, || {
                for (threads, wave64) in [(64, false), (128, false), (128, true)] {
                    let body = scc_after_skip(wave64, true);
                    let r = emitted(&body, threads, wave64);
                    // (`emit` may instead route the entry skip's barrier through both paths,
                    // every wave reaching it (`ir::reconverge_entry_barrier`), and take the skip
                    // wave-wide around it: the barrier is then outside the widened region.
                    // Either way no wave is left waiting; the direct widening below refuses.)
                    if let Err(e) = &r {
                        assert!(
                            matches!(e, ShaderError::Unsupported { .. }),
                            "host_wave32 {host_wave32}, emit, {threads} threads, wave64 {wave64}: {e:?}",
                        );
                    }

                    if !super::host_uses_wave32() || !wave64 {
                        for (entry, translate) in ENTRY_POINTS.into_iter().skip(1) {
                            let result = translate(&body, threads, wave64);
                            assert_eq!(
                                super::WIDENED.get(),
                                0,
                                "host_wave32 {host_wave32}, {entry} widened {threads} threads, wave64 {wave64}",
                            );
                            match result {
                                Err(ShaderError::Unsupported { offset: 0, what })
                                    if what == super::BARRIER_IN_WIDE_WHAT => {}
                                other => panic!(
                                    "host_wave32 {host_wave32}, {entry}, {threads} threads, wave64 {wave64}: expected BARRIER_IN_WIDE, got {:?}",
                                    other.map(|_| "translated"),
                                ),
                            }
                        }
                    }
                }
            });
        }
    }

    #[test]
    fn a_group_barrier_in_a_widened_loop_header_is_refused_in_several_waves() {
        for host_wave32 in [false, true] {
            with_host_wave32(host_wave32, || {
                for (wave_threads, wave64) in [(32, false), (64, true)] {
                    if host_wave32 && wave64 {
                        continue;
                    }
                    let body = scc_in_loop(wave64, true);
                    let threads = wave_threads * 2;
                    let b = build_fixture(&body, threads, wave64);
                    let header = b
                        .p
                        .blocks
                        .iter()
                        .position(|block| block.insts.iter().any(|inst| inst.name() == "s_barrier"))
                        .expect("loop header barrier");
                    let wide: std::collections::HashSet<_> =
                        initial_wide(&empty_container(), &b).into_iter().collect();
                    assert!(wide.contains(&header), "the loop header must be widened");
                    assert!(
                        super::barrier_in_wide(&b.p, &b.st, &wide),
                        "the backedge makes the header barrier conditional",
                    );

                    for (entry, translate) in ENTRY_POINTS {
                        let result = translate(&body, threads, wave64);
                        assert_eq!(
                            super::WIDENED.get(),
                            0,
                            "{entry} widened a loop header barrier"
                        );
                        assert!(
                            matches!(
                                &result,
                                Err(ShaderError::Unsupported { offset, what })
                                    if entry == "emit"
                                        || (*offset == 0 && *what == super::BARRIER_IN_WIDE_WHAT)
                            ),
                            "{entry}: expected barrier refusal, got {:?}",
                            result.map(|_| "translated"),
                        );
                    }

                    let after_loop = scc_in_loop(wave64, false);
                    for (body, threads) in [(&body, wave_threads), (&after_loop, threads)] {
                        for (entry, translate) in ENTRY_POINTS {
                            let result = translate(body, threads, wave64);
                            assert!(super::WIDENED.get() >= 1, "{entry} never widened the loop");
                            assert!(
                                result.is_ok(),
                                "{entry}, host_wave32 {host_wave32}, {threads} threads, wave64 {wave64}: {:?}",
                                result.err(),
                            );
                        }
                    }
                }
            });
        }
    }

    /// A region of thread 0 as the title's classification programs write it (wave64, groups of
    /// several console waves, 512 bytes of LDS): every thread writes its own dword (`v1 = v0 *
    /// 4`) and the group meets; then `v_cmp_eq_u32 vcc, k, v0`, `s_and_saveexec_b64 s[0:1],
    /// vcc` and an `s_cbranch_execz` over a region that reads dword 1, takes it to a scalar
    /// with `v_readfirstlane_b32 s12`, and writes that to dword 0; EXEC restored, the group
    /// meets again, and every thread reads its dword back. A `v_mbcnt_lo_u32_b32` makes the
    /// halves of a console wave exchange. The region's first block is at 0x34.
    /// - `k`: the inline constant the thread id is compared with (0x80: 0, 0x81: 1);
    /// - `barrier`: an `s_barrier` closes the region;
    /// - `read_after`: `v_mov_b32 v0, s12` after the region reads the scalar it wrote.
    fn first_thread_region(k: u32, barrier: bool, read_after: bool) -> Vec<u32> {
        const DS_READ_B32: u32 = 0xD8D8_0000;
        const DS_WRITE_B32: u32 = 0xD834_0000;
        const S_WAITCNT_LGKM0: u32 = 0xBF8C_C07F;
        let mut region = vec![
            // v_mov_b32 v2, 4
            0x7E04_0284,
            // ds_read_b32 v3, v2
            DS_READ_B32,
            3 << 24 | 2,
            S_WAITCNT_LGKM0,
            // v_readfirstlane_b32 s12, v3
            0x7E00_0000 | 12 << 17 | 0x02 << 9 | (256 + 3),
            // v_mov_b32 v4, s12
            0x7E00_0000 | 4 << 17 | 0x01 << 9 | 12,
            // v_mov_b32 v5, 0
            0x7E0A_0280,
            // ds_write_b32 v5, v4
            DS_WRITE_B32,
            4 << 8 | 5,
        ];
        if barrier {
            region.push(S_BARRIER);
        }
        let mut body = vec![
            // v_mbcnt_lo_u32_b32 v6, -1, 0
            0xD765_0006,
            0x0001_00C1,
            // v_lshlrev_b32 v1, 2, v0
            0x3402_0082,
            // ds_write_b32 v1, v0
            DS_WRITE_B32,
            1,
            S_WAITCNT_LGKM0,
            S_BARRIER,
            // v_cmp_eq_u32 vcc, k, v0
            0x7D84_0000 | k,
            // s_and_saveexec_b64 s[0:1], vcc
            0xBE80_2400 | VCC_LO,
            // s_cbranch_execz past the region
            0xBF88_0000 | region.len() as u32,
        ];
        body.extend(region);
        body.extend([
            // s_mov_b64 exec, s[0:1]
            0xBEFE_0400,
            S_WAITCNT_LGKM0,
            S_BARRIER,
            // ds_read_b32 v0, v1
            DS_READ_B32,
            1,
            S_WAITCNT_LGKM0,
        ]);
        if read_after {
            // v_mov_b32 v0, s12
            body.push(0x7E00_0000 | 0x01 << 9 | 12);
        }
        body
    }

    /// [`first_thread_region`]'s `COMPUTE_PGM_RSRC2`: five user SGPRs, 512 bytes of LDS.
    const FIRST_THREAD_RSRC2: u32 = 5 << 1 | 1 << 15;

    /// [`super::lower::first_thread_regions`]: the region behind a compare of the thread id with 0
    /// is the first thread's, in a group of one row of threads; not behind a compare with 1, nor
    /// with an `s_barrier` in it, nor where a scalar it writes is read after it, nor in a group
    /// that also has rows (only x is compared).
    #[test]
    fn a_region_behind_a_compare_of_the_thread_id_with_0_is_the_first_threads() {
        let regions = |k: u32, barrier: bool, read_after: bool, threads: [u32; 3]| {
            let body = first_thread_region(k, barrier, read_after);
            let b = build_fixture_rsrc2(&body, 128, true, FIRST_THREAD_RSRC2);
            super::lower::first_thread_regions(&b.p, &b.st, &b.io.inputs, threads).1
        };
        assert_eq!(regions(0x80, false, false, [128, 1, 1]), [0x34]);
        assert_eq!(regions(0x81, false, false, [128, 1, 1]), [0usize; 0]);
        assert_eq!(regions(0x80, true, false, [128, 1, 1]), [0usize; 0]);
        assert_eq!(regions(0x80, false, true, [128, 1, 1]), [0usize; 0]);
        assert_eq!(regions(0x80, false, false, [16, 8, 1]), [0usize; 0]);
    }

    /// The first thread's region on a host of 32-lane waves: the program translates as it is,
    /// in waves of 32 whose halves exchange, with the region as that thread's branch. Its LDS
    /// read and write need no meeting inside it (the group meets before the region and after
    /// it, besides the meetings of the accesses every thread makes), and its first-lane read is
    /// the thread's own, not the host wave's. The DXIL validates.
    #[test]
    fn the_first_threads_region_runs_alone_with_its_lds_accesses() {
        let body = first_thread_region(0x80, false, false);
        let b = build_fixture_rsrc2(&body, 128, true, FIRST_THREAD_RSRC2);
        let c = empty_container();
        let shader = with_host_wave32(true, || {
            super::emit(&c, &b.native, &b.p, &b.st, &b.io, &b.res)
        })
        .expect("the program translates");
        validate_dxil(&shader.dxil);
        assert_eq!(shader.form.name, "as is");
        assert_eq!(shader.form.layout, "halves exchanging");
        assert_eq!(shader.form.wave, Some(32));
        assert_eq!(shader.form.first_thread, [0x34]);
        assert!(shader.form.per_host_wave.is_empty());
        // made: the write every thread makes, and the meetings before and after the region;
        // left out: the read every thread makes after that, with no write since
        assert_eq!(shader.lds_meetings, [3, 1]);
        // Compared with 1 the region is not the first thread's: the program is translated in
        // another form, every thread walking the region.
        let other = first_thread_region(0x81, false, false);
        let b = build_fixture_rsrc2(&other, 128, true, FIRST_THREAD_RSRC2);
        let shader = with_host_wave32(true, || {
            super::emit(&c, &b.native, &b.p, &b.st, &b.io, &b.res)
        })
        .expect("the program translates");
        validate_dxil(&shader.dxil);
        assert!(shader.form.first_thread.is_empty());
        assert_ne!(shader.form.name, "as is");
    }
}
