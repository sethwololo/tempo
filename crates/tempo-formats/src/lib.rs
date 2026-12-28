//! Platform-level data formats, shared by every Xbox Series title.
//!
//! Each module is pure (bytes in, bytes out, no I/O): [`texture`] (the
//! GPU's tiled texture layouts and copies to and from linear rows),
//! [`bcpack`] (BCPack-packed block streams, through `bcpack-rs`),
//! [`xma`] (the XMA2 audio codec), [`ttpf`] (the title's texture archives)
//! and [`texpack`] (packs of the same textures, made once for DirectStorage).

pub mod bcpack;
pub mod gfx;
pub mod texpack;
pub mod texture;
pub mod ttpf;
pub mod xma;
