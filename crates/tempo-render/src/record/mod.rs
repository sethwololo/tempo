//! Joins what is decided ([`crate::core`]) and what is executed ([`crate::d3d12`]): what a run has
//! one of ([`Renderer`]), and a recorder for each context the engine records into. It does not
//! know where the engine keeps anything.

mod program;
mod recorder;
mod renderer;
#[cfg(test)]
mod scene;

pub use program::{Entry, Root, StagePlan, TITLE_PLAN, Unsupported, bytes_of};
pub use recorder::{Recorder, Unready};
pub use renderer::{Finished, Object, ObjectHandle, Renderer, Settings, Shows, Target, Waiting};
