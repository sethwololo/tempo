//! What the renderer decides, as plain rules over plain data. Nothing here touches the card, the
//! title or a clock: the shell (`d3d12`, `record`) hands in what it saw and
//! carries out what comes back.

mod address;
mod copies;
mod features;
mod frames;
mod handle;
mod health;
mod pages;
#[cfg(test)]
pub(crate) mod random;
mod skip;
mod state;
mod uses;
mod views;

pub use address::{CardAddress, TitleAddress, ViewSlot};
pub use copies::{Copies, Copying, FrameCopies, FrameCopy, Stretch};
pub use features::{Features, Lack};
pub use frames::{Frame, Frames, HURRY, Leaving, ListId, PATIENCE, QueueId, Ticket};
pub use handle::{Handle, ObjectHandle, Objects, Slots};
pub use health::{CardHealth, Health};
pub use pages::{GRAIN, ListMemory, PAGE, Pages, Run};
pub use skip::{SkipReason, Skips};
pub use state::{
    Argument, Arguments, Constants, Id, Indices, ROOT_DWORDS, Scissor, Set, State, TargetPlace,
    Targets, Viewport,
};
pub use uses::{Change, Layout, Parts, Shape, Use, Uses, Which};
pub use views::{HeapPlan, OwnSlots, Views};
