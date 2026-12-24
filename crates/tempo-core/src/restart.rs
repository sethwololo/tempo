//! The game started again from its own menu: by the launcher where it is the one that runs the
//! game, else by the run itself, in its place.

use std::ffi::OsString;
use std::sync::OnceLock;

/// The variable the launcher sets for the run it starts: it starts one that ends with [`CODE`]
/// again.
pub const BY_LAUNCHER: &str = "TEMPO_BY_LAUNCHER";

/// What a run that is to be started again by the launcher ends with.
pub const CODE: u32 = 0x5245_5354;

static GIVEN: OnceLock<Vec<(OsString, OsString)>> = OnceLock::new();

/// Keeps the environment this run was given, before it sets anything in it itself: what its
/// settings file says of the options read at the start is read again by the run that takes its
/// place.
pub fn keep_environment() {
    let _ = GIVEN.set(std::env::vars_os().collect());
}

/// The environment for a run that takes this one's place: the one this was given, without the
/// launcher's word, as the launcher does not see that run end.
pub fn environment() -> Vec<(OsString, OsString)> {
    let mut given = match GIVEN.get() {
        Some(given) => given.clone(),
        None => std::env::vars_os().collect(),
    };
    given.retain(|(name, _)| name != BY_LAUNCHER);
    given
}

/// Whether the launcher runs this and would start it again.
pub fn by_launcher() -> bool {
    std::env::var_os(BY_LAUNCHER).is_some_and(|v| v == "1")
}
