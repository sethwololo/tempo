//! The title's textures in memory of the layer's.
//!
//! The title keeps the address of a texture's memory in the texture (+0x18) and, while its levels
//! change, in the entry of the job that changes them: it asks its allocators for a range, has the
//! file's bytes read into it, makes its views at the address, maps and unmaps the range's pages and
//! gives it back. Here a handle of the layer's stands where the address stood (`tempo_gpu::mips`), and
//! the title's own code goes on working with it: it moves an address about, adds an offset to it and
//! hands it to the device, and a handle bears all three. What it does to the memory itself is ours,
//! function by function:
//!
//! - [`streaming`]: the textures whose levels come and go. The allocators, what gives a range back, the
//!   mapping of its pages, the question whether it is still being read, and the reads.
//! - [`loaded`]: the textures that come inside a resource, placed where the resource was read. They get
//!   their handle at the call that makes the resource object, and lose it at their release; the title's
//!   code that reads their texels on the processor is told the address of a copy.
//!
//! No function of the title's is written again here, nor any change to one but the calls and the
//! entries that [`install`] names. How the title's code uses the memory, and how this was proven, is in
//! docs/notes/texture-memory.md.

mod loaded;
mod streaming;
mod title;

use std::sync::atomic::AtomicUsize;

use tempo_game::hooks::{CallSite, Function};
use tempo_hle::mips as layer;

use title::{AT, At};

/// Puts the layer in the image at `base`. All or nothing: the code at every place is compared before
/// the first is written, as with some of them only a handle would reach code that takes it for an
/// address. The layer serves textures under handles only, so a build with no table, or an image with
/// other code, is an error that stops the run. Call before the title runs, after
/// [`crate::hooks::stream_pager`].
pub fn install(blake3_hex: &str, base: usize) -> Result<(), String> {
    let Some(m) = tempo_game::mips::mips(blake3_hex) else {
        return Err(
            "no table of the functions that hold textures in memory for this build (mips), and the layer \
             serves textures through them only"
                .into(),
        );
    };
    // The title's functions that ours take the place of.
    let instead: [(&Function, usize); 8] = [
        (&m.new_range, streaming::new_range as *const () as usize),
        (&m.free_range, streaming::free_range as *const () as usize),
        (
            &m.new_full_range,
            streaming::new_full_range as *const () as usize,
        ),
        (
            &m.free_full_range,
            streaming::free_full_range as *const () as usize,
        ),
        (
            &m.free_full_range_of,
            streaming::free_full_range_of as *const () as usize,
        ),
        (&m.map_pages, streaming::map_pages as *const () as usize),
        (&m.being_read, streaming::being_read as *const () as usize),
        (&m.can_drop, streaming::can_drop as *const () as usize),
    ];
    // Those that ours stand before, and call.
    let before: [(&Function, usize, &AtomicUsize); 3] = [
        (
            &m.release,
            loaded::release as *const () as usize,
            &loaded::RELEASE,
        ),
        (
            &m.address_of,
            loaded::address_of as *const () as usize,
            &loaded::ADDRESS_OF,
        ),
        (
            &m.new_item,
            loaded::new_item as *const () as usize,
            &loaded::NEW_ITEM,
        ),
    ];
    // Single calls that come to ours.
    let calls: [(&CallSite, usize); 8] = [
        (&m.run_job, streaming::run_job as *const () as usize),
        (&m.swap_in, streaming::swap_in as *const () as usize),
        (&m.reads[0], streaming::read as *const () as usize),
        (&m.reads[1], streaming::read as *const () as usize),
        (&m.reads[2], streaming::read as *const () as usize),
        (
            &m.create_loaded,
            loaded::create_resource as *const () as usize,
        ),
        (
            &m.streamed_item,
            loaded::new_streamed_item as *const () as usize,
        ),
        (&m.rows_drawable, loaded::drawable as *const () as usize),
    ];

    let functions = instead
        .iter()
        .map(|&(f, _)| f)
        .chain(before.iter().map(|&(f, ..)| f));
    let mut code = functions
        .map(|f| (f.rva, f.entry))
        .chain(calls.iter().map(|&(c, _)| (c.rva, c.bytes.as_slice())));
    // SAFETY: the image is mapped at `base`, and has code at each place.
    let other = code.find(|&(rva, bytes)| unsafe {
        std::slice::from_raw_parts((base + rva) as *const u8, bytes.len()) != bytes
    });
    if let Some((rva, _)) = other {
        return Err(format!(
            "the code at title+{rva:#x} is not what the table of the functions that hold textures in memory says (mips), \
             and the layer serves textures through them only"
        ));
    }
    let _ = AT.set(At { m, base });
    let placed = |rva: usize, r: Result<(), tempo_loader::DetourError>| match r {
        Ok(()) => tracing::debug!("hook: title+{rva:#x} comes to the layer (mips)"),
        Err(e) => panic!("title+{rva:#x} was not changed after it was compared (mips): {e}"),
    };
    // SAFETY (each): the table is for this exact image, compared above; the hook has the signature of the
    // function, or of the one called; no title code runs yet.
    for (f, hook) in instead {
        placed(f.rva, unsafe {
            tempo_loader::replace(base + f.rva, f.entry, hook)
        });
    }
    for (f, hook, original) in before {
        placed(f.rva, unsafe {
            tempo_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, original)
        });
    }
    for (c, hook) in calls {
        placed(c.rva, unsafe {
            tempo_loader::call_site(base + c.rva, &c.bytes, hook)
        });
    }
    Ok(())
}
