//! What the renderer decides, as plain rules over plain data. Nothing here touches the card, the
//! title or a clock: the shell (`d3d12`, `record`) hands in what it saw and
//! carries out what comes back.

mod address;
mod features;
mod skip;

pub use address::{CardAddress, TitleAddress, ViewSlot};
pub use features::{Features, Lack};
pub use skip::{SkipReason, Skips};
