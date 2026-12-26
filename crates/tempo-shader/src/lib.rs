//! Xbox Series shaders to host shaders.
//!
//! An Xbox Series shader is a standard DXBC container ([`dxbc`]). Its `DXIL`
//! part ([`dxil`]) may carry Xbox additions around the LLVM bitcode: an
//! `XDAT` table before it indexing blobs after it, among them `xbop`
//! (compiler options) and the zlib-compressed GFX10 code. The bitcode may use
//! console-only intrinsics, so the GFX10 code is translated in general.

pub mod bvh;
pub mod dxbc;
pub mod dxil;
pub mod emit;
pub mod gfx10;
pub mod harness;
pub mod io;
pub mod ir;
pub mod native;
pub mod resource;
pub mod spill;
pub mod structure;

pub use dxbc::{Container, FourCC, Part};
pub use dxil::{DxilProgram, ShaderKind, XboxExtras};
pub use native::{
    HwStage, NativeProgram, ResourceType, RootParam, RootType, UsedResource, native_programs,
};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ShaderError {
    #[error("not a DXBC container")]
    NotDxbc,
    #[error("malformed shader: {0}")]
    Malformed(&'static str),
    #[error("GFX10 code at {offset:#x}: {reason}")]
    Isa { offset: usize, reason: &'static str },
    /// Valid code the translator cannot handle yet: an opcode name or a construct.
    #[error("GFX10 code at {offset:#x}: {what} is not supported")]
    Unsupported { offset: usize, what: &'static str },
}

/// The BLAKE3 of the translator's own sources, by which translations kept
/// on disk tell whether this translator made them (`tempo-gpu`
/// `shader_cache`): every source file of the crate but the data files of the
/// rules by hash, each translation being kept by what of them applies to its
/// program instead ([`emit::rules_for`]). Made by `build.rs`.
pub const SOURCES_HASH: [u8; 32] = include!(concat!(env!("OUT_DIR"), "/sources_hash.rs"));

/// The switches the translation of a shader reads (`TEMPO_...`): part of
/// what a kept translation was made with.
pub const SWITCHES: &[&str] = &[
    "TEMPO_BARRIER_UAV",
    "TEMPO_BFE_NATIVE",
    "TEMPO_BVH_FENCES",
    "TEMPO_COLOUR_GUARD",
    "TEMPO_EARLY_DEPTH",
    "TEMPO_F16_MATH",
    "TEMPO_F16_NATIVE",
    "TEMPO_I64_COMPARE_DWORDS",
    "TEMPO_INTERP_HIGH_HALF",
    "TEMPO_JOIN_EDGES",
    "TEMPO_LDS_WAVE_FENCE",
    "TEMPO_LEGACY_FINITE",
    "TEMPO_LEGACY_NEUTRAL",
    "TEMPO_LOOP_REPORT",
    "TEMPO_MAD64_CARRY_DWORDS",
    "TEMPO_MESH_EDGE_FLAGS",
    "TEMPO_MINMAX_NONZERO",
    "TEMPO_MOVREL_WATERFALL",
    "TEMPO_PROMOTE_CBVS",
    "TEMPO_PROMOTE_IMAGES",
    "TEMPO_PROMOTE_LOOPS",
    "TEMPO_PROMOTE_SLOTS",
    "TEMPO_PROMOTE_UAVS",
    "TEMPO_SHADER_LOOP_LIMIT",
    "TEMPO_SHADER_OPT",
    "TEMPO_SHADER_PROFILES",
    "TEMPO_SMEM_CHUNKS",
    "TEMPO_TILE_BALANCE_CAP",
];
