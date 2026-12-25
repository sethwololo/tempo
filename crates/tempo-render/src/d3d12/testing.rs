//! The card for the tests: Windows' software adapter with the debug layer, whose every word
//! fails the test that caused it.

use std::sync::{Mutex, MutexGuard, PoisonError};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::{Adapter, Card};

/// A card a test has for itself. Devices of one adapter are one object of the runtime's, and so
/// are the debug layer's messages: tests with a card run one after the other.
pub(crate) struct TestCard {
    pub(crate) card: Card,
    _alone: MutexGuard<'static, ()>,
}

/// The software adapter, or `None`, said as `skipped: ...`, where this Windows has none that
/// does what a test asks for with `enough`.
pub(crate) fn software(enough: impl FnOnce(&Card) -> bool) -> Option<TestCard> {
    open(Adapter::Software, enough)
}

pub(crate) fn open(adapter: Adapter, enough: impl FnOnce(&Card) -> bool) -> Option<TestCard> {
    static ALONE: Mutex<()> = Mutex::new(());
    let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut debug: Option<ID3D12Debug> = None;
    // SAFETY: before this process' next device is made; without the SDK layers there is no
    // interface, and the test goes on without the layer.
    unsafe {
        if D3D12GetDebugInterface(&mut debug).is_ok()
            && let Some(debug) = debug
        {
            debug.EnableDebugLayer();
        } else {
            println!("without the debug layer (Windows' graphics tools are not installed)");
        }
    }
    let card = match Card::open(adapter) {
        Ok(card) => card,
        Err(e) => {
            println!("skipped: {e}");
            return None;
        }
    };
    if !card.features.enhanced_barriers || !enough(&card) {
        println!("skipped: {} has only {:?}", card.name, card.features);
        return None;
    }
    let test = TestCard {
        card,
        _alone: alone,
    };
    test.messages();
    Some(test)
}

impl TestCard {
    /// What the debug layer said since the last call, but for its plain information.
    fn messages(&self) -> Vec<String> {
        let mut all = Vec::new();
        let Ok(queue) = self.card.device.cast::<ID3D12InfoQueue>() else {
            return all;
        };
        // SAFETY: each message is read into memory of the size it asks for, aligned for it.
        unsafe {
            for i in 0..queue.GetNumStoredMessages() {
                let mut len = 0usize;
                let _ = queue.GetMessage(i, None, &mut len);
                let mut memory = vec![0u64; len.div_ceil(8)];
                let message = memory.as_mut_ptr().cast::<D3D12_MESSAGE>();
                if queue.GetMessage(i, Some(message), &mut len).is_ok()
                    && (*message).Severity.0 <= D3D12_MESSAGE_SEVERITY_WARNING.0
                {
                    let text = std::slice::from_raw_parts(
                        (*message).pDescription,
                        (*message).DescriptionByteLength.saturating_sub(1),
                    );
                    all.push(String::from_utf8_lossy(text).into_owned());
                }
            }
            queue.ClearStoredMessages();
        }
        all
    }

    /// The end of a test: the device is there, and the debug layer had nothing to say.
    pub(crate) fn silent(&self) {
        let said = self.messages();
        assert!(
            said.is_empty(),
            "the debug layer said:\n{}",
            said.join("\n")
        );
        assert!(self.card.lost().is_none(), "the device is gone");
    }
}
