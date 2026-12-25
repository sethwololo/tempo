//! Views of the textures that are drawn to. The processor reads them while it records, so they
//! are in a heap of its own.

use windows::Win32::Graphics::Direct3D12::*;

use super::{Card, CardError, Texture, refused};

/// A heap of target views.
pub struct TargetViews {
    heap: ID3D12DescriptorHeap,
    step: usize,
    count: u32,
}

impl TargetViews {
    pub fn new(card: &Card, count: u32) -> Result<TargetViews, CardError> {
        let desc = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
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
                step: card
                    .device
                    .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV)
                    as usize,
                count,
            })
        }
    }

    /// Writes the view of a texture into place `at`.
    pub fn write(
        &mut self,
        card: &Card,
        at: u32,
        texture: &Texture,
    ) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        assert!(at < self.count, "place {at} of {}", self.count);
        // SAFETY: a place inside the heap; the texture lives through the call.
        unsafe {
            let mut place = self.heap.GetCPUDescriptorHandleForHeapStart();
            place.ptr += at as usize * self.step;
            card.device
                .CreateRenderTargetView(&texture.raw, None, place);
            place
        }
    }
}
