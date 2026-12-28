//! What the processor reads of the textures the card writes.
//!
//! On the console the two share a texture's memory, and the title reads there two frames or more after
//! the card wrote. Here the card writes a texture of the host's, and what reaches the processor is a copy
//! of it: in a readback buffer the texture keeps (`tempo_gpu::copyback::buffers`, which says when it is
//! made, filled and released), or in a block made for one reading. The title's functions go on as they
//! are, and are told the address of the copy where they ask for the texture's:
//!
//! - Its function that gives the processor's address of a texture's memory is called in five places for
//!   textures the card writes, all of the water's: three for the ocean's region maps ([`region_map`]), one
//!   for the targets of the simulation around the player ([`water_target`]), one for the targets of the
//!   height queries ([`query_target`]). Those five calls come here.
//! - A reading of any other texture is an item of the title's, which holds the size, the layout and where
//!   to read. [`item_destination`] gives an item over a texture the card writes its block; the title's own
//!   recording of the copy names the block, which the layer's lists know
//!   (`tempo_gpu::copyback::buffers::item_copy`), and [`item_free`] takes it back.
//! - [`query_item_create`] makes a query's buffer with its target, before the first dispatch.
//! - [`targets_a_clear`] zeroes on the card what the title would through the processor's pointers.
//!
//! A buffer the layer cannot make is said and stops the process: there is
//! no memory of the title's behind these addresses to fall back on.
//! In diagnostics builds the water's samplers and the query step judge the
//! buffers they read (`tempo_gpu::copyback` `check`); in a release build
//! no reader is detoured.
//!
//! How the title uses the memory of these textures, and how this was proven, is in
//! docs/notes/texture-memory.md.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use tempo_game::hooks::CopyBack;
use tempo_hle::copyback::buffers::{self, Case};

use crate::title::{Changes, call1, call2, get, kept, put};

/// The table of the build and where the image is.
struct At {
    c: CopyBack,
    base: usize,
}

static AT: OnceLock<At> = OnceLock::new();

fn at() -> &'static At {
    AT.get().expect("set before the hooks are placed")
}

impl At {
    fn of(&self, rva: usize) -> usize {
        self.base + rva
    }
}

static QUERY_ITEM_CREATE: AtomicUsize = AtomicUsize::new(0);
static ITEM_DESTINATION: AtomicUsize = AtomicUsize::new(0);

/// The layer could not give a texture or an item what the title reads:
/// said, then the process stops.
fn stop(what: &str, why: &str) -> ! {
    tracing::error!("copies back: {what}: {why}; stopping");
    std::process::abort()
}

/// The readback buffer of the texture whose resource object is
/// `resource`, where the title asked for the texture's memory.
fn buffer_of(resource: u64, case: Case) -> u64 {
    match buffers::texture_buffer(resource as usize, case) {
        Ok(address) => address as u64,
        Err(why) => stop(
            &format!("no readback buffer for a texture the CPU reads by address ({case:?})"),
            why,
        ),
    }
}

/// For the title's calls of `tex_cpu_address_of_q(memory, resource)` over a
/// region map of the ocean: where a map's view is made, and where the
/// height query takes a view that has no address.
extern "system" fn region_map(_memory: u64, resource: u64) -> u64 {
    buffer_of(resource, Case::RegionMap)
}

/// For its call over a target of the water's simulation (sets A and B), in
/// the target's making. The targets are noted for [`targets_a_clear`].
extern "system" fn water_target(_memory: u64, resource: u64) -> u64 {
    MADE_TARGETS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(resource as usize);
    buffer_of(resource, Case::WaterTarget)
}

/// For its call in `tex_water_query_readback_step_q` (state 3) over a
/// query's target, which the step reads right after.
extern "system" fn query_target(_memory: u64, resource: u64) -> u64 {
    let address = buffer_of(resource, Case::QueryTarget);
    #[cfg(feature = "diagnostics")]
    tempo_hle::copyback::check::read_buffer(address as usize);
    address
}

/// Set A's target count, which `tex_water_targets_a_clear_cpu_q` zeroes.
const SET_A_TARGETS: usize = 10;

/// The resource objects of the water targets made ([`water_target`])
/// since set A was last cleared, oldest first.
static MADE_TARGETS: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());

/// In place of `tex_water_targets_a_clear_cpu_q()` 0x145EBEA10. The title
/// zeroes set A's ten targets (the shallow-water simulation around the
/// player) through their CPU pointers once, when it has made them; on the
/// console that zeroes the textures the card simulates in. Here those
/// pointers are readback buffers, zeros until their first copy, so the
/// card's textures are zeroed instead (`tempo_hle::texevents::zeroed`): the
/// last ten targets made, as its one caller, `tex_water_targets_a_create_q`,
/// tail-jumps to it once they are. Left as they were, the card's textures
/// held whatever their memory had, and the simulation ran from that (by
/// GIMZZY larp V4's account: foam in a ring around the player from the
/// start, coloured specks on the water).
///
/// From funk-larp, `apps/larp/src/copyback.rs` (`targets_a_clear`, its
/// commit 4cfed0a, which names GIMZZY larp V4 by way of larp-frontier).
extern "system" fn targets_a_clear() -> u64 {
    let made = std::mem::take(&mut *MADE_TARGETS.lock().unwrap_or_else(|e| e.into_inner()));
    let set_a = &made[made.len().saturating_sub(SET_A_TARGETS)..];
    let mut bytes = 0u64;
    for &resource in set_a {
        match tempo_hle::texevents::zeroed(resource) {
            Ok(n) => bytes += n,
            Err(why) => tracing::warn!(
                resource,
                why,
                "copies back: a water set A target not zeroed"
            ),
        }
    }
    tracing::info!(
        targets = set_a.len(),
        made = made.len(),
        bytes,
        "copies back: water set A zeroed on the card"
    );
    0
}

/// Before `tex_water_query_item_create(item, layout)`: the readback buffer
/// of the item's target (its texture at +0x288) is made with it, so that
/// every dispatch into the target is followed by its copy. Made at the
/// step's first read, two calls after the first dispatch, the buffer would
/// hold zeros for that read.
extern "system" fn query_item_create(item: u64, layout: u64) -> u64 {
    // SAFETY: the function as it was; the title's item, whose target it has
    // made.
    unsafe {
        let result = call2(kept(&QUERY_ITEM_CREATE), item, layout);
        let texture = get::<usize>(item as usize + 0x288);
        buffer_of(get(texture + 0x20), Case::QueryTarget);
        result
    }
}

/// For the title's call of its free over an item's copy (+0x50): a block of
/// the layer's goes back to the layer.
extern "system" fn item_free(memory: u64) -> u64 {
    if buffers::item_free(memory as usize) {
        return 0;
    }
    let t = at();
    let free = t.c.item_free.callee().expect("a direct call");
    // SAFETY: the function the title calls there.
    unsafe { call1(t.of(free), memory) }
}

/// Before `xmem_readback_item_alloc_dest_q(item)`, which sizes an item and
/// says where the processor reads its texture: an item over a texture the
/// card writes gets a block ([`in_block`]). For any other the title's
/// choice stands: a copy in its general heap where its own test wants one,
/// asked whatever the pager's windows are (`CopyBack::item_copies`: it
/// asks on the console only if they are two), else the texture's memory.
extern "system" fn item_destination(item: usize) -> u64 {
    // SAFETY: the function as it was; the title's item in its making and
    // its texture (+0x30), whose resource object is at +0x20.
    unsafe {
        let result = call1(kept(&ITEM_DESTINATION), item as u64);
        let texture = get::<usize>(item + 0x30);
        let resource = get::<usize>(texture + 0x20);
        if buffers::card_written(resource) {
            in_block(item, texture, resource);
        }
        result
    }
}

/// Has the item read a block of the layer's: its level of the texture, rows
/// in order at the item's pitch. The title made it a layout that finds
/// texels where the console's texture has them; it gets one for its own
/// description (+8: width, height, depth, kind, format) in the plain
/// layout, made by the title: swizzle mode (byte 8) 0, and the flags' (byte
/// 0xC) 0x10 clear, which would force a tiled one.
///
/// The item: +0x18 where the processor reads, +0x24 the size, +0x38 its
/// layout, +0x40 the level and +0x44 the slice, +0x48 the kind, +0x50 the
/// copy's destination, +0x58 the row's pitch.
///
/// # Safety
/// `item` is the title's readback item, just made over `texture`, whose
/// resource object is `resource`.
unsafe fn in_block(item: usize, texture: usize, resource: usize) {
    let t = at();
    // SAFETY: by the caller: the item's fields, and the title's functions
    // and the layout's methods with their arguments.
    unsafe {
        let made = get::<u64>(item + 0x38);
        if made != 0 {
            // (Its first method ends it, and with 1 gives its memory back.)
            call2(get(get::<usize>(made as usize)), made, 1);
        }
        let copy = get::<u64>(item + 0x50);
        if copy != 0 {
            item_free(copy);
        }
        let mut plain = [0u64; 4];
        let of = plain.as_mut_ptr() as usize;
        put(of, get::<[u8; 14]>(item + 8));
        put(of + 8, 0u8);
        put(of + 0xC, get::<u8>(of + 0xC) & !0x10);
        put(of + 0xE, get::<u8>(texture + 0x10) & 3);
        put(of + 0x18, u32::from(get::<u16>(texture + 0xE)));
        put(of + 0x1C, get::<u8>(item + 0x48));
        let layout = call1(t.of(t.c.item_layout), of as u64) as usize;
        if layout == 0 {
            stop(
                "no block for a readback item of a texture the card writes",
                "the title made no layout for its description",
            );
        }
        put(item + 0x38, layout);

        let methods = get::<usize>(layout);
        let size: extern "system" fn(usize) -> u64 =
            std::mem::transmute(get::<usize>(methods + 56));
        let offset: extern "system" fn(usize, u32, u32, u32, u32) -> u64 =
            std::mem::transmute(get::<usize>(methods + 16));
        let size = size(layout) as u32;
        let pitch = get::<u32>(item + 0x58);
        // Where the layout has the texel at (0, 1, 0): the reader finds the
        // block's rows only if that is the pitch.
        let row = offset(layout, 0, 1, 0, 0);
        if row != u64::from(pitch) {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Ordering::Relaxed) {
                tracing::warn!(
                    "copies back: a readback item's plain layout has rows {row} bytes apart, its pitch is {pitch}; \
                     its reader finds texels where the block does not hold them"
                );
            }
        }
        let (level, slice) = (get::<u32>(item + 0x40), get::<u32>(item + 0x44));
        let block = match buffers::item_block(resource, level, slice, pitch, size) {
            Ok(block) => block as u64,
            Err(why) => stop(
                "no block for a readback item of a texture the card writes",
                why,
            ),
        };
        put(item + 0x50, block);
        put(item + 0x18, block);
        put(item + 0x24, size);
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            tracing::debug!(
                "copies back: the first readback item of a texture the card writes: {}x{} format {:#x} level {level}, \
                 pitch {pitch}, {size} bytes, in a block of the layer's",
                get::<u16>(item + 8),
                get::<u16>(item + 0xA),
                get::<u8>(item + 0xF),
            );
        }
    }
}

// ----- The check's read points (diagnostics) -----

/// The read points as they were.
#[cfg(feature = "diagnostics")]
static REGION_SAMPLE: AtomicUsize = AtomicUsize::new(0);
#[cfg(feature = "diagnostics")]
static SET_B_SAMPLE: AtomicUsize = AtomicUsize::new(0);
#[cfg(feature = "diagnostics")]
static SET_A_SAMPLE: AtomicUsize = AtomicUsize::new(0);

/// In place of `tex_water_region_map_sample_q(query, out, xy)`: the check
/// judges the read of the views' buffers.
#[cfg(feature = "diagnostics")]
extern "system" fn region_sampled(query: u64, out: u64, xy: u64, d: u64) -> u64 {
    tempo_hle::copyback::check::read_views(query as usize);
    // SAFETY: the function as it was; the fourth register is passed as found.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(kept(&REGION_SAMPLE)) };
    original(query, out, xy, d)
}

/// In place of `tex_water_set_b_sample_cpu(kind, cells, count, out)`: the
/// check judges the ring slot it reads, `(slot + 1) % 3`, as the function
/// picks it (kind 1, both records of the slot; a kind past 1 reads as 2).
#[cfg(feature = "diagnostics")]
extern "system" fn set_b_sampled(kind: u64, cells: u64, count: u64, out: u64) -> u64 {
    let t = at();
    let b = &t.c.set_b;
    // SAFETY: the title's globals in its mapped image; the records'
    // pointers are 8-byte fields.
    unsafe {
        let slot = (get::<u32>(t.of(b.slot)) as usize + 1) % 3;
        let (first, stride, records) = b.kinds[(kind as u32).min(2) as usize];
        for r in 0..records {
            let record = t.of(first) + slot * stride + r * b.record;
            let cpus = b.pointers.map(|p| get::<usize>(record + p));
            tempo_hle::copyback::check::read_water(
                tempo_hle::copyback::check::WaterSet::B,
                &cpus,
                Some(get::<u32>(record + b.written) == 1),
            );
        }
    }
    // SAFETY: the function as it was, which takes the four arguments.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(kept(&SET_B_SAMPLE)) };
    original(kind, cells, count, out)
}

/// In place of `tex_water_query_sample_set_a_q(entry, xy, out, out)`: the
/// check judges the set A targets whose CPU pointers the entry holds.
#[cfg(feature = "diagnostics")]
extern "system" fn set_a_sampled(entry: u64, xy: u64, a: u64, b: u64) -> u64 {
    let pointers = at().c.set_a_pointers;
    if entry != 0 {
        let mut cpus = [0usize; 8];
        for (cpu, &p) in cpus.iter_mut().zip(pointers.iter()) {
            // SAFETY: the title's query entry, which the function reads.
            *cpu = unsafe { get::<usize>(entry as usize + p) };
        }
        tempo_hle::copyback::check::read_water(
            tempo_hle::copyback::check::WaterSet::A,
            &cpus[..pointers.len().min(8)],
            None,
        );
    }
    // SAFETY: as above.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(kept(&SET_A_SAMPLE)) };
    original(entry, xy, a, b)
}

/// Puts the copies back in the image at `base`. All or nothing: the textures the card writes and the
/// processor reads are served through the copies only, so a build with no table, or an image with other
/// code, is an error that stops the run. In diagnostics builds the check's read points are detoured too.
/// Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) -> Result<(), String> {
    const ONLY: &str = "the textures the card writes and the CPU reads by address are served only through their \
                        readback buffers";
    let Some(c) = tempo_game::hooks::hooks(blake3_hex).and_then(|h| h.copy_back) else {
        return Err(format!(
            "no table of the copies back's functions for this build (copies back): {ONLY}"
        ));
    };
    let region_map = region_map as *const () as usize;
    let changes = Changes {
        instead: &[(&c.targets_a_clear, targets_a_clear as *const () as usize)],
        before: &[
            (
                &c.query_item_create,
                query_item_create as *const () as usize,
                &QUERY_ITEM_CREATE,
            ),
            (
                &c.item_destination,
                item_destination as *const () as usize,
                &ITEM_DESTINATION,
            ),
            #[cfg(feature = "diagnostics")]
            (
                &c.region_sample,
                region_sampled as *const () as usize,
                &REGION_SAMPLE,
            ),
            #[cfg(feature = "diagnostics")]
            (
                &c.set_b_sample,
                set_b_sampled as *const () as usize,
                &SET_B_SAMPLE,
            ),
            #[cfg(feature = "diagnostics")]
            (
                &c.set_a_sample,
                set_a_sampled as *const () as usize,
                &SET_A_SAMPLE,
            ),
        ],
        calls: &[
            (&c.region_maps[0], region_map),
            (&c.region_maps[1], region_map),
            (&c.region_maps[2], region_map),
            (&c.water_target, water_target as *const () as usize),
            (&c.query_read, query_target as *const () as usize),
            (&c.item_free, item_free as *const () as usize),
        ],
        code: &[c.item_copies],
    };
    // SAFETY: the image is mapped at `base`, and has code at each place.
    if let Err(rva) = unsafe { changes.compare(base) } {
        return Err(format!(
            "the code at title+{rva:#x} is not what the table names (copies back): {ONLY}"
        ));
    }
    let _ = AT.set(At { c, base });
    // SAFETY: the table is for this exact image, compared above; each hook has the signature of its
    // function, or of the one called; no title code runs yet.
    unsafe { changes.place(base, "copies back") };
    Ok(())
}
