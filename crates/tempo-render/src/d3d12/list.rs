//! A command list whose type says whether it is open: recording into a closed one, or submitting
//! an open one, does not compile.

use std::marker::PhantomData;

use windows::Win32::Graphics::Direct3D12::*;

use super::resource::{Access, Buffer, Layout, Texture};
use super::{Card, CardError, QueueKind, refused};

/// An open list.
pub enum Recording {}
/// A list that is closed and can be submitted once.
pub enum Closed {}

/// A command list and the memory its commands are in.
pub struct List<S> {
    pub(crate) raw: ID3D12GraphicsCommandList7,
    pub(crate) memory: ID3D12CommandAllocator,
    state: PhantomData<S>,
}

impl List<Recording> {
    /// A new open list for queues of `kind`.
    pub fn new(card: &Card, kind: QueueKind) -> Result<List<Recording>, CardError> {
        // SAFETY: plain creations on a live device.
        unsafe {
            let memory: ID3D12CommandAllocator = card
                .device
                .CreateCommandAllocator(kind.api())
                .map_err(refused("memory for a command list"))?;
            let raw = card
                .device
                .CreateCommandList(0, kind.api(), &memory, None)
                .map_err(refused("a command list"))?;
            Ok(List {
                raw,
                memory,
                state: PhantomData,
            })
        }
    }

    /// Ends the recording.
    pub fn close(self) -> Result<List<Closed>, CardError> {
        // SAFETY: the list is open, by its type.
        unsafe { self.raw.Close() }.map_err(refused("the end of a command list"))?;
        Ok(List {
            raw: self.raw,
            memory: self.memory,
            state: PhantomData,
        })
    }

    /// Takes every part of a texture from one layout to another; what was done in the first is
    /// over before what is done in the second begins.
    pub fn change(&mut self, texture: &Texture, from: Layout, to: Layout) {
        let (before, after) = (from.uses(), to.uses());
        let barrier = D3D12_TEXTURE_BARRIER {
            SyncBefore: before.sync,
            SyncAfter: after.sync,
            AccessBefore: before.access,
            AccessAfter: after.access,
            LayoutBefore: from.api(),
            LayoutAfter: to.api(),
            pResource: borrowed(&texture.raw),
            Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE {
                IndexOrFirstMipLevel: u32::MAX,
                ..Default::default()
            },
            Flags: D3D12_TEXTURE_BARRIER_FLAG_NONE,
        };
        let group = D3D12_BARRIER_GROUP {
            Type: D3D12_BARRIER_TYPE_TEXTURE,
            NumBarriers: 1,
            Anonymous: D3D12_BARRIER_GROUP_0 {
                pTextureBarriers: &barrier,
            },
        };
        // SAFETY: an open list; the group and its barrier live through the call.
        unsafe { self.raw.Barrier(&[group]) };
    }

    /// Fills a target, which is in [`Layout::Target`], with one colour.
    pub fn clear(&mut self, target: D3D12_CPU_DESCRIPTOR_HANDLE, colour: [f32; 4]) {
        // SAFETY: an open list and a target view that is read during the call.
        unsafe { self.raw.ClearRenderTargetView(target, &colour, None) };
    }

    /// Copies the first level of a texture, which is in [`Layout::Common`], into a buffer, row by
    /// row, each row at a multiple of 256 bytes.
    pub fn copy_rows(&mut self, from: &Texture, to: &Buffer) {
        let source = D3D12_TEXTURE_COPY_LOCATION {
            pResource: borrowed(&from.raw),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: 0,
            },
        };
        let target = D3D12_TEXTURE_COPY_LOCATION {
            pResource: borrowed(&to.raw),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: from.rows(),
            },
        };
        // SAFETY: an open list; both places live through the call.
        unsafe { self.raw.CopyTextureRegion(&target, 0, 0, 0, &source, None) };
    }

    /// What was done to a buffer as `from` is over, and seen, before it is used as `to`.
    pub fn buffer(&mut self, buffer: &Buffer, from: Access, to: Access) {
        let (before, after) = (from.uses(), to.uses());
        let barrier = D3D12_BUFFER_BARRIER {
            SyncBefore: before.sync,
            SyncAfter: after.sync,
            AccessBefore: before.access,
            AccessAfter: after.access,
            pResource: borrowed(&buffer.raw),
            Offset: 0,
            Size: u64::MAX,
        };
        let group = D3D12_BARRIER_GROUP {
            Type: D3D12_BARRIER_TYPE_BUFFER,
            NumBarriers: 1,
            Anonymous: D3D12_BARRIER_GROUP_0 {
                pBufferBarriers: &barrier,
            },
        };
        // SAFETY: as for a texture's.
        unsafe { self.raw.Barrier(&[group]) };
    }
}

/// A pointer for a structure of the API's that takes one without counting it: the structure is
/// gone before the object can be.
fn borrowed(resource: &ID3D12Resource) -> std::mem::ManuallyDrop<Option<ID3D12Resource>> {
    // SAFETY: an interface pointer is one pointer; the copy is never released (`ManuallyDrop`).
    unsafe { std::mem::transmute_copy(resource) }
}
