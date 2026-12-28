//! The title's buffers, read by the card in pieces of the layer's.
//!
//! On the console a buffer's memory is the card's too: the title keeps its address twice, as the
//! processor uses it (+0x18) and as the card does (+0x38). Here a buffer whose memory lies in the
//! streaming arena is read by the card in a piece (`tempo_gpu::pieces`, which says what a piece is, when
//! it is made, filled and released), and the two addresses are apart: +0x18 the memory, +0x38 the piece.
//! The title's functions go on as they are; what is ours is which of the two each uses:
//!
//! - [`create`]: a buffer made over memory of the arena is made over its piece instead, and then told
//!   where its memory is. What the title makes of the address (the resource object, a constant view, the
//!   views of its callers) comes out right by itself.
//! - The table's loads (`tempo_game::hooks::Pieces::loads`): code of the title's that takes a buffer's
//!   memory for an address of the card's, or the other way round, takes the other field. They are those
//!   that feed the root views, the geometries of ray-tracing structures and the lock of a buffer with no
//!   resource object.
//! - [`uav_alias`]: a buffer the title makes over another's memory for the card to write is made over the
//!   other's piece.
//!
//! A lock and a creation are also heard for the write-combined heap (`tempo_gpu::wcheap`).
//!
//! What the title does with a buffer's two addresses, and how this was proven, is in
//! docs/notes/buffer-memory.md.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use tempo_hle::{pieces, wcheap};

use crate::title::{Changes, call1, call2, call3, get, kept, put};

static CREATE: AtomicUsize = AtomicUsize::new(0);
static LOCK: AtomicUsize = AtomicUsize::new(0);
static UAV_ALIAS: AtomicUsize = AtomicUsize::new(0);

/// Whether the write-combined heap's events of a lock and of a creation
/// are told (`crate::hooks::wcheap_final` placed the detours they go with).
static WCHEAP_LOCKS: AtomicBool = AtomicBool::new(false);
static WCHEAP_CREATES: AtomicBool = AtomicBool::new(false);

/// The write-combined heap's release and unlock are hooked: the lock's
/// event is told; with the ring fill hooked too, the creation's.
pub fn wcheap_hooked(creates: bool) {
    WCHEAP_LOCKS.store(true, Ordering::Relaxed);
    WCHEAP_CREATES.store(creates, Ordering::Relaxed);
}

/// Before `gbuf_create_resource(buf, init) -> byte`: a buffer over memory
/// of the arena is made over its piece ([`over`]); the write-combined
/// heap hears of the creation.
///
/// The buffer: +0 its vtable, +8 the count (dword), +0xC the stride (low 12
/// bits), +0xE the bind, +0x10 the memory flags, +0x18 the memory, +0x38
/// the card's address or, for bind & 4, a constant view's record. `init`:
/// +0 a source, +8 its bytes, +0x10 the memory to make the buffer over; 0
/// there, or no `init`, and the title allocates (never in the arena).
extern "system" fn create(buf: usize, init: usize) -> u64 {
    // SAFETY: the buffer the title passed, alive for this call, and its
    // initial data if not null; the function as it was.
    unsafe {
        let (memory, data) = match init {
            0 => (0, false),
            _ => (get::<u64>(init + 0x10), get::<u64>(init) != 0),
        };
        let heard = WCHEAP_CREATES.load(Ordering::Relaxed);
        if heard {
            let before = crate::hooks::resource_at(buf as *const u8);
            wcheap::creating(before.bind, before.mem_flags, memory == 0, data);
        }
        let result = over(buf, init, memory);
        let ok = result & 0xFF != 0;
        if heard {
            if ok {
                let made = crate::hooks::resource_at(buf as *const u8);
                if memory == 0 {
                    wcheap::created(made, data);
                } else {
                    wcheap::created_borrowed(made);
                }
            }
            wcheap::create_ended(ok);
        }
        result
    }
}

/// The title's making of a buffer over `memory`, over what the card reads
/// it in. A piece's address may come as the memory (the compute graph's
/// constants, [`uav_alias`]); the buffer's memory is then the piece's.
///
/// # Safety
/// As [`create`]; `memory` is that of `init`, 0 for none.
unsafe fn over(buf: usize, init: usize, memory: u64) -> u64 {
    // SAFETY: by the caller.
    unsafe {
        let original = |init: usize| call2(kept(&CREATE), buf as u64, init as u64);
        if pieces::holds(memory, 1) {
            let result = original(init);
            if result & 0xFF != 0
                && let Some(system) = pieces::system(memory)
            {
                put(buf + 0x18, system);
            }
            return result;
        }
        let len = get::<u32>(buf + 8).wrapping_mul(u32::from(get::<u16>(buf + 0xC) & 0xFFF));
        let piece = pieces::make(buf, get(buf), memory as usize, len as usize, get(buf + 0xE));
        let Some(piece) = piece else {
            return original(init);
        };
        // (The title reads these three fields of it, and here only the last.)
        let at_piece: [u64; 3] = [get(init), get(init + 8), piece];
        let result = original(at_piece.as_ptr() as usize);
        if result & 0xFF != 0 {
            put(buf + 0x18, memory);
        } else {
            pieces::unmade(piece);
        }
        result
    }
}

/// Before `gbuf_uav_alias_slot_create_q(slot, key, source) -> byte`: a
/// buffer the card writes, over the memory of `source`'s buffer (+0x10; its
/// size at +0x28) or, with none, over a copy of what is at +0x18. The
/// title takes the memory of the source's buffer (its +0x18), and is shown
/// a source whose buffer has its piece there.
extern "system" fn uav_alias(slot: u64, key: u64, source: usize) -> u64 {
    // SAFETY: the title's source, alive for this call; the function as it
    // was, which reads those three fields of it, and +0x18 of its buffer.
    unsafe {
        let original = |source: usize| call3(kept(&UAV_ALIAS), slot, key, source as u64);
        let buffer = get::<usize>(source + 0x10);
        let size = get::<u32>(source + 0x28);
        let piece = (buffer != 0)
            .then(|| pieces::alias_source(buffer, u64::from(size)))
            .flatten();
        let Some(piece) = piece else {
            return original(source);
        };
        let shown_buffer: [u64; 4] = [0, 0, 0, piece];
        let mut shown = [0u64; 6];
        shown[2] = shown_buffer.as_ptr() as u64;
        shown[5] = u64::from(size);
        original(shown.as_ptr() as usize)
    }
}

/// Before `tex_lock(lock) -> byte`: a lock that succeeded is told to the
/// write-combined heap.
extern "system" fn lock(lock: usize) -> u64 {
    // SAFETY: the lock the title passed and its resource, alive for this
    // call; the function as it was.
    unsafe {
        let result = call1(kept(&LOCK), lock as u64);
        if result & 0xFF != 0 && WCHEAP_LOCKS.load(Ordering::Relaxed) {
            wcheap::locked(crate::hooks::lock_at(lock as *const u8));
        }
        result
    }
}

/// Puts the pieces in the image at `base`. All or nothing: with some of the changes only, a piece's
/// address would be read as memory, or memory given to the card where a piece is. A build with no table,
/// or an image with other code, is an error that stops the run. Reserves nothing (the range is reserved
/// with the arena, `crate::hooks` `pager_init`). Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) -> Result<(), String> {
    let Some(p) = tempo_game::hooks::hooks(blake3_hex).and_then(|h| h.pieces) else {
        return Err("no table of the pieces' functions for this build (pieces): streamed buffers cannot be bound".into());
    };
    let changes = Changes {
        before: &[
            (&p.create, create as *const () as usize, &CREATE),
            (&p.lock, lock as *const () as usize, &LOCK),
            (&p.uav_alias, uav_alias as *const () as usize, &UAV_ALIAS),
        ],
        code: p.loads,
        ..Changes::default()
    };
    // SAFETY: the image is mapped at `base`, and has code at each place.
    if let Err(rva) = unsafe { changes.compare(base) } {
        return Err(format!(
            "the code at title+{rva:#x} is not what the table names (pieces): streamed buffers cannot be bound"
        ));
    }
    pieces::classes(base + p.placed_vtable, base + p.vertex_vtable);
    // SAFETY: the table is for this exact image, compared above; each hook has the signature of its
    // function; no title code runs yet.
    unsafe { changes.place(base, "pieces") };
    Ok(())
}
