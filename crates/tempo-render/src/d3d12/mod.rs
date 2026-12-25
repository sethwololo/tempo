//! Carries out on host D3D12 what the renderer decided. Nothing here knows that there is a game.

mod card;
mod heap;
mod list;
mod memory;
mod pipeline;
mod queue;
mod resource;
mod signature;
mod targets;
#[cfg(test)]
pub(crate) mod testing;

pub use card::{Adapter, Card};
pub use heap::{View, ViewHeap};
pub use list::{Closed, List, Recording, Work};
pub use memory::{FrameMemory, Put, Written};
pub use pipeline::{Asked, Code, Drawing, Pipeline, PipelineDesc, Pipelines, Programs, Stands};
#[cfg(test)]
pub(crate) use queue::HeldBack;
pub use queue::{Queue, QueueKind, Waiter};
pub use resource::{Buffer, ClearTo, Texture, TextureDesc};
pub use signature::{Bindings, Param, ParamKind, Signature, Signatures, Stage};
pub use targets::{TargetKind, TargetViews};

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
    #[error("the programs take {0} dwords of arguments, and a root signature has 64")]
    TooManyArguments(usize),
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
