//! DLSS Super Resolution (`sl.dlss`) and Ray Reconstruction (`sl.dlss_d`):
//! an evaluation recorded into a list of the host's, for [`crate::dlss`].
//!
//! Streamline makes a model's feature at the first evaluation of a viewport,
//! from the options, the constants and the tags given then, and again when
//! its options change; [`Viewport`] stands for one feature here, so that the
//! layer decides when one is let go of. An evaluation is numbered by a
//! counter of its own, not by the frame's number: its constants may be given
//! only once for a number and a viewport, and a title that asks for two
//! pictures in a frame has two.

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::core::Interface;

use super::{Core, Seen, abi, api, calls, failed, function_of, said, token};

/// `sl.dlss`'s functions.
pub(super) struct SuperResolution {
    optimal: abi::SlDlssGetOptimalSettings,
    set_options: abi::SlDlssSetOptions,
}

impl SuperResolution {
    pub(super) fn of(core: &Core) -> Result<Self, String> {
        let id = abi::FEATURE_DLSS;
        Ok(SuperResolution {
            optimal: function_of!(
                core,
                id,
                c"slDLSSGetOptimalSettings",
                abi::SlDlssGetOptimalSettings
            )?,
            set_options: function_of!(core, id, c"slDLSSSetOptions", abi::SlDlssSetOptions)?,
        })
    }
}

/// `sl.dlss_d`'s functions.
pub(super) struct RayReconstruction {
    optimal: abi::SlDlssdGetOptimalSettings,
    set_options: abi::SlDlssdSetOptions,
}

impl RayReconstruction {
    pub(super) fn of(core: &Core) -> Result<Self, String> {
        let id = abi::FEATURE_DLSS_RR;
        Ok(RayReconstruction {
            optimal: function_of!(
                core,
                id,
                c"slDLSSDGetOptimalSettings",
                abi::SlDlssdGetOptimalSettings
            )?,
            set_options: function_of!(core, id, c"slDLSSDSetOptions", abi::SlDlssdSetOptions)?,
        })
    }
}

/// Which of the two does the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Model {
    SuperResolution,
    RayReconstruction,
}

impl Model {
    fn id(self) -> u32 {
        match self {
            Model::SuperResolution => abi::FEATURE_DLSS,
            Model::RayReconstruction => abi::FEATURE_DLSS_RR,
        }
    }
}

/// How much smaller than the output the title's picture is, by the name
/// NVIDIA gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Dlaa,
    Quality,
    Balanced,
    Performance,
    UltraPerformance,
}

impl Mode {
    pub(crate) const ALL: [Mode; 5] = [
        Mode::Dlaa,
        Mode::Quality,
        Mode::Balanced,
        Mode::Performance,
        Mode::UltraPerformance,
    ];

    fn number(self) -> u32 {
        match self {
            Mode::Dlaa => abi::DLSS_DLAA,
            Mode::Quality => abi::DLSS_MAX_QUALITY,
            Mode::Balanced => abi::DLSS_BALANCED,
            Mode::Performance => abi::DLSS_MAX_PERFORMANCE,
            Mode::UltraPerformance => abi::DLSS_ULTRA_PERFORMANCE,
        }
    }
}

/// What a model is asked for besides its inputs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Options {
    pub mode: Mode,
    /// The model's preset by its number, 0 for NVIDIA's own choice.
    pub preset: u32,
    pub output: [u32; 2],
    /// The colour is linear, not yet tone mapped.
    pub hdr: bool,
    /// The model finds the exposure itself (Super Resolution only: Ray
    /// Reconstruction always does).
    pub auto_exposure: bool,
    pub pre_exposure: f32,
}

/// The render sizes a mode takes for an output size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sizes {
    pub optimal: [u32; 2],
    pub least: [u32; 2],
    pub most: [u32; 2],
}

/// The render sizes `model` takes in `mode` for `output`, or why it takes none.
pub(crate) fn sizes(model: Model, mode: Mode, output: [u32; 2]) -> Result<Sizes, String> {
    let api = api().ok_or("Streamline is not there")?;
    let missing = "its functions are not there";
    let _one = calls();
    let (settings, call, code) = match model {
        Model::SuperResolution => {
            let functions = api.super_resolution.as_ref().ok_or(missing)?;
            let options = abi::DlssOptions::new(mode.number(), output, 0);
            let mut settings = abi::DlssOptimalSettings::of(abi::DLSS_OPTIMAL_SETTINGS);
            // SAFETY: filled options and a structure to fill.
            let code = unsafe { (functions.optimal)(&options, &mut settings) };
            (settings, "slDLSSGetOptimalSettings", code)
        }
        Model::RayReconstruction => {
            let functions = api.ray_reconstruction.as_ref().ok_or(missing)?;
            let options = abi::DlssdOptions::new(mode.number(), output, 0);
            let mut settings = abi::DlssOptimalSettings::of(abi::DLSSD_OPTIMAL_SETTINGS);
            // SAFETY: as above.
            let code = unsafe { (functions.optimal)(&options, &mut settings) };
            (settings, "slDLSSDGetOptimalSettings", code)
        }
    };
    if !abi::done(code) {
        return Err(failed(call, code));
    }
    Ok(Sizes {
        optimal: [
            settings.optimal_render_width,
            settings.optimal_render_height,
        ],
        least: [settings.render_width_min, settings.render_height_min],
        most: [settings.render_width_max, settings.render_height_max],
    })
}

/// A model's feature, from its first evaluation to the drop: made by
/// Streamline when first evaluated, freed here. Whoever records an evaluation
/// keeps a share until the card is done with it, as freeing is at once.
pub(crate) struct Viewport {
    id: u32,
    model: Model,
    evaluated: AtomicBool,
}

/// The viewports in use, a bit each; the first is frame generation's
/// ([`super::generation`]).
static VIEWPORTS: AtomicU32 = AtomicU32::new(1 << super::generation::VIEWPORT);
/// How many there may be at once: past what the models say they take (four),
/// they only warn.
const MOST_VIEWPORTS: u32 = 8;

impl Viewport {
    /// A new one, or `None` with all of them in use (features replaced that
    /// the card is not done with).
    pub(crate) fn new(model: Model) -> Option<Viewport> {
        let mut id = 0;
        VIEWPORTS
            .fetch_update(Relaxed, Relaxed, |used| {
                id = used.trailing_ones();
                (id < MOST_VIEWPORTS).then_some(used | 1 << id)
            })
            .ok()?;
        Some(Viewport {
            id,
            model,
            evaluated: AtomicBool::new(false),
        })
    }
}

impl Drop for Viewport {
    fn drop(&mut self) {
        if self.evaluated.load(Relaxed)
            && let Some(api) = api()
        {
            let handle = abi::ViewportHandle::new(self.id);
            let _one = calls();
            // SAFETY: a viewport whose evaluations have all run.
            let code = unsafe { (api.core.free_resources)(self.model.id(), &handle) };
            said("slFreeResources", code);
        }
        VIEWPORTS.fetch_and(!(1 << self.id), Relaxed);
    }
}

/// The pictures of an evaluation: all but `output` in the state a compute pass
/// reads them in ([`READ`]), it in the one it writes ([`WRITE`]).
pub(crate) struct Inputs<'a> {
    pub color: &'a ID3D12Resource,
    pub depth: &'a ID3D12Resource,
    pub vectors: &'a ID3D12Resource,
    pub output: &'a ID3D12Resource,
    pub exposure: Option<&'a ID3D12Resource>,
    /// Where the picture should follow the current frame.
    pub reactive: Option<&'a ID3D12Resource>,
    /// Ray Reconstruction's.
    pub guides: Option<Guides<'a>>,
    /// The part of the colour, the depth and the guides that counts.
    pub render: [u32; 2],
}

/// What Ray Reconstruction is told of the surfaces besides.
pub(crate) struct Guides<'a> {
    pub albedo: &'a ID3D12Resource,
    pub specular_albedo: &'a ID3D12Resource,
    /// The normals in the world, the roughness (linear) in their alpha.
    pub normal_roughness: &'a ID3D12Resource,
    pub hit_distance: Option<&'a ID3D12Resource>,
}

const READ: u32 = 0x40;
const WRITE: u32 = 0x8;

/// Evaluations, numbered.
static NUMBER: AtomicU32 = AtomicU32::new(0);

/// Records an evaluation of `viewport`'s model into `list` (an open host
/// list, whose state is then a foreign call's). Err: Streamline refused it.
/// An evaluation NGX itself refuses is only told in the log ([`gave_out`]).
pub(crate) fn evaluate(
    list: *mut c_void,
    viewport: &Viewport,
    options: &Options,
    seen: &Seen,
    inputs: &Inputs,
) -> Result<(), String> {
    let api = api().ok_or("Streamline is not there")?;
    let handle = abi::ViewportHandle::new(viewport.id);
    let _one = calls();
    set_options(api, viewport.model, &handle, options, seen)?;
    let number = NUMBER.fetch_add(1, Relaxed).wrapping_add(1);
    let frame = || token(&api.core, number).ok_or("no frame token");
    let constants = seen.constants();
    // SAFETY: filled constants for a number not used before.
    let code = unsafe { (api.core.set_constants)(&constants, frame()?, &handle) };
    if !abi::done(code) {
        return Err(failed("slSetConstants", code));
    }

    let render = abi::Extent::sized(inputs.render);
    let whole = abi::Extent::default();
    let guides = inputs.guides.as_ref();
    let pictures = [
        (Some(inputs.color), abi::BUFFER_SCALING_INPUT_COLOR, render),
        (
            Some(inputs.output),
            abi::BUFFER_SCALING_OUTPUT_COLOR,
            abi::Extent::sized(options.output),
        ),
        (Some(inputs.depth), abi::BUFFER_DEPTH, render),
        (
            Some(inputs.vectors),
            abi::BUFFER_MOTION_VECTORS,
            abi::Extent::sized(seen.vectors_size),
        ),
        (inputs.exposure, abi::BUFFER_EXPOSURE, whole),
        (inputs.reactive, abi::BUFFER_BIAS_CURRENT_COLOR_HINT, render),
        (guides.map(|g| g.albedo), abi::BUFFER_ALBEDO, render),
        (
            guides.map(|g| g.specular_albedo),
            abi::BUFFER_SPECULAR_ALBEDO,
            render,
        ),
        (
            guides.map(|g| g.normal_roughness),
            abi::BUFFER_NORMAL_ROUGHNESS,
            render,
        ),
        (
            guides.and_then(|g| g.hit_distance),
            abi::BUFFER_SPECULAR_HIT_DISTANCE,
            render,
        ),
    ];
    let mut resources = pictures.map(|(picture, kind, _)| {
        let state = if kind == abi::BUFFER_SCALING_OUTPUT_COLOR {
            WRITE
        } else {
            READ
        };
        abi::Resource::texture(
            picture.map_or(std::ptr::null_mut(), ID3D12Resource::as_raw),
            state,
        )
    });
    // The tags are this evaluation's alone, given with it (the guide's
    // "local" tags): none is left for the next.
    let mut tags = Vec::with_capacity(pictures.len());
    for ((picture, kind, extent), resource) in pictures.iter().zip(&mut resources) {
        if picture.is_some() {
            tags.push(abi::ResourceTag::new(
                resource,
                *kind,
                abi::VALID_UNTIL_EVALUATE,
                *extent,
            ));
        }
    }
    let chain: Vec<*const abi::BaseStructure> = std::iter::once(&raw const handle.base)
        .chain(tags.iter().map(|tag| &raw const tag.base))
        .collect();
    viewport.evaluated.store(true, Relaxed);
    // SAFETY: an open list, and tags of live textures in the states said.
    let code = unsafe {
        (api.core.evaluate_feature)(
            viewport.model.id(),
            frame()?,
            chain.as_ptr(),
            chain.len() as u32,
            list,
        )
    };
    if abi::done(code) {
        Ok(())
    } else {
        Err(failed("slEvaluateFeature", code))
    }
}

/// The options of an evaluation. They are given before each: the models of all
/// viewports share NGX's one set of parameters.
fn set_options(
    api: &super::Api,
    model: Model,
    handle: &abi::ViewportHandle,
    options: &Options,
    seen: &Seen,
) -> Result<(), String> {
    let missing = "its functions are not there";
    let (mode, output, preset) = (options.mode.number(), options.output, options.preset);
    let (call, code) = match model {
        Model::SuperResolution => {
            let functions = api.super_resolution.as_ref().ok_or(missing)?;
            let options = abi::DlssOptions {
                pre_exposure: options.pre_exposure,
                color_buffers_hdr: abi::boolean(options.hdr),
                use_auto_exposure: abi::boolean(options.auto_exposure),
                ..abi::DlssOptions::new(mode, output, preset)
            };
            // SAFETY: filled options.
            ("slDLSSSetOptions", unsafe {
                (functions.set_options)(handle, &options)
            })
        }
        Model::RayReconstruction => {
            let functions = api.ray_reconstruction.as_ref().ok_or(missing)?;
            let options = abi::DlssdOptions {
                pre_exposure: options.pre_exposure,
                color_buffers_hdr: abi::boolean(options.hdr),
                world_to_camera_view: crate::camera::single(&seen.view.from_world),
                camera_view_to_world: crate::camera::single(&seen.view.to_world),
                ..abi::DlssdOptions::new(mode, output, preset)
            };
            // SAFETY: as above.
            ("slDLSSDSetOptions", unsafe {
                (functions.set_options)(handle, &options)
            })
        }
    };
    if abi::done(code) {
        Ok(())
    } else {
        Err(failed(call, code))
    }
}

/// NGX calls that failed since they were last asked for, by model.
static GAVE_OUT: [Mutex<Option<String>>; 2] = [Mutex::new(None), Mutex::new(None)];

/// The model of a failed NGX call, if `text` is Streamline's line of one:
/// `… [sl.dlss] NGX evaluate feature (D3D12) failed 0x…`.
fn ngx_failure(text: &str) -> Option<Model> {
    let model = if text.contains("[sl.dlss_d]") {
        Model::RayReconstruction
    } else if text.contains("[sl.dlss]") {
        Model::SuperResolution
    } else {
        return None;
    };
    let of_a_picture = text.contains("NGX create") || text.contains("NGX evaluate");
    (of_a_picture && text.contains("failed")).then_some(model)
}

/// An error line of Streamline's log.
pub(super) fn heard(text: &str) {
    if let Some(model) = ngx_failure(text) {
        *GAVE_OUT[model as usize]
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(text.to_owned());
    }
}

/// An NGX call for `model` failed since this was last asked: Streamline's line
/// of it. `slEvaluateFeature` answers "ok" to one, and its log, which comes a
/// moment later, is the only place that tells.
pub(crate) fn gave_out(model: Model) -> Option<String> {
    GAVE_OUT[model as usize]
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_tells_whose_ngx_call_failed() {
        let line = |plugin: &str, what: &str| format!("[12:00:00][tid:1] [{plugin}] {what}");
        for (plugin, model) in [
            ("sl.dlss", Some(Model::SuperResolution)),
            ("sl.dlss_d", Some(Model::RayReconstruction)),
            ("sl.dlss_g", None),
        ] {
            let text = line(plugin, "NGX evaluate feature (D3D12) failed 0xbad00005");
            assert_eq!(ngx_failure(&text), model, "{plugin}");
            for other in ["Missing inputs", "NGX release feature (D3D12) failed 0x1"] {
                assert_eq!(ngx_failure(&line(plugin, other)), None);
            }
        }
    }

    #[test]
    fn a_viewport_is_free_again_once_dropped() {
        // Never evaluated: nothing is freed in Streamline.
        let one = Viewport::new(Model::SuperResolution).unwrap();
        let two = Viewport::new(Model::RayReconstruction).unwrap();
        assert!(one.id != two.id && one.id != super::super::generation::VIEWPORT);
        let id = one.id;
        drop(one);
        assert_eq!(Viewport::new(Model::SuperResolution).unwrap().id, id);
    }
}
