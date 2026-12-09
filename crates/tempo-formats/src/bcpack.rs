//! BCPack: lossless packing of BC1-BC7 block streams, as the console's
//! DirectStorage hardware unpacks them. Decode only, by the `bcpack-rs`
//! crate (MIT OR Apache-2.0, pinned in the workspace's manifest); BC2 is
//! left out (no title data uses it).
//!
//! A packed stream has no header. It is 12 or 16 interleaved rANS lanes,
//! whose symbols form one record per block: back references (to recent
//! blocks, or to a per-format dictionary) and residuals against them.
//! `bcpack-rs` holds the format's constants; none of them is in this
//! repository (CREDITS.md says where they come from). On 365 chunks the
//! title streams, it gives the same bytes as the decoder this module had
//! before for BC1, BC5 and BC6H, differs from it in the indices of every
//! BC7 block, and decodes about 15% faster (83 against 72 MB/s).

use std::fmt;

use bcpack::format::Mode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BCPack: {}", self.0)
    }
}

impl std::error::Error for Error {}

/// What decides this decoder's output: this module and the pinned
/// `bcpack-rs` commit. The storage module's store of decoded results is
/// valid only for the decoder that filled it, and is emptied when either
/// changes.
pub const IDENTITY: [&[u8]; 2] = [
    include_bytes!("bcpack.rs"),
    b"bcpack-rs 95da8ca0e27cba836b1d87df919f654d7476692a",
];

/// The BC1 tables a decode takes: `bcpack-rs`'s own.
pub struct Tables {
    window: bcpack::bc1::Window,
    quads: bcpack::bc1::QuadTable,
}

impl Tables {
    /// `bcpack-rs`'s bundled tables. Never fails; a `Result` as callers
    /// expect one.
    pub fn builtin() -> Result<Tables, Error> {
        Ok(Tables {
            window: bcpack::bc1::Window::default_table(),
            quads: bcpack::bc1::QuadTable::default_table(),
        })
    }
}

/// Unpacks `src` (BC number `bc`, 1 and 3-7) into `dst`, whose length gives
/// the block count. A stream that runs out, carries bytes past its end that
/// are not zero padding, or decodes to another size, is an error.
pub fn decode(bc: u8, src: &[u8], dst: &mut [u8], tables: &Tables) -> Result<(), Error> {
    let (mode, block) = match bc {
        1 => (Mode::Bc1, 8),
        3 => (Mode::Bc3, 16),
        4 => (Mode::Bc4, 8),
        5 => (Mode::Bc5, 16),
        6 => (Mode::Bc6h, 16),
        7 => (Mode::Bc7, 16),
        _ => return Err(Error(format!("BC{bc} is not a BCPack format"))),
    };
    if !dst.len().is_multiple_of(block) {
        return Err(Error(format!(
            "{} bytes are not whole BC{bc} blocks",
            dst.len()
        )));
    }
    let decoded = bcpack::decode_chunk(mode, src, dst.len() / block, &tables.window, &tables.quads)
        .map_err(|e| Error(format!("{e:?}")))?;
    if decoded.blocks.len() != dst.len() {
        return Err(Error(format!(
            "{} bytes decoded, {} expected",
            decoded.blocks.len(),
            dst.len()
        )));
    }
    dst.copy_from_slice(&decoded.blocks);
    Ok(())
}
