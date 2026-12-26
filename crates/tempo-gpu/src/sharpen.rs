//! What sharpens the finished picture ([`Sharpener`]), how much, and each
//! filter's own dials ([`Dial`]), by the layer's settings ([`ask`],
//! [`ask_strength`], [`ask_dial`]), taken at the next frame.
//!
//! It is part of the picture pass behind the title's final composite
//! (`crate::postfx`), whichever upscaler made the picture or none: the
//! picture is tone mapped there, which every one of the filters asks for, and
//! the interface is not in it yet. The title sharpens nothing itself: its
//! FidelityFX dispatch asks for none (the FSR object's sharpness, 0 from its
//! constructor), and its own sharpening pass runs only below upscaler mode 2,
//! so never with TAA2 (6) or FidelityFX (7). Off by default, as on the
//! console.
//!
//! CAS, RCAS and LumaSharpen read a few pixels around each and run in the
//! picture pass's own pixel program ([`Sharpener::in_pass`]). NVIDIA Image Scaling keeps a
//! block's luma in shared memory, so it is a compute pass ahead of that
//! program ([`scaling`]).
//!
//! # NVIDIA Image Scaling
//!
//! NVIDIA's sources (Image Scaling SDK 1.0.3, MIT: `nis/LICENSE.txt`),
//! unchanged, `NVSharpen` with the options NVIDIA's `NISOptimizer` gives
//! sharpening alone on its own cards, compiled by the build (`crate::hlsl`;
//! under `TEMPO_LAYER_FXC` by `D3DCompile`, cs_5_1: NIS's
//! HLSL 5 path takes both compilers it may be, Microsoft's and Wine's
//! vkd3d-shader). It reads the picture pass's copy of the target and writes a
//! texture of ours, which that pass draws back. Both rest in the common
//! layout, which holds a shader's read; ours is taken to the unordered access
//! layout and back around the dispatch.
//!
//! In SDR the picture is coded, in [0, 1]: NIS's SDR mode, which adds the
//! change to each channel, clamped to [0, 1]. Under an HDR output the target
//! holds nits: NIS's linear HDR mode, which sharpens the square root of the
//! luminance and scales the colour by the change, never below 0, with no
//! clamp (its clamp, at 12.5, is 1000 nits). That mode takes 1.0 as 80 nits,
//! and its thresholds lie on that scale, so they are given in ours
//! ([`config`]).
//!
//! A failure (the compiler, the host's objects) is said once and gives NIS up
//! for the run: the picture is not sharpened.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::barriers::{ACCESS_UNORDERED_ACCESS, LAYOUT_COMMON};
use crate::host::HostList;

/// What sharpens the picture, by the settings' numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Sharpener {
    /// NVIDIA Image Scaling's.
    Nis = 1,
    /// AMD FidelityFX Contrast Adaptive Sharpening.
    Cas = 2,
    /// AMD FidelityFX Robust Contrast Adaptive Sharpening, FSR's.
    Rcas = 3,
    /// An unsharp mask on the brightness alone, as the filter of that name known from ReShade;
    /// written here from the method, with none of its source.
    LumaSharpen = 4,
}

impl Sharpener {
    const ALL: [Sharpener; 4] = [
        Sharpener::Nis,
        Sharpener::Cas,
        Sharpener::Rcas,
        Sharpener::LumaSharpen,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Sharpener::Nis => "NVIDIA Image Scaling",
            Sharpener::Cas => "AMD CAS",
            Sharpener::Rcas => "AMD RCAS",
            Sharpener::LumaSharpen => "LumaSharpen",
        }
    }

    /// What the picture pass's pixel program is told, for a strength of 0 to
    /// 1 and the dials' values: which filter it runs (0 none), its weight,
    /// and what else it takes.
    ///
    /// - CAS: AMD's weight (`ffxCasSetup`), an eighth to a fifth by the
    ///   contrast dial, and how much of its result stands in for the pixel,
    ///   the strength.
    /// - RCAS: AMD's weight (`FsrRcasCon`), the strength 0 to 1 as 2 to 0
    ///   stops, and how much of it noise takes away.
    /// - LumaSharpen: the mask's weight, its usual 0.65 at half strength; the
    ///   most it moves a pixel; and its radius.
    pub(crate) fn in_pass(self, strength: f32, dial: impl Fn(Dial) -> f32) -> InPass {
        let (filter, weight, detail, radius) = match self {
            Sharpener::Nis => (0, 0.0, 0.0, 0.0),
            Sharpener::Cas => {
                let peak = 8.0 + (5.0 - 8.0) * dial(Dial::CasContrast);
                (1, -1.0 / peak, strength, 0.0)
            }
            Sharpener::Rcas => {
                let spared = 0.5 * dial(Dial::RcasDenoise);
                (2, (2.0 * strength - 2.0).exp2(), spared, 0.0)
            }
            Sharpener::LumaSharpen => {
                let (limit, radius) = (dial(Dial::LumaSharpenLimit), dial(Dial::LumaSharpenRadius));
                (3, 1.3 * strength, limit, radius)
            }
        };
        InPass {
            filter,
            weight,
            detail,
            radius,
        }
    }
}

/// What the picture pass's pixel program is told of its filter
/// ([`Sharpener::in_pass`]).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct InPass {
    pub filter: u32,
    pub weight: f32,
    pub detail: f32,
    pub radius: f32,
}

/// What a filter lets one tune besides the strength.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dial {
    /// NIS: the contrast it takes for an edge, against NVIDIA's own; what is under it is left as
    /// it is.
    NisEdges,
    /// NIS: the most it moves a pixel, against NVIDIA's own.
    NisLimit,
    /// CAS: how much it sharpens where the contrast is high already: 0 to 1.
    CasContrast,
    /// RCAS: 1 to hold it back where a pixel looks like noise, 0 not to.
    RcasDenoise,
    /// LumaSharpen: how far around a pixel it looks, in pixels.
    LumaSharpenRadius,
    /// LumaSharpen: the most it moves the brightness, of 1.
    LumaSharpenLimit,
}

impl Dial {
    const COUNT: usize = 6;

    /// Its value where the player has not chosen one, and the range a value is held to.
    const fn range(self) -> (f32, [f32; 2]) {
        match self {
            Dial::NisEdges => (1.0, [0.25, 3.0]),
            Dial::NisLimit => (1.0, [0.25, 2.0]),
            Dial::CasContrast => (0.0, [0.0, 1.0]),
            Dial::RcasDenoise => (1.0, [0.0, 1.0]),
            Dial::LumaSharpenRadius => (1.0, [0.5, 3.0]),
            Dial::LumaSharpenLimit => (0.035, [0.01, 1.0]),
        }
    }
}

/// The dials' values, as an `f32`'s bits, by their numbers; `u32::MAX` (no
/// number) where none was chosen.
static DIALS: [AtomicU32; Dial::COUNT] = [const { AtomicU32::new(u32::MAX) }; Dial::COUNT];

/// Asks for a dial's value; `None` for its default.
pub fn ask_dial(dial: Dial, value: Option<f32>) {
    let (_, [least, most]) = dial.range();
    let bits = value.map_or(u32::MAX, |v| v.clamp(least, most).to_bits());
    DIALS[dial as usize].store(bits, Relaxed);
}

/// A dial's value now.
pub(crate) fn dial(dial: Dial) -> f32 {
    match DIALS[dial as usize].load(Relaxed) {
        u32::MAX => dial.range().0,
        bits => f32::from_bits(bits),
    }
}

/// The sharpener asked for, by its number; 0 for none.
static ASKED: AtomicU32 = AtomicU32::new(0);
/// The strength asked for, 0 to 1, as an `f32`'s bits.
static STRENGTH: AtomicU32 = AtomicU32::new(DEFAULT_STRENGTH.to_bits());
const DEFAULT_STRENGTH: f32 = 0.5;

/// Asks for the sharpener of a setting's number; `None`, or no sharpener's
/// number, for none.
pub fn ask(which: Option<u32>) {
    ASKED.store(which.unwrap_or(0), Relaxed);
}

/// Asks for a strength, 0 to 1; `None` for [`DEFAULT_STRENGTH`].
pub fn ask_strength(strength: Option<f64>) {
    let strength = strength.map_or(DEFAULT_STRENGTH, |s| s.clamp(0.0, 1.0) as f32);
    STRENGTH.store(strength.to_bits(), Relaxed);
}

fn picked() -> Option<Sharpener> {
    let asked = ASKED.load(Relaxed);
    Sharpener::ALL.into_iter().find(|s| *s as u32 == asked)
}

/// The sharpener asked for and its strength; none where it was given up.
pub(crate) fn asked() -> Option<(Sharpener, f32)> {
    let given_up = |s: &Sharpener| *s == Sharpener::Nis && GIVEN_UP.get().is_some();
    let strength = f32::from_bits(STRENGTH.load(Relaxed));
    picked().filter(|s| !given_up(s)).map(|s| (s, strength))
}

/// For the settings menu: a sharpener given up; empty with nothing to say.
pub fn status() -> String {
    match picked() {
        Some(sharpener) if asked().is_none() => crate::upscale::not_available(sharpener.name()),
        _ => String::new(),
    }
}

const NIS_MAIN: &str = include_str!("nis/NIS_Main.hlsl");
const NIS_SCALER: &str = include_str!("nis/NIS_Scaler.h");

/// `NISOptimizer` (`NIS_Config.h`) for sharpening alone on NVIDIA's cards:
/// 32 by 32 pixels to a group of 128 threads.
const BLOCK: u32 = 32;
const THREADS: u32 = 128;

/// Views in our heap, used as a ring: a pass writes two (the picture's
/// shader view, our texture's unordered access view), which last until its
/// list has run.
const VIEWS: u32 = 64;

/// Why NIS was given up for the run.
static GIVEN_UP: OnceLock<String> = OnceLock::new();
/// Passes recorded since the last report; textures made since the start.
static PASSES: AtomicU64 = AtomicU64::new(0);
static MADE: AtomicU64 = AtomicU64::new(0);

fn give_up(why: String) {
    if GIVEN_UP.set(why.clone()).is_ok() {
        tracing::warn!(
            "sharpening: NVIDIA Image Scaling given up for the run; the picture is not sharpened: {why}"
        );
    }
}

/// `NISConfig` (`NIS_Config.h`), the shader's constants in their order
/// (read by the shader alone, from the bytes).
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct Config {
    detect_ratio: f32,
    detect_thres: f32,
    min_contrast_ratio: f32,
    ratio_norm: f32,
    contrast_boost: f32,
    eps: f32,
    sharp_start_y: f32,
    sharp_scale_y: f32,
    sharp_strength_min: f32,
    sharp_strength_scale: f32,
    sharp_limit_min: f32,
    sharp_limit_scale: f32,
    scale: [f32; 2],
    dst_norm: [f32; 2],
    src_norm: [f32; 2],
    input_viewport: [u32; 4],
    output_viewport: [u32; 4],
    reserved: [f32; 2],
}

/// The constants' 32-bit values.
const CONSTANTS: u32 = (size_of::<Config>() / 4) as u32;
const _: () = assert!(CONSTANTS == 28);

/// The nits NIS's linear HDR mode takes as 1.0 (`NIS_Scaler.h`).
const NITS_OF_ONE: f32 = 80.0;

/// `NVSharpenUpdateConfig` (`NIS_Config.h`) for the whole of a `width` x
/// `height` texture, sharpness `sharpness`, of nits (`nits`: the linear HDR
/// mode) or a coded SDR picture; the least contrast of an edge and the most
/// a pixel moves are NVIDIA's times `edges` and `limit` ([`Dial`]).
fn config(
    sharpness: f32,
    [edges, limit]: [f32; 2],
    [width, height]: [u32; 2],
    nits: bool,
) -> Config {
    let slider = sharpness.clamp(0.0, 1.0) - 0.5;
    // Different scales below and above the middle: 0 sharpens nothing, 1
    // not too much.
    let (max_scale, min_scale, limit_scale) = if slider >= 0.0 {
        (1.25, 1.25, 1.25)
    } else {
        (1.75, 1.0, 1.0)
    };
    let (detect_thres, min_contrast, max_contrast, start_y, end_y) = if nits {
        (32.0 / 1024.0, 1.5, 5.0, 0.3, 0.5)
    } else {
        (64.0 / 1024.0, 2.0, 10.0, 0.45, 0.9)
    };
    let (strength_min, strength_max, limit_min, limit_max) = if nits {
        (
            (0.4 + slider * min_scale * 1.1f32).max(0.0),
            2.2 + slider * max_scale * 1.8,
            (0.10 + slider * limit_scale * 0.28f32).max(0.06),
            0.6 + slider * limit_scale * 0.6,
        )
    } else {
        (
            (0.4 + slider * min_scale * 1.2f32).max(0.0),
            1.6 + slider * max_scale * 1.8,
            (0.14 + slider * limit_scale * 0.32f32).max(0.1),
            0.5 + slider * limit_scale * 0.6,
        )
    };
    // The shader's luma is the square root of the picture's: so much larger in nits, and with it
    // what the luma is held against.
    let luma = if nits { NITS_OF_ONE.sqrt() } else { 1.0 };
    let norm = [1.0 / width as f32, 1.0 / height as f32];
    Config {
        detect_ratio: 2.0 * 1127.0 / 1024.0,
        detect_thres: detect_thres * edges * luma,
        min_contrast_ratio: min_contrast,
        ratio_norm: 1.0 / (max_contrast - min_contrast),
        contrast_boost: 1.0,
        eps: 1.0 / 255.0 * luma,
        sharp_start_y: start_y * luma,
        sharp_scale_y: 1.0 / ((end_y - start_y) * luma),
        sharp_strength_min: strength_min,
        sharp_strength_scale: strength_max - strength_min,
        sharp_limit_min: limit_min * limit,
        sharp_limit_scale: (limit_max - limit_min) * limit,
        scale: [1.0, 1.0],
        dst_norm: norm,
        src_norm: norm,
        input_viewport: [0, 0, width, height],
        output_viewport: [0, 0, width, height],
        reserved: [0.0; 2],
    }
}

/// The shader's source: NIS's options ahead of its main file, its header
/// in the place the main file includes it.
fn source(hdr: bool) -> String {
    let options = format!(
        "#define NIS_SCALER 0\n#define NIS_HDR_MODE {}\n#define NIS_CLAMP_OUTPUT {}\n#define NIS_BLOCK_WIDTH {BLOCK}\n\
         #define NIS_BLOCK_HEIGHT {BLOCK}\n#define NIS_THREAD_GROUP_SIZE {THREADS}\n",
        u8::from(hdr),
        u8::from(!hdr)
    );
    options + &NIS_MAIN.replacen("#include \"NIS_Scaler.h\"", NIS_SCALER, 1)
}

/// What the pass records with: the heap of its views, the root signature,
/// a pipeline for each mode (SDR, linear HDR; made at its first pass, None
/// if it could not be), and our texture.
struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    root: ID3D12RootSignature,
    pipelines: [OnceLock<Option<ID3D12PipelineState>>; 2],
    sharpened: Mutex<Option<ID3D12Resource>>,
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
        let range = |kind, at| D3D12_DESCRIPTOR_RANGE {
            RangeType: kind,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: at,
        };
        // t0, then u0.
        let ranges = [
            range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 0),
            range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1),
        ];
        let params = [
            crate::host::root_param_constants(0, CONSTANTS),
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: ranges.len() as u32,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        // s0: NIS's `samplerLinearClamp`.
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            ..Default::default()
        };
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        // SAFETY: the description points at the live parameters, ranges and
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
            let root: ID3D12RootSignature = device.par_made(9).CreateRootSignature(0, bytes)?;
            let views: ID3D12DescriptorHeap =
                device
                    .par_made(6)
                    .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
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
                pipelines: [OnceLock::new(), OnceLock::new()],
                sharpened: Mutex::new(None),
            })
        }
    }

    /// The pipeline of the linear HDR mode (`hdr`) or the SDR one.
    fn pipeline(&self, device: &ID3D12Device, hdr: bool) -> Option<&ID3D12PipelineState> {
        self.pipelines[usize::from(hdr)]
            .get_or_init(|| {
                let made = self.make(device, hdr);
                made.map_err(|e| give_up(format!("its pipeline, HDR {hdr} ({e})")))
                    .ok()
            })
            .as_ref()
    }

    fn make(&self, device: &ID3D12Device, hdr: bool) -> windows::core::Result<ID3D12PipelineState> {
        let code = if hdr {
            crate::hlsl::program!("nis.hdr", &source(true), "main", "cs_5_1")
        } else {
            crate::hlsl::program!("nis.sdr", &source(false), "main", "cs_5_1")
        }?;
        // SAFETY: the description points at the live code and root
        // signature through the call.
        unsafe {
            device
                .par_made(7)
                .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&self.root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: code.as_ptr().cast(),
                        BytecodeLength: code.len(),
                    },
                    ..Default::default()
                })
        }
    }

    /// Our texture for a picture of `width` x `height` in `format`: the one
    /// there is if it is that, else a new one in the common layout.
    fn sharpened(
        &self,
        device: &ID3D12Device,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
    ) -> Option<ID3D12Resource> {
        let mut kept = self.sharpened.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = kept.as_ref() {
            // SAFETY: a live resource.
            let d = unsafe { t.GetDesc() };
            if (d.Width, d.Height, d.Format) == (u64::from(width), height, format) {
                return Some(t.clone());
            }
        }
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(width),
            Height: height,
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
        // SAFETY: plain creation of a texture; the common state is the
        // common layout.
        let result = unsafe {
            device.par_made(2).CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut made,
            )
        };
        let made = match (result, made) {
            (Ok(()), Some(t)) => t,
            (result, _) => {
                give_up(format!(
                    "its picture ({width}x{height}, format {}: {result:?})",
                    format.0
                ));
                return None;
            }
        };
        crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
        crate::residency::set_resource(device, &made, crate::residency::Priority::Critical);
        MADE.fetch_add(1, Relaxed);
        *kept = Some(made.clone());
        Some(made)
    }
}

/// The format of the sharpened picture for one read as `format`: the same
/// where a shader can store to it, else half floats.
fn stored_as(device: &ID3D12Device, format: DXGI_FORMAT) -> DXGI_FORMAT {
    let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT {
        Format: format,
        ..Default::default()
    };
    // SAFETY: a plain query into a struct of its size.
    let asked = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_FORMAT_SUPPORT,
            (&raw mut support).cast(),
            size_of_val(&support) as u32,
        )
    };
    if asked.is_ok() && support.Support2.0 & D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE.0 != 0 {
        format
    } else {
        DXGI_FORMAT_R16G16B16A16_FLOAT
    }
}

/// `picture` sharpened by NVIDIA Image Scaling into a texture of ours, on
/// `list`: a texture of `width` x `height` resting in the common layout, read
/// as `format`, of nits or a coded SDR picture. The texture and the format it
/// is read as; it rests in the common layout too. None where NIS is given up.
pub(crate) fn scaling(
    device: &ID3D12Device,
    list: &HostList,
    picture: &ID3D12Resource,
    format: DXGI_FORMAT,
    [width, height]: [u32; 2],
    strength: f32,
    nits: bool,
) -> Option<(ID3D12Resource, DXGI_FORMAT)> {
    let pass = pass(device)?;
    let pipeline = pass.pipeline(device, nits)?;
    let made_as = stored_as(device, format);
    let sharpened = pass.sharpened(device, width, height, made_as)?;
    let dials = [dial(Dial::NisEdges), dial(Dial::NisLimit)];
    let constants = config(strength, dials, [width, height], nits);
    let slot = pass.next.fetch_add(1, Relaxed) % (VIEWS / 2) * 2;
    let cpu = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE {
        ptr: pass.cpu + ((slot + at) * pass.step) as usize,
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
    let [there, back] =
        crate::barriers::around(&sharpened, [0; 6], LAYOUT_COMMON, ACCESS_UNORDERED_ACCESS);
    #[cfg(feature = "diagnostics")]
    list.note_op(|| "NIS sharpening (ours) of the composite's copy".to_owned());
    let l = &list.list;
    // SAFETY: an open list; slots of our heap; the picture, live through the
    // list's run by its owner, and our texture, which the list keeps; our
    // heap, root signature and pipeline, live as long as the process;
    // constants of the root signature's count.
    unsafe {
        device.CreateShaderResourceView(picture, Some(&read), cpu(0));
        crate::shows::wrote(cpu(0), Some(picture), "as NIS's view of the picture");
        device.CreateUnorderedAccessView(&sharpened, None::<&ID3D12Resource>, None, cpu(1));
        crate::shows::wrote(
            cpu(1),
            Some(&sharpened),
            "as NIS's view of the sharpened picture",
        );
        crate::barriers::record_textures(l, &[there]);
        l.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(pipeline);
        l.SetComputeRoot32BitConstants(0, CONSTANTS, (&raw const constants).cast(), 0);
        l.SetComputeRootDescriptorTable(
            1,
            D3D12_GPU_DESCRIPTOR_HANDLE {
                ptr: pass.gpu + u64::from(slot * pass.step),
            },
        );
        l.Dispatch(width.div_ceil(BLOCK), height.div_ceil(BLOCK), 1);
        crate::barriers::record_textures(l, &[back]);
    }
    list.keep(&sharpened);
    PASSES.fetch_add(1, Relaxed);
    Some((sharpened, made_as))
}

/// The report's line (diagnostics builds), while something sharpens.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    let Some(sharpener) = picked() else {
        return;
    };
    tracing::debug!(
        "  sharpening by {} at {:.2}: NIS {:.2} passes per frame, since the start {} textures made{}",
        sharpener.name(),
        f32::from_bits(STRENGTH.load(Relaxed)),
        PASSES.swap(0, Relaxed) as f64 / frames,
        MADE.load(Relaxed),
        GIVEN_UP
            .get()
            .map_or(String::new(), |why| format!("; given up: {why}")),
    );
}

// bandaid: host objects counted where they are made (`crate::parwaits::Made`).
#[allow(unused_imports)]
use crate::parwaits::Made as _;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_filter_takes_the_strength_and_its_own_dials() {
        let told = |s: Sharpener, strength, dials: [f32; Dial::COUNT]| {
            let told = s.in_pass(strength, |d| dials[d as usize]);
            (told.filter, told.weight, told.detail, told.radius)
        };
        // edges, limit; contrast; denoise; radius, limit
        let low = [1.0, 1.0, 0.0, 0.0, 1.0, 0.035];
        let high = [1.0, 1.0, 1.0, 1.0, 2.0, 0.1];
        // `ffxCasSetup`: from an eighth to a fifth; FSR's sharpness: 2 stops down to none.
        assert_eq!(told(Sharpener::Cas, 0.2, low), (1, -1.0 / 8.0, 0.2, 0.0));
        assert_eq!(told(Sharpener::Cas, 1.0, high), (1, -1.0 / 5.0, 1.0, 0.0));
        assert_eq!(told(Sharpener::Rcas, 0.5, low), (2, 0.5, 0.0, 0.0));
        assert_eq!(told(Sharpener::Rcas, 1.0, high), (2, 1.0, 0.5, 0.0));
        assert_eq!(
            told(Sharpener::LumaSharpen, 0.5, low),
            (3, 0.65, 0.035, 1.0)
        );
        assert_eq!(told(Sharpener::LumaSharpen, 1.0, high), (3, 1.3, 0.1, 2.0));
        assert_eq!(Sharpener::Nis.in_pass(1.0, dial), InPass::default());
    }

    #[test]
    fn a_dial_is_its_default_until_asked_for_and_held_to_its_range() {
        assert_eq!(dial(Dial::LumaSharpenLimit), 0.035);
        ask_dial(Dial::LumaSharpenLimit, Some(7.0));
        assert_eq!(dial(Dial::LumaSharpenLimit), 1.0);
        ask_dial(Dial::LumaSharpenLimit, None);
        assert_eq!(dial(Dial::LumaSharpenLimit), 0.035);
    }

    /// The luma NIS holds its thresholds against is the square root of the picture's: nits are
    /// 80 times its own scale, so the same picture stands at the same place of both.
    #[test]
    fn nis_s_thresholds_follow_the_picture_s_scale() {
        let c = config(0.5, [1.0; 2], [1920, 1080], true);
        let own = |y: f32| y / NITS_OF_ONE.sqrt();
        assert!((own(c.sharp_start_y) - 0.3).abs() < 1e-6);
        assert!((own(c.sharp_start_y + 1.0 / c.sharp_scale_y) - 0.5).abs() < 1e-6);
        assert!((own(c.detect_thres) - 32.0 / 1024.0).abs() < 1e-6);
        let c = config(0.5, [1.0; 2], [1920, 1080], false);
        assert_eq!((c.sharp_start_y, c.detect_thres), (0.45, 64.0 / 1024.0));
        // The dials are parts of NVIDIA's own values.
        let d = config(0.5, [2.0, 0.5], [1920, 1080], false);
        assert_eq!(d.detect_thres, 2.0 * c.detect_thres);
        assert_eq!(
            (d.sharp_limit_min, d.sharp_limit_scale),
            (0.5 * c.sharp_limit_min, 0.5 * c.sharp_limit_scale)
        );
    }

    /// The macros the build gives dxc are the options [`source`] writes ahead of the text
    /// for the older compiler.
    #[test]
    fn the_build_compiles_with_the_options_the_older_text_begins_with() {
        for (hdr, built) in [
            (false, crate::hlsl::macros!("NIS_SDR")),
            (true, crate::hlsl::macros!("NIS_HDR")),
        ] {
            let text = source(hdr);
            let mut lines = text.lines();
            for one in built.split(';') {
                let (name, value) = one.split_once('=').expect("a macro and its value");
                assert_eq!(
                    lines.next(),
                    Some(format!("#define {name} {value}").as_str())
                );
            }
        }
    }
}
