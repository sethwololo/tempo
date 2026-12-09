//! Shared plumbing for every tempo crate and tool.
//!
//! * [`config`]: where the user's files live (never inside the repository).
//! * [`policy`]: the runtime half of rule #1, refusing to write
//!   game-derived data into the source tree.
//! * [`logging`]: one tracing setup for all binaries.
//! * [`profiles`]: the players a title can see, for the runtime and the
//!   launcher.
//! * [`title`]: what a title's manifest says, and its folder under the data
//!   directory.
//! * [`vendor`]: where the vendors' runtimes go, and [`signature`]:
//!   whether a vendor's file is validly signed.

pub mod config;
pub mod logging;
pub mod policy;
pub mod profiles;
pub mod signature;
pub mod title;
pub mod vendor;

pub use config::Config;
pub use policy::{PolicyError, ensure_outside_repo};
