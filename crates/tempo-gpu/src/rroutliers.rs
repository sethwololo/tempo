//! The reflections' lone bright points held to their neighbours', for DLSS
//! Ray Reconstruction. With the title's history of its opaque reflections
//! cut (`TEMPO_RR_RT_BLEND=0`: the frame's own rays, as Ray Reconstruction
//! is meant to be given them), a ray of one pixel that meets the sun or a
//! lamp leaves a point many times as bright as the pixels around it, and
//! Ray Reconstruction carries such points through as sparks
//! (`docs/notes/rt-reflection-denoiser.md`).
//!
//! Right after the temporal resolve of the opaque reflections has written
//! them, at either rate of rays ([`RESOLVES`]), the pass copies the texture
//! it wrote them to (a 32-bit RGB9E5 word per pixel) and brings each pixel
//! brighter than its neighbours allow down to them
//! (`hlsl/rr_outliers.hlsl`). It runs only while Ray Reconstruction
//! denoises, and only where `TEMPO_RR_RT_OUTLIERS` (an experiment's switch)
//! says how many deviations above its neighbours' mean a pixel may be.
//!
//! Written anew. The idea of a pass of the layer's over the resolve's
//! outputs, between the frame's own rays and Ray Reconstruction:
//! larp-more-better v0.8.1 (`crates/larp-gpu/src/rrraw.rs`, its weighting
//! by brightness in `rrraw/energy.rs`, GPL-3.0-or-later); the clamp to the
//! neighbourhood's mean and deviation is the usual guard against such
//! points in a denoiser.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use crate::barriers::{
    ACCESS_COPY_SOURCE, ACCESS_UNORDERED_ACCESS, WHOLE, around, record_textures,
};
use crate::host::{HostList, host, transition};
use crate::object::This;

/// The temporal resolves of the opaque reflections, and the view each writes
/// them through as RGB9E5 words (root table, dwords in): at full rate
/// (`rt_reflection_rays = full`) and at the title's own.
pub(crate) const RESOLVES: [(&str, (usize, u64)); 2] = [
    ("4031c6c05fa7ec48", (1, 136)),
    ("71883e40620a567a", (1, 144)),
];

const HLSL: &str = include_str!("hlsl/rr_outliers.hlsl");

/// The state our copy rests in: read by the pass.
const REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;

/// `TEMPO_RR_RT_OUTLIERS`: how many deviations above its neighbours' mean a
/// pixel may be; unset or not above 0, the pass does not run.
fn spread() -> Option<f32> {
    tempo_switch::number!("TEMPO_RR_RT_OUTLIERS", f32).filter(|k| k.is_finite() && *k > 0.0)
}

/// `TEMPO_RR_RT_OUTLIERS_TINT=1`: a pixel brought down is painted magenta.
fn tint() -> bool {
    static ON: tempo_switch::Flag = tempo_switch::Flag::off("TEMPO_RR_RT_OUTLIERS_TINT");
    ON.get()
}

/// The view the program with hash `hash` writes the reflections through, if
/// it is a resolve of [`RESOLVES`] and the pass is to run after it.
pub(crate) fn wanted(hash: &str) -> Option<(usize, u64)> {
    if !crate::dlss::rr_denoising() {
        return None;
    }
    let (_, view) = RESOLVES.iter().find(|(h, _)| *h == hash)?;
    spread().map(|_| *view)
}

struct Pass {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}

/// The title's texture the resolve wrote, and what the pass keeps for it.
struct Held {
    title: usize,
    host: ID3D12Resource,
    size: [u32; 2],
    /// Ours: the resolve's words, copied before the pass writes the title's.
    copy: ID3D12Resource,
    /// The pass's views: the title's texture written, our copy read.
    views: ID3D12DescriptorHeap,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Held {}

static PASS: Mutex<Option<Option<Pass>>> = Mutex::new(None);
static HELD: Mutex<Option<Held>> = Mutex::new(None);
static RUNS: AtomicU64 = AtomicU64::new(0);

fn said(what: &str) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::warn!("Ray Reconstruction: the reflections' points are not held ({what})");
    }
}

fn make_pass(device: &ID3D12Device) -> Option<Pass> {
    let code = match crate::hlsl::program!("rr_outliers", HLSL, "main", "cs_5_1") {
        Ok(code) => code,
        Err(e) => {
            said(&format!("the pass did not compile: {e}"));
            return None;
        }
    };
    // SAFETY: a compiled blob that carries its root signature; the description
    // borrows the root signature for the call.
    unsafe {
        let root: ID3D12RootSignature = device.CreateRootSignature(0, &code).ok()?;
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&root),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: code.as_ptr().cast(),
                BytecodeLength: code.len(),
            },
            ..Default::default()
        };
        let pipeline = device.CreateComputePipelineState(&desc).ok()?;
        Some(Pass { root, pipeline })
    }
}

/// Whether the pass can take a texture of `desc`: 2D, one level, one layer,
/// one sample, of 32-bit words, written through unordered access.
fn takes(desc: &D3D12_RESOURCE_DESC) -> bool {
    desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && matches!(desc.Format, DXGI_FORMAT_R32_UINT | DXGI_FORMAT_R32_TYPELESS)
        && desc.MipLevels == 1
        && desc.DepthOrArraySize == 1
        && desc.SampleDesc.Count == 1
        && desc
            .Flags
            .contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
}

fn make_held(device: &ID3D12Device, title: usize, host: &ID3D12Resource) -> Option<Held> {
    // SAFETY: a live texture's description.
    let desc = unsafe { host.GetDesc() };
    if !takes(&desc) {
        said(&format!(
            "the resolve's texture is format {}, {} levels, {} layers",
            desc.Format.0, desc.MipLevels, desc.DepthOrArraySize
        ));
        return None;
    }
    let mut like = desc;
    like.Flags = D3D12_RESOURCE_FLAG_NONE;
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let mut copy: Option<ID3D12Resource> = None;
    // SAFETY: a live device and a 2D texture's description; plain creation
    // into our own out values and heap.
    unsafe {
        device
            .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &like, REST, None, &mut copy)
            .ok()?;
        let copy = copy?;
        crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &copy);
        let views: ID3D12DescriptorHeap = device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: 2,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                ..Default::default()
            })
            .ok()?;
        let first = views.GetCPUDescriptorHandleForHeapStart();
        let write = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R32_UINT,
            ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_UAV::default(),
            },
        };
        device.CreateUnorderedAccessView(host, None::<&ID3D12Resource>, Some(&write), first);
        let read = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R32_UINT,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV {
                    MipLevels: 1,
                    ..Default::default()
                },
            },
        };
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        let second = D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: first.ptr + step as usize,
        };
        device.CreateShaderResourceView(&copy, Some(&read), second);
        Some(Held {
            title,
            host: host.clone(),
            size: [desc.Width as u32, desc.Height],
            copy,
            views,
        })
    }
}

/// Right after a dispatch of a resolve of [`RESOLVES`] on `list`, which
/// wrote the reflections to `title` (a title texture, the view [`wanted`]
/// gave): the pass over them. `true` where the list's compute state was
/// changed.
pub(crate) fn after_resolve(list: &HostList, title: usize) -> bool {
    let Some(spread) = spread() else {
        return false;
    };
    if title == 0 {
        said("the resolve's view is not an unordered-access view of a resource");
        return false;
    }
    let this = title as This;
    if crate::resource::alias_of(this).is_some() {
        said("the resolve's texture is an alias");
        return false;
    }
    let (Some(host_ctx), Some(copy)) = (host(), crate::resource::host_copy(this)) else {
        said("the resolve's texture has no host texture");
        return false;
    };
    let Some(layout) = list.layout_now(&copy) else {
        said("the resolve's texture is of several subresources");
        return false;
    };
    let mut pass = PASS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(pass) = pass.get_or_insert_with(|| make_pass(&host_ctx.device)) else {
        return false;
    };
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if !held
        .as_ref()
        .is_some_and(|h| h.title == title && h.host.as_raw() == copy.texture.as_raw())
    {
        *held = make_held(&host_ctx.device, title, &copy.texture);
    }
    let Some(h) = held.as_ref() else {
        return false;
    };
    let words = [h.size[0], h.size[1], spread.to_bits(), u32::from(tint())];
    let [to_source, from_source] = around(&h.host, WHOLE, layout, ACCESS_COPY_SOURCE);
    let [to_written, from_written] = around(&h.host, WHOLE, layout, ACCESS_UNORDERED_ACCESS);
    list.keep(&h.views);
    list.keep(&h.copy);
    list.keep(&h.host);
    // The host copy outlives the title's release of its texture until the
    // list has run.
    list.hold(Box::new(copy));
    // SAFETY: an open list; the two textures, our heap, root signature and
    // pipeline live and kept by the list; ours rests in `REST`, the title's
    // in `layout`.
    unsafe {
        // What the resolve wrote, into ours.
        list.list
            .ResourceBarrier(&[transition(&h.copy, REST, D3D12_RESOURCE_STATE_COPY_DEST)]);
        record_textures(&list.list, &[to_source]);
        list.list.CopyResource(&h.copy, &h.host);
        record_textures(&list.list, &[from_source]);
        list.list
            .ResourceBarrier(&[transition(&h.copy, D3D12_RESOURCE_STATE_COPY_DEST, REST)]);
        // The points brought down, over the title's.
        record_textures(&list.list, &[to_written]);
        list.list.SetDescriptorHeaps(&[Some(h.views.clone())]);
        list.list.SetComputeRootSignature(&pass.root);
        list.list
            .SetComputeRoot32BitConstants(0, words.len() as u32, words.as_ptr().cast(), 0);
        list.list
            .SetComputeRootDescriptorTable(1, h.views.GetGPUDescriptorHandleForHeapStart());
        list.list.SetPipelineState(&pass.pipeline);
        list.list
            .Dispatch(h.size[0].div_ceil(8), h.size[1].div_ceil(8), 1);
        record_textures(&list.list, &[from_written]);
    }
    if RUNS.fetch_add(1, Relaxed) == 0 {
        tracing::info!(
            size = format_args!("{}x{}", h.size[0], h.size[1]),
            spread,
            tint = tint(),
            "Ray Reconstruction: the reflections' lone bright points are held to their neighbours' \
             (TEMPO_RR_RT_OUTLIERS)"
        );
    }
    true
}
