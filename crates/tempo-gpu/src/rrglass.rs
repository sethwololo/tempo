//! The glass's own guides for DLSS Ray Reconstruction. Where a pane stands
//! in front of the scene, the G-buffer the guides are decoded from holds
//! what lies behind it, and ray reconstruction would be handed that
//! surface's normal, roughness, specular albedo and hit distance for a
//! reflection that lies on the glass.
//!
//! The title keeps the panes' surface in a layer of its own and the hit
//! distance of the rays they reflect at half size; both are bound when the
//! temporal resolve of the glass reflections runs (`34992f2b65a789a5` below
//! the highest tier, `1069ceb574bc92ca` at it): the layer 936 dwords into
//! the first root table (R32G32_UINT at the render's size: the 24-bit
//! octahedral normal with a 5-bit roughness above it, then the pane's depth
//! as a float; nothing where there is no pane), the distance 16 dwords into
//! the second (R16G16_FLOAT, metres in red: 0 nothing, -1 a texel not
//! traced, 10000 a ray that met nothing). The resolve runs after the
//! upscaler in the frame it resolves, so at its dispatch [`capture`] keeps
//! the layer's host texture, which the decode reads in the next frame's
//! evaluation (holding that frame's panes by then), and copies the distance,
//! which then matches the reflections the colour carries. The facts are in
//! `docs/notes/rt-reflection-denoiser.md`.
//!
//! Ported from larp-more-better v0.8.1
//! (`crates/larp-gpu/src/rrraw/guides/glass.rs` and `surfaces.rs`,
//! GPL-3.0-or-later), which reads the same views at the full-rate resolve.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::HostList;
use crate::resource::HostTexture;
use crate::rrhit::{Snapshots, Taken};

/// The resolves whose dispatch the views are taken at.
pub(crate) const RESOLVES: [&str; 2] = ["34992f2b65a789a5", "1069ceb574bc92ca"];
/// The layer: the first root table, 936 dwords in.
pub(crate) const LAYER: (usize, u64) = (0, 936);
/// The distance: the second root table, 16 dwords in.
pub(crate) const DISTANCE: (usize, u64) = (1, 16);
/// The layer is read in the evaluation after the resolve that kept it, or
/// not at all (the resolve stopped: a menu, a load, no glass tier).
const LAYER_FRAMES: u64 = 2;

static KEPT: Mutex<Option<(Arc<HostTexture>, u64)>> = Mutex::new(None);
static DISTANCES: Snapshots = Snapshots::new(DXGI_FORMAT_R16G16_FLOAT);

/// `TEMPO_RR_GLASS_GUIDES=1` gives ray reconstruction the panes' own guides:
/// an experiment's switch.
pub(crate) fn wanted() -> bool {
    static ON: tempo_switch::Flag = tempo_switch::Flag::off("TEMPO_RR_GLASS_GUIDES");
    ON.get()
}

/// `TEMPO_RR_GLASS_ALBEDO=0` leaves the albedo under a pane as it is (by
/// default it is darkened by the light the pane reflects).
pub(crate) fn darkened() -> bool {
    static ON: tempo_switch::Flag = tempo_switch::Flag::on("TEMPO_RR_GLASS_ALBEDO");
    ON.get()
}

fn said(what: &'static str, why: &str) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::info!("DLSS Ray Reconstruction: no glass guides ({what}: {why})");
    }
}

/// At the dispatch of a glass resolve on `list`: its layer (`layer`, a
/// title texture) kept and its distance (`distance`) copied.
pub(crate) fn capture(list: &HostList, layer: usize, distance: usize) {
    if !wanted() || !crate::dlss::rr_active() || layer == 0 {
        return;
    }
    let this = layer as crate::object::This;
    if crate::resource::alias_of(this).is_some() {
        return said("the layer", "an alias");
    }
    let (Some(texture), Some(copy)) = (
        crate::resource::host_resource(this),
        crate::resource::host_copy(this),
    ) else {
        return;
    };
    // SAFETY: a live texture's description.
    let desc = unsafe { texture.GetDesc() };
    if !matches!(
        desc.Format,
        DXGI_FORMAT_R32G32_UINT | DXGI_FORMAT_R32G32_TYPELESS
    ) || desc.SampleDesc.Count != 1
    {
        return said("the layer", &format!("format {}", desc.Format.0));
    }
    match DISTANCES.take(list, distance, |size| size) {
        Taken::Copied(_) => {}
        Taken::Unlike(desc) => return said("the distance", &format!("format {}", desc.Format.0)),
        Taken::Not => return,
    }
    *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = Some((copy, crate::frame::current()));
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::info!(
            size = format_args!("{}x{}", desc.Width, desc.Height),
            "DLSS Ray Reconstruction: the panes' guides are taken at the glass reflections' resolve \
             (TEMPO_RR_GLASS_GUIDES)"
        );
    }
}

/// The layer kept at the last resolve and the newest copy of the distance,
/// if both are fresh.
pub(crate) fn newest() -> Option<(Arc<HostTexture>, ID3D12Resource)> {
    if !wanted() {
        return None;
    }
    let (layer, at) = KEPT.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
    if crate::frame::current().saturating_sub(at) > LAYER_FRAMES {
        return None;
    }
    Some((layer, DISTANCES.newest()?))
}
