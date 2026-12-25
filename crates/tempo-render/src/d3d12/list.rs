//! A command list whose type says whether it is open: recording into a closed one, or submitting
//! an open one, does not compile.

use std::marker::PhantomData;
use std::ops::Range;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R16_UINT, DXGI_FORMAT_R32_UINT};

use super::resource::{Buffer, Texture, api_layout, texture_side};
use super::{Card, CardError, Pipeline, QueueKind, Signature, ViewHeap, refused};
use crate::core::{Argument, Constants, Set, TargetPlace, Targets, Use, Which};

/// An open list.
pub enum Recording {}
/// A list that is closed and can be submitted once.
pub enum Closed {}

/// A command list and the memory its commands are in.
pub struct List<S> {
    pub(crate) raw: ID3D12GraphicsCommandList7,
    memory: ID3D12CommandAllocator,
    kind: QueueKind,
    /// Room for a call's barriers, kept so that none is asked for while recording.
    barriers: Vec<D3D12_TEXTURE_BARRIER>,
    state: PhantomData<S>,
}

/// Whether arguments are for draws or for dispatches: a list keeps the two apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    Draws,
    Dispatches,
}

impl<S> List<S> {
    fn into_state<T>(self) -> List<T> {
        List {
            raw: self.raw,
            memory: self.memory,
            kind: self.kind,
            barriers: self.barriers,
            state: PhantomData,
        }
    }

    pub fn kind(&self) -> QueueKind {
        self.kind
    }
}

impl List<Closed> {
    /// Opens the list anew over what it held.
    ///
    /// # Safety
    /// The card is through with it.
    pub(crate) unsafe fn open_again(self) -> Result<List<Recording>, CardError> {
        // SAFETY: the list is closed, by its type, and not in use, by the caller's word.
        unsafe {
            self.memory
                .Reset()
                .map_err(refused("the memory of a command list, again"))?;
            self.raw
                .Reset(&self.memory, None)
                .map_err(refused("a command list, again"))?;
        }
        Ok(self.into_state())
    }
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
                kind,
                barriers: Vec::new(),
                state: PhantomData,
            })
        }
    }

    /// Ends the recording.
    pub fn close(self) -> Result<List<Closed>, CardError> {
        // SAFETY: the list is open, by its type.
        unsafe { self.raw.Close() }.map_err(refused("the end of a command list"))?;
        Ok(self.into_state())
    }

    /// The views the programs of this list find by their slots.
    pub fn views(&mut self, heap: &ViewHeap) {
        // SAFETY: an open list and a live heap that shaders see.
        unsafe { self.raw.SetDescriptorHeaps(&[Some(heap.raw.clone())]) };
    }

    /// Barriers: of each texture, which parts, what was done with them and what is done next.
    pub fn change<'t>(
        &mut self,
        changes: impl IntoIterator<Item = (&'t Texture, Which, Use, Use)>,
    ) {
        self.barriers.clear();
        self.barriers
            .extend(changes.into_iter().map(|(texture, which, from, to)| {
                let (before, after) = (texture_side(from), texture_side(to));
                D3D12_TEXTURE_BARRIER {
                    SyncBefore: before.sync,
                    SyncAfter: after.sync,
                    AccessBefore: before.access,
                    AccessAfter: after.access,
                    LayoutBefore: api_layout(from.layout()),
                    LayoutAfter: api_layout(to.layout()),
                    pResource: borrowed(&texture.raw),
                    Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE {
                        IndexOrFirstMipLevel: match which {
                            Which::All => u32::MAX,
                            Which::One(part) => part,
                        },
                        ..Default::default()
                    },
                    Flags: D3D12_TEXTURE_BARRIER_FLAG_NONE,
                }
            }));
        if self.barriers.is_empty() {
            return;
        }
        let group = D3D12_BARRIER_GROUP {
            Type: D3D12_BARRIER_TYPE_TEXTURE,
            NumBarriers: self.barriers.len() as u32,
            Anonymous: D3D12_BARRIER_GROUP_0 {
                pTextureBarriers: self.barriers.as_ptr(),
            },
        };
        // SAFETY: an open list; the group and its barriers live through the call.
        unsafe { self.raw.Barrier(&[group]) };
    }

    /// All that was written to memory before, by anybody, is over and seen by all that comes
    /// behind: the engine's own barriers name no buffer.
    pub fn memory(&mut self) {
        let barrier = D3D12_GLOBAL_BARRIER {
            SyncBefore: D3D12_BARRIER_SYNC_ALL,
            SyncAfter: D3D12_BARRIER_SYNC_ALL,
            AccessBefore: D3D12_BARRIER_ACCESS_COMMON,
            AccessAfter: D3D12_BARRIER_ACCESS_COMMON,
        };
        let group = D3D12_BARRIER_GROUP {
            Type: D3D12_BARRIER_TYPE_GLOBAL,
            NumBarriers: 1,
            Anonymous: D3D12_BARRIER_GROUP_0 {
                pGlobalBarriers: &barrier,
            },
        };
        // SAFETY: as for textures.
        unsafe { self.raw.Barrier(&[group]) };
    }

    /// Fills a target, which is in use as one, with one colour.
    pub fn clear(&mut self, target: TargetPlace, colour: [f32; 4]) {
        let place = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: target.0 };
        // SAFETY: an open list and a target view that is read during the call.
        unsafe { self.raw.ClearRenderTargetView(place, &colour, None) };
    }

    /// Sets all of a target's depth, which is in use as one.
    pub fn clear_depth(&mut self, target: TargetPlace, depth: f32) {
        let place = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: target.0 };
        // SAFETY: as above.
        unsafe {
            self.raw
                .ClearDepthStencilView(place, D3D12_CLEAR_FLAG_DEPTH, depth, 0, None);
        }
    }

    /// Copies the first part of a texture that is being read into a buffer, row by row, each row at
    /// a multiple of 256 bytes.
    pub fn copy_rows(&mut self, from: &Texture, to: &Buffer) {
        let (texture, rows) = (first_part(from), rows_of(to, from));
        // SAFETY: an open list; both places live through the call.
        unsafe { self.raw.CopyTextureRegion(&rows, 0, 0, 0, &texture, None) };
    }

    /// The other way round: fills the first part of a texture that is being copied to.
    pub fn fill_rows(&mut self, to: &Texture, from: &Buffer) {
        let (texture, rows) = (first_part(to), rows_of(from, to));
        // SAFETY: as above.
        unsafe { self.raw.CopyTextureRegion(&texture, 0, 0, 0, &rows, None) };
    }

    /// Copies the first `bytes` of a buffer.
    pub fn copy_bytes(&mut self, from: &Buffer, to: &Buffer, bytes: u64) {
        self.copy_part((from, 0), (to, 0), bytes);
    }

    /// Copies `bytes` from an offset of one buffer to an offset of another, or of the same where
    /// the two parts do not touch.
    pub fn copy_part(&mut self, from: (&Buffer, u64), to: (&Buffer, u64), bytes: u64) {
        debug_assert!(from.1 + bytes <= from.0.bytes && to.1 + bytes <= to.0.bytes);
        // SAFETY: an open list and two live buffers.
        unsafe {
            self.raw
                .CopyBufferRegion(&to.0.raw, to.1, &from.0.raw, from.1, bytes);
        };
    }

    /// Carries out one word of a draw's state. The pipeline's own object is `pipeline`.
    pub fn set(&mut self, set: Set, pipeline: &Pipeline) {
        // SAFETY: an open list; what each call is pointed at lives through it.
        unsafe {
            match set {
                Set::Pipeline(_) => self.raw.SetPipelineState(&pipeline.raw),
                Set::Topology(topology) => self.raw.IASetPrimitiveTopology(topology),
                Set::Indices(indices) => {
                    let view = D3D12_INDEX_BUFFER_VIEW {
                        BufferLocation: indices.at.0,
                        SizeInBytes: indices.bytes,
                        Format: if indices.wide {
                            DXGI_FORMAT_R32_UINT
                        } else {
                            DXGI_FORMAT_R16_UINT
                        },
                    };
                    self.raw.IASetIndexBuffer(Some(&view));
                }
                Set::Targets(targets) => self.set_targets(&targets),
                Set::Viewport(v) => self.raw.RSSetViewports(&[D3D12_VIEWPORT {
                    TopLeftX: v.x,
                    TopLeftY: v.y,
                    Width: v.width,
                    Height: v.height,
                    MinDepth: v.nearest,
                    MaxDepth: v.farthest,
                }]),
                Set::Scissor(s) => self.raw.RSSetScissorRects(&[RECT {
                    left: s.left,
                    top: s.top,
                    right: s.right,
                    bottom: s.bottom,
                }]),
                Set::Blend(factor) => self.raw.OMSetBlendFactor(Some(&factor)),
                Set::Stencil(reference) => self.raw.OMSetStencilRef(reference),
            }
        }
    }

    /// (The colours are a row without gaps.)
    fn set_targets(&mut self, targets: &Targets) {
        let mut places = [D3D12_CPU_DESCRIPTOR_HANDLE::default(); 8];
        let mut count = 0;
        for (place, target) in places.iter_mut().zip(&targets.colours) {
            let Some(target) = target else { break };
            place.ptr = target.0;
            count += 1;
        }
        let depth = targets
            .depth
            .map(|d| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: d.0 });
        // SAFETY: an open list; the places are read during the call.
        unsafe {
            self.raw.OMSetRenderTargets(
                count,
                (count > 0).then_some(places.as_ptr()),
                false,
                depth.as_ref().map(std::ptr::from_ref),
            );
        }
    }

    /// The signature by which the next arguments are given.
    pub fn signature(&mut self, work: Work, signature: &Signature) {
        // SAFETY: an open list and a live signature.
        unsafe {
            match work {
                Work::Draws => self.raw.SetGraphicsRootSignature(&signature.raw),
                Work::Dispatches => self.raw.SetComputeRootSignature(&signature.raw),
            }
        }
    }

    pub fn constants(&mut self, work: Work, run: Constants<'_>) {
        let (count, values) = (run.values.len() as u32, run.values.as_ptr().cast());
        // SAFETY: an open list; the values are read during the call.
        unsafe {
            match work {
                Work::Draws => {
                    self.raw
                        .SetGraphicsRoot32BitConstants(run.param, count, values, run.first);
                }
                Work::Dispatches => {
                    self.raw
                        .SetComputeRoot32BitConstants(run.param, count, values, run.first);
                }
            }
        }
    }

    /// Gives parameter `param`, which `signature` has as an address or a table, its argument.
    pub fn argument(
        &mut self,
        work: Work,
        signature: &Signature,
        heap: &ViewHeap,
        param: u32,
        argument: Argument,
    ) {
        use super::ParamKind::*;
        let kind = signature.params[param as usize].kind;
        // SAFETY: an open list; what lies at an address is the caller's word, as for any draw.
        unsafe {
            match (argument, kind, work) {
                (Argument::Table(slot), ReadTable | WrittenTable, Work::Draws) => self
                    .raw
                    .SetGraphicsRootDescriptorTable(param, heap.on_card(slot)),
                (Argument::Table(slot), ReadTable | WrittenTable, Work::Dispatches) => self
                    .raw
                    .SetComputeRootDescriptorTable(param, heap.on_card(slot)),
                (Argument::Address(at), ConstantView, Work::Draws) => {
                    self.raw.SetGraphicsRootConstantBufferView(param, at.0);
                }
                (Argument::Address(at), ConstantView, Work::Dispatches) => {
                    self.raw.SetComputeRootConstantBufferView(param, at.0);
                }
                (Argument::Address(at), ReadView, Work::Draws) => {
                    self.raw.SetGraphicsRootShaderResourceView(param, at.0);
                }
                (Argument::Address(at), ReadView, Work::Dispatches) => {
                    self.raw.SetComputeRootShaderResourceView(param, at.0);
                }
                (Argument::Address(at), WrittenView, Work::Draws) => {
                    self.raw.SetGraphicsRootUnorderedAccessView(param, at.0);
                }
                (Argument::Address(at), WrittenView, Work::Dispatches) => {
                    self.raw.SetComputeRootUnorderedAccessView(param, at.0);
                }
                (_, kind, _) => debug_assert!(false, "{argument:?} for {kind:?}"),
            }
        }
    }

    pub fn draw(&mut self, vertices: Range<u32>, instances: Range<u32>) {
        // SAFETY: an open list.
        unsafe {
            self.raw.DrawInstanced(
                vertices.len() as u32,
                instances.len() as u32,
                vertices.start,
                instances.start,
            );
        }
    }

    pub fn draw_indexed(&mut self, indices: Range<u32>, base: i32, instances: Range<u32>) {
        // SAFETY: an open list.
        unsafe {
            self.raw.DrawIndexedInstanced(
                indices.len() as u32,
                instances.len() as u32,
                indices.start,
                base,
                instances.start,
            );
        }
    }

    pub fn draw_mesh(&mut self, groups: [u32; 3]) {
        let [x, y, z] = groups;
        // SAFETY: an open list.
        unsafe { self.raw.DispatchMesh(x, y, z) };
    }

    pub fn dispatch(&mut self, groups: [u32; 3]) {
        let [x, y, z] = groups;
        // SAFETY: an open list.
        unsafe { self.raw.Dispatch(x, y, z) };
    }
}

fn first_part(texture: &Texture) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: borrowed(&texture.raw),
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: 0,
        },
    }
}

fn rows_of(buffer: &Buffer, texture: &Texture) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: borrowed(&buffer.raw),
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            PlacedFootprint: texture.rows(),
        },
    }
}

/// A pointer for a structure of the API's that takes one without counting it: the structure is
/// gone before the object can be.
fn borrowed(resource: &ID3D12Resource) -> std::mem::ManuallyDrop<Option<ID3D12Resource>> {
    // SAFETY: an interface pointer is one pointer; the copy is never released (`ManuallyDrop`).
    unsafe { std::mem::transmute_copy(resource) }
}
