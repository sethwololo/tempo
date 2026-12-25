//! A queue of the card's, and how far it is.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::list::{Closed, List};
use super::{Card, CardError, name, refused};
use crate::core::Ticket;

/// What a queue runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueKind {
    Graphics,
    Compute,
    Copy,
}

impl QueueKind {
    pub(crate) fn api(self) -> D3D12_COMMAND_LIST_TYPE {
        match self {
            QueueKind::Graphics => D3D12_COMMAND_LIST_TYPE_DIRECT,
            QueueKind::Compute => D3D12_COMMAND_LIST_TYPE_COMPUTE,
            QueueKind::Copy => D3D12_COMMAND_LIST_TYPE_COPY,
        }
    }
}

/// A queue and its fence.
pub struct Queue {
    raw: ID3D12CommandQueue,
    fence: ID3D12Fence,
    last: Ticket,
}

impl Queue {
    pub fn new(card: &Card, kind: QueueKind) -> Result<Queue, CardError> {
        let desc = D3D12_COMMAND_QUEUE_DESC {
            Type: kind.api(),
            ..Default::default()
        };
        // SAFETY: plain creations on a live device.
        let (raw, fence): (ID3D12CommandQueue, ID3D12Fence) = unsafe {
            (
                card.device
                    .CreateCommandQueue(&desc)
                    .map_err(refused("a queue"))?,
                card.device
                    .CreateFence(0, D3D12_FENCE_FLAG_NONE)
                    .map_err(refused("a queue's fence"))?,
            )
        };
        name(&raw, &format!("{kind:?} queue"));
        Ok(Queue {
            raw,
            fence,
            last: Ticket(0),
        })
    }

    /// Runs lists, in their order, behind all that was submitted before. The ticket passes when
    /// the card is through with them; until then they and what they name must live.
    pub fn submit<'l>(
        &mut self,
        lists: impl IntoIterator<Item = &'l List<Closed>>,
    ) -> Result<Ticket, CardError> {
        let raw: Vec<_> = lists.into_iter().map(|l| l.raw.cast().ok()).collect();
        let next = Ticket(self.last.0 + 1);
        // SAFETY: the lists are closed, by their type, and live by the caller's word.
        unsafe {
            self.raw.ExecuteCommandLists(&raw);
            self.raw
                .Signal(&self.fence, next.0)
                .map_err(refused("a signal behind the work"))?;
        }
        self.last = next;
        Ok(next)
    }

    /// The last ticket the card has passed.
    pub fn passed(&self) -> Ticket {
        passed(&self.fence)
    }

    /// The ticket of what was submitted last.
    pub fn last(&self) -> Ticket {
        self.last
    }

    /// What is submitted from here on runs when what this gives is dropped, and not before.
    #[cfg(test)]
    pub(crate) fn hold_back(&self, card: &Card) -> HeldBack {
        // SAFETY: a plain creation on a live device, and a wait of the card's for it.
        unsafe {
            let fence: ID3D12Fence = card
                .device
                .CreateFence(0, D3D12_FENCE_FLAG_NONE)
                .expect("a fence");
            self.raw.Wait(&fence, 1).expect("a wait of the queue's");
            HeldBack(fence)
        }
    }

    /// Something to wait with, while others submit.
    pub fn waiter(&self) -> Waiter {
        Waiter {
            fence: self.fence.clone(),
        }
    }
}

/// A queue that does not go on while this is there.
#[cfg(test)]
pub(crate) struct HeldBack(ID3D12Fence);

#[cfg(test)]
impl Drop for HeldBack {
    fn drop(&mut self) {
        // SAFETY: a plain signal on a live fence.
        unsafe { self.0.Signal(1) }.expect("the queue goes on");
    }
}

/// Waits for a queue without holding it.
pub struct Waiter {
    fence: ID3D12Fence,
}

impl Waiter {
    /// Sleeps until the card has passed `ticket`.
    pub fn wait(&self, ticket: Ticket) -> Result<(), CardError> {
        if passed(&self.fence) >= ticket {
            return Ok(());
        }
        // SAFETY: with no event the call itself returns when the fence is there.
        unsafe { self.fence.SetEventOnCompletion(ticket.0, HANDLE::default()) }
            .map_err(refused("a wait for the card"))
    }
}

fn passed(fence: &ID3D12Fence) -> Ticket {
    // SAFETY: a plain query. (A lost card answers with `Ticket::LOST`.)
    Ticket(unsafe { fence.GetCompletedValue() })
}
