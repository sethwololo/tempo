//! The title's graphics heap as one buffer in the card's memory, fed from
//! title memory at the moments the title states a range of it written.
//!
//! Title memory stays what the title reads and writes. The heap's title
//! buffer (the title's resource over its transient pool, frame heaps and
//! pools) gets one buffer in the card's memory, which shaders bind and
//! which is the layer's only copy of it (`crate::shadow`, the fed heap).
//! Its whole range goes up once when it is made ([`fill`]). After that the
//! title-side hooks call [`written`] with each range the title announces:
//! the bytes are taken from title memory into upload memory at once, on the
//! caller's thread, and a copy of them into the card buffer is queued.
//! Ahead of every host submission the copies queued so far go to the copy
//! queue (`crate::host`, `Host::copy_send`), and the submission's queue
//! waits for them (`Host::behind_copies`). Nothing comes back from the card
//! and nothing is compared: the card's own writes live in the card buffer
//! alone, and the ranges the card alone writes (the title's frame heaps 4
//! and 5, [`cards_own`]) are never a copy's destination.
//!
//! Where the host has card memory the CPU maps, the card buffer lies there
//! and all of the above but the first fill is shorter (the direct path,
//! [`DIRECT`]): an announcement writes its bytes where the card reads them,
//! with no lock, no upload memory and no copy, and a submission only waits
//! for the announcements still writing.
//!
//! The feed knows nothing of the title's structures: the hooks turn the
//! title's calls into byte ranges.
//!
//! The feed's lock protects what the feed holds; upload memory is made with
//! no lock held, since every submission takes the lock, and the range it
//! was made for is worked out again under the lock before it is cut
//! (`Feed`).
//!
//! Diagnostics builds, `TEMPO_HEAP_CHECK=1`: the feed keeps a model in
//! the PC's memory of every byte it queued, the first fill's included, and
//! at each flip ([`flipped`]) compares title memory with it over the heap's
//! range but the transient pool ([`transient_pool`]), whose pages of
//! contexts still recording differ rightly. A difference is a CPU write no
//! announcement carried; one in the card's own ranges is a CPU write where
//! the design has the CPU write nothing. And at each list's submission
//! ([`Reads`]) it compares title memory with the model over the ranges of
//! the heap the list's binds read, the transient pool's included: a
//! difference there is bytes a list is sent to read that had not gone up
//! as they are, announced after the list or written after their
//! announcement.
//!
//! Such a difference is one of three things, which the submission alone
//! cannot tell apart: bytes the title wrote for the list's frame and
//! announced only after the submission (the card is stale for the list);
//! bytes inside a wide view that no shader of the list reads; bytes the
//! title already wrote for a later frame, or a list submitted late (a part
//! a queue held behind a wait). So each differing range is said with the
//! list's host queue, whether it is a released part, how many frame-heap
//! flips lie between the recording of its binds and its submission, the
//! program whose bind asked and the runs of differing bytes in it (where in
//! a view they lie); and it is followed ([`Follow`]) to the announcements
//! that cover its runs afterwards: which announcement, before the list's
//! flight landed or by which flip, and whether it carried the bytes the
//! list was sent beside, or never within [`FOLLOW_FLIPS`] flips.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::shadow::Shadow;
use crate::staging::{Made, Piece, Staging, Want};

/// What the title's announcement was (for the counts only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A cache write-back of cached heap memory.
    WriteBack,
    /// The frame heaps' flip: what was allocated after the write-back job.
    Flip,
    /// A transient page released.
    TransientRelease,
    /// A kept transient page at a kick, up to its cursor.
    TransientKick,
    /// A transient page its context retired and still holds, at the enqueue
    /// of lists that read it.
    TransientRetired,
    /// The material constants pool.
    Material,
    /// The record pool.
    RecordPool,
    /// The instance lists a view's finish job fills (frame heap 5).
    InstanceLists,
    /// A write of the layer's own into title memory ([`layer_wrote`]).
    Layer,
}

#[cfg(feature = "diagnostics")]
impl Event {
    /// The announcement in words, for the check's lines.
    fn words(self) -> &'static str {
        match self {
            Event::WriteBack => "a cache write-back",
            Event::Flip => "the frame heaps' flip",
            Event::TransientRelease => "a transient release",
            Event::TransientKick => "a transient kick",
            Event::TransientRetired => "a retired transient page at an enqueue",
            Event::Material => "the material constants",
            Event::RecordPool => "the record pool",
            Event::InstanceLists => "a view's instance lists",
            Event::Layer => "a write of ours",
        }
    }
}

/// How many [`Event`]s there are.
const EVENTS: usize = 9;

/// Whether the title-side hooks are all in ([`hooked`]).
static HOOKED: AtomicBool = AtomicBool::new(false);

/// Whether the heap is not fed: said once, at the first ask for its title
/// buffer that finds it cannot be ([`feeding`], [`refused`]).
static NOT_FED: AtomicBool = AtomicBool::new(false);

/// The title-side hooks are all in: announcements will come. Without this
/// the heap is not fed.
pub fn hooked() {
    HOOKED.store(true, Ordering::Relaxed);
}

/// Whether the heap is fed here (or is to be, once its title buffer is
/// asked for): otherwise a hook has nothing to tell.
pub fn on() -> bool {
    HOOKED.load(Ordering::Relaxed) && !NOT_FED.load(Ordering::Acquire)
}

/// A title buffer `[start, start + len)` of the graphics heap is asked for
/// a copy (`crate::shadow`): whether the heap is fed. Says once why not.
pub(crate) fn feeding(start: u64, len: u64) -> bool {
    if NOT_FED.load(Ordering::Acquire) {
        return false;
    }
    if made() {
        return true;
    }
    if !HOOKED.load(Ordering::Relaxed) {
        refused(
            start,
            len,
            "the heap events' hooks, the title's statements that a range of the heap is written, are not all in \
             for this build (`apps/tempo` `heap_events`)",
        );
        return false;
    }
    if !crate::titleviews::shown(start as usize, len as usize) {
        refused(
            start,
            len,
            "the runtime's views do not show all of its memory",
        );
        return false;
    }
    true
}

/// The heap is not fed from now on, for `why`: each title buffer in it has
/// a host copy of its own, as other title memory (said once).
pub(crate) fn refused(start: u64, len: u64, why: &str) {
    if !NOT_FED.swap(true, Ordering::AcqRel) {
        tracing::warn!(
            "the title's graphics heap {start:#x}+{len:#x} is not fed, its buffers have host copies of their own: {why}"
        );
    }
}

/// Whether the card buffer is made ([`fill`]).
pub(crate) fn made() -> bool {
    RANGE[1].load(Ordering::Acquire) != 0
}

/// A title buffer `[start, start + len)` of the graphics heap that the fed
/// heap does not hold has a host copy of its own beside it (said once: the
/// heap has one title buffer over all of it, and that is what is fed).
pub(crate) fn beside(start: u64, len: u64) {
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        tracing::warn!(
            "the title's graphics heap: a title buffer {start:#x}+{len:#x} outside the fed heap's range has a host copy of its own (said once)"
        )
    });
}

/// A named part of the heap's title memory, `[from, to)`, for the check's
/// report ([`regions`]).
#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub name: &'static str,
    pub from: usize,
    pub to: usize,
}

/// A copy queued: `len` bytes from `offset` of upload buffer `buffer` (cut
/// from arena `arena`, `crate::staging::Piece`), to offset `at` of the card
/// buffer.
struct Queued {
    buffer: CopyFrom,
    offset: u64,
    arena: Option<usize>,
    at: u64,
    len: u64,
}

/// What a queued copy reads.
enum CopyFrom {
    /// Upload memory.
    Upload(ID3D12Resource),
    /// bandaid (`TEMPO_INPLACE=1`): title memory where it lies, a window of a section
    /// ([`crate::inplace`]); kept by that module, and by the sends that name it until they finish
    /// ([`retire_copies`]).
    Title(std::sync::Arc<crate::inplace::Placed>),
}

impl std::ops::Deref for CopyFrom {
    type Target = ID3D12Resource;
    fn deref(&self) -> &ID3D12Resource {
        match self {
            CopyFrom::Upload(buffer) => buffer,
            CopyFrom::Title(placed) => &placed.buffer,
        }
    }
}

/// The upload buffers of their own of `queued` (no arena) let go once the submissions running now have
/// finished, one by one; the windows of title memory ([`CopyFrom::Title`]) named by them, each once, in
/// one retirement.
fn retire_copies(queued: impl IntoIterator<Item = Queued>) {
    let mut in_place: Vec<std::sync::Arc<crate::inplace::Placed>> = Vec::new();
    for q in queued {
        match q.buffer {
            CopyFrom::Title(placed) => {
                if !in_place.iter().any(|p| std::sync::Arc::ptr_eq(p, &placed)) {
                    in_place.push(placed);
                }
            }
            CopyFrom::Upload(buffer) if q.arena.is_none() => crate::host::retire(buffer),
            CopyFrom::Upload(_) => {}
        }
    }
    if !in_place.is_empty() {
        crate::host::retire(in_place);
    }
}

/// The card buffer and what it is of.
struct Heap {
    /// Title memory `[start, end)`: the heap's title buffer.
    start: usize,
    end: usize,
    /// Its copy, the fed heap (`Shadow::fed`), which holds the card buffer.
    shadow: Arc<Shadow>,
}

/// What the feed holds, under one lock: an announcement takes its bytes and
/// queues its copy under it, so the copies are queued in the order the
/// bytes were taken, whatever threads announce.
///
/// The lock protects what the feed holds; the host's calls that make memory
/// (upload memory, `crate::staging`) are made with no lock held, since every
/// submission takes this lock ([`send`]). Where a range needs upload memory
/// not yet made, the announcement lets the lock go, has it made, takes the
/// lock again and goes on from that range ([`written`], [`fill`]).
struct Feed {
    heap: Option<Heap>,
    queued: Vec<Queued>,
    /// bandaid: how many copies were taken out of `queued` so far: copy `i` of `queued` is the
    /// `taken_out + i`-th ever queued ([`TAKER_FROM`]).
    taken_out: u64,
    staging: Staging,
    /// The ranges the card alone writes, `[from, to)`, sorted and apart
    /// ([`cards_own`]).
    cards_own: Vec<(usize, usize)>,
    /// The heap's named parts ([`regions`]), for the check's report.
    #[cfg(feature = "diagnostics")]
    regions: Vec<Region>,
    /// With the check ([`check_on`]): the heap's bytes as the feed queued
    /// them, from the heap's start.
    #[cfg(feature = "diagnostics")]
    model: Option<Vec<u8>>,
    /// With the check: the differing ranges of lists' reads being followed
    /// to the announcements that cover them.
    #[cfg(feature = "diagnostics")]
    follow: Follow,
}

static FEED: Mutex<Feed> = Mutex::new(Feed {
    heap: None,
    queued: Vec::new(),
    taken_out: 0,
    staging: Staging::new("upload memory of the fed graphics heap", uploads_made),
    cards_own: Vec::new(),
    #[cfg(feature = "diagnostics")]
    regions: Vec::new(),
    #[cfg(feature = "diagnostics")]
    model: None,
    #[cfg(feature = "diagnostics")]
    follow: Follow::new(),
});

/// The transient pool's title range `[from, to)` ([`transient_pool`]).
static TRANSIENT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The title's transient pool is `[range.0, range.1)` of title memory: the
/// check leaves it out ([`flipped`]).
pub fn transient_pool(range: (usize, usize)) {
    TRANSIENT[0].store(range.0 as u64, Ordering::Relaxed);
    TRANSIENT[1].store(range.1 as u64, Ordering::Relaxed);
}

/// `TEMPO_HEAP_CHECK=1` (diagnostics builds): the check of what went up
/// against title memory, at each flip and at each list's submission.
#[cfg(feature = "diagnostics")]
pub(crate) fn check_on() -> bool {
    tempo_switch::flag!("TEMPO_HEAP_CHECK")
}

fn feed() -> std::sync::MutexGuard<'static, Feed> {
    // bandaid: counted (`tempo_tracy::locks`, TEMPO_PAR_WAITS=1; off: the plain lock).
    tempo_tracy::locks::Counted::lock_par(&FEED, tempo_tracy::locks::FEED)
}

/// The heap's title range `[start, end)` once its card buffer is made (0, 0
/// before): asked with no lock. Set once, under the feed's lock.
static RANGE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Whether copies are queued (asked at every submission).
static QUEUED: AtomicBool = AtomicBool::new(false);

/// How many copies are queued: written under the feed's lock, read with none by the feed's own thread
/// ([`ahead`]).
static QUEUED_LEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A copy was queued, `len` now in the queue (under the feed's lock): the feed's own thread ([`ahead`]),
/// if there is one, is woken at the first and when a batch is there.
#[inline]
fn queued_now(len: usize) {
    QUEUED_LEN.store(len, Ordering::Relaxed);
    QUEUED.store(true, Ordering::Release);
    if (len == 1 || len == AHEAD_BATCH)
        && let Some(Some(thread)) = AHEAD.get()
    {
        thread.unpark();
    }
}

/// Since the last frame line: per [`Event`], copies queued and their bytes;
/// then ranges refused (in the card's own memory) and their bytes; ranges
/// dropped before the card buffer was made and their bytes; reads of title
/// memory that faulted and went through the kernel.
static COUNTS: [AtomicU64; 2 * EVENTS + 5] = [const { AtomicU64::new(0) }; 2 * EVENTS + 5];
const REFUSED: usize = 2 * EVENTS;
const DROPPED: usize = 2 * EVENTS + 2;
const FAULTED: usize = 2 * EVENTS + 4;

fn count(at: usize, n: u64) {
    COUNTS[at].fetch_add(n, Ordering::Relaxed);
}

/// Upload buffers made for the feed since the start: arenas, buffers of
/// their own; and their bytes.
static MADE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// [`Staging`]'s note of an upload buffer made.
fn uploads_made(arena: bool, bytes: u64) {
    let i = usize::from(!arena);
    MADE[i].fetch_add(1, Ordering::Relaxed);
    MADE[2 + i].fetch_add(bytes, Ordering::Relaxed);
}

/// Copies `len` bytes of title memory at `src` into `dst` (upload memory
/// of ours). The source lies in the heap's range, which the runtime's views
/// showed whole when the card buffer was made and which stays reserved for
/// the run, so it is read where it is; a fault all the same goes to the
/// kernel's read, and a range the kernel cannot read either is zeros.
fn take(src: usize, dst: *mut u8, len: usize) {
    // bandaid (TEMPO_PAR_WAITS=1): the copies by the announcement's event ([`takes_line`]).
    let since = crate::parwaits::part_begin();
    let done = crate::safecopy::copy_known(src as *const u8, dst, len);
    if let Some(since) = since {
        let t = &TAKES[TAKE_EVENT.get().min(EVENTS - 1)];
        t[0].fetch_add(since.elapsed().as_nanos() as u64, Ordering::Relaxed);
        t[1].fetch_add(1, Ordering::Relaxed);
        t[2].fetch_add(len as u64, Ordering::Relaxed);
    }
    if done {
        return;
    }
    count(FAULTED, 1);
    // SAFETY: `dst` is mapped upload memory of `len` bytes, written only
    // by this thread under the feed's lock.
    let into = unsafe { std::slice::from_raw_parts_mut(dst, len) };
    if !crate::host::read_title(src as *const u8, into) {
        into.fill(0);
    }
}

/// bandaid: per [`Event`], the copies of title bytes into upload memory since the last line: nanoseconds,
/// copies, bytes. Why: a kernel trace had the title's render thread in the copy instruction for a third of
/// its samples; this says which announcements carry the bytes and how long their copies take.
static TAKES: [[AtomicU64; 3]; EVENTS] = [const { [const { AtomicU64::new(0) }; 3] }; EVENTS];

thread_local! {
    /// The event of the announcement this thread is making ([`written_now`]).
    static TAKE_EVENT: std::cell::Cell<usize> = const { std::cell::Cell::new(EVENTS - 1) };
}

/// The line of [`TAKES`], per frame (called with the sends' line, TEMPO_PAR_WAITS=1).
pub(crate) fn takes_line(frames: f64) {
    const NAMES: [&str; EVENTS] = [
        "a cache write-back",
        "the frame heaps' flip",
        "a transient release",
        "a transient kick",
        "a retired transient page at an enqueue",
        "the material constants",
        "the record pool",
        "a view's instance lists",
        "a write of the layer's own",
    ];
    prepared_line(frames);
    crate::inplace::line(frames);
    let t: Vec<[f64; 3]> = TAKES
        .iter()
        .map(|t| std::array::from_fn(|k| t[k].swap(0, Ordering::Relaxed) as f64 / frames))
        .collect();
    if t.iter().all(|t| t[1] == 0.0) {
        return;
    }
    let each: Vec<String> = (0..EVENTS)
        .filter(|&i| t[i][1] > 0.0)
        .map(|i| {
            format!(
                "{} {:.1} copies, {:.0} KiB, {:.3} ms",
                NAMES[i],
                t[i][1],
                t[i][2] / 1024.0,
                t[i][0] / 1e6
            )
        })
        .collect();
    tracing::info!(
        "bandaid feed takes (TEMPO_PAR_WAITS), the fed heap's announcements' copies of title bytes into upload memory by event, a frame: {}; in all {:.1} copies, {:.0} KiB, {:.3} ms",
        each.join("; "),
        t.iter().map(|t| t[1]).sum::<f64>(),
        t.iter().map(|t| t[2]).sum::<f64>() / 1024.0,
        t.iter().map(|t| t[0]).sum::<f64>() / 1e6
    );
}

/// Announcements that have queued copies whose bytes they are still taking: raised under the feed's
/// lock, lowered with no lock.
///
/// An announcement takes its upload memory and queues its copy under the feed's lock, but copies the
/// title's bytes into that memory with the lock let go: with the copy inside, the lock was found held at
/// 40 to 50 % of 2,900 to 8,200 takes a frame, the title's threads standing 14 to 30 ms a frame for it.
///
/// What keeps it right: (1) a send must not send a copy whose bytes are not there yet: an announcement
/// raises this under the lock before it lets go and lowers it when its bytes are in; a send waits, under
/// the lock, until it is zero ([`all_taken`]). (2) Of two copies of the same bytes the later queued must
/// hold bytes at least as new: every copy's bytes are read after its own place in the queue was taken, so
/// after every announcement queued before it began, and an announcement comes after its write. What a late
/// read can see beyond that is a write not yet announced, whose own copy is queued later still.
static TAKING: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// How many threads can take bytes with the lock let go at once; a thread past them copies under the
/// lock.
const TAKERS: usize = 64;

/// Per announcing thread ([`taker`]): the number (as [`Feed::taken_out`] counts) of the first queued
/// copy whose bytes it is still taking, `u64::MAX` when it takes none. Written to a number under the
/// feed's lock, back to `u64::MAX` with no lock. The feed's own thread, which may leave copies queued
/// ([`prepare`]), takes, under the lock, the copies before the lowest of these: all their bytes are
/// in. Why: that thread waiting for every announcement to finish, with the feed's lock held, kept the
/// announcers out for the length of the longest copy (1.7 ms a frame).
static TAKER_FROM: [AtomicU64; TAKERS] = [const { AtomicU64::new(u64::MAX) }; TAKERS];

thread_local! {
    /// This thread's place in [`TAKER_FROM`]: `usize::MAX` not asked yet, [`TAKERS`] none left.
    static TAKER: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
}

/// This thread's place in [`TAKER_FROM`], given at its first announcement; `None` past [`TAKERS`]
/// threads.
fn taker() -> Option<usize> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let mut place = TAKER.get();
    if place == usize::MAX {
        place = NEXT.fetch_add(1, Ordering::Relaxed).min(TAKERS);
        TAKER.set(place);
    }
    (place < TAKERS).then_some(place)
}

impl Feed {
    /// [`Feed::queue`] without the bytes ([`TAKING`]): upload memory
    /// for `[from, to)` and its copy queued; the caller raises [`TAKING`]
    /// under the lock and takes the bytes into the memory returned with the
    /// lock let go.
    fn reserve(
        &mut self,
        start: usize,
        from: usize,
        to: usize,
        made: &mut Option<Made>,
    ) -> Result<*mut u8, Want> {
        let len = (to - from) as u64;
        let Piece {
            buffer,
            offset,
            data,
            arena,
        } = self.staging.cut_from(len, made)?;
        self.queued.push(Queued {
            buffer: CopyFrom::Upload(buffer),
            offset,
            arena,
            at: (from - start) as u64,
            len,
        });
        queued_now(self.queued.len());
        Ok(data)
    }

    /// bandaid (`TEMPO_INPLACE=1`): the copies of `[from, to)` queued from title memory where it
    /// lies (`sources`, from [`crate::inplace::sources`], cover it), with no bytes taken and no upload memory:
    /// each reads a buffer placed in the section the view shows, at the copy's execution.
    fn queue_in_place(
        &mut self,
        start: usize,
        from: usize,
        to: usize,
        sources: &[crate::inplace::Source],
    ) {
        // With the check: the model holds the bytes as they are now (the card reads them later, at least as new).
        #[cfg(feature = "diagnostics")]
        if let Some(model) = &mut self.model {
            take(
                from,
                model[from - start..to - start].as_mut_ptr(),
                to - from,
            );
        }
        for s in sources
            .iter()
            .filter(|s| s.at < to && s.at + s.len as usize > from)
        {
            let (lo, hi) = (from.max(s.at), to.min(s.at + s.len as usize));
            self.queued.push(Queued {
                buffer: CopyFrom::Title(s.placed.clone()),
                offset: s.offset + (lo - s.at) as u64,
                arena: None,
                at: (lo - start) as u64,
                len: (hi - lo) as u64,
            });
            crate::inplace::counted_in_place((hi - lo) as u64);
        }
        queued_now(self.queued.len());
    }

    /// Title bytes `[from, to)` of the heap into upload memory, and their
    /// copy queued, in this one section of the feed's lock. `made`: upload
    /// memory made for this range's [`Want`] with the lock let go, taken
    /// first; what of it is not used stays there for the caller to drop
    /// with the lock let go. `Err`: the range needs upload memory not yet
    /// made, and nothing was taken or queued.
    fn queue(
        &mut self,
        start: usize,
        from: usize,
        to: usize,
        made: &mut Option<Made>,
    ) -> Result<(), Want> {
        let len = (to - from) as u64;
        let Piece {
            buffer,
            offset,
            data,
            arena,
        } = self.staging.cut_from(len, made)?;
        // With the check: taken into the model, and from there into the
        // upload memory (write-combined: not read back).
        #[cfg(feature = "diagnostics")]
        if let Some(model) = &mut self.model {
            let beside = &mut model[from - start..to - start];
            take(from, beside.as_mut_ptr(), to - from);
            // SAFETY: `data` is mapped upload memory of `to - from` bytes,
            // apart from the model.
            unsafe { std::ptr::copy_nonoverlapping(beside.as_ptr(), data, to - from) };
            self.queued.push(Queued {
                buffer: CopyFrom::Upload(buffer),
                offset,
                arena,
                at: (from - start) as u64,
                len,
            });
            queued_now(self.queued.len());
            return Ok(());
        }
        take(from, data, to - from);
        self.queued.push(Queued {
            buffer: CopyFrom::Upload(buffer),
            offset,
            arena,
            at: (from - start) as u64,
            len,
        });
        queued_now(self.queued.len());
        Ok(())
    }
}

/// No upload memory could be made for a range of the heap: it did not go
/// up (said once).
fn no_upload_memory() {
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        tracing::warn!("the fed graphics heap: no upload memory; a range did not go up (said once)")
    });
}

/// The fed heap `shadow` (`Shadow::fed`) is made: it is registered, and its
/// whole range goes up from title memory, under the feed's lock (an
/// announcement is then either before it, and inside it, or after it, and
/// queued). Its upload memory is made first with no lock held
/// ([`Feed`]); the lock is then taken again, and if another fill came first
/// what was made is dropped with the lock let go. False if no upload memory
/// could be had for it (the heap is then not fed), or if another fill came
/// first.
pub(crate) fn fill(shadow: &Arc<Shadow>) -> bool {
    let (start, len) = shadow.span();
    let (start, end) = (start as usize, (start + len) as usize);
    let mut made: Option<Made> = None;
    loop {
        let mut feed = feed();
        if feed.heap.is_some() {
            drop(feed);
            drop(made);
            return false;
        }
        #[cfg(feature = "diagnostics")]
        if check_on() {
            feed.model = Some(vec![0; end - start]);
        }
        let mapped = shadow.fed_mapped();
        if mapped != 0 {
            // The direct path: the whole range goes up where it lies.
            take(start, mapped as *mut u8, end - start);
            written_out();
        } else if let Err(want) = feed.queue(start, start, end, &mut made) {
            #[cfg(feature = "diagnostics")]
            {
                feed.model = None;
            }
            drop(feed);
            drop(made.take());
            match want.make() {
                Some(m) => {
                    made = Some(m);
                    continue;
                }
                None => {
                    no_upload_memory();
                    return false;
                }
            }
        }
        #[cfg(feature = "diagnostics")]
        if check_on() {
            tracing::debug!(
                "the fed graphics heap's check (TEMPO_HEAP_CHECK=1): title memory against what went up, at each flip and at \
                 each list's submission over the ranges its binds read"
            );
        }
        feed.heap = Some(Heap {
            start,
            end,
            shadow: shadow.clone(),
        });
        // (Before the range: a caller that finds the range finds the copy.)
        let _ = FED.set(shadow.clone());
        // (Before the range too: an announcement that finds the range finds how it goes up.)
        DIRECT.store(mapped, Ordering::Release);
        RANGE[0].store(start as u64, Ordering::Release);
        RANGE[1].store(end as u64, Ordering::Release);
        drop(feed);
        drop(made);
        if mapped != 0 {
            tracing::info!(
                "the title's graphics heap {start:#x}+{len:#x}: one buffer in card memory the CPU maps, written from title \
                 memory where the card reads it at the title's announcements, with no upload memory and no copy queue \
                 between (TEMPO_FEED_DIRECT=0: through the copy queue); nothing compared, nothing fetched back, no guards"
            );
            return true;
        }
        // bandaid (`TEMPO_INPLACE`): the windows over the heap are opened now, while the title loads (opening
        // pins their pages, tens of milliseconds a window), not at the first copy in play. `probe`: the
        // sections behind the heap, with the host's answers.
        if crate::inplace::on() {
            crate::inplace::sources(start, end - start, &mut Vec::new());
        } else if crate::inplace::mode() == crate::inplace::Mode::Probe
            && let Some(host) = crate::host::host()
        {
            crate::inplace::probe_heap(&host.device, start, end);
        }
        tracing::info!(
            "the title's graphics heap {start:#x}+{len:#x}: one buffer in the card's memory, fed from title memory at the \
             title's announcements through the copy queue; nothing compared, nothing fetched back, no guards"
        );
        return true;
    }
}

/// The fed heap, if it holds title memory `[start, start + len)`: another
/// title buffer inside the heap's shares its copy.
pub(crate) fn holding(start: u64, len: u64) -> Option<Arc<Shadow>> {
    holds(start, len)
        .then(|| feed().heap.as_ref().map(|h| h.shadow.clone()))
        .flatten()
}

/// Whether title memory `[at, at + len)` lies in the fed heap (two loads).
pub(crate) fn holds(at: u64, len: u64) -> bool {
    let end = RANGE[1].load(Ordering::Acquire);
    end != 0 && at >= RANGE[0].load(Ordering::Acquire) && at.saturating_add(len) <= end
}

/// The fed heap's copy once its card buffer is made, with no lock: it is
/// made once and never let go (the feed holds it for the run), so what
/// is made on its buffer or answers with it needs no count of its own.
static FED: OnceLock<Arc<Shadow>> = OnceLock::new();

/// [`FED`], if title memory `[at, at + len)` lies in the fed heap.
pub(crate) fn copy_holding(at: u64, len: u64) -> Option<&'static Arc<Shadow>> {
    if !holds(at, len) {
        return None;
    }
    FED.get()
}

/// [`FED`], if its card buffer is made.
pub(crate) fn fed_copy() -> Option<&'static Arc<Shadow>> {
    FED.get()
}

/// The card buffer, with the title range it is of (start, bytes), once it
/// is made.
pub(crate) fn card_buffer() -> Option<(ID3D12Resource, u64, u64)> {
    let feed = feed();
    let heap = feed.heap.as_ref()?;
    Some((
        heap.shadow.buffer.clone(),
        heap.start as u64,
        (heap.end - heap.start) as u64,
    ))
}

/// `[from, to)` without the ranges in `skip` (sorted and apart), in order.
fn outside(from: usize, to: usize, skip: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = from;
    for &(a, b) in skip.iter().filter(|&&(a, b)| a < to && b > from) {
        if a > at {
            out.push((at, a));
        }
        at = at.max(b);
    }
    if at < to {
        out.push((at, to));
    }
    out
}

/// These bytes of title memory, `[address, address + len)`, are final now
/// (`event`: what the title's announcement was). Cut to the heap's range:
/// their copy into the card buffer is queued, with the bytes as they are
/// now, ahead of the next host submission; what lies in the card's own
/// ranges ([`cards_own`]) is refused (counted). Before the card buffer is
/// made they are dropped (counted): its first fill carries them. Called
/// from any title thread.
///
/// Where a range needs upload memory not yet made, the feed's lock is let
/// go while it is made ([`Feed`]) and the announcement goes on from that
/// range with the lock taken again, the ranges worked out again with the
/// card's own ranges as they are then. Each range's bytes are taken and
/// its copy queued in one section of the lock, so a later copy of the same
/// bytes holds later bytes.
pub fn written(address: usize, len: usize, event: Event) {
    let _part = crate::tparts::part(crate::tparts::HOOK_FEED);
    // bandaid: an announcement made inside a hold of the table-bind lock is timed (`tempo_tracy::locks`,
    // TEMPO_PAR_WAITS=1; otherwise one thread-local read).
    let inside = tempo_tracy::locks::in_table_hold();
    written_now(address, len, event);
    tempo_tracy::locks::table_inside(inside);
}

/// [`written`], the announcement itself.
fn written_now(address: usize, len: usize, event: Event) {
    if len == 0 || !on() {
        return;
    }
    TAKE_EVENT.set(event as usize);
    let end = address.saturating_add(len);
    // Outside the heap, once its range is known: no lock.
    let (start, stop) = (
        RANGE[0].load(Ordering::Acquire) as usize,
        RANGE[1].load(Ordering::Acquire) as usize,
    );
    if stop != 0 && (address >= stop || end <= start) {
        return;
    }
    // The direct path: once the card buffer is made in card memory the CPU maps, the bytes are written there.
    let mapped = DIRECT.load(Ordering::Acquire);
    if stop != 0 && mapped != 0 {
        written_direct(address.max(start), end.min(stop), start, mapped, event);
        return;
    }
    // bandaid (`TEMPO_INPLACE`, on by default, `off` turns it off): a cache write-back's or a transient release's
    // range, if views of sections committed whole show all of it, is copied from where it lies; worked out
    // before the feed's lock (the views' lock and the host's calls), used under it.
    let mut in_place: Vec<crate::inplace::Source> = Vec::new();
    let in_place_ok = stop != 0
        && matches!(event, Event::WriteBack | Event::TransientRelease)
        && crate::inplace::on()
        && crate::inplace::sources(
            address.max(start),
            end.min(stop) - address.max(start),
            &mut in_place,
        );
    // Where the bytes not yet queued begin, and upload memory made for the
    // range there.
    let mut at = address;
    let mut made: Option<Made> = None;
    // Whether this announcement is counted among those refused in part.
    let mut refused = false;
    loop {
        let mut feed = feed();
        let Some(heap) = &feed.heap else {
            drop(feed);
            drop(made);
            count(DROPPED, 1);
            count(DROPPED + 1, len as u64);
            return;
        };
        let (start, from, to) = (heap.start, at.max(heap.start), end.min(heap.end));
        // The range that wants upload memory, and where it begins.
        let mut wanted: Option<(Want, usize)> = None;
        // The pieces queued in this section whose bytes are taken after it ([`TAKING`]: title address,
        // upload memory, bytes); past four a piece is taken under the lock.
        let mut late = [(0usize, std::ptr::null_mut::<u8>(), 0usize); 4];
        let mut lates = 0;
        // The thread's place among the takers: with none, or with the check's model, it copies under the lock.
        #[cfg(feature = "diagnostics")]
        let place = if feed.model.is_none() { taker() } else { None };
        #[cfg(not(feature = "diagnostics"))]
        let place = taker();
        // The number of the first copy this section queues: its first late piece is that or later.
        let first_here = feed.taken_out + feed.queued.len() as u64;
        if from < to {
            let pieces = outside(from, to, &feed.cards_own);
            let mut kept = 0;
            for (a, b) in pieces {
                let did = if in_place_ok {
                    feed.queue_in_place(start, a, b, &in_place);
                    Ok(())
                } else if place.is_some() && lates < late.len() {
                    feed.reserve(start, a, b, &mut made).map(|data| {
                        late[lates] = (a, data, b - a);
                        lates += 1;
                    })
                } else {
                    feed.queue(start, a, b, &mut made)
                };
                match did {
                    Ok(()) => {
                        kept += b - a;
                        count(2 * event as usize, 1);
                        count(2 * event as usize + 1, (b - a) as u64);
                        // With the check: the differing runs this covers are stated.
                        #[cfg(feature = "diagnostics")]
                        if let Feed {
                            follow,
                            model: Some(model),
                            ..
                        } = &mut *feed
                        {
                            follow.stated(a, b, event, model, start);
                        }
                    }
                    Err(want) => {
                        wanted = Some((want, a));
                        break;
                    }
                }
            }
            // The card's own bytes passed over in this section.
            let passed = wanted.as_ref().map_or(to, |w| w.1) - from;
            if kept < passed {
                if !refused {
                    count(REFUSED, 1);
                    refused = true;
                }
                count(REFUSED + 1, (passed - kept) as u64);
            }
        }
        if lates != 0 {
            // Under the lock: a send that takes the lock after this waits for the bytes, or takes only
            // the copies queued before this section's ([`TAKER_FROM`]).
            TAKING.fetch_add(1, Ordering::AcqRel);
            if let Some(place) = place {
                TAKER_FROM[place].store(first_here, Ordering::Release);
            }
        }
        drop(feed);
        if lates != 0 {
            for &(src, dst, len) in &late[..lates] {
                take(src, dst, len);
            }
            if let Some(place) = place {
                TAKER_FROM[place].store(u64::MAX, Ordering::Release);
            }
            TAKING.fetch_sub(1, Ordering::AcqRel);
        }
        // Made for a range that came out otherwise: dropped unlocked.
        drop(made.take());
        let Some((want, a)) = wanted else { return };
        match want.make() {
            Some(m) => made = Some(m),
            None => {
                no_upload_memory();
                return;
            }
        }
        at = a;
    }
}

/// The layer itself wrote title memory `[at, at + len)` on the CPU (a value
/// a title list writes when it has run, what a card wrote put back, a title
/// copy carried out in memory: `crate::watch::our_write`,
/// `crate::queue::Written`): what of it lies in the fed heap goes up to the
/// card buffer as an announcement does, since title memory is the truth of
/// every byte the CPU writes there.
pub(crate) fn layer_wrote(at: usize, len: usize) {
    let (start, end) = (
        RANGE[0].load(Ordering::Acquire) as usize,
        RANGE[1].load(Ordering::Acquire) as usize,
    );
    if end != 0 && at < end && at.saturating_add(len) > start {
        written(at, len, Event::Layer);
    }
}

/// The set of title address ranges `[from, to)` the card alone writes (the
/// title's frame heaps 4 and 5) is now `ranges`: what an announcement holds
/// there is refused ([`written`]). The hooks tell it at each frame flip.
pub fn cards_own(ranges: &[(usize, usize)]) {
    let mut own: Vec<(usize, usize)> = ranges.iter().copied().filter(|&(a, b)| a < b).collect();
    own.sort_unstable();
    let mut joined: Vec<(usize, usize)> = Vec::with_capacity(own.len());
    for (a, b) in own {
        match joined.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => joined.push((a, b)),
        }
    }
    *CARDS.write().unwrap_or_else(|e| e.into_inner()) = joined.clone();
    // (After the list: a thread that sees the new count takes the new list, [`cards_here`].)
    CARDS_NOW.fetch_add(1, Ordering::Release);
    feed().cards_own = joined;
}

/// The heap's named parts are now `named` (the title's frame heaps' buffers
/// and pools, as the hooks know them): the check reports the bytes that
/// differ by them. The hooks tell it at each frame flip.
pub fn regions(named: &[Region]) {
    #[cfg(feature = "diagnostics")]
    if check_on() {
        let mut feed = feed();
        if feed.regions.len() != named.len()
            || feed
                .regions
                .iter()
                .zip(named)
                .any(|(a, b)| (a.from, a.to) != (b.from, b.to))
        {
            feed.regions = named.to_vec();
        }
    }
    #[cfg(not(feature = "diagnostics"))]
    let _ = named;
}

/// The title's frame heaps flipped (after the flip's own [`written`]
/// calls): with the check, title memory is compared with what went up, the
/// flip is counted ([`FLIPS`]), and the differing ranges of lists' reads
/// that are followed far enough are settled ([`Follow::flipped`]).
pub fn flipped() {
    #[cfg(feature = "diagnostics")]
    crate::passrec::flip();
    #[cfg(feature = "diagnostics")]
    if check_on() && on() {
        check();
        let flips = FLIPS.fetch_add(1, Ordering::Relaxed) + 1;
        let lines = feed().follow.flipped(flips);
        for line in lines {
            tracing::debug!("{line}");
        }
    }
}

/// The check's counts since the last report: flips checked, bytes that
/// differed, the 4 KiB pages they lay in, and of the bytes those in the
/// card's own ranges.
#[cfg(feature = "diagnostics")]
static CHECKED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// At a flip, with the check: title memory over the heap's range but the
/// transient pool against the model, under the feed's lock (no announcement
/// changes either meanwhile). One line when something differs: the bytes,
/// the 4 KiB pages they lie in, those in the card's own ranges, and the
/// first sixteen differing bytes with what went up and what is there now.
#[cfg(feature = "diagnostics")]
fn check() {
    const CHUNK: usize = 1 << 20;
    let feed = feed();
    let (Some(heap), Some(model)) = (&feed.heap, &feed.model) else {
        return;
    };
    let transient = (
        TRANSIENT[0].load(Ordering::Relaxed) as usize,
        TRANSIENT[1].load(Ordering::Relaxed) as usize,
    );
    // Not before the transient pool is known: its pages would be compared.
    if transient.0 >= transient.1 {
        return;
    }
    let skip = [transient];
    // The bytes that differ, by named part; the last count is of those in
    // none.
    let mut by_part = vec![0u64; feed.regions.len() + 1];
    let own = |at: usize| {
        let i = feed.cards_own.partition_point(|&(_, b)| b <= at);
        feed.cards_own.get(i).is_some_and(|&(a, _)| a <= at)
    };
    let mut now = vec![0u8; CHUNK];
    let (mut bytes, mut pages, mut in_own, mut unread) = (0u64, 0u64, 0u64, 0u64);
    let mut last_page = usize::MAX;
    // The first differing bytes: the address, what went up, what title
    // memory holds.
    let mut first: Vec<(usize, u8, u8)> = Vec::new();
    for (a, b) in outside(heap.start, heap.end, &skip) {
        let mut at = a;
        while at < b {
            let n = (b - at).min(CHUNK);
            let now = &mut now[..n];
            if !crate::safecopy::copy_known(at as *const u8, now.as_mut_ptr(), n)
                && !crate::host::read_title(at as *const u8, now)
            {
                unread += n as u64;
                at += n;
                continue;
            }
            let was = &model[at - heap.start..at - heap.start + n];
            if now != was {
                for (i, (&is, &went)) in
                    now.iter().zip(was).enumerate().filter(|(_, (x, y))| x != y)
                {
                    let address = at + i;
                    bytes += 1;
                    if address >> 12 != last_page {
                        last_page = address >> 12;
                        pages += 1;
                    }
                    in_own += u64::from(own(address));
                    let part = feed
                        .regions
                        .iter()
                        .position(|r| (r.from..r.to).contains(&address));
                    by_part[part.unwrap_or(feed.regions.len())] += 1;
                    if first.len() < 16 {
                        first.push((address, went, is));
                    }
                }
            }
            at += n;
        }
    }
    let parts: Vec<String> = by_part
        .iter()
        .enumerate()
        .filter(|(_, n)| **n > 0)
        .map(|(i, n)| {
            format!(
                "{} {n}",
                feed.regions
                    .get(i)
                    .map_or("elsewhere in the heap", |r| r.name)
            )
        })
        .collect();
    drop(feed);
    for (c, v) in CHECKED.iter().zip([1, bytes, pages, in_own]) {
        c.fetch_add(v, Ordering::Relaxed);
    }
    if bytes > 0 || unread > 0 {
        let first: Vec<String> = first
            .iter()
            .map(|(a, went, is)| format!("{a:#x} {went:02x}>{is:02x}"))
            .collect();
        tracing::debug!(
            "the fed graphics heap at the flip: {bytes} bytes of title memory differ from what went up, in {pages} pages \
             of 4 KiB, {in_own} of them in the card's own ranges; by part: {}; the first (address, the byte that went \
             up > the byte there now) {}; {unread} bytes could not be read",
            parts.join(", "),
            first.join(", ")
        );
    }
}

/// The frame heaps' flips since the check began ([`flipped`]): the clock
/// the check measures lists and announcements by. The title records the
/// lists of frame k between the flip that begins k and the next one, and
/// states frame k's frame-heap bytes final at its write-back job (after
/// the first flip) and at the next flip's ranges.
#[cfg(feature = "diagnostics")]
static FLIPS: AtomicU64 = AtomicU64::new(0);

/// A program whose bind asked for a range: its stage and the first 8 bytes
/// of its hash, as other lines print programs.
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Program {
    stage: &'static str,
    hash: u64,
}

#[cfg(feature = "diagnostics")]
fn program_words(program: Option<Program>) -> String {
    match program {
        Some(p) => format!("{} {:016x}", p.stage, p.hash),
        None => "no program (a bind outside a stage's roots and tables)".to_owned(),
    }
}

#[cfg(feature = "diagnostics")]
thread_local! {
    /// With the check: the program whose stage this thread binds
    /// ([`Binding`]).
    static PROGRAM: std::cell::Cell<Option<Program>> = const { std::cell::Cell::new(None) };
    /// With the check: the submission this thread prepares: its host
    /// queue ([`Submitting`], `usize::MAX` none), and whether its lists are
    /// a part a queue held behind a wait and released ([`Released`]).
    static SUBMITTING_QUEUE: std::cell::Cell<(usize, bool)> = const { std::cell::Cell::new((usize::MAX, false)) };
}

/// With the check, while a stage of a draw or dispatch is bound
/// (`crate::draw`, `State::bind`): the asks of the fed heap this thread
/// makes meanwhile are that stage's program's. Nothing without the check.
#[cfg(feature = "diagnostics")]
#[must_use]
pub(crate) struct Binding(Option<Option<Program>>);

#[cfg(feature = "diagnostics")]
impl Binding {
    /// The stage `stage` of the program whose hash is `hash` (as logged).
    pub(crate) fn stage(stage: &'static str, hash: &str) -> Binding {
        if !check_on() {
            return Binding(None);
        }
        let hash = hash
            .get(..16)
            .and_then(|h| u64::from_str_radix(h, 16).ok())
            .unwrap_or(0);
        Binding(Some(PROGRAM.replace(Some(Program { stage, hash }))))
    }
}

#[cfg(feature = "diagnostics")]
impl Drop for Binding {
    fn drop(&mut self) {
        if let Some(before) = self.0.take() {
            PROGRAM.set(before);
        }
    }
}

/// With the check, while `Host::submit` prepares a submission on this
/// thread: the host queue its lists go to (`crate::queues`).
#[cfg(feature = "diagnostics")]
#[must_use]
pub(crate) struct Submitting(Option<usize>);

#[cfg(feature = "diagnostics")]
impl Submitting {
    pub(crate) fn to(queue: usize) -> Submitting {
        if !check_on() {
            return Submitting(None);
        }
        let (before, held) = SUBMITTING_QUEUE.get();
        SUBMITTING_QUEUE.set((queue, held));
        Submitting(Some(before))
    }
}

#[cfg(feature = "diagnostics")]
impl Drop for Submitting {
    fn drop(&mut self) {
        if let Some(before) = self.0.take() {
            SUBMITTING_QUEUE.set((before, SUBMITTING_QUEUE.get().1));
        }
    }
}

/// With the check, while a part a queue held behind a wait is submitted
/// (`crate::queue::release_held`): its lists are such a part.
#[cfg(feature = "diagnostics")]
#[must_use]
pub(crate) struct Released(Option<bool>);

#[cfg(feature = "diagnostics")]
impl Released {
    pub(crate) fn part() -> Released {
        if !check_on() {
            return Released(None);
        }
        let (queue, before) = SUBMITTING_QUEUE.get();
        SUBMITTING_QUEUE.set((queue, true));
        Released(Some(before))
    }
}

#[cfg(feature = "diagnostics")]
impl Drop for Released {
    fn drop(&mut self) {
        if let Some(before) = self.0.take() {
            SUBMITTING_QUEUE.set((SUBMITTING_QUEUE.get().0, before));
        }
    }
}

/// Who asked for a range: the bind's kind (`crate::askwhy`), and the
/// program whose bind it was.
#[cfg(feature = "diagnostics")]
type Asker = (&'static str, Option<Program>);

/// With the check: the ranges of the fed heap a list's binds read (each
/// ask of the fed heap's copy, `Shadow::refresh`), each once, compared with
/// the model at the list's submission ([`Reads::check`]). Left out: asks
/// that declare no size, asks of what the card writes (unordered views, a
/// copy's destination), asks spanning a whole copy, and asks of more than
/// [`reads::WIDEST`] bytes (a view of a pool, a frame heap or the heap
/// itself that its stage reads a part of by an index: most of it is other
/// lists' memory, some still being written), each counted. A range asked
/// for twice in a list is its first asker's.
#[cfg(feature = "diagnostics")]
#[derive(Default)]
pub(crate) struct Reads {
    /// The first address, the bytes, and who asked.
    ranges: Vec<(u64, u64, Asker)>,
    seen: std::collections::HashSet<(u64, u64)>,
    /// [`FLIPS`] when the first range was noted: the frame the list's
    /// binds were recorded in.
    recorded: u64,
}

/// The reads' counts since the last report: ranges compared and their
/// bytes; ranges that differed, their differing bytes, and of the ranges
/// those in the transient pool; asks left out for no size, for their kind;
/// ranges cut for the card's own memory; ranges that could not be read;
/// asks left out for their width.
#[cfg(feature = "diagnostics")]
static READS: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];
#[cfg(feature = "diagnostics")]
mod reads {
    pub(super) const RANGES: usize = 0;
    pub(super) const BYTES: usize = 1;
    pub(super) const DIFFER: usize = 2;
    pub(super) const DIFFER_BYTES: usize = 3;
    pub(super) const DIFFER_TRANSIENT: usize = 4;
    pub(super) const NO_SIZE: usize = 5;
    pub(super) const KIND: usize = 6;
    pub(super) const OWN: usize = 7;
    pub(super) const UNREAD: usize = 8;
    pub(super) const WIDE: usize = 9;
    /// The bytes of the widest ask compared.
    pub(super) const WIDEST: u64 = 1 << 20;
    /// The differing ranges said in full between two reports, at most:
    /// this many for each part of the heap, none of them said before (the
    /// ranges of a run's start do not use up the world's).
    pub(super) const SAID_MOST: u32 = 8;
    /// And in a whole run, at most: each differing range is looked for
    /// among those said.
    pub(super) const SAID_IN_ALL: usize = 1024;
    /// The readers the report names, the most differing ranges first.
    pub(super) const READERS_SAID: usize = 16;
}

/// The list being submitted, for the check ([`Reads::check`]): its host
/// queue (`usize::MAX`: not known), whether it is a part a queue held and
/// released, its submission's number (`crate::host::started`), and
/// [`FLIPS`] when its binds were recorded.
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy)]
struct Sent {
    queue: usize,
    held: bool,
    number: u64,
    recorded: u64,
}

/// A reader of a differing range in the tally: who asked, the heap's part,
/// the host queue, whether the list was a released part, and whether it was
/// submitted after a flip that followed the recording of its binds.
#[cfg(feature = "diagnostics")]
type ReaderKey = (Asker, &'static str, usize, bool, bool);

/// The differing ranges and their differing bytes since the last report, by
/// reader.
#[cfg(feature = "diagnostics")]
static READS_BY: Mutex<Vec<(ReaderKey, (u64, u64))>> = Mutex::new(Vec::new());

/// The differing ranges said in full so far (their first address and
/// bytes), and how many of each part of the heap since the last report
/// ([`reads::SAID_MOST`]).
#[cfg(feature = "diagnostics")]
type Said = (Vec<(usize, usize)>, Vec<(&'static str, u32)>);
#[cfg(feature = "diagnostics")]
static READS_SAID: Mutex<Said> = Mutex::new((Vec::new(), Vec::new()));

/// Whether the differing range `[a, b)` in `part` is to be said in full:
/// not said before, and its part's count not full.
#[cfg(feature = "diagnostics")]
fn say(a: usize, b: usize, part: &'static str) -> bool {
    let mut said = READS_SAID.lock().unwrap_or_else(|e| e.into_inner());
    let (ranges, parts) = &mut *said;
    if ranges.len() >= reads::SAID_IN_ALL || ranges.contains(&(a, b - a)) {
        return false;
    }
    let at = match parts.iter().position(|(p, _)| *p == part) {
        Some(at) => at,
        None => {
            parts.push((part, 0));
            parts.len() - 1
        }
    };
    if parts[at].1 >= reads::SAID_MOST {
        return false;
    }
    parts[at].1 += 1;
    ranges.push((a, b - a));
    true
}

#[cfg(feature = "diagnostics")]
impl Reads {
    /// A bind asks for `len` bytes at title address `address` of the fed
    /// heap (cut to the heap's end), by `ask`, for the program this thread
    /// binds ([`Binding`]).
    pub(crate) fn note(&mut self, address: u64, len: u64, ask: crate::askwhy::Ask) {
        use crate::askwhy::Who;
        if matches!(
            ask.who(),
            Who::RootUav | Who::TableUav | Who::CopyDest | Who::HeapViews | Who::RtWhole
        ) {
            READS[reads::KIND].fetch_add(1, Ordering::Relaxed);
            return;
        }
        let Some(declared) = ask.declared() else {
            READS[reads::NO_SIZE].fetch_add(1, Ordering::Relaxed);
            return;
        };
        let len = len.min(declared);
        if len > reads::WIDEST {
            READS[reads::WIDE].fetch_add(1, Ordering::Relaxed);
            return;
        }
        if len != 0 && self.seen.insert((address, len)) {
            if self.ranges.is_empty() {
                self.recorded = FLIPS.load(Ordering::Relaxed);
            }
            self.ranges
                .push((address, len, (ask.who_words(), PROGRAM.get())));
        }
    }

    /// At the list's submission, before the copies queued are sent: each
    /// range's bytes in title memory against the model, the submission
    /// as this thread prepares it ([`Submitting`], [`Released`]).
    pub(crate) fn check(&mut self) {
        if !self.ranges.is_empty() {
            let (queue, held) = SUBMITTING_QUEUE.get();
            compare(
                &self.ranges,
                Sent {
                    queue,
                    held,
                    number: crate::host::started(),
                    recorded: self.recorded,
                },
            );
        }
        self.ranges.clear();
        self.seen.clear();
    }

    /// At the list's reset.
    pub(crate) fn reuse(&mut self) {
        use crate::host::Reuse;
        self.ranges.reuse();
        self.seen.reuse();
    }
}

/// Differing bytes less than this far apart are one run.
#[cfg(feature = "diagnostics")]
const RUN_GAP: usize = 16;
/// The runs of a differing range said and followed, at most: its first.
#[cfg(feature = "diagnostics")]
const RUNS: usize = 8;
/// The bytes of title memory kept from a run's start at the submission,
/// against which an announcement's are held ([`Stated::same`]).
#[cfg(feature = "diagnostics")]
const SAMPLE: usize = 16;
/// The flips after a submission over which its differing ranges are
/// followed: as many as a frame heap has buffers at most, so a range of a
/// frame heap is not followed into its buffer's next frame.
#[cfg(feature = "diagnostics")]
const FOLLOW_FLIPS: u64 = 3;
/// The differing ranges followed at once, at most; more are counted.
#[cfg(feature = "diagnostics")]
const FOLLOW_MOST: usize = 4096;

/// An announcement ([`written`]) that covered the first byte of a run of
/// differing bytes after the list's submission.
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy)]
struct Stated {
    event: Event,
    /// Whether the list's flight had landed (`crate::host::finished`).
    landed: bool,
    /// Flips between the submission and the announcement.
    flips: u64,
    /// Whether the announcement carried, from the run's start, the bytes
    /// title memory held at the submission: the bytes the list was sent
    /// beside are the ones the title stated final then.
    same: bool,
}

/// A run of differing bytes of a followed range: title memory `[from, to)`,
/// the first [`SAMPLE`] bytes from `from` at the submission (`n` of them),
/// and the first announcement that covered `from`.
#[cfg(feature = "diagnostics")]
struct Run {
    from: usize,
    to: usize,
    now: [u8; SAMPLE],
    n: u8,
    stated: Option<Stated>,
}

/// A differing range of a list's reads, followed from the list's
/// submission until each of its runs is stated or [`FOLLOW_FLIPS`] flips
/// have passed.
#[cfg(feature = "diagnostics")]
struct Followed {
    /// Its number in the lines.
    id: u64,
    /// Whether the range was said in full: its outcome is said too.
    said: bool,
    /// Title memory `[at, at + len)`, in the heap's part `part`.
    at: usize,
    len: usize,
    part: &'static str,
    asker: Asker,
    sent: Sent,
    /// [`FLIPS`] at the submission.
    flip: u64,
    runs: Vec<Run>,
    /// The range's runs beyond those followed.
    more: u32,
}

#[cfg(feature = "diagnostics")]
impl Followed {
    /// The line said when a range said in full is settled.
    fn line(&self) -> String {
        let stated = self.runs.iter().filter(|r| r.stated.is_some()).count();
        let runs: Vec<String> = self
            .runs
            .iter()
            .map(|r| {
                let place = format!("+{:#x} ({} bytes)", r.from - self.at, r.to - r.from);
                match r.stated {
                    None => format!("{place}: not stated"),
                    Some(s) => format!(
                        "{place}: {} {} {} flips after the submission, {} bytes",
                        s.event.words(),
                        if s.landed {
                            "after its flight landed,"
                        } else {
                            "before its flight landed,"
                        },
                        s.flips,
                        if s.same { "the same" } else { "other" },
                    ),
                }
            })
            .collect();
        format!(
            "the fed graphics heap's range {} ({:#x} bytes at {:#x} in {}, read by a {} of {}, submission {}) followed to the \
             title's statements: {stated} of its first {} runs of differing bytes (of {}) stated by the flip {FOLLOW_FLIPS} \
             after the submission: {}",
            self.id,
            self.len,
            self.at,
            self.part,
            self.asker.0,
            program_words(self.asker.1),
            self.sent.number,
            self.runs.len(),
            self.runs.len() + self.more as usize,
            runs.join(", "),
        )
    }
}

/// The outcome of a settled range, by its first run: stated before the
/// list's flight landed (the same bytes, other bytes), after it landed and
/// before the next flip (same, other), by flip [`FOLLOW_FLIPS`] (same,
/// other), or not by then.
#[cfg(feature = "diagnostics")]
const OUTCOMES: usize = 7;

#[cfg(feature = "diagnostics")]
fn outcome(stated: Option<Stated>) -> usize {
    match stated {
        Some(s) if !s.landed => usize::from(!s.same),
        Some(s) if s.flips == 0 => 2 + usize::from(!s.same),
        Some(s) => 4 + usize::from(!s.same),
        None => 6,
    }
}

/// The ranges settled since the last report, by the heap's part, whether
/// the list was submitted after a flip that followed its recording, and
/// whether it was a released part ([`outcome`]); and the differing ranges
/// not followed ([`FOLLOW_MOST`]).
#[cfg(feature = "diagnostics")]
type OutcomeKey = (&'static str, bool, bool);
#[cfg(feature = "diagnostics")]
static SETTLED: Mutex<Vec<(OutcomeKey, [u64; OUTCOMES])>> = Mutex::new(Vec::new());
#[cfg(feature = "diagnostics")]
static UNFOLLOWED: AtomicU64 = AtomicU64::new(0);

/// The differing ranges being followed, under the feed's lock: a range is
/// added at its list's submission ([`compare`]), every announcement queued
/// marks the runs whose first byte it covers ([`Follow::stated`]), and at
/// each flip the ranges whose runs are all stated, or whose
/// [`FOLLOW_FLIPS`] flips have passed, are settled ([`Follow::flipped`]).
#[cfg(feature = "diagnostics")]
struct Follow {
    ranges: Vec<Followed>,
    /// Each followed run's first byte, its range's place in `ranges` and
    /// its place in that range's runs; sorted by the first byte when
    /// `sorted`.
    index: Vec<(usize, u32, u8)>,
    sorted: bool,
    next: u64,
}

#[cfg(feature = "diagnostics")]
impl Follow {
    const fn new() -> Follow {
        Follow {
            ranges: Vec::new(),
            index: Vec::new(),
            sorted: true,
            next: 0,
        }
    }

    /// A differing range `[at, at + now.len())` of a list's reads at its
    /// submission: `runs` its first runs of differing bytes (offsets from
    /// `at`), `more` the others, `now` title memory over it. Its number,
    /// unless [`FOLLOW_MOST`] are followed already.
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        at: usize,
        now: &[u8],
        part: &'static str,
        asker: Asker,
        sent: Sent,
        runs: &[(usize, usize)],
        more: u32,
        said: bool,
    ) -> Option<u64> {
        if self.ranges.len() >= FOLLOW_MOST {
            UNFOLLOWED.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        let id = self.next;
        self.next += 1;
        let place = self.ranges.len() as u32;
        let index = &mut self.index;
        let runs = runs
            .iter()
            .enumerate()
            .map(|(k, &(from, to))| {
                let n = SAMPLE.min(now.len() - from);
                let mut sample = [0; SAMPLE];
                sample[..n].copy_from_slice(&now[from..from + n]);
                index.push((at + from, place, k as u8));
                Run {
                    from: at + from,
                    to: at + to,
                    now: sample,
                    n: n as u8,
                    stated: None,
                }
            })
            .collect();
        self.sorted = false;
        self.ranges.push(Followed {
            id,
            said,
            at,
            len: now.len(),
            part,
            asker,
            sent,
            flip: FLIPS.load(Ordering::Relaxed),
            runs,
            more,
        });
        Some(id)
    }

    /// An announcement `event` of `[from, to)` was queued, its bytes now in
    /// `model` (the heap's from `start`): each followed run whose first
    /// byte it covers and that nothing stated yet is stated by it.
    fn stated(&mut self, from: usize, to: usize, event: Event, model: &[u8], start: usize) {
        if self.index.is_empty() {
            return;
        }
        if !self.sorted {
            self.index.sort_unstable_by_key(|r| r.0);
            self.sorted = true;
        }
        let Follow { ranges, index, .. } = self;
        let (flips, finished) = (FLIPS.load(Ordering::Relaxed), crate::host::finished());
        let first = index.partition_point(|r| r.0 < from);
        for &(at, place, k) in index[first..].iter().take_while(|r| r.0 < to) {
            let range = &mut ranges[place as usize];
            let run = &mut range.runs[usize::from(k)];
            if run.stated.is_some() {
                continue;
            }
            let n = usize::from(run.n).min(to - at);
            run.stated = Some(Stated {
                event,
                landed: finished >= range.sent.number,
                flips: flips.saturating_sub(range.flip),
                same: model[at - start..at - start + n] == run.now[..n],
            });
        }
    }

    /// Flip `now` ([`FLIPS`]): the ranges whose runs are all stated, or
    /// whose [`FOLLOW_FLIPS`] flips have passed, are settled and counted;
    /// the lines of those said in full come back.
    fn flipped(&mut self, now: u64) -> Vec<String> {
        let mut lines = Vec::new();
        let before = self.ranges.len();
        let mut settled = SETTLED.lock().unwrap_or_else(|e| e.into_inner());
        self.ranges.retain(|r| {
            if now < r.flip + FOLLOW_FLIPS && r.runs.iter().any(|run| run.stated.is_none()) {
                return true;
            }
            let key = (r.part, r.flip > r.sent.recorded, r.sent.held);
            let at = match settled.iter().position(|(k, _)| *k == key) {
                Some(at) => at,
                None => {
                    settled.push((key, [0; OUTCOMES]));
                    settled.len() - 1
                }
            };
            settled[at].1[outcome(r.runs.first().and_then(|run| run.stated))] += 1;
            if r.said {
                lines.push(r.line());
            }
            false
        });
        if self.ranges.len() != before {
            self.index.clear();
            for (place, r) in self.ranges.iter().enumerate() {
                for (k, run) in r.runs.iter().enumerate() {
                    self.index.push((run.from, place as u32, k as u8));
                }
            }
            self.sorted = false;
        }
        lines
    }
}

/// The ranges a list being submitted reads in the fed heap (the first
/// address, the bytes, who asked), outside the card's own: title memory now
/// against the model, under the feed's lock (every announcement so far is
/// in the model, and its copy goes ahead of the submission). A range that
/// differs is counted by its reader ([`ReaderKey`]), followed ([`Follow`]),
/// and the first [`reads::SAID_MOST`] apart ones of each part since the
/// last report are said with
/// the list's submission, the runs of differing bytes, and sixteen bytes of
/// both from the first that differs.
#[cfg(feature = "diagnostics")]
fn compare(ranges: &[(u64, u64, Asker)], sent: Sent) {
    let add = |at: usize, n: u64| {
        READS[at].fetch_add(n, Ordering::Relaxed);
    };
    let mut feed = feed();
    let Feed {
        heap,
        model,
        follow,
        cards_own,
        regions,
        ..
    } = &mut *feed;
    let (Some(heap), Some(model)) = (heap.as_ref(), model.as_ref()) else {
        return;
    };
    let transient = (
        TRANSIENT[0].load(Ordering::Relaxed) as usize,
        TRANSIENT[1].load(Ordering::Relaxed) as usize,
    );
    let late = FLIPS.load(Ordering::Relaxed).saturating_sub(sent.recorded);
    let mut now: Vec<u8> = Vec::new();
    for &(address, len, asker) in ranges {
        let (from, to) = (
            (address as usize).max(heap.start),
            (address.saturating_add(len) as usize).min(heap.end),
        );
        if from >= to {
            continue;
        }
        let pieces = outside(from, to, cards_own.as_slice());
        if pieces.iter().map(|&(a, b)| b - a).sum::<usize>() < to - from {
            add(reads::OWN, 1);
        }
        for (a, b) in pieces {
            now.resize(b - a, 0);
            if !crate::safecopy::copy_known(a as *const u8, now.as_mut_ptr(), b - a)
                && !crate::host::read_title(a as *const u8, &mut now)
            {
                add(reads::UNREAD, 1);
                continue;
            }
            add(reads::RANGES, 1);
            add(reads::BYTES, (b - a) as u64);
            let went = &model[a - heap.start..b - heap.start];
            if now.as_slice() == went {
                continue;
            }
            // The differing bytes, and their runs (offsets from `a`): the
            // first [`RUNS`] kept, the others counted.
            let mut runs: Vec<(usize, usize)> = Vec::new();
            let (mut differing, mut more, mut end, mut kept) = (0u64, 0u32, None::<usize>, false);
            for (i, _) in now
                .iter()
                .zip(went)
                .enumerate()
                .filter(|(_, (x, y))| x != y)
            {
                differing += 1;
                if end.is_some_and(|e| i < e + RUN_GAP) {
                    if kept && let Some(run) = runs.last_mut() {
                        run.1 = i + 1;
                    }
                } else {
                    kept = runs.len() < RUNS;
                    if kept {
                        runs.push((i, i + 1));
                    } else {
                        more += 1;
                    }
                }
                end = Some(i + 1);
            }
            let first = runs.first().map_or(0, |r| r.0);
            let in_transient = (transient.0..transient.1).contains(&a);
            let part = if in_transient {
                "the transient pool"
            } else {
                regions
                    .iter()
                    .find(|r| (r.from..r.to).contains(&a))
                    .map_or("elsewhere in the heap", |r| r.name)
            };
            add(reads::DIFFER, 1);
            add(reads::DIFFER_BYTES, differing);
            add(reads::DIFFER_TRANSIENT, u64::from(in_transient));
            {
                let key = (asker, part, sent.queue, sent.held, late > 0);
                let mut by = READS_BY.lock().unwrap_or_else(|e| e.into_inner());
                match by.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, n)) => {
                        n.0 += 1;
                        n.1 += differing;
                    }
                    None => by.push((key, (1, differing))),
                }
            }
            let said = say(a, b, part);
            let id = follow.add(a, &now, part, asker, sent, &runs, more, said);
            if said {
                let hex = |bytes: &[u8]| {
                    bytes[first..bytes.len().min(first + 16)]
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>()
                };
                let places: Vec<String> = runs
                    .iter()
                    .map(|&(x, y)| format!("+{x:#x} ({} bytes)", y - x))
                    .collect();
                tracing::warn!(
                    "the fed graphics heap at a list's submission (frame {}, submission {} to the {} queue{}, {late} flips after \
                     its binds were recorded): the {:#x} bytes at {a:#x} in {part} that a {} of {} reads differ from what \
                     went up in {differing} bytes, in {} runs (bytes under {RUN_GAP} apart are one run), the first {}; at \
                     +{first:#x}: went up {}, there now {}; the ask was {len:#x} bytes at {address:#x}; {}",
                    crate::frame::current(),
                    sent.number,
                    queue_words(sent.queue),
                    if sent.held {
                        ", a part held behind a wait and released"
                    } else {
                        ""
                    },
                    b - a,
                    asker.0,
                    program_words(asker.1),
                    runs.len() + more as usize,
                    places.join(", "),
                    hex(went),
                    hex(&now),
                    match id {
                        Some(id) => format!("followed as range {id}"),
                        None => format!("not followed ({FOLLOW_MOST} are)"),
                    },
                );
            }
        }
    }
}

/// A host queue's name for the check's lines.
#[cfg(feature = "diagnostics")]
fn queue_words(queue: usize) -> &'static str {
    if queue == usize::MAX {
        "unknown"
    } else {
        crate::queues::name(queue)
    }
}

/// The diagnostics report's lines of the check ([`CHECKED`], [`READS`],
/// [`SETTLED`]), per frame.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    if !check_on() {
        return;
    }
    let [flips, bytes, pages, own] = CHECKED
        .each_ref()
        .map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
    tracing::debug!(
        "the fed graphics heap's check per frame: {flips:.2} flips checked, {bytes:.0} bytes of title memory differing \
         from what went up, in {pages:.1} pages of 4 KiB, {own:.0} of the bytes in the card's own ranges"
    );
    let r = READS
        .each_ref()
        .map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
    let mut by = std::mem::take(&mut *READS_BY.lock().unwrap_or_else(|e| e.into_inner()));
    by.sort_unstable_by_key(|&(_, (ranges, _))| std::cmp::Reverse(ranges));
    let (named, rest) = by.split_at(by.len().min(reads::READERS_SAID));
    let mut readers: Vec<String> = named
        .iter()
        .map(
            |&(((who, program), part, queue, held, late), (ranges, bytes))| {
                format!(
                    "a {who} of {} in {part}, {} queue{}{}: {ranges} ({bytes} bytes)",
                    program_words(program),
                    queue_words(queue),
                    if held { ", released parts" } else { "" },
                    if late {
                        ", submitted after a flip since their recording"
                    } else {
                        ""
                    },
                )
            },
        )
        .collect();
    if !rest.is_empty() {
        readers.push(format!(
            "{} other readers: {} ({} bytes)",
            rest.len(),
            rest.iter().map(|(_, (n, _))| n).sum::<u64>(),
            rest.iter().map(|(_, (_, b))| b).sum::<u64>()
        ));
    }
    tracing::debug!(
        "the fed graphics heap's reads at lists' submissions per frame: {:.1} ranges ({:.2} MB) of binds compared with \
         what went up, {:.2} differing ({:.1} bytes), {:.2} of them in the transient pool; not compared: {:.1} asks with \
         no size, {:.1} of what the card writes or of a whole copy, {:.1} wider than {} bytes, {:.2} ranges cut for the \
         card's own memory, {:.2} not readable; differing since the last line, by reader (ranges, not per frame): [{}]; \
         said in full since the start {} (at most {} apart ones of each part between two lines)",
        r[reads::RANGES],
        r[reads::BYTES] / 1e6,
        r[reads::DIFFER],
        r[reads::DIFFER_BYTES],
        r[reads::DIFFER_TRANSIENT],
        r[reads::NO_SIZE],
        r[reads::KIND],
        r[reads::WIDE],
        reads::WIDEST,
        r[reads::OWN],
        r[reads::UNREAD],
        readers.join(", "),
        READS_SAID.lock().unwrap_or_else(|e| e.into_inner()).0.len(),
        reads::SAID_MOST,
    );
    READS_SAID
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .1
        .clear();
    let settled = std::mem::take(&mut *SETTLED.lock().unwrap_or_else(|e| e.into_inner()));
    let settled: Vec<String> = settled
        .iter()
        .map(|&((part, late, held), n)| {
            format!(
                "{part}, lists submitted {}{}: before their flights landed {}/{}, after and before the next flip {}/{}, by \
                 flip {FOLLOW_FLIPS} {}/{}, not stated {}",
                if late { "after a flip since their recording" } else { "in the frame they were recorded in" },
                if held { ", released parts" } else { "" },
                n[0],
                n[1],
                n[2],
                n[3],
                n[4],
                n[5],
                n[6],
            )
        })
        .collect();
    tracing::debug!(
        "the fed graphics heap's differing ranges settled since the last line (ranges, not per frame), by the first \
         announcement after the submission that covered the first byte of their first run of differing bytes, the \
         same/other bytes as title memory held there at the submission: [{}]; {} differing ranges not followed",
        settled.join("; "),
        UNFOLLOWED.swap(0, Ordering::Relaxed),
    );
}

/// For the frame line, when the heap is fed: per frame, the copies queued
/// and their megabytes by [`Event`], the ranges refused and dropped, and
/// the microseconds announcements held the feed's lock. (What the copy
/// queue was sent, and the submissions put behind it: `crate::host`
/// `copy_line`.)
pub(crate) fn line(frames: f64) {
    let c: [u64; 2 * EVENTS + 5] = std::array::from_fn(|i| COUNTS[i].swap(0, Ordering::Relaxed));
    if !made() {
        return;
    }
    direct_line(frames);
    let n = |v: u64| v as f64 / frames;
    let mb = |v: u64| v as f64 / 1e6 / frames;
    let e = |event: Event| (n(c[2 * event as usize]), mb(c[2 * event as usize + 1]));
    let [w, f, r, k, t, m, p, i, l] = [
        Event::WriteBack,
        Event::Flip,
        Event::TransientRelease,
        Event::TransientKick,
        Event::TransientRetired,
        Event::Material,
        Event::RecordPool,
        Event::InstanceLists,
        Event::Layer,
    ]
    .map(e);
    tracing::debug!(
        "the fed graphics heap per frame: copies queued (MB) at cache write-backs {:.1} ({:.2}), the frame heaps' flip \
         {:.1} ({:.2}), transient releases {:.1} ({:.2}), transient kicks {:.1} ({:.2}), retired transient pages still held at an \
         enqueue {:.1} ({:.2}), the material constants {:.1} \
         ({:.2}), the record pool {:.1} ({:.2}), views' instance lists {:.1} ({:.2}), writes of ours {:.1} ({:.2}); ranges refused in the card's own \
         memory {:.2} ({:.3} MB), dropped before \
         the card buffer was made {:.2} ({:.3} MB); reads of \
         title memory that faulted {:.2}",
        w.0,
        w.1,
        f.0,
        f.1,
        r.0,
        r.1,
        k.0,
        k.1,
        t.0,
        t.1,
        m.0,
        m.1,
        p.0,
        p.1,
        i.0,
        i.1,
        l.0,
        l.1,
        n(c[REFUSED]),
        mb(c[REFUSED + 1]),
        n(c[DROPPED]),
        mb(c[DROPPED + 1]),
        n(c[FAULTED]),
    );
    lie_line(frames);
}

/// How the copies of the sends since the last line lie in the card buffer
/// ([`lie`]): sends, their copies; of the copies, sorted by where they go
/// in their send and each held against the furthest byte those before it
/// reach, those that begin before it, at it (and of these, those whose
/// upload piece also begins where that copy's ends), within [`LIE_NEAR`]
/// bytes behind it and those bytes, within [`LIE_CLOSE`] and those bytes,
/// and further.
static LIE: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];
/// The frames of which one is looked at, which then stands for them all.
const LIE_EVERY: u64 = 16;
const LIE_NEAR: u64 = 64;
const LIE_CLOSE: u64 = 4096;

/// Counts how the copies of one send lie in the card buffer ([`LIE`]), for
/// what fewer and larger copies could be: copies that touch are one copy
/// if their upload pieces touch as well; copies with a gap between are one
/// only by a copy that writes the gap too.
fn lie(queued: &[Queued]) {
    let mut order: Vec<&Queued> = queued.iter().collect();
    order.sort_unstable_by_key(|q| q.at);
    let mut counts = [0u64; 10];
    (counts[0], counts[1]) = (1, order.len() as u64);
    // The copy before that reaches furthest.
    let mut reach: Option<&Queued> = None;
    for q in order {
        if let Some(r) = reach {
            let end = r.at + r.len;
            match q.at.checked_sub(end) {
                None => counts[2] += 1,
                Some(0) => {
                    counts[3] += 1;
                    counts[4] += u64::from(*q.buffer == *r.buffer && q.offset == r.offset + r.len);
                }
                Some(gap) if gap <= LIE_NEAR => {
                    (counts[5], counts[6]) = (counts[5] + 1, counts[6] + gap)
                }
                Some(gap) if gap <= LIE_CLOSE => {
                    (counts[7], counts[8]) = (counts[7] + 1, counts[8] + gap)
                }
                Some(_) => counts[9] += 1,
            }
            if q.at + q.len <= end {
                continue;
            }
        }
        reach = Some(q);
    }
    for (sum, n) in LIE.iter().zip(counts) {
        sum.fetch_add(n * LIE_EVERY, Ordering::Relaxed);
    }
}

/// Behind [`line`], where sends were counted ([`lie`]).
fn lie_line(frames: f64) {
    let c = LIE
        .each_ref()
        .map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
    if c[0] == 0.0 {
        return;
    }
    tracing::info!(
        "the fed graphics heap's copies by where they lie (TEMPO_CARD_TIMES), per frame: {:.1} sends of {:.1} copies; sorted by where they go in their send, each against the furthest byte those before it reach: {:.1} begin          before it, {:.1} at it ({:.1} of them with their upload pieces touching too), {:.1} within {LIE_NEAR} bytes          behind it ({:.0} bytes between), {:.1} within {LIE_CLOSE} ({:.1} KB between), {:.1} further; the first of          each send and those further make {:.1} blocks",
        c[0],
        c[1],
        c[2],
        c[3],
        c[4],
        c[5],
        c[6],
        c[7],
        c[8] / 1e3,
        c[9],
        c[0] + c[9],
    );
}

/// Whether copies wait for a submission ([`send`]).
pub(crate) fn queued() -> bool {
    // The direct path: nothing is ever queued; a submission waits for the announcements writing now.
    if DIRECT.load(Ordering::Acquire) != 0 {
        return TURNS.writing_now();
    }
    QUEUED.load(Ordering::Acquire)
}

/// The feed's own thread ([`ahead`]), to wake; `Some(None)`: asked for and not there.
static AHEAD: OnceLock<Option<std::thread::Thread>> = OnceLock::new();

/// How many queued copies wake the feed's own thread before its millisecond is over ([`ahead`]).
const AHEAD_BATCH: usize = 256;

/// The feed's own thread, `tempo-feed-send`, does the processor work of the fed heap's sends as the copies are
/// queued, not the submitting thread inside the title's execute (about 1 us a copy there, 6,800 copies a frame in
/// a heavy scene). It is woken by the first copy queued, waits up to a millisecond for more or until
/// [`AHEAD_BATCH`] are there, and records their lists ([`prepare`]); a submission executes them and sends the tail
/// ([`send`]).
///
/// False where the thread could not be started or the process has fewer than four processors (the thread would take
/// time from the threads it is to relieve): a submission then sends everything itself.
pub(crate) fn ahead() -> bool {
    // (The direct path queues nothing: no thread, and none asked for before the card buffer is made
    // would have anything to send.)
    if DIRECT.load(Ordering::Acquire) != 0 {
        return false;
    }
    AHEAD
        .get_or_init(|| {
            let processors = std::thread::available_parallelism().map_or(1, |n| n.get());
            if processors < 4 {
                tracing::warn!(processors, "the fed graphics heap: no thread of its own for its sends with fewer than four processors");
                return None;
            }
            match std::thread::Builder::new().name("tempo-feed-send".into()).spawn(ahead_thread) {
                Ok(handle) => {
                    tracing::info!("the fed graphics heap: a thread of its own records its copies' lists ahead of the submissions, which execute them and send the tail");
                    Some(handle.thread().clone())
                }
                Err(e) => {
                    tracing::warn!(error = %e, "the fed graphics heap: its thread could not be started; the submissions send everything");
                    None
                }
            }
        })
        .is_some()
}

/// The feed's own thread ([`ahead`]).
fn ahead_thread() {
    let Some(host) = crate::host::host() else {
        return;
    };
    loop {
        // Nothing queued: asleep until an announcement queues the first copy ([`queued_now`]; a wake
        // that came before the sleep ends it at once).
        while !QUEUED.load(Ordering::Acquire) {
            std::thread::park();
        }
        // Up to a millisecond for more, or until a batch is there.
        let since = std::time::Instant::now();
        while QUEUED_LEN.load(Ordering::Relaxed) < AHEAD_BATCH {
            match std::time::Duration::from_millis(1).checked_sub(since.elapsed()) {
                Some(left) if !left.is_zero() => std::thread::park_timeout(left),
                _ => break,
            }
        }
        if !prepare(host) && QUEUED.load(Ordering::Acquire) {
            // Copies are queued and the first is still being taken: aside for a moment, not asleep
            // (the copy takes microseconds to a millisecond).
            let since = std::time::Instant::now();
            while since.elapsed().as_micros() < 50 {
                std::thread::yield_now();
            }
        }
    }
}

/// A submission is inside [`send`] and takes what is queued itself: set by it under the
/// feed's lock, read by the feed's own thread under that lock ([`prepare`]), cleared once the
/// submission has every prepared batch.
static SUBMITTING: AtomicBool = AtomicBool::new(false);

/// The feed's own thread has taken copies from the queue and not yet put their batch among the
/// prepared: set under the feed's lock ([`prepare`]), so a submission that had the lock afterwards
/// knows whether a batch ahead of its tail is still coming.
static PREPARING: AtomicBool = AtomicBool::new(false);

/// Copies taken from the queue with their lists recorded and closed ([`prepare`]).
struct Batch {
    queued: Vec<Queued>,
    lists: crate::host::FeedLists,
}

/// The batches prepared and not yet executed, in the order their copies were queued: put by the
/// feed's own thread ([`prepare`], the only one that puts), taken whole by a submission
/// ([`send`]). The lock protects that list alone; it is taken with the feed's lock held
/// (by a submission) and with no lock held (by the feed's thread), never the other way round.
static PREPARED: Mutex<Vec<Batch>> = Mutex::new(Vec::new());

/// Since the last line ([`prepared_line`]): batches prepared, their copies, their lists; sends that
/// executed prepared lists; copies of the tails; sends that waited for a batch still being
/// prepared, and the ns they waited.
static PREP: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];

/// The feed's own thread ([`ahead`]) does the processor work of the sends as the copies are queued, and
/// sends nothing: it takes copies from the head of the queue (those whose bytes are finished,
/// [`TAKER_FROM`]; two batches at most, which bounds how long a submission can wait for the batch in
/// hand), works out their runs, records and closes their lists (`Host::feed_copy_prepare`) and puts the
/// batch among the prepared. The submitting thread executes the prepared lists where it sends
/// ([`send`]). False if nothing was taken.
fn prepare(host: &crate::host::Host) -> bool {
    let part = crate::parwaits::part_begin();
    let (queued, buffer) = {
        let mut feed = feed();
        // A submission inside its send takes the queue itself (and whatever is queued behind what
        // it took is for the next send, to be prepared once it has let go).
        if SUBMITTING.load(Ordering::SeqCst) {
            return false;
        }
        let Some(buffer) = feed.heap.as_ref().map(|heap| heap.shadow.buffer.clone()) else {
            return false;
        };
        let mut ready = feed.queued.len().min(2 * AHEAD_BATCH);
        if TAKING.load(Ordering::Acquire) != 0 {
            let first = TAKER_FROM
                .iter()
                .map(|from| from.load(Ordering::Acquire))
                .min()
                .unwrap_or(u64::MAX);
            ready = ready.min(first.saturating_sub(feed.taken_out) as usize);
        }
        if ready == 0 {
            return false;
        }
        let queued: Vec<Queued> = if ready == feed.queued.len() {
            std::mem::take(&mut feed.queued)
        } else {
            feed.queued.drain(..ready).collect()
        };
        feed.taken_out += queued.len() as u64;
        QUEUED.store(!feed.queued.is_empty(), Ordering::Release);
        QUEUED_LEN.store(feed.queued.len(), Ordering::Relaxed);
        PREPARING.store(true, Ordering::SeqCst);
        (queued, buffer)
    };
    crate::parwaits::part(crate::parwaits::P_FEED_TAKE, part, queued.len() as u64);
    crate::parwaits::part_bytes(
        crate::parwaits::P_FEED_TAKE,
        queued.iter().map(|q| q.len).sum(),
    );
    let lists = record(host, &buffer, &queued);
    PREP[0].fetch_add(1, Ordering::Relaxed);
    PREP[1].fetch_add(lists.copies, Ordering::Relaxed);
    PREP[2].fetch_add(lists.lists(), Ordering::Relaxed);
    PREPARED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(Batch { queued, lists });
    PREPARING.store(false, Ordering::SeqCst);
    true
}

/// The lists of `queued`'s copies into the card buffer `to`, recorded and closed.
fn record(
    host: &crate::host::Host,
    to: &ID3D12Resource,
    queued: &[Queued],
) -> crate::host::FeedLists {
    if crate::cardzones::times() && crate::frame::current().is_multiple_of(LIE_EVERY) {
        let part = crate::parwaits::part_begin();
        lie(queued);
        crate::parwaits::part(crate::parwaits::P_FEED_LIE, part, 1);
    }
    let copies: Vec<crate::host::FeedCopy<'_>> = queued
        .iter()
        .map(|q| crate::host::FeedCopy {
            from: &q.buffer,
            offset: q.offset,
            at: q.at,
            len: q.len,
        })
        .collect();
    host.feed_copy_prepare(to, &copies)
}

/// Stands until `busy` no longer holds, which is a matter of microseconds: a moment of looking, then
/// aside for whoever needs the processor.
fn stand_while(busy: impl Fn() -> bool) {
    let mut turns = 0u32;
    while busy() {
        turns += 1;
        if turns < 256 {
            std::hint::spin_loop()
        } else {
            std::thread::yield_now()
        }
    }
}

/// Under the feed's lock: the announcements still taking their bytes ([`TAKING`]) finish. They hold no
/// lock and need none to finish; none can begin while the caller holds the feed's lock.
fn all_taken() {
    tempo_tracy::locks::called(tempo_tracy::locks::FEED_TAKING);
    if TAKING.load(Ordering::Acquire) != 0 {
        let since = std::time::Instant::now();
        stand_while(|| TAKING.load(Ordering::Acquire) != 0);
        tempo_tracy::locks::stood(tempo_tracy::locks::FEED_TAKING, since);
    }
}

/// Ahead of host submission `number`'s lists (under the submission lock, one at a time): every copy
/// queued so far goes to the copy queue, in the order queued, the staging pieces taken by `number`. The
/// submission's queue goes behind them where its lists are sent (`Host::behind_copies`).
///
/// The lists the feed's own thread prepared go in one call, and behind them the tail, the copies queued
/// since its last batch (all of them, without that thread). The order: under the feed's lock this thread
/// marks itself ([`SUBMITTING`]) and takes the queue, so the feed's thread takes nothing more; a batch it
/// took before that ([`PREPARING`]) is waited for (at most one, of at most its cap of copies); then
/// everything prepared is ahead of the tail in the queue's order, and what is queued from here on waits
/// for the next send.
pub(crate) fn send(host: &crate::host::Host, number: u64) {
    // The direct path: the bytes are in the card buffer already; the announcements still writing finish.
    if DIRECT.load(Ordering::Acquire) != 0 {
        TURNS.settle();
        return;
    }
    let _ = ahead();
    let part = crate::parwaits::part_begin();
    let (mut batches, tail, buffer) = {
        let mut feed = feed();
        SUBMITTING.store(true, Ordering::SeqCst);
        all_taken();
        QUEUED.store(false, Ordering::Release);
        QUEUED_LEN.store(0, Ordering::Relaxed);
        let tail = std::mem::take(&mut feed.queued);
        feed.taken_out += tail.len() as u64;
        let batches = std::mem::take(&mut *PREPARED.lock().unwrap_or_else(|e| e.into_inner()));
        for q in batches.iter().flat_map(|batch| &batch.queued).chain(&tail) {
            feed.staging.taken(q.arena, number);
        }
        (
            batches,
            tail,
            feed.heap.as_ref().map(|heap| heap.shadow.buffer.clone()),
        )
    };
    crate::parwaits::part(crate::parwaits::P_FEED_TAKE, part, tail.len() as u64);
    crate::parwaits::part_bytes(
        crate::parwaits::P_FEED_TAKE,
        tail.iter().map(|q| q.len).sum(),
    );
    // A batch the feed's thread had in hand when this thread took the lock: ahead of the tail.
    if PREPARING.load(Ordering::SeqCst) {
        let since = std::time::Instant::now();
        stand_while(|| PREPARING.load(Ordering::SeqCst));
        PREP[5].fetch_add(1, Ordering::Relaxed);
        PREP[6].fetch_add(
            u64::try_from(since.elapsed().as_nanos()).unwrap_or(u64::MAX),
            Ordering::Relaxed,
        );
    }
    let late = std::mem::take(&mut *PREPARED.lock().unwrap_or_else(|e| e.into_inner()));
    SUBMITTING.store(false, Ordering::SeqCst);
    if !late.is_empty() {
        let mut feed = feed();
        for q in late.iter().flat_map(|batch| &batch.queued) {
            feed.staging.taken(q.arena, number);
        }
        drop(feed);
        batches.extend(late);
    }
    PREP[3].fetch_add(u64::from(!batches.is_empty()), Ordering::Relaxed);
    PREP[4].fetch_add(tail.len() as u64, Ordering::Relaxed);
    // (No card buffer: nothing is queued without one.)
    if !tail.is_empty()
        && let Some(buffer) = buffer
    {
        let lists = record(host, &buffer, &tail);
        batches.push(Batch {
            queued: tail,
            lists,
        });
    }
    if batches.is_empty() {
        return;
    }
    let (lists, queued): (Vec<crate::host::FeedLists>, Vec<Vec<Queued>>) = batches
        .into_iter()
        .map(|batch| (batch.lists, batch.queued))
        .unzip();
    host.feed_copy_execute(number, lists);
    // A buffer of its own is kept until this submission has finished (its queue ran behind the copy);
    // an arena's piece by its arena.
    let part = crate::parwaits::part_begin();
    let all: Vec<Queued> = queued.into_iter().flatten().collect();
    let n = all.len() as u64;
    retire_copies(all);
    crate::parwaits::part(crate::parwaits::P_FEED_RETIRE, part, n);
}

/// The line of [`prepare`] and [`send`] (TEMPO_PAR_WAITS=1), a frame.
fn prepared_line(frames: f64) {
    let c = PREP
        .each_ref()
        .map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
    if c[0] == 0.0 && c[4] == 0.0 {
        return;
    }
    tracing::info!(
        "the fed heap's sends, a frame: the feed's thread prepared {:.1} batches of {:.1} copies in {:.1} lists; {:.1} sends executed prepared lists; the sends' tails held {:.1} copies; {:.2} sends waited for a batch in the feed thread's hand, {:.3} ms",
        c[0],
        c[1],
        c[2],
        c[3],
        c[4],
        c[5],
        c[6] / 1e6
    );
}

// ---------------------------------------------------------------- the direct path
//
// larp-more-better (`crates/larp-gpu/src/heapfeed.rs`: `written_rebar_fast`, `direct_write_rebar`, `InFlightGuard`,
// `enter_epoch`, `wait_in_flight`, `with_cards_own_here`, `for_each_outside`, `LocalCounts`), a fork of
// larp-frontier. Not taken from it: the ring that joins writes under 256 bytes, and the copies shared among threads.
//
// Where the host has card memory the CPU maps (a large BAR; `Host::uav_buffer_in_mapped_heap`), the card buffer is
// made there and stays mapped (`Shadow::fed_mapped`), and an announcement writes the title's bytes where the card
// reads them, on its own thread, with no feed lock, no upload memory, no copy queued and nothing for the feed's
// thread or a submission to send. The card sees the bytes as the console's does: when they are written, whatever
// lists are running. Through the copy queue it was the same in effect, since nothing orders that queue against
// lists sent earlier ([`ahead`]).
//
// What must hold is that a submission's lists run behind every announcement that began before it. An announcement
// counts itself writing ([`Writing`]) from before its first byte until its last is out of the processor's
// write-combining buffers; a submission ([`Turns::settle`]) waits until none that was writing when it came still
// is. Announcements that begin while it waits are not waited for (they came after it): the counts are kept for two
// turns, a settle moves the announcements to the other turn and waits for its own to empty.
//
// The card's own ranges are read from a list kept by each thread, taken again when the hooks tell a new set
// ([`cards_here`]). Two threads announcing the same bytes at once write them in no order, where the lock gave the
// later announcement the later bytes; the title announces a range from the thread that wrote it.
//
// Off with `TEMPO_FEED_DIRECT=0`, and with what needs the copies queued: the check (`TEMPO_HEAP_CHECK`, diagnostics
// builds) and `TEMPO_FEED_HEAP=system`. `TEMPO_INPLACE` acts on the queued copies alone.

/// Where the CPU maps the card buffer's first byte (title address [`RANGE`]`[0]`), once the card buffer is made in
/// card memory the CPU maps; 0 before, and for a card buffer no CPU maps. Set once, under the feed's lock.
static DIRECT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Whether the card buffer is to be made in card memory the CPU maps, where the host has it
/// (`Shadow::fed_copy`): unless `TEMPO_FEED_DIRECT=0`, the check or `TEMPO_FEED_HEAP=system` asks for the copies.
pub(crate) fn direct_asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        #[cfg(feature = "diagnostics")]
        if check_on() {
            return false;
        }
        tempo_switch::flag!("TEMPO_FEED_DIRECT", on)
            && !std::env::var("TEMPO_FEED_HEAP").is_ok_and(|v| v.trim() == "system")
    })
}

/// The card's own ranges as the hooks last told them ([`cards_own`]), for the announcements that take no feed lock
/// ([`cards_here`]).
static CARDS: std::sync::RwLock<Vec<(usize, usize)>> = std::sync::RwLock::new(Vec::new());

/// How many times the hooks told the card's own ranges ([`cards_own`]): a thread's list is of the count it was
/// taken at ([`cards_here`]).
static CARDS_NOW: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// This thread's copy of the card's own ranges ([`CARDS`]), and the [`CARDS_NOW`] it is of.
    static CARDS_HERE: std::cell::RefCell<(u64, Vec<(usize, usize)>)> =
        const { std::cell::RefCell::new((0, Vec::new())) };
}

/// Calls `f` with the card's own ranges as the hooks last told them, from this thread's copy: no lock but
/// at the first announcement after they were told anew (once a flip).
fn cards_here<R>(f: impl FnOnce(&[(usize, usize)]) -> R) -> R {
    let now = CARDS_NOW.load(Ordering::Acquire);
    CARDS_HERE.with(|here| {
        let mut here = here.borrow_mut();
        if here.0 != now {
            let cards = CARDS.read().unwrap_or_else(|e| e.into_inner());
            here.1.clone_from(&cards);
            here.0 = now;
        }
        f(&here.1)
    })
}

/// Calls `f(a, b)` for each part of `[from, to)` outside `skip` (sorted and apart), in order, with no list made.
fn each_outside(from: usize, to: usize, skip: &[(usize, usize)], mut f: impl FnMut(usize, usize)) {
    let mut at = from;
    for &(a, b) in skip {
        if b <= from {
            continue;
        }
        if a >= to {
            break;
        }
        if a > at {
            f(at, a);
        }
        at = at.max(b);
        if at >= to {
            return;
        }
    }
    if at < to {
        f(at, to);
    }
}

/// The counts of the announcements writing now ([`Writing`]) are kept apart for this many groups of threads, a
/// line of memory each, so that the title's threads announcing at once do not write one line.
const WRITERS: usize = 16;

/// The announcements of one group of threads writing now, by the turn they began in.
#[repr(align(128))]
struct Writers([std::sync::atomic::AtomicUsize; 2]);

/// The announcements writing the card buffer now, by the turn they began in, and the settles that wait for
/// them. The direct path has one ([`TURNS`]); a test makes its own.
///
/// In this order in memory: the groups' counts first, a line each, so what a settle writes after them is on
/// lines no announcement's count is on.
#[repr(C)]
struct Turns {
    writers: [Writers; WRITERS],
    /// The turn announcements begin in (its low bit): moved to the other one by each settle.
    turn: std::sync::atomic::AtomicUsize,
    /// One settle at a time: the turn it left is empty before the next one moves the announcements back to it.
    settling: Mutex<()>,
    /// Settles asleep until the announcements of their turn have written, and what wakes them.
    asleep: std::sync::atomic::AtomicUsize,
    written: (Mutex<()>, std::sync::Condvar),
    /// Since the last line ([`direct_line`]): settles that found announcements writing, those of them that
    /// slept, and the nanoseconds they waited.
    counts: [AtomicU64; 3],
}

const D_WAITED: usize = 0;
const D_SLEPT: usize = 1;
const D_WAITED_NS: usize = 2;

/// The direct path's turns.
static TURNS: Turns = Turns::new();

/// This thread's group among a [`Turns`]' writers.
fn writers_here() -> usize {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    thread_local! {
        static GROUP: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
    }
    GROUP
        .try_with(|group| {
            if group.get() == usize::MAX {
                group.set(NEXT.fetch_add(1, Ordering::Relaxed) % WRITERS);
            }
            group.get()
        })
        .unwrap_or(0)
}

/// An announcement writing the card buffer: counted in its turn from before its first byte until its bytes are
/// out of the processor's write-combining buffers.
struct Writing<'a> {
    turns: &'a Turns,
    group: usize,
    turn: usize,
}

impl Turns {
    const fn new() -> Turns {
        Turns {
            writers: [const { Writers([const { std::sync::atomic::AtomicUsize::new(0) }; 2]) };
                WRITERS],
            turn: std::sync::atomic::AtomicUsize::new(0),
            settling: Mutex::new(()),
            asleep: std::sync::atomic::AtomicUsize::new(0),
            written: (Mutex::new(()), std::sync::Condvar::new()),
            counts: [const { AtomicU64::new(0) }; 3],
        }
    }

    /// An announcement begins writing. Counted in the turn that is still the turn once it is counted: a settle
    /// that moved the turn before sees the count, one that moves it after has this announcement in the turn it
    /// waits for.
    fn begin(&self) -> Writing<'_> {
        let group = writers_here();
        loop {
            let turn = self.turn.load(Ordering::Acquire) & 1;
            self.writers[group].0[turn].fetch_add(1, Ordering::SeqCst);
            if self.turn.load(Ordering::SeqCst) & 1 == turn {
                return Writing {
                    turns: self,
                    group,
                    turn,
                };
            }
            // A settle moved the turn meanwhile: counted out of the one it left (once: no `Writing` was made
            // of it), and in again.
            self.left(group, turn);
        }
    }

    /// One announcement of `group` counted out of `turn`; the settles asleep are woken by the last one.
    fn left(&self, group: usize, turn: usize) {
        let before = self.writers[group].0[turn].fetch_sub(1, Ordering::SeqCst);
        if before == 1 && self.asleep.load(Ordering::SeqCst) != 0 {
            let _held = self.written.0.lock().unwrap_or_else(|e| e.into_inner());
            self.written.1.notify_all();
        }
    }

    /// Whether an announcement of turn `turn` is writing.
    fn writing_in(&self, turn: usize) -> bool {
        self.writers
            .iter()
            .any(|w| w.0[turn].load(Ordering::SeqCst) != 0)
    }

    /// Whether any announcement is writing the card buffer ([`queued`]).
    fn writing_now(&self) -> bool {
        self.writers
            .iter()
            .any(|w| w.0[0].load(Ordering::Acquire) != 0 || w.0[1].load(Ordering::Acquire) != 0)
    }

    /// Ahead of a host submission's lists, on the direct path ([`send`]): every announcement that was writing
    /// when this was called has written. Those that begin meanwhile go to the other turn and are not waited
    /// for. A short spin, then asleep until the last one counts out (never a yield: the title's threads
    /// announce at any priority, and a yield gives the processor to none below the caller's).
    fn settle(&self) {
        let _one = self.settling.lock().unwrap_or_else(|e| e.into_inner());
        let turn = self.turn.fetch_xor(1, Ordering::SeqCst) & 1;
        if !self.writing_in(turn) {
            return;
        }
        let since = std::time::Instant::now();
        for _ in 0..64 {
            std::hint::spin_loop();
            if !self.writing_in(turn) {
                self.counts[D_WAITED].fetch_add(1, Ordering::Relaxed);
                self.counts[D_WAITED_NS]
                    .fetch_add(since.elapsed().as_nanos() as u64, Ordering::Relaxed);
                return;
            }
        }
        self.asleep.fetch_add(1, Ordering::SeqCst);
        let mut held = self.written.0.lock().unwrap_or_else(|e| e.into_inner());
        while self.writing_in(turn) {
            held = self.written.1.wait(held).unwrap_or_else(|e| e.into_inner());
        }
        drop(held);
        self.asleep.fetch_sub(1, Ordering::SeqCst);
        self.counts[D_WAITED].fetch_add(1, Ordering::Relaxed);
        self.counts[D_SLEPT].fetch_add(1, Ordering::Relaxed);
        self.counts[D_WAITED_NS].fetch_add(since.elapsed().as_nanos() as u64, Ordering::Relaxed);
    }
}

impl Drop for Writing<'_> {
    fn drop(&mut self) {
        // The bytes are out of this processor's write-combining buffers before the announcement counts out: a
        // settle that finds no announcement writing finds their bytes in the card's memory.
        written_out();
        self.turns.left(self.group, self.turn);
    }
}

/// What this thread wrote to card memory the CPU maps has left the processor's write-combining buffers.
fn written_out() {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: an instruction every x86-64 processor has.
    unsafe {
        std::arch::x86_64::_mm_sfence()
    };
}

thread_local! {
    /// This thread's counts of the direct path's announcements not yet added to [`COUNTS`], and how many
    /// announcements they are of: added every 256, so that the title's threads do not all write the counts'
    /// line at every announcement. (A thread that ends leaves at most 255 announcements uncounted.)
    static COUNTS_HERE: std::cell::RefCell<([u64; 2 * EVENTS + 5], u32)> =
        const { std::cell::RefCell::new(([0; 2 * EVENTS + 5], 0)) };
}

/// [`count`] for the direct path: kept by the thread and added in bulk ([`COUNTS_HERE`]).
fn count_here(adds: &[(usize, u64)]) {
    let _ = COUNTS_HERE.try_with(|here| {
        let mut here = here.borrow_mut();
        for &(at, n) in adds {
            here.0[at] += n;
        }
        here.1 += 1;
        if here.1 >= 256 {
            here.1 = 0;
            for (total, mine) in COUNTS.iter().zip(here.0.iter_mut()) {
                if *mine != 0 {
                    total.fetch_add(std::mem::take(mine), Ordering::Relaxed);
                }
            }
        }
    });
}

/// [`written`] on the direct path: title bytes `[from, to)`, inside the heap (which begins at `start`, mapped at
/// `mapped`), are written to the card buffer where it lies, but for the card's own ranges (counted refused).
fn written_direct(from: usize, to: usize, start: usize, mapped: usize, event: Event) {
    let mut kept = 0usize;
    let mut pieces = 0u64;
    cards_here(|own| {
        let writing = TURNS.begin();
        each_outside(from, to, own, |a, b| {
            // The card buffer's bytes of `[a, b)`: inside the mapping, which is of the whole heap.
            take(a, (mapped + (a - start)) as *mut u8, b - a);
            kept += b - a;
            pieces += 1;
        });
        drop(writing);
    });
    let passed = to - from;
    let event = 2 * event as usize;
    if kept < passed {
        count_here(&[
            (event, pieces),
            (event + 1, kept as u64),
            (REFUSED, 1),
            (REFUSED + 1, (passed - kept) as u64),
        ]);
    } else {
        count_here(&[(event, pieces), (event + 1, kept as u64)]);
    }
}

/// The direct path's line (with the feed's, [`line`]): how often a submission waited for announcements writing.
fn direct_line(frames: f64) {
    if DIRECT.load(Ordering::Relaxed) == 0 {
        return;
    }
    let c: [u64; 3] = std::array::from_fn(|i| TURNS.counts[i].swap(0, Ordering::Relaxed));
    tracing::debug!(
        "the fed graphics heap, written where the card reads it, a frame: {:.2} submissions waited for announcements \
         still writing ({:.2} of them asleep), {:.4} ms",
        c[D_WAITED] as f64 / frames,
        c[D_SLEPT] as f64 / frames,
        c[D_WAITED_NS] as f64 / 1e6 / frames,
    );
}

#[cfg(test)]
mod direct_tests {
    use super::*;

    #[test]
    fn the_parts_outside_the_card_s_own_ranges_are_walked_in_order() {
        let walk = |from, to, skip: &[(usize, usize)]| {
            let mut parts = Vec::new();
            each_outside(from, to, skip, |a, b| parts.push((a, b)));
            parts
        };
        let own = [(10, 20), (30, 40)];
        assert_eq!(walk(0, 50, &own), [(0, 10), (20, 30), (40, 50)]);
        assert_eq!(walk(12, 18, &own), []);
        assert_eq!(walk(15, 35, &own), [(20, 30)]);
        assert_eq!(walk(20, 30, &own), [(20, 30)]);
        assert_eq!(walk(0, 5, &own), [(0, 5)]);
        assert_eq!(walk(45, 60, &own), [(45, 60)]);
        assert_eq!(walk(0, 50, &[]), [(0, 50)]);
        // As the list made under the lock gives them.
        for (from, to) in [(0, 50), (12, 18), (15, 35), (5, 45), (39, 41)] {
            assert_eq!(walk(from, to, &own), outside(from, to, &own));
        }
    }

    #[test]
    fn announcements_racing_settles_leave_no_count_behind() {
        // Announcements begin and end while settles move the turn under them: every one counts out of the turn
        // it counted into, whichever turn it met first, so when all have ended none is writing and a settle
        // does not wait.
        let turns = Turns::new();
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    while !stop.load(Ordering::Relaxed) {
                        drop(turns.begin());
                    }
                });
            }
            for _ in 0..20_000 {
                turns.settle();
            }
            stop.store(true, Ordering::Relaxed);
        });
        assert!(!turns.writing_now(), "a count was left behind");
        turns.settle();
    }

    #[test]
    fn a_settle_waits_for_the_announcements_writing_and_not_for_later_ones() {
        let turns = Turns::new();
        let first = turns.begin();
        let settled = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let settler = scope.spawn(|| {
                turns.settle();
                settled.store(true, Ordering::Release);
            });
            // The settle has moved the turn once an announcement begins in the other one.
            while turns.turn.load(Ordering::Acquire) & 1 == first.turn {
                std::thread::yield_now();
            }
            let later = turns.begin();
            assert_ne!(later.turn, first.turn);
            std::thread::sleep(std::time::Duration::from_millis(20));
            assert!(
                !settled.load(Ordering::Acquire),
                "the settle did not wait for the announcement writing"
            );
            drop(first);
            settler.join().unwrap();
            assert!(settled.load(Ordering::Acquire));
            assert!(
                turns.writing_now(),
                "the later announcement is still writing"
            );
            assert_eq!(
                [D_WAITED, D_SLEPT].map(|i| turns.counts[i].load(Ordering::Relaxed)),
                [1, 1],
                "one settle waited, asleep"
            );
            drop(later);
            assert!(!turns.writing_now());
        });
    }
}
