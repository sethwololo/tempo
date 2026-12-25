//! Joins what is decided ([`crate::core`]) and what is executed ([`crate::d3d12`]): a recorder
//! for each context the engine records into. It does not know where the engine keeps anything.

mod recorder;

pub use recorder::Recorder;
