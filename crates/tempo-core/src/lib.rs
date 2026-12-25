//! Shared plumbing for every tempo crate and tool.
//!
//! * [`benchmark`]: a benchmark run's result, for the run and the launcher.
//! * [`config`]: where the user's files live (never inside the repository).
//! * [`folders`]: where the player put the folders the layer writes in.
//! * [`policy`]: the runtime half of rule #1, refusing to write
//!   game-derived data into the source tree.
//! * [`logging`]: one tracing setup for all binaries.
//! * [`profiles`]: the players a title can see, for the runtime and the
//!   launcher.
//! * [`title`]: what a title's manifest says, and its folder under the data
//!   directory.
//! * [`vendor`]: where the vendors' runtimes go, and [`signature`]:
//!   whether a vendor's file is validly signed.
//! * [`restart`]: the game started again from its own menu, by the launcher or by itself.
//! * [`replacements`]: the folder of our replacement shaders, and the file
//!   that turns them off.
//! * [`mods`]: the mods folder, what is on in it and the order its files load in.
//! * [`pad`]: gamepad controls and the keyboard keys that stand in for them
//!   (the key-cap button prompts).
//! * [`switch`]: on/off and word-valued environment variables (larpcity
//!   174ff25).

pub mod benchmark;
pub mod config;
pub mod folders;
pub mod logging;
pub mod mods;
pub mod pad;
pub mod policy;
pub mod profiles;
pub mod replacements;
pub mod restart;
pub mod signature;
pub use tempo_switch as switch;
pub mod title;
pub mod vendor;

pub use config::Config;
pub use policy::{PolicyError, ensure_outside_repo};

/// Native ultrawide output selected and verified by the runner before GPU startup.
pub static NATIVE_OUTPUT: std::sync::OnceLock<(u32, u32)> = std::sync::OnceLock::new();
