//! bandaid: the once-a-frame pass over the view heap's buffer views made ahead of the frame,
//! by a thread of ours, into a host list of its own (`TEMPO_HEAP_AHEAD`, on by default, `off` turns it off;
//! needs submissions sent ahead, `crate::host::late`).
//!
//! Why: the pass (`crate::draw::State::heap_pass`: 750 slots looked at, 6,700 spans of memory
//! asked to be brought up to date, 8 to 11 ms then and about 1 ms today) ran inside the first list of a frame that drew
//! with a shader picking buffers by index: on a recording thread of the title's (in one trace:
//! begun 7.1 ms after the present, 10.7 ms long) or, with `crate::defer`, on a translating
//! thread (begun at 7.9 ms, 8.4 ms long), and the title's second
//! ExecuteCommandLists, the first with real work, waited for that list (called 20.9 ms after
//! the present with deferral off; with it, called at 12.5 and stood 3.7 ms more). And what the
//! pass asks hangs on the list it ran in, to be done when that list is submitted: with
//! deferral that is the list translated first, which need not be the one submitted first, so
//! a list submitted before it could draw from buffers not yet brought up to date.
//!
//! The arrangement is the sibling forks' "list ahead of the frame" (`jaxe-gpu`'s
//! `queue.rs`, `ahead_of_frame`), in tempo's form; nothing of their code is taken. At the
//! title's present the pass for the next frame begins on the thread here, with a host list
//! that holds nothing but the pass's asks. The first submission of the title's that holds a
//! list which asked for the heap's table of strides (`crate::draw::State::heap_buffers`) sends
//! that list first, in the title's order (through `crate::behind`'s line when that is on), so
//! the asks are done before any list that reads the buffers runs, whichever list was
//! translated first. If the pass is not finished then, the submitting thread stands for it
//! (counted); a frame that asks nothing drops the list unsent at the next present.
//!
//! The pass looks at the slots the title wrote up to the present before the frame. A buffer view
//! is not made until something looks at its slot, so one written after that (a character's new bone
//! or vertex buffer) was read by index with the slot's old view, or none, for a frame: 265 views a
//! frame in a street scene standing still, and what LarperZ3n traced characters in their bind pose
//! for a single frame to. So at every submission that holds a list which asked, the slots written
//! since the last look, and only those, are made and their memory asked, in a second list of ours
//! sent after the pass's and before the title's ([`late_views`]). The thread here makes them as soon as
//! the title submits ([`submitted`]): `crate::behind`'s line comes to a submission a millisecond or two after
//! that, and finds only their asks left; views written after the title's call are of lists to come. A pass still being made at a
//! present is made again when it ends, for the frame that begins (its look was a frame old), and its
//! first list is dropped. The memory itself is read when our lists are submitted.
//!
//! The finding, the catch-up and the pass made again are LarperZ3n's
//! (github.com/r3vansith/LarperZ3n, `crates/larp-gpu/src/viewpass.rs` and `State::heap_catch_up`,
//! its eecfb515f by r3vansith; GPL-3.0), itself after bandaid's module here. There a list as it is
//! recorded catches up into itself; here only submissions do, so that what a list submitted first
//! reads never hangs on one submitted after it.
//!
//! A heap first seen, or a frame the thread here did not begin a pass for, takes the pass
//! inside the list as before.
//!
//! Locks: [`STATE`] guards what the pass's thread and the title's threads tell each other. It
//! is not held while the pass runs or while a list is sent; the pass itself takes the locks
//! it took before (`crate::draw`'s kept picks), which serialize it against a pass made inside
//! a list.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use crate::list::Detached;
use crate::object::This;

/// The key under which a host list notes that it asked for the heap's strides
/// (`crate::host::HostList::first_use`): no title resource is there.
pub(crate) const ASKED: usize = usize::MAX - 0x5e;

struct State {
    /// `TEMPO_HEAP_AHEAD=order`: the frame (`crate::frame::current`) the last pass was begun for.
    frame: u64,
    /// The title's view heap the passes are made for (held with a reference), 0: none yet.
    heap: usize,
    /// A pass is asked for and not begun.
    asked: bool,
    /// A pass is being made.
    running: bool,
    /// The frame under way has a pass of the thread here: asked, being made, ready or sent.
    covered: bool,
    /// The pass made and not sent: its host list.
    ready: Option<Detached>,
    /// A present came while a pass was being made: another is made once it ends.
    again: bool,
    /// The title's submissions numbered so far ([`submitted`]).
    submissions: u64,
    /// The views written before the submission of this number were made.
    looked: u64,
    /// The title submitted, and views wait: they are to be made by the thread here.
    early_asked: bool,
    /// They are being made.
    early_running: bool,
    /// What those made since the last pass read, for the next list of ours to ask.
    early: Vec<crate::draw::HeapAsk>,
}

// SAFETY: D3D12 objects are free-threaded; the host list in `ready` is touched by the thread
// that takes it out, alone.
unsafe impl Send for State {}

static STATE: Mutex<State> = Mutex::new(State {
    frame: u64::MAX,
    heap: 0,
    asked: false,
    running: false,
    covered: false,
    ready: None,
    again: false,
    submissions: 0,
    looked: 0,
    early_asked: false,
    early_running: false,
    early: Vec::new(),
});
/// A pass or views are asked for.
static WORK: Condvar = Condvar::new();
/// A pass or views were made.
static MADE: Condvar = Condvar::new();

/// Since the last report: passes made, their microseconds, lists sent, lists dropped unsent,
/// times a submitting thread stood for a pass and their microseconds (and the longest), asks
/// served by a pass of ours, asks that took the pass inside their list; passes made again for a
/// present that came during them; lists sent with views written since the last look, those views the
/// submitting threads made, their microseconds (and the longest); the views made by the thread here, and
/// their microseconds.
static STATS: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
const PASSES: usize = 0;
const PASS_US: usize = 1;
const SENT: usize = 2;
const DROPPED: usize = 3;
const STOOD: usize = 4;
const STOOD_US: usize = 5;
const STOOD_MOST: usize = 6;
const SERVED: usize = 7;
const INSIDE: usize = 8;
const AGAIN: usize = 9;
const LATE: usize = 10;
const LATE_VIEWS: usize = 11;
const LATE_US: usize = 12;
const LATE_MOST: usize = 13;
const EARLY_VIEWS: usize = 14;
const EARLY_US: usize = 15;

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the pass is made ahead of the frame (`TEMPO_HEAP_AHEAD`, on by default).
#[inline]
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| tempo_switch::flag!("TEMPO_HEAP_AHEAD", on) && started())
}

/// `TEMPO_HEAP_AHEAD=order`: the order alone is put right, with no thread of ours. The pass stays where it is made
/// (inside the first list of the frame that asks, on that list's thread), but what it asks to be brought up to date
/// hangs on a list of its own, which the first submission holding a list that asked sends first ([`before`]; the
/// submitting thread stands while the pass is still being made). After darner's `heap_order.rs`
/// (`DARNER_THIN_HEAP_ORDER`: there the refreshes are queued and claimed as steps in front of a submission's first
/// list; here they ride a host list of their own, which tempo's submissions already order). Nothing of its code is
/// taken.
#[inline]
pub(crate) fn order() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("TEMPO_HEAP_AHEAD").is_ok_and(|v| v.trim() == "order");
        if on && !crate::host::late() {
            tracing::warn!("TEMPO_HEAP_AHEAD=order needs submissions sent ahead: the pass's asks stay on the list that makes it");
            return false;
        }
        if on {
            tracing::info!(
                "the pass over the heap's buffer views hangs what it asks on a list of its own, sent before the first list \
                 that asked (TEMPO_HEAP_AHEAD=order)"
            );
        }
        on
    })
}

/// `TEMPO_HEAP_AHEAD=order`, in a list that asked for the strides of `heap` in frame `frame`: makes the frame's pass
/// here if no list has begun it, into a list of its own. False: not this mode (the caller makes the pass as before).
pub(crate) fn made_in_order(
    heap: &crate::descriptor::Heap,
    host: &crate::descriptor::host::HostHeap,
    frame: u64,
) -> bool {
    if !order() {
        return false;
    }
    let unsent = {
        let mut st = state();
        if st.frame == frame {
            STATS[SERVED].fetch_add(1, Relaxed);
            return true;
        }
        st.frame = frame;
        st.running = true;
        st.ready.take()
    };
    if let Some(list) = unsent {
        // (The frame before had no submission with a list that asked.)
        STATS[DROPPED].fetch_add(1, Relaxed);
        crate::list::recycle(vec![list], &[]);
    }
    let began = Instant::now();
    let made = crate::list::spare_list(0).map(|list| {
        list.reset();
        if let Some(buffer) = host.strides_buffer() {
            list.keep(buffer);
        }
        crate::draw::State::heap_pass(heap, host, &list, frame);
        list.close();
        Detached::own(list)
    });
    STATS[PASSES].fetch_add(1, Relaxed);
    STATS[PASS_US].fetch_add(began.elapsed().as_micros() as u64, Relaxed);
    STATS[INSIDE].fetch_add(1, Relaxed);
    {
        let mut st = state();
        st.running = false;
        st.ready = made;
    }
    MADE.notify_all();
    true
}

fn started() -> bool {
    if !crate::host::late() {
        tracing::warn!(
            "TEMPO_HEAP_AHEAD=1 needs submissions sent ahead: the pass over the heap's buffer views stays inside a list"
        );
        return false;
    }
    let worker = || {
        crate::host::frame_thread();
        let ended = std::panic::catch_unwind(serve);
        if ended.is_err() {
            // A submitting thread would stand for the pass for good.
            crate::host::fail(format_args!(
                "the thread that makes the pass over the heap's buffer views ahead of the frame panicked"
            ));
        }
    };
    if let Err(e) = std::thread::Builder::new()
        .name("tempo-heap-ahead".into())
        .spawn(worker)
    {
        tracing::warn!(error = %e, "TEMPO_HEAP_AHEAD=1: no thread for the pass: it stays inside a list");
        return false;
    }
    tracing::info!(
        "the pass over the heap's buffer views is made ahead of the frame by a thread of ours, into a list of its own sent \
         before the first list that reads them (TEMPO_HEAP_AHEAD=1)"
    );
    true
}

/// The pass's thread.
fn serve() {
    loop {
        let (heap, pass, submissions) = {
            let mut st = state();
            while !st.asked && !st.early_asked {
                st = WORK.wait(st).unwrap_or_else(|e| e.into_inner());
            }
            // (A pass makes the views that wait too.)
            st.early_asked = false;
            let pass = std::mem::take(&mut st.asked);
            st.running = pass;
            st.early_running = !pass;
            (hold(&st), pass, st.submissions)
        };
        // bandaid (`TEMPO_CHAIN_PRIO`): at the level found now.
        crate::front::chain_thread();
        crate::front::refresh_levels();
        let began = Instant::now();
        if !pass {
            let mut asks = Vec::new();
            let views = catch_up(heap, &mut asks);
            let_go(heap);
            STATS[EARLY_VIEWS].fetch_add(views as u64, Relaxed);
            STATS[EARLY_US].fetch_add(began.elapsed().as_micros() as u64, Relaxed);
            let mut st = state();
            st.early.append(&mut asks);
            st.early_running = false;
            st.looked = st.looked.max(submissions);
            drop(st);
            MADE.notify_all();
            continue;
        }
        let made = make(heap as This);
        let_go(heap);
        STATS[PASSES].fetch_add(1, Relaxed);
        STATS[PASS_US].fetch_add(began.elapsed().as_micros() as u64, Relaxed);
        let stale = {
            let mut st = state();
            if made.is_some() {
                st.looked = st.looked.max(submissions);
            }
            at_made(&mut st, made)
        };
        MADE.notify_all();
        if let Some(list) = stale {
            STATS[AGAIN].fetch_add(1, Relaxed);
            crate::list::recycle(vec![list], &[]);
        }
    }
}

/// The state at the title's present ([`kick`]): the pass for the frame that begins is asked for,
/// or made again once the one being made ends. The list made for the frame that ends and never
/// sent, to drop.
fn at_kick(st: &mut State) -> Option<Detached> {
    let unsent = st.ready.take();
    st.covered = st.heap != 0;
    st.again = st.covered && st.running;
    st.asked = st.covered && !st.running;
    unsent
}

/// The state once a pass is `made` (its list, or none if none could be). Where a present came
/// meanwhile ([`at_kick`]) the next one is asked for, and this one's list comes back to be dropped.
fn at_made(st: &mut State, made: Option<Detached>) -> Option<Detached> {
    st.running = false;
    if std::mem::take(&mut st.again) {
        st.asked = true;
        return made;
    }
    st.ready = made;
    if st.ready.is_none() {
        st.covered = false;
    } else {
        // The pass asks what every view of the heap reads, those made before it too.
        st.early.clear();
    }
    None
}

/// The heap of `st`, with a reference of the caller's (0: none): alive while the caller walks it,
/// whatever heap [`serves`] goes on to.
fn hold(st: &State) -> usize {
    if st.heap != 0 {
        crate::object::add_ref(st.heap as This);
    }
    st.heap
}

/// Lets go of a reference taken on `heap` ([`hold`], [`serves`]); 0: none.
fn let_go(heap: usize) {
    if heap == 0 {
        return;
    }
    // SAFETY: an object of the layer's a reference was taken on: its function table begins as
    // IUnknown's, Release third.
    unsafe {
        let table = *(heap as *const *const [usize; 3]);
        let release: extern "system" fn(This) -> u32 = std::mem::transmute((*table)[2]);
        release(heap as This);
    }
}

/// One pass for `heap`, into a host list of its own: the list, closed.
fn make(heap: This) -> Option<Detached> {
    if heap.is_null() {
        return None;
    }
    // (Alive: the caller holds a reference.)
    let heap = crate::descriptor::heap(heap);
    let host = heap.host()?;
    let list = crate::list::spare_list(0)?;
    list.reset();
    list.first_use(ASKED);
    if let Some(buffer) = host.strides_buffer() {
        list.keep(buffer);
    }
    // A number of its own, apart from the frames': the pass runs around the moment the frame's number
    // moves on, and one that found the number of the pass before it would leave the memory that is not
    // write-watched as it was.
    static KEY: AtomicU64 = AtomicU64::new(1 << 63);
    crate::draw::State::heap_pass(heap, host, &list, KEY.fetch_add(1, Relaxed));
    list.close();
    Some(Detached::own(list))
}

/// Whether the title wrote buffer views into `heap` (0: none) since something last looked.
fn views_wait(heap: usize) -> bool {
    heap != 0
        && crate::descriptor::heap(heap as This)
            .host()
            .is_some_and(|host| host.buffers_changed())
}

/// The buffer views the title wrote into `heap` (0: none) since something last looked, made; what
/// they read is added to `asks`. How many.
fn catch_up(heap: usize, asks: &mut Vec<crate::draw::HeapAsk>) -> usize {
    if !views_wait(heap) {
        return 0;
    }
    // (Alive: the caller holds a reference.)
    let heap = crate::descriptor::heap(heap as This);
    (heap.host()).map_or(0, |host| {
        crate::draw::State::heap_catch_up(heap, host, asks)
    })
}

/// What the views the thread here made read (`asks`), asked in a host list of its own, and first, where
/// `look`, the buffer views the title wrote into `heap` since something last looked, made and asked with
/// them: the list, closed; none where there is nothing to ask.
fn late_views(
    heap: usize,
    look: bool,
    mut asks: Vec<crate::draw::HeapAsk>,
) -> Option<Detached> {
    let began = Instant::now();
    let views = if look { catch_up(heap, &mut asks) } else { 0 };
    if views == 0 && asks.is_empty() {
        return None;
    }
    // (Alive: the caller holds a reference.)
    let host = crate::descriptor::heap(heap as This).host()?;
    let list = crate::list::spare_list(0)?;
    list.reset();
    if let Some(buffer) = host.strides_buffer() {
        list.keep(buffer);
    }
    crate::draw::State::heap_asked(asks, &list);
    list.close();
    let us = began.elapsed().as_micros() as u64;
    STATS[LATE].fetch_add(1, Relaxed);
    STATS[LATE_VIEWS].fetch_add(views as u64, Relaxed);
    STATS[LATE_US].fetch_add(us, Relaxed);
    STATS[LATE_MOST].fetch_max(us, Relaxed);
    Some(Detached::own(list))
}

/// A list asked for the strides of `heap` (the title's heap object): whether a pass of the
/// thread here covers the frame, so that the list makes none itself.
pub(crate) fn serves(heap: usize) -> bool {
    if !on() {
        return false;
    }
    let mut st = state();
    if st.heap != heap {
        // Another heap than the passes were made for (or the first): held from here on; this
        // frame's pass is made inside the list.
        crate::object::add_ref(heap as This);
        let before = std::mem::replace(&mut st.heap, heap);
        st.covered = false;
        drop(st);
        let_go(before);
        STATS[INSIDE].fetch_add(1, Relaxed);
        return false;
    }
    let covered = st.covered;
    drop(st);
    STATS[if covered { SERVED } else { INSIDE }].fetch_add(1, Relaxed);
    covered
}

/// The title's present begins: the pass for the frame after it begins. One made for the frame
/// that ends and never asked for is dropped.
pub(crate) fn kick() {
    if !on() {
        return;
    }
    let unsent = at_kick(&mut state());
    WORK.notify_one();
    if let Some(list) = unsent {
        STATS[DROPPED].fetch_add(1, Relaxed);
        crate::list::recycle(vec![list], &[]);
    }
}

/// The title submits lists the line has yet to come to: the views written so far are made
/// meanwhile, on the thread here. The submission's number, for [`before_hosts`]; none where the
/// thread here makes nothing.
pub(crate) fn submitted() -> Option<u64> {
    if !on() {
        return None;
    }
    let mut st = state();
    st.submissions += 1;
    let number = st.submissions;
    // (Under the lock: `st` holds the heap's reference.)
    if st.running || st.early_running || views_wait(st.heap) {
        // (Those being made now may have been taken before the last of these was written.)
        st.early_asked = true;
        drop(st);
        WORK.notify_one();
    } else if !st.asked && !st.early_asked {
        st.looked = number;
    }
    Some(number)
}

/// Whether the frame's pass is still to be sent, made yet or not.
fn pass_waits(st: &State) -> bool {
    (st.covered || order()) && (st.ready.is_some() || st.running || st.asked)
}

/// Whether a list of ours goes ahead of a submission that holds a list which asked: the frame's
/// pass, or views written since something last looked.
fn anything_waits(number: Option<u64>) -> bool {
    if !on() && !order() {
        return false;
    }
    let st = state();
    // (Under the lock: `st` holds the heap's reference.)
    let views = match number {
        Some(number) => st.looked < number,
        None => st.early_running || views_wait(st.heap),
    };
    pass_waits(&st) || views || !st.early.is_empty()
}

/// On the thread that submits the title's `lists` (translated, closed), before they are taken: if
/// one of them asked for the heap's strides, what is to be sent first, with its order: the frame's
/// pass if it is not sent yet (the thread stands for one still being made), and the views written
/// since something last looked.
pub(crate) fn before(lists: &[This], kind: u32) -> Option<(Vec<Detached>, Vec<usize>)> {
    before_hosts(
        lists.iter().flat_map(|&l| crate::list::host_lists_of(l)),
        kind,
        None,
    )
}

/// [`before`] for the host lists of a submission, taken from the title's lists already
/// (`crate::list::Late`), to a title queue of `kind`. Of the submission `number` ([`submitted`]), the
/// views written before the title's call; without one, those written until now.
pub(crate) fn before_hosts<'a>(
    mut hosts: impl Iterator<Item = &'a crate::host::HostList>,
    kind: u32,
    number: Option<u64>,
) -> Option<(Vec<Detached>, Vec<usize>)> {
    if !anything_waits(number) || !hosts.any(|h| h.used(ASKED)) {
        return None;
    }
    let mut st = state();
    // (Views asked for and not begun are made here, sooner than the thread wakes.)
    let looked = |st: &State| number.is_some_and(|number| st.looked >= number);
    let making = |st: &State| {
        pass_waits(st) && (st.running || st.asked) || st.early_running && !looked(st)
    };
    if making(&st) {
        let began = Instant::now();
        while making(&st) {
            st = MADE
                .wait_timeout(st, std::time::Duration::from_millis(20))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        let us = began.elapsed().as_micros() as u64;
        STATS[STOOD].fetch_add(1, Relaxed);
        STATS[STOOD_US].fetch_add(us, Relaxed);
        STATS[STOOD_MOST].fetch_max(us, Relaxed);
    }
    let pass = st.ready.take();
    let asks = std::mem::take(&mut st.early);
    let heap = hold(&st);
    let look = (!looked(&st)).then_some(st.submissions);
    drop(st);
    if pass.is_some() {
        STATS[SENT].fetch_add(1, Relaxed);
    }
    let late = late_views(heap, look.is_some(), asks);
    let_go(heap);
    if let Some(submissions) = look {
        let mut st = state();
        st.looked = st.looked.max(submissions);
    }
    let compute = crate::queues::compute_list(kind);
    let lists: Vec<Detached> = pass
        .into_iter()
        .chain(late)
        .map(|list| {
            if compute {
                list.for_compute_queue()
            } else {
                list
            }
        })
        .collect();
    let order = (0..lists.len()).collect();
    (!lists.is_empty()).then_some((lists, order))
}

/// With the frame line: over `frames` frames since the last.
pub(crate) fn report(frames: f64) {
    if (!on() && !order()) || frames <= 0.0 {
        return;
    }
    let v: Vec<f64> = STATS.iter().map(|a| a.swap(0, Relaxed) as f64).collect();
    tracing::info!(
        "bandaid heap ahead (TEMPO_HEAP_AHEAD), a frame: {:.2} passes made into a list of their own, {:.2} ms each; {:.2} of their \
         lists sent ahead of the first list that asked, {:.2} dropped unsent; submitting threads stood for a pass {:.2} times, \
         {:.2} ms (longest {:.1}); lists that asked: {:.1} served by a pass made elsewhere, {:.1} made the pass themselves or \
         found it made inside a list; {:.3} passes made again for a present that came during them; views written since the last \
         look: {:.1} in {:.2} lists sent ahead, {:.3} ms (longest {:.2}), after {:.1} the thread here made in {:.3} ms",
        v[PASSES] / frames,
        if v[PASSES] > 0.0 {
            v[PASS_US] / 1000.0 / v[PASSES]
        } else {
            0.0
        },
        v[SENT] / frames,
        v[DROPPED] / frames,
        v[STOOD] / frames,
        v[STOOD_US] / 1000.0 / frames,
        v[STOOD_MOST] / 1000.0,
        v[SERVED] / frames,
        v[INSIDE] / frames,
        v[AGAIN] / frames,
        v[LATE_VIEWS] / frames,
        v[LATE] / frames,
        v[LATE_US] / 1000.0 / frames,
        v[LATE_MOST] / 1000.0,
        v[EARLY_VIEWS] / frames,
        v[EARLY_US] / 1000.0 / frames,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::{Object, Table};

    static TABLE: Table<3> = Table([
        std::ptr::null(),
        crate::object::add_ref as *const (),
        crate::object::release as *const (),
    ]);
    static HEAP: Object = Object::new(&TABLE);

    fn idle(heap: usize) -> State {
        State {
            frame: 0,
            heap,
            asked: false,
            running: false,
            covered: false,
            ready: None,
            again: false,
            submissions: 0,
            looked: 0,
            early_asked: false,
            early_running: false,
            early: Vec::new(),
        }
    }

    #[test]
    fn a_present_asks_for_the_next_frames_pass() {
        let mut st = idle(1);
        assert!(at_kick(&mut st).is_none());
        assert!(st.asked && st.covered && !st.again);
        // No heap yet: nothing to make, nothing covered.
        let mut none = State {
            covered: true,
            ..idle(0)
        };
        at_kick(&mut none);
        assert!(!none.asked && !none.covered && !none.again);
    }

    #[test]
    fn a_pass_still_made_at_a_present_is_made_again_after_it() {
        let mut st = State {
            running: true,
            ..idle(1)
        };
        at_kick(&mut st);
        assert!(st.again && !st.asked && st.covered);
        assert!(at_made(&mut st, None).is_none());
        assert!(st.asked && !st.again && !st.running && st.covered);
        // The pass made again ends, with no list: the lists that ask from here on make it.
        st.asked = false;
        st.running = true;
        at_made(&mut st, None);
        assert!(!st.asked && !st.covered);
    }

    #[test]
    fn a_pass_dropped_for_a_later_one_is_waited_for_again() {
        let mut st = State {
            running: true,
            submissions: 3,
            ..idle(1)
        };
        at_kick(&mut st);
        st.looked = 3;
        at_made(&mut st, None);
        // Its views were made, but what they read is asked by the pass to come.
        assert!(st.looked == 3 && pass_waits(&st));
    }

    #[test]
    fn a_pass_holds_its_heap_while_it_walks_it() {
        let refs = || {
            crate::object::add_ref(&raw const HEAP);
            crate::object::release(&raw const HEAP)
        };
        let st = idle(&raw const HEAP as usize);
        let before = refs();
        let heap = hold(&st);
        assert_eq!(heap, st.heap);
        assert_eq!(refs(), before + 1);
        let_go(heap);
        assert_eq!(refs(), before);
        assert_eq!(hold(&idle(0)), 0);
        let_go(0);
    }
}
