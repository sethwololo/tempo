//! The decode pass of DLSS Ray Reconstruction's guides (`crate::gbuffer`):
//! the title's G-buffer holds its albedo as sRGB, its normal as 24-bit
//! octahedral bytes beside smoothness, and its specular albedo encoded (its
//! F0); ray reconstruction takes linear albedo (no sRGB formats), world
//! normals in `[-1, 1]` with roughness in their alpha (packed) and the
//! linear specular albedo as the view sees it: F0 integrated with the
//! environment BRDF, by NVIDIA's fit (Streamline
//! `docs/ProgrammingGuideDLSS_RR.md`, 4.2.1, MIT), for which the pass is
//! given the camera. A compute shader of ours, recorded on the host list
//! just before the evaluation, writes the three into textures of ours
//! (RGBA16F, the G-buffer's size), which are handed over in place of the
//! targets. Ported from DropItLikeItsHot (`dilih-gpu`
//! `streamline/rr_decode.rs`), the albedo copy added.
//!
//! A fourth output is the reflections' hit distance (`crate::rrhit`), filled
//! from the newest snapshot of the title's half-size one: on glossy
//! surfaces a mean of the neighbours on the pixel's own surface, a ray that
//! met nothing taken as far; a steady 64 m on rough ones. Pixels of the sky
//! get neutral guides. What each part does to the picture is in
//! `docs/notes/rt-reflection-denoiser.md`. The glossy fill and the sky are
//! ported from larp-more-better v0.8.1 (`crates/larp-gpu/src/rrdecode.rs`,
//! GPL-3.0-or-later), whose earlier fill came from larp-frontier
//! (`crates/larp-gpu/src/rrdecode.rs`), after rickestrickster/larp
//! v1.3.0-rr-release's `DLSSD.SpecularHitDistance` fill (GPL-3.0-or-later,
//! `crates/larp-gpu/src/dlssrr.rs`).
//!
//! Where a pane of glass stands in front of the scene, its own layer and
//! the distance of the rays it reflects (`crate::rrglass`, behind
//! `TEMPO_RR_GLASS_GUIDES`) give the guides there: the pane's normal and
//! roughness, the specular albedo of glass (F0 0.04), the distance at the
//! pane's texel or the nearest on the same pane, and the albedo behind it
//! darkened by what the pane reflects. Ported from larp-more-better v0.8.1
//! (`crates/larp-gpu/src/rrraw/guides/glass.rs`, GPL-3.0-or-later).
//!
//! The math is here twice: in the shader, and in Rust (test only) to check
//! it against the title's encoding as its pixel shaders do it. Keep the two
//! alike.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

/// A side of the square of pixels a thread group decodes.
const GROUP: u32 = 8;
/// Descriptor heaps in turn: one per evaluation, none rewritten while a
/// frame in flight may still read it.
const HEAPS: usize = 16;
/// Views in a heap: the three targets, the hit distance snapshot, the
/// depth, the panes' layer and their distance, then the four outputs.
const VIEWS: u32 = 11;
/// The first output's view.
const OUTS_AT: usize = 7;

/// The state the outputs are in between passes and when handed over.
const READ: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATES(
    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0,
);

const ROOT: &str = "RootConstants(num32BitConstants=20, b0), DescriptorTable(SRV(t0, numDescriptors=7), UAV(u0, numDescriptors=4))";

const SOURCE: &str = include_str!("hlsl/rr_decode.hlsl");

fn source() -> String {
    format!("#define RR_ROOT \"{ROOT}\"\n{SOURCE}")
}

/// The compiled pass.
struct Pass {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

/// The pass once it is made; the first ask starts making it on a thread of
/// its own (until then the upscaling falls back to Super Resolution), and a
/// pass that fails to make stays absent (said once).
fn pass() -> Option<&'static Pass> {
    static MADE: OnceLock<Option<Pass>> = OnceLock::new();
    static STARTED: AtomicBool = AtomicBool::new(false);
    if let Some(made) = MADE.get() {
        return made.as_ref();
    }
    if !STARTED.swap(true, Ordering::AcqRel) {
        let spawned = std::thread::Builder::new()
            .name("tempo-rr-decode-compile".into())
            .spawn(|| {
                let _ = MADE.set(make());
            });
        if spawned.is_err() {
            let _ = MADE.set(None);
        }
    }
    None
}

/// Starts making the pass (the upscaler was set to ray reconstruction).
pub(crate) fn prepare() {
    let _ = pass();
}

/// Whether the pass is made.
pub(crate) fn ready() -> bool {
    pass().is_some()
}

fn make() -> Option<Pass> {
    let host = crate::host::host()?;
    let code = match crate::hlsl::program!("rr_decode", &source(), "tempo_rr_decode", "cs_5_1") {
        Ok(code) => code,
        Err(e) => {
            tracing::warn!(error = %e, "DLSS Ray Reconstruction: the guide decode shader did not compile");
            return None;
        }
    };
    // SAFETY: the code's own bytes, the root signature inside it; plain creations.
    let made = unsafe {
        host.device
            .CreateRootSignature::<ID3D12RootSignature>(0, &code)
            .and_then(|root| {
                let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: code.as_ptr().cast(),
                        BytecodeLength: code.len(),
                    },
                    ..Default::default()
                };
                let pso = host
                    .device
                    .CreateComputePipelineState::<ID3D12PipelineState>(&desc)?;
                Ok(Pass { root, pso })
            })
    };
    match made {
        Ok(pass) => {
            tracing::info!("DLSS Ray Reconstruction: the guide decode pass is made");
            Some(pass)
        }
        Err(e) => {
            tracing::warn!(error = %e, "DLSS Ray Reconstruction: the guide decode pass was not made");
            None
        }
    }
}

/// Our outputs at a size: albedo, normals with roughness, specular albedo.
/// Every list that names them holds a share until it has run.
pub(crate) struct Outputs {
    size: [u32; 2],
    pub albedo: ID3D12Resource,
    pub normal_roughness: ID3D12Resource,
    pub specular: ID3D12Resource,
    /// The reflections' hit distance in metres (R16F;
    /// `DLSSD.SpecularHitDistance`, `crate::rrhit`).
    pub hit_distance: ID3D12Resource,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Outputs {}
// SAFETY: as above.
unsafe impl Sync for Outputs {}

static OUTPUTS: Mutex<Option<Arc<Outputs>>> = Mutex::new(None);
struct Heaps(Vec<ID3D12DescriptorHeap>);
// SAFETY: as above.
unsafe impl Send for Heaps {}
static HEAP_LIST: Mutex<Heaps> = Mutex::new(Heaps(Vec::new()));
static NEXT_HEAP: AtomicUsize = AtomicUsize::new(0);

fn output(device: &ID3D12Device, size: [u32; 2]) -> Result<ID3D12Resource, &'static str> {
    output_as(device, size, DXGI_FORMAT_R16G16B16A16_FLOAT)
}

fn output_as(
    device: &ID3D12Device,
    size: [u32; 2],
    format: DXGI_FORMAT,
) -> Result<ID3D12Resource, &'static str> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation into our own out value.
    unsafe {
        device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, READ, None, &mut made)
    }
    .map_err(|_| "no texture for the decoded guides")?;
    let made = made.ok_or("no texture for the decoded guides")?;
    crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
    Ok(made)
}

/// A G-buffer target's format as the pass views it: its bytes as they are,
/// or decoded from sRGB for `srgb` (the albedo bound sRGB).
fn view_format(format: DXGI_FORMAT, srgb: bool) -> DXGI_FORMAT {
    match format {
        // (A UNORM texture cannot be viewed sRGB, nor bound so.)
        DXGI_FORMAT_R8G8B8A8_TYPELESS | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB if srgb => {
            DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
        }
        DXGI_FORMAT_R8G8B8A8_TYPELESS | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => {
            DXGI_FORMAT_R8G8B8A8_UNORM
        }
        other => other,
    }
}

/// Records the decode of `inputs` (host textures of the albedo, normals and
/// specular targets, in a state a compute shader reads) into `list` for a
/// `size` scene. `depth` (the scene's, in such a state too, with the
/// camera's `planes` and whether it is inverted) keeps the hit distance's
/// fill on one surface and finds the sky; `camera` (world to view, view to
/// clip, as handed to the feature) gives each pixel's view of its surface.
/// Leaves the list's heaps, root signature and pipeline changed: the caller
/// restores the title's state. The outputs are in [`READ`] and held by
/// `list`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn record(
    list: &crate::host::HostList,
    inputs: [&ID3D12Resource; 3],
    albedo_srgb: bool,
    size: [u32; 2],
    depth: Option<&ID3D12Resource>,
    planes: [f32; 2],
    depth_inverted: bool,
    camera: &[[[f32; 4]; 4]; 2],
) -> Result<Arc<Outputs>, &'static str> {
    let pass = pass().ok_or("the guide decode pass is not made (yet)")?;
    let host = crate::host::host().ok_or("no host device")?;
    let device = &host.device;
    let outputs = {
        let mut slot = OUTPUTS.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref().filter(|o| o.size == size) {
            Some(o) => o.clone(),
            None => {
                let made = Arc::new(Outputs {
                    size,
                    albedo: output(device, size)?,
                    normal_roughness: output(device, size)?,
                    specular: output(device, size)?,
                    hit_distance: output_as(device, size, DXGI_FORMAT_R16_FLOAT)?,
                });
                // The old ones go once the lists that named them have run.
                *slot = Some(made.clone());
                made
            }
        }
    };
    let heap = {
        let mut heaps = HEAP_LIST.lock().unwrap_or_else(|e| e.into_inner());
        while heaps.0.len() < HEAPS {
            // SAFETY: plain creation.
            let made = unsafe {
                device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: VIEWS,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
            };
            heaps
                .0
                .push(made.map_err(|_| "no descriptor heap for the guide decode")?);
        }
        heaps.0[NEXT_HEAP.fetch_add(1, Ordering::Relaxed) % HEAPS].clone()
    };
    // The reflections' hit distance (`crate::rrhit`), newest snapshot, and
    // the depth it is filtered by.
    let hit = crate::rrhit::wanted().then(crate::rrhit::newest).flatten();
    // SAFETY: a live texture's description.
    let depth_format = depth.and_then(|d| depth_view_format(unsafe { d.GetDesc() }.Format));
    let depth = depth.filter(|_| depth_format.is_some());
    // The panes' layer and distance (`crate::rrglass`): a layer of the
    // scene's size, in a layout the list knows, beside a depth that is
    // inverted (the layer's is too).
    let glass = crate::rrglass::newest()
        .filter(|_| depth.is_some() && depth_inverted)
        .filter(|(layer, _)| {
            // SAFETY: a live texture's description.
            let d = unsafe { layer.texture.GetDesc() };
            d.Width == u64::from(size[0]) && d.Height == size[1]
        })
        .and_then(|(layer, distance)| {
            let layout = list.layout_now(&layer)?;
            Some((layer, distance, layout))
        });
    let flags = u32::from(hit.is_some())
        | (u32::from(depth_inverted) << 1)
        | (u32::from(depth.is_some()) << 2)
        | (u32::from(glass.is_some()) << 3)
        | (u32::from(glass.is_some() && crate::rrglass::darkened()) << 4);
    let mut words = [0u32; 20];
    words[..5].copy_from_slice(&[
        size[0],
        size[1],
        flags,
        planes[0].to_bits(),
        planes[1].to_bits(),
    ]);
    words[5..].copy_from_slice(&camera_words(camera));
    let outs = [
        &outputs.albedo,
        &outputs.normal_roughness,
        &outputs.specular,
        &outputs.hit_distance,
    ];
    let l = &list.list;
    // SAFETY: an open list; views of live textures in a heap no frame in
    // flight reads (taken in turn); the outputs go from READ to unordered
    // access and back around the dispatch.
    unsafe {
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
            as usize;
        let cpu = heap.GetCPUDescriptorHandleForHeapStart();
        let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: cpu.ptr + i * step,
        };
        for (i, input) in inputs.iter().enumerate() {
            let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: view_format(input.GetDesc().Format, i == 0 && albedo_srgb),
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_SRV {
                        MipLevels: 1,
                        ..Default::default()
                    },
                },
            };
            device.CreateShaderResourceView(Some(*input), Some(&desc), at(i));
        }
        // t3 the hit distance snapshot, t4 the depth (null views when
        // absent: they read zero).
        let srv = |format: DXGI_FORMAT| D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: format,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV {
                    MipLevels: 1,
                    ..Default::default()
                },
            },
        };
        device.CreateShaderResourceView(
            hit.as_ref(),
            Some(&srv(DXGI_FORMAT_R16G16B16A16_FLOAT)),
            at(3),
        );
        device.CreateShaderResourceView(
            depth,
            Some(&srv(depth_format.unwrap_or(DXGI_FORMAT_R32_FLOAT))),
            at(4),
        );
        // t5 the panes' layer, t6 their distance.
        device.CreateShaderResourceView(
            glass.as_ref().map(|g| &g.0.texture),
            Some(&srv(DXGI_FORMAT_R32G32_UINT)),
            at(5),
        );
        device.CreateShaderResourceView(
            glass.as_ref().map(|g| &g.1),
            Some(&srv(DXGI_FORMAT_R16G16_FLOAT)),
            at(6),
        );
        for (i, out) in outs.iter().enumerate() {
            let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: if i == 3 {
                    DXGI_FORMAT_R16_FLOAT
                } else {
                    DXGI_FORMAT_R16G16B16A16_FLOAT
                },
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_UAV {
                        MipSlice: 0,
                        PlaneSlice: 0,
                    },
                },
            };
            device.CreateUnorderedAccessView(
                Some(*out),
                None::<&ID3D12Resource>,
                Some(&desc),
                at(OUTS_AT + i),
            );
        }
        // The layer, a title texture, goes to a shader's read and back.
        let layer_barriers = glass.as_ref().map(|(layer, _, layout)| {
            crate::barriers::around(
                &layer.texture,
                crate::barriers::WHOLE,
                *layout,
                crate::barriers::ACCESS_SHADER_RESOURCE,
            )
        });
        let uav = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        l.ResourceBarrier(&outs.map(|o| crate::host::transition(o, READ, uav)));
        if let Some([to, _]) = &layer_barriers {
            crate::barriers::record_textures(l, std::slice::from_ref(to));
        }
        l.SetDescriptorHeaps(&[Some(heap.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(&pass.pso);
        l.SetComputeRoot32BitConstants(0, words.len() as u32, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
        l.Dispatch(size[0].div_ceil(GROUP), size[1].div_ceil(GROUP), 1);
        l.ResourceBarrier(&outs.map(|o| crate::host::transition(o, uav, READ)));
        if let Some([_, back]) = &layer_barriers {
            crate::barriers::record_textures(l, std::slice::from_ref(back));
        }
    }
    list.hold(Box::new(outputs.clone()));
    if let Some(hit) = hit {
        list.keep(&hit);
    }
    if let Some((layer, distance, _)) = glass {
        list.keep(&distance);
        list.hold(Box::new(layer));
    }
    Ok(outputs)
}

/// The shader's camera words, from the matrices handed to the feature
/// (vectors are rows, `crate::framegen`): the projection's scale across and
/// up, a padding word, then the camera's right, up and forward axes in the
/// world, each with a fourth word. The world-to-view rotation's columns are
/// the camera's right, up and back axes; it looks down the back axis's
/// negative.
fn camera_words([to_view, to_clip]: &[[[f32; 4]; 4]; 2]) -> [u32; 15] {
    let column = |j: usize| [to_view[0][j], to_view[1][j], to_view[2][j]];
    let [right, up, back] = [column(0), column(1), column(2)];
    [
        to_clip[0][0],
        to_clip[1][1],
        0.0,
        right[0],
        right[1],
        right[2],
        0.0,
        up[0],
        up[1],
        up[2],
        0.0,
        -back[0],
        -back[1],
        -back[2],
        0.0,
    ]
    .map(f32::to_bits)
}

/// A depth texture's format as a compute shader reads its depth.
fn depth_view_format(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    Some(match format {
        DXGI_FORMAT_R32G8X24_TYPELESS | DXGI_FORMAT_D32_FLOAT_S8X24_UINT => {
            DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS
        }
        DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32_FLOAT => {
            DXGI_FORMAT_R32_FLOAT
        }
        DXGI_FORMAT_R24G8_TYPELESS | DXGI_FORMAT_D24_UNORM_S8_UINT => {
            DXGI_FORMAT_R24_UNORM_X8_TYPELESS
        }
        DXGI_FORMAT_R16_TYPELESS | DXGI_FORMAT_D16_UNORM | DXGI_FORMAT_R16_UNORM => {
            DXGI_FORMAT_R16_UNORM
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The decode shader (the hit distance fill included) compiles as the
    /// pass makes it.
    #[test]
    fn the_decode_shader_compiles() {
        if let Err(e) = crate::hlsl::fxc(
            &source(),
            windows::core::s!("tempo_rr_decode"),
            windows::core::s!("cs_5_1"),
        ) {
            panic!("{e}");
        }
    }

    /// The shader's normal decode, in Rust.
    fn oct24(t: [f32; 4]) -> [f32; 3] {
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        let (b0, b1, b2) = (byte(t[1]), byte(t[2]), byte(t[3]));
        let u = b0 | ((b1 & 15) << 8);
        let v = (b1 >> 4) | (b2 << 4);
        let (mut x, mut y) = (
            u as f32 * (2.0 / 4095.0) - 1.0,
            v as f32 * (2.0 / 4095.0) - 1.0,
        );
        let z = 1.0 - x.abs() - y.abs();
        let f = (-z).clamp(0.0, 1.0);
        x += if x >= 0.0 { -f } else { f };
        y += if y >= 0.0 { -f } else { f };
        let l = (x * x + y * y + z * z).sqrt();
        [x / l, y / l, z / l]
    }

    /// The shader's specular decode of one channel.
    fn specular(t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let a = 1.0 - t * t;
        1.0 - a * a
    }

    /// The title's encoding of a unit normal: octahedral, 12 bits an axis
    /// (`2047.5 * o + 2047.5`, truncated), as UNORM green, blue, alpha.
    fn title_oct24(n: [f32; 3]) -> [f32; 4] {
        let l1 = n[0].abs() + n[1].abs() + n[2].abs();
        let (x, y, z) = (n[0] / l1, n[1] / l1, n[2] / l1);
        let sign = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
        let (ox, oy) = if z >= 0.0 {
            (x, y)
        } else {
            ((1.0 - y.abs()) * sign(x), (1.0 - x.abs()) * sign(y))
        };
        let bits = (2047.5 * ox + 2047.5) as u32 | ((2047.5 * oy + 2047.5) as u32) << 12;
        let byte = |shift: u32| ((bits >> shift) & 255) as f32 / 255.0;
        [0.0, byte(0), byte(8), byte(16)]
    }

    #[test]
    fn the_title_normals_come_back() {
        let n = 4000;
        let mut worst = 0.0f32;
        for i in 0..n {
            let z = 1.0 - 2.0 * (i as f32 + 0.5) / n as f32;
            let r = (1.0 - z * z).sqrt();
            let phi = i as f32 * 2.399_963;
            let d = [r * phi.cos(), r * phi.sin(), z];
            let back = oct24(title_oct24(d));
            let dot = (d[0] * back[0] + d[1] * back[1] + d[2] * back[2]).clamp(-1.0, 1.0);
            worst = worst.max(dot.acos());
        }
        // 12 bits an axis, truncated: within a fifth of a degree.
        assert!(worst < 0.003, "worst {worst} rad");
        assert!(oct24(title_oct24([0.0, 0.0, 1.0]))[2] > 0.9999);
        assert!(oct24(title_oct24([0.0, 0.0, -1.0]))[2] < -0.9999);
        // A cleared target decodes to a unit normal (straight down).
        assert!(oct24([0.0; 4])[2] < -0.9999);
    }

    #[test]
    fn specular_albedo_comes_back() {
        for i in 0..=100 {
            let f0 = i as f32 / 100.0;
            let stored = (1.0 - (1.0 - f0).sqrt()).sqrt();
            assert!((specular(stored) - f0).abs() < 1e-5, "{f0}");
        }
    }

    /// The fit's coefficients, as the shader has them: rows of `m1`, `m2`,
    /// `m3`, `m4`.
    const M1: [f32; 4] = [0.99044, -1.28514, 1.29678, -0.755907];
    const M2: [f32; 9] = [
        1.0, 2.92338, 59.4188, 20.3225, -27.0302, 222.592, 121.563, 626.13, 316.627,
    ];
    const M3: [f32; 4] = [0.0365463, 3.32707, 9.0632, -9.04756];
    const M4: [f32; 9] = [
        1.0, 3.59685, -1.36772, 9.04401, -16.3174, 9.22949, 5.56589, 19.7886, -20.2123,
    ];

    /// The shader's environment BRDF of one channel, in Rust.
    fn environment_brdf(f0: f32, alpha: f32, n_dot_v: f32) -> f32 {
        let nov = n_dot_v.abs();
        let x = [1.0, nov, nov * nov, nov * nov * nov];
        let y = [1.0, alpha, alpha * alpha, alpha * alpha * alpha];
        // `floatNxN(...)` lists rows; `mul(m, v)` is m times the column v.
        let two = |m: [f32; 4], v: [f32; 2], w: [f32; 2]| {
            (m[0] * v[0] + m[1] * v[1]) * w[0] + (m[2] * v[0] + m[3] * v[1]) * w[1]
        };
        let three = |m: [f32; 9], v: [f32; 3], w: [f32; 3]| {
            (0..3)
                .map(|r| (m[3 * r] * v[0] + m[3 * r + 1] * v[1] + m[3 * r + 2] * v[2]) * w[r])
                .sum::<f32>()
        };
        let bias =
            two(M1, [x[0], x[1]], [y[0], y[1]]) / three(M2, [x[0], x[1], x[3]], [y[0], y[1], y[3]]);
        let scale =
            two(M3, [x[0], x[1]], [y[0], y[1]]) / three(M4, [x[0], x[2], x[3]], [y[0], y[1], y[3]]);
        let bias = bias * (f0 * 50.0).clamp(0.0, 1.0);
        f0 * scale.max(0.0) + bias.max(0.0)
    }

    /// The fit behaves as reflectance does: about F0 seen face on, nearly
    /// all at a grazing angle on a smooth surface, less there on a rough
    /// one, none without specular reflectance.
    #[test]
    fn the_specular_albedo_follows_the_view() {
        for f0 in [0.02f32, 0.04, 0.5, 1.0] {
            let face_on = environment_brdf(f0, 0.0, 1.0);
            assert!((face_on - f0).abs() < 0.05 * f0, "{f0}: face on {face_on}");
            let grazing = environment_brdf(f0, 0.0, 0.0);
            assert!(grazing > 0.95 && grazing < 1.05, "{f0}: grazing {grazing}");
            let rough = environment_brdf(f0, 0.8, 0.0);
            assert!(rough < grazing, "{f0}: rough {rough}");
            // The sign of N·V does not matter.
            assert_eq!(
                environment_brdf(f0, 0.3, 0.6),
                environment_brdf(f0, 0.3, -0.6)
            );
        }
        assert_eq!(environment_brdf(0.0, 0.0, 0.0), 0.0);
        assert_eq!(environment_brdf(0.0, 0.5, 1.0), 0.0);
        // The shader has the same coefficients, in the same order.
        let s = source();
        for m in [&M1[..], &M2[..], &M3[..], &M4[..]] {
            let listed = m
                .iter()
                .map(|v| format!("{v:?}"))
                .collect::<Vec<_>>()
                .join(", ");
            assert!(s.contains(&listed), "{listed}");
        }
    }

    /// The camera's words: a camera at the origin looking down the world's
    /// negative z, and one turned to look down x.
    #[test]
    fn the_camera_words_give_its_axes_and_scale() {
        let mut to_clip = [[0.0; 4]; 4];
        to_clip[0][0] = 1.25;
        to_clip[1][1] = 2.5;
        let floats = |w: [u32; 15]| w.map(f32::from_bits);
        let identity = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        assert_eq!(
            floats(camera_words(&[identity, to_clip])),
            [
                1.25, 2.5, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -0.0, -0.0, -1.0, 0.0
            ]
        );
        // Right is the world's -z, up its y, back its x: it looks down -x.
        // World to view has those axes as columns, the position's dots below.
        let turned = [
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [5.0, -6.0, 7.0, 1.0],
        ];
        let w = floats(camera_words(&[turned, to_clip]));
        assert_eq!(&w[3..6], &[0.0, 0.0, -1.0]);
        assert_eq!(&w[7..10], &[0.0, 1.0, 0.0]);
        assert_eq!(&w[11..14], &[-1.0, -0.0, -0.0]);
    }

    #[test]
    fn the_shader_matches_and_views_decode_srgb_albedo_only() {
        let s = source();
        assert!(s.contains(&format!("#define RR_ROOT \"{ROOT}\"")));
        // The constants: five words, the camera's fifteen.
        assert!(ROOT.contains(&format!("num32BitConstants={}", 5 + 15)));
        // The build gave dxc the same root signature as a macro.
        assert_eq!(
            crate::hlsl::macros!("RR_DECODE"),
            format!("RR_ROOT=\"{ROOT}\"")
        );
        assert!(
            s.contains("2.0 / 4095.0")
                && s.contains("(b.y & 15u) << 8")
                && s.contains("(b.z << 4)")
        );
        assert!(s.contains(&format!("[numthreads({GROUP}, {GROUP}, 1)]")));
        assert_eq!(
            view_format(DXGI_FORMAT_R8G8B8A8_TYPELESS, true),
            DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
        );
        assert_eq!(
            view_format(DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, false),
            DXGI_FORMAT_R8G8B8A8_UNORM
        );
        assert_eq!(
            view_format(DXGI_FORMAT_R8G8B8A8_TYPELESS, false),
            DXGI_FORMAT_R8G8B8A8_UNORM
        );
        assert_eq!(
            view_format(DXGI_FORMAT_R8G8B8A8_UNORM, true),
            DXGI_FORMAT_R8G8B8A8_UNORM
        );
    }
}
