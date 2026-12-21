//! A tone mapper of the layer's in place of the title's under an HDR10 output
//! (the `hdr_tonemap` row; the title's own picture by default).
//!
//! Ported from LarpCity (`crates/larp-gpu/src/renodx.rs`, GPL-3.0-or-later;
//! its pull request #4702, by Swaizhd). The curve and the colour maths of the
//! bake ([`BAKE_HLSL`]) are RenoDX's (`clshortfuse/renodx`: `daniele.hlsl`,
//! `reno_drt.hlsl`, `color/oklab.hlsl`):
//!
//! > MIT License
//! > Copyright (c) clshortfuse / RenoDX
//! > Permission is hereby granted, free of charge, to any person obtaining a copy
//! > of this software and associated documentation files (the "Software"), to deal
//! > in the Software without restriction, including without limitation the rights
//! > to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
//! > copies of the Software, and to permit persons to whom the Software is
//! > furnished to do so, subject to the following conditions:
//! > The above copyright notice and this permission notice shall be included in all
//! > copies or substantial portions of the Software.
//!
//! # What it changes
//!
//! Under HDR the title tone maps through a 3D table that a compute program
//! ([`BAKE`], `CS_BakeACESWithGamutCompressTonemapOnlyLUT_QuasiLogShaper`)
//! writes again every frame (`docs/notes/hdr.md`). Nothing of that program
//! is changed. Right after the title's dispatch of it, the table is copied
//! to a texture of ours and a compute shader of ours writes it again in
//! place, in the table's own coordinates and units (nits, in AP1): RenoDRT's
//! luminance (the Daniele curve) with the colour of the title's own table
//! above scene mid grey, the title's own table below it.
//! The table is data of the run: no shader of the title's is translated
//! differently and the shader cache is as it was.
//!
//! What the title does to the picture after the table stays the title's
//! (its pixel program [`BLIT`], `PS_BlitHDRACES`): its HDR brightness, a
//! gain, and black level (the `hdr_brightness` and `hdr_black_level` rows)
//! and its shoulder under the peak act on the layer's bake as on its own.
//! The title bakes its table up to the peak and then gives it that gain,
//! so its highlights end at the peak times the gain (0.45 of it at its
//! brightness 25); the layer's bake goes up to the peak over the gain, read
//! from the blit's constants ([`blit_constants`]), and its highlights end
//! at the peak.
//!
//! # Grading
//!
//! Nine dials ([`Dial`], the rows of the settings' HDR grading page) act
//! in the same bake, on the scene colour of each cell before it is tone
//! mapped: contrast, highlights, shadows, a black floor, saturation and
//! the highlights' saturation. A graded cell holds what the title's own
//! table holds for the graded colour, so they act under the title's tone
//! mapper too. Three more are RenoDRT's alone: how far the brightest
//! highlights lose their colour, whose hues highlights keep, and the scene
//! brightness that reaches the peak. Adapted from hdr-larp (sov87,
//! GPL-3.0-or-later; `src/build_renodx_shader.py`, `rdx_apply_user_grading`,
//! `rdx_apply_oklab_saturation` and the blowout of `rdx_finish_tonemap`),
//! whose controls they are; there they are constants of replaced programs
//! of the title's, which stay out.
//!
//! Unlike the origin:
//!
//! - The curve's mid grey is the title's own, read from its table each
//!   frame (the origin put it at a tenth of the paper white, which made
//!   the picture darker than the title's: measured in the note), and below
//!   it the table stays the title's (the curve's contrast halves the
//!   shadows of a night scene), so the row changes how highlights are
//!   rolled off and how far they go, not how bright the picture is.
//! - The peak is the title's own (`hdr_peak`, as the settings block holds
//!   it: [`ask_peak`]), else the display's, over the blit's gain (the
//!   origin's bake ended at the peak before that gain).
//! - Nothing is written at the title's blit: the title bakes every frame,
//!   so the table follows the row at the next frame by itself (the origin
//!   kept the title's object from one bake and wrote to it at a later
//!   draw).
//! - The table's layout is the one the list's barriers left it in (the
//!   origin took it for the title's layout, which the host holds as
//!   another).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use crate::barriers::{
    ACCESS_COPY_SOURCE, ACCESS_UNORDERED_ACCESS, WHOLE, around, record_textures,
};
use crate::host::{HostList, host, transition};
use crate::object::This;

/// The title's compute program that bakes the HDR tone-map table, by the hash
/// the layer logs (`CS_BakeACESWithGamutCompressTonemapOnlyLUT_QuasiLogShaper`).
pub(crate) const BAKE: &str = "9cf35ba02ea589f6";
/// The title's pixel program that puts the tone-mapped scene on the HDR
/// output (`PS_BlitHDRACES`): its constants hold the gain it gives.
pub(crate) const BLIT: &str = "76cf21306691cd0c";

/// The `hdr_tonemap` row: 0 the title's own, 1 RenoDRT.
static MODE: AtomicU32 = AtomicU32::new(0);
/// The title's peak in nits as its settings block holds it, as an `f32`'s
/// bits; 0 for none told.
static PEAK: AtomicU32 = AtomicU32::new(0);
/// The gain the title's blit last gave the picture after the table, as an
/// `f32`'s bits; 0 for none seen (taken as 1).
static GAIN: AtomicU32 = AtomicU32::new(0);
/// The layer's bakes so far.
static BAKES: AtomicU64 = AtomicU64::new(0);

/// A dial of the grading (the settings' HDR grading page): what it does is
/// in [`BAKE_HLSL`]'s `grade` and `main`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dial {
    /// The scene's contrast around mid grey: 0 to 2, 1 none.
    Contrast,
    /// The exponent of the scene's brightness above mid grey: 0 to 2, 1 none.
    Highlights,
    /// Below mid grey: over 1 lifts the shadows, under it deepens them; 0 to 2.
    Shadows,
    /// The scene's saturation: 0 (grey) to 2, 1 none.
    Saturation,
    /// The saturation of what is brighter than mid grey, more the brighter: 0 to 2, 1 none.
    HighlightSaturation,
    /// RenoDRT: how far the brightest highlights lose their colour: 0 (not at all) to 1.
    Blowout,
    /// RenoDRT: the hue of a highlight, from the title's own table's (0) to the scene's (1).
    HueCorrection,
    /// The scene's darkest tones pulled toward black: 0 (not at all) to 1.
    Flare,
    /// RenoDRT: the scene brightness that reaches the peak, in multiples of scene white (mid
    /// grey 0.18): 4 to 256; 0 the curve's own.
    WhiteClip,
}

impl Dial {
    const ALL: [Dial; 9] = [
        Dial::Contrast,
        Dial::Highlights,
        Dial::Shadows,
        Dial::Saturation,
        Dial::HighlightSaturation,
        Dial::Blowout,
        Dial::HueCorrection,
        Dial::Flare,
        Dial::WhiteClip,
    ];

    /// The value that changes nothing, and the range a value is held to.
    const fn range(self) -> (f32, [f32; 2]) {
        match self {
            Dial::Contrast
            | Dial::Highlights
            | Dial::Shadows
            | Dial::Saturation
            | Dial::HighlightSaturation => (1.0, [0.0, 2.0]),
            Dial::Blowout | Dial::HueCorrection | Dial::Flare => (0.0, [0.0, 1.0]),
            Dial::WhiteClip => (0.0, [0.0, 256.0]),
        }
    }

    /// RenoDRT's alone: nothing under the title's own tone mapper.
    const fn of_the_curve(self) -> bool {
        matches!(self, Dial::Blowout | Dial::HueCorrection | Dial::WhiteClip)
    }
}

/// The dials' values, as `f32` bits, in [`Dial::ALL`]'s order.
static DIALS: [AtomicU32; 9] = [
    AtomicU32::new(1.0f32.to_bits()),
    AtomicU32::new(1.0f32.to_bits()),
    AtomicU32::new(1.0f32.to_bits()),
    AtomicU32::new(1.0f32.to_bits()),
    AtomicU32::new(1.0f32.to_bits()),
    AtomicU32::new(0.0f32.to_bits()),
    AtomicU32::new(0.0f32.to_bits()),
    AtomicU32::new(0.0f32.to_bits()),
    AtomicU32::new(0.0f32.to_bits()),
];

/// The `hdr_tonemap` row: `Some(1)` RenoDRT, anything else the title's own.
/// From any thread; the table follows at the title's next bake of it.
pub fn ask_mode(mode: Option<u32>) {
    MODE.store(u32::from(mode == Some(1)), Relaxed);
}

/// A row of the grading: `None` (or no number) for the value that changes
/// nothing. From any thread; the table follows at the title's next bake.
pub fn ask_dial(dial: Dial, value: Option<f32>) {
    let (neutral, [least, most]) = dial.range();
    let value = match value {
        Some(v) if v.is_finite() => v.clamp(least, most),
        _ => neutral,
    };
    DIALS[dial as usize].store(value.to_bits(), Relaxed);
}

/// The dials' values, in [`Dial::ALL`]'s order.
fn dials() -> [f32; 9] {
    std::array::from_fn(|i| f32::from_bits(DIALS[i].load(Relaxed)))
}

/// Whether a dial that acts under the tone mapper asked for changes
/// something.
fn graded(curve: bool, dials: &[f32; 9]) -> bool {
    Dial::ALL
        .iter()
        .any(|d| (curve || !d.of_the_curve()) && dials[*d as usize] != d.range().0)
}

/// The peak the title's settings hold now, in nits (`hdr_peak`, the title's
/// own value where the row is at default); `None` where it is not known.
pub fn ask_peak(nits: Option<f32>) {
    let bits = match nits {
        Some(v) if v.is_finite() && v > 0.0 => v.clamp(PEAKS[0], PEAKS[1]).to_bits(),
        _ => 0,
    };
    PEAK.store(bits, Relaxed);
}

/// The layer's tone mapper is asked for.
pub(crate) fn active() -> bool {
    MODE.load(Relaxed) != 0
}

/// The layer has something to bake: its tone mapper, or a dial of the
/// grading.
pub(crate) fn wanted() -> bool {
    active() || graded(false, &dials())
}

/// The least and the most a peak is taken as, in nits.
const PEAKS: [f32; 2] = [200.0, 10_000.0];

/// The peak the bake aims at: the title's ([`ask_peak`]), else the display's
/// ([`crate::hdr::display_info`]), else 1000 nits.
fn peak_nits() -> f32 {
    match PEAK.load(Relaxed) {
        0 => crate::hdr::display_info().map_or(1000.0, |i| i[1]),
        bits => f32::from_bits(bits),
    }
    .clamp(PEAKS[0], PEAKS[1])
}

/// The least and the most the blit's gain is taken as (the title's
/// brightness 0 gives about 0.2, 100 about 5).
const GAINS: [f32; 2] = [0.05, 20.0];

/// At a draw of [`BLIT`], three of its constants (`docs/notes/hdr.md`): the
/// peak its shoulder ends at, in nits, and the two factors it gives each
/// channel before it. Where they are what the note found there (a peak
/// that is one, the title's own where that is known), their product is the
/// gain the next bake makes up for; whether they were.
pub(crate) fn blit_constants(peak: f32, first: f32, second: f32) -> bool {
    let gain = first * second;
    let known = f32::from_bits(PEAK.load(Relaxed));
    let plausible = peak.is_finite()
        && (PEAKS[0]..=PEAKS[1]).contains(&peak)
        && (PEAK.load(Relaxed) == 0 || (peak - known).abs() <= 1.0)
        && gain.is_finite()
        && (GAINS[0]..=GAINS[1]).contains(&gain);
    if plausible {
        GAIN.store(gain.to_bits(), Relaxed);
    }
    plausible
}

/// The gain the title's blit gives after the table: 1 where none was seen.
fn gain() -> f32 {
    match GAIN.load(Relaxed) {
        0 => 1.0,
        bits => f32::from_bits(bits),
    }
}

/// For the settings menu: how the tone mapper stands; empty for the title's
/// own.
pub fn status() -> String {
    if !wanted() {
        return String::new();
    }
    if !crate::hdr::hdr_active() {
        return "Only on an HDR10 output.".to_owned();
    }
    if BAKES.load(Relaxed) == 0 {
        return "Waits for the title's HDR picture.".to_owned();
    }
    let graded = if graded(active(), &dials()) {
        ", graded"
    } else {
        ""
    };
    if active() {
        format!("RenoDRT{graded}, highlights up to {:.0} nits.", peak_nits())
    } else {
        format!("The game's{graded}.")
    }
}

/// The bake: for each cell of the table, the scene colour its coordinates
/// stand for (the title's quasi-log shaper, linear BT.709) tone mapped and
/// written as AP1 in nits, as the title's own bake writes it.
const BAKE_HLSL: &str = include_str!("hlsl/tonemap_bake.hlsl");

/// The title's table and what the layer keeps for it.
struct Lut {
    /// The title's object, and its host texture (held: the pointer is no
    /// other texture's while this is here).
    title: usize,
    host: ID3D12Resource,
    desc: D3D12_RESOURCE_DESC,
    /// The title's own table, as it last baked it.
    own: ID3D12Resource,
    /// The bake's views: the table written, the title's own read.
    views: ID3D12DescriptorHeap,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Lut {}

struct Pass {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}

static LUT: Mutex<Option<Lut>> = Mutex::new(None);
/// The bake's pipeline: `None` not made yet, `Some(None)` given up.
static PASS: Mutex<Option<Option<Pass>>> = Mutex::new(None);

/// The state the title's table copy rests in.
const REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATES(
    D3D12_RESOURCE_STATE_COPY_SOURCE.0 | D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0,
);

/// Whether this is the first time `said` is asked: what follows is said once.
fn once(said: &AtomicBool) -> bool {
    !said.swap(true, Relaxed)
}

fn make_pass(device: &ID3D12Device) -> Option<Pass> {
    let code = match crate::hlsl::program!("tonemap_bake", BAKE_HLSL, "main", "cs_5_1") {
        Ok(code) => code,
        Err(e) => {
            tracing::warn!(error = %e, "tone mapper: its bake did not compile; the title's own stays");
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

/// A texture like the title's table, to keep the title's own bake in.
fn make_own(device: &ID3D12Device, desc: &D3D12_RESOURCE_DESC) -> Option<ID3D12Resource> {
    let mut like = *desc;
    like.Flags &=
        !(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS | D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
    let mut made = None;
    // SAFETY: a live device and a 3D texture's description.
    unsafe {
        device
            .CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_DEFAULT,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                &like,
                REST,
                None,
                &mut made,
            )
            .ok()?;
    }
    made
}

/// The bake's table of views: slot 0 the title's table for unordered access,
/// slot 1 the title's own bake to read.
fn make_views(
    device: &ID3D12Device,
    table: &ID3D12Resource,
    own: &ID3D12Resource,
    desc: &D3D12_RESOURCE_DESC,
) -> Option<ID3D12DescriptorHeap> {
    // SAFETY: a live device; a 3D texture with unordered access and one of
    // its format.
    unsafe {
        let heap: ID3D12DescriptorHeap = device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: 2,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                ..Default::default()
            })
            .ok()?;
        let first = heap.GetCPUDescriptorHandleForHeapStart();
        device.CreateUnorderedAccessView(table, None::<&ID3D12Resource>, None, first);
        let read = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: desc.Format,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE3D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture3D: D3D12_TEX3D_SRV {
                    MostDetailedMip: 0,
                    MipLevels: 1,
                    ..Default::default()
                },
            },
        };
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        let second = D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: first.ptr + step as usize,
        };
        device.CreateShaderResourceView(own, Some(&read), second);
        Some(heap)
    }
}

/// The bake's constants for a table of `desc`, as [`BAKE_HLSL`] lays them
/// out: its size, the most it is to hold, whether RenoDRT writes it, and
/// the dials.
fn constants(desc: &D3D12_RESOURCE_DESC, peak: f32, curve: bool, dials: &[f32; 9]) -> [u32; 16] {
    let dial = |d: Dial| {
        if d.of_the_curve() && !curve {
            d.range().0.to_bits()
        } else {
            dials[d as usize].to_bits()
        }
    };
    [
        desc.Width as u32,
        desc.Height,
        u32::from(desc.DepthOrArraySize),
        peak.to_bits(),
        u32::from(curve),
        dial(Dial::Contrast),
        dial(Dial::Highlights),
        dial(Dial::Shadows),
        dial(Dial::Saturation),
        dial(Dial::HighlightSaturation),
        dial(Dial::Blowout),
        dial(Dial::HueCorrection),
        dial(Dial::Flare),
        dial(Dial::WhiteClip),
        u32::from(graded(curve, dials)),
        0,
    ]
}

/// Whether the layer's bake can write a table of `desc`: a 3D texture of
/// one level, of 16-bit floats (nits as they are), that takes unordered
/// access.
fn bakeable(desc: &D3D12_RESOURCE_DESC) -> bool {
    desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D
        && desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT
        && desc.Width >= 2
        && desc.Height >= 2
        && desc.DepthOrArraySize >= 2
        && desc.MipLevels == 1
        && desc
            .Flags
            .contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
}

/// Whether title texture `title` is a 3D one with a host copy: the table,
/// among the textures the title's bake names.
pub(crate) fn is_table(title: usize) -> bool {
    crate::resource::host_resource(title as This).is_some_and(|t| {
        // SAFETY: a live texture's description.
        unsafe { t.GetDesc() }.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D
    })
}

/// What the layer keeps for the title's table `title` (host texture
/// `table`), made where `held` is another's or none's.
fn keep<'a>(held: &'a mut Option<Lut>, title: usize, table: &ID3D12Resource) -> Option<&'a Lut> {
    if !held
        .as_ref()
        .is_some_and(|l| l.title == title && l.host.as_raw() == table.as_raw())
    {
        // SAFETY: a live texture's description.
        let desc = unsafe { table.GetDesc() };
        if !bakeable(&desc) {
            static SAID: AtomicBool = AtomicBool::new(false);
            if once(&SAID) {
                tracing::warn!(
                    dimension = desc.Dimension.0,
                    format = desc.Format.0,
                    levels = desc.MipLevels,
                    "tone mapper: the title's HDR table is not what the bake writes; the title's own stays"
                );
            }
            return None;
        }
        let device = &host()?.device;
        let own = make_own(device, &desc)?;
        let views = make_views(device, table, &own, &desc)?;
        tracing::info!(
            size = ?[desc.Width, u64::from(desc.Height), u64::from(desc.DepthOrArraySize)],
            "tone mapper: the title's HDR table found"
        );
        *held = Some(Lut {
            title,
            host: table.clone(),
            desc,
            own,
            views,
        });
    }
    held.as_ref()
}

/// Right after the title's dispatch of [`BAKE`] on `list`, which wrote the
/// table `title` (a title texture): where the layer's tone mapper or a
/// dial of the grading is asked for on an HDR output, the title's bake is
/// copied to a texture of ours and the layer's is written over the table.
/// `true` where the list's compute state was changed.
pub(crate) fn after_bake(list: &HostList, title: usize) -> bool {
    let (curve, dials) = (active(), dials());
    if !(curve || graded(false, &dials)) || !crate::hdr::hdr_active() {
        return false;
    }
    let (Some(host_ctx), Some(copy)) = (host(), crate::resource::host_copy(title as This)) else {
        return false;
    };
    // The layout the title's barriers left the table in at this point of
    // the list.
    let Some(layout) = list.layout_now(&copy) else {
        static SAID: AtomicBool = AtomicBool::new(false);
        if once(&SAID) {
            tracing::warn!(
                shape = ?copy.shape(),
                "tone mapper: the title's HDR table is of several subresources; the title's own stays"
            );
        }
        return false;
    };
    let mut pass = PASS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(pass) = pass.get_or_insert_with(|| make_pass(&host_ctx.device)) else {
        return false;
    };
    let mut held = LUT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(lut) = keep(&mut held, title, &copy.texture) else {
        return false;
    };
    // What the blit's gain takes from the table's top is put there first.
    let peak = peak_nits() / gain();
    let words = constants(&lut.desc, peak, curve, &dials);
    let groups = [
        (lut.desc.Width as u32).div_ceil(8),
        lut.desc.Height.div_ceil(8),
        u32::from(lut.desc.DepthOrArraySize).div_ceil(4),
    ];
    let [to_source, from_source] = around(&lut.host, WHOLE, layout, ACCESS_COPY_SOURCE);
    let [to_written, from_written] = around(&lut.host, WHOLE, layout, ACCESS_UNORDERED_ACCESS);
    list.keep(&lut.views);
    list.keep(&lut.own);
    list.keep(&lut.host);
    // SAFETY: an open list; the two textures, our heap, root signature and
    // pipeline live and kept by the list; ours rests in `REST`, the table in
    // `layout`.
    unsafe {
        // The title's bake into our texture.
        list.list
            .ResourceBarrier(&[transition(&lut.own, REST, D3D12_RESOURCE_STATE_COPY_DEST)]);
        record_textures(&list.list, &[to_source]);
        list.list.CopyResource(&lut.own, &lut.host);
        record_textures(&list.list, &[from_source]);
        list.list
            .ResourceBarrier(&[transition(&lut.own, D3D12_RESOURCE_STATE_COPY_DEST, REST)]);
        // Ours over the table.
        record_textures(&list.list, &[to_written]);
        list.list.SetDescriptorHeaps(&[Some(lut.views.clone())]);
        list.list.SetComputeRootSignature(&pass.root);
        list.list
            .SetComputeRoot32BitConstants(0, words.len() as u32, words.as_ptr().cast(), 0);
        list.list
            .SetComputeRootDescriptorTable(1, lut.views.GetGPUDescriptorHandleForHeapStart());
        list.list.SetPipelineState(&pass.pipeline);
        list.list.Dispatch(groups[0], groups[1], groups[2]);
        record_textures(&list.list, &[from_written]);
    }
    if BAKES.fetch_add(1, Relaxed) == 0 {
        tracing::info!(
            renodrt = curve,
            graded = graded(curve, &dials),
            peak = peak_nits(),
            gain = gain(),
            "tone mapper: the layer's bake is in the title's table"
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const BT709_TO_AP1: [[f64; 3]; 3] = [
        [0.6130974, 0.3395231, 0.0473795],
        [0.0701937, 0.9163539, 0.0134524],
        [0.0206156, 0.1095698, 0.8698146],
    ];
    const AP1_TO_BT709: [[f64; 3]; 3] = [
        [1.7050510, -0.6217920, -0.0832590],
        [-0.1302564, 1.1408047, -0.0105483],
        [-0.0240034, -0.1289690, 1.1529724],
    ];

    fn mul3(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
        let mut out = [[0.0; 3]; 3];
        for (i, row) in out.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell = (0..3).map(|k| a[i][k] * b[k][j]).sum();
            }
        }
        out
    }

    /// The Daniele curve as [`BAKE_HLSL`] writes it, `n` the peak in
    /// hundredths of the reference white.
    fn daniele(x: f64, n: f64) -> f64 {
        let (g, c, c_d, t_1) = (1.15, 0.18, 10.0, 0.015);
        let m_0: f64 = (n / 100.0).max(1.05);
        let m_1 = 0.5 * (m_0 + (m_0 * (m_0 + 4.0 * t_1)).sqrt());
        let r_hit = 128.0 + 128.0 * (m_0.ln() / 100.0f64.ln());
        let u = ((r_hit / m_1) / ((r_hit / m_1) + 1.0)).powf(g);
        let m = m_1 / u;
        let c_t: f64 = c_d / 100.0;
        let g_ip = 0.5 * (c_t + (c_t * (c_t + 4.0 * t_1)).sqrt());
        let p1 = (g_ip / m).powf(1.0 / g);
        let g_ipp2 = -m_1 * p1 / (p1 - 1.0);
        let w_2 = c / g_ipp2;
        let s_2 = w_2 * m_1;
        let u_2 = ((r_hit / m_1) / ((r_hit / m_1) + w_2)).powf(g);
        let m_2 = m_1 / u_2;
        let ts = (x / (x + s_2)).powf(g) * m_2;
        ((ts * ts) / (ts + t_1)).min(m_0)
    }

    #[test]
    fn the_two_matrices_of_the_bake_undo_each_other() {
        let product = mul3(&AP1_TO_BT709, &BT709_TO_AP1);
        for (i, row) in product.iter().enumerate() {
            for (j, cell) in row.iter().enumerate() {
                let want = if i == j { 1.0 } else { 0.0 };
                assert!((cell - want).abs() < 1e-5, "[{i}][{j}] = {cell}");
            }
        }
    }

    /// The bake sets the curve's reference white from the title's mid grey
    /// in two steps (a tenth of the white, then the curve's own share at
    /// that white): the curve must give the title's mid grey back, whatever
    /// the peak.
    #[test]
    fn the_curve_puts_mid_grey_at_the_title_s_and_stays_under_the_peak() {
        for (mid, peak) in [
            (15.0, 400.0),
            (30.0, 1000.0),
            (30.0, 1400.0),
            (30.0, 3100.0),
            (20.0, 4000.0),
        ] {
            let white = mid / daniele(0.18, peak / (10.0 * mid) * 100.0);
            let n = peak / white * 100.0;
            let grey = daniele(0.18, n) * white;
            assert!(
                (grey - mid).abs() < 0.002 * mid,
                "peak {peak}: mid grey {grey}, the title's {mid}"
            );
            assert!(daniele(1000.0, n) * white <= peak + 1e-3, "peak {peak}");
            // It rises all the way.
            let mut last = 0.0;
            for stop in -12..=12 {
                let v = daniele(0.18 * 2f64.powi(stop), n);
                assert!(v >= last, "peak {peak}, stop {stop}");
                last = v;
            }
        }
    }

    /// Scene mid grey lies between two cells of the table's diagonal: the
    /// shaper's own coordinate of 0.18.
    #[test]
    fn mid_grey_is_between_the_cells_26_and_27_of_a_table_of_64() {
        let u = 0.4183773 + ((0.18 + 0.00310498) / 0.18f64).log2() / 14.0;
        let back = 0.18 * 2f64.powf(14.0 * (u - 0.4183773)) - 0.00310498;
        assert!((back - 0.18).abs() < 1e-9);
        let at = u * 63.0;
        assert!((26.0..27.0).contains(&at), "{at}");
    }

    #[test]
    fn the_bake_is_told_the_table_s_size_the_peak_and_the_dials() {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D,
            Width: 64,
            Height: 64,
            DepthOrArraySize: 64,
            MipLevels: 1,
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let mut dials = Dial::ALL.map(|d| d.range().0);
        let words = constants(&desc, 1400.0, true, &dials);
        assert_eq!(&words[..3], &[64, 64, 64]);
        assert_eq!(f32::from_bits(words[3]), 1400.0);
        assert_eq!(words[4], 1, "RenoDRT");
        assert_eq!(words[14], 0, "no dial changes anything");
        // The dials, in the shader's order; one of the curve's is as if not
        // set under the title's tone mapper.
        dials[Dial::Shadows as usize] = 1.3;
        dials[Dial::WhiteClip as usize] = 16.0;
        let words = constants(&desc, 1400.0, true, &dials);
        assert_eq!(f32::from_bits(words[7]), 1.3);
        assert_eq!(f32::from_bits(words[13]), 16.0);
        assert_eq!(words[14], 1);
        let words = constants(&desc, 1400.0, false, &dials);
        assert_eq!(words[4], 0);
        assert_eq!(f32::from_bits(words[7]), 1.3);
        assert_eq!(f32::from_bits(words[13]), 0.0);
        dials[Dial::Shadows as usize] = 1.0;
        assert_eq!(constants(&desc, 1400.0, false, &dials)[14], 0);
        assert!(bakeable(&desc));
        // A table of normalised values holds no nits as they are.
        assert!(!bakeable(&D3D12_RESOURCE_DESC {
            Format: DXGI_FORMAT_R10G10B10A2_UNORM,
            ..desc
        }));
        assert!(!bakeable(&D3D12_RESOURCE_DESC {
            Flags: D3D12_RESOURCE_FLAG_NONE,
            ..desc
        }));
    }

    #[test]
    fn a_dial_is_held_to_its_range_and_none_is_the_value_that_changes_nothing() {
        for dial in Dial::ALL {
            let (neutral, [least, most]) = dial.range();
            assert!((least..=most).contains(&neutral), "{dial:?}");
            assert_eq!(Dial::ALL[dial as usize], dial, "the order of the values");
            let now = || f32::from_bits(DIALS[dial as usize].load(Relaxed));
            assert_eq!(now(), neutral, "{dial:?} as the run starts");
            ask_dial(dial, Some(1.0e9));
            assert_eq!(now(), most, "{dial:?}");
            ask_dial(dial, Some(-3.0));
            assert_eq!(now(), least, "{dial:?}");
            ask_dial(dial, Some(f32::NAN));
            assert_eq!(now(), neutral, "{dial:?}");
            ask_dial(dial, Some(most));
            ask_dial(dial, None);
            assert_eq!(now(), neutral, "{dial:?}");
        }
        let mut dials = Dial::ALL.map(|d| d.range().0);
        assert!(!graded(true, &dials));
        dials[Dial::Blowout as usize] = 0.5;
        assert!(graded(true, &dials));
        assert!(!graded(false, &dials), "the curve's, under the title's");
        dials[Dial::Flare as usize] = 0.2;
        assert!(graded(false, &dials));
    }

    #[test]
    fn the_blit_s_gain_is_taken_only_from_constants_that_look_like_the_note_s() {
        GAIN.store(0, Relaxed);
        assert_eq!(gain(), 1.0, "none seen");
        // The title's brightness 25 on a display of 1400 nits, as measured.
        ask_peak(Some(1400.0));
        assert!(blit_constants(1400.0, 1.0, 0.451166));
        assert!((gain() - 0.451166).abs() < 1e-6);
        // Another program's constants at the same place, or another layout.
        assert!(!blit_constants(0.0, 1.0, 1.0));
        assert!(!blit_constants(1000.0, 1.0, 1.0), "not the title's peak");
        assert!(!blit_constants(1400.0, f32::NAN, 1.0));
        assert!(!blit_constants(1400.0, 0.0, 1.0));
        assert!(!blit_constants(1400.0, 300.0, 1.0));
        assert!((gain() - 0.451166).abs() < 1e-6, "the last good one stays");
        // The peak not known: any peak that is one.
        ask_peak(None);
        assert!(blit_constants(1000.0, 1.0, 1.0));
        assert_eq!(gain(), 1.0);
        GAIN.store(0, Relaxed);
    }

    #[test]
    fn the_row_is_the_title_s_unless_it_asks_for_renodrt() {
        ask_mode(None);
        assert!(!active());
        ask_mode(Some(1));
        assert!(active());
        ask_mode(Some(7));
        assert!(!active(), "no other value is a tone mapper");
        ask_mode(Some(0));
        assert!(!active());
    }
}
