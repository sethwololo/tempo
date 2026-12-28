//! A frame does not wait for the mixer to take its audio commands (`TEMPO_AUDIO_SLOTS`, on).
//!
//! The title hands each frame's audio commands to its mixer in one of two slots, and the mixer takes a
//! slot only once three mixes have ended after it was filled, 16 to 21 ms. A frame that finds its slot
//! still full waits for it, so the title cannot run faster than two frames in that time, some 107 a
//! second; on the console, at 60 at most, it never waits (docs/notes/audio-slots.md).
//!
//! Where the title is about to wait, the full slot's commands are kept here instead and the slot is given
//! back ([`keep`]), and the mixer runs what is kept before it looks at the slots ([`run_kept`]): in the
//! same order, at the same three mixes. A frame that would not have waited is left as it was. With
//! [`MOST`] slots kept the title waits as it always did, so a mixer that stops still stops it.
//!
//! That the two slots hold fast frames is larp-more-better 0.9.0's finding
//! (`apps/larp/src/native/audio_cmd_ring.rs` at `8f4174a`, GPL-3.0-or-later), which gives the client
//! eight slots of its own and replaces the title's functions for them; this is written anew.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use tempo_game::hooks::AudioSlots;

/// The most slots' commands kept at once, eight with the title's own two.
const MOST: usize = 6;
/// The mixes that end between a slot's filling and its taking, the title's own number.
const MIXES: u32 = 3;

/// The mixer's count of mixes ended.
const MIXES_ENDED: usize = 0x1548;
/// A client's slot being filled, and the number of the last one taken.
const FILLING: usize = 0xC8;
const TAKEN: usize = 0xD0;

/// A client's slot. The client has two, one after the other, at its start.
#[repr(C)]
struct Slot {
    header: usize,
    commands: usize,
    capacity: u32,
    _owned: u32,
    /// The bytes of `commands` in use.
    used: AtomicU32,
    _most_used: u32,
    _name: u32,
}

/// What the title and its mixer tell each other of a slot.
#[repr(C)]
struct Header {
    /// One when the slot may be filled.
    free: usize,
    _lock: [u32; 8],
    /// 1 from its filling to its taking.
    full: AtomicU8,
    /// The mixes that had ended when it was filled, and its number among the client's.
    mixes: AtomicU32,
    number: AtomicU32,
}

/// The title's walk of a slot's commands.
#[repr(C)]
struct Walk {
    slot: *const Slot,
    at: u32,
    seen: u32,
    _kept: u32,
}

/// The title's functions and data used here.
struct Title {
    /// The address of its table of clients.
    clients: usize,
    next: unsafe extern "system" fn(*mut Walk) -> usize,
    run: unsafe extern "system" fn(usize, usize),
    release: unsafe extern "system" fn(usize, u32) -> u64,
}

/// A slot's commands, taken before the mixer was to take them.
struct Kept {
    client: usize,
    /// Aligned as the slot's own memory is.
    commands: Vec<u128>,
    used: u32,
    mixes: u32,
    number: u32,
}

#[derive(Default)]
struct Queue {
    kept: VecDeque<Kept>,
    /// The memory of commands already run.
    spare: Vec<Vec<u128>>,
    count: u64,
}

static TITLE: OnceLock<Title> = OnceLock::new();
static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    kept: VecDeque::new(),
    spare: Vec::new(),
    count: 0,
});
static WAIT: AtomicUsize = AtomicUsize::new(0);
static TAKE: AtomicUsize = AtomicUsize::new(0);

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Takes the commands of the slot that `client` fills next, if they are still there, and gives the slot
/// back to be filled.
///
/// # Safety
/// `title` is the running title's, `client` one of its clients or negative, and only the thread that
/// fills the client's slots calls this.
unsafe fn keep(title: &Title, client: i32, queue: impl FnOnce() -> MutexGuard<'static, Queue>) {
    let Ok(client) = usize::try_from(client) else {
        return;
    };
    // SAFETY: the title's table and structures, as it reads them itself. While `full` is 1 only the
    // mixer touches the slot, and it does so under the lock taken here.
    unsafe {
        let clients = *(title.clients as *const usize);
        if clients == 0 {
            return;
        }
        let client = *((clients + 8 * client) as *const usize);
        let filling = *((client + FILLING) as *const u32) as usize;
        let slot = &*((client + filling * size_of::<Slot>()) as *const Slot);
        let Some(header) = (slot.header as *const Header).as_ref() else {
            return;
        };
        if header.full.load(Ordering::Acquire) & 1 == 0 {
            return;
        }
        let mut queue = queue();
        // The mixer may have taken it since.
        if header.full.load(Ordering::Acquire) & 1 == 0 || queue.kept.len() >= MOST {
            return;
        }
        let used = slot.used.load(Ordering::Acquire).min(slot.capacity);
        let mut commands = queue.spare.pop().unwrap_or_default();
        commands.clear();
        commands.resize((used as usize).div_ceil(16), 0);
        std::ptr::copy_nonoverlapping(
            slot.commands as *const u8,
            commands.as_mut_ptr().cast::<u8>(),
            used as usize,
        );
        queue.kept.push_back(Kept {
            client,
            commands,
            used,
            mixes: header.mixes.load(Ordering::Relaxed),
            number: header.number.load(Ordering::Relaxed),
        });
        queue.count += 1;
        if queue.count.is_power_of_two() {
            tracing::info!(
                count = queue.count,
                "audio commands: a frame's slot was still full, its commands kept for the mixer (said at each power of two)"
            );
        }
        slot.used.store(0, Ordering::Relaxed);
        header.full.store(0, Ordering::Release);
        (title.release)(header.free, 1);
    }
}

/// Runs the kept commands whose mixes have ended, oldest first, as the mixer runs a slot's.
///
/// # Safety
/// `title` is the running title's and `mixer` its mixer, on the mixer's thread.
unsafe fn run_kept(title: &Title, mixer: usize, queue: &mut Queue) {
    // SAFETY: the mixer's count, read on its own thread.
    let ended = unsafe { *((mixer + MIXES_ENDED) as *const u32) };
    let due = |kept: &Kept| ended >= kept.mixes.wrapping_add(MIXES);
    while queue.kept.front().is_some_and(due) {
        let Some(kept) = queue.kept.pop_front() else {
            return;
        };
        let slot = Slot {
            header: 0,
            commands: kept.commands.as_ptr() as usize,
            capacity: kept.used,
            _owned: 0,
            used: AtomicU32::new(kept.used),
            _most_used: 0,
            _name: 0,
        };
        let mut walk = Walk {
            slot: &slot,
            at: 0,
            seen: 0,
            _kept: 0,
        };
        // SAFETY: the title's own functions, on the thread it calls them on; the walk reads the slot's
        // commands and how many bytes are used, and both outlive it.
        unsafe {
            *((kept.client + TAKEN) as *mut u32) = kept.number;
            loop {
                let command = (title.next)(&mut walk);
                if command == 0 {
                    break;
                }
                (title.run)(mixer, command);
            }
        }
        queue.spare.push(kept.commands);
    }
}

/// In front of the title's wait for the slot `client` fills next.
extern "system" fn waiting(client: i32) -> u64 {
    if let Some(title) = TITLE.get() {
        // SAFETY: the title's own call, on the thread that fills the client's slots.
        unsafe { keep(title, client, queue) };
    }
    // SAFETY: the function as it was.
    let original: extern "system" fn(i32) -> u64 =
        unsafe { std::mem::transmute(WAIT.load(Ordering::Acquire)) };
    original(client)
}

/// In front of the mixer's taking of the slots, once a mix. The lock is held through it: a slot is
/// taken here or there, never by both.
extern "system" fn taking(mixer: usize) -> u64 {
    let mut queue = queue();
    if let Some(title) = TITLE.get() {
        // SAFETY: the title's own call, on the mixer's thread.
        unsafe { run_kept(title, mixer, &mut queue) };
    }
    // SAFETY: the function as it was.
    let original: extern "system" fn(usize) -> u64 =
        unsafe { std::mem::transmute(TAKE.load(Ordering::Acquire)) };
    original(mixer)
}

/// Puts both in place in the image at `base`, if it is a build we have them for. Call before the title
/// runs.
pub fn install(blake3_hex: &str, base: usize) {
    const WITHOUT: &str =
        "a frame waits for the mixer to take its audio commands, some 107 a second";
    if !tempo_switch::flag!("TEMPO_AUDIO_SLOTS", on) {
        tracing::info!("audio commands: left to the title's two slots (TEMPO_AUDIO_SLOTS=0)");
        return;
    }
    let Some(a) = tempo_game::hooks::hooks(blake3_hex).and_then(|h| h.audio_slots.as_ref()) else {
        tracing::warn!("hook: none for this build (audio slots): {WITHOUT}");
        return;
    };
    // SAFETY: the table is for this exact image (its hash): these are the functions' starts, with these
    // signatures.
    let title = unsafe { of(a, base) };
    let _ = TITLE.set(title);
    // The mixer's first: with only one of the two in place, nothing is kept that is not run.
    for (what, f, hook, original) in [
        ("taking", a.take, taking as *const () as usize, &TAKE),
        ("wait", a.wait, waiting as *const () as usize, &WAIT),
    ] {
        // SAFETY: as above; the entry bytes are whole instructions with no branch into them, and no
        // title code runs yet.
        let placed =
            unsafe { tempo_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, original) };
        if let Err(e) = placed {
            tracing::warn!(
                "hook: audio slots' {what} at title+{:#x} not placed: {e}; {WITHOUT}",
                f.rva
            );
            return;
        }
    }
    tracing::info!(
        "hook: a frame does not wait for its audio commands to be taken (TEMPO_AUDIO_SLOTS)"
    );
}

/// # Safety
/// `a` is the table of the image at `base`.
unsafe fn of(a: &AudioSlots, base: usize) -> Title {
    // SAFETY: by contract.
    unsafe {
        Title {
            clients: base + a.clients,
            next: std::mem::transmute::<usize, unsafe extern "system" fn(*mut Walk) -> usize>(
                base + a.next_command,
            ),
            run: std::mem::transmute::<usize, unsafe extern "system" fn(usize, usize)>(
                base + a.run_command,
            ),
            release: std::mem::transmute::<usize, unsafe extern "system" fn(usize, u32) -> u64>(
                base + a.release,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static RUN: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    static FREED: AtomicU32 = AtomicU32::new(0);

    /// Commands of four bytes, as the title's walk finds them.
    unsafe extern "system" fn next(walk: *mut Walk) -> usize {
        unsafe {
            let walk = &mut *walk;
            let slot = &*walk.slot;
            if walk.at >= slot.used.load(Ordering::Relaxed) {
                return 0;
            }
            walk.at += 4;
            slot.commands + walk.at as usize - 4
        }
    }

    unsafe extern "system" fn run(_: usize, command: usize) {
        RUN.lock()
            .unwrap()
            .push(unsafe { *(command as *const u32) });
    }

    unsafe extern "system" fn release(_: usize, count: u32) -> u64 {
        FREED.fetch_add(count, Ordering::Relaxed).into()
    }

    /// A client of two slots, the slots' headers and memory, and the table that names it.
    struct Client {
        words: Box<[u64; 0xD8 / 8]>,
        headers: Box<[Header; 2]>,
        memory: Box<[[u32; 16]; 2]>,
        table: Box<[usize; 1]>,
    }

    impl Client {
        fn new() -> Box<Client> {
            let header = || Header {
                free: 1,
                _lock: [0; 8],
                full: AtomicU8::new(0),
                mixes: AtomicU32::new(0),
                number: AtomicU32::new(0),
            };
            let mut c = Box::new(Client {
                words: Box::new([0; 0xD8 / 8]),
                headers: Box::new([header(), header()]),
                memory: Box::new([[0; 16]; 2]),
                table: Box::new([0]),
            });
            c.table[0] = c.words.as_ptr() as usize;
            for i in 0..2 {
                let slot = Slot {
                    header: &raw const c.headers[i] as usize,
                    commands: c.memory[i].as_ptr() as usize,
                    capacity: 64,
                    _owned: 0,
                    used: AtomicU32::new(0),
                    _most_used: 0,
                    _name: 0,
                };
                unsafe { c.words.as_mut_ptr().cast::<Slot>().add(i).write(slot) };
            }
            c
        }

        /// The title's filling of slot `i` with `commands`, ended at `mixes`, then its turn to `next`.
        fn fill(&mut self, i: usize, commands: &[u32], mixes: u32, number: u32, next: u64) {
            self.memory[i][..commands.len()].copy_from_slice(commands);
            let slot = unsafe { &*self.words.as_ptr().cast::<Slot>().add(i) };
            slot.used
                .store(4 * commands.len() as u32, Ordering::Relaxed);
            self.headers[i].mixes.store(mixes, Ordering::Relaxed);
            self.headers[i].number.store(number, Ordering::Relaxed);
            self.headers[i].full.store(1, Ordering::Release);
            self.words[FILLING / 8] = next;
        }

        fn taken(&self) -> u32 {
            unsafe { *self.words.as_ptr().cast::<u8>().add(TAKEN).cast::<u32>() }
        }
    }

    /// A slot still full is kept and given back, and its commands run in their order once three mixes
    /// have ended; a slot already taken is left alone, and so is one past the most kept.
    #[test]
    fn a_full_slot_is_kept_and_run_when_it_is_due() {
        static KEPT: Mutex<Queue> = Mutex::new(Queue {
            kept: VecDeque::new(),
            spare: Vec::new(),
            count: 0,
        });
        let lock = || KEPT.lock().unwrap();
        let mut client = Client::new();
        let title = Title {
            // Where the table's address is held.
            clients: &raw const client.table as usize,
            next,
            run,
            release,
        };
        let mut mixer = vec![0u32; MIXES_ENDED / 4 + 1];
        let mixer_at = mixer.as_ptr() as usize;

        // Nothing full: nothing kept.
        unsafe { keep(&title, 0, lock) };
        unsafe { keep(&title, -1, lock) };
        assert_eq!(lock().kept.len(), 0);

        client.fill(0, &[1, 2, 3], 10, 7, 1);
        client.fill(1, &[4, 5], 11, 8, 0);
        unsafe { keep(&title, 0, lock) };
        assert_eq!((lock().kept.len(), FREED.load(Ordering::Relaxed)), (1, 1));
        assert_eq!(client.headers[0].full.load(Ordering::Relaxed), 0);
        client.fill(0, &[6], 11, 9, 1);
        unsafe { keep(&title, 0, lock) };
        assert_eq!((lock().kept.len(), FREED.load(Ordering::Relaxed)), (2, 2));

        for (ended, ran, taken) in [
            (12, &[][..], 0),
            (13, &[1, 2, 3][..], 7),
            (14, &[1, 2, 3, 4, 5][..], 8),
        ] {
            mixer[MIXES_ENDED / 4] = ended;
            unsafe { run_kept(&title, mixer_at, &mut lock()) };
            assert_eq!(*RUN.lock().unwrap(), ran);
            assert_eq!(client.taken(), taken);
        }

        // With the most kept, the slot stays full and the title waits.
        for n in 0..MOST as u32 + 1 {
            client.fill(1, &[n], 20, n, 1);
            unsafe { keep(&title, 0, lock) };
        }
        assert_eq!(lock().kept.len(), MOST);
        assert_eq!(client.headers[1].full.load(Ordering::Relaxed), 1);
    }
}
