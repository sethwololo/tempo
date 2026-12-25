//! The memory a frame's constants and tables are written to: one buffer the processor writes and the
//! card reads, dealt out by `core::Pages`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use windows::Win32::Graphics::Direct3D12::*;

use super::resource::heap;
use super::{Buffer, Card, CardError, name, refused};
use crate::core::{CardAddress, GRAIN, ListMemory, PAGE, Pages, Run};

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

    /// The memory's heap. The card copies into it, too (`Recorder::whole`), which an upload heap
    /// forbids: over the bus it is one of the same memory that does not.
    fn heap(self) -> D3D12_HEAP_PROPERTIES {
        match self {
            Written::OnCard => heap(D3D12_HEAP_TYPE_GPU_UPLOAD),
            Written::OverBus => D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_CUSTOM,
                CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE,
                MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
                ..Default::default()
            },
        }
    }
}

/// The memory of the frames.
pub struct FrameMemory {
    pub buffer: Buffer,
    /// Where the processor writes it.
    bytes: *mut u8,
    pages: Mutex<Pages>,
    /// Somebody asked for pages and there were none.
    ran_out: AtomicBool,
}

// SAFETY: the pointer is to memory that stays mapped as long as the buffer lives, and each piece of
// it is written by the list whose page it is in (`Self::put`).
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
        let buffer = Buffer::in_heap(card, &written.heap(), bytes, D3D12_RESOURCE_FLAG_NONE)?;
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
            pages: Mutex::new(Pages::new(bytes)),
            ran_out: AtomicBool::new(false),
            buffer,
            bytes: at.cast(),
        })
    }

    fn pages(&self) -> std::sync::MutexGuard<'_, Pages> {
        self.pages.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Puts `bytes` into the memory of a list, from a multiple of `align` on: into its page, into a
    /// new one if they do not fit there, or into pages of their own if they are many. `None` where
    /// there are no such pages.
    pub fn put(&self, list: &mut ListMemory, bytes: &[u8], align: u64) -> Option<Put> {
        let len = bytes.len() as u64;
        let align = align.clamp(1, GRAIN);
        let offset = match list.take(len, align) {
            Some(offset) => offset,
            None => {
                let Some(run) = self.pages().take(len) else {
                    self.ran_out.store(true, Ordering::Relaxed);
                    return None;
                };
                let at = run.at();
                if len > PAGE / 4 {
                    list.keep(run);
                    at
                } else {
                    list.go_on_in(run);
                    list.take(len, align)?
                }
            }
        };
        debug_assert!(offset + len <= self.buffer.bytes);
        // SAFETY: the piece is in a page of this list's alone, inside the buffer, and nobody else is
        // given that before the list has given it back.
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

    /// The frame is over in which these were given up: they can be written again.
    pub fn give_back(&self, runs: impl IntoIterator<Item = Run>) {
        let mut pages = self.pages();
        runs.into_iter().for_each(|run| pages.give_back(run));
    }

    /// Whether the memory ran out since this was last asked.
    pub(crate) fn ran_out(&self) -> bool {
        self.ran_out.swap(false, Ordering::Relaxed)
    }

    /// The most that was in use at once, and all there is.
    pub fn most(&self) -> (u64, u64) {
        let pages = self.pages();
        (pages.most(), pages.bytes())
    }
}
