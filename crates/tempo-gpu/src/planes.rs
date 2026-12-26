//! The display planes of a present, drawn into the window's back buffer.
//!
//! The title hands the display one or two planes with each present
//! (`frame_end`): its back buffer, and, where its video settings ask for a
//! user interface of its own size (its Series S preset does), a second
//! back buffer that its HUD phase draws the whole interface into: start
//! screen, menus, map, HUD (`pass_rphase_hud_postfx_q`; with one plane it
//! draws the interface into a target of its own and lays that over its
//! back buffer itself). Each plane covers the whole screen (the placement
//! it passes is the constant 0, 0, 1, 1) whatever its size, and the
//! console's display lays them over each other.
//!
//! Here the window's back buffer is the screen: every plane is drawn over
//! all of it, stretched if it is of another size, the base plane as it is
//! and each other one, in the order the title gives them, blended over what
//! is there by its alpha. The blend takes the plane's colours as already
//! weighted by its alpha (one, one minus alpha): that is what blending
//! interface elements into a cleared target leaves in it.
//!
//! The base is the first plane, except under an HDR output mode with two
//! planes: there `frame_end` gives the interface first (sRGB, 8 bits) and
//! the scene second (HDR10 colour space, 10 bits), and the scene is the
//! base, the interface blended over it (`queue::base_plane`).
//!
//! Not read in the title: the blend its own one-plane path uses for the
//! same picture.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

const SOURCE: &str = include_str!("hlsl/planes.hlsl");

/// Live exposure offset in EV (`TEMPO_EXPOSURE`, -2.0 to +2.0, 0.0 = off), stored as f32 bits.
static EXPOSURE_EV: AtomicU32 = AtomicU32::new(0);

/// Sets the live exposure offset in EV (clamped to `-2.0..=2.0`, 0.0 = off).
pub fn ask_exposure(ev: f64) {
    let clamped = if ev.is_finite() {
        (ev as f32).clamp(-2.0, 2.0)
    } else {
        0.0
    };
    EXPOSURE_EV.store(clamped.to_bits(), Ordering::Relaxed);
}

/// Current exposure offset in EV.
pub fn exposure_ev() -> f32 {
    f32::from_bits(EXPOSURE_EV.load(Ordering::Relaxed))
}

/// Whether a non-zero exposure offset is currently active.
pub(crate) fn exposure_active() -> bool {
    exposure_ev().abs() > 1e-4
}

/// Views of planes, in a heap of ours used as a ring: a view lasts until
/// its list has run, and a present records one for each plane it draws.
const VIEWS: u32 = 64;

/// What the planes are drawn with: the heap of their views, the root
/// signature, and a pipeline for each back buffer format, blending or not
/// (`None`: the host refused).
/// What a draw of [`record_draw`] paints: one plane in place of the target, one blended over it, the
/// scene and interface planes in one draw ([`record_composite`]), or how much one hides of what is under
/// it ([`record_opacity`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Paint {
    Video,
    Overlay,
    Composite,
    Opacity,
}

impl Paint {
    /// A plane laid over what the target holds, by its alpha.
    fn over(self) -> bool {
        matches!(self, Paint::Overlay | Paint::Opacity)
    }
}

struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    root: ID3D12RootSignature,
    /// The root signature of the composite (two views in its table), made at its first use.
    composite_root: OnceLock<Option<ID3D12RootSignature>>,
    made: Mutex<Vec<(i32, Paint, Option<ID3D12PipelineState>)>>,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| match Pass::new(device) {
        Ok(pass) => Some(pass),
        Err(e) => {
            tracing::warn!(error = %e, "present planes: nothing to draw them with, only the first is shown, if it has the window's size");
            None
        }
    })
    .as_ref()
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let root = Self::make_root(device, 1)?;
        // SAFETY: plain heap creation and queries. Two views a slot: a draw's plane, and the
        // composite's interface plane after it.
        unsafe {
            let views: ID3D12DescriptorHeap =
                device
                    .par_made(6)
                    .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                        Type: kind,
                        NumDescriptors: VIEWS * 2,
                        Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                        NodeMask: 0,
                    })?;
            Ok(Pass {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                next: AtomicU32::new(0),
                root,
                composite_root: OnceLock::new(),
                made: Mutex::default(),
            })
        }
    }

    /// The root signature: a table of `descriptors` plane views (t0 on), three constants, the sampler.
    fn make_root(
        device: &ID3D12Device,
        descriptors: u32,
    ) -> windows::core::Result<ID3D12RootSignature> {
        let range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: descriptors,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND,
        };
        let params = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: 1,
                        pDescriptorRanges: &range,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS {
                        ShaderRegister: 0,
                        RegisterSpace: 0,
                        Num32BitValues: 3,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
        ];
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            ..Default::default()
        };
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        // SAFETY: the description points at the live parameter, range and
        // sampler; the blob's bytes are used before it is dropped.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(
                blob.GetBufferPointer().cast::<u8>(),
                blob.GetBufferSize(),
            );
            device.par_made(9).CreateRootSignature(0, bytes)
        }
    }

    /// The root signature `paint` draws with; `None` if the composite's could not be made (the two
    /// draws are used then).
    fn root(&self, device: &ID3D12Device, paint: Paint) -> Option<&ID3D12RootSignature> {
        if paint != Paint::Composite {
            return Some(&self.root);
        }
        self.composite_root
            .get_or_init(|| match Self::make_root(device, 2) {
                Ok(root) => Some(root),
                Err(e) => {
                    tracing::warn!(error = %e, "present planes: no root signature for the one-draw composite, two draws are used");
                    None
                }
            })
            .as_ref()
    }

    /// The pipeline that draws `paint` into a target of `format`.
    fn pipeline(
        &self,
        device: &ID3D12Device,
        format: DXGI_FORMAT,
        paint: Paint,
        root: &ID3D12RootSignature,
    ) -> Option<ID3D12PipelineState> {
        let mut made = self.made.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, _, pipeline)) = made.iter().find(|m| (m.0, m.1) == (format.0, paint)) {
            return pipeline.clone();
        }
        let pipeline = match Self::make(device, format, paint, root) {
            Ok(pipeline) => Some(pipeline),
            Err(e) => {
                tracing::warn!(error = %e, format = format.0, ?paint, "present planes: no pipeline for this draw");
                None
            }
        };
        made.push((format.0, paint, pipeline.clone()));
        pipeline
    }

    fn make(
        device: &ID3D12Device,
        format: DXGI_FORMAT,
        paint: Paint,
        root: &ID3D12RootSignature,
    ) -> windows::core::Result<ID3D12PipelineState> {
        let vs = crate::hlsl::program!("planes.corner", SOURCE, "corner", "vs_5_1")?;
        let ps = match paint {
            Paint::Composite => {
                crate::hlsl::program!("planes.composite", SOURCE, "composite", "ps_5_1")
            }
            Paint::Opacity => crate::hlsl::program!("planes.opacity", SOURCE, "opacity", "ps_5_1"),
            Paint::Video | Paint::Overlay => {
                crate::hlsl::program!("planes.texel", SOURCE, "texel", "ps_5_1")
            }
        }?;
        let code = |bytes: &[u8]| D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytes.as_ptr().cast(),
            BytecodeLength: bytes.len(),
        };
        let mut blending = D3D12_BLEND_DESC::default();
        blending.RenderTarget[0] = D3D12_RENDER_TARGET_BLEND_DESC {
            BlendEnable: paint.over().into(),
            SrcBlend: D3D12_BLEND_ONE,
            DestBlend: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D12_BLEND_OP_ADD,
            SrcBlendAlpha: D3D12_BLEND_ONE,
            DestBlendAlpha: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D12_BLEND_OP_ADD,
            LogicOp: D3D12_LOGIC_OP_NOOP,
            RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
            ..Default::default()
        };
        let mut targets = [DXGI_FORMAT_UNKNOWN; 8];
        targets[0] = format;
        // SAFETY: the description points at live data through the call.
        unsafe {
            let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(root),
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
            };
            device.par_made(7).CreateGraphicsPipelineState(&desc)
        }
    }
}

/// A part of a texture, in whole pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Part {
    pub at: [u32; 2],
    pub size: [u32; 2],
}

impl Part {
    /// All of one of `size`.
    pub(crate) fn whole(size: [u32; 2]) -> Part {
        Part { at: [0; 2], size }
    }
}

/// The part of a back buffer of `buf` the title's picture is drawn in, for a window whose client area
/// is `win`: the buffer is stretched over the window, so in one of another shape (1920x1200, 3440x1440)
/// two of its sides are left black for the picture to keep its own (Issue #22). All of it where the
/// shapes are within 1 % of each other.
fn picture_part_for(buf: [u32; 2], win: [u32; 2]) -> Part {
    let whole = Part::whole(buf);
    if buf.contains(&0) || win.contains(&0) {
        return whole;
    }
    let shape = |size: [u32; 2]| size[0] as f32 / size[1] as f32;
    let wider = shape(win) / shape(buf);
    if (wider - 1.0).abs() < 0.01 {
        return whole;
    }
    // The axis with the black sides, and how much of it the picture takes.
    let (axis, share) = if wider > 1.0 {
        (0, 1.0 / wider)
    } else {
        (1, wider)
    };
    let side = (buf[axis] as f32 * (1.0 - share) * 0.5).round() as u32;
    let mut part = whole;
    part.at[axis] = side;
    part.size[axis] = buf[axis] - 2 * side;
    part
}

/// As [`picture_part_for`], in the window as it is now; all of the buffer under `TEMPO_STRETCH=1`.
pub(crate) fn picture_part(buf: [u32; 2]) -> Part {
    if tempo_switch::flag!("TEMPO_STRETCH") {
        return Part::whole(buf);
    }
    crate::host::shown_client_size().map_or(Part::whole(buf), |win| picture_part_for(buf, win))
}

/// Records into `list`, a list of the layer's own, the draw of `plane`
/// over all of `back`: `back` a render target of `size` and `format`,
/// `plane` readable by pixel shaders and viewed as `viewed`; blended over
/// what `back` holds (`blend`) or in place of it. The draw sets the list's
/// descriptor heap, root signature, pipeline, target, viewport, scissor
/// and topology and puts none of them back. False if nothing was drawn.
#[allow(clippy::too_many_arguments)]
pub(crate) fn record(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    size: [u32; 2],
    format: DXGI_FORMAT,
    plane: &ID3D12Resource,
    viewed: DXGI_FORMAT,
    blend: bool,
) -> bool {
    let paint = if blend { Paint::Overlay } else { Paint::Video };
    record_draw(host, list, back, size, format, (plane, viewed), None, paint)
}

/// As [`record`] of a plane blended over `target`, but of its alpha alone: `target`, of one channel and
/// cleared before the first plane, then holds how much the planes hide of the picture under them.
pub(crate) fn record_opacity(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    target: &ID3D12Resource,
    size: [u32; 2],
    format: DXGI_FORMAT,
    plane: Surface<'_>,
) -> bool {
    let paint = Paint::Opacity;
    record_draw(host, list, target, size, format, plane, None, paint)
}

type Surface<'a> = (&'a ID3D12Resource, DXGI_FORMAT);

/// `TEMPO_PLANE_COMPOSITE` (on by default, `off` turns it off): the present's two planes, the scene (`video`, not the
/// window's whole picture) and the interface (`ui`) over it, drawn in one draw, in place of a draw of
/// the scene and a second blending the interface over it: one full-window pass less on the card. The
/// picture matches the two draws' to within a level of rounding. False (nothing recorded; the caller
/// draws the two) when it is off, for a back buffer format other than 8-bit or 10-bit UNORM, where the
/// interface would be drawn narrower than the scene (a window not 16:9), or when its root signature or
/// pipeline could not be made.
pub(crate) fn record_composite(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    size: [u32; 2],
    format: DXGI_FORMAT,
    video: Surface<'_>,
    ui: Surface<'_>,
) -> bool {
    if !plane_composite()
        || !matches!(
            format,
            DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_R10G10B10A2_UNORM
        )
        || (u64::from(size[0]) * 9 != u64::from(size[1]) * 16 && fit_ui_aspect(size, ui.0))
    {
        return false;
    }
    record_draw(
        host,
        list,
        back,
        size,
        format,
        video,
        Some(ui),
        Paint::Composite,
    )
}

fn plane_composite() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = tempo_switch::flag!("TEMPO_PLANE_COMPOSITE", on);
        if on {
            tracing::info!("present planes: the scene and interface planes drawn in one draw (TEMPO_PLANE_COMPOSITE=1)");
        }
        on
    })
}

/// Whether an interface plane drawn over a target of `size` is fitted to 16:9 (a 16:9 plane on the
/// native output, without the HUD layout; it narrows it where the output is not 16:9).
fn fit_ui_aspect(size: [u32; 2], ui: &ID3D12Resource) -> bool {
    if crate::hud_layout::active() || tempo_core::NATIVE_OUTPUT.get() != Some(&(size[0], size[1])) {
        return false;
    }
    // SAFETY: `ui` is a live resource.
    let source = unsafe { ui.GetDesc() };
    source.Height > 0 && source.Width * 9 == u64::from(source.Height) * 16
}

#[allow(clippy::too_many_arguments)]
fn record_draw(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    size: [u32; 2],
    format: DXGI_FORMAT,
    video: Surface<'_>,
    ui: Option<Surface<'_>>,
    paint: Paint,
) -> bool {
    let Some(pass) = pass(&host.device) else {
        return false;
    };
    let Some(root) = pass.root(&host.device, paint) else {
        return false;
    };
    let Some(pipeline) = pass.pipeline(&host.device, format, paint, root) else {
        return false;
    };
    let blend = paint.over();
    let slot = 2 * (pass.next.fetch_add(1, Ordering::Relaxed) % VIEWS);
    let mut view = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: video.1,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV {
                MostDetailedMip: 0,
                MipLevels: 1,
                ..Default::default()
            },
        },
    };
    let gpu = D3D12_GPU_DESCRIPTOR_HANDLE {
        ptr: pass.gpu + u64::from(slot * pass.step),
    };
    let target = host.rtv(0, Some(back), None);
    // SAFETY: an open list; a slot of our heap; live resources and objects
    // (the pass's own live as long as the process).
    unsafe {
        for (i, (plane, viewed)) in std::iter::once(video).chain(ui).enumerate() {
            let cpu = D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: pass.cpu + ((slot + i as u32) * pass.step) as usize,
            };
            view.Format = viewed;
            host.device
                .CreateShaderResourceView(plane, Some(&view), cpu);
            crate::shows::wrote(cpu, Some(plane), "as a pass's view of a plane");
        }
        list.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        list.SetGraphicsRootSignature(root);
        list.SetPipelineState(&pipeline);
        list.SetGraphicsRootDescriptorTable(0, gpu);
        let hdr = crate::hdr::hdr_active();
        let exposure_mul = if blend { 1.0f32 } else { exposure_ev().exp2() };
        let paper_white = crate::hdr::paper_white();
        let flags: u32 = if hdr && blend {
            2
        } else if hdr {
            1
        } else {
            0
        } | (u32::from(
            paint == Paint::Composite && format == DXGI_FORMAT_R10G10B10A2_UNORM,
        ) << 2);
        let constants = [exposure_mul.to_bits(), paper_white.to_bits(), flags];
        list.SetGraphicsRoot32BitConstants(1, constants.len() as u32, constants.as_ptr().cast(), 0);
        let part = picture_part(size);
        let mut vp = D3D12_VIEWPORT {
            TopLeftX: part.at[0] as f32,
            TopLeftY: part.at[1] as f32,
            Width: part.size[0] as f32,
            Height: part.size[1] as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        if blend && fit_ui_aspect(size, video.0) {
            let width = vp.Width * (size[1] as f32 * 16.0 / 9.0) / size[0] as f32;
            vp.TopLeftX += (vp.Width - width) * 0.5;
            vp.Width = width;
        }
        if !blend && part != Part::whole(size) {
            list.ClearRenderTargetView(target, &[0.0, 0.0, 0.0, 1.0], None);
        }
        list.OMSetRenderTargets(1, Some(&target), false, None);
        list.RSSetViewports(&[vp]);
        list.RSSetScissorRects(&[RECT {
            left: 0,
            top: 0,
            right: size[0] as i32,
            bottom: size[1] as i32,
        }]);
        list.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY(
            4,
        ));
        list.DrawInstanced(3, 1, 0, 0);
    }
    true
}

// bandaid: host objects counted where they are made (`crate::parwaits::Made`).
use crate::parwaits::Made as _;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_keeps_its_shape_in_a_window_of_another() {
        let of = |win| picture_part_for([3840, 2160], win);
        let whole = Part::whole([3840, 2160]);
        assert_eq!(of([1920, 1080]), whole);
        assert_eq!(of([2560, 1440]), whole);
        // (a pixel less for its height, as a fitted window's)
        assert_eq!(of([2490, 1401]), whole);
        // 16:10: above and below, 1920x1080 as shown.
        let part = |at, size| Part { at, size };
        assert_eq!(of([1920, 1200]), part([0, 108], [3840, 1944]));
        // 21:9: left and right, 2560x1440 as shown.
        assert_eq!(of([3440, 1440]), part([491, 0], [2858, 2160]));
    }

    #[test]
    fn pq_and_scrgb_plane_shader_compiles_with_fxc() {
        use windows::core::s;
        assert!(crate::hlsl::fxc(SOURCE, s!("corner"), s!("vs_5_1")).is_ok());
        assert!(crate::hlsl::fxc(SOURCE, s!("texel"), s!("ps_5_1")).is_ok());
        assert!(crate::hlsl::fxc(SOURCE, s!("composite"), s!("ps_5_1")).is_ok());
        assert!(crate::hlsl::fxc(SOURCE, s!("opacity"), s!("ps_5_1")).is_ok());
    }
}
