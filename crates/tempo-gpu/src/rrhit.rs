//! The reflections' hit distance for DLSS Ray Reconstruction
//! (`DLSSD.SpecularHitDistance`): how far each reflected ray went, which
//! lets the denoiser move a reflection with its own depth instead of the
//! surface's (less smear) and keep mirror-like ones sharp.
//!
//! The title keeps it for a moment only: when the temporal resolve of its
//! opaque reflections (`CS_TemporalResolve2_Opaque_FrameStatistics`,
//! `71883e40620a567a`) runs, the view 16 dwords into its second root table
//! is an RGBA16F texture whose top-left quarter (half the size each way)
//! holds the signed world-space hit distance in red, written by
//! `CS_SpatialFilter(_Std)` and used for something else later in the frame.
//! [`snapshot`] copies that quarter, at the resolve's dispatch, into one of
//! a ring of textures of ours ([`Snapshots`]); the guide decode
//! (`crate::rrdecode`) fills the full-size guide from the newest. Where the
//! title runs another resolve (ray-traced reflections below their highest
//! tier) there is none, and no guide is handed over. The facts are in
//! `docs/notes/rt-reflection-denoiser.md`.
//!
//! Ported from larp-frontier (`crates/larp-gpu/src/rrhit.rs`,
//! GPL-3.0-or-later), which ported it from rickestrickster/larp
//! v1.3.0-rr-release (GPL-3.0-or-later, `crates/larp-gpu/src/dlssrr.rs`
//! `snapshot_hit_distance`), its camera and specular motion vector parts
//! left out.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::HostList;

/// The program whose dispatch the snapshot is taken at.
pub(crate) const RESOLVE: &str = "71883e40620a567a";
/// Its view: the second root table, 16 dwords in.
pub(crate) const VIEW: (usize, u64) = (1, 16);
/// Snapshots in turn, none written while an earlier frame's decode may read
/// it.
const RING: usize = 4;
/// The snapshots' state between their copies: read by a compute shader.
const REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATES(
    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0,
);

struct Ring {
    size: [u32; 2],
    textures: Vec<ID3D12Resource>,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Ring {}

/// Copies of a title texture of one format, in turn, taken at a dispatch
/// and read by the guide decode later in the frame.
pub(crate) struct Snapshots {
    format: DXGI_FORMAT,
    rings: Mutex<Option<Ring>>,
    next: AtomicUsize,
    /// The newest snapshot (ring index + 1; 0 none yet).
    newest: AtomicUsize,
    /// The frame it was taken in.
    newest_frame: AtomicU64,
}

/// What [`Snapshots::take`] made of a texture.
pub(crate) enum Taken {
    /// Copied: the snapshot's size.
    Copied([u32; 2]),
    /// Not the texture looked for: its description.
    Unlike(D3D12_RESOURCE_DESC),
    /// Not copied for another reason (no host copy or device, no memory).
    Not,
}

impl Snapshots {
    pub(crate) const fn new(format: DXGI_FORMAT) -> Self {
        Self {
            format,
            rings: Mutex::new(None),
            next: AtomicUsize::new(0),
            newest: AtomicUsize::new(0),
            newest_frame: AtomicU64::new(0),
        }
    }

    fn texture(&self, device: &ID3D12Device, size: [u32; 2]) -> Option<ID3D12Resource> {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: self.format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation into our own out value.
        unsafe {
            device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                REST,
                None,
                &mut made,
            )
        }
        .ok()?;
        let made = made?;
        crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
        Some(made)
    }

    /// At a dispatch on `list`: the title texture `source` (2D, of this
    /// format, one sample, at least 2x2), its top-left part of the size
    /// `part` gives for its own, copied into the next snapshot.
    pub(crate) fn take(
        &self,
        list: &HostList,
        source: usize,
        part: impl Fn([u32; 2]) -> [u32; 2],
    ) -> Taken {
        if source == 0 {
            return Taken::Not;
        }
        let Some(texture) = crate::resource::host_resource(source as crate::object::This) else {
            return Taken::Not;
        };
        let Some(copy) = crate::resource::host_copy(source as crate::object::This) else {
            return Taken::Not;
        };
        let Some(layout) = list.layout_now(&copy) else {
            return Taken::Not;
        };
        // SAFETY: a live texture's description.
        let desc = unsafe { texture.GetDesc() };
        if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
            || desc.Format != self.format
            || desc.DepthOrArraySize != 1
            || desc.SampleDesc.Count != 1
            || desc.Width < 2
            || desc.Height < 2
        {
            return Taken::Unlike(desc);
        }
        let size = part([desc.Width as u32, desc.Height]);
        let Some(host) = crate::host::host() else {
            return Taken::Not;
        };
        let snap = {
            let mut rings = self.rings.lock().unwrap_or_else(|e| e.into_inner());
            if rings.as_ref().is_none_or(|r| r.size != size) {
                let textures: Option<Vec<_>> = (0..RING)
                    .map(|_| self.texture(&host.device, size))
                    .collect();
                let Some(textures) = textures else {
                    return Taken::Not;
                };
                *rings = Some(Ring { size, textures });
                self.newest.store(0, Relaxed);
            }
            let i = self.next.fetch_add(1, Relaxed) % RING;
            (i, rings.as_ref().map(|r| r.textures[i].clone()))
        };
        let (i, Some(snap)) = snap else {
            return Taken::Not;
        };
        let [to, back] = crate::barriers::around(
            texture,
            crate::barriers::WHOLE,
            layout,
            crate::barriers::ACCESS_COPY_SOURCE,
        );
        let part = D3D12_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: size[0],
            bottom: size[1],
            back: 1,
        };
        // SAFETY: an open list; both textures live (held by the list below); the
        // source goes to copy source and back around the copy, ours from its
        // rest state to copy destination and back.
        unsafe {
            let dst = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&snap),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: 0,
                },
            };
            let src = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(texture),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: 0,
                },
            };
            list.list.ResourceBarrier(&[crate::host::transition(
                &snap,
                REST,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )]);
            crate::barriers::record_textures(&list.list, std::slice::from_ref(&to));
            list.list
                .CopyTextureRegion(&dst, 0, 0, 0, &src, Some(&part));
            crate::barriers::record_textures(&list.list, std::slice::from_ref(&back));
            list.list.ResourceBarrier(&[crate::host::transition(
                &snap,
                D3D12_RESOURCE_STATE_COPY_DEST,
                REST,
            )]);
        }
        list.keep(&snap);
        // The host copy outlives the title's release of its resource until the
        // list has run.
        list.hold(Box::new(copy));
        self.newest.store(i + 1, Relaxed);
        self.newest_frame.store(crate::frame::current(), Relaxed);
        Taken::Copied(size)
    }

    /// The newest snapshot, if one was taken in the last frames (the
    /// dispatch stops where the title traces no reflections: a menu, a
    /// load, another tier).
    pub(crate) fn newest(&self) -> Option<ID3D12Resource> {
        let i = self.newest.load(Relaxed);
        let age = crate::frame::current().saturating_sub(self.newest_frame.load(Relaxed));
        if i == 0 || age > crate::gbuffer::FRESH_FRAMES {
            return None;
        }
        self.rings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|r| r.textures.get(i - 1).cloned())
    }
}

static HIT: Snapshots = Snapshots::new(DXGI_FORMAT_R16G16B16A16_FLOAT);

/// `TEMPO_RR_HIT_DISTANCE=0` leaves the guide out (given by default while
/// ray reconstruction runs): an experiment's switch.
pub(crate) fn wanted() -> bool {
    static ON: tempo_switch::Flag = tempo_switch::Flag::on("TEMPO_RR_HIT_DISTANCE");
    ON.get()
}

/// At the resolve's dispatch on `list`: its hit-distance texture (`source`,
/// a title texture) copied, its top-left quarter, into the next snapshot.
pub(crate) fn snapshot(list: &HostList, source: usize) {
    if !wanted() || !crate::dlss::rr_active() {
        return;
    }
    match HIT.take(list, source, |[w, h]| [w / 2, h / 2]) {
        Taken::Copied(half) => {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::info!(
                    half = format_args!("{}x{}", half[0], half[1]),
                    "DLSS Ray Reconstruction: the reflections' hit distance is taken at their temporal resolve \
                     (TEMPO_RR_HIT_DISTANCE=0 leaves it out)"
                );
            }
        }
        Taken::Unlike(desc) => {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::info!(
                    format = desc.Format.0,
                    width = desc.Width,
                    height = desc.Height,
                    "DLSS Ray Reconstruction: the reflections' hit distance is not where it was looked for (no guide)"
                );
            }
        }
        Taken::Not => {}
    }
}

/// The newest snapshot of the hit distance ([`Snapshots::newest`]).
pub(crate) fn newest() -> Option<ID3D12Resource> {
    HIT.newest()
}
