//! NVIDIA Streamline (`sl.interposer.dll` and its plugins): the one way DLSS
//! and Reflex reach the card. Super Resolution and Ray Reconstruction
//! ([`upscaling`], for [`crate::dlss`]), frame generation ([`generation`],
//! for [`crate::framegen`]) and Reflex with its markers ([`reflex`], for
//! [`crate::reflex`]) are Streamline's features; NGX, which runs the models,
//! is set up and called by Streamline alone. What each call follows of
//! NVIDIA's guides is in `docs/notes/streamline.md`.
//!
//! It is loaded in every run whose folder has it, on an NVIDIA card
//! ([`load`]), whatever upscaler is chosen: its hooks have to be there before
//! the device's graphics queue and the swap chain are made, and the upscaler
//! and the generator change while the title runs. Without it (no files,
//! another card, an old driver) the queue and the swap chain are the
//! system's, there is no DLSS, and Reflex is the driver's own through NVAPI.
//! Each feature may be missing by itself ([`there`] says why).
//!
//! The integration is Streamline's "manual hooking": nothing of D3D12 or DXGI
//! is hooked globally. The device is the system's; only the graphics queue
//! ([`Loaded::device_made`]) and the swap chain ([`swap_chain_factory`]) are
//! made through Streamline's proxies, which it needs to see the presents: it
//! gives back at them what its features free.
//!
//! The files are looked for in the folder `streamline` beside the program or
//! the one `TEMPO_STREAMLINE_DIR` names ([`tempo_core::vendor::STREAMLINE`]).
//! The interposer's signature is checked before it is loaded; it checks its
//! plugins' itself. The layer downloads nothing and does not allow
//! Streamline's optional updates (`eAllowOTA`). NVIDIA's release build of the
//! interposer starts the driver's own updater all the same, and runs the
//! driver's copies of the plugins in place of the folder's where NVIDIA's app
//! has its DLSS override on: neither has a switch in its interface
//! (`docs/notes/streamline.md`).
//!
//! Most of Streamline's calls are not thread safe (`sl_core_api.h` and the
//! features' headers say which): those are made under [`calls`]. Constants,
//! frame tokens, markers and Reflex's sleep are, and are made without it.

// The tables are filled with what Streamline hands back as plain pointers.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

pub(crate) mod abi;
pub(crate) mod generation;
pub(crate) mod reflex;
pub(crate) mod upscaling;

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use windows::Win32::Graphics::Direct3D12::{ID3D12CommandQueue, ID3D12Device};
use windows::Win32::Graphics::Dxgi::{IDXGIFactory2, IDXGISwapChain3};
use windows::core::Interface;

use crate::camera::{IDENTITY, View, single};

const INTERPOSER: &str = "sl.interposer.dll";
/// The project NGX knows this program by: an identifier of ours.
const PROJECT_ID: &CStr = c"6e0c1f52-5b0a-4c1e-9d63-2f1a7c9b4d10";
const ENGINE_VERSION: &CStr = c"1.0";

/// What Streamline brings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Feature {
    SuperResolution,
    RayReconstruction,
    FrameGeneration,
    /// With the markers of a frame's stages (`sl.pcl`), which Reflex and frame
    /// generation go by.
    Reflex,
}

const FEATURES: usize = 4;

impl Feature {
    pub const ALL: [Feature; FEATURES] = [
        Feature::SuperResolution,
        Feature::RayReconstruction,
        Feature::FrameGeneration,
        Feature::Reflex,
    ];

    /// Its name, as the player reads it.
    pub fn name(self) -> &'static str {
        match self {
            Feature::SuperResolution => "DLSS",
            Feature::RayReconstruction => "DLSS Ray Reconstruction",
            Feature::FrameGeneration => "DLSS frame generation",
            Feature::Reflex => "NVIDIA Reflex",
        }
    }

    fn ids(self) -> &'static [u32] {
        match self {
            Feature::SuperResolution => &[abi::FEATURE_DLSS],
            Feature::RayReconstruction => &[abi::FEATURE_DLSS_RR],
            Feature::FrameGeneration => &[abi::FEATURE_DLSS_G],
            Feature::Reflex => &[abi::FEATURE_REFLEX, abi::FEATURE_PCL],
        }
    }

    /// The files it needs beside the interposer and `sl.common.dll`.
    fn files(self) -> &'static [&'static str] {
        match self {
            Feature::SuperResolution => &["sl.dlss.dll", "nvngx_dlss.dll"],
            Feature::RayReconstruction => &["sl.dlss_d.dll", "nvngx_dlssd.dll"],
            Feature::FrameGeneration => &["sl.dlss_g.dll", "nvngx_dlssg.dll"],
            Feature::Reflex => &["sl.reflex.dll", "sl.pcl.dll"],
        }
    }
}

/// What was found of each feature: there, or why not.
type Found = [Result<(), String>; FEATURES];

/// The interposer's exports (`sl_core_api.h`).
struct Core {
    init: abi::SlInit,
    is_feature_supported: abi::SlIsFeatureSupported,
    set_feature_loaded: abi::SlSetFeatureLoaded,
    evaluate_feature: abi::SlEvaluateFeature,
    free_resources: abi::SlFreeResources,
    set_tag_for_frame: abi::SlSetTagForFrame,
    get_feature_requirements: abi::SlGetFeatureRequirements,
    get_feature_version: abi::SlGetFeatureVersion,
    upgrade_interface: abi::SlUpgradeInterface,
    set_constants: abi::SlSetConstants,
    get_native_interface: abi::SlGetNativeInterface,
    get_feature_function: abi::SlGetFeatureFunction,
    get_new_frame_token: abi::SlGetNewFrameToken,
    set_d3d_device: abi::SlSetD3DDevice,
}

/// Streamline with the host device handed over.
struct Api {
    core: Core,
    found: Found,
    /// The versions of the features' models, where one is said.
    models: [Option<String>; FEATURES],
    super_resolution: Option<upscaling::SuperResolution>,
    ray_reconstruction: Option<upscaling::RayReconstruction>,
    generation: Option<generation::Functions>,
    reflex: Option<reflex::Functions>,
}

/// Streamline, or why it is not there; set once, as the host device is made.
static API: OnceLock<Result<Api, String>> = OnceLock::new();

fn api() -> Option<&'static Api> {
    API.get()?.as_ref().ok()
}

/// `feature` can be used in this run, or why not.
pub fn there(feature: Feature) -> Result<(), String> {
    match API.get() {
        None => Err("no host device".to_owned()),
        Some(Err(why)) => Err(why.clone()),
        Some(Ok(api)) => api.found[feature as usize].clone(),
    }
}

/// Streamline's calls that are not thread safe, one at a time.
static CALLS: Mutex<()> = Mutex::new(());

pub(crate) fn calls() -> MutexGuard<'static, ()> {
    CALLS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The folder of Streamline's files.
fn folder() -> Result<PathBuf, String> {
    tempo_core::vendor::STREAMLINE
        .of_this_run()
        .ok_or_else(|| "no folder for its files".to_owned())
}

/// Streamline loaded and initialised, before the host device is made.
pub(crate) struct Loaded {
    core: Core,
    found: Found,
}

/// Loads Streamline and asks it for every feature whose files are there. To
/// be called before the host device is made; `None` where the run goes on
/// without it, and the log says why.
pub(crate) fn load() -> Option<Loaded> {
    let loaded = crate::vendor::nvidia_only().and_then(|()| set_up());
    match loaded {
        Ok(loaded) => Some(loaded),
        Err(why) => {
            tracing::info!("Streamline: not used ({why}): no DLSS, Reflex by the driver's own API");
            let _ = API.set(Err(why));
            None
        }
    }
}

fn set_up() -> Result<Loaded, String> {
    let dir = folder()?;
    let interposer = std::path::absolute(dir.join(INTERPOSER)).map_err(|e| e.to_string())?;
    if !interposer.is_file() {
        return Err(format!("no {}", interposer.display()));
    }
    tempo_core::signature::verify(&interposer)?;
    let core = open(&interposer)?;
    let mut found: Found =
        Feature::ALL.map(
            |feature| match feature.files().iter().find(|f| !dir.join(f).is_file()) {
                Some(missing) => Err(format!("no {missing} in {}", dir.display())),
                None => Ok(()),
            },
        );
    with_reflex(&mut found);
    let asked: Vec<u32> = Feature::ALL
        .into_iter()
        .filter(|&f| found[f as usize].is_ok())
        .flat_map(|f| f.ids().iter().copied())
        .collect();
    initialise(&core, &dir, &asked)?;
    // The card the host device will be made on (`crate::host` chooses it).
    let luid = crate::host::host_adapter_luid().ok_or("no graphics adapter")?;
    let adapter = abi::AdapterInfo {
        base: abi::BaseStructure::new(abi::ADAPTER_INFO, 1),
        device_luid: std::ptr::from_ref(&luid).cast(),
        device_luid_size: size_of_val(&luid) as u32,
        vk_physical_device: std::ptr::null_mut(),
    };
    for feature in Feature::ALL {
        if found[feature as usize].is_ok() {
            found[feature as usize] = supported(&core, feature, &adapter);
        }
    }
    with_reflex(&mut found);
    tracing::info!(library = %interposer.display(), sdk = "2.14.16", "Streamline: loaded (manual hooking)");
    Ok(Loaded { core, found })
}

/// Frame generation does not run without Reflex.
fn with_reflex(found: &mut Found) {
    if let (Ok(()), Err(why)) = (
        &found[Feature::FrameGeneration as usize],
        &found[Feature::Reflex as usize],
    ) {
        let why = format!("it needs NVIDIA Reflex, which is not there: {why}");
        found[Feature::FrameGeneration as usize] = Err(why);
    }
}

/// `slInit` for the features `asked`, whose plugins and models are in `dir`.
fn initialise(core: &Core, dir: &Path, asked: &[u32]) -> Result<(), String> {
    let plugins = wide(dir);
    let paths = [plugins.as_ptr()];
    let log_dir = std::env::var_os("TEMPO_STREAMLINE_LOG")
        .filter(|v| !v.is_empty() && v != "0")
        .map(|v| wide(Path::new(&v)));
    let preferences = abi::Preferences {
        base: abi::BaseStructure::new(abi::PREFERENCES, 1),
        show_console: false,
        log_level: if log_dir.is_some() {
            abi::LOG_VERBOSE
        } else {
            abi::LOG_DEFAULT
        },
        paths_to_plugins: paths.as_ptr(),
        num_paths_to_plugins: paths.len() as u32,
        path_to_logs_and_data: log_dir.as_ref().map_or(std::ptr::null(), |w| w.as_ptr()),
        allocate_callback: std::ptr::null(),
        release_callback: std::ptr::null(),
        log_message_callback: Some(log_message),
        // The lists' state is put back by the layer (`State::after_foreign`);
        // no `eAllowOTA`: no optional update is asked of the driver's updater.
        flags: abi::DISABLE_CL_STATE_TRACKING
            | abi::DISABLE_DEBUG_TEXT
            | abi::USE_MANUAL_HOOKING
            | abi::USE_DXGI_FACTORY_PROXY
            | abi::USE_FRAME_BASED_RESOURCE_TAGGING,
        features_to_load: asked.as_ptr(),
        num_features_to_load: asked.len() as u32,
        application_id: 0,
        engine: abi::ENGINE_CUSTOM,
        engine_version: ENGINE_VERSION.as_ptr(),
        project_id: PROJECT_ID.as_ptr(),
        render_api: abi::RENDER_API_D3D12,
    };
    // SAFETY: filled preferences; the library copies what it keeps.
    match unsafe { (core.init)(&preferences, abi::SDK_VERSION) } {
        abi::RESULT_OK => Ok(()),
        code => Err(failed("slInit", code)),
    }
}

/// `call` answered `code`: for a message.
fn failed(call: &str, code: i32) -> String {
    format!("{call}: {} ({code})", abi::result_name(code))
}

/// Whether the card, its driver and the system have `feature`, or why not.
fn supported(core: &Core, feature: Feature, adapter: &abi::AdapterInfo) -> Result<(), String> {
    for &id in feature.ids() {
        // SAFETY: an adapter description that lives through the call.
        let code = unsafe { (core.is_feature_supported)(id, adapter) };
        let needs = requirements(core, id);
        if code != abi::RESULT_OK {
            let hint = match code {
                abi::RESULT_OS_DISABLED_HWS => {
                    " (turn on Hardware-accelerated GPU scheduling in Windows' graphics settings)"
                }
                abi::RESULT_DRIVER_OUT_OF_DATE => " (update the NVIDIA driver)",
                _ => "",
            };
            return Err(format!(
                "not supported here: {} ({code}){hint}; {needs}",
                abi::result_name(code)
            ));
        }
        tracing::debug!(
            id,
            requirements = needs,
            "Streamline: {} is supported",
            feature.name()
        );
    }
    Ok(())
}

fn requirements(core: &Core, id: u32) -> String {
    // SAFETY: plain data; pointers null, counts zero.
    let mut r: abi::FeatureRequirements = unsafe { std::mem::zeroed() };
    r.base = abi::BaseStructure::new(abi::FEATURE_REQUIREMENTS, 2);
    // SAFETY: a structure to fill.
    if unsafe { (core.get_feature_requirements)(id, &mut r) } != abi::RESULT_OK {
        return "requirements not known".into();
    }
    let also = |bit: u32, text: &'static str| if r.flags & bit != 0 { text } else { "" };
    format!(
        "OS {} (needs {}), driver {} (needs {}){}{}",
        r.os_version_detected,
        r.os_version_required,
        r.driver_version_detected,
        r.driver_version_required,
        also(
            abi::REQUIRES_HARDWARE_SCHEDULING,
            ", hardware GPU scheduling"
        ),
        also(abi::REQUIRES_VSYNC_OFF, ", v-sync off"),
    )
}

fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// The interposer at `path`, for the run, and its exports.
fn open(path: &Path) -> Result<Core, String> {
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
        LoadLibraryExW,
    };
    let file = wide(path);
    // Its own folder and System32 only, never the current folder.
    // SAFETY: a terminated full path.
    let module = unsafe {
        LoadLibraryExW(
            file.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    if module.is_null() {
        return Err(format!(
            "{INTERPOSER} did not load ({})",
            std::io::Error::last_os_error()
        ));
    }
    let find = |name: &CStr| {
        // SAFETY: a loaded module and a terminated name.
        unsafe { GetProcAddress(module, name.as_ptr().cast()) }
            .map(|f| f as *const c_void)
            .ok_or_else(|| format!("{INTERPOSER} has no {}", name.to_string_lossy()))
    };
    macro_rules! get {
        ($name:literal, $t:ty) => {
            // SAFETY: the export of that name has the header's signature.
            unsafe { std::mem::transmute::<*const c_void, $t>(find($name)?) }
        };
    }
    Ok(Core {
        init: get!(c"slInit", abi::SlInit),
        is_feature_supported: get!(c"slIsFeatureSupported", abi::SlIsFeatureSupported),
        set_feature_loaded: get!(c"slSetFeatureLoaded", abi::SlSetFeatureLoaded),
        evaluate_feature: get!(c"slEvaluateFeature", abi::SlEvaluateFeature),
        free_resources: get!(c"slFreeResources", abi::SlFreeResources),
        set_tag_for_frame: get!(c"slSetTagForFrame", abi::SlSetTagForFrame),
        get_feature_requirements: get!(c"slGetFeatureRequirements", abi::SlGetFeatureRequirements),
        get_feature_version: get!(c"slGetFeatureVersion", abi::SlGetFeatureVersion),
        upgrade_interface: get!(c"slUpgradeInterface", abi::SlUpgradeInterface),
        set_constants: get!(c"slSetConstants", abi::SlSetConstants),
        get_native_interface: get!(c"slGetNativeInterface", abi::SlGetNativeInterface),
        get_feature_function: get!(c"slGetFeatureFunction", abi::SlGetFeatureFunction),
        get_new_frame_token: get!(c"slGetNewFrameToken", abi::SlGetNewFrameToken),
        set_d3d_device: get!(c"slSetD3DDevice", abi::SlSetD3DDevice),
    })
}

/// A feature's own function (`slGetFeatureFunction`), as `$t`.
macro_rules! function_of {
    ($core:expr, $id:expr, $name:literal, $t:ty) => {
        $crate::streamline::feature_function($core, $id, $name).map(|f| {
            // SAFETY: the function of that name has the header's signature.
            unsafe { std::mem::transmute::<*mut std::ffi::c_void, $t>(f) }
        })
    };
}
use function_of;

fn feature_function(core: &Core, id: u32, name: &CStr) -> Result<*mut c_void, String> {
    let mut f = std::ptr::null_mut();
    // SAFETY: a terminated name and an out pointer.
    let code = unsafe { (core.get_feature_function)(id, name.as_ptr(), &mut f) };
    if code != abi::RESULT_OK || f.is_null() {
        return Err(failed(&name.to_string_lossy(), code));
    }
    Ok(f)
}

impl Loaded {
    /// The host device is made: Streamline is given it and the features'
    /// functions are fetched. What it gives back is Streamline's proxy of the
    /// device, to make the graphics queue through ([`queue_made`]); `None` to
    /// make the queue as without Streamline.
    pub(crate) fn device_made(self, device: &ID3D12Device) -> Option<ID3D12Device> {
        let Loaded { core, mut found } = self;
        // SAFETY: the native device, which lives as long as the process.
        let code = unsafe { (core.set_d3d_device)(device.as_raw()) };
        if code != abi::RESULT_OK {
            let why = failed("slSetD3DDevice", code);
            tracing::warn!("Streamline: {why}; the run goes on without it");
            let _ = API.set(Err(why));
            return None;
        }
        fn fetch<T>(
            found: &mut Found,
            feature: Feature,
            functions: impl FnOnce() -> Result<T, String>,
        ) -> Option<T> {
            let found = &mut found[feature as usize];
            found.as_ref().ok()?;
            functions().map_err(|why| *found = Err(why)).ok()
        }
        let super_resolution = fetch(&mut found, Feature::SuperResolution, || {
            upscaling::SuperResolution::of(&core)
        });
        let ray_reconstruction = fetch(&mut found, Feature::RayReconstruction, || {
            upscaling::RayReconstruction::of(&core)
        });
        let generation = fetch(&mut found, Feature::FrameGeneration, || {
            generation::Functions::of(&core)
        });
        let reflex = fetch(&mut found, Feature::Reflex, || reflex::Functions::of(&core));
        with_reflex(&mut found);
        let models = Feature::ALL.map(|feature| {
            if let Err(why) = &found[feature as usize] {
                tracing::warn!("Streamline: no {}: {why}", feature.name());
                return None;
            }
            let (plugin, model) = versions(&core, feature.ids()[0])?;
            let model = model.map(|model| model.to_string());
            tracing::info!(
                plugin = %plugin,
                model = model.as_deref().unwrap_or("none"),
                "Streamline: {} is there",
                feature.name()
            );
            model
        });
        // The device through its proxy, whose queue Streamline knows.
        let proxy = upgraded(&core, device);
        let _ = API.set(Ok(Api {
            core,
            found,
            models,
            super_resolution,
            ray_reconstruction,
            generation,
            reflex,
        }));
        let proxy = proxy
            .inspect_err(|why| tracing::warn!("Streamline: the device has no proxy: {why}"))
            .ok()?;
        Some(DEVICE.get_or_init(|| Proxy(proxy)).0.clone())
    }
}

/// Streamline's own version of a feature, and its model's where it has one.
fn versions(core: &Core, id: u32) -> Option<(abi::Version, Option<abi::Version>)> {
    let mut version = abi::FeatureVersion {
        base: abi::BaseStructure::new(abi::FEATURE_VERSION, 1),
        version_sl: abi::Version::default(),
        version_ngx: abi::Version::default(),
    };
    // SAFETY: a structure to fill.
    let code = unsafe { (core.get_feature_version)(id, &mut version) };
    let model = version.version_ngx;
    (code == abi::RESULT_OK).then(|| {
        (
            version.version_sl,
            (model != abi::Version::default()).then_some(model),
        )
    })
}

/// The version of the model that does `feature`, where Streamline says one.
pub(crate) fn model_version(feature: Feature) -> Option<String> {
    api()?.models[feature as usize].clone()
}

/// Streamline's proxy of `object`, a DXGI or D3D12 interface.
fn upgraded<T: Interface>(core: &Core, object: &T) -> Result<T, String> {
    let mut raw = object.as_raw();
    // SAFETY: a live object; on success `raw` is a new proxy that holds its
    // own reference to it.
    let code = unsafe { (core.upgrade_interface)(&mut raw) };
    if code != abi::RESULT_OK || raw.is_null() || raw == object.as_raw() {
        return Err(failed("slUpgradeInterface", code));
    }
    // SAFETY: the proxy's one reference, now ours.
    Ok(unsafe { T::from_raw(raw) })
}

struct Proxy<T>(T);

// SAFETY: D3D12 objects are free-threaded.
unsafe impl<T> Send for Proxy<T> {}
// SAFETY: as above.
unsafe impl<T> Sync for Proxy<T> {}

/// The host device's proxy, for the run: the queue's points at it without a
/// reference of its own (`d3d12CommandQueue.cpp`, `m_device`).
static DEVICE: OnceLock<Proxy<ID3D12Device>> = OnceLock::new();
/// The graphics queue's proxy, which the swap chain is made on.
static QUEUE: OnceLock<Proxy<ID3D12CommandQueue>> = OnceLock::new();

/// `proxy` is the graphics queue made through the device's proxy
/// ([`Loaded::device_made`]): the native one behind it, for all the host's
/// work. `None` if there is none; the host then makes its own.
pub(crate) fn queue_made(proxy: ID3D12CommandQueue) -> Option<ID3D12CommandQueue> {
    let api = api()?;
    let mut native = std::ptr::null_mut();
    // SAFETY: a proxy queue; the native one comes back with a reference.
    let code = unsafe { (api.core.get_native_interface)(proxy.as_raw(), &mut native) };
    if code != abi::RESULT_OK || native.is_null() {
        tracing::warn!(
            "Streamline: no native queue behind its proxy: {}",
            failed("slGetNativeInterface", code)
        );
        return None;
    }
    let _ = QUEUE.set(Proxy(proxy));
    // SAFETY: the reference slGetNativeInterface added.
    Some(unsafe { ID3D12CommandQueue::from_raw(native) })
}

/// For the swap chain: Streamline's proxy of `factory` and of the graphics
/// queue, to make it through; `None` to make it as without Streamline.
pub(crate) fn swap_chain_factory(
    factory: &IDXGIFactory2,
) -> Option<(IDXGIFactory2, ID3D12CommandQueue)> {
    let queue = QUEUE.get()?.0.clone();
    match upgraded(&api()?.core, factory) {
        Ok(proxy) => Some((proxy, queue)),
        Err(why) => {
            tracing::warn!("Streamline: the DXGI factory has no proxy: {why}");
            None
        }
    }
}

/// A swap chain not made through [`swap_chain_factory`] (Intel's, whose
/// presents generate frames), as Streamline's proxy of it. Streamline gives
/// back what its features free, the models' memory with it, at the presents it
/// sees and never without them: 0.5 GB at 4K for each change of DLSS's size or
/// mode, 0.8 GB with Ray Reconstruction (`docs/notes/streamline.md`).
pub(crate) fn swap_chain_of_another(swap_chain: IDXGISwapChain3) -> IDXGISwapChain3 {
    let Some(api) = api() else {
        return swap_chain;
    };
    match upgraded(&api.core, &swap_chain) {
        Ok(proxy) => proxy,
        Err(why) => {
            tracing::warn!("Streamline: the swap chain has no proxy: {why}");
            swap_chain
        }
    }
}

/// The token of the frame numbered `index`. Streamline keeps few of them (a
/// ring): used at once, never kept.
fn token(core: &Core, index: u32) -> Option<*mut abi::FrameToken> {
    let mut token = std::ptr::null_mut();
    // SAFETY: an out pointer and an index.
    let code = unsafe { (core.get_new_frame_token)(&mut token, &index) };
    said("slGetNewFrameToken", code);
    (code == abi::RESULT_OK && !token.is_null()).then_some(token)
}

/// A frame of the title's as Streamline's constants tell it
/// ([`Seen::constants`]).
pub(crate) struct Seen<'a> {
    pub view: &'a View,
    /// The frame before's; its own where there was none.
    pub before: &'a View,
    /// In render pixels, as the upscaler is given it.
    pub jitter: [f32; 2],
    /// Multiplies the motion vectors into pixels of `vectors_size`.
    pub vectors_scale: [f32; 2],
    pub vectors_size: [u32; 2],
    pub reset: bool,
    pub depth_inverted: bool,
    pub vectors_jittered: bool,
}

impl Seen<'_> {
    /// `sl::Constants`: every value given (Streamline warns of one left
    /// invalid), the matrices by rows and without jitter, the motion vectors'
    /// scale to parts of the picture's size.
    fn constants(&self) -> abi::Constants {
        let view = self.view;
        let [right, up, forward, position] = view.axes();
        // No value that is not a number reaches a model (one spreads as
        // pink and white blobs), nor a scale of 0. From ZerefDragnee1l
        // (larp 3c88d8940 and 1fd05bbf0; GPL-3.0-or-later).
        let jitter = self.jitter.map(|v| if v.is_finite() { v } else { 0.0 });
        let scale = |i: usize| {
            let scale = self.vectors_scale[i];
            let sound = scale.is_finite() && scale != 0.0;
            (if sound { scale } else { 1.0 }) / self.vectors_size[i].max(1) as f32
        };
        abi::Constants {
            base: abi::BaseStructure::new(abi::CONSTANTS, 2),
            camera_view_to_clip: single(&view.to_clip),
            clip_to_camera_view: single(&view.from_clip),
            clip_to_lens_clip: IDENTITY,
            clip_to_prev_clip: single(&view.clip_to_clip_of(self.before)),
            prev_clip_to_clip: single(&self.before.clip_to_clip_of(view)),
            jitter_offset: jitter,
            mvec_scale: [scale(0), scale(1)],
            camera_pinhole_offset: [0.0, 0.0],
            camera_pos: position,
            camera_up: up,
            camera_right: right,
            camera_fwd: forward,
            camera_near: view.near,
            camera_far: view.far,
            camera_fov: view.fov,
            camera_aspect_ratio: view.aspect,
            motion_vectors_invalid_value: abi::INVALID_FLOAT,
            depth_inverted: abi::boolean(self.depth_inverted),
            // The title's vectors hold the camera's motion too.
            camera_motion_included: abi::TRUE,
            motion_vectors_3d: abi::FALSE,
            reset: abi::boolean(self.reset),
            orthographic_projection: abi::FALSE,
            motion_vectors_dilated: abi::FALSE,
            motion_vectors_jittered: abi::boolean(self.vectors_jittered),
            min_relative_linear_depth_object_separation: 40.0,
        }
    }
}

/// `call` answered `code`: said once for each failure of each call.
fn said(call: &'static str, code: i32) {
    static SAID: Mutex<Vec<(&str, i32)>> = Mutex::new(Vec::new());
    if abi::done(code) {
        return;
    }
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if !said.contains(&(call, code)) {
        said.push((call, code));
        tracing::warn!("Streamline: {} (said once)", failed(call, code));
    }
}

/// How often a line of Streamline's own log is written again.
const EVERY: u64 = 1000;

/// Streamline's own log lines: errors and warnings in the log (each the first
/// time and then every [`EVERY`]), the rest at debug. It calls this from a
/// thread of its own, some time after the call the line is about.
unsafe extern "C" fn log_message(kind: u32, message: *const c_char) {
    if message.is_null() {
        return;
    }
    // SAFETY: a terminated message for the call.
    let text = unsafe { CStr::from_ptr(message) }.to_string_lossy();
    let text = text.trim_end();
    if !matches!(kind, abi::LOG_ERROR | abi::LOG_WARN) {
        tracing::debug!(target: "streamline", "{text}");
        return;
    }
    upscaling::heard(text);
    static SEEN: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);
    // Without its leading `[time][thread]` marks, which change.
    let key = text.rsplit(']').next().unwrap_or(text).trim().to_owned();
    let times = {
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        let seen = seen.get_or_insert_with(HashMap::new);
        if seen.len() >= 4096 && !seen.contains_key(&key) {
            1
        } else {
            let n = seen.entry(key).or_insert(0);
            *n += 1;
            *n
        }
    };
    if times != 1 && !times.is_multiple_of(EVERY) {
        return;
    }
    if kind == abi::LOG_ERROR {
        tracing::error!(target: "streamline", times, "{text}");
    } else {
        tracing::warn!(target: "streamline", times, "{text}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_value_that_is_not_a_number_reaches_a_model() {
        let view = View::still([0.1, 5000.0], 1.0, 16.0 / 9.0, true);
        let constants = |jitter, vectors_scale| {
            Seen {
                view: &view,
                before: &view,
                jitter,
                vectors_scale,
                vectors_size: [1, 1],
                reset: false,
                depth_inverted: true,
                vectors_jittered: false,
            }
            .constants()
        };
        let c = constants([f32::NAN, f32::INFINITY], [f32::NAN, 0.0]);
        assert_eq!((c.jitter_offset, c.mvec_scale), ([0.0; 2], [1.0; 2]));
        let c = constants([0.25, -0.5], [-1.0, -0.5]);
        assert_eq!(
            (c.jitter_offset, c.mvec_scale),
            ([0.25, -0.5], [-1.0, -0.5])
        );
    }

    #[test]
    fn the_constants_leave_no_value_unset() {
        let view = View::still([0.1, 5000.0], 1.0, 16.0 / 9.0, true);
        let c = Seen {
            view: &view,
            before: &view,
            jitter: [0.25, -0.5],
            vectors_scale: [1920.0, -1080.0],
            vectors_size: [1920, 1080],
            reset: true,
            depth_inverted: true,
            vectors_jittered: false,
        }
        .constants();
        // Pixels to parts of the picture.
        assert_eq!(c.mvec_scale, [1.0, -1.0]);
        assert_eq!(c.jitter_offset, [0.25, -0.5]);
        assert_eq!((c.reset, c.depth_inverted), (abi::TRUE, abi::TRUE));
        assert_eq!(c.camera_motion_included, abi::TRUE);
        for m in [
            c.camera_view_to_clip,
            c.clip_to_camera_view,
            c.clip_to_prev_clip,
            c.prev_clip_to_clip,
        ] {
            assert!(m.iter().flatten().all(|v| v.is_finite() && *v != f32::MAX));
        }
        for v in [c.camera_pos, c.camera_up, c.camera_right, c.camera_fwd] {
            assert!(v.iter().all(|v| v.is_finite()));
        }
        // Inverted depth: the near plane is 1, the far one 0.
        let clip = |z: f32| {
            let m = c.camera_view_to_clip;
            (z * m[2][2] + m[3][2]) / (z * m[2][3] + m[3][3])
        };
        assert!((clip(-0.1) - 1.0).abs() < 1e-4 && clip(-5000.0).abs() < 1e-4);
    }

    #[test]
    fn each_feature_names_its_files_and_ids() {
        for feature in Feature::ALL {
            assert_eq!(Feature::ALL[feature as usize], feature);
            assert!(!feature.files().is_empty() && !feature.ids().is_empty());
        }
    }
}
