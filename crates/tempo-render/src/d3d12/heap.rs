//! The heap of views the programs index. What stands in a slot is written when it changes, not at
//! each draw (docs/notes/native-renderer.md, rule 1; `core::Views` says what belongs where).

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::{Buffer, Card, CardError, Texture, refused};
use crate::core::{HeapPlan, Parts, ViewSlot};

/// What a slot shows.
pub enum View<'r> {
    /// Nothing: reads give zeros, writes go nowhere.
    Null,
    /// `bytes` of a buffer from `first` on (a multiple of 16), as plain bytes.
    Bytes {
        of: &'r Buffer,
        first: u64,
        bytes: u64,
        written: bool,
    },
    /// Some levels and slices of a texture, as `format`. One a shader writes has one level.
    Texels {
        of: &'r Texture,
        format: DXGI_FORMAT,
        parts: Parts,
        written: bool,
    },
}

/// The view heap of a run.
pub struct ViewHeap {
    pub(crate) raw: ID3D12DescriptorHeap,
    pub plan: HeapPlan,
    on_processor: usize,
    on_card: u64,
    step: u32,
}

impl ViewHeap {
    /// A heap whose every slot is null.
    pub fn new(card: &Card, plan: HeapPlan) -> Result<ViewHeap, CardError> {
        let (raw, step) = heap(card, plan.all, D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE)?;
        // SAFETY: plain queries.
        let (on_processor, on_card) = unsafe {
            (
                raw.GetCPUDescriptorHandleForHeapStart().ptr,
                raw.GetGPUDescriptorHandleForHeapStart().ptr,
            )
        };
        let this = ViewHeap {
            raw,
            plan,
            on_processor,
            on_card,
            step,
        };
        this.empty(card)?;
        Ok(this)
    }

    /// Makes every slot null, from a piece that is written once and copied.
    fn empty(&self, card: &Card) -> Result<(), CardError> {
        let piece = 4096.min(self.plan.all);
        let (nulls, _) = heap(card, piece, D3D12_DESCRIPTOR_HEAP_FLAG_NONE)?;
        // SAFETY: a plain query.
        let from = unsafe { nulls.GetCPUDescriptorHandleForHeapStart() };
        for n in 0..piece {
            let place = D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: from.ptr + (n * self.step) as usize,
            };
            // SAFETY: a place inside the piece.
            unsafe { write(card, place, &View::Null) };
        }
        for first in (0..self.plan.all).step_by(piece as usize) {
            // SAFETY: both ranges are inside their heaps, and no list uses this one yet.
            unsafe {
                card.device.CopyDescriptorsSimple(
                    piece.min(self.plan.all - first),
                    self.place(ViewSlot(first)),
                    from,
                    D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                );
            }
        }
        Ok(())
    }

    fn place(&self, slot: ViewSlot) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        assert!(slot.0 < self.plan.all, "{slot} of {}", self.plan.all);
        D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: self.on_processor + slot.0 as usize * self.step as usize,
        }
    }

    /// Where a table that begins at `slot` is, for a list.
    pub(crate) fn on_card(&self, slot: ViewSlot) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        D3D12_GPU_DESCRIPTOR_HANDLE {
            ptr: self.on_card + u64::from(slot.0) * u64::from(self.step),
        }
    }

    /// Writes what `slot` shows. Two threads do not write one slot at once, and no list the card
    /// still runs reads it: both are the caller's to see to.
    pub fn write(&self, card: &Card, slot: ViewSlot, view: &View<'_>) {
        // SAFETY: a place inside the heap; the view's object lives through the call.
        unsafe { write(card, self.place(slot), view) };
    }
}

fn heap(
    card: &Card,
    count: u32,
    flags: D3D12_DESCRIPTOR_HEAP_FLAGS,
) -> Result<(ID3D12DescriptorHeap, u32), CardError> {
    let desc = D3D12_DESCRIPTOR_HEAP_DESC {
        Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        NumDescriptors: count,
        Flags: flags,
        ..Default::default()
    };
    // SAFETY: a plain creation and a plain query.
    unsafe {
        let raw = card
            .device
            .CreateDescriptorHeap(&desc)
            .map_err(refused("a heap for views"))?;
        let step = card
            .device
            .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        Ok((raw, step))
    }
}

/// # Safety
/// `place` is inside a live heap of views.
unsafe fn write(card: &Card, place: D3D12_CPU_DESCRIPTOR_HANDLE, view: &View<'_>) {
    let device = &card.device;
    // SAFETY: the descriptions live through the calls, the place is good by the caller's word.
    unsafe {
        match *view {
            View::Null => {
                let desc = read_bytes(0, 0);
                device.CreateShaderResourceView(None, Some(&desc), place);
            }
            View::Bytes {
                of,
                first,
                bytes,
                written: false,
            } => {
                let desc = read_bytes(first, bytes);
                device.CreateShaderResourceView(&of.raw, Some(&desc), place);
            }
            View::Bytes {
                of,
                first,
                bytes,
                written: true,
            } => {
                let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_TYPELESS,
                    ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                    Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Buffer: D3D12_BUFFER_UAV {
                            FirstElement: first / 4,
                            NumElements: (bytes / 4) as u32,
                            Flags: D3D12_BUFFER_UAV_FLAG_RAW,
                            ..Default::default()
                        },
                    },
                };
                device.CreateUnorderedAccessView(&of.raw, None, Some(&desc), place);
            }
            View::Texels {
                of,
                format,
                parts,
                written: false,
            } => {
                let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2DARRAY,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                        Texture2DArray: D3D12_TEX2D_ARRAY_SRV {
                            MostDetailedMip: parts.level.into(),
                            MipLevels: parts.levels.into(),
                            FirstArraySlice: parts.slice.into(),
                            ArraySize: parts.slices.into(),
                            PlaneSlice: parts.plane.into(),
                            ResourceMinLODClamp: 0.0,
                        },
                    },
                };
                device.CreateShaderResourceView(&of.raw, Some(&desc), place);
            }
            View::Texels {
                of,
                format,
                parts,
                written: true,
            } => {
                let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2DARRAY,
                    Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Texture2DArray: D3D12_TEX2D_ARRAY_UAV {
                            MipSlice: parts.level.into(),
                            FirstArraySlice: parts.slice.into(),
                            ArraySize: parts.slices.into(),
                            PlaneSlice: parts.plane.into(),
                        },
                    },
                };
                device.CreateUnorderedAccessView(&of.raw, None, Some(&desc), place);
            }
        }
    }
}

fn read_bytes(first: u64, bytes: u64) -> D3D12_SHADER_RESOURCE_VIEW_DESC {
    debug_assert!(first.is_multiple_of(16), "a view of bytes begins on 16");
    D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R32_TYPELESS,
        ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Buffer: D3D12_BUFFER_SRV {
                FirstElement: first / 4,
                NumElements: (bytes / 4) as u32,
                StructureByteStride: 0,
                Flags: D3D12_BUFFER_SRV_FLAG_RAW,
            },
        },
    }
}
