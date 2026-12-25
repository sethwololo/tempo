//! The three numbers that are all "where something is", as types of their own: one given for
//! another does not compile.

use std::fmt;

/// An address of the title's, as its engine computes and stores it. The console has one address
/// for the processor and the card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct TitleAddress(pub u64);

/// An address the host's card reads (`D3D12_GPU_VIRTUAL_ADDRESS`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct CardAddress(pub u64);

/// A place in the shader-visible view heap. View `n` of the engine's is in slot `n`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct ViewSlot(pub u32);

impl CardAddress {
    /// The address so many bytes on.
    pub const fn plus(self, bytes: u64) -> CardAddress {
        CardAddress(self.0 + bytes)
    }
}

impl fmt::Display for TitleAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "title {:#x}", self.0)
    }
}

impl fmt::Display for CardAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "card {:#x}", self.0)
    }
}

impl fmt::Display for ViewSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "view {}", self.0)
    }
}
