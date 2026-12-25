//! Views of the textures that are drawn to. The processor reads them while it records, so they
//! are in heaps of their own, and one that is written anew changes nothing that was recorded.

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

use super::{Card, CardError, Texture, refused};
use crate::core::{Parts, TargetPlace};

/// What the targets of a heap hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetKind {
    Colour,
    Depth,
}

/// A heap of target views.
pub struct TargetViews {
    heap: ID3D12DescriptorHeap,
    kind: TargetKind,
    step: usize,
    count: u32,
}

impl TargetViews {
    pub fn new(card: &Card, kind: TargetKind, count: u32) -> Result<TargetViews, CardError> {
        let heap = match kind {
            TargetKind::Colour => D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
            TargetKind::Depth => D3D12_DESCRIPTOR_HEAP_TYPE_DSV,
        };
        let desc = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: heap,
            NumDescriptors: count,
            ..Default::default()
        };
        // SAFETY: a plain creation and a plain query.
        unsafe {
            Ok(TargetViews {
                heap: card
                    .device
                    .CreateDescriptorHeap(&desc)
                    .map_err(refused("a heap for target views"))?,
                kind,
                step: card.device.GetDescriptorHandleIncrementSize(heap) as usize,
                count,
            })
        }
    }

    pub fn count(&self) -> u32 {
        self.count
    }

    pub fn place(&self, at: u32) -> TargetPlace {
        assert!(at < self.count, "place {at} of {}", self.count);
        // SAFETY: a plain query.
        let first = unsafe { self.heap.GetCPUDescriptorHandleForHeapStart() };
        TargetPlace(first.ptr + at as usize * self.step)
    }

    /// Writes the view of one level of some slices of a texture into place `at`.
    pub fn write(
        &self,
        card: &Card,
        at: u32,
        texture: &Texture,
        format: DXGI_FORMAT,
        parts: Parts,
    ) -> TargetPlace {
        let place = self.place(at);
        let to = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: place.0 };
        let (level, first, count) = (parts.level.into(), parts.slice.into(), parts.slices.into());
        // SAFETY: a place inside the heap; the texture and the descriptions live through the call.
        unsafe {
            match self.kind {
                TargetKind::Colour => {
                    let desc = D3D12_RENDER_TARGET_VIEW_DESC {
                        Format: format,
                        ViewDimension: D3D12_RTV_DIMENSION_TEXTURE2DARRAY,
                        Anonymous: D3D12_RENDER_TARGET_VIEW_DESC_0 {
                            Texture2DArray: D3D12_TEX2D_ARRAY_RTV {
                                MipSlice: level,
                                FirstArraySlice: first,
                                ArraySize: count,
                                PlaneSlice: 0,
                            },
                        },
                    };
                    card.device
                        .CreateRenderTargetView(&texture.raw, Some(&desc), to);
                }
                TargetKind::Depth => {
                    let desc = D3D12_DEPTH_STENCIL_VIEW_DESC {
                        Format: format,
                        ViewDimension: D3D12_DSV_DIMENSION_TEXTURE2DARRAY,
                        Flags: D3D12_DSV_FLAG_NONE,
                        Anonymous: D3D12_DEPTH_STENCIL_VIEW_DESC_0 {
                            Texture2DArray: D3D12_TEX2D_ARRAY_DSV {
                                MipSlice: level,
                                FirstArraySlice: first,
                                ArraySize: count,
                            },
                        },
                    };
                    card.device
                        .CreateDepthStencilView(&texture.raw, Some(&desc), to);
                }
            }
        }
        place
    }
}
