//! Buffers and textures, and what is done with them between barriers.

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::{Card, CardError, refused};

/// Who does something with a resource, and what: one side of a barrier.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Uses {
    pub(crate) sync: D3D12_BARRIER_SYNC,
    pub(crate) access: D3D12_BARRIER_ACCESS,
}

/// A layout a texture of ours can be in. A barrier names exactly what is done in the layouts it
/// is between: "anything by anybody" on both sides cost 2.6 us a change where the use named cost
/// 0.5 (CoinTosser, `docs/PC_RENDER.md`, "Barriers").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Layout {
    /// Read by any shader, copied from and to. Where every texture is between lists.
    Common,
    /// Written by shaders.
    Written,
    /// Drawn to.
    Target,
}

impl Layout {
    pub(crate) fn api(self) -> D3D12_BARRIER_LAYOUT {
        match self {
            Layout::Common => D3D12_BARRIER_LAYOUT_COMMON,
            Layout::Written => D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS,
            Layout::Target => D3D12_BARRIER_LAYOUT_RENDER_TARGET,
        }
    }

    pub(crate) fn uses(self) -> Uses {
        let (sync, access) = match self {
            Layout::Common => (D3D12_BARRIER_SYNC_ALL, D3D12_BARRIER_ACCESS_COMMON),
            Layout::Written => (
                D3D12_BARRIER_SYNC_ALL_SHADING,
                D3D12_BARRIER_ACCESS_UNORDERED_ACCESS,
            ),
            Layout::Target => (
                D3D12_BARRIER_SYNC_RENDER_TARGET,
                D3D12_BARRIER_ACCESS_RENDER_TARGET,
            ),
        };
        Uses { sync, access }
    }
}

/// What is done with a buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Access {
    CopyTo,
    CopyFrom,
    /// Read by shaders.
    Read,
    /// Written by shaders.
    Written,
}

impl Access {
    pub(crate) fn uses(self) -> Uses {
        let (sync, access) = match self {
            Access::CopyTo => (D3D12_BARRIER_SYNC_COPY, D3D12_BARRIER_ACCESS_COPY_DEST),
            Access::CopyFrom => (D3D12_BARRIER_SYNC_COPY, D3D12_BARRIER_ACCESS_COPY_SOURCE),
            Access::Read => (
                D3D12_BARRIER_SYNC_ALL_SHADING,
                D3D12_BARRIER_ACCESS_SHADER_RESOURCE,
            ),
            Access::Written => (
                D3D12_BARRIER_SYNC_ALL_SHADING,
                D3D12_BARRIER_ACCESS_UNORDERED_ACCESS,
            ),
        };
        Uses { sync, access }
    }
}

/// A 2D texture's shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureDesc {
    pub width: u32,
    pub height: u32,
    pub format: DXGI_FORMAT,
    pub flags: D3D12_RESOURCE_FLAGS,
    /// What a target is cleared to, where that is known: clears to it are the quick ones.
    pub clear: Option<[f32; 4]>,
}

/// A texture of the card's. It is made in [`Layout::Common`].
pub struct Texture {
    pub(crate) raw: ID3D12Resource,
    pub desc: TextureDesc,
}

impl Texture {
    pub fn new(card: &Card, desc: TextureDesc) -> Result<Texture, CardError> {
        let api = D3D12_RESOURCE_DESC1 {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(desc.width),
            Height: desc.height,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: desc.format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Flags: desc.flags,
            ..Default::default()
        };
        let clear = desc.clear.map(|colour| D3D12_CLEAR_VALUE {
            Format: desc.format,
            Anonymous: D3D12_CLEAR_VALUE_0 { Color: colour },
        });
        let mut raw: Option<ID3D12Resource> = None;
        // SAFETY: a plain creation; the descriptions live through the call.
        unsafe {
            card.device.CreateCommittedResource3(
                &heap(D3D12_HEAP_TYPE_DEFAULT),
                D3D12_HEAP_FLAG_NONE,
                &api,
                D3D12_BARRIER_LAYOUT_COMMON,
                clear.as_ref().map(std::ptr::from_ref),
                None,
                None,
                &mut raw,
            )
        }
        .map_err(refused("a texture"))?;
        let raw = raw.ok_or_else(|| missing("a texture"))?;
        Ok(Texture { raw, desc })
    }

    /// Bytes from one row of the first level to the next, in a buffer it is copied to.
    pub fn row_pitch(&self) -> u32 {
        (self.desc.width * bytes_per_texel(self.desc.format))
            .next_multiple_of(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT)
    }

    pub(crate) fn rows(&self) -> D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
        D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: 0,
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                Format: self.desc.format,
                Width: self.desc.width,
                Height: self.desc.height,
                Depth: 1,
                RowPitch: self.row_pitch(),
            },
        }
    }
}

/// The formats the renderer's own rows are in.
fn bytes_per_texel(format: DXGI_FORMAT) -> u32 {
    match format {
        DXGI_FORMAT_R32G32B32A32_FLOAT => 16,
        DXGI_FORMAT_R16G16B16A16_FLOAT => 8,
        DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R32_UINT | DXGI_FORMAT_R32_FLOAT => 4,
        other => panic!("no row size for format {}", other.0),
    }
}

/// A buffer in one kind of memory.
pub struct Buffer {
    pub(crate) raw: ID3D12Resource,
    pub bytes: u64,
}

impl Buffer {
    /// `memory`: the card's, or ordinary memory it reads or writes.
    pub fn new(
        card: &Card,
        memory: D3D12_HEAP_TYPE,
        bytes: u64,
        flags: D3D12_RESOURCE_FLAGS,
    ) -> Result<Buffer, CardError> {
        let api = D3D12_RESOURCE_DESC1 {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: flags,
            ..Default::default()
        };
        let mut raw: Option<ID3D12Resource> = None;
        // SAFETY: as for a texture. (A buffer has no layout.)
        unsafe {
            card.device.CreateCommittedResource3(
                &heap(memory),
                D3D12_HEAP_FLAG_NONE,
                &api,
                D3D12_BARRIER_LAYOUT_UNDEFINED,
                None,
                None,
                None,
                &mut raw,
            )
        }
        .map_err(refused("a buffer"))?;
        let raw = raw.ok_or_else(|| missing("a buffer"))?;
        Ok(Buffer { raw, bytes })
    }

    /// The bytes of a buffer the processor reads, which the card is done with.
    pub fn read(&self) -> Result<Vec<u8>, CardError> {
        let mut from = std::ptr::null_mut();
        // SAFETY: the buffer is `bytes` long; it is unmapped after the copy.
        unsafe {
            self.raw
                .Map(0, None, Some(&mut from))
                .map_err(refused("a buffer to read"))?;
            let bytes = std::slice::from_raw_parts(from.cast::<u8>(), self.bytes as usize).to_vec();
            self.raw.Unmap(0, Some(&D3D12_RANGE::default()));
            Ok(bytes)
        }
    }
}

fn heap(kind: D3D12_HEAP_TYPE) -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: kind,
        ..Default::default()
    }
}

fn missing(what: &'static str) -> CardError {
    CardError::Refused {
        what,
        error: windows::core::Error::empty(),
    }
}
