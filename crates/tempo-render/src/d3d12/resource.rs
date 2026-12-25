//! Buffers and textures, and what is done with them between barriers.

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::{Card, CardError, refused};
use crate::core::{CardAddress, Layout, Shape, Use};

/// Who does something with a resource, and what: one side of a barrier. It names exactly what is
/// done: "anything by anybody" on both sides cost 2.6 us a change where the use named cost 0.5
/// (CoinTosser, `docs/PC_RENDER.md`, "Barriers").
#[derive(Clone, Copy, Debug)]
pub(crate) struct Side {
    pub(crate) sync: D3D12_BARRIER_SYNC,
    pub(crate) access: D3D12_BARRIER_ACCESS,
}

/// A barrier's side for what is done with a texture.
pub(crate) fn texture_side(what: Use) -> Side {
    let (sync, access) = match what {
        // (By any shader and by copies: whoever reads it next in this list or another.)
        Use::Read => (D3D12_BARRIER_SYNC_ALL, D3D12_BARRIER_ACCESS_COMMON),
        Use::CopyTo => (D3D12_BARRIER_SYNC_COPY, D3D12_BARRIER_ACCESS_COPY_DEST),
        Use::Written => (
            D3D12_BARRIER_SYNC_ALL_SHADING,
            D3D12_BARRIER_ACCESS_UNORDERED_ACCESS,
        ),
        Use::Target => (
            D3D12_BARRIER_SYNC_RENDER_TARGET,
            D3D12_BARRIER_ACCESS_RENDER_TARGET,
        ),
        Use::Depth => (
            D3D12_BARRIER_SYNC_DEPTH_STENCIL,
            D3D12_BARRIER_ACCESS_DEPTH_STENCIL_WRITE,
        ),
        Use::DepthRead => (
            D3D12_BARRIER_SYNC_DEPTH_STENCIL | D3D12_BARRIER_SYNC_ALL_SHADING,
            D3D12_BARRIER_ACCESS_DEPTH_STENCIL_READ | D3D12_BARRIER_ACCESS_SHADER_RESOURCE,
        ),
    };
    Side { sync, access }
}

pub(crate) fn api_layout(layout: Layout) -> D3D12_BARRIER_LAYOUT {
    match layout {
        Layout::Common => D3D12_BARRIER_LAYOUT_COMMON,
        Layout::Written => D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS,
        Layout::Target => D3D12_BARRIER_LAYOUT_RENDER_TARGET,
        Layout::Depth => D3D12_BARRIER_LAYOUT_DEPTH_STENCIL_WRITE,
        // (The one layout in which depth is tested and shaders read it. There are no draws elsewhere.)
        Layout::DepthRead => D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_GENERIC_READ,
    }
}

/// A 2D texture's shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureDesc {
    pub width: u32,
    pub height: u32,
    pub levels: u16,
    pub slices: u16,
    pub format: DXGI_FORMAT,
    pub flags: D3D12_RESOURCE_FLAGS,
    /// What a target is cleared to, where that is known: clears to it are the quick ones.
    pub clear: Option<ClearTo>,
}

/// What a target is cleared to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClearTo {
    Colour([f32; 4]),
    Depth(f32),
}

impl TextureDesc {
    /// One level and one slice, read by shaders and by copies alone.
    pub fn plain(width: u32, height: u32, format: DXGI_FORMAT) -> TextureDesc {
        TextureDesc {
            width,
            height,
            levels: 1,
            slices: 1,
            format,
            flags: D3D12_RESOURCE_FLAG_NONE,
            clear: None,
        }
    }

    pub fn shape(&self) -> Shape {
        let stencil = [
            DXGI_FORMAT_D24_UNORM_S8_UINT,
            DXGI_FORMAT_D32_FLOAT_S8X24_UINT,
            DXGI_FORMAT_R24G8_TYPELESS,
            DXGI_FORMAT_R32G8X24_TYPELESS,
        ];
        Shape {
            levels: self.levels,
            slices: self.slices,
            planes: 1 + u8::from(stencil.contains(&self.format)),
        }
    }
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
            DepthOrArraySize: desc.slices,
            MipLevels: desc.levels,
            Format: desc.format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Flags: desc.flags,
            ..Default::default()
        };
        let clear = desc.clear.map(|to| D3D12_CLEAR_VALUE {
            Format: desc.format,
            Anonymous: match to {
                ClearTo::Colour(colour) => D3D12_CLEAR_VALUE_0 { Color: colour },
                ClearTo::Depth(depth) => D3D12_CLEAR_VALUE_0 {
                    DepthStencil: D3D12_DEPTH_STENCIL_VALUE {
                        Depth: depth,
                        Stencil: 0,
                    },
                },
            },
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
    pub at: CardAddress,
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
        Buffer::in_heap(card, &heap(memory), bytes, flags)
    }

    pub(crate) fn in_heap(
        card: &Card,
        heap: &D3D12_HEAP_PROPERTIES,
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
                heap,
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
        // SAFETY: a plain query.
        let at = CardAddress(unsafe { raw.GetGPUVirtualAddress() });
        Ok(Buffer { raw, at, bytes })
    }

    /// Fills the beginning of a buffer the processor writes, which the card does not use yet.
    pub fn write(&self, bytes: &[u8]) -> Result<(), CardError> {
        assert!(bytes.len() as u64 <= self.bytes);
        let mut to = std::ptr::null_mut();
        // SAFETY: the buffer is at least as long as what is copied; it is unmapped behind it.
        unsafe {
            self.raw
                .Map(0, Some(&D3D12_RANGE::default()), Some(&mut to))
                .map_err(refused("a buffer to write"))?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), to.cast::<u8>(), bytes.len());
            self.raw.Unmap(0, None);
        }
        Ok(())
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

pub(crate) fn heap(kind: D3D12_HEAP_TYPE) -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: kind,
        ..Default::default()
    }
}

pub(crate) fn missing(what: &'static str) -> CardError {
    CardError::Refused {
        what,
        error: windows::core::Error::empty(),
    }
}
