//! Platform-level data formats, shared by every Xbox Series title.
//!
//! Each module is pure (bytes in, bytes out, no I/O): [`texture`] (the
//! GPU's tiled texture layouts and copies to and from linear rows),
//! [`bcpack`] (BCPack-packed block streams, through `bcpack-rs`) and
//! [`xma`] (the XMA2 audio codec).

pub mod bcpack;
pub mod gfx;
pub mod texture;
pub mod xma;
