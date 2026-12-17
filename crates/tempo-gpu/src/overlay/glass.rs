//! A panel the frame shows through: the performance overlay's. Where the other panels are
//! copied over the frame, this one is blended onto it, so that its ground can be translucent
//! and its corners round without a copy to a row.
//!
//! The picture is premultiplied RGBA of display values, as egui paints it over a clear ground
//! ([`super::paint_glass`]), written as it is into an upload buffer. One triangle over the
//! picture's place, which the viewport and the scissor are, reads the buffer a word to a pixel,
//! makes the colour the back buffer's kind of value (display values as they are, linear light
//! for a float buffer, PQ in BT.2020 at the paper white for an HDR10 one, as
//! [`super::encode`] makes them for the copied panels) and blends it by its alpha. No view is
//! made and no texture: the buffer is a root parameter of the pass, which is why the shader
//! holds what it reads inside the picture itself (a read past the buffer's end hung the card:
//! observed 2026-12-16 with the picture's left edge on an odd pixel, where the pixel to its left
//! is shaded with its block).

use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::transition;

const SOURCE: &str = r#"
cbuffer C : register(b0) { int2 origin; int2 extent; uint mode; float white; };
StructuredBuffer<uint> p : register(t0);

float4 vs(uint id : SV_VertexID) : SV_Position {
    float2 uv = float2((id << 1) & 2, id & 2);
    return float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
}

float3 pq(float3 nits) {
    float3 y = pow(saturate(nits / 10000.0), 2610.0 / 16384.0);
    return pow((3424.0 / 4096.0 + 2413.0 / 4096.0 * 32.0 * y)
             / (1.0 + 2392.0 / 4096.0 * 32.0 * y), 2523.0 / 4096.0 * 128.0);
}

float4 ps(float4 pos : SV_Position) : SV_Target {
    // Held inside the picture: the card also runs this for the neighbours of a pixel at the
    // scissor's edge (its 2x2 block), and the buffer, a root parameter, has no end it knows.
    int2 at = clamp(int2(pos.xy) - origin, int2(0, 0), extent - 1);
    uint v = p[at.y * extent.x + at.x];
    float a = (v >> 24) / 255.0;
    if (a == 0) discard;
    float3 c = saturate(float3(v & 255, (v >> 8) & 255, (v >> 16) & 255) / 255.0 / a);
    if (mode == 1) {
        // Linear light, 1.0 the display's SDR white.
        c = c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4);
    } else if (mode == 2) {
        // PQ in BT.2020, white at `white` nits.
        float3 l = pow(c, 2.2);
        c = pq(white * float3(
            dot(l, float3(0.6274039, 0.3292830, 0.0433131)),
            dot(l, float3(0.0690973, 0.9195404, 0.0113623)),
            dot(l, float3(0.0163914, 0.0880133, 0.8955953))));
    }
    return float4(c * a, a);
}
"#;

/// The constants: the picture's left and top in the output, its width and height, the mode,
/// the white.
const CONSTANTS: u32 = 6;

/// Why the pass was given up for the run: the panel is then not drawn.
static GIVEN_UP: OnceLock<String> = OnceLock::new();

fn give_up(why: String) {
    if GIVEN_UP.set(why.clone()).is_ok() {
        tracing::warn!("the performance overlay is not drawn in this run: {why}");
    }
}

struct Pass {
    root: ID3D12RootSignature,
    /// The pipeline for each format drawn into, or none where it could not be made.
    made: Mutex<Vec<(i32, Option<ID3D12PipelineState>)>>,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| {
        Pass::new(device)
            .map_err(|e| give_up(format!("its root signature ({e})")))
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
        // SAFETY: the description points at the live parameters; the blob's bytes are used
        // before it is dropped.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(
                blob.GetBufferPointer().cast::<u8>(),
                blob.GetBufferSize(),
            );
            Ok(Pass {
                root: device.CreateRootSignature(0, bytes)?,
                made: Mutex::default(),
            })
        }
    }

    /// The pipeline that blends into a target of `format`.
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
        // Premultiplied: the colour as it is, over what shows through.
        let mut blending = D3D12_BLEND_DESC::default();
        blending.RenderTarget[0] = D3D12_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D12_BLEND_ONE,
            DestBlend: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D12_BLEND_OP_ADD,
            SrcBlendAlpha: D3D12_BLEND_ONE,
            DestBlendAlpha: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D12_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
            ..Default::default()
        };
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
}

/// How the pass makes a display value the back buffer's: 0 as it is, 1 linear light, 2 PQ.
fn mode(format: DXGI_FORMAT, hdr: bool) -> u32 {
    match format {
        DXGI_FORMAT_R16G16B16A16_FLOAT => 1,
        DXGI_FORMAT_R10G10B10A2_UNORM if hdr => 2,
        _ => 0,
    }
}

/// Records into `list` the blend of the picture in `buffer` (`size` pixels, a word each, rows
/// one after the other) onto `back` (in the copy-destination state, of `format`) at `at`,
/// inside it, leaving `back` in that state. The caller keeps `buffer` until the list
/// has run. False if it was not recorded.
pub(super) fn record(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    format: DXGI_FORMAT,
    buffer: &ID3D12Resource,
    size: (u32, u32),
    at: (u32, u32),
) -> bool {
    if GIVEN_UP.get().is_some() {
        return false;
    }
    let Some(pass) = pass(&host.device) else {
        return false;
    };
    let Some(pipeline) = pass.pipeline(&host.device, format) else {
        return false;
    };
    let hdr = crate::hdr::hdr_active();
    let constants: [u32; CONSTANTS as usize] = [
        at.0,
        at.1,
        size.0,
        size.1,
        mode(format, hdr),
        crate::hdr::paper_white().to_bits(),
    ];
    let (copy_dest, target) = (
        D3D12_RESOURCE_STATE_COPY_DEST,
        D3D12_RESOURCE_STATE_RENDER_TARGET,
    );
    let rtv = host.rtv(0, Some(back), None);
    // SAFETY: an open list; our root signature and pipeline, live as long as the process; the
    // back buffer in the state the caller gives it and left in it; the buffer live until the
    // list has run, `size.0 * size.1` words long, which the scissor keeps the reads inside.
    unsafe {
        list.ResourceBarrier(&[transition(back, copy_dest, target)]);
        list.SetGraphicsRootSignature(&pass.root);
        list.SetPipelineState(&pipeline);
        list.IASetPrimitiveTopology(
            windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
        );
        list.SetGraphicsRoot32BitConstants(0, CONSTANTS, constants.as_ptr().cast(), 0);
        list.SetGraphicsRootShaderResourceView(1, buffer.GetGPUVirtualAddress());
        list.OMSetRenderTargets(1, Some(&rtv), false, None);
        list.RSSetViewports(&[D3D12_VIEWPORT {
            TopLeftX: at.0 as f32,
            TopLeftY: at.1 as f32,
            Width: size.0 as f32,
            Height: size.1 as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }]);
        list.RSSetScissorRects(&[RECT {
            left: at.0 as i32,
            top: at.1 as i32,
            right: (at.0 + size.0) as i32,
            bottom: (at.1 + size.1) as i32,
        }]);
        list.DrawInstanced(3, 1, 0, 0);
        list.ResourceBarrier(&[transition(back, target, copy_dest)]);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_compiles() {
        use windows::core::s;
        crate::host::compile(SOURCE, s!("vs"), s!("vs_5_1")).expect("vertex shader");
        crate::host::compile(SOURCE, s!("ps"), s!("ps_5_1")).expect("pixel shader");
    }

    #[test]
    fn a_display_value_is_made_the_back_buffer_s_kind() {
        assert_eq!(mode(DXGI_FORMAT_R8G8B8A8_UNORM, false), 0);
        assert_eq!(mode(DXGI_FORMAT_B8G8R8A8_UNORM, true), 0);
        assert_eq!(mode(DXGI_FORMAT_R10G10B10A2_UNORM, false), 0);
        assert_eq!(mode(DXGI_FORMAT_R10G10B10A2_UNORM, true), 2);
        assert_eq!(mode(DXGI_FORMAT_R16G16B16A16_FLOAT, false), 1);
    }
}
