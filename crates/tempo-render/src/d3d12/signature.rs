//! Root signatures: what a pipeline's programs are given, and by which registers they find it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;

use super::resource::missing;
use super::{Card, CardError, refused};
use crate::core::{Id, ROOT_DWORDS};

/// Which program sees a parameter or a sampler.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    Vertex,
    Mesh,
    Pixel,
    Compute,
}

impl Stage {
    fn api(self) -> D3D12_SHADER_VISIBILITY {
        match self {
            Stage::Vertex => D3D12_SHADER_VISIBILITY_VERTEX,
            Stage::Mesh => D3D12_SHADER_VISIBILITY_MESH,
            Stage::Pixel => D3D12_SHADER_VISIBILITY_PIXEL,
            // (D3D12 has no word for compute alone: nobody else is there.)
            Stage::Compute => D3D12_SHADER_VISIBILITY_ALL,
        }
    }
}

/// What a parameter holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParamKind {
    /// So many dwords, in the signature itself.
    Constants(u8),
    /// The address of constants, on 256 bytes.
    ConstantView,
    /// The address of bytes that are read. No program can ask how many there are.
    ReadView,
    /// The address of bytes that are written.
    WrittenView,
    /// The slot of one view that is read.
    ReadTable,
    /// The slot of one view that is written.
    WrittenTable,
}

/// A parameter: what it holds, for which program, in which register.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Param {
    pub stage: Stage,
    pub kind: ParamKind,
    pub register: u32,
    pub space: u32,
}

/// All that a pipeline's programs are given.
#[derive(Clone, Default)]
pub struct Bindings {
    pub params: Vec<Param>,
    pub samplers: Vec<D3D12_STATIC_SAMPLER_DESC>,
}

impl Bindings {
    /// The dwords of a root signature they take, of the [`ROOT_DWORDS`] there are.
    pub fn dwords(&self) -> usize {
        let each = self.params.iter().map(|p| match p.kind {
            ParamKind::Constants(dwords) => usize::from(dwords),
            ParamKind::ReadTable | ParamKind::WrittenTable => 1,
            _ => 2,
        });
        each.sum()
    }

    /// A sampler of `stage`'s, as D3D12 describes it but for the stage.
    pub fn sampler(&mut self, stage: Stage, mut desc: D3D12_STATIC_SAMPLER_DESC) {
        desc.ShaderVisibility = stage.api();
        self.samplers.push(desc);
    }
}

/// A root signature.
pub struct Signature {
    pub(crate) raw: ID3D12RootSignature,
    /// Its own number: signatures that say the same are one.
    pub id: Id,
    pub params: Vec<Param>,
    /// The dwords of constants of each parameter (0: it holds something else), for
    /// `core::Arguments`.
    pub constants: Vec<u8>,
}

/// The signatures of a run, each once: draws of pipelines that share one keep their arguments.
#[derive(Default)]
pub struct Signatures {
    made: Mutex<HashMap<Vec<u8>, Arc<Signature>>>,
}

impl Signatures {
    pub fn get(&self, card: &Card, bindings: &Bindings) -> Result<Arc<Signature>, CardError> {
        let dwords = bindings.dwords();
        if dwords > ROOT_DWORDS {
            return Err(CardError::TooManyArguments(dwords));
        }
        let bytes = written_out(bindings)?;
        let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(signature) = made.get(&bytes) {
            return Ok(signature.clone());
        }
        // SAFETY: a plain creation from the runtime's own bytes.
        let raw = unsafe { card.device.CreateRootSignature(0, &bytes) }
            .map_err(refused("a root signature"))?;
        let signature = Arc::new(Signature {
            raw,
            id: Id(made.len() as u32),
            params: bindings.params.clone(),
            constants: bindings
                .params
                .iter()
                .map(|p| match p.kind {
                    ParamKind::Constants(dwords) => dwords,
                    _ => 0,
                })
                .collect(),
        });
        made.insert(bytes, signature.clone());
        Ok(signature)
    }
}

fn written_out(bindings: &Bindings) -> Result<Vec<u8>, CardError> {
    let ranges: Vec<_> = bindings.params.iter().map(range).collect();
    let params: Vec<_> = bindings
        .params
        .iter()
        .zip(&ranges)
        .map(|(p, range)| param(p, range))
        .collect();
    let desc = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
        Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
        Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
            Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                NumParameters: params.len() as u32,
                pParameters: params.as_ptr(),
                NumStaticSamplers: bindings.samplers.len() as u32,
                pStaticSamplers: bindings.samplers.as_ptr(),
                // (Programs fetch their vertices themselves: there is no input layout.)
                Flags: D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED,
            },
        },
    };
    // SAFETY: the description points at arrays that live through the call; the bytes are copied
    // before their blob is released.
    unsafe {
        let mut blob: Option<ID3DBlob> = None;
        D3D12SerializeVersionedRootSignature(&desc, &mut blob, None)
            .map_err(refused("a root signature's description"))?;
        let blob = blob.ok_or_else(|| missing("a root signature's description"))?;
        let bytes =
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
        Ok(bytes.to_vec())
    }
}

/// The range of a table with one view. (Its slot, and what it shows, may change until the list
/// runs.)
fn range(p: &Param) -> D3D12_DESCRIPTOR_RANGE1 {
    D3D12_DESCRIPTOR_RANGE1 {
        RangeType: match p.kind {
            ParamKind::WrittenTable => D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
            _ => D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
        },
        NumDescriptors: 1,
        BaseShaderRegister: p.register,
        RegisterSpace: p.space,
        Flags: D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE
            | D3D12_DESCRIPTOR_RANGE_FLAG_DATA_VOLATILE,
        OffsetInDescriptorsFromTableStart: 0,
    }
}

fn param(p: &Param, range: &D3D12_DESCRIPTOR_RANGE1) -> D3D12_ROOT_PARAMETER1 {
    let view = |kind| {
        (
            kind,
            D3D12_ROOT_PARAMETER1_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                    ShaderRegister: p.register,
                    RegisterSpace: p.space,
                    Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
                },
            },
        )
    };
    let (kind, is) = match p.kind {
        ParamKind::Constants(dwords) => (
            D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            D3D12_ROOT_PARAMETER1_0 {
                Constants: D3D12_ROOT_CONSTANTS {
                    ShaderRegister: p.register,
                    RegisterSpace: p.space,
                    Num32BitValues: dwords.into(),
                },
            },
        ),
        ParamKind::ConstantView => view(D3D12_ROOT_PARAMETER_TYPE_CBV),
        ParamKind::ReadView => view(D3D12_ROOT_PARAMETER_TYPE_SRV),
        ParamKind::WrittenView => view(D3D12_ROOT_PARAMETER_TYPE_UAV),
        ParamKind::ReadTable | ParamKind::WrittenTable => (
            D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            D3D12_ROOT_PARAMETER1_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1 {
                    NumDescriptorRanges: 1,
                    pDescriptorRanges: range,
                },
            },
        ),
    };
    D3D12_ROOT_PARAMETER1 {
        ParameterType: kind,
        Anonymous: is,
        ShaderVisibility: p.stage.api(),
    }
}
