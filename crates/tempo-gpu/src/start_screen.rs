//! tempo's own screen where the title stands on a plain one: the screen it starts at, where the
//! player picks an account. The title paints it one dark colour and writes its two buttons
//! in a corner; over that ground, and under the buttons, the layer draws its mark in the middle,
//! the needle beating, with its name beside it and, while pipelines are made, their progress
//! under both.
//!
//! # Where
//!
//! The ground is the interface's first shapes there: two rectangles over the whole target, in one
//! indexed draw with nothing else in it, with the interface's program for plain shapes
//! ([`SHAPE`], known by hash). That program draws every other shape too, so the draw is known by
//! the colour of its vertices and by its place ([`is_ground`], [`covers`];
//! `docs/notes/title-start-screen.md`). Right behind it (`crate::draw::State::after_start_ground`)
//! this pass draws over the whole target, in the title's list, so whatever the title draws next
//! (the buttons, a message) stands on it untouched. The interface's target holds display values,
//! under HDR too (`crate::planes`), so ours are written as they are.
//!
//! # The pass
//!
//! The mark is worked out for each pixel (`hlsl/start_screen.hlsl`), so it is smooth at any
//! size and beats at the frame's own rate. The words are a picture painted with egui once per
//! change ([`Words`]) into an upload buffer, which is a root parameter of the pass: no view and
//! no texture is made. If a part cannot be made, the title's screen stays as it is.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use egui::{Align2, Color32, FontId, Rect, pos2, vec2};
use tempo_theme::colour;
use tempo_theme::text::{tr, trf};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::HostList;
use crate::overlay::Glass;

const SOURCE: &str = include_str!("hlsl/start_screen.hlsl");

/// The interface's pixel program for shapes of one colour.
const SHAPE: &str = "e370f602fa0db9b2";

/// The ground's draw: its indices, and the vertices they name, of so many bytes each (the
/// colour, a word more, and x and y as floats, [`EDGE`] from the middle at most).
pub(crate) const INDICES: u32 = 60;
pub(crate) const VERTICES: usize = 16;
pub(crate) const VERTEX: usize = 16;

/// The ground's colour, as its vertices have it.
const GROUND: [u8; 4] = [32, 32, 44, 255];

/// How far from the middle a shape's own coordinates reach at each side, but for the thin rim
/// that is its soft edge.
const EDGE: f32 = 32_736.0;

/// Whether a `stage` program of hash `hash` is the interface's for plain shapes.
pub(crate) fn is_shape(stage: &str, hash: &str) -> bool {
    stage == "pixel" && hash == SHAPE
}

/// The lowest of the draw's indices, if they name [`VERTICES`] vertices in a row.
pub(crate) fn lowest(indices: &[u8; INDICES as usize * 2]) -> Option<u16> {
    let of = |two: &[u8; 2]| u16::from_le_bytes(*two);
    let (indices, _) = indices.as_chunks::<2>();
    let lowest = indices.iter().map(of).min()?;
    let highest = indices.iter().map(of).max()?;
    (usize::from(highest - lowest) + 1 == VERTICES).then_some(lowest)
}

/// Whether these vertices are the ground's: all of its colour.
pub(crate) fn is_ground(vertices: &[u8; VERTICES * VERTEX]) -> bool {
    vertices.chunks(VERTEX).all(|v| v[..4] == GROUND)
}

/// Whether the shape these constants place, the first of the draw's, is opaque and over the
/// whole target: they are four rows of four floats, what is added to its colour, what multiplies
/// it, and what makes its coordinates the target's x and y (from -1 to 1).
pub(crate) fn covers(constants: &[u8; 64]) -> bool {
    let (values, _) = constants.as_chunks::<4>();
    let at = |row: usize, column: usize| f32::from_le_bytes(values[row * 4 + column]);
    let whole =
        |along: f32, middle: f32| (along.abs() * EDGE - 1.0).abs() < 0.01 && middle.abs() < 0.01;
    at(1, 3) > 0.99 && whole(at(2, 0), at(2, 3)) && whole(at(3, 1), at(3, 3))
}

/// Why the pass was given up for the run: the title's screen then stays.
static GIVEN_UP: OnceLock<String> = OnceLock::new();

fn give_up(why: String) {
    if GIVEN_UP.set(why.clone()).is_ok() {
        tracing::warn!("tempo's start screen is not drawn in this run: {why}");
    }
}

/// Whether the pass is still to be drawn.
pub(crate) fn on() -> bool {
    GIVEN_UP.get().is_none()
}

/// The pipelines' progress, as the screen says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Progress {
    pub(crate) made: u64,
    pub(crate) of: u64,
    /// The title gets no input until they are made.
    pub(crate) held: bool,
}

static PROGRESS: Mutex<Option<Progress>> = Mutex::new(None);

/// Milliseconds of the screen's clock at its last draw, and 1 more (0: never drawn).
static DRAWN: AtomicU64 = AtomicU64::new(0);

/// The clock the needle beats by.
fn clock() -> Duration {
    static FROM: OnceLock<Instant> = OnceLock::new();
    FROM.get_or_init(Instant::now).elapsed()
}

/// What the screen says of the pipelines from its next frame on. True if the screen is there to
/// say it: drawn within the last half second.
pub(crate) fn say(progress: Option<Progress>) -> bool {
    *PROGRESS.lock().unwrap_or_else(|e| e.into_inner()) = progress;
    let drawn = DRAWN.load(Relaxed);
    drawn != 0 && clock().as_millis() as u64 <= drawn + 500
}

/// The screen's layout, in points: 1080 of them to the output's height. The mark and the name
/// beside it, as in the README's banner, are centred together, and stay where they are when the
/// progress comes and goes.
const POINTS: (f32, f32) = (1920.0, 1080.0);
/// The middle of the mark, below the screen's top; a unit of its drawing, which is
/// [`MARK_W`] of them wide.
const MARK_Y: f32 = 500.0;
const UNIT: f32 = 1.5;
const MARK_W: f32 = 112.0;
/// The words' picture: its top, and its width.
const WORDS_Y: f32 = 400.0;
const WORDS_W: f32 = 800.0;
/// The name: the size of its text, its baseline in the picture, and the space before it.
const NAME: f32 = 160.0;
const NAME_Y: f32 = 146.0;
const NAME_GAP: f32 = 18.0;
/// The progress's lines: the size of the text, and its top in the picture.
const PREPARING: (f32, f32) = (20.0, 280.0);
const BAR_Y: f32 = 318.0;
const BAR: egui::Vec2 = vec2(360.0, 6.0);
const COUNT: (f32, f32) = (17.0, 340.0);
const HELD: (f32, f32) = (16.0, 370.0);
/// The picture's height, with the name alone and with the progress.
const NAME_H: f32 = 200.0;
const WORDS_H: f32 = 400.0;

/// Paints the name, and `progress` under it, at `scale` pixels a point; and how far the middle
/// of the mark is from the picture's left, in points.
fn paint(progress: Option<Progress>, scale: f32) -> (Glass, f32) {
    let size = vec2(WORDS_W, if progress.is_some() { WORDS_H } else { NAME_H });
    let most = (
        (size.x * scale).ceil() as u32,
        (size.y * scale).ceil() as u32,
    );
    let mut mark = 0.0;
    let glass = crate::overlay::paint_glass(most, scale, |ui| {
        let painter = ui.painter();
        let line = |y: f32, font: FontId, ink: Color32, text: &str| {
            painter.text(pos2(WORDS_W / 2.0, y), Align2::CENTER_TOP, text, font, ink);
        };
        let name =
            painter.layout_no_wrap("tempo".to_owned(), tempo_theme::bold(NAME), colour::AMBER);
        let left = (WORDS_W - MARK_W * UNIT - NAME_GAP - name.size().x) / 2.0;
        mark = left + MARK_W * UNIT / 2.0;
        let top = NAME_Y - crate::overlay::baseline(&name);
        painter.galley(
            pos2(left + MARK_W * UNIT + NAME_GAP, top),
            name,
            colour::AMBER,
        );
        let Some(Progress { made, of, held }) = progress else {
            return size;
        };
        line(
            PREPARING.1,
            FontId::proportional(PREPARING.0),
            colour::IVORY,
            tr("overlay.progress.preparing_shaders"),
        );
        let snap = |v: f32| (v * scale).round() / scale;
        let left = snap((WORDS_W - BAR.x) / 2.0);
        let bar = |part: f32, ink: Color32| {
            let area = Rect::from_min_max(
                pos2(left, snap(BAR_Y)),
                pos2(snap(left + part * BAR.x), snap(BAR_Y + BAR.y)),
            );
            painter.rect_filled(area, 0.0, ink);
        };
        bar(1.0, colour::LINE);
        let part = (made as f32 / of.max(1) as f32).min(1.0);
        if part > 0.0 {
            bar(part, colour::AMBER);
        }
        let thousands = crate::overlay::progress::thousands;
        line(
            COUNT.1,
            FontId::monospace(COUNT.0),
            colour::TEXT,
            &trf("common.of", &[&thousands(made), &thousands(of)]),
        );
        if held {
            line(
                HELD.1,
                FontId::proportional(HELD.0),
                colour::TEXT,
                tr("overlay.progress.the_controls_wait"),
            );
        }
        size
    });
    (glass, mark)
}

/// What a picture of the words was painted for.
type For = (Option<Progress>, u32, tempo_theme::text::Language);

/// The words' picture in an upload buffer, a word to a pixel.
struct Words {
    of: For,
    painted: Instant,
    buffer: ID3D12Resource,
    size: (u32, u32),
    /// The middle of the mark, from the picture's left, in points.
    mark: f32,
}

/// The words for now, at `scale`: painted again when they change, no more than five times a
/// second.
fn words(host: &crate::host::Host, scale: f32) -> Option<(ID3D12Resource, (u32, u32), f32)> {
    static WORDS: Mutex<Option<Words>> = Mutex::new(None);
    let progress = *PROGRESS.lock().unwrap_or_else(|e| e.into_inner());
    let of = (progress, scale.to_bits(), tempo_theme::text::language());
    let mut words = WORDS.lock().unwrap_or_else(|e| e.into_inner());
    let stands = words
        .as_ref()
        .is_some_and(|w| w.of == of || w.painted.elapsed() < Duration::from_millis(200));
    if !stands {
        let (glass, mark) = paint(progress, scale);
        let bytes = size_of_val(&glass.pixels[..]);
        let Some((buffer, data)) = host.upload_buffer(crate::hostmem::Pool::Upload, bytes as u64)
        else {
            give_up(format!("no buffer of {bytes} bytes for its words"));
            return None;
        };
        // SAFETY: the new buffer, mapped, is `bytes` long, and nothing reads it yet; the pixels
        // are that many bytes.
        unsafe { std::ptr::copy_nonoverlapping(glass.pixels.as_ptr().cast(), data, bytes) };
        *words = Some(Words {
            of,
            painted: Instant::now(),
            buffer,
            size: (glass.width, glass.height),
            mark,
        });
    }
    words.as_ref().map(|w| (w.buffer.clone(), w.size, w.mark))
}

/// The shader's constants, as its `C` has them.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
struct Constants {
    middle: [f32; 2],
    unit: f32,
    lean: f32,
    origin: [i32; 2],
    extent: [i32; 2],
    ground: [f32; 4],
    ivory: [f32; 4],
    amber: [f32; 4],
    corner: [f32; 2],
    part: [f32; 2],
}

const CONSTANTS: u32 = (size_of::<Constants>() / 4) as u32;

/// Pixels a point for a target of this size: the whole layout fits in it.
fn scale_of(width: u32, height: u32) -> f32 {
    (width as f32 / POINTS.0).min(height as f32 / POINTS.1)
}

fn constants(width: u32, height: u32, (words, mark): ((u32, u32), f32), time: f64) -> Constants {
    let scale = scale_of(width, height);
    // The layout's top: it is centred where the target is higher than it.
    let top = (height as f32 - POINTS.1 * scale) / 2.0;
    let display = |c: Color32| c.to_normalized_gamma_f32();
    let left = (width as i32 - words.0 as i32) / 2;
    Constants {
        middle: [left as f32 + mark * scale, top + MARK_Y * scale],
        unit: UNIT * scale,
        lean: tempo_theme::lean_at(time),
        origin: [left, (top + WORDS_Y * scale).round() as i32],
        extent: [words.0 as i32, words.1 as i32],
        // Black, not the look's ground: what is beside the interface on an output of another
        // shape is black, and so are the frames before and after the screen.
        ground: display(Color32::BLACK),
        ivory: display(colour::IVORY),
        amber: display(colour::AMBER),
        corner: [0.0; 2],
        part: [1.0; 2],
    }
}

struct Pass {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

/// The one format the pass draws into: the interface target's.
const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;

fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| {
        Pass::new(device)
            .map_err(|e| give_up(format!("its root signature or pipeline ({e})")))
            .ok()
    })
    .as_ref()
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        let params = [
            crate::host::root_param_constants(0, CONSTANTS),
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Descriptor: D3D12_ROOT_DESCRIPTOR {
                        ShaderRegister: 0,
                        RegisterSpace: 0,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
        ];
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 0,
            pStaticSamplers: std::ptr::null(),
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        let vs = crate::hlsl::program!("start_screen.vs", SOURCE, "vs", "vs_5_1")?;
        let ps = crate::hlsl::program!("start_screen.ps", SOURCE, "ps", "ps_5_1")?;
        let code = |bytes: &[u8]| D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytes.as_ptr().cast(),
            BytecodeLength: bytes.len(),
        };
        let mut blending = D3D12_BLEND_DESC::default();
        blending.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
        let mut targets = [DXGI_FORMAT_UNKNOWN; 8];
        targets[0] = FORMAT;
        // SAFETY: the descriptions point at live data through the calls; the blob's bytes are
        // used before it is dropped.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(
                blob.GetBufferPointer().cast::<u8>(),
                blob.GetBufferSize(),
            );
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let pipeline =
                device.CreateGraphicsPipelineState(&D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    VS: code(&vs[..]),
                    PS: code(&ps[..]),
                    BlendState: blending,
                    SampleMask: u32::MAX,
                    RasterizerState: D3D12_RASTERIZER_DESC {
                        FillMode: D3D12_FILL_MODE_SOLID,
                        CullMode: D3D12_CULL_MODE_NONE,
                        DepthClipEnable: true.into(),
                        ..Default::default()
                    },
                    PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                    NumRenderTargets: 1,
                    RTVFormats: targets,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    ..Default::default()
                })?;
            Ok(Pass { root, pipeline })
        }
    }
}

/// The title's ground of its screen was drawn into `target` (the host texture of its first target, viewed
/// as `view`), in `list`: tempo's screen is recorded over it. True if it was: the
/// caller sets the title's state again (`crate::draw::State::after_foreign`). `within`: the part of
/// the target the title's interface is drawn into where the layer narrows it
/// (`crate::hud_layout`), which ours is narrowed to with it, the ground over all of the target.
pub(crate) fn record(
    list: &HostList,
    target: &ID3D12Resource,
    view: Option<D3D12_RENDER_TARGET_VIEW_DESC>,
    within: Option<D3D12_VIEWPORT>,
) -> bool {
    let Some(host) = crate::host::host().filter(|_| on()) else {
        return false;
    };
    // SAFETY: a live resource.
    let desc = unsafe { target.GetDesc() };
    let format = view
        .map(|v| v.Format)
        .filter(|&f| f != DXGI_FORMAT_UNKNOWN)
        .unwrap_or(desc.Format);
    if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
        || desc.SampleDesc.Count != 1
        || format != FORMAT
    {
        give_up(format!(
            "the title draws its own into a target of another kind (format {}, {desc:?})",
            format.0
        ));
        return false;
    }
    let (width, height) = (desc.Width as u32, desc.Height);
    let Some(pass) = pass(&host.device) else {
        return false;
    };
    let Some((buffer, size, mark)) = words(host, scale_of(width, height)) else {
        return false;
    };
    let now = clock();
    let mut constants = constants(width, height, (size, mark), now.as_secs_f64());
    if let Some(v) = within {
        constants.corner = [v.TopLeftX, v.TopLeftY];
        constants.part = [v.Width / width as f32, v.Height / height as f32];
    }
    let rtv = host.rtv(0, Some(target), view.as_ref());
    crate::cardzones::own(list, "layer: tempo's start screen");
    #[cfg(feature = "diagnostics")]
    list.note_op(|| "tempo's start screen (ours), over the title's ground".to_owned());
    let l = &list.list;
    // SAFETY: an open list; the target bound by the title's draw, so in the render target
    // layout; our root signature and pipeline, live as long as the process; the constants are
    // the root signature's count; the buffer, which the list keeps, holds a word for each pixel
    // the shader reads.
    unsafe {
        l.SetGraphicsRootSignature(&pass.root);
        l.SetPipelineState(&pass.pipeline);
        l.SetGraphicsRoot32BitConstants(0, CONSTANTS, (&raw const constants).cast(), 0);
        l.SetGraphicsRootShaderResourceView(1, buffer.GetGPUVirtualAddress());
        l.OMSetRenderTargets(1, Some(&rtv), false, None);
        l.RSSetViewports(&[D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: width as f32,
            Height: height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }]);
        l.RSSetScissorRects(&[RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        }]);
        l.IASetPrimitiveTopology(
            windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
        );
        l.DrawInstanced(3, 1, 0, 0);
    }
    list.keep(&buffer);
    if DRAWN.swap(now.as_millis() as u64 + 1, Relaxed) == 0 {
        tracing::info!("tempo's start screen is drawn in the place of the title's plain one");
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_compiles() {
        use windows::core::s;
        crate::hlsl::fxc(SOURCE, s!("vs"), s!("vs_5_1")).expect("vertex shader");
        crate::hlsl::fxc(SOURCE, s!("ps"), s!("ps_5_1")).expect("pixel shader");
    }

    #[test]
    fn only_the_screen_s_ground_is_taken() {
        let mut vertices = [0u8; VERTICES * VERTEX];
        for v in vertices.chunks_mut(VERTEX) {
            v[..4].copy_from_slice(&GROUND);
        }
        assert!(is_ground(&vertices));
        vertices[VERTEX * 9] = 255;
        assert!(!is_ground(&vertices));

        let indices = |ids: &[u16]| {
            let mut bytes = [0u8; INDICES as usize * 2];
            for (to, id) in bytes.chunks_exact_mut(2).zip(ids.iter().cycle()) {
                to.copy_from_slice(&id.to_le_bytes());
            }
            bytes
        };
        let row: Vec<u16> = (40..56).collect();
        assert_eq!(lowest(&indices(&row)), Some(40));
        assert_eq!(lowest(&indices(&row[..12])), None);
        assert_eq!(lowest(&indices(&[0, 65_535])), None);

        // As the title's were read, and the same shape half as wide, and half gone.
        let of = |alpha: f32, x: f32| {
            let rows = [
                [1.18e-7, 1.18e-7, 1.18e-7, 0.0],
                [1.0, 1.0, 1.0, alpha],
                [x, -5.7e-13, 0.0, -1.1e-7],
                [0.0, -3.053_472_4e-5, 0.0, 1.8e-7],
            ];
            let mut bytes = [0u8; 64];
            for (to, v) in bytes.chunks_exact_mut(4).zip(rows.iter().flatten()) {
                to.copy_from_slice(&f32::to_le_bytes(*v));
            }
            bytes
        };
        assert!(covers(&of(1.0, 3.052_885_2e-5)));
        assert!(!covers(&of(1.0, 1.526e-5)));
        assert!(!covers(&of(0.5, 3.052_885_2e-5)));
    }

    #[test]
    fn the_layout_is_centred_and_inside_the_target() {
        for (w, h) in [(3840, 2160), (1920, 1080), (1280, 720), (1920, 1200)] {
            let scale = scale_of(w, h);
            let words = ((WORDS_W * scale) as u32, (WORDS_H * scale) as u32);
            let c = constants(w, h, (words, WORDS_W / 2.0), 0.0);
            assert!((c.middle[0] - w as f32 / 2.0).abs() <= 1.0, "{w}x{h}");
            assert_eq!(c.lean, 0.0);
            assert!(c.origin[0] >= 0 && c.origin[1] >= 0);
            assert!(c.origin[1] + c.extent[1] <= h as i32, "{w}x{h}");
        }
    }

    #[test]
    fn the_name_is_beside_the_mark_and_the_progress_under_both() {
        let (bare, mark) = paint(None, 1.0);
        assert_eq!((bare.width, bare.height), (WORDS_W as u32, NAME_H as u32));
        // The name begins past the mark, and ends as far from the right as the mark from the
        // left, a letter's own margins aside.
        let inked = |x: usize| {
            bare.pixels
                .iter()
                .skip(x)
                .step_by(WORDS_W as usize)
                .any(|p| p[3] > 0)
        };
        let columns: Vec<usize> = (0..WORDS_W as usize).filter(|&x| inked(x)).collect();
        let (first, last) = (columns[0] as f32, columns[columns.len() - 1] as f32);
        let half = MARK_W * UNIT / 2.0;
        assert!(mark - half > 0.0 && first > mark + half);
        assert!((WORDS_W - last - (mark - half)).abs() < 12.0);
        // It stays where it is when the progress comes.
        let progress = Progress {
            made: 1_820,
            of: 8_508,
            held: true,
        };
        let (said, still) = paint(Some(progress), 1.0);
        assert_eq!((said.height, still), (WORDS_H as u32, mark));
        // (the painter rounds a letter's edge by a level or two from one picture to another)
        let near = |a: &[u8; 4], b: &[u8; 4]| a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 4);
        assert!(
            bare.pixels
                .iter()
                .zip(&said.pixels)
                .all(|(a, b)| near(a, b))
        );
    }

    /// The screen in English with its needle to the right, written to `target/overlay-samples`
    /// to be looked at: `cargo test -p tempo-gpu start_screen_sample -- --ignored`. The pixels
    /// are worked out here as `hlsl/start_screen.hlsl` does on the card.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn start_screen_sample() {
        let to =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/overlay-samples");
        std::fs::create_dir_all(&to).expect("the folder");
        let before = tempo_theme::text::language();
        tempo_theme::text::set(tempo_theme::text::Language::En);
        let (width, height) = (3840, 2160);
        let progress = Progress {
            made: 5_274,
            of: 8_508,
            held: true,
        };
        let (words, mark) = paint(Some(progress), scale_of(width, height));
        tempo_theme::text::set(before);
        let size = (words.width, words.height);
        let c = constants(width, height, (size, mark), 0.0);
        let lean = (0..100)
            .map(|t| tempo_theme::lean_at(f64::from(t) * 0.05))
            .fold(0.0, f32::max);
        let shape = |x: f32, y: f32, (cx, cy): (f32, f32), (hx, hy): (f32, f32)| {
            ((x - cx).abs() - hx).max((y - cy).abs() - hy)
        };
        let mut file = format!("P6 {width} {height} 255\n").into_bytes();
        for (y, x) in (0..height).flat_map(|y| (0..width).map(move |x| (y, x))) {
            let along = |at: u32, middle: f32| (at as f32 + 0.5 - middle) / c.unit + 100.0;
            let (px, py) = (along(x, c.middle[0]), along(y, c.middle[1]));
            let slope = 130.0_f32.hypot(40.0);
            let side = (((px - 100.0).abs() - 54.0) * 130.0 - (py - 165.0) * 40.0) / slope;
            let body = side.max((py - 165.0).max(35.0 - py)).abs() - 2.0;
            let staff = shape(px, py, (100.0, 88.5), (0.75, 42.5));
            let (sin, cos) = lean.sin_cos();
            let (qx, qy) = (px - 100.0, py - 135.0);
            let (qx, qy) = (qx * cos + qy * sin, qy * cos - qx * sin);
            let needle = shape(qx, qy, (0.0, -51.45), (2.5, 51.45)).min(qx.hypot(qy) - 7.0);
            let part = |distance: f32| (0.5 - distance * c.unit).clamp(0.0, 1.0);
            let (white, amber) = (part(body.min(staff)), part(needle));
            let at = (x as i32 - c.origin[0], y as i32 - c.origin[1]);
            let inside = (0..c.extent[0]).contains(&at.0) && (0..c.extent[1]).contains(&at.1);
            let over = if inside {
                words.pixels[(at.1 * c.extent[0] + at.0) as usize]
            } else {
                [0; 4]
            };
            for i in 0..3 {
                let v = c.ground[i] + (c.ivory[i] - c.ground[i]) * white;
                let v = (v + (c.amber[i] - v) * amber) * 255.0;
                let v = f32::from(over[i]) + v * (1.0 - f32::from(over[3]) / 255.0);
                file.push(v.round() as u8);
            }
        }
        std::fs::write(to.join("start-screen.ppm"), file).expect("the picture");
    }
}
