//! NVIDIA DLSS in place of the title's FidelityFX upscaler: one of the
//! runtimes [`crate::upscale`] hands the title's calls to, as Super
//! Resolution or, with it asked for, as Ray Reconstruction. A dispatch is a
//! DLSS evaluation recorded into the title's host list where the dispatch
//! stands.
//!
//! The evaluation is Streamline's ([`crate::streamline::upscaling`]); this
//! module decides what is asked of it: the mode for the title's render size,
//! the title's textures and, for Ray Reconstruction, the guides decoded from
//! its G-buffer ([`crate::rrdecode`]). Without a file of Ray Reconstruction's
//! or a guide of a frame's, Super Resolution does that picture.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use tempo_core::vendor::Lack;
use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::core::Interface;

use crate::camera::{self, View};
use crate::draw::State;
use crate::host::HostList;
use crate::streamline::upscaling::{self, Mode, Model, Viewport};
use crate::streamline::{self, Feature as Part, Seen};
use crate::upscale::{
    self, Asked, FFX_AUTO_EXPOSURE, FFX_DEPTH_INVERTED, FFX_DISPLAY_RESOLUTION_MV, FFX_HDR,
    FFX_MV_JITTERED, FFX_OK, Frame, Runtime, in_use, input, not_available, output,
};

/// What the variables ask of DLSS, for the run.
struct Preferred {
    /// The models' presets by number, 0 for NVIDIA's choice for the mode.
    super_resolution: u32,
    ray_reconstruction: u32,
    /// `TEMPO_DLSS_JITTER=negate`.
    negate_jitter: bool,
}

fn preferred() -> &'static Preferred {
    static PREFERRED: OnceLock<Preferred> = OnceLock::new();
    PREFERRED.get_or_init(|| {
        let named = |variable: &str, numbered: fn(&str) -> Option<u32>, choices: &str| {
            let Ok(name) = std::env::var(variable) else {
                return 0;
            };
            numbered(&name).unwrap_or_else(|| {
                tracing::warn!("{variable}={name}: not one of {choices}; NVIDIA's choice taken");
                0
            })
        };
        Preferred {
            super_resolution: named("TEMPO_DLSS_PRESET", sr_preset, "default, j to o"),
            ray_reconstruction: named("TEMPO_DLSS_RR_PRESET", rr_preset, "default, d, e, f"),
            negate_jitter: std::env::var("TEMPO_DLSS_JITTER").as_deref() == Ok("negate"),
        }
    })
}

/// `TEMPO_DLSS_PRESET`: Super Resolution's model by its letter or number
/// (`sl::DLSSPreset`: A to E are gone, F to I are not to be used).
fn sr_preset(name: &str) -> Option<u32> {
    let name = name.trim().to_ascii_lowercase();
    let number = match name.as_bytes() {
        b"" | b"default" => 0,
        [letter @ b'a'..=b'o'] => u32::from(letter - b'a') + 1,
        _ => name.parse().ok()?,
    };
    matches!(number, 0 | 10..=15).then_some(number)
}

/// `TEMPO_DLSS_RR_PRESET`: Ray Reconstruction's (`sl::DLSSDPreset`: A to C are
/// gone, G on are not to be used).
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
        0 => "NVIDIA's choice".to_owned(),
        1..=15 => char::from(b'A' + (preset - 1) as u8).to_string(),
        n => n.to_string(),
    }
}

/// Whether DLSS is there on the host device, asked before the title runs. Ok:
/// the line to print; Err: why DLSS is not used.
pub fn prepare() -> Result<String, String> {
    crate::host::host().ok_or("no host D3D12 device")?;
    streamline::there(Part::SuperResolution)?;
    let model = |part| streamline::model_version(part).unwrap_or_else(|| "not said".to_owned());
    let preferred = preferred();
    Ok(format!(
        "through Streamline, model {}, preset {}{}; {}",
        model(Part::SuperResolution),
        preset_name(preferred.super_resolution),
        if preferred.negate_jitter {
            ", jitter negated (TEMPO_DLSS_JITTER=negate)"
        } else {
            ""
        },
        match streamline::there(Part::RayReconstruction) {
            Ok(()) => format!(
                "Ray Reconstruction there too (model {}, preset {})",
                model(Part::RayReconstruction),
                preset_name(preferred.ray_reconstruction)
            ),
            Err(why) => format!("no Ray Reconstruction: {why}"),
        }
    ))
}

/// Why what NVIDIA's files bring is not there: no file would bring it to another maker's card.
pub(crate) fn lack() -> Lack {
    match crate::vendor::nvidia_only() {
        Ok(()) => tempo_core::vendor::STREAMLINE.lack(),
        Err(_) => Lack::Card,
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
        streamline::there(Part::SuperResolution).is_ok()
            && (!self.rr || streamline::there(Part::RayReconstruction).is_ok())
    }

    fn lack(&self) -> Lack {
        lack()
    }

    fn version(&self) -> Option<String> {
        streamline::model_version(if self.rr {
            Part::RayReconstruction
        } else {
            Part::SuperResolution
        })
    }

    /// Its Ultra Performance takes a third of the output and no other size, to
    /// within what [`OFF_A_THIRD`] says, which the title's grid of 16 pixels
    /// does not always have: for 1080 lines there are 352 and 368, not 360. The
    /// other modes take from a half up.
    fn scale_instead(&self, size: (i32, i32), output: (i32, i32)) -> Option<f64> {
        let [w, h] = [(size.0, output.0), (size.1, output.1)]
            .map(|(side, of)| f64::from(side) / f64::from(of.max(1)));
        let off = (w * 3.0 - 1.0).abs().max((h * 3.0 - 1.0).abs());
        (mode_of(h as f32) == Mode::UltraPerformance && off > OFF_A_THIRD).then_some(0.5)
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
            mode: Mutex::new(None),
            feature: Mutex::new(None),
            refused: Mutex::new(None),
            before: Mutex::new(None),
        };
        (Box::new(context), FFX_OK)
    }
}

/// DLSS's side of a context the title made.
struct Context {
    rr: bool,
    /// The title's create flags.
    flags: u32,
    /// The mode last found, and for what ([`Context::mode`]).
    mode: Mutex<Option<(Sized, Mode)>>,
    feature: Mutex<Option<Arc<Feature>>>,
    refused: Mutex<Option<Wanted>>,
    /// The camera of the picture before.
    before: Mutex<Option<View>>,
}

/// A model with its render and output size.
type Sized = (Model, [u32; 2], [u32; 2]);

/// What a feature is made for: a change of any makes another. One that was
/// refused is not tried again as long as the title asks the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Wanted {
    model: Model,
    mode: Mode,
    output: [u32; 2],
    /// The model finds the exposure itself.
    auto_exposure: bool,
}

/// A DLSS feature: Streamline makes it at its first evaluation. Released when
/// the last share goes: the context's, and each host list's that evaluated it
/// ([`crate::host::HostList::hold`]), let go once it has run.
struct Feature {
    viewport: Viewport,
    made_for: Wanted,
    /// Not evaluated yet.
    new: AtomicBool,
}

impl Drop for Feature {
    fn drop(&mut self) {
        RELEASED.fetch_add(1, Relaxed);
    }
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

fn once_failed(why: &str) {
    FAILED.fetch_add(1, Relaxed);
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::error!(
            "DLSS: {why}; the title's upscaled picture is not written (said once; counted)"
        );
    }
}

/// The mode of a render size by its part of the output's. A size on the
/// title's grid (`crate::upscale`) lies a little to either side of its mode's.
fn mode_of(ratio: f32) -> Mode {
    match ratio {
        r if r >= 0.98 => Mode::Dlaa,
        r if r >= 0.65 => Mode::Quality,     // 0.667
        r if r >= 0.57 => Mode::Balanced,    // 0.58
        r if r >= 0.49 => Mode::Performance, // 0.5
        _ => Mode::UltraPerformance,         // 0.333
    }
}

/// How far from a third of the output, as a part of it, a side of the render
/// size may be for Ultra Performance. Observed on an RTX 4090 (models of
/// Streamline 2.14.16, both): 1.7 % is taken (366 lines for 1080), 2.0 % is
/// refused (544 for 1600).
const OFF_A_THIRD: f64 = 0.017;

/// The mode for a render size: by its ratio where that mode takes the size
/// (`takes`), else the nearest that does, else by its ratio anyway.
fn mode_for(ratio: f32, takes: impl Fn(Mode) -> bool) -> Mode {
    let by_ratio = mode_of(ratio);
    let at = Mode::ALL.iter().position(|&m| m == by_ratio).unwrap_or(0);
    let mut modes: Vec<(usize, Mode)> = Mode::ALL.into_iter().enumerate().collect();
    modes.sort_by_key(|(i, _)| i.abs_diff(at));
    modes
        .into_iter()
        .map(|(_, mode)| mode)
        .find(|&mode| takes(mode))
        .unwrap_or(by_ratio)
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
        let inverted = self.flags & FFX_DEPTH_INVERTED != 0;
        let view =
            camera::read().and_then(|camera| View::of(&camera, frame.planes, frame.fov, inverted));
        if let Some(why) = upscaling::gave_out(Model::RayReconstruction) {
            rr_broke(&why);
        }
        if let Some(why) = upscaling::gave_out(Model::SuperResolution) {
            once_failed(&why);
        }
        let guides = self.rr.then(|| rr_guides(frame.render, view.as_ref()));
        if let Some(guides) = &guides {
            rr_fell_back(guides.as_ref().err().copied());
        }
        let guides = guides.and_then(Result::ok);
        let rr = guides.is_some();
        let model = if rr {
            Model::RayReconstruction
        } else {
            Model::SuperResolution
        };
        let feature = self.feature(Wanted {
            model,
            mode: self.mode((model, frame.render, frame.upscale)),
            output: frame.upscale,
            // With no exposure texture the model finds the exposure, as Ray
            // Reconstruction always does.
            auto_exposure: rr || self.flags & FFX_AUTO_EXPOSURE != 0 || exposure.is_none(),
        })?;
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
        let aspect = frame.upscale[0] as f32 / frame.upscale[1].max(1) as f32;
        let view = view.unwrap_or_else(|| View::still(frame.planes, frame.fov, aspect, inverted));
        let decoded = match &guides {
            Some(guides) => match self.decode_guides(list, guides, frame, &view) {
                Ok(outputs) => Some(outputs),
                Err(why) => {
                    // Ray Reconstruction without guides is not evaluated: this
                    // frame keeps the last picture, the next ones go to
                    // Super Resolution.
                    rr_broke(why);
                    state.after_foreign(list);
                    return Err(());
                }
            },
            None => None,
        };
        // The reflections' hit distance (`crate::rrhit`), only while one is
        // taken: a guide of a flat 64 m everywhere (no snapshot: the title's
        // reflections run another resolve) moved the reflections by a wrong
        // depth and smeared the picture (larp-frontier
        // `crates/larp-gpu/src/dlss.rs`, its note of 10 Dec).
        let hit = rr && crate::rrhit::wanted() && crate::rrhit::newest().is_some();
        let before = self
            .before
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(view);
        let preferred = preferred();
        let options = upscaling::Options {
            mode: feature.made_for.mode,
            preset: if rr {
                preferred.ray_reconstruction
            } else {
                preferred.super_resolution
            },
            output: frame.upscale,
            hdr: rr || self.flags & FFX_HDR != 0,
            auto_exposure: feature.made_for.auto_exposure,
            // 3c88d8940 (ZerefDragnee1l, larp): what is no exposure becomes 1.
            pre_exposure: if frame.pre_exposure.is_finite() && frame.pre_exposure > 0.0 {
                frame.pre_exposure
            } else {
                1.0
            },
        };
        let sign = if preferred.negate_jitter { -1.0 } else { 1.0 };
        let seen = Seen {
            view: &view,
            before: before.as_ref().unwrap_or(&view),
            jitter: frame.jitter.map(|j| j * sign),
            vectors_scale: frame.vectors_scale,
            vectors_size: if self.flags & FFX_DISPLAY_RESOLUTION_MV != 0 {
                frame.upscale
            } else {
                frame.render
            },
            reset: frame.reset,
            depth_inverted: inverted,
            vectors_jittered: self.flags & FFX_MV_JITTERED != 0,
        };
        let inputs = upscaling::Inputs {
            color,
            depth,
            vectors,
            output: out,
            exposure,
            reactive,
            guides: decoded.as_ref().map(|outputs| upscaling::Guides {
                albedo: &outputs.albedo,
                specular_albedo: &outputs.specular,
                normal_roughness: &outputs.normal_roughness,
                hit_distance: hit.then_some(&outputs.hit_distance),
            }),
            render: frame.render,
        };
        let new = feature.new.swap(false, Relaxed);
        // (What a feature takes of the card is in no pool of the account:
        // the system's figures around its making say it.)
        let memory = |when| {
            if new && let Some(host) = crate::host::host() {
                host.log_video_memory(when);
            }
        };
        memory("right before the DLSS feature is made");
        let result = upscaling::evaluate(
            list.list.as_raw(),
            &feature.viewport,
            &options,
            &seen,
            &inputs,
        );
        memory("right after the DLSS feature is made");
        if new && result.is_ok() {
            CREATED.fetch_add(1, Relaxed);
            tracing::info!(
                render = format_args!("{}x{}", frame.render[0], frame.render[1]),
                output = format_args!("{}x{}", frame.upscale[0], frame.upscale[1]),
                mode = ?options.mode,
                preset = preset_name(options.preset),
                hdr = options.hdr,
                auto_exposure = options.auto_exposure,
                ray_reconstruction = rr,
                "DLSS: feature made"
            );
        }
        // The evaluation is recorded: the mask goes back to its producer's
        // layout before anything else of the frame is.
        drop(restore_mask);
        // The model left the list in a state of its own.
        state.after_foreign(list);
        let wanted = feature.made_for;
        // The list's run needs the feature: released only after it.
        list.hold(Box::new(feature));
        match result {
            Ok(()) => {
                EVALUATED.fetch_add(1, Relaxed);
                if rr {
                    RECONSTRUCTED.fetch_add(1, Relaxed);
                    HIT_DISTANCES.fetch_add(u64::from(hit), Relaxed);
                    RR_FRAME.store(crate::frame::current() + 1, Relaxed);
                }
                Ok(())
            }
            Err(why) => {
                if rr {
                    rr_broke(&why);
                } else {
                    *self.refused.lock().unwrap_or_else(|e| e.into_inner()) = Some(wanted);
                    once_failed(&why);
                }
                Err(())
            }
        }
    }
}

impl Context {
    /// The mode of a render and output size for a model, asked of it once for
    /// each change.
    fn mode(&self, sized: Sized) -> Mode {
        let mut found = self.mode.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((of, mode)) = *found
            && of == sized
        {
            return mode;
        }
        let (model, render, output) = sized;
        let takes = |mode| {
            upscaling::sizes(model, mode, output).is_ok_and(|sizes| {
                (0..2).all(|i| (sizes.least[i]..=sizes.most[i]).contains(&render[i]))
            })
        };
        let mode = mode_for(render[0] as f32 / output[0].max(1) as f32, takes);
        *found = Some((sized, mode));
        mode
    }

    /// The feature for what is `wanted`: the one there, or another in its
    /// place.
    fn feature(&self, wanted: Wanted) -> Result<Arc<Feature>, ()> {
        let refused = *self.refused.lock().unwrap_or_else(|e| e.into_inner()) == Some(wanted);
        let (feature, old) = {
            let mut slot = self.feature.lock().unwrap_or_else(|e| e.into_inner());
            let fits = slot.as_ref().is_some_and(|f| f.made_for == wanted);
            if refused {
                (None, slot.take())
            } else if fits {
                (slot.clone(), None)
            } else {
                let feature = Viewport::new(wanted.model).map(|viewport| {
                    Arc::new(Feature {
                        viewport,
                        made_for: wanted,
                        new: AtomicBool::new(true),
                    })
                });
                let old = std::mem::replace(&mut *slot, feature.clone());
                (feature, old)
            }
        };
        // The context's share of a feature replaced goes outside the lock.
        drop(old);
        if feature.is_none() {
            once_failed(if refused {
                "it was refused before for these sizes"
            } else {
                "every feature it may have is still in use"
            });
        }
        feature.ok_or(())
    }

    /// The guides decoded on `list` from the G-buffer's targets, seen by
    /// `view`.
    fn decode_guides(
        &self,
        list: &HostList,
        guides: &crate::gbuffer::Guides,
        frame: &Frame,
        view: &View,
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
            &[
                camera::single(&view.from_world),
                camera::single(&view.to_clip),
            ],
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

fn rr_broke(why: &str) {
    if !RR_BROKEN.swap(true, Relaxed) {
        tracing::warn!(
            "DLSS Ray Reconstruction failed ({why}); DLSS Super Resolution does the upscaling from now on"
        );
    }
}

/// The G-buffer's guide targets for a `render`-sized dispatch seen by the
/// title's camera, or why ray reconstruction cannot do it.
fn rr_guides(
    render: [u32; 2],
    view: Option<&View>,
) -> Result<crate::gbuffer::Guides, &'static str> {
    if RR_BROKEN.load(Relaxed) {
        return Err("a ray reconstruction call failed earlier in the run");
    }
    if !crate::rrdecode::ready() {
        return Err("the guide decode pass is not made (yet)");
    }
    let guides = crate::gbuffer::guides(render)?;
    view.ok_or("no title camera that fits the dispatch (the camera hook)")?;
    Ok(guides)
}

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
mod on_the_card;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upscale::{Upscaler, render_side, sized};

    #[test]
    fn ultra_performance_off_its_third_renders_at_a_half() {
        let third = 1.0 / 3.0;
        for (output, render) in [
            ((3840, 2160), (1280, 720)),
            ((2560, 1440), (848, 480)),
            ((2560, 1600), (848, 528)),
            ((3440, 1440), (1152, 480)),
            // 352 or 368 lines on the grid, not 360.
            ((1920, 1080), (960, 544)),
            ((2560, 1080), (1280, 544)),
        ] {
            for upscaler in [Upscaler::Dlss, Upscaler::RayReconstruction] {
                assert_eq!(sized(upscaler, output, third), render, "{output:?}");
            }
        }
        // The others take what is asked.
        assert_eq!(sized(Upscaler::Fsr, (1920, 1080), third), (640, 368));
        assert_eq!(sized(Upscaler::Dlss, (1920, 1080), 0.5), (960, 544));
        assert_eq!(sized(Upscaler::Dlss, (1920, 1080), 1.0), (1920, 1072));
    }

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
    fn sr_presets_follow_the_header() {
        assert_eq!(sr_preset("default"), Some(0));
        assert_eq!(sr_preset("K"), Some(11));
        assert_eq!(sr_preset("13"), Some(13));
        // A to E are gone, F to I revert to the default: refused.
        for name in ["a", "f", "9", "16", "zz"] {
            assert_eq!(sr_preset(name), None, "{name}");
        }
    }

    #[test]
    fn dlaa_renders_at_the_output_size_on_the_grid() {
        // 100%: the output itself where it is on the grid of 16, else the
        // grid line below it; both are DLAA.
        for (output, render) in [
            (2560, 2560),
            (1440, 1440),
            (1920, 1920),
            (1080, 1072),
            (2160, 2160),
        ] {
            assert_eq!(render_side(output, 1.0), render);
            assert_eq!(
                mode_of(render as f32 / output as f32),
                Mode::Dlaa,
                "{output}"
            );
        }
        // The other modes keep theirs.
        for (scale, mode) in [
            (2.0 / 3.0, Mode::Quality),
            (0.5, Mode::Performance),
            (1.0 / 3.0, Mode::UltraPerformance),
        ] {
            assert_eq!(mode_of(render_side(1440, scale) as f32 / 1440.0), mode);
        }
    }

    #[test]
    fn a_mode_that_does_not_take_the_size_gives_way_to_the_nearest_that_does() {
        assert_eq!(mode_for(0.5, |_| true), Mode::Performance);
        assert_eq!(mode_for(0.99, |m| m != Mode::Dlaa), Mode::Quality);
        assert_eq!(
            mode_for(0.99, |m| m == Mode::Performance),
            Mode::Performance
        );
        // None takes it: the ratio's.
        assert_eq!(mode_for(0.67, |_| false), Mode::Quality);
    }
}

/// From Clancy (ka1qux, clancy-larp 42c7341,
/// `crates/clancy-gpu/src/dlss.rs`; GPL-3.0-or-later), after
/// funk-larp 32cefbc.
#[cfg(test)]
mod reactive_mask_tests {
    use super::reactive_input;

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
