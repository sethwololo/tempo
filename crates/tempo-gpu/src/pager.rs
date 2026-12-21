//! The layer's allocator of streamed memory, in place of the title's pager.
//!
//! **What it replaces.** The title's pager hands streamed resources
//! address ranges in two windows (A for the CPU, B for the GPU) and
//! maps pool pages under them with page-mapping calls on its own copy
//! queue. Here the windows are one
//! arena of ordinary title memory, write-watched like any plain reservation
//! (`crate::watch`), and nothing is mapped or unmapped in it: the
//! front end replaces the pager's entry points whole (`apps/tempo`
//! `hooks::stream_pager`) and they call this module. `xmem_pager_init`
//! publishes the arena as both windows, so every address the title derives
//! from them (window B to A and back) is the arena address itself; the
//! title's own windows stay reserved and idle.
//!
//! **The arena.** A reservation of the window's size in the title's own
//! window's address range, made by the runtime as the title's plain
//! reservations are (`tempo_hle` xmem `XMemVirtualAlloc`, registered in
//! `crate::regions`). Its pages are committed where the title's pager
//! mapped pool pages and decommitted where it unmapped them: a block's
//! first pages, as many as its chunk's size rounded to 64 KiB (the title
//! maps no more of a block), and a small page, at the hand-out; all of them
//! when the block or the emptied small page goes back to the free ones
//! (one a storage read still writes: when it leaves its rest; slots given
//! back in a small page that keeps other owners stay committed with it). So
//! what the
//! process has committed of the arena is what is handed out, and a title
//! or layer access to memory given back faults as it would on the console
//! once the unmap ran, where it read whatever the next owner wrote. The
//! layer's own reads of title memory at an address it holds from before a
//! release go through the kernel and fail there (`crate::safecopy`). Two
//! of its accesses come after the recording. The rectangle expansion
//! (`crate::draw`) reads its vertices at the submission: a streamed
//! buffer's only where a pipeline got no rectangle stage and its vertex
//! buffer is a piece (the pieces' line counts those reads). It reads a
//! piece's system copy with a copy that fails instead of faulting
//! (`crate::safecopy` `copy_known`): a page decommitted by then leaves the
//! rectangles zeroed and not drawn (counted in the pieces' line), and one
//! handed out again holds the next owner's bytes, as on the console. A
//! read-back's rows (`crate::host` `read_backs`) are written to the
//! address of the title's buffer object, which for a streamed buffer is
//! its piece's and no memory at all (`crate::pieces`).
//!
//! **The shapes.** As the title's pager hands them out:
//! - A chunk of over 61441 bytes gets a block of its own: 64 KiB pages, a
//!   power of two of them, aligned to the block's size, from a buddy
//!   allocator over the arena's pages ([`Buddy`]); the lowest free address
//!   that fits is taken.
//! - A smaller chunk gets 4 KiB slots in a small page (one 64 KiB page of 16
//!   slots); a chunk of the CPU (a resource map's virtual chunk) and one of
//!   the GPU (a physical chunk) never share a page. The first run of free
//!   slots that fits is taken, in the lowest page that has one.
//! - A map with a page count (`small_pages`, the trim of its last virtual
//!   chunk) gives back all of that chunk but its first slots: its page
//!   becomes a small page whose first `small_pages` slots stay handed out.
//!
//! **The budget.** The title's counter `g_mem_stream_pool_used` is kept as
//! the title's pager keeps it, under the title's own lock
//! (`g_xmem_pager_lock`, through the title's lock functions): a block adds
//! its chunk's size rounded to 64 KiB at the map's success, a new small
//! page adds 64 KiB, a small page emptied takes it back. A map whose
//! estimate does not fit under `g_mem_stream_pool_budget` is refused and
//! sets `g_mem_stream_starved`; a new small page is refused when the
//! counter stands at the budget. The peak is kept. This module keeps its
//! own count from what it holds, for the frame line beside the title's.
//!
//! **The GPU side.** Nothing of the arena is on the card: a buffer whose
//! memory lies in it has a piece of the layer's buffers (`crate::pieces`),
//! made from its bytes there and released when the memory comes back here
//! (a block, a small page's slots), and the ray-tracing structures named
//! in that memory end with it (`crate::rt::released`). Mip levels hold no
//! range of the arena: they are held under handles (`crate::mips`). A
//! loaded texture's bytes come with its chunk and go to the card under a
//! handle at the place; the pages that hold nothing else stay handed out
//! and committed, their content given up (`crate::streamed::placed`). Where
//! the title's pager would have unmapped pages of window B, the texture
//! events hear it (`crate::texevents::unmapped`).
//!
//! **Reads in flight.** The title's pager counts a block's users: a storage
//! read into a block holds it from its enqueue to its batch's poll, so a
//! block released meanwhile is not handed out again until the read is done.
//! Here a block or an emptied small page that a read the layer serves still
//! writes ([`install`]'s question, answered by the storage queue) rests
//! until it does not, and is looked at again before the next block is taken.
//! The title's count leaves at the release, as the title's does.
//!
//! Slots given back in a small page that keeps other owners rest the same
//! way, each on its own ([`Small::resting`]): a slot a read still writes is
//! neither handed out nor free, so the read's bytes never land in the next
//! owner's chunk. The read itself is asked, so one that failed or was
//! dropped holds nothing, and reads that overlap need no count. Resting
//! slots are looked at again only when their class would otherwise take
//! another page, once for a map. After VODKA (skuza-oss/vodka,
//! GPL-3.0-or-later), `crates/larp-gpu/src/pager.rs` at its c21b51c, the
//! port of its pull request #4232 by v8816 (64aa40e605); written here for
//! this file's shape, with tests of its own.
//!
//! **Checks.** A wrong hand-out corrupts memory silently. Every hand-out is
//! taken from free space only, so two live ones cannot overlap; every
//! release is checked against what is live there (a block of that shape, or
//! slots all handed out), and one that does not match is refused and said
//! loudly (`Counts::breach`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

/// The pager's page and a small page's slot.
pub const PAGE: usize = 64 << 10;
const SLOT: usize = 4 << 10;
/// The smallest chunk that gets a block of its own (the title's
/// `xmem_pager_alloc_resource_map`: a chunk of 0 to 61441 bytes gets slots).
const BIG: u64 = 61442;
/// Orders of the buddy allocator: blocks of 1 to 2^MAX_ORDER pages.
const MAX_ORDER: usize = 20;

/// Where the title keeps what the allocator works with: offsets resolved to
/// addresses in its image.
#[derive(Clone, Copy, Debug)]
pub struct Title {
    /// `g_xmem_pager_lock` and the title's functions that take and give
    /// it (`fn(&lock)`).
    pub lock: usize,
    pub lock_fn: usize,
    pub unlock_fn: usize,
    /// `g_mem_stream_pool_used`, `g_mem_stream_pool_budget` (eight bytes
    /// each), `g_mem_stream_starved` (a byte) and the peak of the used
    /// count (eight bytes).
    pub used: usize,
    pub budget: usize,
    pub starved: usize,
    pub peak: usize,
    /// `g_mem_stream_category_budgets`: [`CATEGORIES`] budgets of eight
    /// bytes each.
    pub categories: usize,
}

/// The title's streaming categories, each with a budget of its own.
const CATEGORIES: usize = 10;

/// One allocator of streamed memory: where the title keeps what it works
/// with, the arena it serves, what is handed out of it and its counts. The
/// process has one ([`install`]); a test makes its own.
struct Pager {
    /// Where the title keeps the allocator's lock and counters.
    title: Title,
    /// Whether a storage read the layer serves, not finished, writes `[at, at +
    /// len)` (`tempo_hle` dstorage `destination_in_flight`).
    in_flight: fn(usize, usize) -> bool,
    /// The pool budget the launch asked for, in bytes; 0 for the title's own
    /// ([`Pager::lower_budget`]).
    asked: u64,
    /// The arena's start and length, from [`Pager::open`]; read without the lock.
    arena: [AtomicUsize; 2],
    /// The length of the reservation [`Pager::open`] was given, which the title is told as its
    /// windows' size (the arena is its whole 64 KiB pages).
    reserved: AtomicUsize,
    /// What is handed out; none before [`Pager::open`]. Taken under the title's lock.
    state: Mutex<Option<State>>,
    counts: Arc<Counts>,
}

/// The process's allocator ([`install`]).
static PAGER: OnceLock<Pager> = OnceLock::new();

fn pager() -> &'static Pager {
    PAGER
        .get()
        .expect("the allocator is installed before the title runs")
}

/// Whether any of `[at, at + len)` lies in the address range of streamed memory: the
/// reservation published as the pager's windows, `[base, base + its size)` as the title tests
/// an address against them (false before [`open`]). No buffer of `crate::rt` that holds
/// ray-tracing structures has a card range that meets it, so a structure's card address is
/// never a prebuilt structure's title address, nor an address the title would rebase as one
/// of its windows'.
pub(crate) fn meets_window(at: u64, len: u64) -> bool {
    PAGER.get().is_some_and(|p| p.meets_window(at, len))
}

/// Whether `[at, at + len)` lies in the arena (none before [`open`]).
pub(crate) fn in_arena(at: usize, len: usize) -> bool {
    PAGER.get().is_some_and(|p| p.in_arena(at, len))
}

/// The front end replaced the pager's entry points; `title` is where the
/// title keeps its lock and counters, `in_flight` whether a storage read
/// still writes a range, `budget` the pool budget the launch asked for in
/// place of the title's ([`Pager::lower_budget`]). Call before the title runs.
pub fn install(title: Title, in_flight: fn(usize, usize) -> bool, budget: Option<u64>) {
    let _ = PAGER.set(Pager::new(title, in_flight, budget));
}

/// The arena `[base, base + len)` was reserved (in place of
/// `xmem_pager_init`): hand-outs come from it from now on.
pub fn open(base: usize, len: usize) {
    pager().open(base, len);
    // A structure buffer made before the range was known may meet it (counted).
    crate::rt::window_opened(base as u64, len as u64);
}

impl Pager {
    /// An allocator with no arena yet; the arguments are [`install`]'s.
    fn new(title: Title, in_flight: fn(usize, usize) -> bool, budget: Option<u64>) -> Pager {
        Pager {
            title,
            in_flight,
            asked: budget.unwrap_or(0),
            arena: [AtomicUsize::new(0), AtomicUsize::new(0)],
            reserved: AtomicUsize::new(0),
            state: Mutex::new(None),
            counts: Arc::new(Counts::new()),
        }
    }

    fn state(&self) -> MutexGuard<'_, Option<State>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn meets_window(&self, at: u64, len: u64) -> bool {
        let (base, size) = (
            self.arena[0].load(Relaxed) as u64,
            self.reserved.load(Relaxed) as u64,
        );
        size != 0 && at < base + size && base < at.saturating_add(len.max(1))
    }

    fn in_arena(&self, at: usize, len: usize) -> bool {
        let (base, size) = (self.arena[0].load(Relaxed), self.arena[1].load(Relaxed));
        size != 0 && at >= base && at.checked_add(len).is_some_and(|end| end <= base + size)
    }

    /// The budget the launch asked for (`tempo run --stream-budget`) takes
    /// the place of the title's, with the category budgets lowered in its
    /// ratio.
    ///
    /// The title's budgets are constants its graphics init sets by the console
    /// it sees (`xmem_set_stream_budgets`: the pool's and one for each
    /// category), sized for a console's memory; it asks the system nothing.
    /// The card's memory the layer takes for streamed textures and buffers
    /// follows what the title streams, so a card with less memory than the
    /// console needs the title to stream less, and the budgets are the title's
    /// own means for that: its fit lowers the level caps of the lowest
    /// priority owners of a category that is over its budget, and a hand-out
    /// past the pool's is refused. Lowering the pool's alone would refuse
    /// loads without telling the fit what to thin, hence the categories.
    ///
    /// Called from [`Pager::open`]: the title's init calls the pager's init right
    /// after it has set the budgets and has read the pool's for nothing but
    /// that call's arguments, and no hand-out comes before it. A budget is a
    /// multiple of 64 KiB, as the title counts its use (a small page is
    /// refused where the use equals the budget). Only lower: one at or above
    /// the title's leaves the title's.
    fn lower_budget(&self) {
        let asked = self.asked & !0xFFFF;
        if asked == 0 {
            return;
        }
        let t = &self.title;
        // SAFETY: the title's pool budget, eight bytes in its mapped image.
        let own = unsafe { (t.budget as *const u64).read_volatile() };
        if own == 0 || asked >= own {
            tracing::warn!(
                asked_mb = asked >> 20,
                title_mb = own >> 20,
                "streamed memory: the budget asked for (--stream-budget) is not below the title's, which stays"
            );
            return;
        }
        let mut categories = [[0u64; 2]; CATEGORIES];
        for (i, c) in categories.iter_mut().enumerate() {
            let at = (t.categories + i * 8) as *mut u64;
            // SAFETY: the title's ten budgets, eight bytes each, in its mapped
            // image; its init thread is in the pager's init and nothing reads
            // them before a hand-out.
            unsafe {
                c[0] = at.read_volatile();
                c[1] = ((u128::from(c[0]) * u128::from(asked) / u128::from(own)) as u64) & !0xFFFF;
                at.write_volatile(c[1]);
            }
        }
        // SAFETY: the title's pool budget, as above.
        unsafe { (t.budget as *mut u64).write_volatile(asked) };
        let mb = |i: usize| {
            categories
                .iter()
                .map(|c| format!("{:.1}", c[i] as f64 / 1048576.0))
                .collect::<Vec<_>>()
                .join(", ")
        };
        tracing::info!(
            "streamed memory: the title's pool budget lowered from {} MB to {} MB (--stream-budget), its category budgets from {} MB to {} MB",
            own >> 20,
            asked >> 20,
            mb(0),
            mb(1)
        );
    }

    /// [`open`]: the arena is this allocator's from now on.
    fn open(&self, base: usize, len: usize) {
        let pages = (len / PAGE) as u32;
        self.reserved.store(len, Relaxed);
        self.arena[0].store(base, Relaxed);
        self.arena[1].store(pages as usize * PAGE, Relaxed);
        *self.state() = Some(State::new(base, pages, self.in_flight, self.counts.clone()));
        self.lower_budget();
        tracing::debug!(
            base = format_args!("{base:#x}"),
            len = format_args!("{:#x}", pages as usize * PAGE),
            "streamed memory: the layer's allocator serves the pager's hand-outs from this arena (both of the pager's \
         windows)"
        );
    }
}

/// The arena of `len` bytes could not be reserved: the pager's windows
/// stay unset (said).
pub fn not_reserved(len: usize) {
    tracing::error!(
        len = format_args!("{len:#x}"),
        "streamed memory: the arena could not be reserved; the pager's windows stay unset"
    );
}

/// The title's lock, held while this lives.
struct Locked<'a>(&'a Title);

impl Locked<'_> {
    fn take(t: &Title) -> Locked<'_> {
        // SAFETY: the title's lock function on its lock, as its pager calls it.
        let lock: extern "system" fn(usize) = unsafe { std::mem::transmute(t.lock_fn) };
        lock(t.lock);
        Locked(t)
    }
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        // SAFETY: as above.
        let unlock: extern "system" fn(usize) = unsafe { std::mem::transmute(self.0.unlock_fn) };
        unlock(self.0.lock);
    }
}

impl Locked<'_> {
    fn used(&self) -> u64 {
        // SAFETY: the title's counter, eight bytes in its image; written
        // under the lock this holds.
        unsafe { (self.0.used as *const u64).read_volatile() }
    }
    fn set_used(&self, v: u64) {
        // SAFETY: as above.
        unsafe { (self.0.used as *mut u64).write_volatile(v) }
    }
    fn budget(&self) -> u64 {
        // SAFETY: as above.
        unsafe { (self.0.budget as *const u64).read_volatile() }
    }
    fn starve(&self) {
        // SAFETY: the title's flag, a byte in its image.
        unsafe { (self.0.starved as *mut u8).write_volatile(1) }
    }
    fn peak(&self) {
        let used = self.used();
        // SAFETY: the title's peak, eight bytes in its image.
        unsafe {
            let peak = self.0.peak as *mut u64;
            if peak.read_volatile() < used {
                peak.write_volatile(used);
            }
        }
    }
}

/// What a block was handed out for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// A resource map's virtual chunk: the CPU's.
    Cpu,
    /// A physical chunk: the GPU's.
    Gpu,
}

#[derive(Clone, Copy, Debug)]
struct Block {
    order: u8,
    kind: Kind,
    /// Its first pages that are committed: its chunk's.
    committed: u32,
}

/// A small page: whether it holds GPU chunks, and which of its 16 slots are
/// handed out.
#[derive(Clone, Copy, Debug)]
struct Small {
    gpu: bool,
    used: u16,
    /// Slots given back that a storage read still wrote when last asked:
    /// not handed out and not free ([`State::settle_slots`]). None of them
    /// is in `used`, and the page has at least one slot in `used`.
    resting: u16,
}

impl Small {
    /// The slots a hand-out may not take: handed out, or resting.
    fn occupied(self) -> u16 {
        self.used | self.resting
    }
}

/// The longest run of free slots in a small page's bitmap: its start and
/// length.
fn longest_free(used: u16) -> (u32, u32) {
    let (mut best, mut at, mut run) = ((0, 0), 0, 0);
    for slot in 0..16 {
        if used >> slot & 1 == 0 {
            if run == 0 {
                at = slot;
            }
            run += 1;
            if run > best.1 {
                best = (at, run);
            }
        } else {
            run = 0;
        }
    }
    best
}

/// The first run of `n` free slots in a small page's bitmap.
fn first_fit(used: u16, n: u32) -> Option<u32> {
    let mask = ((1u32 << n) - 1) as u16;
    (0..=16 - n).find(|&slot| used & (mask << slot) == 0)
}

/// The buddy allocator over the arena's pages: free blocks by order, each
/// at a page aligned to its size.
struct Buddy {
    free: Vec<BTreeSet<u32>>,
}

impl Buddy {
    fn new(pages: u32) -> Buddy {
        let mut free = vec![BTreeSet::new(); MAX_ORDER + 1];
        let mut at = 0u32;
        while at < pages {
            let order = (0..=MAX_ORDER as u32)
                .rev()
                .find(|&k| at.is_multiple_of(1 << k) && at as u64 + (1u64 << k) <= pages as u64)
                .unwrap_or(0);
            free[order as usize].insert(at);
            at += 1 << order;
        }
        Buddy { free }
    }

    /// A block of 2^`order` pages: the lowest free one that fits.
    fn take(&mut self, order: usize) -> Option<u32> {
        let (mut k, at) = (order..=MAX_ORDER)
            .filter_map(|k| Some((k, *self.free[k].first()?)))
            .min_by_key(|&(_, at)| at)?;
        self.free[k].remove(&at);
        while k > order {
            k -= 1;
            self.free[k].insert(at + (1 << k));
        }
        Some(at)
    }

    fn give(&mut self, mut at: u32, mut order: usize) {
        while order < MAX_ORDER {
            let buddy = at ^ (1 << order);
            if !self.free[order].remove(&buddy) {
                break;
            }
            at = at.min(buddy);
            order += 1;
        }
        self.free[order].insert(at);
    }
}

/// The order of the block for `bytes`: the power of two of pages that holds
/// them.
fn order_for(bytes: u64) -> usize {
    let pages = bytes.div_ceil(PAGE as u64).max(1);
    pages.next_power_of_two().trailing_zeros() as usize
}

fn round64k(bytes: u64) -> u64 {
    bytes.wrapping_add(0xFFFF) & !0xFFFF
}

struct State {
    base: usize,
    pages: u32,
    buddy: Buddy,
    /// Live blocks by first page.
    blocks: BTreeMap<u32, Block>,
    /// Small pages by page, and per class (CPU 0, GPU 1) and longest free
    /// run (1 to 16) the pages that have it.
    small: BTreeMap<u32, Small>,
    runs: [[BTreeSet<u32>; 17]; 2],
    /// Blocks given back while a storage read still wrote them (first
    /// page, order and committed pages): free again once it does not
    /// ([`State::settle`]).
    resting: Vec<(u32, usize, u32)>,
    /// The small pages with resting slots ([`Small::resting`]), each once.
    resting_small: Vec<u32>,
    /// What is handed out, by the allocator's own count: blocks of chunks
    /// (their chunks' bytes rounded to 64 KiB), small pages (64 KiB each).
    counted: u64,
    /// bandaid, [`keep_pages`]: the pages free again but left committed, a
    /// bit each, and how many.
    kept_bits: Vec<u64>,
    kept: u32,
    /// Its allocator's question to the storage queue and its counts.
    in_flight: fn(usize, usize) -> bool,
    counts: Arc<Counts>,
}

/// bandaid, `TEMPO_ARENA_KEEP=<MB>` (256 by default; `off` or `0` keeps none): up to that many MB of
/// the arena's pages given back stay committed, in place of a decommit
/// (`VirtualFree`) at each block or small page given back and a commit of
/// fresh pages, zero-filled by the system at their first touch, at the next
/// hand-out there. A hand-out still commits its pages as before (which,
/// for pages still committed, only sets them read-write), so the title
/// finds them as before but for their bytes: the last owner's, as on the
/// console, where the pager's pool pages are not cleared either; and an
/// access to memory given back reads those instead of faulting, again as
/// on the console. The pages kept count as committed in the line.
fn keep_pages() -> u32 {
    static PAGES: OnceLock<u32> = OnceLock::new();
    *PAGES.get_or_init(|| {
        let mb: u64 = tempo_switch::value_or("TEMPO_ARENA_KEEP", "256").and_then(|v| v.parse().ok()).unwrap_or(0);
        let pages = (mb.min(1 << 20) << 20) / PAGE as u64;
        if pages > 0 {
            tracing::info!(
                mb,
                "streamed memory: up to {mb} MB of the arena given back stays committed, without a decommit and a fresh \
                 commit (TEMPO_ARENA_KEEP)"
            );
        }
        pages as u32
    })
}

impl State {
    fn new(
        base: usize,
        pages: u32,
        in_flight: fn(usize, usize) -> bool,
        counts: Arc<Counts>,
    ) -> State {
        State {
            in_flight,
            counts,
            base,
            pages,
            buddy: Buddy::new(pages),
            blocks: BTreeMap::new(),
            small: BTreeMap::new(),
            runs: std::array::from_fn(|_| std::array::from_fn(|_| BTreeSet::new())),
            resting: Vec::new(),
            resting_small: Vec::new(),
            counted: 0,
            kept_bits: vec![0; (pages as usize).div_ceil(64)],
            kept: 0,
        }
    }

    /// The `pages` committed pages from `page`, of a block or small page
    /// going back to the free ones: kept committed while [`keep_pages`]
    /// has room, else decommitted ([`State::decommit`]).
    fn let_go(&mut self, page: u32, pages: u32) {
        let keep = keep_pages();
        if keep > 0 && self.kept + pages <= keep {
            for p in page..page + pages {
                let (w, b) = ((p / 64) as usize, p % 64);
                if let Some(word) = self.kept_bits.get_mut(w)
                    && *word & 1 << b == 0
                {
                    *word |= 1 << b;
                    self.kept += 1;
                }
            }
            self.counts.add(KEPT_GIVEN, 1);
            return;
        }
        self.decommit(page, pages);
    }

    /// Pages from `page` handed out again: those kept committed are no
    /// more counted as kept.
    fn unkeep(&mut self, page: u32, pages: u32) {
        if self.kept == 0 {
            return;
        }
        for p in page..page + pages {
            let (w, b) = ((p / 64) as usize, p % 64);
            if let Some(word) = self.kept_bits.get_mut(w)
                && *word & 1 << b != 0
            {
                *word &= !(1 << b);
                self.kept -= 1;
                self.counts.add(KEPT_TAKEN, 1);
            }
        }
    }

    fn address(&self, page: u32) -> usize {
        self.base + page as usize * PAGE
    }

    /// The arena page of `address`, if it lies in the arena.
    fn page_of(&self, address: usize) -> Option<u32> {
        let off = address.checked_sub(self.base)?;
        let page = (off / PAGE) as u32;
        (page < self.pages).then_some(page)
    }

    /// Whether a storage read still writes the block of 2^`order` pages at
    /// `page`.
    fn written(&self, page: u32, order: usize) -> bool {
        self.written_range(self.address(page), PAGE << order)
    }

    /// Whether a storage read still writes `[at, at + len)`. Each ask walks
    /// the storage requests under the scheduler's lock, with this
    /// allocator's held: counted, with its time.
    fn written_range(&self, at: usize, len: usize) -> bool {
        let started = std::time::Instant::now();
        let written = (self.in_flight)(at, len);
        self.counts.add(IN_FLIGHT_ASKS, 1);
        self.counts
            .add(IN_FLIGHT_NS, started.elapsed().as_nanos() as u64);
        written
    }

    /// The slots of `mask`, slots of the small page at `page`, that a
    /// storage read still writes. One ask over their whole span; only a
    /// span of several slots that a read does write is asked slot by slot,
    /// so that the slots beside the read's go free.
    fn written_slots(&self, page: u32, mask: u16) -> u16 {
        debug_assert_ne!(mask, 0);
        let base = self.address(page);
        let first = mask.trailing_zeros() as usize;
        let end = 16 - mask.leading_zeros() as usize;
        if !self.written_range(base + first * SLOT, (end - first) * SLOT) {
            return 0;
        }
        if end == first + 1 {
            return mask;
        }
        (first..end)
            .filter(|&i| mask & 1 << i != 0 && self.written_range(base + i * SLOT, SLOT))
            .fold(0, |written, i| written | 1 << i)
    }

    /// The resting slots of the class's small pages that no read writes any
    /// more are free again.
    fn settle_slots(&mut self, gpu: bool) {
        let mut pages = std::mem::take(&mut self.resting_small);
        pages.retain(|&page| {
            let mut s = self.small[&page];
            if s.gpu == gpu {
                let still = self.written_slots(page, s.resting);
                if still != s.resting {
                    s.resting = still;
                    self.set_small(page, s);
                }
            }
            s.resting != 0
        });
        self.resting_small = pages;
    }

    /// The lowest small page of the class with `n` free slots in a row.
    fn page_with_run(&self, n: u32, gpu: bool) -> Option<u32> {
        (n as usize..=16)
            .filter_map(|run| self.runs[usize::from(gpu)][run].first().copied())
            .min()
    }

    /// A block nothing holds any more, its first `committed` pages
    /// committed, goes back to the free ones and its pages to the system,
    /// unless a storage read still writes it: then it rests as it is.
    fn give(&mut self, page: u32, order: usize, committed: u32) {
        if self.written(page, order) {
            self.resting.push((page, order, committed));
            self.counts.add(RESTED, 1);
        } else {
            self.let_go(page, committed);
            self.buddy.give(page, order);
        }
    }

    /// The resting blocks whose reads are done go back to the free ones.
    fn settle(&mut self) {
        if self.resting.is_empty() {
            return;
        }
        let resting = std::mem::take(&mut self.resting);
        for (page, order, committed) in resting {
            if self.written(page, order) {
                self.resting.push((page, order, committed));
            } else {
                self.let_go(page, committed);
                self.buddy.give(page, order);
            }
        }
    }

    /// Commits `pages` pages from `page`, which a hand-out takes from the
    /// free ones (none of them committed); false if the host refused.
    fn commit(&mut self, page: u32, pages: u32) -> bool {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, PAGE_READWRITE, VirtualAlloc};
        let _zone = tempo_tracy::zone_fine!("streamed: arena pages committed");
        let started = std::time::Instant::now();
        let (at, len) = (self.address(page), pages as usize * PAGE);
        // SAFETY: inside the arena's reservation, which is ours.
        let done = unsafe { VirtualAlloc(at as *const _, len, MEM_COMMIT, PAGE_READWRITE) };
        self.counts
            .add(SYSTEM_NS, started.elapsed().as_nanos() as u64);
        if done.is_null() {
            tracing::error!(
                at = format_args!("{at:#x}"),
                len = format_args!("{len:#x}"),
                error = std::io::Error::last_os_error().to_string(),
                "streamed memory: the host refused to commit pages of the arena; the hand-out is refused"
            );
            return false;
        }
        self.counts.add(COMMITS, 1);
        // Pages kept committed (`keep_pages`) were counted already.
        let kept_before = self.kept;
        self.unkeep(page, pages);
        self.counts.committed.fetch_add(
            len as u64 - u64::from(kept_before - self.kept) * PAGE as u64,
            Relaxed,
        );
        true
    }

    /// The `pages` committed pages from `page`, of a block that goes back
    /// to the free ones, go back to the system. Refused (said): they stay
    /// committed and counted, a later hand-out's commit finds them so, and
    /// the count of committed bytes runs high by them from then on.
    fn decommit(&self, page: u32, pages: u32) {
        use windows_sys::Win32::System::Memory::{MEM_DECOMMIT, VirtualFree};
        let _zone = tempo_tracy::zone_fine!("streamed: arena pages decommitted");
        let started = std::time::Instant::now();
        let (at, len) = (self.address(page), pages as usize * PAGE);
        // SAFETY: pages of the arena's reservation that nothing is handed
        // out in and no storage read writes (`give`, `settle`).
        let done = unsafe { VirtualFree(at as *mut _, len, MEM_DECOMMIT) } != 0;
        self.counts
            .add(SYSTEM_NS, started.elapsed().as_nanos() as u64);
        if !done {
            tracing::error!(
                at = format_args!("{at:#x}"),
                len = format_args!("{len:#x}"),
                error = std::io::Error::last_os_error().to_string(),
                "streamed memory: the host refused to decommit pages of the arena; they stay committed"
            );
            return;
        }
        self.counts.add(DECOMMITS, 1);
        self.counts.committed.fetch_sub(len as u64, Relaxed);
    }

    /// A block that holds `bytes`, handed out as `kind`: it counts `bytes`
    /// (a multiple of 64 KiB).
    fn block(&mut self, bytes: u64, kind: Kind) -> Option<usize> {
        let order = order_for(bytes);
        self.settle();
        let Some(page) = self.buddy.take(order) else {
            self.counts.add(REFUSED_ROOM, 1);
            return None;
        };
        let committed = (round64k(bytes) / PAGE as u64) as u32;
        if !self.commit(page, committed) {
            self.buddy.give(page, order);
            self.counts.add(REFUSED_ROOM, 1);
            return None;
        }
        self.blocks.insert(
            page,
            Block {
                order: order as u8,
                kind,
                committed,
            },
        );
        self.counted += round64k(bytes);
        Some(self.address(page))
    }

    /// Gives back the block at `address` that was handed out as `kind` for
    /// `bytes`: its bytes counted, or None (said) if no such block is live.
    fn unblock(&mut self, address: usize, bytes: u64, kind: Kind, what: &str) -> Option<Block> {
        let page = self
            .page_of(address)
            .filter(|&p| self.address(p) == address);
        let Some((page, b)) = page.and_then(|p| Some((p, *self.blocks.get(&p)?))) else {
            self.counts.breach(format_args!(
                "{what}: {address:#x}+{bytes:#x} is no block handed out; nothing is given back"
            ));
            return None;
        };
        if b.kind != kind || (PAGE << b.order) < round64k(bytes) as usize {
            self.counts.breach(format_args!(
                "{what}: {address:#x}+{bytes:#x} does not match the block handed out there ({:?}, {:#x} bytes); \
                 nothing is given back",
                b.kind,
                PAGE << b.order
            ));
            return None;
        }
        self.blocks.remove(&page);
        self.give(page, b.order as usize, b.committed);
        self.counted = self.counted.saturating_sub(round64k(bytes));
        // The buffers whose memory lies in it have their pieces released, and the
        // ray-tracing structures named in it end.
        crate::pieces::released(address, PAGE << b.order);
        crate::rt::released(address, PAGE << b.order);
        Some(b)
    }

    fn index(&mut self, page: u32, s: Small, on: bool) {
        let occupied = s.occupied();
        let run = if occupied == u16::MAX {
            0
        } else {
            longest_free(occupied).1
        } as usize;
        if run == 0 {
            return;
        }
        let set = &mut self.runs[usize::from(s.gpu)][run];
        if on {
            set.insert(page);
        } else {
            set.remove(&page);
        }
    }

    fn set_small(&mut self, page: u32, s: Small) {
        if let Some(old) = self.small.insert(page, s) {
            self.index(page, old, false);
        }
        self.index(page, s, true);
    }

    /// `n` slots (1 to 16) in a small page of the class, from an existing
    /// page if one has them; a new page adds 64 KiB to the title's count,
    /// unless it stands at the budget. `asked` is the map's: whether its
    /// hand-outs have looked at the class's resting slots already.
    fn slots(&mut self, t: &Locked, n: u32, gpu: bool, asked: &mut [bool; 2]) -> Option<usize> {
        if n <= 15 {
            let mut found = self.page_with_run(n, gpu);
            // Each ask takes the storage scheduler's lock under the title's
            // and ours: only where the class would take another page, and
            // once for a map. (A page with resting slots has an owner, so a
            // run of 16 is never found in one.)
            let class = usize::from(gpu);
            if found.is_none() && !self.resting_small.is_empty() && !asked[class] {
                asked[class] = true;
                self.settle_slots(gpu);
                found = self.page_with_run(n, gpu);
            }
            if let Some(page) = found {
                let mut s = self.small[&page];
                let slot = first_fit(s.occupied(), n)
                    .expect("a page indexed by its longest free run has it");
                s.used |= (((1u32 << n) - 1) as u16) << slot;
                self.set_small(page, s);
                return Some(self.address(page) + slot as usize * SLOT);
            }
        }
        if t.used() == t.budget() {
            self.counts.add(REFUSED_BUDGET, 1);
            return None;
        }
        self.settle();
        let Some(page) = self.buddy.take(0) else {
            self.counts.add(REFUSED_ROOM, 1);
            return None;
        };
        if !self.commit(page, 1) {
            self.buddy.give(page, 0);
            self.counts.add(REFUSED_ROOM, 1);
            return None;
        }
        t.set_used(t.used() + PAGE as u64);
        self.counted += PAGE as u64;
        self.set_small(
            page,
            Small {
                gpu,
                used: ((1u32 << n) - 1) as u16,
                resting: 0,
            },
        );
        self.counts.add(SMALL_PAGES, 1);
        Some(self.address(page))
    }

    /// Gives back `n` slots from `address` (the title's
    /// `xmem_pager_free_small`): a page handed out as a one-page block
    /// becomes a small page first, all of its slots handed out; a small page
    /// emptied goes back, and takes 64 KiB from the title's count. In a page
    /// that keeps other owners, the slots a storage read still writes rest
    /// ([`Small::resting`]). Not those of a refused map (`published` false):
    /// the title never saw them, they came from space no read wrote, and no
    /// read can have been aimed at them since.
    fn unslot(&mut self, t: &Locked, address: usize, n: u32, what: &str, published: bool) {
        let Some(page) = self.page_of(address) else {
            self.counts.breach(format_args!(
                "{what}: {address:#x} is outside the arena; nothing is given back"
            ));
            return;
        };
        let slot = ((address - self.address(page)) / SLOT) as u32;
        if n == 0 || slot + n > 16 || !address.is_multiple_of(SLOT) {
            self.counts.breach(format_args!(
                "{what}: {n} slots from {address:#x} do not lie in one small page; nothing is given back"
            ));
            return;
        }
        if !self.small.contains_key(&page) {
            match self.blocks.get(&page) {
                Some(b) if b.order == 0 => {
                    let gpu = b.kind == Kind::Gpu;
                    self.blocks.remove(&page);
                    // Its 64 KiB stay counted, as the small page's.
                    self.set_small(
                        page,
                        Small {
                            gpu,
                            used: u16::MAX,
                            resting: 0,
                        },
                    );
                    self.counts.add(MADE_SMALL, 1);
                }
                _ => {
                    self.counts.breach(format_args!(
                        "{what}: {n} slots from {address:#x}, a page that is no small page; nothing is given back"
                    ));
                    return;
                }
            }
        }
        let mut s = self.small[&page];
        let mask = (((1u32 << n) - 1) as u16) << slot;
        if s.used & mask != mask {
            self.counts.breach(format_args!(
                "{what}: {n} slots from {address:#x}, of which some were not handed out (page {:#06x}); nothing is \
                 given back",
                s.used
            ));
            return;
        }
        s.used &= !mask;
        // The buffers whose memory lies in the slots have their pieces
        // released, and the ray-tracing structures named in them end.
        crate::pieces::released(address, (n as usize) << 12);
        crate::rt::released(address, (n as usize) << 12);
        if s.used != 0 {
            let written = if published {
                self.written_slots(page, mask)
            } else {
                0
            };
            if written != 0 {
                if s.resting == 0 {
                    self.resting_small.push(page);
                }
                s.resting |= written;
                self.counts
                    .add(RESTED_SLOTS, u64::from(written.count_ones()));
            }
            self.set_small(page, s);
            return;
        }
        // The page's last owner left: it goes back whole, and `give` asks
        // about all of it, the slots that rested among them.
        if s.resting != 0 {
            self.resting_small.retain(|&p| p != page);
        }
        self.index(page, self.small[&page], false);
        self.small.remove(&page);
        self.give(page, 0, 1);
        t.set_used(t.used().wrapping_sub(PAGE as u64));
        self.counted = self.counted.saturating_sub(PAGE as u64);
        self.counts.add(SMALL_EMPTIED, 1);
        // The title's pager unmaps it for both processors.
        let at = self.address(page);
        crate::texevents::unmapped(at, PAGE);
    }
}

/// A chunk of a resource map, 24 bytes from +16: `{source, destination,
/// size}`; the virtual chunks first.
///
/// # Safety
/// `map` is a live resource map with at least `i + 1` chunks.
unsafe fn chunk(map: *mut u8, i: usize) -> *mut u64 {
    // SAFETY: by the contract.
    unsafe { map.add(16 + 24 * i).cast::<u64>() }
}

/// In place of `xmem_pager_alloc_resource_map(cmds, map)`: every chunk of
/// the map gets its memory (the destination of each written in the map,
/// the map's base the first chunk's), or none does. True if they did.
///
/// # Safety
/// `map` is the title's resource map (`virtual_count` at +0,
/// `physical_count` at +1, the base at +8, the chunks from +16), alive and
/// the caller's for the call.
pub unsafe fn alloc_map(map: *mut u8) -> bool {
    // SAFETY: the caller's contract.
    unsafe { pager().alloc_map(map) }
}

/// Refusals in a row on one thread with nothing given back between them
/// before it yields its core on each further one. A short run (the title
/// trying a smaller level of detail) goes back to it at once.
const REFUSAL_BURST: u32 = 16;

thread_local! {
    /// This thread's refusals in a row, and the count of releases that gave memory back
    /// (`Counts::given_back`) at the last one.
    static REFUSAL_STREAK: std::cell::Cell<(u64, u32)> = const { std::cell::Cell::new((0, 0)) };
}

/// Counts a refusal of this thread's, `given_back` the count of releases
/// that gave memory back as it is now; true once the streak is past
/// [`REFUSAL_BURST`].
///
/// With the pool full, the title's streaming threads (its frame thread
/// among them) try their hand-outs again in a tight loop, each try taking
/// the title's lock and a core from the threads that would free memory. Past
/// the burst the refused thread yields: a yield returns at once when no other
/// thread is ready to run, and never sleeps out a timer tick as a timed wait
/// would, so the title's frame thread is never held. A release in between
/// starts the streak again.
///
/// From Clancy, `crates/clancy-gpu/src/pager.rs` (`past_refusal_burst` and
/// its use in `alloc_map` and `free_map`, with its test; its commit 920c68e).
fn past_refusal_burst(given_back: u64) -> bool {
    let (seen, streak) = REFUSAL_STREAK.get();
    let streak = if streak == 0 || seen != given_back {
        1
    } else {
        streak.saturating_add(1)
    };
    REFUSAL_STREAK.set((given_back, streak));
    streak > REFUSAL_BURST
}

impl Pager {
    /// [`alloc_map`] from this allocator.
    ///
    /// # Safety
    /// As [`alloc_map`].
    unsafe fn alloc_map(&self, map: *mut u8) -> bool {
        // SAFETY: the caller's contract.
        let done = unsafe { self.alloc_map_locked(map) };
        if done {
            REFUSAL_STREAK.set((0, 0));
        } else if past_refusal_burst(self.counts.given_back.load(Relaxed)) {
            // Out of the title's lock: the threads that give memory back get it and the core.
            std::thread::yield_now();
        }
        done
    }

    /// [`alloc_map`] under the title's lock, taken and let go here.
    ///
    /// # Safety
    /// As [`alloc_map`].
    unsafe fn alloc_map_locked(&self, map: *mut u8) -> bool {
        let t = Locked::take(&self.title);
        // SAFETY: the map's header and chunks, by the contract.
        let (virtuals, physicals) =
            unsafe { (usize::from(map.read()), usize::from(map.add(1).read())) };
        let count = virtuals + physicals;
        // SAFETY: as above.
        let size = |i: usize| unsafe { chunk(map, i).add(2).read_unaligned() };
        // The title's estimate before any hand-out: blocks by their 64 KiB, the
        // slots of the small chunks (4 KiB each, summed in 32 bits) by the 64
        // KiB pages they would fill together.
        let (mut slots, mut blocks) = (0u32, 0u64);
        for i in 0..count {
            let s = size(i);
            if s.wrapping_add(4095) < 0x10000 {
                slots = slots.wrapping_add((s.wrapping_add(4095) & 0xF000) as u32);
            } else {
                blocks = blocks.wrapping_add(round64k(s));
            }
        }
        let total = blocks.wrapping_add(u64::from(slots.wrapping_add(0xFFFF) & 0xFFFF_0000));
        if t.used().wrapping_add(total) > t.budget() {
            t.starve();
            self.counts.add(REFUSED_BUDGET, 1);
            return false;
        }
        let mut g = self.state();
        let Some(st) = g.as_mut() else {
            self.counts.breach(format_args!(
                "a resource map's hand-out before the arena was opened; it is refused"
            ));
            return false;
        };
        let mut done = 0;
        let mut asked = [false; 2];
        for i in 0..count {
            let s = size(i);
            let gpu = i >= virtuals;
            let at = if s < BIG {
                st.slots(&t, slots_for(s), gpu, &mut asked)
            } else {
                st.block(round64k(s), if gpu { Kind::Gpu } else { Kind::Cpu })
            };
            let Some(at) = at else { break };
            // SAFETY: as above.
            unsafe { chunk(map, i).add(1).write_unaligned(at as u64) };
            done += 1;
        }
        if done < count {
            // What was handed out goes back, the last first; the title's count
            // keeps only what its small pages did.
            for i in (0..done).rev() {
                let s = size(i);
                // SAFETY: as above.
                let at = unsafe { chunk(map, i).add(1).read_unaligned() } as usize;
                if s < BIG {
                    st.unslot(&t, at, slots_for(s), "a refused map's hand-out back", false);
                } else {
                    let kind = if i >= virtuals { Kind::Gpu } else { Kind::Cpu };
                    let _ = st.unblock(at, round64k(s), kind, "a refused map's hand-out back");
                }
            }
            self.counts.add(REFUSED_MAPS, 1);
            return false;
        }
        for i in 0..count {
            let s = size(i);
            let gpu = i >= virtuals;
            if s >= BIG {
                t.set_used(t.used().wrapping_add(round64k(s)));
                self.counts
                    .add(if gpu { BLOCKS_GPU } else { BLOCKS_CPU }, 1);
            } else {
                self.counts.add(if gpu { SLOTS_GPU } else { SLOTS_CPU }, 1);
            }
        }
        t.peak();
        // SAFETY: as above; the title's map takes its first chunk's address as
        // its base (whatever +24 holds when the map is empty).
        unsafe {
            map.add(8)
                .cast::<u64>()
                .write_unaligned(map.add(24).cast::<u64>().read_unaligned())
        };
        true
    }
}

/// The slots of a small chunk of `size` bytes; a chunk of no bytes takes
/// one, so that its address is its own.
fn slots_for(size: u64) -> u32 {
    (size.wrapping_add(4095) >> 12).clamp(1, 16) as u32
}

/// In place of `xmem_pager_free_resource_map(cmds, map)`: the map's chunks
/// go back, but with a page count at +2 (`small_pages`) the last virtual
/// chunk keeps its first `small_pages` slots (as a small page), and the
/// title's loop then walks one chunk fewer from the first.
///
/// # Safety
/// As [`alloc_map`].
pub unsafe fn free_map(map: *mut u8) {
    // SAFETY: the caller's contract.
    unsafe { pager().free_map(map) }
}

impl Pager {
    /// [`free_map`] to this allocator.
    ///
    /// # Safety
    /// As [`alloc_map`].
    unsafe fn free_map(&self, map: *mut u8) {
        let t = Locked::take(&self.title);
        // SAFETY: the map's header, by the contract.
        let (mut virtuals, physicals, kept) = unsafe {
            (
                usize::from(map.read()),
                usize::from(map.add(1).read()),
                map.add(2).cast::<u16>().read_unaligned(),
            )
        };
        // SAFETY: the map's chunks.
        let field = |i: usize, f: usize| unsafe { chunk(map, i).add(f).read_unaligned() };
        let mut g = self.state();
        let Some(st) = g.as_mut() else {
            self.counts.breach(format_args!(
                "a resource map's release before the arena was opened; nothing is given back"
            ));
            return;
        };
        // The first physical chunk, as the header says.
        let first_physical = virtuals;
        if kept != 0 && virtuals != 0 {
            let i = virtuals - 1;
            let (at, size) = (field(i, 1) as usize, field(i, 2));
            trim(st, &t, at, size, kept);
            virtuals -= 1;
        } else if kept != 0 {
            self.counts.breach(format_args!(
                "a map with a page count and no virtual chunk; the count is not read"
            ));
        }
        if kept != 0 && physicals != 0 {
            self.counts.breach(format_args!(
            "a map with a page count and {physicals} physical chunks: the title's release walks its chunks from the \
             first to one before the last, as here"
        ));
        }
        for i in 0..virtuals + physicals {
            let (at, size) = (field(i, 1) as usize, field(i, 2));
            let gpu = i >= first_physical;
            if size < BIG {
                st.unslot(&t, at, slots_for(size), "a map's small chunk", true);
                self.counts.add(
                    if gpu {
                        FREED_SLOTS_GPU
                    } else {
                        FREED_SLOTS_CPU
                    },
                    1,
                );
                continue;
            }
            let bytes = round64k(size);
            if st
                .unblock(
                    at,
                    bytes,
                    if gpu { Kind::Gpu } else { Kind::Cpu },
                    "a map's chunk",
                )
                .is_none()
            {
                continue;
            }
            t.set_used(t.used().wrapping_sub(bytes));
            self.counts.add(if gpu { FREED_GPU } else { FREED_CPU }, 1);
            if gpu {
                crate::texevents::unmapped(at, bytes as usize);
            }
        }
        // Refused threads start their streak again: something may fit now.
        self.counts.given_back.fetch_add(1, Relaxed);
    }
}

/// The trim of the chunk at `at`, `size` bytes, to its first `kept` slots
/// (the title's release of a map with a page count): the 64 KiB pages past
/// the kept slots' go back (and leave the title's count), and the kept
/// slots' last page becomes a small page whose slots past them go back.
fn trim(st: &mut State, t: &Locked, at: usize, size: u64, kept: u16) {
    st.counts.add(TRIMS, 1);
    let keep = (u64::from(kept) << 12).wrapping_add(0xFFFF) & 0x1FFF_0000;
    let gone = (size.wrapping_add(4095) & !0xFFFF).wrapping_sub(keep);
    if size >= BIG {
        let Some(page) = st.page_of(at).filter(|&p| st.address(p) == at) else {
            st.counts.breach(format_args!(
                "a trim of {at:#x}+{size:#x}, which is no block; nothing is given back"
            ));
            return;
        };
        let Some(b) = st.blocks.get(&page).copied() else {
            st.counts.breach(format_args!(
                "a trim of {at:#x}+{size:#x}, which is no block; nothing is given back"
            ));
            return;
        };
        if b.order != 0 || gone != 0 {
            // The title's trim writer trims chunks of at most 64 KiB, which
            // are one page.
            st.counts.breach(format_args!(
                "a trim of {at:#x}+{size:#x} to {kept} slots, a block of {} pages: not a shape the title makes; the \
                 chunk is kept whole",
                1u32 << b.order
            ));
            return;
        }
        if kept & 0xF != 0 {
            st.unslot(
                t,
                at + (usize::from(kept) << 12),
                16 - u32::from(kept & 0xF),
                "a trim",
                true,
            );
        }
        return;
    }
    // A chunk of slots: the slots past the kept ones go back. Under 61441
    // bytes the title's own arithmetic would also give back a range of
    // pages that is not there (its 64 KiB rounding of the size is 0 and of
    // the kept slots is not).
    if gone != 0 {
        st.counts.breach(format_args!(
            "a trim of the small chunk {at:#x}+{size:#x} to {kept} slots, which the title's release would mishandle; \
             its slots past those go back"
        ));
    }
    let n = slots_for(size);
    if u32::from(kept) < n {
        st.unslot(
            t,
            at + (usize::from(kept) << 12),
            n - u32::from(kept),
            "a trim of a small chunk",
            true,
        );
    }
}

/// An allocator's counts: for its lines, and for a test to see what it did.
struct Counts {
    /// A frame line's period ([`Pager::line`]).
    frame: [AtomicU64; COUNTS],
    /// bandaid: the same counts for the `TEMPO_PAR_WAITS` line ([`par_report`]),
    /// taken apart from the frame line's.
    par: [AtomicU64; 9],
    breaches: AtomicU64,
    /// Bytes of the arena committed now.
    committed: AtomicU64,
    /// Releases that gave memory back ([`free_map`]): a thread refused again and
    /// again with none of these between its tries asks for what is not there.
    given_back: AtomicU64,
    /// Whether [`Pager::budget_starved`] has warned.
    starved_said: AtomicBool,
}

impl Counts {
    fn new() -> Counts {
        Counts {
            frame: [const { AtomicU64::new(0) }; COUNTS],
            par: [const { AtomicU64::new(0) }; 9],
            breaches: AtomicU64::new(0),
            committed: AtomicU64::new(0),
            given_back: AtomicU64::new(0),
            starved_said: AtomicBool::new(false),
        }
    }

    fn add(&self, i: usize, n: u64) {
        self.frame[i].fetch_add(n, Relaxed);
        if let Some(k) = PAR_OF.iter().position(|&j| j == i) {
            self.par[k].fetch_add(n, Relaxed);
        }
    }

    /// Something the allocator was asked that does not match what it holds:
    /// said loudly (the first `SAID` of them), counted for the report.
    fn breach(&self, what: std::fmt::Arguments) {
        const SAID: u64 = 64;
        let n = self.breaches.fetch_add(1, Relaxed);
        if n < SAID {
            tracing::error!(
                "streamed memory: {what} (an invariant of the allocator broken; {} so far)",
                n + 1
            );
        } else if n == SAID {
            tracing::error!(
                "streamed memory: further broken invariants are counted in the report only"
            );
        }
    }
}

// Per-frame counts.
const BLOCKS_CPU: usize = 0;
const BLOCKS_GPU: usize = 1;
const SLOTS_CPU: usize = 2;
const SLOTS_GPU: usize = 3;
const FREED_CPU: usize = 5;
const FREED_GPU: usize = 6;
const FREED_SLOTS_CPU: usize = 7;
const FREED_SLOTS_GPU: usize = 8;
const SMALL_PAGES: usize = 10;
const SMALL_EMPTIED: usize = 11;
const MADE_SMALL: usize = 12;
const TRIMS: usize = 13;
const REFUSED_BUDGET: usize = 14;
const REFUSED_MAPS: usize = 15;
const REFUSED_ROOM: usize = 16;
/// Slots given back, in a small page that keeps other owners, while a
/// storage read wrote them.
const RESTED_SLOTS: usize = 17;
const RESTED: usize = 21;
const COMMITS: usize = 22;
const DECOMMITS: usize = 23;
/// Nanoseconds in the system's commits and decommits.
const SYSTEM_NS: usize = 24;
/// Asks whether a storage read writes a range ([`State::written_range`]),
/// and the nanoseconds in them.
const IN_FLIGHT_ASKS: usize = 25;
const IN_FLIGHT_NS: usize = 26;
/// bandaid (`keep_pages`): blocks and small pages given back kept
/// committed, and kept pages handed out again.
const KEPT_GIVEN: usize = 27;
const KEPT_TAKEN: usize = 28;
const COUNTS: usize = 29;
/// The counts the `TEMPO_PAR_WAITS` line takes (`Counts::par`).
const PAR_OF: [usize; 9] = [
    COMMITS,
    DECOMMITS,
    SYSTEM_NS,
    KEPT_GIVEN,
    KEPT_TAKEN,
    RESTED,
    RESTED_SLOTS,
    IN_FLIGHT_ASKS,
    IN_FLIGHT_NS,
];

/// bandaid (`TEMPO_PAR_WAITS`, `crate::parwaits::report`): the arena's commits
/// and decommits a frame, their time, and the pages kept committed
/// (`TEMPO_ARENA_KEEP`); what was given back while a storage read wrote it,
/// and the asks of the storage queue.
pub(crate) fn par_report(frames: f64) {
    if let Some(p) = PAGER.get() {
        p.par_report(frames);
    }
}

impl Pager {
    fn par_report(&self, frames: f64) {
        if self.arena[1].load(Relaxed) == 0 || frames <= 0.0 {
            return;
        }
        let c: [f64; 9] =
            std::array::from_fn(|i| self.counts.par[i].swap(0, Relaxed) as f64 / frames);
        let (kept, resting, resting_small) = self.state().as_ref().map_or((0, 0, 0), |s| {
            (s.kept, s.resting.len(), s.resting_small.len())
        });
        // The process's memory now: committed (private) and in RAM (working set).
        let (private, working) = {
            use windows_sys::Win32::System::ProcessStatus::{
                GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
            };
            use windows_sys::Win32::System::Threading::GetCurrentProcess;
            // SAFETY: a plain query of our own process into a local structure.
            let mut m: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
            m.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            let ok =
                unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut m).cast(), m.cb) }
                    != 0;
            if ok {
                (
                    m.PrivateUsage as f64 / f64::from(1u32 << 30),
                    m.WorkingSetSize as f64 / f64::from(1u32 << 30),
                )
            } else {
                (0.0, 0.0)
            }
        };
        tracing::info!(
            "bandaid arena (TEMPO_PAR_WAITS), a frame: commits {:.1}, decommits {:.1}, {:.3} ms in them; given back kept \
         committed {:.1}, kept pages handed out again {:.1}; kept now {:.1} MB of {} MB (TEMPO_ARENA_KEEP); arena \
         committed {:.0} MB; given back while a storage read wrote them: {:.3} blocks and emptied small pages \
         (resting now {resting}), {:.3} slots of small pages with other owners (pages with some resting now \
         {resting_small}); {:.1} asks whether a storage read writes a range, {:.3} ms in them; the process: \
         committed {private:.2} GB, in RAM {working:.2} GB",
            c[0],
            c[1],
            c[2] / 1e6,
            c[3],
            c[4],
            f64::from(kept) * PAGE as f64 / f64::from(1u32 << 20),
            (u64::from(keep_pages()) * PAGE as u64) >> 20,
            self.counts.committed.load(Relaxed) as f64 / f64::from(1u32 << 20),
            c[5],
            c[6],
            c[7],
            c[8] / 1e6,
        );
    }
}

/// Refusals for the budget in one frame line's period from which a budget asked for at launch is said to keep
/// the pool full; start-up blips are a few (larpcity 1bbec0a, #4320: 7 to 28 million a minute).
const STARVED_REFUSALS: f64 = 10_000.0;

/// The allocator's frame line, in every build, beside the line of changes
/// of title memory's mapping (`crate::host`).
pub(crate) fn line(frames: f64) {
    if let Some(p) = PAGER.get() {
        p.line(frames);
    }
}

/// Whether `refused` loads in one period show a budget asked for at launch (`asked`, bytes; 0: none) keeping
/// the pool full.
fn starved_by_asked(asked: u64, refused: f64) -> bool {
    asked != 0 && refused >= STARVED_REFUSALS
}

impl Pager {
    /// Says once, as a warning, that the budget asked for at launch (options.ini `stream_budget`) refuses the
    /// title's streamed loads by the thousands: the title asks for them again, so models and textures stay
    /// low-detail or missing. `TEMPO_BUDGET_WARN=0` keeps it quiet.
    fn budget_starved(&self, refused: f64) {
        let asked = self.asked & !0xFFFF;
        if !starved_by_asked(asked, refused) || self.counts.starved_said.load(Relaxed) {
            return;
        }
        if !tempo_switch::flag!("TEMPO_BUDGET_WARN", on) {
            return;
        }
        self.counts.starved_said.store(true, Relaxed);
        tracing::warn!(
            "streamed memory: the budget of {} MB asked for at launch (options.ini stream_budget) refused {:.0}          streamed loads in the last report; the title asks for them again, so models and textures stay          lower-detail or missing. If the card has the memory, raise stream_budget or set it back to default          (TEMPO_BUDGET_WARN=0 hides this)",
            asked >> 20,
            refused
        );
    }

    /// [`line`] of this allocator.
    fn line(&self, frames: f64) {
        if self.arena[1].load(Relaxed) == 0 {
            return;
        }
        let c: [f64; COUNTS] =
            std::array::from_fn(|i| self.counts.frame[i].swap(0, Relaxed) as f64 / frames);
        self.budget_starved(c[REFUSED_BUDGET] * frames);
        let (counted, resting, resting_small) = self.state().as_ref().map_or((0, 0, 0), |s| {
            (s.counted, s.resting.len(), s.resting_small.len())
        });
        let t = &self.title;
        // SAFETY: the title's counters, eight bytes each in its image; read
        // without its lock, for the log.
        let (used, budget) = unsafe {
            (
                (t.used as *const u64).read_volatile(),
                (t.budget as *const u64).read_volatile(),
            )
        };
        let mb = |b: u64| b as f64 / (1 << 20) as f64;
        let (textures, texture_bytes, texture_pages) = crate::texevents::placed_in(
            self.arena[0].load(Relaxed) as u64,
            self.arena[1].load(Relaxed) as u64,
        );
        tracing::debug!(
            "streamed memory per frame (the layer's allocator): handed out {:.1} CPU blocks, {:.1} GPU blocks, {:.1} CPU \
         slot runs, {:.1} GPU slot runs ({:.1} new small pages); given back {:.1} CPU blocks, {:.1} GPU blocks, \
         {:.1} CPU slot runs, {:.1} GPU slot runs ({:.1} small pages emptied, {:.2} trims, {:.2} blocks made small \
         pages); refused {:.2} for the budget, {:.2} maps undone, {:.2} for room in the arena; blocks given back \
         under a read {:.2} (resting now {}), slots of small pages with other owners {:.2} (pages with some \
         resting now {}); now in use {:.1} MB by its count, {:.1} MB by the title's \
         (g_mem_stream_pool_used, budget {:.1} MB), arena committed {:.1} MB ({:.1} commits and {:.1} decommits a \
         frame, {:.3} ms in them); {:.1} asks whether a storage read writes a range, {:.3} ms in them; \
         textures placed in it now {} of \
         {:.1} MB, {:.1} MB of that on pages that hold nothing else; loaded textures' pages given up to the system \
         since the start {:.1} MB; broken invariants since the start {}",
            c[BLOCKS_CPU],
            c[BLOCKS_GPU],
            c[SLOTS_CPU],
            c[SLOTS_GPU],
            c[SMALL_PAGES],
            c[FREED_CPU],
            c[FREED_GPU],
            c[FREED_SLOTS_CPU],
            c[FREED_SLOTS_GPU],
            c[SMALL_EMPTIED],
            c[TRIMS],
            c[MADE_SMALL],
            c[REFUSED_BUDGET],
            c[REFUSED_MAPS],
            c[REFUSED_ROOM],
            c[RESTED],
            resting,
            c[RESTED_SLOTS],
            resting_small,
            mb(counted),
            mb(used),
            mb(budget),
            mb(self.counts.committed.load(Relaxed)),
            c[COMMITS],
            c[DECOMMITS],
            c[SYSTEM_NS] / 1e6,
            c[IN_FLIGHT_ASKS],
            c[IN_FLIGHT_NS] / 1e6,
            textures,
            mb(texture_bytes),
            mb(texture_pages),
            mb(crate::mips::given_up_bytes()),
            self.counts.breaches.load(Relaxed),
        );
    }
}

#[cfg(test)]
mod starved_tests {
    use super::starved_by_asked;

    #[test]
    fn only_a_budget_asked_for_and_thousands_refused_warn() {
        assert!(starved_by_asked(2600 << 20, 28_034_417.0));
        assert!(!starved_by_asked(0, 28_034_417.0));
        assert!(!starved_by_asked(2600 << 20, 9_999.0));
        assert!(starved_by_asked(2600 << 20, 10_000.0));
    }
}

#[cfg(test)]
mod refusal_tests {
    use super::{REFUSAL_BURST, REFUSAL_STREAK, past_refusal_burst};

    /// Refusals go back at once for a burst, then yield; a success or a
    /// release between two refusals starts the streak again.
    #[test]
    fn refusals_past_a_burst_yield_until_memory_comes_back() {
        REFUSAL_STREAK.set((0, 0));
        assert!((0..REFUSAL_BURST).all(|_| !past_refusal_burst(7)));
        assert!(past_refusal_burst(7));
        assert!(past_refusal_burst(7));
        // A release since the last refusal: a new burst.
        assert!(!past_refusal_burst(8));
        assert!((1..REFUSAL_BURST).all(|_| !past_refusal_burst(8)));
        assert!(past_refusal_burst(8));
        // A hand-out that succeeded ends the streak.
        REFUSAL_STREAK.set((0, 0));
        assert!(!past_refusal_burst(8));
    }
}

#[cfg(test)]
mod slot_tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::atomic::AtomicU8;

    /// The title's counters, as [`install`] is told of them.
    struct Counters {
        used: AtomicU64,
        budget: AtomicU64,
        peak: AtomicU64,
        starved: AtomicU8,
        categories: [AtomicU64; CATEGORIES],
    }

    thread_local! {
        /// The storage reads not finished, by destination and length: those of this
        /// thread's test, which asks about them on the thread it runs on.
        static READS: RefCell<Vec<(usize, usize)>> = const { RefCell::new(Vec::new()) };
    }

    extern "system" fn no_lock(_: usize) {}

    fn in_flight(at: usize, len: usize) -> bool {
        READS.with_borrow(|reads| reads.iter().any(|&(a, n)| a < at + len && at < a + n))
    }

    /// A read starts writing its destination.
    fn start_read(read: (usize, usize)) {
        READS.with_borrow_mut(|reads| reads.push(read));
    }

    /// One read ends, as the storage queue ends it whether it was done,
    /// failed or was dropped.
    fn end_read(read: (usize, usize)) {
        READS.with_borrow_mut(|reads| {
            let i = reads
                .iter()
                .position(|&r| r == read)
                .expect("a read not finished");
            reads.remove(i);
        });
    }

    /// An allocator of its own over a reservation opened as its arena, with a
    /// budget of 16 pages; the reservation is released when it is dropped.
    struct Arena {
        base: usize,
        pager: Pager,
        title: Box<Counters>,
    }

    impl Arena {
        fn open(pages: usize) -> Arena {
            Arena::asking(pages, None, 16 * PAGE as u64, [0; CATEGORIES])
        }

        /// [`Arena::open`] with the title's budgets `pool` and `categories`, and `asked` the
        /// pool budget the launch asked for.
        fn asking(
            pages: usize,
            asked: Option<u64>,
            pool: u64,
            categories: [u64; CATEGORIES],
        ) -> Arena {
            use windows_sys::Win32::System::Memory::{MEM_RESERVE, PAGE_NOACCESS, VirtualAlloc};
            let title = Box::new(Counters {
                used: AtomicU64::new(0),
                budget: AtomicU64::new(pool),
                peak: AtomicU64::new(0),
                starved: AtomicU8::new(0),
                categories: categories.map(AtomicU64::new),
            });
            let pager = Pager::new(
                Title {
                    lock: 0,
                    lock_fn: no_lock as extern "system" fn(usize) as usize,
                    unlock_fn: no_lock as extern "system" fn(usize) as usize,
                    used: title.used.as_ptr() as usize,
                    budget: title.budget.as_ptr() as usize,
                    starved: title.starved.as_ptr() as usize,
                    peak: title.peak.as_ptr() as usize,
                    categories: title.categories.as_ptr() as usize,
                },
                in_flight,
                asked,
            );
            READS.with_borrow_mut(Vec::clear);
            // SAFETY: a new reservation of ours.
            let base =
                unsafe { VirtualAlloc(std::ptr::null(), pages * PAGE, MEM_RESERVE, PAGE_NOACCESS) }
                    as usize;
            assert_ne!(base, 0);
            pager.open(base, pages * PAGE);
            Arena { base, pager, title }
        }

        fn alloc(&self, map: &mut [u8]) -> bool {
            // SAFETY: a whole resource map of ours.
            unsafe { self.pager.alloc_map(map.as_mut_ptr()) }
        }

        fn free(&self, map: &mut [u8]) {
            // SAFETY: a whole resource map of ours, handed out before.
            unsafe { self.pager.free_map(map.as_mut_ptr()) }
        }

        /// What the title counts as used.
        fn used(&self) -> u64 {
            self.title.used.load(Relaxed)
        }

        /// Page 0's slots handed out and resting.
        fn page0(&self) -> (u16, u16) {
            let s = self.pager.state().as_ref().unwrap().small[&0];
            (s.used, s.resting)
        }

        fn resting_pages(&self) -> Vec<u32> {
            self.pager.state().as_ref().unwrap().resting_small.clone()
        }
    }

    impl Drop for Arena {
        fn drop(&mut self) {
            use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
            READS.with_borrow_mut(Vec::clear);
            // SAFETY: the reservation made in `open`, which nothing uses now.
            unsafe { VirtualFree(self.base as *mut _, 0, MEM_RELEASE) };
            if !std::thread::panicking() {
                assert_eq!(
                    self.pager.counts.breaches.load(Relaxed),
                    0,
                    "an invariant broken"
                );
            }
        }
    }

    /// A resource map of virtual chunks of these sizes, then physical ones.
    fn map(virtuals: &[u64], physicals: &[u64]) -> Vec<u8> {
        let count = virtuals.len() + physicals.len();
        let mut m = vec![0u8; 16 + 24 * count.max(1)];
        m[0] = virtuals.len() as u8;
        m[1] = physicals.len() as u8;
        for (i, size) in virtuals.iter().chain(physicals).enumerate() {
            m[16 + 24 * i + 16..][..8].copy_from_slice(&size.to_le_bytes());
        }
        m
    }

    /// Where the map's chunk `i` was handed out.
    fn at(map: &[u8], i: usize) -> usize {
        u64::from_le_bytes(map[16 + 24 * i + 8..][..8].try_into().unwrap()) as usize
    }

    const S: u64 = SLOT as u64;

    #[test]
    fn a_slot_given_back_under_a_read_is_handed_out_only_once_the_read_ends() {
        for gpu in [false, true] {
            let one = |size: u64| {
                if gpu {
                    map(&[], &[size])
                } else {
                    map(&[size], &[])
                }
            };
            let arena = Arena::open(1);
            let (mut first, mut neighbor) = (one(S), one(S));
            assert!(arena.alloc(&mut first) && arena.alloc(&mut neighbor));
            assert_eq!(
                (at(&first, 0), at(&neighbor, 0)),
                (arena.base, arena.base + SLOT)
            );
            // A read still writes the first chunk as the title gives it back.
            let read = (arena.base + 100, 8);
            start_read(read);
            arena.free(&mut first);
            assert_eq!(arena.page0(), (0b10, 0b01));
            assert_eq!(arena.resting_pages(), [0]);
            // The page's other free slots are handed out as before.
            let mut next = one(14 * S);
            assert!(arena.alloc(&mut next));
            assert_eq!(at(&next, 0), arena.base + 2 * SLOT);
            // The resting slot is not: the class needs another page, and
            // the arena has none.
            let mut again = one(S);
            assert!(!arena.alloc(&mut again));
            assert_eq!(arena.page0().1, 0b01);
            end_read(read);
            assert!(arena.alloc(&mut again));
            assert_eq!(at(&again, 0), arena.base);
            assert_eq!(arena.page0(), (u16::MAX, 0));
            assert!(arena.resting_pages().is_empty());
            for m in [&mut again, &mut next, &mut neighbor] {
                arena.free(m);
            }
            assert_eq!(arena.used(), 0);
            assert!(arena.pager.state().as_ref().unwrap().small.is_empty());
        }
    }

    #[test]
    fn a_slot_no_read_writes_is_free_at_once() {
        let arena = Arena::open(1);
        let (mut first, mut neighbor) = (map(&[S], &[]), map(&[S], &[]));
        assert!(arena.alloc(&mut first) && arena.alloc(&mut neighbor));
        // A read into the neighbor's slot is none of the first's.
        start_read((arena.base + SLOT, SLOT));
        arena.free(&mut first);
        assert_eq!(arena.page0(), (0b10, 0));
        assert!(arena.resting_pages().is_empty());
        assert!(arena.alloc(&mut first));
        assert_eq!(at(&first, 0), arena.base);
        arena.free(&mut first);
        arena.free(&mut neighbor);
        // The neighbor's page went back whole under the read: it rests.
        assert_eq!(arena.pager.state().as_ref().unwrap().resting, [(0, 0, 1)]);
    }

    #[test]
    fn resting_slots_are_asked_about_once_for_a_map_and_a_refused_map_leaves_them() {
        let arena = Arena::open(3);
        let asks = || arena.pager.counts.frame[IN_FLIGHT_ASKS].load(Relaxed);
        let (mut first, mut neighbor) = (map(&[S], &[]), map(&[S], &[]));
        assert!(arena.alloc(&mut first) && arena.alloc(&mut neighbor));
        start_read((arena.base, SLOT));
        arena.free(&mut first);
        assert_eq!(arena.page0(), (0b10, 0b01));
        // A page of the class has the room: nothing is asked.
        let before = asks();
        let mut other = map(&[S], &[]);
        assert!(arena.alloc(&mut other));
        assert_eq!(at(&other, 0), arena.base + 2 * SLOT);
        assert_eq!(asks(), before);
        // Two chunks that each take a page of their own: the first looks at
        // the resting slot, the second does not.
        let mut two = map(&[15 * S, 15 * S], &[]);
        assert!(arena.alloc(&mut two));
        assert_eq!(
            (at(&two, 0), at(&two, 1)),
            (arena.base + PAGE, arena.base + 2 * PAGE)
        );
        assert_eq!(asks(), before + 1);
        // A map refused for room: its second chunk looks at the resting
        // slot, and the slot its refusal gives back is not asked about.
        let mut refused = map(&[S, 15 * S], &[]);
        assert!(!arena.alloc(&mut refused));
        assert_eq!(asks(), before + 2);
        assert_eq!(arena.page0(), (0b110, 0b01));
        assert_eq!(arena.resting_pages(), [0]);
        // The other class has nothing resting: nothing is asked for it.
        let mut gpu = map(&[], &[15 * S]);
        assert!(!arena.alloc(&mut gpu));
        assert_eq!(asks(), before + 2);
        for m in [&mut two, &mut other, &mut neighbor] {
            arena.free(m);
        }
    }

    #[test]
    fn a_page_emptied_with_a_slot_resting_rests_whole_until_the_read_ends() {
        let arena = Arena::open(1);
        let (mut first, mut neighbor) = (map(&[S], &[]), map(&[S], &[]));
        assert!(arena.alloc(&mut first) && arena.alloc(&mut neighbor));
        let read = (arena.base + 1, 1);
        start_read(read);
        arena.free(&mut first);
        arena.free(&mut neighbor);
        // The page's last owner left: no small page any more, the title's
        // count gone, and the page not free while the read writes it.
        assert_eq!(arena.used(), 0);
        assert!(arena.resting_pages().is_empty());
        assert!(arena.pager.state().as_ref().unwrap().small.is_empty());
        assert_eq!(arena.pager.state().as_ref().unwrap().resting, [(0, 0, 1)]);
        let mut whole = map(&[PAGE as u64], &[]);
        assert!(!arena.alloc(&mut whole));
        assert!(!arena.alloc(&mut first));
        end_read(read);
        assert!(arena.alloc(&mut whole));
        assert_eq!(at(&whole, 0), arena.base);
        arena.free(&mut whole);
        assert_eq!(arena.used(), 0);
    }

    #[test]
    fn a_trims_slots_under_a_read_rest() {
        let arena = Arena::open(1);
        let mut chunk = map(&[PAGE as u64], &[]);
        assert!(arena.alloc(&mut chunk));
        // The title trims the chunk to its first slot while a read still
        // writes its second.
        let read = (arena.base + SLOT, SLOT);
        start_read(read);
        chunk[2] = 1;
        arena.free(&mut chunk);
        assert_eq!(arena.page0(), (0b01, 0b10));
        let mut other = map(&[14 * S], &[]);
        assert!(arena.alloc(&mut other));
        assert_eq!(at(&other, 0), arena.base + 2 * SLOT);
        let mut tail = map(&[S], &[]);
        assert!(!arena.alloc(&mut tail));
        end_read(read);
        assert!(arena.alloc(&mut tail));
        assert_eq!(at(&tail, 0), arena.base + SLOT);
        // The kept slot goes back as a small chunk.
        let mut kept = map(&[S], &[]);
        kept[16 + 8..][..8].copy_from_slice(&(arena.base as u64).to_le_bytes());
        for m in [&mut kept, &mut other, &mut tail] {
            arena.free(m);
        }
        assert_eq!(arena.used(), 0);
    }

    #[test]
    fn reads_that_overlap_hold_each_slot_until_its_last_one_ends() {
        let arena = Arena::open(1);
        let base = arena.base;
        let (mut one, mut two, mut rest) =
            (map(&[S], &[]), map(&[2 * S], &[]), map(&[13 * S], &[]));
        assert!(arena.alloc(&mut one) && arena.alloc(&mut two) && arena.alloc(&mut rest));
        assert_eq!(at(&two, 0), base + SLOT);
        // Two reads of the first slot, and one across the next two.
        let (same, across) = ((base, SLOT), (base + SLOT + 100, SLOT));
        [same, across, same].into_iter().for_each(start_read);
        arena.free(&mut two);
        arena.free(&mut one);
        assert_eq!(arena.page0().1, 0b111);
        assert_eq!(arena.resting_pages(), [0], "a page is listed once");
        end_read(same);
        assert!(!arena.alloc(&mut one));
        assert_eq!(arena.page0().1, 0b111);
        // The later read ends first: its slots go free, the slot under the
        // earlier one does not.
        end_read(across);
        assert!(arena.alloc(&mut two));
        assert_eq!(at(&two, 0), base + SLOT);
        assert!(!arena.alloc(&mut one));
        assert_eq!(arena.page0().1, 0b001);
        end_read(same);
        assert!(arena.alloc(&mut one));
        assert_eq!(at(&one, 0), base);
        assert_eq!(arena.page0().1, 0);
        assert!(arena.resting_pages().is_empty());
        for m in [&mut one, &mut two, &mut rest] {
            arena.free(m);
        }
        assert_eq!(arena.used(), 0);
    }

    #[test]
    fn reads_that_end_leave_no_slot_resting_over_many_rounds() {
        let arena = Arena::open(1);
        let mut keep = map(&[], &[S]);
        let mut chunk = map(&[], &[15 * S]);
        assert!(arena.alloc(&mut keep));
        for i in 0..64 {
            assert!(arena.alloc(&mut chunk), "round {i}");
            assert_eq!(at(&chunk, 0), arena.base + SLOT);
            let read = (at(&chunk, 0) + i % 15 * SLOT, SLOT);
            start_read(read);
            arena.free(&mut chunk);
            assert!(!arena.alloc(&mut chunk));
            assert_eq!(arena.page0().1, 2 << (i % 15));
            end_read(read);
        }
        assert!(arena.alloc(&mut chunk));
        assert!(arena.resting_pages().is_empty());
        arena.free(&mut chunk);
        arena.free(&mut keep);
        assert_eq!(arena.used(), 0);
    }

    /// The budget asked for at launch takes the place of the title's, by whole 64 KiB pages,
    /// with each category's lowered in its ratio; one not below the title's leaves the title's.
    #[test]
    fn a_budget_asked_for_lowers_the_titles_and_its_categories_in_its_ratio() {
        const P: u64 = PAGE as u64;
        let own = 64 * P;
        let categories: [u64; CATEGORIES] = std::array::from_fn(|i| (i as u64 + 1) * 6 * P);
        let budgets = |arena: &Arena| {
            (
                arena.title.budget.load(Relaxed),
                arena.title.categories.each_ref().map(|c| c.load(Relaxed)),
            )
        };
        let arena = Arena::asking(1, Some(16 * P + 100), own, categories);
        assert_eq!(
            budgets(&arena),
            (16 * P, categories.map(|c| (c / 4) & !0xFFFF))
        );
        drop(arena);
        for asked in [own, own + P] {
            let arena = Arena::asking(1, Some(asked), own, categories);
            assert_eq!(budgets(&arena), (own, categories), "asked {asked:#x}");
        }
    }

    /// A hand-out past the budget asked for is refused and the title told it starves.
    #[test]
    fn a_hand_out_past_the_budget_asked_for_is_refused() {
        const P: u64 = PAGE as u64;
        let arena = Arena::asking(4, Some(2 * P), 16 * P, [0; CATEGORIES]);
        let mut blocks = [map(&[P], &[]), map(&[], &[P]), map(&[P], &[])];
        let [one, two, three] = &mut blocks;
        assert!(arena.alloc(one) && arena.alloc(two));
        assert_eq!(arena.title.starved.load(Relaxed), 0);
        assert!(!arena.alloc(three));
        assert_eq!(
            (arena.used(), arena.title.starved.load(Relaxed)),
            (2 * P, 1)
        );
        arena.free(one);
        assert!(arena.alloc(three), "room again");
        arena.free(two);
        arena.free(three);
        assert_eq!(arena.used(), 0);
        assert_eq!(arena.title.peak.load(Relaxed), 2 * P);
    }
}
