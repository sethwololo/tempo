//! The memory a frame's constants and tables are written to: one buffer the processor writes and the
//! card reads, dealt out by `core::Ring`.

use std::sync::{Mutex, PoisonError};

use windows::Win32::Graphics::Direct3D12::*;

use super::{Buffer, Card, CardError, name, refused};
use crate::core::{CardAddress, Frame, GRAIN, Page, Ring};

/// What a recorder takes at a time: enough for some hundred draws.
pub const PAGE: u64 = 64 << 10;

/// Where memory that the processor writes and the card reads lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    /// On the card, which the processor writes in place (Resizable BAR).
    OnCard,
    /// Beside the processor; the card reads it over the bus.
    OverBus,
}

impl Written {
    /// The best this card has.
    pub fn best(card: &Card) -> Written {
        if card.features.writes_in_place {
            Written::OnCard
        } else {
            Written::OverBus
        }
    }

    pub(crate) fn heap(self) -> D3D12_HEAP_TYPE {
        match self {
            Written::OnCard => D3D12_HEAP_TYPE_GPU_UPLOAD,
            Written::OverBus => D3D12_HEAP_TYPE_UPLOAD,
        }
    }
}

/// The memory of the frames.
pub struct FrameMemory {
    pub buffer: Buffer,
    /// Where the processor writes it.
    bytes: *mut u8,
    ring: Mutex<Ring>,
}

// SAFETY: the pointer is to memory that stays mapped as long as the buffer lives, and each piece of
// it is written by the one owner of the page it is in (`Self::put`).
unsafe impl Send for FrameMemory {}
// SAFETY: as above.
unsafe impl Sync for FrameMemory {}

/// Bytes that were put into the frames' memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Put {
    /// Where the card finds them.
    pub at: CardAddress,
    /// Where they lie in the memory's buffer.
    pub offset: u64,
}

impl FrameMemory {
    pub fn new(card: &Card, written: Written, bytes: u64) -> Result<FrameMemory, CardError> {
        let buffer = Buffer::new(card, written.heap(), bytes, D3D12_RESOURCE_FLAG_NONE)?;
        name(&buffer.raw, "the frames' memory");
        let mut at = std::ptr::null_mut();
        // SAFETY: a buffer the processor may write; it stays mapped.
        unsafe {
            buffer
                .raw
                .Map(0, Some(&D3D12_RANGE::default()), Some(&mut at))
        }
        .map_err(refused("the frames' memory for the processor"))?;
        Ok(FrameMemory {
            ring: Mutex::new(Ring::new(bytes)),
            buffer,
            bytes: at.cast(),
        })
    }

    fn ring(&self) -> std::sync::MutexGuard<'_, Ring> {
        self.ring.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Puts `bytes` into the frames' memory from a multiple of `align` on, for a list that began in
    /// `frame`: into the recorder's page, into a new one if they do not fit there, or into a piece
    /// of their own if no page would hold them. `None` where the memory is all in use.
    pub fn put(&self, page: &mut Page, frame: Frame, bytes: &[u8], align: u64) -> Option<Put> {
        let len = bytes.len() as u64;
        let align = align.clamp(1, GRAIN);
        let offset = match page.take(len, align) {
            Some(offset) => offset,
            None if len > PAGE / 4 => self.ring().take(len, frame)?,
            None => {
                *page = Page::new(self.ring().take(PAGE, frame)?, PAGE);
                page.take(len, align)?
            }
        };
        debug_assert!(offset + len <= self.buffer.bytes);
        // SAFETY: the ring gave the piece to this caller alone, inside the buffer, and gives it to
        // nobody else before the card is through with the frame.
        unsafe {
            std::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                self.bytes.add(offset as usize),
                bytes.len(),
            );
        }
        Some(Put {
            at: self.buffer.at.plus(offset),
            offset,
        })
    }

    /// The frames up to `over` are over: what was put for them can be written again.
    pub fn give_back(&self, over: Frame) {
        self.ring().give_back(over);
    }

    /// The most that was in use at once, and all there is.
    pub fn most(&self) -> (u64, u64) {
        let ring = self.ring();
        (ring.most(), ring.bytes())
    }
}
