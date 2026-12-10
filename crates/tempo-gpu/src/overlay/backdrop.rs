//! The game's picture behind the settings menu and the profile picker,
//! blurred and dimmed, so that what the player reads stands out from what
//! moves behind it. Recorded into the present's list before the panels are
//! copied: the back buffer is copied out, brought down to a quarter of its
//! size (each texel the mean of four by four), blurred across and down
//! (a Gaussian of six quarter texels), and drawn back over the whole
//! output, darker.
//!
//! The values are blurred as the back buffer holds them (encoded, not
//! linear light): a blur this wide hides the difference. The dimming is
//! by format: an SDR picture's encoded values by a half, a PQ picture's
//! (HDR10) by less, since PQ's code values fall faster in light, and a
//! linear one (scRGB) by more.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::transition;

const SOURCE: &str = r#"
cbuffer C : register(b0) { float2 step; float dim; uint mode; };
Texture2D<float4> t : register(t0);
SamplerState s : register(s0);

struct V { float4 pos : SV_Position; float2 uv : TEXCOORD0; };

V vs(uint id : SV_VertexID) {
    V v;
    float2 uv = float2((id << 1) & 2, id & 2);
    v.uv = uv;
    v.pos = float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return v;
}

float4 ps(V v) : SV_Target {
    if (mode == 0) {
        // A quarter texel is four by four of the source: four bilinear
        // taps, each between two by two of them.
        float3 c = t.SampleLevel(s, v.uv + step * float2(-1, -1), 0).rgb
                 + t.SampleLevel(s, v.uv + step * float2( 1, -1), 0).rgb
                 + t.SampleLevel(s, v.uv + step * float2(-1,  1), 0).rgb
                 + t.SampleLevel(s, v.uv + step * float2( 1,  1), 0).rgb;
        return float4(c * 0.25, 1);
    }
    if (mode == 3) {
        return float4(t.SampleLevel(s, v.uv, 0).rgb * dim, 1);
    }
    // Across (1) or down (2): `step` is a texel that way.
    float3 c = 0;
    float total = 0;
    [unroll] for (int i = -14; i <= 14; i++) {
        float w = exp(-(i * i) / 72.0);
        c += t.SampleLevel(s, v.uv + step * i, 0).rgb * w;
        total += w;
    }
    return float4(c / total, 1);
}
"#;

/// The constants: the step (two floats), the dimming, the mode.
const CONSTANTS: u32 = 4;
/// The blur's own textures' format.
const BLURRED: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
/// Views in our heap, used as a ring: four a present.
const VIEWS: u32 = 96;

/// Why the blur was given up for the run.
static GIVEN_UP: OnceLock<String> = OnceLock::new();

fn give_up(why: String) {
    if GIVEN_UP.set(why.clone()).is_ok() {
        tracing::warn!("blur behind the settings menu given up for the run: {why}");
    }
}

/// The textures for one output: its copy (of the back buffer's format)
/// and two at a quarter of its size, all resting as shader resources.
#[derive(Clone)]
struct Textures {
    size: (u32, u32, i32),
    full: ID3D12Resource,
    a: ID3D12Resource,
    b: ID3D12Resource,
}

struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    root: ID3D12RootSignature,
    made: Mutex<Vec<(i32, Option<ID3D12PipelineState>)>>,
    textures: Mutex<Option<Textures>>,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| {
        Pass::new(device)
            .map_err(|e| give_up(format!("its heap or root signature ({e})")))
            .ok()
    })
    .as_ref()
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: 0,
        };
        let params = [
            crate::host::root_param_constants(0, CONSTANTS),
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
        ];
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            MaxLOD: D3D12_FLOAT32_MAX,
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
        // SAFETY: the description points at the live parameters, range and
        // sampler; the blob's bytes are used before it is dropped; plain
        // heap creation and queries.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(
                blob.GetBufferPointer().cast::<u8>(),
                blob.GetBufferSize(),
            );
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let views: ID3D12DescriptorHeap =
                device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: kind,
                    NumDescriptors: VIEWS,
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
                made: Mutex::default(),
                textures: Mutex::new(None),
            })
        }
    }

    /// The pipeline that draws into a target of `format`.
    fn pipeline(&self, device: &ID3D12Device, format: DXGI_FORMAT) -> Option<ID3D12PipelineState> {
        let mut made = self.made.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, pipeline)) = made.iter().find(|m| m.0 == format.0) {
            return pipeline.clone();
        }
        let pipeline = self
            .make(device, format)
            .map_err(|e| give_up(format!("its pipeline, format {} ({e})", format.0)))
            .ok();
        made.push((format.0, pipeline.clone()));
        pipeline
    }

    fn make(
        &self,
        device: &ID3D12Device,
        format: DXGI_FORMAT,
    ) -> windows::core::Result<ID3D12PipelineState> {
        use windows::core::s;
        let vs = crate::host::compile(SOURCE, s!("vs"), s!("vs_5_1"))?;
        let ps = crate::host::compile(SOURCE, s!("ps"), s!("ps_5_1"))?;
        let code = |bytes: &[u8]| D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytes.as_ptr().cast(),
            BytecodeLength: bytes.len(),
        };
        let mut blending = D3D12_BLEND_DESC::default();
        blending.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
        let mut targets = [DXGI_FORMAT_UNKNOWN; 8];
        targets[0] = format;
        // SAFETY: the description points at live data through the call.
        unsafe {
            device.CreateGraphicsPipelineState(&D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&self.root),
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
            })
        }
    }

    /// The textures for an output `width` x `height` of `format`: those
    /// there are if they are for it, else new ones.
    fn textures(
        &self,
        device: &ID3D12Device,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
    ) -> Option<Textures> {
        let mut textures = self.textures.lock().unwrap_or_else(|e| e.into_inner());
        let size = (width, height, format.0);
        if let Some(t) = textures.as_ref().filter(|t| t.size == size) {
            return Some(t.clone());
        }
        let (qw, qh) = (width.div_ceil(4), height.div_ceil(4));
        let made = Textures {
            size,
            full: texture(device, width, height, format, D3D12_RESOURCE_FLAG_NONE)?,
            a: texture(
                device,
                qw,
                qh,
                BLURRED,
                D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            )?,
            b: texture(
                device,
                qw,
                qh,
                BLURRED,
                D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            )?,
        };
        *textures = Some(made.clone());
        Some(made)
    }
}

/// A texture of ours, resting as a pixel shader's resource.
fn texture(
    device: &ID3D12Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags: D3D12_RESOURCE_FLAGS,
) -> Option<ID3D12Resource> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: u64::from(width),
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: flags,
    };
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture.
    let result = unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
            None,
            &mut made,
        )
    };
    match (result, made) {
        (Ok(()), Some(t)) => {
            crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &t);
            Some(t)
        }
        (result, _) => {
            give_up(format!(
                "a texture {width}x{height} of format {} ({result:?})",
                format.0
            ));
            None
        }
    }
}

/// How much darker the picture is drawn back, for a back buffer of
/// `format` (module comment).
fn dim(format: DXGI_FORMAT, hdr: bool) -> f32 {
    match format {
        DXGI_FORMAT_R16G16B16A16_FLOAT => 0.25,
        DXGI_FORMAT_R10G10B10A2_UNORM if hdr => 0.8,
        _ => 0.5,
    }
}

/// Records into `list` the blur of `back` (in the copy-destination state,
/// `width` x `height` of `format`), leaving it in that state. The textures
/// it used, which the caller keeps until the list has run; none if it was
/// not recorded.
pub(super) fn record(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    format: DXGI_FORMAT,
    width: u32,
    height: u32,
) -> Vec<ID3D12Resource> {
    if GIVEN_UP.get().is_some() || width < 4 || height < 4 {
        return Vec::new();
    }
    let Some(pass) = pass(&host.device) else {
        return Vec::new();
    };
    let (Some(small), Some(whole)) = (
        pass.pipeline(&host.device, BLURRED),
        pass.pipeline(&host.device, format),
    ) else {
        return Vec::new();
    };
    let Some(t) = pass.textures(&host.device, width, height, format) else {
        return Vec::new();
    };
    let (qw, qh) = (width.div_ceil(4), height.div_ceil(4));
    let view = |texture: &ID3D12Resource, format: DXGI_FORMAT| {
        let slot = pass.next.fetch_add(1, Relaxed) % VIEWS;
        let cpu = D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: pass.cpu + (slot * pass.step) as usize,
        };
        let read = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: format,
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
        // SAFETY: a slot of our heap, a ring long enough that no list in
        // flight still reads it; a live texture.
        unsafe {
            host.device
                .CreateShaderResourceView(texture, Some(&read), cpu)
        };
        crate::shows::wrote(cpu, Some(texture), "as the blur behind the menu's view");
        D3D12_GPU_DESCRIPTOR_HANDLE {
            ptr: pass.gpu + u64::from(slot * pass.step),
        }
    };
    let location = |texture: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: a borrowed pointer the location never releases.
        pResource: unsafe { std::mem::transmute_copy(texture) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: 0,
        },
    };
    let (rt, read, copy_dest, copy_source) = (
        D3D12_RESOURCE_STATE_RENDER_TARGET,
        D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
        D3D12_RESOURCE_STATE_COPY_DEST,
        D3D12_RESOURCE_STATE_COPY_SOURCE,
    );
    let draw = |pipeline: &ID3D12PipelineState,
                target: &ID3D12Resource,
                (w, h): (u32, u32),
                from: D3D12_GPU_DESCRIPTOR_HANDLE,
                constants: [f32; 4]| {
        let rtv = host.rtv(0, Some(target), None);
        // SAFETY: an open list; our heap, root signature and pipeline,
        // live as long as the process; the target in the render target
        // state; constants of the root signature's count.
        unsafe {
            list.SetPipelineState(pipeline);
            list.SetGraphicsRoot32BitConstants(0, CONSTANTS, constants.as_ptr().cast(), 0);
            list.SetGraphicsRootDescriptorTable(1, from);
            list.OMSetRenderTargets(1, Some(&rtv), false, None);
            list.RSSetViewports(&[D3D12_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: w as f32,
                Height: h as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]);
            list.RSSetScissorRects(&[RECT {
                left: 0,
                top: 0,
                right: w as i32,
                bottom: h as i32,
            }]);
            list.DrawInstanced(3, 1, 0, 0);
        }
    };
    let mode = |m: u32| f32::from_bits(m);
    let (full, a, b) = (
        view(&t.full, format),
        view(&t.a, BLURRED),
        view(&t.b, BLURRED),
    );
    // SAFETY: an open list; the back buffer in the copy-destination state
    // as the caller gives it, our textures in the states this keeps; the
    // caller keeps them until the list has run.
    unsafe {
        list.ResourceBarrier(&[
            transition(back, copy_dest, copy_source),
            transition(&t.full, read, copy_dest),
        ]);
        list.CopyTextureRegion(&location(&t.full), 0, 0, 0, &location(back), None);
        list.ResourceBarrier(&[
            transition(&t.full, copy_dest, read),
            transition(back, copy_source, rt),
            transition(&t.a, read, rt),
        ]);
        list.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        list.SetGraphicsRootSignature(&pass.root);
        list.IASetPrimitiveTopology(
            windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
        );
    }
    let (sw, sh) = (1.0 / width as f32, 1.0 / height as f32);
    draw(&small, &t.a, (qw, qh), full, [sw, sh, 1.0, mode(0)]);
    // SAFETY: as above.
    unsafe {
        list.ResourceBarrier(&[transition(&t.a, rt, read), transition(&t.b, read, rt)]);
    }
    draw(
        &small,
        &t.b,
        (qw, qh),
        a,
        [1.0 / qw as f32, 0.0, 1.0, mode(1)],
    );
    // SAFETY: as above.
    unsafe {
        list.ResourceBarrier(&[transition(&t.b, rt, read), transition(&t.a, read, rt)]);
    }
    draw(
        &small,
        &t.a,
        (qw, qh),
        b,
        [0.0, 1.0 / qh as f32, 1.0, mode(2)],
    );
    // SAFETY: as above.
    unsafe {
        list.ResourceBarrier(&[transition(&t.a, rt, read)]);
    }
    let dim = dim(format, crate::hdr::hdr_active());
    draw(&whole, back, (width, height), a, [0.0, 0.0, dim, mode(3)]);
    // SAFETY: as above.
    unsafe {
        list.ResourceBarrier(&[transition(back, rt, copy_dest)]);
    }
    vec![t.full, t.a, t.b]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_compiles() {
        use windows::core::s;
        crate::host::compile(SOURCE, s!("vs"), s!("vs_5_1")).expect("vertex shader compiles");
        crate::host::compile(SOURCE, s!("ps"), s!("ps_5_1")).expect("pixel shader compiles");
    }

    #[test]
    fn hdr_is_dimmed_less_and_linear_light_more() {
        let sdr = dim(DXGI_FORMAT_R8G8B8A8_UNORM, false);
        assert!(dim(DXGI_FORMAT_R10G10B10A2_UNORM, true) > sdr);
        assert_eq!(dim(DXGI_FORMAT_R10G10B10A2_UNORM, false), sdr);
        assert!(dim(DXGI_FORMAT_R16G16B16A16_FLOAT, false) < sdr);
    }
}
