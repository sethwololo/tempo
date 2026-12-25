//! Carries out on host D3D12 what the renderer decided. Nothing here knows that there is a game.

mod card;
mod list;
mod queue;
mod resource;
mod targets;
#[cfg(test)]
pub(crate) mod testing;

pub use card::{Adapter, Card};
pub use list::{Closed, List, Recording};
pub use queue::{Queue, QueueKind, Ticket};
pub use resource::{Access, Buffer, Layout, Texture, TextureDesc};
pub use targets::TargetViews;

use windows::Win32::Graphics::Direct3D12::ID3D12Object;
use windows::core::{HSTRING, Interface};

use crate::core::Lack;

/// Why the shell could not do something.
#[derive(Debug, thiserror::Error)]
pub enum CardError {
    #[error("no graphics card of this PC can run the renderer: {0}")]
    NoCard(String),
    #[error("the graphics card lacks {}", texts(.0))]
    Lacks(Vec<Lack>),
    #[error("{what}: {error}")]
    Refused {
        what: &'static str,
        error: windows::core::Error,
    },
}

fn texts(lacks: &[Lack]) -> String {
    let all: Vec<_> = lacks.iter().map(|l| l.text()).collect();
    all.join(", ")
}

/// `map_err` for a call named `what`.
pub(crate) fn refused(what: &'static str) -> impl FnOnce(windows::core::Error) -> CardError {
    move |error| CardError::Refused { what, error }
}

/// Names an object for the debug layer and for captures.
pub(crate) fn name(object: &impl Interface, name: &str) {
    if let Ok(object) = object.cast::<ID3D12Object>() {
        // SAFETY: a live object and a string that lives through the call. A name that is not
        // taken is missing in a capture and nowhere else.
        let _ = unsafe { object.SetName(&HSTRING::from(name)) };
    }
}
