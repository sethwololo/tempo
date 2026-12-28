//! The host GPU: one D3D12 device, two queues (`crate::queues`: the title's
//! graphics queue and the layer's own work on one, the title's compute
//! queues on the other), and a window to present on.
//!
//! Submissions are sent ahead and land on a thread of their own ([`late`]);
//! in the timing run every submission is waited for, so CPU and GPU never
//! overlap there.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR, w};

use crate::askwhy::{Ask, Who};
use crate::hostmem::Pool;
use crate::own::Own;
use crate::streamline::generation;

// `Host`'s methods by what they do, each a child module (`host/`) with an `impl` block of its own.
mod card;
mod list_deferred;
mod list_uses;
mod plane_slots;
mod removal;
mod sends;
mod submit;

/// Resource states without the console's own bits (compression hints from
/// bit 25 up), which the host rejects.
pub(crate) fn pc_state(state: u32) -> u32 {
    state & 0x01ff_ffff
}

/// A console state as a host texture state: PC bits only, and none of the
/// buffer-only ones the console allows on textures (vertex, constant and
/// index buffer, stream out, indirect arguments, as in "generic read").
pub(crate) fn texture_state(state: u32) -> u32 {
    const BUFFER_ONLY: u32 = 0x1 | 0x2 | 0x100 | 0x200;
    pc_state(state) & !BUFFER_ONLY
}

/// The render target slots of a thread's own view heap ([`Host::rtv`]):
/// as many as a list binds at once.
const TARGET_SLOTS: u32 = D3D12_SIMULTANEOUS_RENDER_TARGET_COUNT;

/// A thread's own host target views ([`Host::rtv`], [`Host::dsv`]):
/// [`TARGET_SLOTS`] render target slots and one depth slot, in heaps made
/// at the thread's first view. A view lives only until the command that
/// names it is recorded (`OMSetRenderTargets` or a `Clear*View`: D3D12
/// copies the descriptors at that call), and only the thread that owns a
/// slot writes it, so no other thread's view can take its place between
/// the making and the recording. Every caller records before it makes
/// another view at the same slot: the targets of a draw take one slot each,
/// by their place; a clear and a layer pass make one view and record it at
/// once. The heaps are released when the thread ends; the host device,
/// static, outlives them.
struct TargetViews {
    rtvs: ID3D12DescriptorHeap,
    dsvs: ID3D12DescriptorHeap,
}

thread_local! {
    static TARGET_VIEWS: std::cell::OnceCell<TargetViews> = const { std::cell::OnceCell::new() };
}

pub(crate) struct Host {
    pub(crate) device: ID3D12Device,
    /// The host queues, by `crate::queues::GRAPHICS` and `COMPUTE`.
    queues: [ID3D12CommandQueue; 2],
    /// Each queue's fence, signalled behind what goes to it.
    fences: [ID3D12Fence; 2],
    /// The last value signalled on each queue's fence, behind the
    /// submission lock.
    submitted: Mutex<[u64; 2]>,
    /// The same values once their signals are on the queues, for threads
    /// that do not hold the submission lock (the relay's fetch).
    signalled: [std::sync::atomic::AtomicU64; 2],
    /// Per queue, the value of the other queue's fence it was told to wait
    /// for last ([`Host::order`]); held while a wait is put on a queue, so
    /// that what any thread sends after it is behind it.
    waited: Mutex<[u64; 2]>,
    /// Per host queue, the other queue's fence value the title's waits put
    /// its work behind, the highest so far ([`Host::title_ordered`]).
    ordered: [std::sync::atomic::AtomicU64; 2],
    /// A send of the layer's went to the graphics queue in the submission
    /// being prepared ([`Host::graphics_send`], [`Host::sends_signal`]).
    sends_made: std::sync::atomic::AtomicBool,
    /// The graphics queue's fence value signalled behind the layer's last
    /// sends ([`Host::sends_signal`]).
    sends_at: std::sync::atomic::AtomicU64,
    /// The compute queue's fence value behind the newest submission there that is not one of
    /// structure builds alone ([`Host::execute_beside`]).
    compute_at: std::sync::atomic::AtomicU64,
    /// The copy queue: copies from upload memory into buffers in the
    /// card's memory, run beside the host queues ([`Host::copy_send`]); its
    /// fence, signalled behind each send.
    copy_queue: ID3D12CommandQueue,
    copy_fence: ID3D12Fence,
    /// The last value signalled on `copy_fence` (sent under the submission
    /// lock).
    copy_sent: std::sync::atomic::AtomicU64,
    /// Per host queue, the value of `copy_fence` it was told to wait for
    /// last, or found reached ([`Host::behind_copies`]).
    copy_waited: Mutex<[u64; 2]>,
    /// Signalled on the graphics queue behind each send that maps chunks
    /// of the pieces' buffers ([`Host::geometry_tiles_sent`]): the last
    /// value signalled, and the value the copy queue was told to wait for
    /// last ([`Host::copies_behind_tiles`]). Both under the submission lock.
    tiles_fence: ID3D12Fence,
    tiles_sent: std::sync::atomic::AtomicU64,
    tiles_waited: std::sync::atomic::AtomicU64,
    /// Waited on under the submission lock, for `fences[GRAPHICS]`.
    event: HANDLE,
    /// The size of a render target descriptor, for the slots of the
    /// threads' own view heaps ([`TargetViews`]; the depth heap has one).
    rtv_size: u32,
    /// With `TEMPO_D3D12_DEBUG` set: the debug layer's messages.
    messages: Option<ID3D12InfoQueue>,
    presenter: Mutex<Option<Presenter>>,
    /// The adapter the device is on, for its memory budget
    /// ([`Host::video_memory`]); `None` if the system does not name it.
    adapter: Option<IDXGIAdapter3>,
}

// SAFETY: D3D12 devices, queues, fences and descriptor heaps are
// free-threaded; the event handle is only waited on under `submitted`.
unsafe impl Send for Host {}
// SAFETY: as above.
unsafe impl Sync for Host {}

/// Host objects the title let go of while a submission may still use them
/// (a texture its descriptors name, a descriptor slot's old resource), by
/// the submission count they wait for. The title's descriptor writes and
/// releases reach the host at once, from its own threads, while the host
/// runs a submission: freeing there is a GPU page fault on the freed
/// texture (a device hang).
static RETIRED: Mutex<Vec<(u64, Retired)>> = Mutex::new(Vec::new());
/// Submissions started and finished (waited for).
static STARTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static FINISHED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Host submissions started so far, and the number up to which they have
/// finished: what is noted at the first is read by no list the card may
/// still run once the second has reached it.
pub(crate) fn submissions() -> (u64, u64) {
    (
        STARTED.load(Ordering::Acquire),
        FINISHED.load(Ordering::Acquire),
    )
}

/// A list of ours sent ahead of a submission, open, and the lease of the
/// allocator it records from (`crate::allocators`).
type Small = (crate::allocators::Lease, ID3D12GraphicsCommandList);

/// The graphics queue's lists of the layer's sends ([`Host::small_list`]:
/// readback objects' bytes up to their copies, [`Host::small_send`]; the
/// texture events' uploads; title lists' waits
/// recorded anew), each with the submission it went in, the lease of the
/// allocator it was recorded from and the copies it names, held until that
/// submission has finished ([`FINISHED`]); then the lease goes back and the
/// list is used again.
type SmallList = (
    u64,
    Option<crate::allocators::Lease>,
    ID3D12GraphicsCommandList,
    Vec<std::sync::Arc<crate::shadow::Shadow>>,
);
/// (The second: compute lists, where the title's compute queues run on a
/// compute queue, `crate::queues::compute_lists`.)
static SMALL_LISTS: [Mutex<Vec<SmallList>>; 2] = [Mutex::new(Vec::new()), Mutex::new(Vec::new())];

/// The copy queue's lists ([`Host::copy_send`]), each with the submission
/// it went ahead of and the lease of the allocator it was recorded from:
/// given back, and the list used again, once that submission has finished
/// ([`FINISHED`]), which its queue ran behind the list's copies.
type CopyList = (
    u64,
    Option<crate::allocators::Lease>,
    ID3D12GraphicsCommandList,
);
static COPY_LISTS: Mutex<Vec<CopyList>> = Mutex::new(Vec::new());

/// Keeps `small`, closed and sent ahead of submission `number`, with the
/// copies it names ([`SMALL_LISTS`]).
fn keep_small(number: u64, (lease, list): Small, held: Vec<std::sync::Arc<crate::shadow::Shadow>>) {
    lease.closed();
    SMALL_LISTS[usize::from(lease.compute())]
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((number, Some(lease), list, held));
}

/// Keeps `copy`, closed and sent ahead of submission `number` on the copy
/// queue ([`COPY_LISTS`]).
fn keep_copy(number: u64, (lease, list): Small) {
    lease.closed();
    COPY_LISTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((number, Some(lease), list));
}

/// Copies were sent to the copy queue ([`Host::copy_send`]) that its fence
/// is not yet signalled behind: signalled where the next host submission's
/// queue goes behind them ([`Host::behind_copies`]).
static COPIES_UNSIGNALLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Since the last frame line: host submissions whose queue was to go behind
/// copies of the copy queue it was not behind yet ([`Host::behind_copies`]),
/// and of them those for which the copy queue had not reached them (a wait
/// was put on the queue).
static COPY_WAITS: [std::sync::atomic::AtomicU64; 2] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// Since the last frame line: per [`CopyClass`], the copies the copy queue
/// was sent and their bytes; then its lists (each an `ExecuteCommandLists`
/// call of its own) and its fence signals.
static COPY_COUNTS: [std::sync::atomic::AtomicU64; 2 * COPY_CLASSES + 2] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 2 * COPY_CLASSES + 2];
const COPY_LIST_COUNT: usize = 2 * COPY_CLASSES;
const COPY_SIGNAL_COUNT: usize = 2 * COPY_CLASSES + 1;

/// What a copy on the copy queue carries (for the counts only).
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum CopyClass {
    /// The fed graphics heap (`crate::heapfeed`).
    Heap = 0,
    /// A buffer object's bytes (`crate::bufobj`, `crate::shadow::owned_sends`).
    Object = 1,
    /// A taken buffer's bytes (`crate::wcheap`, `crate::shadow::owned_sends`).
    Taken = 2,
    /// Pieces' bytes (`crate::pieces`, [`Host::pieces_send`]).
    Pieces = 3,
}

/// How many [`CopyClass`]es there are.
const COPY_CLASSES: usize = 4;

/// A copy the copy queue makes ([`Host::copy_send`]): `len` bytes from
/// `offset` of upload buffer `from` to offset `at` of buffer `to` in the
/// card's memory.
pub(crate) struct CopyUp {
    pub(crate) class: CopyClass,
    pub(crate) to: ID3D12Resource,
    pub(crate) from: ID3D12Resource,
    pub(crate) offset: u64,
    pub(crate) at: u64,
    pub(crate) len: u64,
}

/// Disjoint ranges `[from, to)` of one buffer by their start, those that
/// touch joined.
#[derive(Default)]
struct Spans(std::collections::BTreeMap<u64, u64>);

impl Spans {
    /// Whether one range holds all of `[from, to)`.
    fn covers(&self, from: u64, to: u64) -> bool {
        self.0
            .range(..=from)
            .next_back()
            .is_some_and(|(_, &end)| end >= to)
    }

    /// Whether a range shares a byte with `[from, to)`.
    fn meets(&self, from: u64, to: u64) -> bool {
        self.0
            .range(..to)
            .next_back()
            .is_some_and(|(_, &end)| end > from)
    }

    fn add(&mut self, from: u64, to: u64) {
        self.add_with(from, to, &mut Vec::new());
    }

    /// [`Spans::add`] with the caller's scratch vector (bandaid, `TEMPO_COPY_FAST`; talfour's, larp-homie 7d96eac).
    fn add_with(&mut self, mut from: u64, mut to: u64, scratch: &mut Vec<u64>) {
        if let Some((&a, &b)) = self.0.range(..=from).next_back()
            && b >= from
        {
            from = a;
            to = to.max(b);
        }
        scratch.clear();
        scratch.extend(self.0.range(from..=to).map(|(&a, _)| a));
        for &a in scratch.iter() {
            if let Some(b) = self.0.remove(&a) {
                to = to.max(b);
            }
        }
        self.0.insert(from, to);
    }
}

/// bandaid (`TEMPO_COPY_FAST`, on by default, `off` turns it off): the copy queue's runs worked out by sorting and
/// clustering ([`copy_runs_core`], talfour's, larp-homie 7d96eac: the same runs, fuzz-tested against the plain way),
/// and the copies of a run whose source and destination bytes both follow on from the one before recorded as one
/// copy ([`coalesced`], Kirk Sweeney's, larp-homie e9daac5).
pub(crate) fn copy_fast() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = tempo_switch::flag!("TEMPO_COPY_FAST", on);
        if on {
            tracing::info!(
                "copy queue: runs worked out by sorting and clustering (talfour, larp-homie 7d96eac), contiguous copies of \
                 a run joined (Kirk Sweeney, larp-homie e9daac5) (TEMPO_COPY_FAST=1)"
            );
        }
        on
    })
}

/// Copies recorded as part of another ([`coalesced`]), since the last report.
static COPIES_JOINED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// bandaid (`TEMPO_COPY_FAST=1`; the coalescing of Kirk Sweeney's larp-homie e9daac5): the copies of a run, whose
/// destinations share no byte (so their order inside the run is free), as copies to record: (index of the first,
/// bytes), sorted by destination and source and joined where a copy's source and destination bytes both follow on
/// from the one before's. `place(i)`: destination, its offset, source, its offset, bytes.
fn coalesced(
    run: &[usize],
    place: impl Fn(usize) -> (usize, u64, usize, u64, u64),
) -> Vec<(usize, u64)> {
    let mut order: Vec<usize> = run.to_vec();
    if order.len() > 1 {
        order.sort_unstable_by_key(|&i| {
            let (to, at, from, _, _) = place(i);
            (to, from, at)
        });
    }
    let mut out: Vec<(usize, u64)> = Vec::with_capacity(order.len());
    let mut joined = 0u64;
    for &i in &order {
        let (to, at, from, offset, len) = place(i);
        if let Some(last) = out.last_mut() {
            let (lto, lat, lfrom, loffset, _) = place(last.0);
            if lto == to
                && lfrom == from
                && lat + last.1 == at
                && loffset + last.1 == offset
                && len > 0
            {
                last.1 += len;
                joined += 1;
                continue;
            }
        }
        out.push((i, len));
    }
    if joined > 0 {
        COPIES_JOINED.fetch_add(joined, Ordering::Relaxed);
    }
    out
}

#[derive(Default)]
struct GenSpans {
    gen_id: u32,
    spans: Spans,
}

/// bandaid (`TEMPO_COPY_FAST=1`): [`copy_runs`] by sorting and clustering, ported from talfour's larp-homie 7d96eac
/// (`copy_runs_core`): copies sorted by (buffer, offset) fall into groups whose bytes overlap; a copy alone in its
/// group can neither be covered nor begin a run, and only grouped copies go through the spans. `get(i)`: the
/// buffer the copy writes, the offset there, bytes. The same runs as the plain way (`copy_runs_tests`).
fn copy_runs_core(n: usize, get: impl Fn(usize) -> (usize, u64, u64)) -> Vec<Vec<usize>> {
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![vec![0]];
    }
    thread_local! {
        static COPY_RUNS_SCRATCH: std::cell::RefCell<(
            Vec<(usize, u64, u64, u32)>,
            Vec<u8>,
            Spans,
            FastMap<usize, GenSpans>,
            Vec<u64>,
            u32,
        )> = std::cell::RefCell::new((Vec::new(), Vec::new(), Spans::default(), FastMap::default(), Vec::new(), 0));
    }
    COPY_RUNS_SCRATCH.with(|cell| {
        let (items, state, cluster_spans, run_map, scratch, gen_ctr) = &mut *cell.borrow_mut();
        items.clear();
        items.reserve(n);
        let mut any_zero = false;
        for i in 0..n {
            let (to, at, len) = get(i);
            if len == 0 {
                any_zero = true;
            }
            items.push((to, at, at.saturating_add(len), i as u32));
        }
        // Sorted by (buffer, start): copies that overlap on a buffer are next to one another.
        items.sort_unstable_by_key(|&(to, at, _, _)| (to, at));
        // 0 dropped (later copies hold all its bytes), 1 kept and alone, 2 kept in a group.
        state.clear();
        state.resize(n, 1);
        let mut any_clustered = false;
        let mut kept_count = n;
        let mut start = 0usize;
        while start < n {
            let to = items[start].0;
            let mut max_end = items[start].2;
            let mut end = start + 1;
            while end < n && items[end].0 == to {
                let cur_at = items[end].1;
                if cur_at < max_end || (any_zero && cur_at <= max_end) {
                    if items[end].2 > max_end {
                        max_end = items[end].2;
                    }
                    end += 1;
                } else {
                    break;
                }
            }
            let clen = end - start;
            if clen == 1 {
                // Alone: neither covered by nor meeting another copy.
            } else if clen == 2 && !any_zero {
                let mut a = items[start];
                let mut b = items[start + 1];
                if a.3 > b.3 {
                    std::mem::swap(&mut a, &mut b);
                }
                // `a` was taken before `b`.
                if b.1 <= a.1 && b.2 >= a.2 {
                    state[a.3 as usize] = 0;
                    kept_count -= 1;
                } else {
                    state[a.3 as usize] = 2;
                    state[b.3 as usize] = 2;
                    any_clustered = true;
                }
            } else {
                let cluster = &mut items[start..end];
                cluster.sort_unstable_by_key(|c| std::cmp::Reverse(c.3));
                cluster_spans.0.clear();
                let mut survivors = 0usize;
                let mut last_survivor = 0usize;
                for &(_, at, end_at, idx) in cluster.iter() {
                    if !cluster_spans.covers(at, end_at) {
                        cluster_spans.add_with(at, end_at, scratch);
                        survivors += 1;
                        last_survivor = idx as usize;
                    } else {
                        state[idx as usize] = 0;
                        kept_count -= 1;
                    }
                }
                if survivors >= 2 {
                    for &(_, _, _, idx) in cluster.iter() {
                        if state[idx as usize] != 0 {
                            state[idx as usize] = 2;
                        }
                    }
                    any_clustered = true;
                } else if survivors == 1 {
                    state[last_survivor] = 1;
                }
            }
            start = end;
        }
        if kept_count == 0 {
            return Vec::new();
        }
        if !any_clustered {
            let mut only = Vec::with_capacity(kept_count);
            for (i, &st) in state.iter().enumerate() {
                if st != 0 {
                    only.push(i);
                }
            }
            return vec![only];
        }
        // Only grouped copies touch the run's spans; generations spare clearing the map at each new run.
        *gen_ctr = gen_ctr.wrapping_add(1);
        if *gen_ctr == 0 {
            run_map.clear();
            *gen_ctr = 1;
        }
        let mut cur_gen = *gen_ctr;
        let mut runs: Vec<Vec<usize>> = Vec::new();
        for i in 0..n {
            let st = state[i];
            if st == 0 {
                continue;
            }
            if st == 1 {
                if runs.is_empty() {
                    runs.push(Vec::new());
                }
                if let Some(last) = runs.last_mut() {
                    last.push(i);
                }
                continue;
            }
            let (to, at, len) = get(i);
            let end_at = at + len;
            let conflict = runs.is_empty()
                || run_map
                    .get(&to)
                    .is_some_and(|g| g.gen_id == cur_gen && g.spans.meets(at, end_at));
            if conflict {
                runs.push(Vec::new());
                *gen_ctr = gen_ctr.wrapping_add(1);
                if *gen_ctr == 0 {
                    run_map.clear();
                    *gen_ctr = 1;
                }
                cur_gen = *gen_ctr;
            }
            let entry = run_map.entry(to).or_default();
            if entry.gen_id != cur_gen {
                entry.spans.0.clear();
                entry.gen_id = cur_gen;
            }
            entry.spans.add_with(at, end_at, scratch);
            if let Some(last) = runs.last_mut() {
                last.push(i);
            }
        }
        if run_map
            .capacity()
            .saturating_mul(std::mem::size_of::<(usize, GenSpans)>())
            > keep_bytes()
        {
            run_map.clear();
            run_map.shrink_to_fit();
        }
        runs
    })
}

#[cfg(test)]
mod copy_runs_tests {
    // talfour's fuzz test (larp-homie 7d96eac): the sorted way against the plain one.
    use super::*;

    fn plain(copies: &[(usize, u64, u64)]) -> Vec<Vec<usize>> {
        copy_runs_plain(copies)
    }

    #[test]
    fn copy_runs_matches_plain_fuzz() {
        let mut seed: u64 = 0x1234_5678_9ABC_DEF0;
        let mut next = || -> u64 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let fixed: Vec<Vec<(usize, u64, u64)>> = vec![
            vec![],
            vec![(1, 0, 16)],
            vec![(1, 0, 20), (1, 0, 10), (1, 10, 10)],
            vec![(1, 5, 10), (1, 0, 10), (1, 10, 10)],
            vec![(1, 0, 10), (1, 10, 10), (1, 5, 10)],
            vec![(1, 5, 0), (1, 0, 5), (1, 5, 10)],
            vec![(1, 0, 5), (1, 5, 0), (1, 5, 10)],
            vec![(1, 0, 10), (2, 0, 10), (1, 0, 10), (3, 0, 10)],
        ];
        for case in &fixed {
            let expected = plain(case);
            let actual = copy_runs_core(case.len(), |i| case[i]);
            assert_eq!(actual, expected, "fixed case failed: {case:?}");
        }
        for _ in 0..2000 {
            let n = (next() % 40) as usize;
            let bufs = 1 + (next() % 5) as usize;
            let max_off = 1 + (next() % 64);
            let mut case = Vec::with_capacity(n);
            for _ in 0..n {
                let to = 1 + (next() as usize % bufs);
                let at = next() % max_off;
                let len = if next() % 20 == 0 {
                    0
                } else {
                    1 + (next() % 16)
                };
                case.push((to, at, len));
            }
            let expected = plain(&case);
            let actual = copy_runs_core(case.len(), |i| case[i]);
            assert_eq!(actual, expected, "fuzz case failed: {case:?}");
            // one destination: the plain single-buffer way too
            let one: Vec<(u64, u64)> = case.iter().map(|c| (c.1, c.2)).collect();
            let single: Vec<(usize, u64, u64)> = case.iter().map(|c| (1, c.1, c.2)).collect();
            assert_eq!(
                copy_runs_one_plain(&one),
                plain(&single),
                "one-buffer case failed: {case:?}"
            );
            assert_eq!(
                copy_runs_core(one.len(), |i| (0, one[i].0, one[i].1)),
                plain(&single),
                "one-buffer core failed: {case:?}"
            );
        }
    }
}

/// The copies `copies` (the buffer each writes, as its interface pointer;
/// the offset there; bytes), in the order they were taken, as the copy
/// queue's runs: indices into `copies`, in order. The same bytes are the
/// same offsets of the same buffer (the destinations are buffers of their
/// own: no two alias). A copy all of whose bytes later copies write is left
/// out (those hold later bytes); a copy that writes a byte an earlier copy
/// of the run writes begins the next run, which the queue runs after it.
fn copy_runs(copies: &[(usize, u64, u64)]) -> Vec<Vec<usize>> {
    if copy_fast() {
        return copy_runs_core(copies.len(), |i| copies[i]);
    }
    copy_runs_plain(copies)
}

/// [`copy_runs`] the plain way.
fn copy_runs_plain(copies: &[(usize, u64, u64)]) -> Vec<Vec<usize>> {
    let mut later: FastMap<usize, Spans> = FastMap::default();
    let mut kept = vec![false; copies.len()];
    for (i, &(to, at, len)) in copies.iter().enumerate().rev() {
        let later = later.entry(to).or_default();
        if !later.covers(at, at + len) {
            kept[i] = true;
            later.add(at, at + len);
        }
    }
    let mut runs: Vec<Vec<usize>> = Vec::new();
    let mut run: FastMap<usize, Spans> = FastMap::default();
    for (i, &(to, at, len)) in copies.iter().enumerate().filter(|(i, _)| kept[*i]) {
        if runs.is_empty() || run.get(&to).is_some_and(|s| s.meets(at, at + len)) {
            runs.push(Vec::new());
            run.clear();
        }
        run.entry(to).or_default().add(at, at + len);
        if let Some(last) = runs.last_mut() {
            last.push(i);
        }
    }
    runs
}

/// [`copy_runs`] for copies of one destination (`TEMPO_FEED_SEND=lean`, [`Host::feed_copy_send`]): the
/// offset each writes there and its bytes, in the order taken; the same runs, without the map by
/// destination.
fn copy_runs_one(copies: &[(u64, u64)]) -> Vec<Vec<usize>> {
    if copy_fast() {
        return copy_runs_core(copies.len(), |i| (0, copies[i].0, copies[i].1));
    }
    copy_runs_one_plain(copies)
}

/// [`copy_runs_one`] the plain way.
fn copy_runs_one_plain(copies: &[(u64, u64)]) -> Vec<Vec<usize>> {
    let mut later = Spans::default();
    let mut kept = vec![false; copies.len()];
    for (i, &(at, len)) in copies.iter().enumerate().rev() {
        if !later.covers(at, at + len) {
            kept[i] = true;
            later.add(at, at + len);
        }
    }
    let mut runs: Vec<Vec<usize>> = Vec::new();
    let mut run = Spans::default();
    for (i, &(at, len)) in copies.iter().enumerate().filter(|(i, _)| kept[*i]) {
        if runs.is_empty() || run.meets(at, at + len) {
            runs.push(Vec::new());
            run.0.clear();
        }
        run.add(at, at + len);
        if let Some(last) = runs.last_mut() {
            last.push(i);
        }
    }
    runs
}

/// `TEMPO_HEAP_COPY_COMPACT` (on by default, `off` turns it off): a send's fed-heap copies cut to the last writer of each
/// byte ([`crate::heapcopies::plan`]) and recorded as one list, in place of the runs of [`copy_runs_one`],
/// each a list of its own. The card buffer ends with the same bytes.
pub(crate) fn heap_copy_compact() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = tempo_switch::flag!("TEMPO_HEAP_COPY_COMPACT", on);
        if on {
            tracing::info!("fed heap: a send's copies cut to the last writer of each byte, one list (TEMPO_HEAP_COPY_COMPACT=1)");
        }
        on
    })
}

/// The fed heap's copies of one send for [`heap_copy_compact`]: disjoint chunks of `copies`, each byte
/// from its last writer, in order of their place in the card buffer, all one run. `None` (a copy of no
/// bytes, or one whose end overflows) leaves the runs of [`copy_runs_one`].
fn compact_feed<'a>(copies: &[FeedCopy<'a>]) -> Option<Vec<FeedCopy<'a>>> {
    let chunks = crate::heapcopies::plan(copies.len(), |i| (copies[i].at, copies[i].len))?;
    if copies.iter().any(|c| c.offset.checked_add(c.len).is_none()) {
        return None;
    }
    Some(
        chunks
            .into_iter()
            .map(|chunk| {
                let c = &copies[chunk.copy];
                FeedCopy {
                    from: c.from,
                    offset: c.offset + chunk.skip,
                    at: c.at + chunk.skip,
                    len: chunk.len,
                }
            })
            .collect(),
    )
}

/// The runs of a send's fed-heap copies: compacted into one ([`heap_copy_compact`]) or those of
/// [`copy_runs_one`]. The copies to record come back with them.
fn feed_runs<'c, 'a>(
    copies: &'c [FeedCopy<'a>],
    compacted: &'c mut Option<Vec<FeedCopy<'a>>>,
) -> (&'c [FeedCopy<'a>], Vec<Vec<usize>>) {
    if copies.len() > 1 && heap_copy_compact() {
        *compacted = compact_feed(copies);
        if let Some(chunks) = compacted.as_deref() {
            let run = (0..chunks.len()).collect();
            return (chunks, vec![run]);
        }
    }
    let places: Vec<(u64, u64)> = copies.iter().map(|c| (c.at, c.len)).collect();
    (copies, copy_runs_one(&places))
}

/// One copy of the fed heap's for [`Host::feed_copy_send`], borrowed from the feed's queue: `len`
/// bytes from `offset` of upload buffer `from` to offset `at` of the card buffer.
pub(crate) struct FeedCopy<'a> {
    pub(crate) from: &'a ID3D12Resource,
    pub(crate) offset: u64,
    pub(crate) at: u64,
    pub(crate) len: u64,
}

/// bandaid (`TEMPO_FEED_SEND=prepared`): copy lists recorded and closed by [`Host::feed_copy_prepare`]
/// and not yet on the copy queue, in the order to execute them ([`Host::feed_copy_execute`]), with
/// how many copies they hold and of how many bytes.
pub(crate) struct FeedLists {
    kept: Vec<Small>,
    pub(crate) copies: u64,
    pub(crate) bytes: u64,
}

impl FeedLists {
    /// How many lists.
    pub(crate) fn lists(&self) -> u64 {
        self.kept.len() as u64
    }
}

/// The report's line of the copy queue, per frame: copies and
/// megabytes by [`CopyClass`], lists and fence signals, and the host
/// submissions put behind it ([`Host::behind_copies`]) with those it had
/// not reached. Said only when there is something to say.
pub(crate) fn copy_line(frames: f64) {
    let c: [u64; 2 * COPY_CLASSES + 2] =
        std::array::from_fn(|i| COPY_COUNTS[i].swap(0, Ordering::Relaxed));
    let waits = COPY_WAITS.each_ref().map(|c| c.swap(0, Ordering::Relaxed));
    if c.iter().all(|&v| v == 0) && waits == [0, 0] {
        return;
    }
    let n = |v: u64| v as f64 / frames;
    let mb = |v: u64| v as f64 / 1e6 / frames;
    let class = |k: CopyClass| (n(c[2 * k as usize]), mb(c[2 * k as usize + 1]));
    let [h, o, t, w] = [
        CopyClass::Heap,
        CopyClass::Object,
        CopyClass::Taken,
        CopyClass::Pieces,
    ]
    .map(class);
    // bandaid: at info level with TEMPO_PAR_WAITS=1 (the sends' designs are judged by it), else at debug.
    let text = format!(
        "the copy queue per frame: copies sent (MB) of the fed graphics heap {:.1} ({:.2}), of buffer objects {:.1} \
         ({:.2}), of taken buffers {:.1} ({:.2}), of pieces {:.1} ({:.2}); {:.1} lists, {:.1} fence \
         signals; host submissions put behind it {:.1}, of them {:.1} it had not reached; copies recorded as part of \
         the one before (TEMPO_COPY_FAST) {:.1}",
        h.0,
        h.1,
        o.0,
        o.1,
        t.0,
        t.1,
        w.0,
        w.1,
        n(c[COPY_LIST_COUNT]),
        n(c[COPY_SIGNAL_COUNT]),
        n(waits[0]),
        n(waits[1]),
        n(COPIES_JOINED.swap(0, Ordering::Relaxed)),
    );
    if crate::parwaits::on() {
        tracing::info!("{text}");
    } else {
        tracing::debug!("{text}");
    }
}

/// A retired object, dropped on whatever thread finishes the submission.
struct Retired(#[allow(dead_code)] Box<dyn std::any::Any>);
// SAFETY: what is retired is D3D12 objects (free-threaded) and the
// reference-counted wrappers holding them, dropped once.
unsafe impl Send for Retired {}

/// Milliseconds since the first call.
pub(crate) fn now_ms() -> u64 {
    static EPOCH: OnceLock<std::time::Instant> = OnceLock::new();
    EPOCH
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
}

/// [`now_ms`] as it was last moved ([`tick`]): at every submission, at
/// every frame begun and every 100 ms by the thread that watches for stalls
/// (`crate::stall`). 0: not moved yet. A host object is noted as used at
/// every bind that names it (a run's profile: the clock was 4% of the
/// recording threads' samples), for an idle time of seconds.
static COARSE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Moves [`COARSE_MS`] to the clock (never back, whichever thread moves it
/// last).
pub(crate) fn tick() {
    COARSE_MS.fetch_max(now_ms(), Ordering::Relaxed);
}

/// This moment, for telling later how long ago it was ([`long_ago`]): the
/// frames begun so far (high half, `crate::frame::current`) and tenths of a
/// second since the start, by [`COARSE_MS`] (the clock itself until that is
/// first moved). Host copies of title memory and host textures note when
/// they were last used with it.
pub(crate) fn moment() -> u64 {
    let ms = match COARSE_MS.load(Ordering::Relaxed) {
        0 => now_ms(),
        ms => ms,
    };
    (crate::frame::current() << 32) | ((ms / 100) & 0xffff_ffff)
}

/// A number no earlier call gave, never 0: what a container of the bind
/// path's takes each time it is emptied (a host list's [`HostList::id`] at
/// its reset), so that a note of the number says "this container, with
/// nothing emptied since", whichever list or state is pooled and used again.
pub(crate) fn fresh_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Notes in `used` that it was used at this [`moment`]: stored only where
/// that changes, so that threads binding the same object within a tenth of
/// a second read its line and leave it shared.
pub(crate) fn note_used(used: &std::sync::atomic::AtomicU64) {
    let now = moment();
    if used.load(Ordering::Relaxed) != now {
        used.store(now, Ordering::Relaxed);
    }
}

/// Whether `moment` lies at least `ms` milliseconds and `frames` frames
/// back. Both: at seconds per frame, what every frame uses is not touched
/// for seconds, and at many frames per second not for many frames. (A title
/// that never waits for frames has no frame count: nothing is then idle.)
pub(crate) fn long_ago(moment: u64, ms: u64, frames: u64) -> bool {
    let now = self::moment();
    let tenths = (now & 0xffff_ffff).saturating_sub(moment & 0xffff_ffff);
    (now >> 32).saturating_sub(moment >> 32) >= frames && tenths * 100 >= ms
}

/// The memory modules' size in bytes, from `GetPhysicallyInstalledSystemMemory`; where the
/// firmware does not say, the part of it the system has for programs.
pub(crate) fn installed_ram() -> u64 {
    static INSTALLED: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *INSTALLED.get_or_init(|| {
        let mut kib = 0u64;
        // SAFETY: a plain query that fills in one number.
        let ok = unsafe {
            windows_sys::Win32::System::SystemInformation::GetPhysicallyInstalledSystemMemory(
                &mut kib,
            )
        } != 0;
        if ok {
            kib << 10
        } else {
            memory_status().map_or(0, |m| m.ullTotalPhys)
        }
    })
}

/// What `GlobalMemoryStatusEx` says of the PC's memory.
fn memory_status() -> Option<windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: plain data the call fills in.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: a sized structure.
    let ok = unsafe { GlobalMemoryStatusEx(&mut m) } != 0;
    ok.then_some(m)
}

/// Available physical RAM on the host in bytes.
pub(crate) fn available_physical_ram() -> Option<u64> {
    memory_status().map(|m| m.ullAvailPhys)
}

/// Effective idle timeout (in milliseconds) for system-RAM caches (loose
/// shadows), scaled down
/// when free physical RAM is low. Never returns less than 2,000 ms.
pub(crate) fn ram_idle_ms(avail_phys: Option<u64>) -> u64 {
    const GIB: u64 = 1024 * 1024 * 1024;
    let normal_ms: u64 = 10_000;
    let moderate_ms: u64 = 5_000;
    const HIGH_MS: u64 = 2_000;
    let Some(avail) = avail_phys else {
        return normal_ms;
    };
    if avail < 2 * GIB {
        HIGH_MS
    } else if avail < 4 * GIB {
        moderate_ms
    } else {
        normal_ms
    }
}

/// The least free physical RAM, in MiB, for making new host copies
/// (`TEMPO_HOST_RAM_FLOOR_MB`, default 768; `0` turns the gate off).
/// Ported from Kelvaroq's 0091 host RAM floor: a run there died
/// `E_OUTOFMEMORY` with commit still showing 1,682 MB free but only
/// 147 MB of RAM resident — commit charge is not the resource that ran
/// out.
fn host_ram_floor_mb() -> u64 {
    static FLOOR: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *FLOOR.get_or_init(|| {
        host_ram_floor_from(std::env::var("TEMPO_HOST_RAM_FLOOR_MB").ok().as_deref())
    })
}

/// `TEMPO_HOST_RAM_FLOOR_MB`'s value: the megabyte count it parses to
/// (default 768, junk reads as the default).
fn host_ram_floor_from(value: Option<&str>) -> u64 {
    value
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(768)
        .min(1 << 26)
}

/// Whether new host copies may be made with `avail` bytes of free
/// physical RAM: always when the floor is off or RAM could not be asked
/// (an unanswerable host counts as room, as in Kelvaroq's gate).
fn host_ram_ok_for(avail: Option<u64>, floor_mb: u64) -> bool {
    floor_mb == 0 || avail.is_none_or(|a| (a >> 20) >= floor_mb)
}

/// Whether a new host copy may be made now: [`host_ram_ok_for`] at the
/// run's floor and the RAM available at this moment. Consulted only
/// where a copy is *optional* (a card-side shadow copy): paths that
/// return host memory (uploads) are never gated on it.
pub(crate) fn host_ram_ok() -> bool {
    host_ram_ok_for(available_physical_ram(), host_ram_floor_mb())
}

#[cfg(test)]
mod host_ram_floor_tests {
    use super::*;

    #[test]
    fn the_ram_floor_is_a_megabyte_count_with_a_sane_default() {
        assert_eq!(host_ram_floor_from(None), 768);
        assert_eq!(host_ram_floor_from(Some("512")), 512);
        assert_eq!(host_ram_floor_from(Some(" 0 ")), 0);
        assert_eq!(host_ram_floor_from(Some("soon")), 768);
    }

    #[test]
    fn the_measured_death_state_is_not_room() {
        // 147 MiB resident free with a 768 MiB floor: no new host copies.
        assert!(!host_ram_ok_for(Some(147 << 20), 768));
        assert!(host_ram_ok_for(Some(768 << 20), 768));
        assert!(!host_ram_ok_for(Some((768 << 20) - (1 << 20)), 768));
    }

    #[test]
    fn unknown_ram_and_a_zero_floor_count_as_room() {
        assert!(host_ram_ok_for(None, 768));
        assert!(host_ram_ok_for(Some(0), 0));
        assert!(host_ram_ok_for(None, 0));
    }
}

/// How many references are held on a host object (its COM count): ours
/// all, since the host's views and commands hold none. A buffer or texture
/// with one is held by its owner alone: no descriptor slot keeps it
/// (`HostHeap::kept`) and no list (`HostList::keep`).
pub(crate) fn references(object: &impl Interface) -> u32 {
    type Method = unsafe extern "system" fn(*mut std::ffi::c_void) -> u32;
    let raw = object.as_raw();
    // SAFETY: a live COM object, whose first three methods are those of
    // `IUnknown` (query, add a reference, release one); the pair leaves the
    // count as it was, and the release returns it. The first is not called.
    unsafe {
        let methods = *raw.cast::<*const [Method; 3]>();
        ((*methods)[1])(raw);
        ((*methods)[2])(raw)
    }
}

/// Once a second, before a submission starts: lets go of what nothing
/// names any more (copies of windows of title memory).
fn sweep() {
    tick();
    // Staged views, every few frames (`crate::descriptor::stage`).
    crate::descriptor::stage::sweep();
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = now_ms();
    let last = LAST.load(Ordering::Relaxed);
    if now < last + 1000
        || LAST
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
    {
        return;
    }
    crate::pipeline::save_lists_soon();
    crate::shadow::let_go_idle();
}

/// The number of the last submission finished (waited for, or landed).
pub(crate) fn finished() -> u64 {
    FINISHED.load(Ordering::Acquire)
}

/// The number of the last submission started.
pub(crate) fn started() -> u64 {
    STARTED.load(Ordering::Acquire)
}

/// `TEMPO_NOTE_BUFFERS=1`: whether host objects of 1 MiB or more are
/// logged as they are made and as they go ([`note_buffer`], [`note_texture`]).
fn notes_on() -> bool {
    tempo_switch::flag!("TEMPO_NOTE_BUFFERS")
}

/// `TEMPO_NOTE_BUFFERS=1`: a log line for each host buffer of 1 MiB or
/// more as it is made (what it is for, its size, its address on the card),
/// and one as the host destroys it ([`Gone`]), to name the objects whose
/// memory a fault report's address lay in: the report lists every range
/// that ever held the address, with the times it was bound and unbound.
pub(crate) fn note_buffer(what: &'static str, buffer: &ID3D12Resource, size: u64) {
    if size < (1 << 20) || !notes_on() {
        return;
    }
    // SAFETY: a plain query of a buffer.
    let at = unsafe { buffer.GetGPUVirtualAddress() };
    tracing::debug!(
        what,
        size,
        at = format_args!("{at:#x}"),
        "noted host objects: a buffer made"
    );
    Gone::attach(buffer, what, format!("size={size} at={at:#x}"));
}

/// `TEMPO_NOTE_BUFFERS=1`: as [`note_buffer`], for a host texture of 1 MiB
/// or more (by the host's allocation size). D3D12 gives a texture no address
/// on the card: the fault report names its range by the image's size, levels
/// and format, so its line gives those.
pub(crate) fn note_texture(what: &'static str, texture: &ID3D12Resource) {
    if !notes_on() {
        return;
    }
    let Some(host) = host() else { return };
    // SAFETY: plain queries of a live texture and the device.
    let (desc, size) = unsafe {
        let desc = texture.GetDesc();
        (
            desc,
            host.device
                .GetResourceAllocationInfo(0, &[desc])
                .SizeInBytes,
        )
    };
    if size < (1 << 20) {
        return;
    }
    let shape = format!(
        "size={size} {}x{}x{} levels={} format={} flags={:#x}",
        desc.Width, desc.Height, desc.DepthOrArraySize, desc.MipLevels, desc.Format.0, desc.Flags.0
    );
    tracing::debug!(what, "noted host objects: a texture made, {shape}");
    Gone::attach(texture, what, shape);
}

/// What a noted host object was, logged when the host destroys the object:
/// kept as private data of the object, which the host releases when it
/// destroys it, after it gave back the object's memory (vkd3d-proton
/// `d3d12_resource_destroy`, as D3D12 does). A minimal COM object: its first
/// field is the table of `IUnknown`'s three methods.
#[repr(C)]
struct Gone {
    methods: &'static GoneMethods,
    refs: AtomicU32,
    what: &'static str,
    shape: String,
    /// The object, as [`LET_GO`] has it.
    #[cfg(feature = "diagnostics")]
    object: usize,
}

#[repr(C)]
struct GoneMethods {
    query: unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *const windows::core::GUID,
        *mut *mut std::ffi::c_void,
    ) -> windows::core::HRESULT,
    add_ref: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
    release: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
}

/// The key of [`Gone`] in an object's private data.
const GONE_KEY: windows::core::GUID =
    windows::core::GUID::from_u128(0x5d1c_7a3e_9b42_4f0e_8c61_2a7d_e3b9_0f14);

static GONE_METHODS: GoneMethods = GoneMethods {
    query: Gone::query,
    add_ref: Gone::add_ref,
    release: Gone::release,
};

impl Gone {
    /// Gives `object` a [`Gone`] that logs `what` and `shape` when the host
    /// destroys it.
    fn attach(object: &ID3D12Resource, what: &'static str, shape: String) {
        Gone::attach_as(object, &GONE_KEY, what, shape);
    }

    /// [`Gone::attach`] under `key`: an object has one `Gone` for each key.
    fn attach_as(
        object: &ID3D12Resource,
        key: &windows::core::GUID,
        what: &'static str,
        shape: String,
    ) {
        let gone = Box::into_raw(Box::new(Gone {
            methods: &GONE_METHODS,
            refs: AtomicU32::new(1),
            what,
            shape,
            #[cfg(feature = "diagnostics")]
            object: object.as_raw() as usize,
        }));
        // SAFETY: a COM object of ours, its first field its method table;
        // the `IUnknown` made here owns the reference it was made with.
        let unknown = unsafe { windows::core::IUnknown::from_raw(gone.cast()) };
        // SAFETY: a plain call on a live object; the host takes a reference
        // of its own.
        if let Err(e) = unsafe { object.SetPrivateDataInterface(key, &unknown) } {
            tracing::warn!(error = %e, what, "noted host objects: one takes no private data; its end is not said");
        }
    }

    unsafe extern "system" fn query(
        this: *mut std::ffi::c_void,
        iid: *const windows::core::GUID,
        out: *mut *mut std::ffi::c_void,
    ) -> windows::core::HRESULT {
        if out.is_null() {
            return windows::Win32::Foundation::E_POINTER;
        }
        // SAFETY: the caller passes an interface id and a place for the answer.
        unsafe {
            if !iid.is_null() && *iid == windows::core::IUnknown::IID {
                Gone::add_ref(this);
                *out = this;
                return windows::Win32::Foundation::S_OK;
            }
            *out = std::ptr::null_mut();
        }
        windows::Win32::Foundation::E_NOINTERFACE
    }

    unsafe extern "system" fn add_ref(this: *mut std::ffi::c_void) -> u32 {
        // SAFETY: a live `Gone`.
        unsafe { &*this.cast::<Gone>() }
            .refs
            .fetch_add(1, Ordering::Relaxed)
            + 1
    }

    unsafe extern "system" fn release(this: *mut std::ffi::c_void) -> u32 {
        // SAFETY: a live `Gone`.
        let left = unsafe { &*this.cast::<Gone>() }
            .refs
            .fetch_sub(1, Ordering::AcqRel)
            - 1;
        if left == 0 {
            // SAFETY: the last reference: made by `Box::into_raw` in `attach`.
            let gone = unsafe { Box::from_raw(this.cast::<Gone>()) };
            #[cfg(feature = "diagnostics")]
            if gone.what == crate::shows::WHAT {
                crate::shows::gone(gone.object, &gone.shape);
                return left;
            }
            tracing::debug!(
                what = gone.what,
                "noted host objects: one gone, {}",
                gone.shape
            );
            #[cfg(feature = "diagnostics")]
            if gone.what == LET_GO_WHAT {
                let mut let_go = LET_GO.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(map) = let_go.as_mut() {
                    map.remove(&gone.object);
                    LET_GO_N.store(map.len(), Ordering::Relaxed);
                }
            }
        }
        left
    }
}

/// The key of `crate::shows`'s [`Gone`] in an object's private data.
#[cfg(feature = "diagnostics")]
const SHOWN_KEY: windows::core::GUID =
    windows::core::GUID::from_u128(0x5d1c_7a3e_9b42_4f0e_8c61_2a7d_e3b9_0f16);

/// Diagnostics (`crate::shows`): `object`, written into a descriptor for
/// the first time, tells that record its end, with `shape`.
#[cfg(feature = "diagnostics")]
pub(crate) fn watch_shown(object: &ID3D12Resource, shape: String) {
    Gone::attach_as(object, &SHOWN_KEY, crate::shows::WHAT, shape);
}

/// Diagnostics: the host textures a freed slot's host slot showed when it
/// was made null with the slot still held back from the title's pool
/// (`crate::descriptor::host`, `HostHeap::make_from`; `crate::slotfree`),
/// by the object's address with what was said of it, from that null until
/// the host destroys the texture ([`Gone`] under [`LET_GO_KEY`]). A card
/// fault's dump has named destroyed textures of the sizes such nulls let
/// go, read by a program half a minute after: the lines say whether the
/// null is what ends the texture (who else holds it then), when the host
/// destroys it, and whether a slot is made of it again in between
/// ([`shown_after_let_go`]); named objects carry the null in their name,
/// so a dump says whether its texture is one of these.
#[cfg(feature = "diagnostics")]
static LET_GO: Mutex<Option<FastMap<usize, String>>> = Mutex::new(None);
#[cfg(feature = "diagnostics")]
static LET_GO_N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(feature = "diagnostics")]
const LET_GO_WHAT: &str = "a texture let go at a held slot's null";
/// The key of [`LET_GO`]'s [`Gone`] in a texture's private data.
#[cfg(feature = "diagnostics")]
const LET_GO_KEY: windows::core::GUID =
    windows::core::GUID::from_u128(0x5d1c_7a3e_9b42_4f0e_8c61_2a7d_e3b9_0f15);

/// Diagnostics ([`LET_GO`]): the host slot `slot` of the title slot at
/// `handle` is made null while the title's pool has not the slot back, and
/// lets go of `texture`, which it showed (the caller holds `texture` by a
/// reference of its own beside the slot's). `others`: the other slots of
/// the heap that keep the texture, how many and the first of them; asked
/// only when something beside the slot holds it, and at most
/// [`LET_GO_LOOKS`] times a frame (it walks the heap's slots).
#[cfg(feature = "diagnostics")]
pub(crate) fn let_go_at_null(
    texture: &ID3D12Resource,
    slot: u32,
    handle: u64,
    showed: &str,
    others: impl FnOnce() -> (usize, Vec<u32>),
) {
    /// The walks of the heap a frame, and the lines since the start.
    const LET_GO_LOOKS: u64 = 8;
    const LET_GO_SAID: u64 = 4000;
    static LOOKS: Mutex<(u64, u64)> = Mutex::new((u64::MAX, 0));
    static SAID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let raw = texture.as_raw() as usize;
    let frame = crate::frame::current();
    // (The slot's reference and the caller's.)
    let beside = references(texture).saturating_sub(2);
    // SAFETY: a plain query of a live texture.
    let d = unsafe { texture.GetDesc() };
    let shape = format!(
        "{}x{}x{} levels={} format={} flags={:#x}",
        d.Width, d.Height, d.DepthOrArraySize, d.MipLevels, d.Format.0, d.Flags.0
    );
    let slots = if beside == 0 {
        "none looked for".to_string()
    } else {
        let look = {
            let mut looks = LOOKS.lock().unwrap_or_else(|e| e.into_inner());
            if looks.0 != frame {
                *looks = (frame, 0);
            }
            looks.1 += 1;
            looks.1 <= LET_GO_LOOKS
        };
        if look {
            let (n, first) = others();
            format!("{n} {first:?}")
        } else {
            "not looked for (the frame's walks are spent)".to_string()
        }
    };
    let said = format!(
        "slot {slot} at {handle:#x}, frame {frame}, {shape}, object {raw:#x}; it showed {showed}; references beside the slot's {beside} (other slots of the heap, lists, staged views, the texture's owner); other slots that keep it: {slots}"
    );
    let first = {
        let mut let_go = LET_GO.lock().unwrap_or_else(|e| e.into_inner());
        let map = let_go.get_or_insert_with(Default::default);
        let first = map.insert(raw, said.clone()).is_none();
        LET_GO_N.store(map.len(), Ordering::Relaxed);
        first
    };
    if SAID.fetch_add(1, Ordering::Relaxed) < LET_GO_SAID {
        tracing::trace!(
            "freed view slots: a held slot's null lets go of a host texture{}: {said}",
            if first {
                ""
            } else {
                " (let go by another such null before)"
            }
        );
    }
    if first {
        name(texture, || {
            format!("let go at null: slot {slot} frame {frame} {shape}")
        });
        Gone::attach_as(texture, &LET_GO_KEY, LET_GO_WHAT, said);
    }
}

/// Diagnostics ([`LET_GO`]): host slot `slot` is made of `texture`; said
/// if a held slot's null let go of that texture and the host has not
/// destroyed it since.
#[cfg(feature = "diagnostics")]
pub(crate) fn shown_after_let_go(texture: &ID3D12Resource, slot: u32, by: &str) {
    if LET_GO_N.load(Ordering::Relaxed) == 0 {
        return;
    }
    static SAID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let let_go = LET_GO.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(said) = let_go
        .as_ref()
        .and_then(|map| map.get(&(texture.as_raw() as usize)))
        && SAID.fetch_add(1, Ordering::Relaxed) < 400
    {
        tracing::debug!(
            "freed view slots: slot {slot} is made ({by}) of a host texture a held slot's null let go of (frame {}): {said}",
            crate::frame::current()
        );
    }
}

/// Drops `object` once every submission running now has finished: at once
/// if none is.
pub(crate) fn retire<T: 'static>(object: T) {
    // bandaid (`crate::behind`): submissions the title made and the host has not begun
    // get the next numbers; their lists may name the object.
    let started = STARTED.load(Ordering::Acquire) + crate::behind::queued();
    if started <= FINISHED.load(Ordering::Acquire) {
        RETIREMENTS[0].fetch_add(1, Ordering::Relaxed);
        drop(object);
        return;
    }
    RETIREMENTS[1].fetch_add(1, Ordering::Relaxed);
    RETIRED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((started, Retired(Box::new(object))));
}

/// Drops `object` once submission `number` has finished (bandaid, `crate::heapfeed`'s sends ahead: an
/// upload buffer a copy-queue list names that went out between submissions, so that [`retire`], which
/// drops at once when none is running, would drop it under the list).
pub(crate) fn retire_at<T: 'static>(number: u64, object: T) {
    RETIREMENTS[1].fetch_add(1, Ordering::Relaxed);
    RETIRED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((number, Retired(Box::new(object))));
}

/// Drops what waited for submissions up to `finished`.
fn bury(finished: u64) {
    let done: Vec<(u64, Retired)> = {
        let mut retired = RETIRED.lock().unwrap_or_else(|e| e.into_inner());
        if retired.is_empty() {
            return;
        }
        let (done, keep) = std::mem::take(&mut *retired)
            .into_iter()
            .partition(|(at, _)| *at <= finished);
        *retired = keep;
        done
    };
    drop(done);
}

/// Objects [`retire`] dropped at once (no submission was running) and
/// kept until a running submission finished, since the start.
static RETIREMENTS: [std::sync::atomic::AtomicU64; 2] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// What the layer did to the host's objects lately, newest last (sweeps
/// that let host copies go, pipeline creations and trims): said
/// once when the host device is removed ([`log_removal_context`]), with
/// what the submitting thread and the pipeline workers were doing at that
/// moment. A device the driver removes "internally" names no command, and
/// the pass that happens to notice first names only the view it was at:
/// the three such losses, in three runs, each came within 5 ms of a
/// pipeline creation that no line of the log tied to them.
static TRAIL: Mutex<std::collections::VecDeque<(u64, u32, String)>> =
    Mutex::new(std::collections::VecDeque::new());
/// The entries kept.
const TRAIL_MOST: usize = 96;

/// Microseconds since the first call.
pub(crate) fn now_us() -> u64 {
    static EPOCH: OnceLock<std::time::Instant> = OnceLock::new();
    EPOCH
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_micros() as u64
}

/// The calling thread, as the log's other lines name threads.
pub(crate) fn thread_id() -> u32 {
    // SAFETY: a plain query.
    unsafe { windows::Win32::System::Threading::GetCurrentThreadId() }
}

/// Notes something done to the host's objects ([`TRAIL`]).
pub(crate) fn trail(what: impl FnOnce() -> String) {
    let entry = (now_us(), thread_id(), what());
    let mut trail = TRAIL.lock().unwrap_or_else(|e| e.into_inner());
    if trail.len() >= TRAIL_MOST {
        trail.pop_front();
    }
    trail.push_back(entry);
}

/// What the submitting thread is doing (0 nothing: between submissions,
/// 1 preparing one, 2 waiting for the card to run it, 3 copying back what
/// it wrote), the lists of that submission, and since when ([`now_us`]).
static SUBMITTING: [std::sync::atomic::AtomicU64; 3] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 3];

fn submitting(phase: u64, lists: usize) {
    SUBMITTING[1].store(lists as u64, Ordering::Relaxed);
    SUBMITTING[2].store(now_us(), Ordering::Relaxed);
    SUBMITTING[0].store(phase, Ordering::Relaxed);
}

/// What the submitting thread is doing now and for how long (the stall
/// observer's report, `crate::stall::say`).
pub(crate) fn submitting_now() -> String {
    let phase = match SUBMITTING[0].load(Ordering::Relaxed) {
        0 => "between submissions",
        1 => "preparing a submission",
        2 => "waiting for the card to run a submission",
        _ => "copying back what a submission wrote",
    };
    format!(
        "the submitting thread is {phase} (of {} lists) for {:.1} ms",
        SUBMITTING[1].load(Ordering::Relaxed),
        now_us().saturating_sub(SUBMITTING[2].load(Ordering::Relaxed)) as f64 / 1000.0
    )
}

/// What was going on when the host device went: whether a submission was
/// on the card, the pipeline creations running,
/// and the trail.
pub(crate) fn removal_context() -> String {
    use std::fmt::Write;
    let now = now_us();
    let ms = |at: u64| now.saturating_sub(at) as f64 / 1000.0;
    let phase = SUBMITTING[0].load(Ordering::Relaxed);
    // Submissions sent ahead ([`late`]) run on the card whatever the
    // submitting thread is doing.
    let open = STARTED
        .load(Ordering::Relaxed)
        .saturating_sub(FINISHED.load(Ordering::Relaxed));
    let card = match (phase, open) {
        (2, _) => String::new(),
        (_, 0) => " (nothing of ours was running on the card)".to_owned(),
        (_, n) => format!(" ({n} submissions started and not finished)"),
    };
    let phase = match phase {
        0 => "between submissions",
        1 => "preparing a submission",
        2 => "waiting for the card to run a submission",
        _ => "copying back what a submission wrote",
    };
    let mut text = format!(
        "the submitting thread was {phase}{card}, of {} lists, for {:.1} ms; {}; objects let go at once {} and after a running submission {}; submissions started {} finished {}",
        SUBMITTING[1].load(Ordering::Relaxed),
        ms(SUBMITTING[2].load(Ordering::Relaxed)),
        crate::pipeline::removal_note(),
        RETIREMENTS[0].load(Ordering::Relaxed),
        RETIREMENTS[1].load(Ordering::Relaxed),
        STARTED.load(Ordering::Relaxed),
        FINISHED.load(Ordering::Relaxed),
    );
    let trail = TRAIL.lock().unwrap_or_else(|e| e.into_inner());
    let _ = write!(text, "; the last {} things done, newest last:", trail.len());
    for (at, thread, what) in trail.iter() {
        let _ = write!(
            text,
            "\n  {:.1} ms before, thread {thread}: {what}",
            ms(*at)
        );
    }
    text
}

/// Says [`removal_context`] in the log, once: called by whoever finds the
/// host device removed. Then the flights still in the line, with their
/// lists' pipelines (those the relay took out of it to land are said
/// where it finds the removal, [`Host::relay_land`]); not waited for if
/// another thread holds the line.
pub(crate) fn log_removal_context() {
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if SAID.swap(true, Ordering::Relaxed) {
        return;
    }
    tracing::error!("device removal: {}", removal_context());
    let line = match LINE.try_lock() {
        Ok(line) => line,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            tracing::error!(
                "device removal: the line of flights sent ahead was held by another thread; its flights are not said"
            );
            return;
        }
    };
    let flights = flights_of(&line);
    if !flights.is_empty() {
        say_flights(&flights, "in the line at the removal", 0, true);
    }
}

/// Time spent in submissions since the last frame-rate line, in
/// microseconds: preparing them on the CPU (title memory copies, texture
/// detiling), then waiting for the GPU.
static SUBMISSION_US: [std::sync::atomic::AtomicU64; 2] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];

/// After submissions: shader-written ranges compared and copied back into
/// title memory (microseconds, bytes that differed), since the last
/// frame-rate line.
static COPY_BACK: [std::sync::atomic::AtomicU64; 2] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];

/// The card's clock, for the frame line of every run, in microseconds since
/// the last one: how long the card had nothing of ours queued on either
/// host queue; how much of that while the thread that holds the submission
/// lock was working (the card idle behind us: preparing and copying back
/// are done with the card standing); how long that thread stood waiting for
/// the card; how long both host queues had something of ours to run with
/// neither standing at a wait for the other (the card could run both); and
/// per queue how long it stood at a wait for the other ([`card_clock_held`]).
///
/// Every send of lists to a queue is followed by a signal on a fence of the
/// clock's own for that queue ([`Host::card_sent`]). A thread of the clock
/// per queue waits for the newest signal on it and notes the moment the
/// card reached it with nothing newer sent; the next send to that queue
/// ends that queue's idle stretch.
static CARD_CLOCK_US: [std::sync::atomic::AtomicU64; 6] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 6];

/// Of the thread that holds the submission lock: the microseconds it has
/// worked so far (preparing, copying back; not its waits for the card), and
/// since when it works now ([`now_us`] plus one; 0: it does not).
static WORKING: [std::sync::atomic::AtomicU64; 2] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// The thread that holds the submission lock starts (`on`) or stops
/// working; whether it worked until now.
fn working(on: bool) -> bool {
    let now = now_us() + 1;
    let since = WORKING[1].swap(if on { now } else { 0 }, Ordering::Relaxed);
    if since != 0 {
        WORKING[0].fetch_add(now.saturating_sub(since), Ordering::Relaxed);
    }
    since != 0
}

/// [`WORKING`] as of now: microseconds worked so far.
fn worked() -> u64 {
    let since = WORKING[1].load(Ordering::Relaxed);
    let now = if since != 0 {
        (now_us() + 1).saturating_sub(since)
    } else {
        0
    };
    WORKING[0].load(Ordering::Relaxed) + now
}

/// The thread that holds the submission lock stood waiting for the card
/// from `since` until now ([`CARD_CLOCK_US`]).
fn stood(since: std::time::Instant) {
    CARD_CLOCK_US[2].fetch_add(since.elapsed().as_micros() as u64, Ordering::Relaxed);
}

/// What [`CARD_CLOCK_US`] is measured with.
struct CardClock {
    /// A fence per host queue.
    fences: [ID3D12Fence; 2],
    /// The host's own fence per host queue ([`Host::fences`]), which a
    /// queue's wait for the other names.
    host: [ID3D12Fence; 2],
    state: Mutex<ClockState>,
    /// Per queue: a signal was sent.
    sent: [std::sync::Condvar; 2],
    /// Per queue: a wait for the other queue was put on it.
    waits: [std::sync::Condvar; 2],
}

/// [`CardClock`]'s state.
struct ClockState {
    /// Signals sent so far on each queue's fence.
    sent: [u64; 2],
    /// Per queue, since when the card has reached its last signal (`None`
    /// while something sent to it is not run).
    idle: [Option<std::time::Instant>; 2],
    /// While both are idle: since when, and what [`worked`] said then.
    none: Option<(std::time::Instant, u64)>,
    /// Per queue, the waits for the other queue put on it and not yet
    /// watched, oldest first: the signals sent on its fence before the
    /// wait, and the value of the other queue's host fence it waits for.
    waits: [std::collections::VecDeque<(u64, u64)>; 2],
    /// Per queue, while it stands at a wait for the other queue (what was
    /// sent to it before the wait has run, the other has not reached the
    /// wait's value): since when.
    held: [Option<std::time::Instant>; 2],
    /// While both have something sent and not run and neither stands at a
    /// wait for the other: since when.
    both: Option<std::time::Instant>,
}

/// After a change of a queue's idle or held time: starts or ends the
/// stretch in which both queues run something ([`ClockState::both`]).
fn clock_both(state: &mut ClockState) {
    let on = (0..2).all(|q| state.idle[q].is_none() && state.held[q].is_none());
    if on {
        state.both.get_or_insert_with(std::time::Instant::now);
    } else if let Some(since) = state.both.take() {
        CARD_CLOCK_US[3].fetch_add(since.elapsed().as_micros() as u64, Ordering::Relaxed);
    }
}

/// The clock's second thread for host queue `queue`: for each wait for the
/// other queue put on it, in order, notes from when the queue stands at
/// the wait (what was sent before it has run) until the other queue has
/// reached the wait's value.
fn card_clock_held(clock: &'static CardClock, queue: usize) {
    // SAFETY: a plain event of our own.
    let Ok(event) = (unsafe { CreateEventW(None, false, false, None) }) else {
        return;
    };
    let reached = |fence: &ID3D12Fence, value: u64| {
        // SAFETY: a plain query; the fence and this thread's event.
        unsafe {
            if fence.GetCompletedValue() < value && fence.SetEventOnCompletion(value, event).is_ok()
            {
                WaitForSingleObject(event, INFINITE);
            }
        }
    };
    let other = crate::queues::other(queue);
    loop {
        let (before, value) = {
            let mut state = clock.state.lock().unwrap_or_else(|e| e.into_inner());
            let _noted = crate::stall::doing(crate::stall::Doing::Idle, 0);
            loop {
                if let Some(wait) = state.waits[queue].pop_front() {
                    break wait;
                }
                state = clock.waits[queue]
                    .wait(state)
                    .unwrap_or_else(|e| e.into_inner());
            }
        };
        reached(&clock.fences[queue], before);
        // SAFETY: a plain query.
        if unsafe { clock.host[other].GetCompletedValue() } >= value {
            continue;
        }
        {
            let mut state = clock.state.lock().unwrap_or_else(|e| e.into_inner());
            state.held[queue] = Some(std::time::Instant::now());
            clock_both(&mut state);
        }
        reached(&clock.host[other], value);
        let mut state = clock.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(since) = state.held[queue].take() {
            CARD_CLOCK_US[4 + queue]
                .fetch_add(since.elapsed().as_micros() as u64, Ordering::Relaxed);
        }
        clock_both(&mut state);
    }
}

// SAFETY: fences (free-threaded) behind a lock.
unsafe impl Send for CardClock {}
// SAFETY: as above.
unsafe impl Sync for CardClock {}

/// The clock's thread for host queue `queue`: waits for the newest signal
/// sent to it and notes when the card got there with nothing newer behind
/// it.
fn card_clock_watch(clock: &'static CardClock, queue: usize) {
    // SAFETY: a plain event of our own.
    let Ok(event) = (unsafe { CreateEventW(None, false, false, None) }) else {
        return;
    };
    let other = crate::queues::other(queue);
    let mut seen = 0;
    loop {
        let target = {
            let mut state = clock.state.lock().unwrap_or_else(|e| e.into_inner());
            let _noted = crate::stall::doing(crate::stall::Doing::Idle, 0);
            while state.sent[queue] == seen {
                state = clock.sent[queue]
                    .wait(state)
                    .unwrap_or_else(|e| e.into_inner());
            }
            state.sent[queue]
        };
        // SAFETY: the clock's fence and this thread's event.
        unsafe {
            if clock.fences[queue]
                .SetEventOnCompletion(target, event)
                .is_ok()
            {
                WaitForSingleObject(event, INFINITE);
            }
        }
        seen = target;
        let mut state = clock.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.sent[queue] == target && state.idle[queue].is_none() {
            let now = std::time::Instant::now();
            state.idle[queue] = Some(now);
            clock_both(&mut state);
            if state.idle[other].is_some() {
                state.none = Some((now, worked()));
            }
        }
    }
}

/// Presents sent ahead ([`late`]), since the last frame-rate line: how many
/// earlier ones the card had not finished at each, how long the swap
/// chain's `Present` took, and how long after that call the present's own
/// flight landed (the card had copied the frame to the back buffer). For
/// the question of how far the title's frames run ahead of the picture.
#[derive(Default)]
struct PresentsAhead {
    /// Presents in the air by the submission they flew as, and when their
    /// `Present` returned.
    flying: std::collections::VecDeque<(u64, std::time::Instant)>,
    presents: u64,
    /// Earlier presents in the air at a present: summed, the most.
    air: (u64, u64),
    /// `Present` calls, microseconds: summed, the longest.
    call: (u64, u64),
    /// From `Present` returning to the flight landing, microseconds:
    /// landings, summed, the longest.
    land: (u64, u64, u64),
}

static PRESENTS_AHEAD: Mutex<Option<PresentsAhead>> = Mutex::new(None);

fn presents_ahead() -> std::sync::MutexGuard<'static, Option<PresentsAhead>> {
    PRESENTS_AHEAD.lock().unwrap_or_else(|e| e.into_inner())
}

/// A present sent ahead as submission `flown`, with `air` earlier ones not
/// finished, whose `Present` took `call`.
fn present_ahead(flown: u64, air: u64, call: std::time::Duration) {
    let mut p = presents_ahead();
    let p = p.get_or_insert_with(PresentsAhead::default);
    let us = call.as_micros() as u64;
    p.presents += 1;
    p.air = (p.air.0 + air, p.air.1.max(air));
    p.call = (p.call.0 + us, p.call.1.max(us));
    p.flying.push_back((flown, std::time::Instant::now()));
}

/// Submissions up to `last` have landed: the presents among them.
fn presents_landed(last: u64) {
    let mut p = presents_ahead();
    let Some(p) = p.as_mut() else { return };
    while let Some(&(flown, since)) = p.flying.front() {
        if flown > last {
            break;
        }
        p.flying.pop_front();
        let us = since.elapsed().as_micros() as u64;
        p.land = (p.land.0 + 1, p.land.1 + us, p.land.2.max(us));
    }
}

/// For the frame-rate line: [`PresentsAhead`].
fn presents_ahead_line() {
    let mut p = presents_ahead();
    let Some(p) = p.as_mut() else { return };
    if p.presents == 0 {
        return;
    }
    let n = p.presents as f64;
    tracing::debug!(
        "presents sent ahead: {} since the last line; earlier presents the card had not finished at each: {:.2} on \
         average, {} at most; the swap chain's Present call {:.2} ms on average, {:.1} ms the longest; from that call \
         to the present's flight landing {:.1} ms on average, {:.1} ms the longest ({} landed)",
        p.presents,
        p.air.0 as f64 / n,
        p.air.1,
        p.call.0 as f64 / n / 1000.0,
        p.call.1 as f64 / 1000.0,
        if p.land.0 == 0 {
            0.0
        } else {
            p.land.1 as f64 / p.land.0 as f64 / 1000.0
        },
        p.land.2 as f64 / 1000.0,
        p.land.0,
    );
    (p.presents, p.air, p.call, p.land) = (0, (0, 0), (0, 0), (0, 0, 0));
}

/// For the frame-rate line: [`CARD_CLOCK_US`] per frame, `ms` being the
/// frame's time. Returns the card's busy share by this count, in percent.
fn card_clock_line(frames: f64, ms: f64) -> (f64, f64, f64) {
    let [idle, behind, stood, both, graphics, compute] = CARD_CLOCK_US
        .each_ref()
        .map(|c| c.swap(0, Ordering::Relaxed) as f64 / 1000.0 / frames);
    let busy = if ms > 0.0 {
        (100.0 * (1.0 - idle / ms)).clamp(0.0, 100.0)
    } else {
        0.0
    };
    tracing::info!(
        "the card's clock per frame: nothing of ours queued {idle:.1} ms (the card about {:.0}% busy by this count), \
         {behind:.1} ms of that while the submitting thread was working (the card idle behind us), the rest while the title \
         had not submitted; the submitting thread stood waiting for the card {stood:.1} ms; both host queues had \
         something of ours to run, neither standing at a wait for the other, {both:.1} ms; standing at a wait for \
         the other queue: the graphics queue {graphics:.1} ms, the compute queue {compute:.1} ms",
        busy
    );
    (busy, idle, stood)
}

/// Of the preparing: title memory copies (microseconds, bytes), since the
/// last frame-rate line.
pub(crate) static PREPARING: [std::sync::atomic::AtomicU64; 2] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];

/// Host buffers made since the start, as (count, bytes): in the upload heap
/// (staging, list scratch), shared with the processor (host copies of title
/// memory) and the graphics card's own (indirect arguments, twins' copies).
/// For the memory line: against what is alive, they show what was let go.
pub(crate) static MADE: [std::sync::atomic::AtomicU64; 6] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 6];

/// What of that is alive now, for the memory line (`MADE` counts what was
/// ever made: 42,607 upload buffers, 77.9 GB, in five minutes of one run,
/// and nothing said how many were alive): host lists; the lists' scratch
/// chunks and their bytes; of those, the chunks no list holds (kept for the
/// next list, [`Spare`]) and their bytes; chunks taken from those kept
/// instead of made, since the start; and the lists' other upload buffers
/// (texture data copied from buffers, scratch too big for a chunk) and
/// their bytes.
pub(crate) static ALIVE: [std::sync::atomic::AtomicU64; 8] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 8];

/// About host lists, for the memory line: lists made by the host since the
/// start; preludes made (a list's second list, for its prelude or its list
/// behind, made when it first needs one, [`HostList::prelude`]); and, in
/// diagnostics builds, the bytes the process's private memory grew by while
/// lists were being made
/// (what a list costs: host objects with the driver's command memory; 631
/// lists were alive in one run, each with a prelude it may never use).
/// Then the lists alive that were never reset since they were made: the
/// host sides of title lists the title made and has not used (a host list
/// cost 0.68 MB of private memory in one run: 431 MB for the 632 the title
/// makes at its start).
pub(crate) static LISTS: [std::sync::atomic::AtomicU64; 4] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 4];

/// The process's private bytes (around the making of lists).
#[cfg(feature = "diagnostics")]
pub(crate) fn private_bytes() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: our own process and a sized structure.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    c.PagefileUsage as u64
}

/// The process's private memory that is in the PC's physical memory (the
/// performance panel's RAM row). The private bytes are not that on
/// Windows: they count every page committed, touched or not, and whatever
/// else the system charges to the process's commit. Windows reports the
/// private working set in the longer form of the counters
/// (`PROCESS_MEMORY_COUNTERS_EX2`, Windows 10 22H2 on); a system that
/// fills only the short form leaves the field 0, or refuses the longer
/// one, and the private bytes stand in: an older Windows, and Wine, whose
/// private bytes are the anonymous memory resident or swapped out, so the
/// same thing already.
pub(crate) fn private_resident() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    /// `PROCESS_MEMORY_COUNTERS_EX2`: `cb`, the page faults, six sizes
    /// (the working set's and the quotas'), `PagefileUsage`, its peak and
    /// `PrivateUsage`, `PrivateWorkingSetSize`, `SharedCommitUsage`.
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        _page_faults: u32,
        _before: [usize; 6],
        pagefile: usize,
        _between: [usize; 2],
        private_working_set: usize,
        _shared_commit: u64,
    }
    let mut c = Counters {
        cb: size_of::<Counters>() as u32,
        ..Default::default()
    };
    // SAFETY: our own process; the structure begins as the short form does
    // and `cb` says its whole size, which is what the call may fill.
    let filled =
        unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut c).cast(), c.cb) } != 0;
    if filled && c.private_working_set != 0 {
        return c.private_working_set as u64;
    }
    // The short form, which every system fills.
    c = Counters {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: as above; the short form is the structure's beginning, up
    // to the peak of `PagefileUsage`.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut c).cast(), c.cb) };
    c.pagefile as u64
}

/// What the runtime does when the host GPU fails for good: report it like a
/// crash and end the run. The console has no such state, and carrying on
/// draws nothing at seconds per frame.
static ON_FAILURE: OnceLock<fn(&str) -> !> = OnceLock::new();

/// Sets what a host GPU failure does (the runtime's crash report).
pub fn on_failure(report: fn(&str) -> !) {
    let _ = ON_FAILURE.set(report);
}

/// What the runtime prints with the diagnostics report, after the GPU side's
/// lines (`tempo-hle`: the storage module's counts, the settings
/// manager's update), in the order they were added.
static ON_REPORT: Mutex<Vec<fn()>> = Mutex::new(Vec::new());

/// Adds to what the runtime prints with each diagnostics report.
pub fn on_report(report: fn()) {
    ON_REPORT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(report);
}

/// What the runtime prints with each report in every build, release too
/// (`tempo-hle` gameinput's line).
static ON_EVERY_REPORT: OnceLock<fn()> = OnceLock::new();

/// Sets what the runtime prints with each report, in every build.
pub fn on_every_report(report: fn()) {
    let _ = ON_EVERY_REPORT.set(report);
}

/// What else reports with each second's lines ([`each_second`]).
static EACH_SECOND: Mutex<Vec<fn(f64)>> = Mutex::new(Vec::new());

/// Has `report` called with each second's lines of the log, with how many
/// frames it is about.
pub fn each_second(report: fn(f64)) {
    EACH_SECOND
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(report);
}

/// What each of the layer's threads that does a frame's work beside the
/// title's threads calls first (`tempo-hle`'s placement: binds it where
/// the title's threads run).
static ON_FRAME_THREAD: OnceLock<fn()> = OnceLock::new();
/// bandaid: who says how many translating threads this host gets (`crate::defer`), with the line for the log.
static DEFER_WORKERS: OnceLock<fn() -> Option<(usize, String)>> = OnceLock::new();

/// bandaid: sets the function that decides the count of `crate::defer`'s translating threads from the host's
/// processors (the HLE's thread placement knows them). Without one, or where it says none, the count is the
/// default it was.
pub fn on_defer_workers(plan: fn() -> Option<(usize, String)>) {
    let _ = DEFER_WORKERS.set(plan);
}

/// bandaid: the count of translating threads for this host and how it was come by, if anything says.
pub(crate) fn defer_workers() -> Option<(usize, String)> {
    DEFER_WORKERS.get().and_then(|plan| plan())
}

/// Sets what each of the layer's frame threads calls first.
pub fn on_frame_thread(start: fn()) {
    let _ = ON_FRAME_THREAD.set(start);
}

/// Called first by each of the layer's frame threads: the relay, its
/// helper and the lander, the memory value watcher, the shadow refresh
/// workers, the texture thread, the frame pacer. The layer's other
/// threads (pipeline compiles, writers, watchers, the window) do not call
/// it.
/// bandaid, `TEMPO_MIRROR_AHEAD=1` (off by default): the slots a submission's texture drain makes (in a heavy
/// scene: 2.4 ms of the submitting thread a frame in burst frames, 0.4 in others) are made on a helper thread
/// of their own, in the same order, while the submitting thread goes on with the submission's other sends (taken
/// buffers, the fed heap, tile mappings); the submitting thread waits for them before the submission's card work and
/// lists go to a queue. Counted: jobs made ahead, the submitting thread's ms waiting for them.
pub(crate) mod mirror_ahead {
    use std::sync::{Arc, Condvar, Mutex, OnceLock};

    pub(crate) fn on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| {
            let on = tempo_switch::flag!("TEMPO_MIRROR_AHEAD");
            if on {
                tracing::info!("submission: the texture drain's slots made on a helper while the submission's other sends go on (TEMPO_MIRROR_AHEAD=1)");
            }
            on
        })
    }

    struct Job(Box<dyn FnOnce()>);
    // SAFETY: the work is the drain's slot making, which other threads already do (`crate::slotfree`, `crate::rt`);
    // its objects (host textures, records) are shared by reference counts and locks.
    unsafe impl Send for Job {}

    type Done = Arc<(Mutex<bool>, Condvar)>;

    thread_local! {
        static JOBS: std::cell::RefCell<Vec<Job>> = const { std::cell::RefCell::new(Vec::new()) };
        static WAIT: std::cell::RefCell<Option<Done>> = const { std::cell::RefCell::new(None) };
    }

    static LINE: OnceLock<std::sync::mpsc::Sender<(Vec<Job>, Done)>> = OnceLock::new();
    /// Jobs made ahead, joins that waited, their ns.
    pub(crate) static N: [std::sync::atomic::AtomicU64; 3] =
        [const { std::sync::atomic::AtomicU64::new(0) }; 3];

    pub(crate) fn push(f: impl FnOnce() + 'static) {
        JOBS.with_borrow_mut(|j| j.push(Job(Box::new(f))));
    }

    /// The jobs pushed so far go to the helper.
    pub(crate) fn start() {
        let jobs = JOBS.with_borrow_mut(std::mem::take);
        if jobs.is_empty() {
            return;
        }
        N[0].fetch_add(jobs.len() as u64, std::sync::atomic::Ordering::Relaxed);
        let line = LINE.get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel::<(Vec<Job>, Done)>();
            let _ = std::thread::Builder::new()
                .name("tempo-mirror-ahead".into())
                .spawn(move || {
                    while let Ok((jobs, done)) = rx.recv() {
                        for job in jobs {
                            (job.0)();
                        }
                        *done.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
                        done.1.notify_all();
                    }
                });
            tx
        });
        let done: Done = Arc::new((Mutex::new(false), Condvar::new()));
        if let Err(std::sync::mpsc::SendError((jobs, _))) = line.send((jobs, done.clone())) {
            for job in jobs {
                (job.0)();
            }
            return;
        }
        WAIT.with_borrow_mut(|w| *w = Some(done));
    }

    /// Waits for the jobs started on this thread (none: nothing).
    pub(crate) fn join() {
        let Some(done) = WAIT.with_borrow_mut(Option::take) else {
            return;
        };
        let began = std::time::Instant::now();
        let mut d = done.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut waited = false;
        while !*d {
            waited = true;
            d = done.1.wait(d).unwrap_or_else(|e| e.into_inner());
        }
        if waited {
            N[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            N[2].fetch_add(
                began.elapsed().as_nanos() as u64,
                std::sync::atomic::Ordering::Relaxed,
            );
        }
    }

    /// The line, with the frame line.
    pub(crate) fn report(frames: f64) {
        if !on() || frames <= 0.0 {
            return;
        }
        let v: Vec<f64> = N
            .iter()
            .map(|n| n.swap(0, std::sync::atomic::Ordering::Relaxed) as f64)
            .collect();
        tracing::info!(
            "bandaid mirror ahead (TEMPO_MIRROR_AHEAD=1), a frame: {:.1} slot makings on the helper, {:.2} joins that waited, {:.3} ms waited",
            v[0] / frames,
            v[1] / frames,
            v[2] / 1e6 / frames
        );
    }
}

pub(crate) fn frame_thread() {
    // bandaid (`TEMPO_CORES=spill`): of the layer's frame threads only the chain's are bound.
    if (crate::front::spill_on() || crate::front::slow_first()) && !crate::front::chain_named() {
        // (`TEMPO_XLATE_PLACE=slow-first`: those prefer the slow class.)
        crate::front::prefer_slow();
        return;
    }
    if let Some(start) = ON_FRAME_THREAD.get() {
        start();
    }
}

/// Ends the run on a host GPU failure: what failed, the removal reason and
/// the debug layer's first error, if any (`TEMPO_D3D12_DEBUG=1` names
/// the command, on a D3D12 that has the layer).
pub(crate) fn fail(what: std::fmt::Arguments) -> ! {
    let mut text = what.to_string();
    let mut removed = false;
    if let Some(host) = host() {
        // SAFETY: a plain query.
        if let Err(e) = unsafe { host.device.GetDeviceRemovedReason() } {
            removed = true;
            text.push_str(&format!("; device removed: {e}"));
            // A thread that copies, uploads or signals can find the removal
            // before a submission does: the fault's address and the lists'
            // progress are collected here too, unless a submission's failure
            // already has them (`Host::removal_data`: once in a run).
            text.push_str(&host.removal_data(&[]));
            log_removal_context();
        }
        match host.log_messages() {
            Some(first) => text.push_str(&format!("; debug layer: {first}")),
            None if host.messages.is_none() => text.push_str(
                "; no debug layer messages (TEMPO_D3D12_DEBUG=1, where the D3D12 has the layer; \
                 vkd3d-proton has none, and reports a fault in its own log with VKD3D_CONFIG=fault and \
                 VKD3D_DEBUG=err)",
            ),
            None => {}
        }
    }
    tracing::error!("{text}");
    // The card driver's dump of the fault, if Aftermath is on: written by
    // a thread of the driver's, which the end of the process would cut off.
    #[cfg(feature = "aftermath")]
    if removed {
        crate::aftermath::wait_dump();
    }
    // vkd3d-proton marks the device removed before it writes its fault
    // report (up to 5 s to see the loss, 1 s for the driver's report: its
    // `device.c`, `d3d12_device_report_fault`); ending the process at once
    // would cut the report off.
    if removed && let Some(config) = vkd3d_reports_faults() {
        tracing::error!(
            "device removal: the process ends in 6 s, after vkd3d-proton's fault report (VKD3D_CONFIG={config})"
        );
        std::thread::sleep(std::time::Duration::from_secs(6));
    }
    match ON_FAILURE.get() {
        Some(report) => report(&text),
        None => std::process::abort(),
    }
}

/// `VKD3D_CONFIG`, if it asks vkd3d-proton for its fault report or its
/// breadcrumbs (`fault`, `breadcrumbs`, `breadcrumbs_sync`,
/// `breadcrumbs_trace`: whole names between commas or semicolons, as it
/// reads them).
fn vkd3d_reports_faults() -> Option<String> {
    let config = std::env::var("VKD3D_CONFIG").ok()?;
    config
        .split([',', ';'])
        .any(|o| {
            o == "fault"
                || o == "breadcrumbs"
                || o == "breadcrumbs_sync"
                || o == "breadcrumbs_trace"
        })
        .then_some(config)
}

/// The host GPU, created on first use; `None` without one (a run then
/// behaves as before: nothing executes).
pub(crate) fn host() -> Option<&'static Host> {
    static HOST: OnceLock<Option<Host>> = OnceLock::new();
    HOST.get_or_init(|| match create() {
        Ok(host) => Some(host),
        Err(e) => {
            tracing::error!(error = %e, "host device: no D3D12 device; command lists will not run");
            None
        }
    })
    .as_ref()
}

fn create() -> windows::core::Result<Host> {
    // Before the device: vkd3d-proton reads its options when it is made.
    crate::pipeline::prepare_host();
    // And PIX's capture libraries hook its making.
    crate::pix::load();
    // And NVIDIA's Aftermath takes no device made before it was enabled.
    #[cfg(feature = "aftermath")]
    crate::aftermath::enable();
    // And NVIDIA's driver applies this program's profile to the process,
    // which has the shader heap setting from here on.
    crate::nvprofile::apply();
    // And Streamline (DLSS, Reflex) on an NVIDIA card: it is there before
    // the device and what is made on it.
    crate::vendor::at_adapter(host_adapter_luid());
    tracing::info!(
        on = crate::native::on(),
        "native recording: on by default on an NVIDIA card (TEMPO_NATIVE, the native_renderer option)"
    );
    let streamline = crate::streamline::load();
    // SAFETY: plain D3D12 object creation with valid descriptions.
    unsafe {
        // The debug layer under its switch, in every build: a fault that
        // shows only at a release build's frame times is looked for there.
        let debug = tempo_switch::flag!("TEMPO_D3D12_DEBUG");
        if debug {
            let mut layer: Option<ID3D12Debug> = None;
            match D3D12GetDebugInterface(&mut layer) {
                Ok(()) => layer.iter().for_each(|l| l.EnableDebugLayer()),
                Err(e) => {
                    tracing::warn!(error = %e, "D3D12 debug layer: not available (TEMPO_D3D12_DEBUG)")
                }
            }
            // GPU-based validation (`TEMPO_D3D12_GBV`): out-of-range
            // descriptor heap indices and the like become messages naming
            // the command instead of page faults. Without state tracking
            // (directly indexed textures are not transitioned).
            if tempo_switch::flag!("TEMPO_D3D12_GBV")
                && let Some(l) = &layer
            {
                if let Ok(d1) = l.cast::<ID3D12Debug1>() {
                    d1.SetEnableGPUBasedValidation(true);
                }
                if let Ok(d2) = l.cast::<ID3D12Debug2>() {
                    d2.SetGPUBasedValidationFlags(
                        D3D12_GPU_BASED_VALIDATION_FLAGS_DISABLE_STATE_TRACKING,
                    );
                }
                tracing::debug!("D3D12 debug layer: GPU-based validation on (TEMPO_D3D12_GBV)");
            }
        }
        // Device-removed data (the command that faulted, the faulting
        // address), read when the device is removed.
        if dred_on() {
            let mut dred: Option<ID3D12DeviceRemovedExtendedDataSettings> = None;
            if D3D12GetDebugInterface(&mut dred).is_ok()
                && let Some(dred) = dred
            {
                dred.SetAutoBreadcrumbsEnablement(D3D12_DRED_ENABLEMENT_FORCED_ON);
                dred.SetPageFaultEnablement(D3D12_DRED_ENABLEMENT_FORCED_ON);
            }
        }
        // The card: the default one, or a discrete card beside an integrated
        // default (`host_device`, from larp-dilih).
        let device = host_device()?;
        // Its proxy of Streamline's, for the graphics queue below.
        let proxy = streamline.and_then(|streamline| streamline.device_made(&device));
        // Before anything else has a static sampler.
        crate::pipeline::samplers::prime(&device);
        #[cfg(feature = "aftermath")]
        crate::aftermath::initialize(&device);
        enhanced_barriers(&device)?;
        // bandaid (`TEMPO_D3D12_BACKGROUND=1` leaves the runtime's background work on; after darner's `DARNER_D3D12_BACKGROUND`, its
        // `darner-gpu` `host.rs`): the runtime's background work is switched off for this run, to tell whether
        // the "D3D Background Thread"s' bursts under deferral (30 to 150 ms of processor a frame) are the driver
        // compiling shaders again or the freeing of objects.
        if !tempo_switch::flag!("TEMPO_D3D12_BACKGROUND")
            && let Ok(device6) = device.cast::<ID3D12Device6>()
        {
            let set = device6.SetBackgroundProcessingMode(
                D3D12_BACKGROUND_PROCESSING_MODE_DISABLE_BACKGROUND_WORK,
                D3D12_MEASUREMENTS_ACTION_KEEP_ALL,
                None,
                None,
            );
            tracing::info!(
                ok = set.is_ok(),
                "the host's background shader work is switched off (TEMPO_D3D12_BACKGROUND=0)"
            );
        }
        // The runtime's background work (the driver compiling shaders again
        // on the "D3D Background Thread"s, for minutes after pipelines were
        // made or loaded) is left as it is: while those threads ran, the
        // same shot took 1,000-1,200 ms a frame, and 830-950 ms from the
        // moment they stopped (one run), but whether
        // the card is slower with the shaders it then keeps is not known.
        // the widest wave the GPU runs: 32 (NVIDIA) gets console wave64 compute programs whose
        // cross-lane code stays in 32-lane halves translated for waves of 32
        let mut o1 = D3D12_FEATURE_DATA_D3D12_OPTIONS1::default();
        if device
            .CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS1,
                (&raw mut o1).cast(),
                size_of_val(&o1) as u32,
            )
            .is_ok()
        {
            tracing::info!(
                min = o1.WaveLaneCountMin,
                max = o1.WaveLaneCountMax,
                "host device: wave lanes"
            );
            tempo_shader::emit::set_host_max_wave(o1.WaveLaneCountMax);
            let sizes = o1.WaveLaneCountMin..=o1.WaveLaneCountMax;
            WAVES_OF_32.store(sizes.contains(&32), Ordering::Relaxed);
        }
        let messages = debug
            .then(|| device.cast::<ID3D12InfoQueue>().ok())
            .flatten();
        // bandaid (`crate::front`): the card scheduler's class of the process is logged (and asked for with
        // TEMPO_GPU_CLASS); with TEMPO_GPU_PRIORITY=high the three queues are made at high priority, and one the
        // device refuses so is made as without the switch.
        crate::front::start();
        let priority = crate::front::queue_priority();
        let make_queue = |device: &ID3D12Device,
                          kind: D3D12_COMMAND_LIST_TYPE|
         -> windows::core::Result<ID3D12CommandQueue> {
            let plain = D3D12_COMMAND_QUEUE_DESC {
                Type: kind,
                ..Default::default()
            };
            if priority == 0 {
                return device.CreateCommandQueue(&plain);
            }
            match device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Priority: priority,
                ..plain
            }) {
                Ok(queue) => {
                    tracing::info!(
                        "host device: a queue of type {} made at priority {priority} (TEMPO_GPU_PRIORITY)",
                        kind.0
                    );
                    Ok(queue)
                }
                Err(e) => {
                    tracing::warn!(error = %e, "host device: no queue of type {} at priority {priority} (TEMPO_GPU_PRIORITY): made at normal priority", kind.0);
                    device.CreateCommandQueue(&plain)
                }
            }
        };
        // Through Streamline's proxy of the device where it is there: the
        // swap chain is made on the queue's proxy, and everything of ours
        // goes to the native queue behind it.
        let proxied = proxy
            .and_then(|proxy| {
                make_queue(&proxy, D3D12_COMMAND_LIST_TYPE_DIRECT)
                    .inspect_err(|e| {
                        tracing::warn!(error = %e, "Streamline: its proxy of the device made no queue");
                    })
                    .ok()
            })
            .and_then(crate::streamline::queue_made);
        let queue: ID3D12CommandQueue = match proxied {
            Some(native) => native,
            None => make_queue(&device, D3D12_COMMAND_LIST_TYPE_DIRECT)?,
        };
        let compute: ID3D12CommandQueue = make_queue(&device, crate::queues::compute_type())?;
        let fence: ID3D12Fence = device.par_made(8).CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
        let compute_fence: ID3D12Fence =
            device.par_made(8).CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
        let copy_queue: ID3D12CommandQueue = make_queue(&device, D3D12_COMMAND_LIST_TYPE_COPY)?;
        let copy_fence: ID3D12Fence = device.par_made(8).CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
        let tiles_fence: ID3D12Fence = device.par_made(8).CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
        let event = CreateEventW(None, false, false, None)?;
        let rtv_size = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
        let adapter = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
            .and_then(|factory| factory.EnumAdapterByLuid::<IDXGIAdapter3>(device.GetAdapterLuid()))
            .ok();
        // NVIDIA's graphics stages read user data at rows the driver cannot know
        // (`tempo_shader::emit::USER_ZERO`), whichever way the device was chosen.
        tempo_shader::emit::set_host_nvidia(
            adapter
                .as_ref()
                .and_then(|a| a.GetDesc1().ok())
                .is_some_and(|d| d.VendorId == 0x10de),
        );
        // And whether programs read a hit triangle's positions from the structures
        // themselves (NVIDIA's shader extension), before anything is translated.
        crate::rt::tell_structures_read(&device, tempo_shader::emit::host_nvidia());
        // The card's maker, for the translator's AMD-compiler switches (off elsewhere unless asked).
        if let Some(d) = adapter.as_ref().and_then(|a| a.GetDesc1().ok()) {
            tempo_shader::emit::set_host_vendor(d.VendorId);
        }
        tracing::info!("host device: D3D12 device made");
        Ok(Host {
            device,
            queues: [queue, compute],
            fences: [fence, compute_fence],
            submitted: Mutex::new([0; 2]),
            signalled: [const { std::sync::atomic::AtomicU64::new(0) }; 2],
            waited: Mutex::new([0; 2]),
            ordered: [const { std::sync::atomic::AtomicU64::new(0) }; 2],
            sends_made: std::sync::atomic::AtomicBool::new(false),
            sends_at: std::sync::atomic::AtomicU64::new(0),
            compute_at: std::sync::atomic::AtomicU64::new(0),
            copy_queue,
            copy_fence,
            copy_sent: std::sync::atomic::AtomicU64::new(0),
            copy_waited: Mutex::new([0; 2]),
            tiles_fence,
            tiles_sent: std::sync::atomic::AtomicU64::new(0),
            tiles_waited: std::sync::atomic::AtomicU64::new(0),
            event,
            rtv_size,
            messages,
            presenter: Mutex::new(None),
            adapter,
        })
    }
}

/// Whether the adapter named `name`, at index `index` of DXGI's list, is the
/// one `asked` names (`TEMPO_D3D12_ADAPTER`): its index as a number, else a
/// part of its name in any case.
fn adapter_named(asked: &str, index: u32, name: &str) -> bool {
    match asked.parse::<u32>() {
        Ok(wanted) => wanted == index,
        Err(_) => !asked.is_empty() && name.to_lowercase().contains(&asked.to_lowercase()),
    }
}

/// Of a card: whether it has shader model 6.6 (the translations' floor),
/// and whether it shares the PC's memory (an integrated GPU). `None` if the
/// device cannot be asked.
fn device_traits(device: &ID3D12Device) -> Option<(bool, bool)> {
    let mut model = D3D12_FEATURE_DATA_SHADER_MODEL {
        HighestShaderModel: D3D_SHADER_MODEL_6_6,
    };
    let mut arch = D3D12_FEATURE_DATA_ARCHITECTURE::default();
    // SAFETY: feature structures of the asked kinds and sizes.
    unsafe {
        device
            .CheckFeatureSupport(
                D3D12_FEATURE_SHADER_MODEL,
                (&raw mut model).cast(),
                size_of_val(&model) as u32,
            )
            .ok()?;
        device
            .CheckFeatureSupport(
                D3D12_FEATURE_ARCHITECTURE,
                (&raw mut arch).cast(),
                size_of_val(&arch) as u32,
            )
            .ok()?;
    }
    Some((
        model.HighestShaderModel.0 >= D3D_SHADER_MODEL_6_6.0,
        arch.UMA.as_bool(),
    ))
}

/// The card the host runs on (ported from DILIH).
///
/// `TEMPO_D3D12_ADAPTER` names one: its index in DXGI's list or a part of its
/// name ("1", "Radeon", "RTX"); one that names no card is said and the
/// default used. Unset: the system's default card unless it lacks shader
/// model 6.6 or is integrated (a laptop whose default is the processor's own
/// Intel or AMD GPU beside a discrete card); then the first discrete card
/// with shader model 6.6 in the system's high-performance order, if any. A
/// PC whose default is a capable discrete card is unchanged.
fn host_device() -> windows::core::Result<ID3D12Device> {
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: plain device creation, on the chosen card or the default one.
    unsafe {
        match chosen_adapter() {
            Some(adapter) => D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device)?,
            None => D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device)?,
        }
    }
    device.ok_or_else(windows::core::Error::empty)
}

/// The LUID of the card the host device is made on ([`host_device`]), for
/// what asks before the device exists (Streamline's checks, the card's maker).
pub(crate) fn host_adapter_luid() -> Option<windows::Win32::Foundation::LUID> {
    let luid = *CHOSEN.get_or_init(choose_adapter);
    luid.or_else(|| {
        // The default card: DXGI's first.
        // SAFETY: plain DXGI queries.
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
            Some(factory.EnumAdapters1(0).ok()?.GetDesc1().ok()?.AdapterLuid)
        }
    })
}

/// The card chosen in place of the default one, by its LUID (`None`: the default), once a run.
static CHOSEN: std::sync::OnceLock<Option<windows::Win32::Foundation::LUID>> =
    std::sync::OnceLock::new();

/// The chosen card's adapter, or `None` for the default one.
fn chosen_adapter() -> Option<IDXGIAdapter1> {
    let luid = (*CHOSEN.get_or_init(choose_adapter))?;
    // SAFETY: plain DXGI queries.
    unsafe {
        CreateDXGIFactory2::<IDXGIFactory6>(DXGI_CREATE_FACTORY_FLAGS(0))
            .ok()?
            .EnumAdapterByLuid::<IDXGIAdapter1>(luid)
            .ok()
    }
}

/// Which card, as larp-dilih's `host_device` chooses: `TEMPO_D3D12_ADAPTER`'s
/// if it names one; else the default unless it lacks shader model 6.6 or is
/// integrated, then the first discrete card with shader model 6.6 in the
/// system's high-performance order. `None`: the default one. Trial devices
/// made here are let go before the host device is made.
fn choose_adapter() -> Option<windows::Win32::Foundation::LUID> {
    let make = |adapter: Option<&IDXGIAdapter1>| -> Option<ID3D12Device> {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain device creation.
        unsafe {
            match adapter {
                Some(adapter) => {
                    D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_12_0, &mut device).ok()?
                }
                None => D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).ok()?,
            }
        }
        device
    };
    let software = |d: &DXGI_ADAPTER_DESC1| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
    let name_of = |d: &DXGI_ADAPTER_DESC1| {
        String::from_utf16_lossy(&d.Description)
            .trim_end_matches('\0')
            .to_owned()
    };
    // SAFETY: plain factory creation.
    let factory =
        unsafe { CreateDXGIFactory2::<IDXGIFactory6>(DXGI_CREATE_FACTORY_FLAGS(0)) }.ok()?;
    let asked = std::env::var("TEMPO_D3D12_ADAPTER").unwrap_or_default();
    let asked = asked.trim();
    if !asked.is_empty() {
        for index in 0.. {
            // SAFETY: plain adapter queries.
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
                break;
            };
            // SAFETY: as above.
            let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
                continue;
            };
            if !software(&desc) && adapter_named(asked, index, &name_of(&desc)) {
                tracing::info!(index, adapter = %name_of(&desc), "host card: chosen by TEMPO_D3D12_ADAPTER");
                return Some(desc.AdapterLuid);
            }
        }
        tracing::warn!(
            asked,
            "host card: TEMPO_D3D12_ADAPTER names no card; the default one is used"
        );
    }
    let default = make(None)?;
    // SAFETY: a plain query of a live device.
    let taken = unsafe { default.GetAdapterLuid() };
    let named = |luid: windows::Win32::Foundation::LUID| -> String {
        // SAFETY: plain adapter queries.
        unsafe {
            factory
                .EnumAdapterByLuid::<IDXGIAdapter1>(luid)
                .and_then(|a| a.GetDesc1())
        }
        .map(|d| name_of(&d))
        .unwrap_or_default()
    };
    let (capable, integrated) = device_traits(&default)?;
    drop(default);
    if capable && !integrated {
        tracing::info!(adapter = %named(taken), "host card: the default one");
        return None;
    }
    for index in 0.. {
        // SAFETY: plain adapter queries.
        let listed = unsafe {
            factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                index,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
            )
        };
        let Ok(adapter) = listed else { break };
        // SAFETY: as above.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        let same = desc.AdapterLuid.LowPart == taken.LowPart
            && desc.AdapterLuid.HighPart == taken.HighPart;
        if software(&desc) || same {
            continue;
        }
        let Some(trial) = make(Some(&adapter)) else {
            continue;
        };
        if device_traits(&trial).is_some_and(|(capable, integrated)| capable && !integrated) {
            tracing::info!(
                adapter = %name_of(&desc),
                default = %named(taken),
                default_capable = capable,
                default_integrated = integrated,
                "host card: a discrete card with shader model 6.6 in place of the default one (TEMPO_D3D12_ADAPTER names another)"
            );
            return Some(desc.AdapterLuid);
        }
    }
    tracing::info!(adapter = %named(taken), capable, integrated, "host card: the default one; no discrete card with shader model 6.6 found");
    None
}

#[cfg(test)]
mod adapter_tests {
    #[test]
    fn an_asked_adapter_is_found_by_index_or_name() {
        use super::adapter_named;
        let discrete = "NVIDIA GeForce RTX 4060 Laptop GPU";
        let igpu = "Intel(R) UHD Graphics";
        assert!(adapter_named("1", 1, discrete));
        assert!(!adapter_named("1", 0, igpu));
        assert!(adapter_named("rtx", 1, discrete));
        assert!(!adapter_named("rtx", 0, igpu));
        assert!(adapter_named("intel", 0, igpu));
        assert!(!adapter_named("", 0, igpu));
    }
}

/// What the host device must have for the layer's barriers: D3D12 enhanced
/// barriers (`D3D12_OPTIONS12.EnhancedBarriersSupported`), and its lists as
/// `ID3D12GraphicsCommandList7`, whose `Barrier` records them. The title's
/// barrier groups and the layer's own waits go to the host as enhanced
/// barriers (`crate::barriers`), and a title texture's host texture is
/// made in the layout the title names, which `ID3D12Device10` takes. The
/// error names the missing one; a device without it is no host device.
fn enhanced_barriers(device: &ID3D12Device) -> windows::core::Result<()> {
    if !crate::check::enhanced_barriers(device) {
        return Err(windows::core::Error::new(
            DXGI_ERROR_UNSUPPORTED,
            "the host device has no D3D12 enhanced barriers (D3D12_OPTIONS12.EnhancedBarriersSupported, an \
             ID3D12Device10), which the layer requires",
        ));
    }
    crate::allocators::closed_list(crate::allocators::DIRECT, device)?
        .cast::<ID3D12GraphicsCommandList7>()
        .map(drop)
        .map_err(|e| {
            windows::core::Error::new(
                e.code(),
                "the host device's command lists are no ID3D12GraphicsCommandList7 (D3D12 enhanced barriers), \
                 which the layer requires",
            )
        })
}

/// A host command list, recorded from allocators of the threads that open
/// it (`crate::allocators`).
pub(crate) struct HostList {
    pub(crate) list: ID3D12GraphicsCommandList,
    /// The same list as `ID3D12GraphicsCommandList7`, for its `Barrier`
    /// (`crate::barriers`): cast once when the list is made.
    pub(crate) list7: ID3D12GraphicsCommandList7,
    /// The same list as `ID3D12GraphicsCommandList9`, for dynamic depth
    /// bias (`RSSetDepthBias`, `crate::draw::State::bind`); `None` on a
    /// runtime without it.
    pub(crate) list9: Option<ID3D12GraphicsCommandList9>,
    /// The list, its prelude and its list behind are compute lists, for a
    /// compute queue (`crate::queues::compute_lists`): no barrier on them
    /// names what only the graphics stages have.
    pub(crate) compute: bool,
    /// Work for submission time, in recorded order.
    deferred: Own<Deferred>,
    /// Upload memory for data the list's draws make (expanded vertices),
    /// reused after a reset.
    scratch: Own<Scratch>,
    /// The title textures the list names, by host copy: by a use of a
    /// command of the title's ([`HostList::uses`]) or by a barrier of the
    /// title's ([`HostList::stated`]). The list moves none of them itself
    /// (`crate::barriers`): what it reads and writes is for the order
    /// between the host queues ([`Touch`]). Holding the copies keeps every
    /// texture the list names alive until it is reset, even if the title
    /// releases the resource first.
    named: Own<FastMap<usize, Named>>,
    /// The staging slots of views whose textures its shaders read, noted by the slot alone
    /// ([`HostList::reads_slot`]).
    read_slots: Own<Vec<u32>>,
    /// The layouts the list's title barriers leave their textures in, in
    /// recorded order: host copy, subresource range, host layout. Applied
    /// to the textures when the list is submitted
    /// ([`HostList::layouts_submitted`]).
    entries: Own<Vec<(std::sync::Arc<crate::resource::HostTexture>, [u32; 6], u32)>>,
    /// The textures of the layer's own that the list has out of their
    /// resting state now, each with the state it is in
    /// ([`HostList::own_use`]): back there before the list closes.
    away: Mutex<Vec<(std::sync::Arc<crate::resource::HostTexture>, u32)>>,
    /// The twins of depth textures the list's commands name
    /// ([`HostList::holds_twin`]), by twin.
    twins: Mutex<FastMap<usize, std::sync::Arc<crate::resource::Twin>>>,
    /// The pass that draws a depth plane's twin into the plane was
    /// recorded and left the list with its own heap, graphics root
    /// signature, pipeline, target, viewport, scissor and topology
    /// ([`HostList::pass_state_left`]).
    pass_state: std::sync::atomic::AtomicBool,
    /// How often the last use of a texture the list names changed
    /// ([`HostList::uses_key`]), and how often to one that writes it
    /// ([`HostList::texture_writes`]).
    uses_changed: std::sync::atomic::AtomicU64,
    texture_writes: std::sync::atomic::AtomicU64,
    /// The list that runs just before this one with the fills done on the
    /// card ([`fill_late`]), made when the list first has such fills:
    /// most lists never have one.
    prelude: OnceLock<Option<ID3D12GraphicsCommandList>>,
    /// For `crate::copyback`: the list that runs behind the submission
    /// this list ends, copying the textures read through readback buffers
    /// that it wrote, made when it is first needed.
    behind: OnceLock<Option<ID3D12GraphicsCommandList>>,
    /// The leases of the allocators the list, its prelude and its list
    /// behind were last recorded from ([`LEASE_LIST`], [`LEASE_PRELUDE`],
    /// [`LEASE_BEHIND`]), held until that recording is done with: the list
    /// is opened again, given back ([`HostList::release`]) or dropped. The
    /// list's is `None` once given back: it holds nothing to run then.
    leases: Mutex<[Option<crate::allocators::Lease>; 3]>,
    /// The pipelines the list binds, for reports of slow submissions.
    pipelines: Own<Vec<std::sync::Arc<str>>>,
    /// The work its indirect executions may still do (`indirect`): a
    /// shader-writable word, zeroed when the list is submitted, and after
    /// it what the clamp notes about mesh records. In memory the CPU maps.
    budget: OnceLock<Option<(ID3D12Resource, usize)>>,
    /// The same words in the card's own memory ([`card_budget`]), which the
    /// clamp uses instead when there is one: zeroed in the list before its
    /// first clamp, its notes copied to `budget` when the list closes.
    card_budget: OnceLock<Option<ID3D12Resource>>,
    /// Device-local scratch buffer for clamped indirect arguments (`indirect`),
    /// grown to the largest indirect execution recorded on the list.
    indirect_args: Mutex<Option<(ID3D12Resource, u64)>>,
    /// A device-local buffer constant buffer views of the list read, filled by copies on the card ([`HostList::card_constants`]):
    /// the buffer, the bytes used, and whether it is in the constant buffer
    /// state (it decays to the common state when a submission has run).
    card_constants: Mutex<Option<(ID3D12Resource, u64, bool)>>,
    /// What those copies read: the host copy (its pointer) and the title
    /// addresses (from, to), for the order between the host queues
    /// ([`Touch`]).
    card_reads: Mutex<Vec<(usize, usize, usize)>>,
    /// Whether this list recorded ray-tracing traversal reads (`rt::structure`
    /// or `rt::heap_structures`) or acceleration-structure/positions writes
    /// (`rt::record_jobs` or `rt::copied`), for cross-queue ordering in [`Touch`].
    rt_read: std::sync::atomic::AtomicBool,
    rt_write: std::sync::atomic::AtomicBool,
    /// A part of a title's graphics list that takes its builds of structures, for the compute
    /// queue, or the part before it, which takes the work that readies what they read
    /// (`crate::list::with_structures`): one of the `STRUCTURES_` states; 0 for any other list.
    structures: std::sync::atomic::AtomicU8,
    /// What the title's list holds that this host list does not show, as
    /// [`Repeat`] bits; set when a submission takes it ([`HostList::mark`]).
    repeat: std::sync::atomic::AtomicU8,
    /// The HUD-less copy recorded into the list (`crate::hudless`), 0 for none: taken at its submission.
    hudless: std::sync::atomic::AtomicU64,
    /// On an HDR10 output, the scene kept in front of the title's interface composite, the same way.
    hudless_scene: std::sync::atomic::AtomicU64,
    /// With [`fill_late`]: fills of this submission done on the card, in its
    /// prelude: the scratch chunk and the offset in it, the host copy and
    /// the offset in its buffer, the bytes.
    card_fills: Mutex<
        Vec<(
            ID3D12Resource,
            u64,
            std::sync::Arc<crate::shadow::Shadow>,
            u64,
            u64,
        )>,
    >,
    /// With [`copy_late`]: the ranges of host copies this submission's
    /// card copies write (copy, address, bytes), declared as shaders'
    /// writes are (`Step::GpuWrite`) so that the flight's landing puts
    /// them into title memory. Set anew at each submission of the list.
    card_declared: Mutex<Vec<(std::sync::Arc<crate::shadow::Shadow>, usize, usize)>>,
    /// With [`refresh_late`]: the ranges of host copies this submission's
    /// card copies write from another copy (copy, address, bytes, the
    /// other copy), kept closed until the flight lands ([`Closed`]). Set
    /// anew at each submission of the list.
    card_closed: Mutex<
        Vec<(
            std::sync::Arc<crate::shadow::Shadow>,
            usize,
            usize,
            std::sync::Arc<crate::shadow::Shadow>,
        )>,
    >,
    /// The list's number ([`fresh_id`]), taken anew at every reset: two
    /// equal ones are the same list with no reset between.
    id: std::sync::atomic::AtomicU64,
    /// Moved wherever `Deferred::refreshed` is emptied while the list
    /// records: with [`HostList::id`], [`HostList::refresh_key`].
    refresh_epoch: std::sync::atomic::AtomicU64,
    /// Counts the list in [`ALIVE`] while it lives.
    _alive: Counted,
    /// The title's occlusion queries recorded into it (`crate::query`).
    queries: crate::query::OnList,
    /// Its timestamps of the card's clock, for the profiler's zones
    /// (`crate::cardzones`).
    pub(crate) zones: crate::cardzones::OnList,
    /// The texts of the markers `note_op` and `note_program` set, in order
    /// (for device-removed data without marker texts), with the host GPU
    /// range a copy reads.
    notes: Mutex<Vec<Note>>,
    /// With `TEMPO_GPU_TIMING`: a GPU timestamp before each noted command
    /// and at the end, and where they are read back.
    #[cfg(feature = "diagnostics")]
    stamps: OnceLock<Option<(ID3D12QueryHeap, ID3D12Resource)>>,
    /// What `crate::barriers` keeps of the list's draws and barrier calls
    /// (`crate::barriers::Marks`).
    #[cfg(feature = "diagnostics")]
    barrier_marks: Mutex<crate::barriers::Marks>,
}

/// An allocator and a closed list of their own (the card copies' lists,
/// [`Host::own_pair`]).
type Prelude = (ID3D12CommandAllocator, ID3D12GraphicsCommandList);

/// The places in [`HostList::leases`].
const LEASE_LIST: usize = 0;
const LEASE_PRELUDE: usize = 1;
const LEASE_BEHIND: usize = 2;

/// Timestamps per list (diagnostics); commands past them are not timed.
#[cfg(feature = "diagnostics")]
pub(crate) const STAMPS: u32 = 4096;

/// A marker's text and the host range its command reads.
type Note = (String, Option<(u64, u64)>);

/// What a title list submitted holds beside its host list
/// (`crate::list`'s `taking`).
#[derive(Clone, Copy, Default)]
pub(crate) struct Repeat {
    /// The title recorded a wait for earlier work (pipeline sync 0x420)
    /// into it: the title's setup lists, run before a list that reuses a
    /// transient page another queue, or this one earlier in the frame,
    /// released. Its submission goes behind everything submitted before it
    /// on both host queues.
    pub(crate) syncs: bool,
    /// It is submitted again with no reset since its last submission: its
    /// host list is one given back, which is not run, and the wait is
    /// recorded anew.
    pub(crate) again: bool,
    /// And its first submission did work besides its syncs, which is not
    /// run again.
    pub(crate) worked: bool,
}

/// What a list does with a title texture ([`HostList::named`]).
struct Named {
    /// Held until the list is reset.
    _copy: std::sync::Arc<crate::resource::HostTexture>,
    /// The list's last use of it ([`HostList::uses`]): the legacy state
    /// of a use that writes it, [`TEXTURE_READ`] for any that reads it, 0
    /// with none yet; and the states of the uses since that last changed,
    /// together.
    last: u32,
    seen: u32,
    /// A command of the list writes it, or a barrier of the title's in the
    /// list takes it to a layout the title writes it in.
    write: bool,
}

impl Named {
    fn of(copy: &std::sync::Arc<crate::resource::HostTexture>) -> Named {
        Named {
            _copy: copy.clone(),
            last: 0,
            seen: 0,
            write: false,
        }
    }
}

/// The host states in which a texture is written (target, unordered
/// access, depth write, stream out, copy and resolve destination, video
/// writes, ray-tracing structure): a list whose uses of a texture have
/// none of them only reads it.
const WRITE_STATES: u32 =
    0x4 | 0x8 | 0x10 | 0x100 | 0x400 | 0x1000 | 0x2_0000 | 0x8_0000 | 0x40_0000 | 0x80_0000;

/// The pass that draws the twin of a depth plane into the plane: one
/// triangle over each mip of each slice, its pixel shader writing the
/// twin's texel as the depth, with the depth test "always" and no stencil
/// (the stencil plane is copied through a buffer and not touched here).
///
/// A 16-bit twin holds whole steps of 1/65535, and the depth written is
/// the step times the float nearest 1/65535 (0x37800080). That is how
/// The title's tiled lighting computes the depth of the
/// rectangles it then draws with the test "equal", one class of materials
/// a draw (all six of its vertex shaders multiply the class number by that
/// constant), so the pass and the draw give the host the same float, and
/// the host turns the same float into the same 24 bits. The step divided
/// by 65535 is another float for 512 of the 65,536 steps (none under 257),
/// and lands in another 24-bit step for 127 of them (none under 385).
pub(crate) const PLANE_CORNERS: &str = include_str!("hlsl/plane_corners.hlsl");
pub(crate) const PLANE_STEPS: &str = include_str!("hlsl/plane_steps.hlsl");
pub(crate) const PLANE_FLOATS: &str = include_str!("hlsl/plane_floats.hlsl");

/// Views of twins the pass reads, in a heap of ours whose slots are fenced
/// ([`plane_slots::PlaneSlotRing`]): a view lasts until its list has run.
const PLANE_VIEWS: u32 = 256;

/// The slots of one [`record_plane_pass`], held by its list until it is reset
/// or dropped, then free once the submissions started by then have finished.
struct PlaneSlotsLease {
    pass: &'static PlanePass,
    slots: Vec<u32>,
}

impl Drop for PlaneSlotsLease {
    fn drop(&mut self) {
        if self.slots.is_empty() {
            return;
        }
        let fence = STARTED.load(Ordering::SeqCst);
        self.pass
            .slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .release(self.slots.drain(..), fence);
    }
}

/// What the pass draws with: the heap of its views of twins, and per kind
/// of twin (16-bit steps or floats) and depth format the root signature
/// and pipeline, made when first needed (`None`: the host refused).
struct PlanePass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    slots: Mutex<plane_slots::PlaneSlotRing>,
    made: Mutex<Vec<(bool, i32, Option<PlanePipeline>)>>,
}

/// The pass's root signature and pipeline for one kind of twin and one
/// depth format.
type PlanePipeline = (ID3D12RootSignature, ID3D12PipelineState);

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for PlanePass {}
// SAFETY: as above.
unsafe impl Sync for PlanePass {}

fn plane_pass() -> Option<&'static PlanePass> {
    static PASS: OnceLock<Option<PlanePass>> = OnceLock::new();
    PASS.get_or_init(|| {
        let host = host()?;
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        // SAFETY: plain heap creation and queries.
        unsafe {
            let views: ID3D12DescriptorHeap = host
                .device
                .par_made(6)
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: kind,
                    NumDescriptors: PLANE_VIEWS,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .ok()?;
            Some(PlanePass {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: host.device.GetDescriptorHandleIncrementSize(kind),
                views,
                slots: Mutex::new(plane_slots::PlaneSlotRing::new(PLANE_VIEWS)),
                made: Mutex::default(),
            })
        }
    })
    .as_ref()
}

impl PlanePass {
    /// The root signature and pipeline for a twin of 16-bit steps (`steps`)
    /// or of floats and the depth format `format`.
    fn pipeline(&self, steps: bool, format: DXGI_FORMAT) -> Option<PlanePipeline> {
        let mut made = self.made.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, _, pipeline)) = made.iter().find(|m| (m.0, m.1) == (steps, format.0)) {
            return pipeline.clone();
        }
        let pipeline = match Self::make(steps, format) {
            Ok(pipeline) => Some(pipeline),
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    steps,
                    format = format.0,
                    "depth planes: no pipeline to draw one from its twin; such planes stay as they are"
                );
                None
            }
        };
        made.push((steps, format.0, pipeline.clone()));
        pipeline
    }

    fn make(steps: bool, format: DXGI_FORMAT) -> windows::core::Result<PlanePipeline> {
        let device = &host().ok_or_else(windows::core::Error::empty)?.device;
        let vs = crate::hlsl::program!("plane_corners.corner", PLANE_CORNERS, "corner", "vs_5_1")?;
        let ps = if steps {
            crate::hlsl::program!("plane_steps.plane", PLANE_STEPS, "plane", "ps_5_1")
        } else {
            crate::hlsl::program!("plane_floats.plane", PLANE_FLOATS, "plane", "ps_5_1")
        }?;
        let code = |bytes: &[u8]| D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytes.as_ptr().cast(),
            BytecodeLength: bytes.len(),
        };
        // SAFETY: `range` lives through serialization inside
        // `root_signature_from_params`; the PSO points at live data.
        unsafe {
            let range = D3D12_DESCRIPTOR_RANGE {
                RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
                NumDescriptors: 1,
                BaseShaderRegister: 0,
                RegisterSpace: 0,
                OffsetInDescriptorsFromTableStart: D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND,
            };
            let param = D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: 1,
                        pDescriptorRanges: &range,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            };
            let root = root_signature_from_params(device, &[param])?;
            let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                VS: code(&vs[..]),
                PS: code(&ps[..]),
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC {
                    FillMode: D3D12_FILL_MODE_SOLID,
                    CullMode: D3D12_CULL_MODE_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                // Every texel is written; stencil stays off.
                DepthStencilState: D3D12_DEPTH_STENCIL_DESC {
                    DepthEnable: true.into(),
                    DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
                    DepthFunc: D3D12_COMPARISON_FUNC_ALWAYS,
                    ..Default::default()
                },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                DSVFormat: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                ..Default::default()
            };
            let pipeline: ID3D12PipelineState =
                device.par_made(7).CreateGraphicsPipelineState(&desc)?;
            Ok((root, pipeline))
        }
    }
}

/// Records into `list` the pass that draws `plane`, the twin of the depth
/// plane of `depth`, into that plane: `depth` in the depth-write state,
/// `plane` readable by pixel shaders. The pass sets the list's descriptor
/// heap, graphics root signature, pipeline, depth target, viewport,
/// scissor and topology and puts none of them back: the list records
/// nothing of the title's after it, or has the title's state set again
/// (`HostList::pass_state_left`).
fn record_plane_pass(host_list: &HostList, depth: &ID3D12Resource, plane: &ID3D12Resource) {
    let (Some(host), Some(pass)) = (host(), plane_pass()) else {
        return;
    };
    let list: &ID3D12GraphicsCommandList = &host_list.list;
    // SAFETY: live resources.
    let (of, twin) = unsafe { (depth.GetDesc(), plane.GetDesc()) };
    // An R16 typeless twin (53) holds steps, read as R16_UINT (57); an R32
    // typeless one floats, read as R32_FLOAT (41). The depth view names
    // the depth-stencil format of the texture's family (44: 45, 19: 20).
    let steps = twin.Format.0 == 53;
    let format = DXGI_FORMAT(match of.Format.0 {
        44 => 45,
        19 => 20,
        typed => typed,
    });
    let Some((root, pipeline)) = pass.pipeline(steps, format) else {
        return;
    };
    let mut lease = PlaneSlotsLease {
        pass,
        slots: Vec::new(),
    };
    'draws: for slice in 0..u32::from(of.DepthOrArraySize) {
        for mip in 0..u32::from(of.MipLevels) {
            let finished = FINISHED.load(Ordering::Acquire);
            let taken = pass
                .slots
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take(finished);
            let Some(slot) = taken else {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| {
                    tracing::warn!(
                        slots = PLANE_VIEWS,
                        "depth planes: every view slot of the pass is still in flight; the draw is left out, \
                         not drawn over a view in use (said once)"
                    );
                });
                break 'draws;
            };
            lease.slots.push(slot);
            let view = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT(if steps { 57 } else { 41 }),
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2DARRAY,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2DArray: D3D12_TEX2D_ARRAY_SRV {
                        MostDetailedMip: mip,
                        MipLevels: 1,
                        FirstArraySlice: slice,
                        ArraySize: 1,
                        ..Default::default()
                    },
                },
            };
            let target = D3D12_DEPTH_STENCIL_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_DSV_DIMENSION_TEXTURE2DARRAY,
                Anonymous: D3D12_DEPTH_STENCIL_VIEW_DESC_0 {
                    Texture2DArray: D3D12_TEX2D_ARRAY_DSV {
                        MipSlice: mip,
                        FirstArraySlice: slice,
                        ArraySize: 1,
                    },
                },
                ..Default::default()
            };
            let target = host.dsv(depth, Some(&target));
            let (width, height) = ((of.Width >> mip).max(1) as u32, (of.Height >> mip).max(1));
            let cpu = D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: pass.cpu + (slot * pass.step) as usize,
            };
            let gpu = D3D12_GPU_DESCRIPTOR_HANDLE {
                ptr: pass.gpu + u64::from(slot * pass.step),
            };
            // SAFETY: an open list; a slot of our heap; live resources and
            // objects (the pass's own live as long as the process).
            unsafe {
                host.device
                    .CreateShaderResourceView(plane, Some(&view), cpu);
                crate::shows::wrote(cpu, Some(plane), "as a pass's view of a plane");
                list.SetDescriptorHeaps(&[Some(pass.views.clone())]);
                list.SetGraphicsRootSignature(&root);
                list.SetPipelineState(&pipeline);
                list.SetGraphicsRootDescriptorTable(0, gpu);
                list.OMSetRenderTargets(0, None, false, Some(&target));
                list.RSSetViewports(&[D3D12_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: width as f32,
                    Height: height as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                }]);
                list.RSSetScissorRects(&[RECT {
                    left: 0,
                    top: 0,
                    right: width as i32,
                    bottom: height as i32,
                }]);
                list.IASetPrimitiveTopology(
                    windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY(4),
                );
                list.DrawInstanced(3, 1, 0, 0);
            }
            crate::resource::PLANES[0].fetch_add(1, Ordering::Relaxed);
        }
    }
    if !lease.slots.is_empty() {
        host_list.hold(Box::new(lease));
    }
}

/// Records into `list` the copy of the subresources `sub` (a barrier's
/// range) of depth texture `depth` into its colour twin (`colour`) or of
/// the twin's into the depth texture, each side where a copy may read or
/// write it: textures of one size in one format family, which the host
/// copies as they are; or, for the twin of a stencil plane, that plane
/// alone and whole, through the twin's buffer.
fn record_twin_copy(
    list: &ID3D12GraphicsCommandList,
    depth: &crate::resource::HostTexture,
    twin: &crate::resource::Twin,
    sub: [u32; 6],
    colour: bool,
) {
    let whole = sub == crate::barriers::WHOLE;
    let [mips, slices, _] = depth.shape();
    let depth = &depth.texture;
    let (from, to) = if colour {
        (depth, &twin.colour.texture)
    } else {
        (&twin.colour.texture, depth)
    };
    crate::resource::TWINS[2 + usize::from(colour)].fetch_add(1, Ordering::Relaxed);
    // shortcut: the depth plane's twin is not given the plane (that is a
    // pass the other way: the plane read by a shader, the twin as its
    // target). The twin then lacks what draws and clears wrote to the
    // plane since shaders last wrote the twin. In the title
    // nothing writes that plane but the twin's pass (its 192 draws against
    // it only test), so the twin lacks nothing. Counted.
    if colour && twin.plane.is_some() {
        crate::resource::PLANES[1].fetch_add(1, Ordering::Relaxed);
    }
    let subresource = |texture: &ID3D12Resource, index: u32| D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: a borrowed pointer the location never releases.
        pResource: unsafe { std::mem::transmute_copy(texture) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: index,
        },
    };
    let Some(through) = &twin.through else {
        // SAFETY: an open list and two live textures of one shape.
        unsafe {
            if whole {
                list.CopyResource(to, from);
            } else if sub[1] == 0 {
                list.CopyTextureRegion(
                    &subresource(to, sub[0]),
                    0,
                    0,
                    0,
                    &subresource(from, sub[0]),
                    None,
                );
            } else {
                for slice in sub[2]..(sub[2] + sub[3]).min(slices) {
                    for mip in sub[0]..(sub[0] + sub[1]).min(mips) {
                        let index = mip + slice * mips;
                        list.CopyTextureRegion(
                            &subresource(to, index),
                            0,
                            0,
                            0,
                            &subresource(from, index),
                            None,
                        );
                    }
                }
            }
        }
        return;
    };
    // A stencil plane and its twin: each mip and slice of the plane goes
    // into the buffer, laid out as the host lays the plane out for copies,
    // and from the buffer into the other texture, whole subresources both
    // times. In the depth texture the stencil plane's subresources follow
    // the depth plane's; the twin has the one plane.
    let Some(host) = host() else { return };
    // SAFETY: a live texture.
    let of = unsafe { depth.GetDesc() };
    let planes = u32::from(of.MipLevels) * u32::from(of.DepthOrArraySize);
    let mut rows = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); planes as usize];
    // SAFETY: a plain query writing `planes` footprints.
    unsafe {
        host.device.GetCopyableFootprints(
            &of,
            planes,
            planes,
            0,
            Some(rows.as_mut_ptr()),
            None,
            None,
            None,
        );
    }
    let (first_from, first_to) = if colour { (planes, 0) } else { (0, planes) };
    let placed = |row: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT| D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: as above.
        pResource: unsafe { std::mem::transmute_copy(through) },
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            PlacedFootprint: *row,
        },
    };
    let (common, source, dest) = (
        D3D12_RESOURCE_STATE_COMMON,
        D3D12_RESOURCE_STATE_COPY_SOURCE,
        D3D12_RESOURCE_STATE_COPY_DEST,
    );
    // SAFETY: an open list and live resources; the buffer was made as big
    // as these footprints, and rests in the common state between copies.
    unsafe {
        list.ResourceBarrier(&[transition(through, common, dest)]);
        for (i, row) in rows.iter().enumerate() {
            let index = first_from + i as u32;
            list.CopyTextureRegion(&placed(row), 0, 0, 0, &subresource(from, index), None);
        }
        list.ResourceBarrier(&[transition(through, dest, source)]);
        for (i, row) in rows.iter().enumerate() {
            let index = first_to + i as u32;
            list.CopyTextureRegion(&subresource(to, index), 0, 0, 0, &placed(row), None);
        }
        list.ResourceBarrier(&[transition(through, source, common)]);
    }
}

/// Whether device-removed data is on (`TEMPO_D3D12_DRED`, in every
/// build): the runtime keeps each list's commands by kind and how far the
/// card came in it, and names what a faulting address lies in. A diagnostics
/// build notes every command for it ([`HostList::note_op`]); a build
/// without, the program of each of the title's draws and dispatches
/// ([`HostList::note_program`]), so the report of either names the programs
/// the card stood in.
/// Device-removed data (breadcrumbs, the faulting address): with
/// `TEMPO_D3D12_DRED` set (`0` keeps it off), or for one start after a run
/// whose device was removed without it (larp-dilih: the mark
/// [`DRED_MARK`] in the cache, written at the removal).
pub(crate) fn dred_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let mark = crate::pipeline::cache_dir().map(|d| d.join(DRED_MARK));
        let marked = mark.as_ref().is_some_and(|m| m.exists());
        let on = dred_wanted(std::env::var("TEMPO_D3D12_DRED").ok().as_deref(), marked);
        if on && marked && std::env::var_os("TEMPO_D3D12_DRED").is_none() {
            let _ = mark.as_ref().map(std::fs::remove_file);
            tracing::warn!(
                "device-removed data: on for this start, as the last run's device was removed without it                  (TEMPO_D3D12_DRED=0 keeps it off)"
            );
        }
        on
    })
}

/// The file whose presence turns device-removed data on for the next start ([`dred_on`]).
const DRED_MARK: &str = "dred-next-start";

/// [`dred_on`] from `TEMPO_D3D12_DRED` (`env`) and the mark of a removal without it.
fn dred_wanted(env: Option<&str>, marked: bool) -> bool {
    match env {
        Some("0") => false,
        Some(_) => true,
        None => marked,
    }
}

/// The device was removed with device-removed data off: on for the next start ([`dred_on`]),
/// unless `TEMPO_D3D12_DRED=0` keeps it off. What the report says of it.
fn dred_next_start() -> &'static str {
    if std::env::var("TEMPO_D3D12_DRED").as_deref() == Ok("0") {
        return "; no breadcrumbs (device-removed data off by TEMPO_D3D12_DRED=0)";
    }
    match crate::pipeline::cache_dir().map(|d| std::fs::write(d.join(DRED_MARK), b"")) {
        Some(Ok(())) => {
            "; no breadcrumbs (device-removed data was off: the next start turns it on once; TEMPO_D3D12_DRED=1              always)"
        }
        _ => "; no breadcrumbs (device-removed data was off: TEMPO_D3D12_DRED=1 turns it on)",
    }
}

/// Indirect mesh dispatches since the last frame line: the largest group
/// count a record asked for, and the groups asked in all (from the lists'
/// budget buffers, a run late).
static MESH_GROUPS: [std::sync::atomic::AtomicU64; 2] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// The indirect budget the lists spent since the last frame line (a run
/// late, as [`MESH_GROUPS`]): the most one list's run spent, and the runs
/// that spent all of it (their later records ran empty).
static BUDGET_SPENT: [std::sync::atomic::AtomicU64; 2] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// What the clamp noted about the records it bounded (budget words 5 and
/// 6, taken as [`MESH_GROUPS`] is): those whose counts it changed, and
/// all.
static CLAMP_NOTES: [std::sync::atomic::AtomicU64; 2] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// Whether each list of a submission runs and is timed on its own, slow
/// ones logged with their commands (`TEMPO_GPU_TIMING`, diagnostics
/// builds; the commands are noted with `TEMPO_D3D12_DRED` on).
#[cfg(feature = "diagnostics")]
fn timing() -> bool {
    tempo_switch::flag!("TEMPO_GPU_TIMING")
}

/// [`timing`] for the other modules.
#[cfg(feature = "diagnostics")]
pub(crate) fn timing_run() -> bool {
    timing()
}

/// The heap a host resource was made in, as the device says
/// (diagnostics): its type, and for a custom heap its memory pool (L0 the
/// PC's memory, L1 the card's) and CPU page property.
#[cfg(feature = "diagnostics")]
pub(crate) fn heap_kind(resource: &ID3D12Resource) -> String {
    let mut heap = D3D12_HEAP_PROPERTIES::default();
    // SAFETY: a plain query of a live resource.
    if unsafe { resource.GetHeapProperties(Some(&mut heap), None) }.is_err() {
        return "heap unknown (reserved?)".into();
    }
    match heap.Type.0 {
        1 => "default".into(),
        2 => "upload (PC memory)".into(),
        3 => "readback (PC memory)".into(),
        5 => "gpu-upload (card memory)".into(),
        4 => format!(
            "custom {} cpu-page {}",
            match heap.MemoryPoolPreference.0 {
                1 => "L0 (PC memory)",
                2 => "L1 (card memory)",
                _ => "pool unknown",
            },
            match heap.CPUPageProperty.0 {
                1 => "not-available",
                2 => "write-combine",
                3 => "write-back",
                _ => "unknown",
            }
        ),
        t => format!("type {t}"),
    }
}

/// Whether host objects are named: with device-removed data on, whose
/// report names the allocations a page fault hit; with NVIDIA's Aftermath
/// on (`crate::aftermath`, a build with the `aftermath` feature), whose dump names the resource a faulting
/// address lay in, alive or destroyed; or with `TEMPO_NAME_OBJECTS` set
/// (in every build), for a report taken outside the program: the same dump
/// through Nsight's crash-dump monitor (under vkd3d-proton the names reach
/// the driver only with `debug_utils` in `VKD3D_CONFIG`).
/// `crate::aftermath::wanted`, in a build with the `aftermath` feature.
fn aftermath_wanted() -> bool {
    #[cfg(feature = "aftermath")]
    return crate::aftermath::wanted();
    #[cfg(not(feature = "aftermath"))]
    false
}

pub(crate) fn names_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        dred_on()
            || aftermath_wanted()
            || tempo_switch::flag!("TEMPO_NAME_OBJECTS")
            // (a captured frame is read by its objects' names)
            || crate::pix::capturing()
    })
}

/// Names a host object for such a report ([`names_on`]).
pub(crate) fn name(object: &impl Interface, text: impl FnOnce() -> String) {
    if names_on()
        && let Ok(object) = object.cast::<ID3D12Object>()
    {
        // SAFETY: a plain call on a live object.
        let _ = unsafe { object.SetName(&windows::core::HSTRING::from(text())) };
    }
}

/// One in [`ALIVE`]`[0]` while it lives (a host list), and one in
/// [`LISTS`]`[3]` until it is first reset.
struct Counted {
    /// Not reset since it was made.
    fresh: std::sync::atomic::AtomicBool,
}

impl Counted {
    fn new() -> Counted {
        ALIVE[0].fetch_add(1, Ordering::Relaxed);
        LISTS[3].fetch_add(1, Ordering::Relaxed);
        Counted {
            fresh: std::sync::atomic::AtomicBool::new(true),
        }
    }

    /// The list is reset: it is in use.
    fn used(&self) {
        if self.fresh.swap(false, Ordering::Relaxed) {
            LISTS[3].fetch_sub(1, Ordering::Relaxed);
        }
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        ALIVE[0].fetch_sub(1, Ordering::Relaxed);
        self.used();
    }
}

/// A chunk of upload memory for lists' scratch data: the buffer, its
/// mapping and its host GPU address.
struct Chunk {
    buffer: ID3D12Resource,
    data: usize,
    gpu: u64,
    /// In a GPU upload heap ([`SCRATCH_ON_CARD`]): the card may copy into it
    /// ([`fill_late`]); an upload heap's buffer may only be read.
    card: bool,
}

// SAFETY: a D3D12 resource (free-threaded) and its persistent mapping,
// written only by the list that holds the chunk.
unsafe impl Send for Chunk {}

/// Upload chunks handed out front to back: the chunks (each with its
/// bytes), the one in use and the bytes used in it.
#[derive(Default)]
struct Scratch {
    chunks: Vec<(Chunk, u64)>,
    current: usize,
    used: u64,
}

// SAFETY: the chunk pointers are persistent mappings of upload buffers.
unsafe impl Send for Scratch {}

impl Drop for Scratch {
    fn drop(&mut self) {
        give_chunks(std::mem::take(&mut self.chunks));
    }
}

const SCRATCH_CHUNK: u64 = 4 << 20;
/// A list's first chunk: most
/// lists put a few constants or a rectangle's corners there, and every
/// list that did took 4 MiB of the PC's memory for it.
const SCRATCH_FIRST: u64 = 256 << 10;
/// The most bytes of chunks kept while no list holds them.
const SPARE_MOST: u64 = 128 << 20;

// Lists share their scratch chunks: a list takes a chunk when it first
// needs one, a small one first, and gives all of them back when it is
// reset or dropped, for the next list ([`SPARE`]). A list that kept every
// chunk it ever took (4 MiB each) for as long as it lived, used or not,
// and the host lists of held submissions, which live for one submission,
// each making theirs anew: some 57 upload buffers of 4 MiB made, zeroed
// and freed per frame of gameplay.

/// The lists' scratch memory (what draws read of constant buffer views
/// filled at submission, root views not on a 256-byte line, made
/// rectangles, replay tables) is in the card's memory, mapped for the CPU
/// to write, where the host has such heaps.
///
/// Upload memory is where vkd3d-proton chooses: in the card's memory
/// through the large BAR, within a budget of a sixteenth of the card, as
/// long as nothing was ever made in a GPU upload heap; from the first such
/// buffer on (the walks' page directory, `crate::memory`, or windows with
/// [`crate::shadow`]'s mapped windows) every upload buffer made is in the
/// PC's memory ("UPLOAD_HEAP memory will not use ReBar memory because the
/// game has allocated memory from the GPU_UPLOAD_HEAP in the past",
/// `libs/vkd3d/memory.c`), and every draw's constants are read over the
/// bus. A buffer asked for in a GPU upload heap is in the card's memory
/// whatever was made before. The CPU only writes scratch memory (fills at
/// submission, tables when recording); nothing reads it back.
///
/// Scratch chunks made in the card's memory, and their bytes.
pub(crate) static SCRATCH_ON_CARD: [std::sync::atomic::AtomicU64; 2] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// A buffer of `size` bytes for scratch memory: in the card's memory
/// ([`SCRATCH_ON_CARD`]) if the host can, else upload memory.
#[track_caller]
fn scratch_buffer(host: &Host, size: u64) -> Option<(ID3D12Resource, *mut u8)> {
    if let Some(made) = host.card_mapped_buffer(Pool::Bind, size) {
        crate::made::at("card-mapped buffer", size);
        SCRATCH_ON_CARD[0].fetch_add(1, Ordering::Relaxed);
        SCRATCH_ON_CARD[1].fetch_add(size, Ordering::Relaxed);
        return Some(made);
    }
    host.upload_buffer(Pool::Bind, size)
}

/// Things of some sizes that nothing holds now, kept for whoever next asks
/// for one of the same size.
struct Spare<T> {
    kept: Vec<(T, u64)>,
    bytes: u64,
}

impl<T> Spare<T> {
    const fn new() -> Self {
        Spare {
            kept: Vec::new(),
            bytes: 0,
        }
    }

    /// A kept thing of `size` bytes, the one given last.
    fn take(&mut self, size: u64) -> Option<T> {
        let at = self.kept.iter().rposition(|(_, s)| *s == size)?;
        self.bytes -= size;
        Some(self.kept.remove(at).0)
    }

    /// Keeps `thing` (`size` bytes) unless that takes the kept bytes past
    /// `most`: then it comes back.
    fn give(&mut self, thing: T, size: u64, most: u64) -> Option<T> {
        if self.bytes + size > most {
            return Some(thing);
        }
        self.bytes += size;
        self.kept.push((thing, size));
        None
    }
}

/// Scratch chunks no list holds.
static SPARE: Mutex<Spare<Chunk>> = Mutex::new(Spare::new());

/// A scratch chunk of `size` bytes: one kept ([`SPARE`]) or a new one.
fn take_chunk(host: &Host, size: u64) -> Option<Chunk> {
    if let Some(chunk) = SPARE.lock().unwrap_or_else(|e| e.into_inner()).take(size) {
        ALIVE[3].fetch_sub(1, Ordering::Relaxed);
        ALIVE[4].fetch_sub(size, Ordering::Relaxed);
        ALIVE[5].fetch_add(1, Ordering::Relaxed);
        return Some(chunk);
    }
    let (buffer, data) = scratch_buffer(host, size)?;
    name(&buffer, || "list scratch".into());
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
    // SAFETY: as above; a plain query.
    let card = unsafe {
        let mut heap = D3D12_HEAP_PROPERTIES::default();
        buffer.GetHeapProperties(Some(&mut heap), None).is_ok() && heap.Type.0 == 5 // GPU_UPLOAD
    };
    ALIVE[1].fetch_add(1, Ordering::Relaxed);
    ALIVE[2].fetch_add(size, Ordering::Relaxed);
    Some(Chunk {
        buffer,
        data: data as usize,
        gpu,
        card,
    })
}

/// A list is done with `chunks` (it was reset after its submissions ran,
/// or dropped): kept for the next list, or freed past [`SPARE_MOST`] and
/// without the pool.
fn give_chunks(chunks: Vec<(Chunk, u64)>) {
    if chunks.is_empty() {
        return;
    }
    let mut freed = Vec::new();
    {
        let mut spare = SPARE.lock().unwrap_or_else(|e| e.into_inner());
        for (chunk, size) in chunks {
            match spare.give(chunk, size, SPARE_MOST) {
                None => {
                    ALIVE[3].fetch_add(1, Ordering::Relaxed);
                    ALIVE[4].fetch_add(size, Ordering::Relaxed);
                }
                Some(chunk) => {
                    ALIVE[1].fetch_sub(1, Ordering::Relaxed);
                    ALIVE[2].fetch_sub(size, Ordering::Relaxed);
                    freed.push(chunk);
                }
            }
        }
    }
    // Freed outside the lock.
    drop(freed);
}

/// What the host keeps for copies in the card's own memory
/// ([`crate::shadow::cards`]): three lists of ours and the compare.
struct CardWork {
    /// Before a submission's lists: what changed on the copies' CPU side
    /// goes to their card side. Those not in use: a plan takes one and
    /// gives it back when its submission has run (`Host::card_done`), so
    /// that submissions sent ahead ([`late`]) each have their own.
    sync: Vec<Prelude>,
    /// After them, in the same submission: the compare of the declared
    /// ranges with their bytes from before. As `sync`; those for a compute
    /// queue (`crate::queues::compute_lists`) second.
    check: [Vec<Prelude>; 2],
    /// After it ran: the pieces that differ come down.
    fetch: Prelude,
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
    /// One dword per piece compared, set where the piece differs: PC
    /// memory, mapped (buffer, mapping, bytes).
    differs: (ID3D12Resource, usize, u64),
    /// Where the pieces that differ are fetched to: PC memory, mapped.
    fetched: Option<(ID3D12Resource, usize, u64)>,
    /// The dwords of `differs` taken by plans whose results were not read
    /// yet.
    taken: u32,
    /// Plans made and not done with (`Host::card_done`).
    out: u32,
    /// The fetch inside flights ([`inflight_fetch`]), if it is on and was
    /// made.
    inflight: Option<CardInflight>,
}

/// What the fetch inside flights needs ([`inflight_fetch`], [`CARD_FETCH`]).
struct CardInflight {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
    /// PC memory, mapped (buffer, mapping, bytes): dword 0 the counter of
    /// tickets, then one dword per dword of `CardWork::differs`, the entry
    /// of that piece.
    table: (ID3D12Resource, usize, u64),
    /// PC memory, mapped (buffer, mapping, slots of [`INFLIGHT_SLOT`]
    /// bytes): where the pieces come down.
    fetched: (ID3D12Resource, usize, u32),
    /// Every ticket below it belongs to a landed flight: its slot may be
    /// written over. Raised by the thread that lands flights; read when a
    /// compare's list is recorded (an older value only gives fewer slots).
    landed: u32,
    /// What fetches the old way brought (copy, offsets, and the highest
    /// send whose lists were surely on the queue ahead of the fetch: its
    /// order of the queue less one). A flight sent at or before that ran
    /// ahead of the fetch, so the CPU's side holds those bytes as the card
    /// had them after the flight, or newer: the flight's own slot is older
    /// there and is not merged there. Dropped once every flight sent up to
    /// it has landed.
    brought: Vec<(std::sync::Arc<crate::shadow::Shadow>, usize, usize, u64)>,
}

// SAFETY: D3D12 objects (free-threaded) and persistent mappings, used only
// under the submission lock.
unsafe impl Send for CardWork {}

static CARD_WORK: Mutex<Option<CardWork>> = Mutex::new(None);

pub(crate) fn root_param_constants(
    shader_register: u32,
    num_32bit_values: u32,
) -> D3D12_ROOT_PARAMETER {
    D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            Constants: D3D12_ROOT_CONSTANTS {
                ShaderRegister: shader_register,
                RegisterSpace: 0,
                Num32BitValues: num_32bit_values,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    }
}

pub(crate) fn root_param_descriptor(
    parameter_type: D3D12_ROOT_PARAMETER_TYPE,
    shader_register: u32,
) -> D3D12_ROOT_PARAMETER {
    D3D12_ROOT_PARAMETER {
        ParameterType: parameter_type,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR {
                ShaderRegister: shader_register,
                RegisterSpace: 0,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    }
}

/// Serializes and creates a root signature from `params` without relying on
/// HLSL `[RootSignature(...)]`, which Wine's `vkd3d-shader` drops.
pub(crate) fn root_signature_from_params(
    device: &ID3D12Device,
    params: &[D3D12_ROOT_PARAMETER],
) -> windows::core::Result<ID3D12RootSignature> {
    let desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: params.len() as u32,
        pParameters: params.as_ptr(),
        NumStaticSamplers: 0,
        pStaticSamplers: std::ptr::null(),
        Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
    };
    // SAFETY: `desc` points at the live `params` slice and the serialized
    // blob bytes are consumed completely before `blob` is dropped.
    unsafe {
        let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
        D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
        let blob = blob.ok_or_else(windows::core::Error::empty)?;
        let bytes =
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
        device.par_made(9).CreateRootSignature(0, bytes)
    }
}

pub(crate) fn card_compare_root_signature(
    device: &ID3D12Device,
) -> windows::core::Result<ID3D12RootSignature> {
    root_signature_from_params(
        device,
        &[
            root_param_constants(0, 6),
            root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 0),
            root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 0),
            root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 1),
        ],
    )
}

/// [`CARD_FETCH`]'s root signature: 8 constants, the copy, the tickets'
/// table, the slots and the compare's results.
pub(crate) fn card_fetch_root_signature(
    device: &ID3D12Device,
) -> windows::core::Result<ID3D12RootSignature> {
    root_signature_from_params(
        device,
        &[
            root_param_constants(0, 8),
            root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 0),
            root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 0),
            root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 1),
            root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 2),
        ],
    )
}

/// The compare of a declared range of a copy in the card's memory with
/// its bytes from before, a group of 64 threads per 64 KiB piece (cut at
/// multiples of 64 KiB of title memory, as `Shadow::card_piece` cuts
/// them): `differs` gets a dword per piece, 1 where a byte differs. The
/// constants: the first piece, where the copy starts in its piece 0, the
/// copy's buffer in bytes (a multiple of 64 KiB), the pieces, the first
/// piece's dword in `differs` in bytes, and 0 (the hashes are stored) or
/// else compared with those stored (2: and then stored). `hashes` holds
/// 16 bytes per piece: the hash of its bytes when they were last sent up
/// (or hashed whole, the first time). The offsets are widened to 16 bytes;
/// buffers are multiples of 64 KiB, and a piece flagged for a byte just
/// outside the range costs a fetch that finds nothing.
///
/// The threads take the piece's 16-byte steps in turn, 64 each, and their
/// hashes are summed. One thread per piece made 4,096 loads one after the
/// other, so a pass took milliseconds however few its pieces, and a wide
/// one left the card's load units waiting. A change in the steps of one
/// thread always changes that thread's hash; the last mixing keeps changes
/// in several threads from cancelling out in the sum.
/// Written with structured buffers of dwords, the root signature
/// [`card_compare_root_signature`]'s, a group's hashes summed by its first
/// thread from shared memory, no atomics there: the author's
/// `ByteAddressBuffer`/`Load4` form and embedded root signature are not
/// taken by Wine's own compiler (vkd3d-shader, `D3DCOMPILER_DLL=`); under Wine
/// Microsoft's is loaded. Whether Wine's takes the shared memory and
/// the group barrier is not checked. A compile failure turns copies in the
/// card's memory off (`make_card_work`).
/// shortcut: the final mixing is not one-to-one, so a change in one thread's
/// steps changes its hash before that mixing, not certainly after it.
pub(crate) const CARD_COMPARE_WIDE: &str = include_str!("hlsl/card_compare.hlsl");

/// Whether the pieces a flight's compare flags come down to the PC inside
/// the flight itself: with [`late`].
///
/// With the relay the thread that lands flights fetched the flagged pieces
/// with a list of its own on the host's queue, the one the submitting
/// thread keeps filling: the fetch ran behind every flight sent meanwhile.
/// Measured on an RTX 3070 Laptop: 140.9 ms a frame of that thread waiting
/// for fetches, for 63 pieces (3.2 MB) in about five fetches, some 28 ms a
/// fetch spent queued behind newer flights; and the submitting thread
/// waited 81.7 ms a frame in "title memory read" settles for that thread.
///
/// So the compare's list does the fetch: right behind the
/// compare, [`CARD_FETCH`] copies each piece it flagged into a slot of a
/// buffer in the PC's memory ([`CardInflight`]), so when the flight's fence
/// is reached its bytes are there, and the landing merges them
/// (`Shadow::card_merge_relay`) with no list, signal or wait of its own.
/// The merge's "fetched after" is the flight's own send number
/// (`CardPlan::sent_as`): see [`Host::relay_card_back`] for why that is
/// exact and when a landing falls back to the old fetch.
///
/// One run (RTX 5090, fetching inside flights): 1,446 pieces (89 MB) a frame merged with no
/// fetch of their own, none fetched the old way, none overflowing the
/// slots; the relay's waits for fetches went from 78.8 ms a frame (in an earlier run) to
/// 0, the settles for title memory read from 77 to 44 ms a frame, the frame
/// from 255-310 ms to 210-232 ms, the picture right. What it costs where
/// nothing is flagged: one dispatch of one group per compared piece, behind
/// the compare in the same list, that writes the piece's table entry.
fn inflight_fetch() -> bool {
    late()
}

/// The bytes of the PC's memory pieces fetched inside flights go to
/// ([`inflight_fetch`]): 64 MiB, 1,024 slots ([`inflight_slots`]). A
/// flight whose flagged pieces find no free slot lands the old way.
const INFLIGHT_FETCH_BYTES: u64 = 64 << 20;

/// A slot of [`CARD_FETCH`]: a 64 KiB piece as the compare cuts it, widened
/// to 16 bytes at both ends (one more 16-byte step where the copy does not
/// start at a multiple of 16 in its piece).
pub(crate) const INFLIGHT_SLOT: u64 = (64 << 10) + 16;

/// The slots for `bytes` asked of [`INFLIGHT_FETCH_BYTES`]: one per 64 KiB,
/// rounded down to a power of two (at least 1, at most 2^15: the shader's
/// byte offsets into the slots are 32-bit), so that
/// `ticket % slots` runs on without a jump when the 32-bit ticket wraps
/// (2^32 is a multiple of it; with 1,023 slots it would jump by 4 and two
/// tickets in the air could share a slot). The buffer is `slots` times
/// [`INFLIGHT_SLOT`], a little over `bytes`.
pub(crate) fn inflight_slots(bytes: u64) -> u32 {
    let wanted = (bytes >> 16).clamp(1, 1 << 15);
    1u32 << (63 - wanted.leading_zeros())
}

/// [`CARD_FETCH`]'s table entry for a piece the compare did not flag.
pub(crate) const INFLIGHT_NONE: u32 = 0xffff_ffff;

/// Where piece `i` of `span` starts in its [`CARD_FETCH`] slot, as an
/// offset of the copy: the compare's lower bound of the piece, widened down
/// to 16 bytes ([`CARD_COMPARE_WIDE`], before clamping to the declared range).
/// What `Shadow::card_piece` gives for the piece lies at or above it, and
/// within [`INFLIGHT_SLOT`] of it.
pub(crate) fn inflight_piece_from(span: &crate::shadow::CardSpan, i: u32) -> usize {
    let lo = (span.first + i) as usize * 65536;
    let lo = lo.saturating_sub(span.skew as usize);
    lo & !15
}

/// Whether the ticket `k` of [`CARD_FETCH`]'s counter gets a slot, with
/// every ticket below `floor` landed and `slots` slots: the slot is
/// `k % slots`. The tickets of flights still in the air are at or above
/// `floor` (they are taken in the order the compares run, which is the
/// line's: two compares on different host queues are ordered by a wait,
/// [`meet`]; and flights land in the line's order), so two that get a
/// slot are fewer than `slots` apart and never share one. The arithmetic
/// of the shader.
pub(crate) fn inflight_gets_slot(k: u32, floor: u32, slots: u32) -> bool {
    k.wrapping_sub(floor) < slots
}

/// The fetch inside a flight ([`inflight_fetch`]), run in the compare's list
/// right behind the compare of a declared range (a UAV barrier between):
/// one group per piece (looping where a range has more than 65,535); where
/// `differs` flags the piece, its first thread takes a ticket of the
/// counter (`table`'s dword 0) and, if [`inflight_gets_slot`], the group
/// copies the piece, cut and widened as the compare hashes it, into slot
/// `ticket % slots` of `fetched`. Every piece's entry in `table` (dword 1 +
/// its dword in `differs`) is written: the ticket, also one that got no
/// slot (the landing repeats the test with the plan's `landed`), or
/// [`INFLIGHT_NONE`].
/// Written as [`CARD_COMPARE_WIDE`] is (structured buffers of dwords, the root
/// signature [`card_fetch_root_signature`]'s), not as the author's
/// `ByteAddressBuffer` form with an embedded root signature, which Wine's
/// own compiler does not take.
pub(crate) const CARD_FETCH: &str = include_str!("hlsl/card_fetch.hlsl");

/// Since the last frame-rate line, of our own passes over copies in the
/// card's memory: hash passes after ranges were sent up, the pieces they
/// hashed, and compare passes after the lists.
static CARD_PASSES: [std::sync::atomic::AtomicU64; 3] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 3];

/// One declared range of a copy in the card's memory, in a submission.
struct CardRange {
    shadow: std::sync::Arc<crate::shadow::Shadow>,
    /// As declared (title addresses), for the statistics.
    declared: (usize, usize),
    span: crate::shadow::CardSpan,
    /// Its first piece's dword in the compare's results.
    at: u32,
    /// Whether the card compares it; else every piece is fetched.
    compared: bool,
}

/// What a submission does for copies in the card's memory.
struct CardPlan {
    ranges: Vec<CardRange>,
    /// The compare, run after the submission's lists.
    check: Option<ID3D12CommandList>,
    /// The copies whose card side was brought up to date, alive until the
    /// submission has run.
    _synced: Vec<std::sync::Arc<crate::shadow::Shadow>>,
    /// The lists of ours the plan recorded (for the compare, whether it is
    /// a compute list; the list), given back by `Host::card_done`.
    lists: Vec<(Option<bool>, Prelude)>,
    /// With [`late`], the number of this plan's send of changed ranges
    /// (`QUEUE_ORDER`); else 0.
    sent_as: u64,
    /// Whether the compare's list fetches the flagged pieces itself
    /// ([`inflight_fetch`]): every compared range has its [`CARD_FETCH`].
    inflight: bool,
    /// The `CardInflight::landed` its [`CARD_FETCH`] was told: which of its
    /// tickets got a slot ([`inflight_gets_slot`]).
    inflight_landed: u32,
}

/// What made a copy or fill step (`Step::Copy`, `Step::Fill`), for the
/// steps' counts (`crate::safecopy::steps_line`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum StepFrom {
    /// The title's buffer-region copy (`list.rs`, `copy_buffer_region`).
    CopyRegion,
    /// The title's copy of a whole buffer (`list.rs`, `copy_resource`).
    CopyResource,
    /// A constant buffer view in a descriptor table (`draw.rs`).
    FillTable,
    /// A root constant buffer view not on 256 bytes (`draw.rs`,
    /// `root_view`).
    FillRoot,
    /// A block the list handed out to the title (`draw.rs`,
    /// `upload_view`).
    FillUpload,
    /// A texture copy's source footprint in a buffer (`list.rs`).
    FillFootprint,
}

impl StepFrom {
    #[cfg(feature = "diagnostics")]
    pub(crate) const N: usize = 6;
    #[cfg(feature = "diagnostics")]
    pub(crate) const ALL: [StepFrom; Self::N] = [
        Self::CopyRegion,
        Self::CopyResource,
        Self::FillTable,
        Self::FillRoot,
        Self::FillUpload,
        Self::FillFootprint,
    ];

    #[cfg(feature = "diagnostics")]
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::CopyRegion => "title buffer-region copies",
            Self::CopyResource => "title whole-buffer copies",
            Self::FillTable => "fills for table constant views",
            Self::FillRoot => "fills for root constant views not on 256 bytes",
            Self::FillUpload => "fills of upload blocks",
            Self::FillFootprint => "fills of texture copy footprints",
        }
    }
}

/// One piece of submission-time work, in recorded order.
enum Step {
    /// A copy into title memory (destination, source, bytes, what made
    /// it): the title's buffer copies, which later refreshes must see.
    Copy(usize, usize, usize, StepFrom),
    /// A copy of title memory into the list's own upload memory
    /// (destination, source, bytes, what made it).
    Fill(usize, usize, usize, StepFrom),
    /// Brings a range (address, bytes) of a buffer's host copy up to date:
    /// once per submission, whichever lists ask, until a `Copy` or `Run`
    /// intervenes. With who asked (diagnostics, `crate::askwhy`).
    Refresh(std::sync::Arc<crate::shadow::Shadow>, usize, usize, Ask),
    /// Work that may write title memory.
    Run(Box<dyn Fn() + Send>),
    /// Work that writes host memory only.
    Host(Box<dyn Fn() + Send>),
    /// Work that writes host memory only, reading title memory `(address, bytes)`.
    HostRead(usize, usize, Box<dyn Fn() + Send>),
    /// Shaders write a range (address, bytes) of a buffer's host copy.
    GpuWrite(std::sync::Arc<crate::shadow::Shadow>, usize, usize),
    /// Brings exactly a range (address, bytes) of a buffer's host copy up
    /// to date, copied whole from title memory with nothing asked of the
    /// guards: a root view read by the engine's size (`crate::rootsize`).
    /// The checks of submissions sent ahead ([`late`]) take it as a read of
    /// title memory, as they take a `Refresh`; it is never done on the card
    /// behind the flights ([`plan_card_order`]).
    Exact(std::sync::Arc<crate::shadow::Shadow>, usize, usize, Ask),
}

/// Host copies a list holds as one: the pass over the heap's buffer views
/// names thousands of them a frame, nearly all the same as the frame before
/// (`crate::draw::State::heap_pass`), which keeps them in such groups and
/// makes a group anew only when one of its copies changes.
pub(crate) type HeldGroup = std::sync::Arc<Vec<std::sync::Arc<crate::shadow::Shadow>>>;

/// What a list does on the CPU when it is submitted: copies between host
/// memory regions (title buffers, upload buffers and buffer copies), and
/// the upload buffers its GPU commands read, kept until the list is reset.
#[derive(Default)]
struct Deferred {
    /// Destination, source, bytes.
    copies: Vec<Step>,
    uploads: Vec<ID3D12Resource>,
    /// The bytes of `uploads` (counted in [`ALIVE`] while they are held).
    upload_bytes: u64,
    /// Host objects the list's commands name (pipelines, root signatures,
    /// descriptor heaps): the title may release its objects before it
    /// submits the list.
    kept: Vec<windows::core::IUnknown>,
    /// The objects of `kept`, by interface pointer: each is kept once
    /// however often the list's commands name it.
    kept_ids: FastSet<usize>,
    /// Host copies whose card buffer is the layer's that the list's commands
    /// read or write, each once, by pointer ([`HostList::hold_copy`]).
    copies_held: FastMap<usize, std::sync::Arc<crate::shadow::Shadow>>,
    /// Some of them, each at the place its address falls on, 0 for none: one
    /// asked again ([`HostList::hold_copy`]) is found with no look at the map.
    held_lately: [usize; 32],
    /// Host copies held many at a time ([`HostList::hold_groups`]), apart from `copies_held`.
    groups_held: Vec<HeldGroup>,
    /// What else the list's commands need alive until it has run: a DLSS
    /// feature it evaluated (`crate::dlss`).
    held: Vec<Box<dyn std::any::Any + Send>>,
    /// Buffer ranges refreshed since the last title copy (host copy,
    /// address, bytes): refreshing them again would find the same bytes.
    refreshed: FastSet<(usize, usize, usize)>,
    /// Textures the list has used ([`HostList::first_use`]).
    textures: FastSet<usize>,
    /// Bottom-of-pipe writes, done once the list has run: address, what,
    /// bytes.
    writes: Vec<(usize, crate::queue::Written, usize)>,
    /// Textures read back (texture to buffer copies), done once the list
    /// has run: the host buffer the list copies the texels into, the title
    /// memory they go to, the bytes of a row, the rows, the title's row
    /// pitch.
    backs: Vec<(ID3D12Resource, usize, [usize; 3])>,
    /// For `crate::copyback`: the textures the list moved into a write
    /// state, by resource, with their host copies.
    wrote: FastMap<usize, std::sync::Arc<crate::resource::HostTexture>>,
    /// For `crate::copyback`: the copies into textures' readback buffers
    /// recorded behind the list's submission, counted once it has run.
    texture_backs: Vec<crate::copyback::Back>,
    /// For `crate::copyback`: the ranges of readback objects the list
    /// declared written (copy, start, end), one entry per copy spanning
    /// them.
    readbacks: Vec<(std::sync::Arc<crate::shadow::Shadow>, usize, usize)>,
    /// For `crate::copyback`: the copies of readback objects recorded
    /// behind the list's submission, landed once it has run.
    readback_backs: Vec<crate::copyback::readbacks::Back>,
    /// Whether the indirect-work budget is zeroed for this recording (a
    /// step on the CPU, or in the list for the card's copy).
    budget_zeroed: bool,
    /// The bytes of the indirect scratch buffer the clamps of this
    /// recording wrote, from its start ([`HostList::indirect_slot`]).
    indirect_used: u64,
    /// Buffer objects (`crate::bufobj`) the list used while a write lock
    /// on them was open, each once: their bytes go up at its submission.
    open_uses: Vec<std::sync::Arc<crate::bufobj::Object>>,
    /// Fills of table constant views done at the list's close instead of
    /// as steps (`crate::fillclose`).
    at_close: crate::fillclose::AtClose,
    /// Diagnostics: the constants the list reads in the heap view, and
    /// their bytes at its submission (`crate::constcheck`).
    #[cfg(feature = "diagnostics")]
    heap_constants: crate::constcheck::Held,
    /// Diagnostics, with the fed heap's check: the ranges of the fed heap
    /// the list's binds read, compared at its submission with what went up
    /// (`crate::heapfeed::Reads`).
    #[cfg(feature = "diagnostics")]
    fed_reads: crate::heapfeed::Reads,
    /// The list ends at a bottom-of-pipe value write that a queue may wait
    /// for (`crate::list`'s cut at such a write): its submission signals
    /// the host queue's fence right behind it ([`Host::submit`]).
    ends_at_write: bool,
}

impl Deferred {
    /// Holds `buffer` (`size` bytes of upload memory) until the list is
    /// reset.
    fn hold_upload(&mut self, buffer: ID3D12Resource, size: u64) {
        ALIVE[6].fetch_add(1, Ordering::Relaxed);
        ALIVE[7].fetch_add(size, Ordering::Relaxed);
        self.upload_bytes += size;
        self.uploads.push(buffer);
    }
}

impl Deferred {
    /// What dropping it and taking a new one did, keeping the containers'
    /// capacity ([`Reuse`]): the counts of [`Drop`] first, then each field
    /// in the order of its declaration, the order they were dropped in.
    fn clear(&mut self) {
        let Deferred {
            copies,
            uploads,
            upload_bytes,
            kept,
            kept_ids,
            copies_held,
            held_lately,
            groups_held,
            held,
            refreshed,
            textures,
            writes,
            backs,
            wrote,
            texture_backs,
            readbacks,
            readback_backs,
            budget_zeroed,
            indirect_used,
            open_uses,
            at_close,
            #[cfg(feature = "diagnostics")]
            heap_constants,
            #[cfg(feature = "diagnostics")]
            fed_reads,
            ends_at_write,
        } = self;
        ALIVE[6].fetch_sub(uploads.len() as u64, Ordering::Relaxed);
        ALIVE[7].fetch_sub(*upload_bytes, Ordering::Relaxed);
        copies.reuse();
        uploads.reuse();
        *upload_bytes = 0;
        kept.reuse();
        kept_ids.reuse();
        copies_held.reuse();
        *held_lately = Default::default();
        groups_held.reuse();
        held.reuse();
        refreshed.reuse();
        textures.reuse();
        writes.reuse();
        backs.reuse();
        wrote.reuse();
        texture_backs.reuse();
        readbacks.reuse();
        readback_backs.reuse();
        *budget_zeroed = false;
        *indirect_used = 0;
        open_uses.reuse();
        at_close.reuse();
        #[cfg(feature = "diagnostics")]
        heap_constants.reuse();
        #[cfg(feature = "diagnostics")]
        fed_reads.reuse();
        *ends_at_write = false;
    }
}

/// The most bytes of capacity one container of a list's ([`Deferred`],
/// `crate::draw::State`) keeps across the list's reset; one that grew
/// past it is let go and starts empty, as every one did before. A list's
/// reset dropped every container, and each recording grew them again
/// (a run's profile: heap allocation 6% of the recording threads'
/// samples, with the vectors' and maps' growth among it). The bound keeps
/// one large recording from holding its memory for the run on a host list
/// that later records little (host lists move between the title's lists
/// through `crate::list`'s idle ones; rtoff1 had 887 alive), and bounds
/// what clearing a map costs (it walks the map's whole capacity). Not
/// measured: how large lists' containers grow.
///
/// Some 50 containers a list and about 1,000 host lists alive put the bound
/// at gigabytes, reached as more lists record more (a 40-minute run: the
/// process heaps 1.7 -> 6.0 GB, every other kind of memory flat). So the
/// bound is `TEMPO_LIST_KEEP_KB` KiB ([`KEEP_KB`] by default; 256 as before).
pub(crate) fn keep_bytes() -> usize {
    static KEEP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);
    match KEEP.load(Ordering::Relaxed) {
        usize::MAX => {
            let kb = std::env::var("TEMPO_LIST_KEEP_KB")
                .ok()
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(KEEP_KB);
            let bytes = kb_to_bytes(kb);
            KEEP.store(bytes, Ordering::Relaxed);
            bytes
        }
        bytes => bytes,
    }
}

/// The default of [`keep_bytes`], KiB.
const KEEP_KB: usize = 256;

fn kb_to_bytes(kb: usize) -> usize {
    kb.saturating_mul(1 << 10).min(usize::MAX - 1)
}

/// The per-list maps' and sets' hasher: their keys are pointers,
/// addresses and small numbers the layer makes, each mixed once
/// (`crate::descriptor::stage::KeyHasher`) in place of SipHash.
pub(crate) type FastHash = std::hash::BuildHasherDefault<crate::descriptor::stage::KeyHasher>;
pub(crate) type FastMap<K, V> = std::collections::HashMap<K, V, FastHash>;
pub(crate) type FastSet<K> = std::collections::HashSet<K, FastHash>;

/// Emptied for the next use, with its capacity kept up to [`keep_bytes`].
/// The elements are dropped in the same order either way.
pub(crate) trait Reuse {
    fn reuse(&mut self);
}

impl<T> Reuse for Vec<T> {
    fn reuse(&mut self) {
        if self.capacity().saturating_mul(std::mem::size_of::<T>()) > keep_bytes() {
            *self = Vec::new();
        } else {
            self.clear();
        }
    }
}

impl<K, V, S: Default> Reuse for std::collections::HashMap<K, V, S> {
    fn reuse(&mut self) {
        if self
            .capacity()
            .saturating_mul(std::mem::size_of::<(K, V)>())
            > keep_bytes()
        {
            *self = Self::default();
        } else {
            self.clear();
        }
    }
}

impl<K, S: Default> Reuse for std::collections::HashSet<K, S> {
    fn reuse(&mut self) {
        if self.capacity().saturating_mul(std::mem::size_of::<K>()) > keep_bytes() {
            *self = Self::default();
        } else {
            self.clear();
        }
    }
}

impl Drop for Deferred {
    fn drop(&mut self) {
        ALIVE[6].fetch_sub(self.uploads.len() as u64, Ordering::Relaxed);
        ALIVE[7].fetch_sub(self.upload_bytes, Ordering::Relaxed);
    }
}

/// Whether a queue's submissions go to the card without a wait for each:
/// always but in the timing run (`TEMPO_GPU_TIMING`, which waits for
/// every list on its own).
///
/// Every submission was prepared, sent, waited for and copied back before
/// the next one was looked at, so the card stood idle while we prepared
/// and we stood idle while it ran: in one run a frame of 446 ms is 134 ms of
/// preparing, 194 ms of waiting and 78 ms of copying back, one after the
/// other, on the one thread that submits.
///
/// So a queue's submission is sent and joins a line of "flights"
/// ([`Flight`]); the thread goes on to the next one while the card runs.
/// A thread of its own ([`relay_worker`]) lands flights as soon as the
/// card has run them, in the order they were sent and without the
/// submission lock: it fetches and merges what their shaders wrote to
/// copies in the card's memory, compares and merges the other copies,
/// frees the flights' ranges, and then does their read-backs, their
/// bottom-of-pipe writes and the fence signals behind them, in the line's
/// order. The submitting thread meanwhile prepares and sends the next
/// submissions. Where the title, or our own preparing, can observe what
/// the flights do, [`Host::settle`] waits until that thread has landed
/// what is in the air. Those points, exactly:
///
/// 1. a synchronous submission of ours ([`Host::execute`]): a read-back or
///    map of a texture, a clear or upload run at once;
/// 2. the next submission reads title memory that a flight's shaders may
///    write: a title buffer copy, a fill of upload memory, a texture's
///    memory, any step that runs code of ours on title memory
///    ([`late_blocked`]); a read that runs no code of ours waits only
///    until the flights that declared that memory have landed, not for
///    everything in the air (the walls of the first room were found drawn
///    in every run with this and in fewer than half without it);
/// 3. the next submission refreshes a range of a host copy that a flight's
///    shaders may write, the title wrote a page of it since it was last
///    copied, and the bytes the title changed cannot be put in beside the
///    flights' writes ([`stale_under_flights`], below);
/// 4. a queue stands at a wait for a memory value that no flight's
///    bottom-of-pipe write is known to satisfy, at an address a flight may
///    write ([`late_met`]);
/// 5. the title blocks on a fence without an event;
/// 6. the flights hold [`LATE_MOST`] host lists: it waits until there are
///    fewer, not until there are none.
///
/// What the title is told (bottom-of-pipe writes, fence values) is told
/// when the card has really run the work, later than before and never
/// earlier; a fence signalled on a queue while flights are in the air is
/// set behind them. A wait for a memory value that a flight's
/// bottom-of-pipe write satisfies counts as met: the waiting part goes to
/// the card behind the fence signal right after the list that ends at the
/// write (the flight's own signal for a write no wait had named when it
/// was recorded), which is the order the wait asks for.
///
/// With every settle done on the thread that holds the submission lock
/// (wait for everything in the air, copy back with the card standing, only
/// then go on preparing) the frame stayed a relay: the card worked about
/// 242 ms of it and one thread prepared, waited and copied back for about
/// 220. What makes landing on another thread safe is in
/// `crate::shadow`'s notes on the relay (ranges counted per flight; a merge that never
/// stores into memory the card may be writing; sends to card copies
/// numbered) and here: flights land in the order of [`LINE`] by one
/// thread, so a later flight's results never reach title memory before an
/// earlier flight's; the compare on the card stores the hash it made, so
/// each flight's compare flags exactly what changed since the compare
/// before it, however late the pieces are fetched; the fetch goes to the
/// queue under [`QUEUE_ORDER`], which says which sends of title bytes the
/// card had received when it ran.
///
/// Where the title wrote a page that lies in a range a flight's shaders
/// may write, the bytes the title changed are found (the page as it is now
/// against what the copy held when the flight was prepared) and put into
/// the copy, and only those: what the flight's shaders write beside them
/// stays (`Shadow::merge_under_writes`). The flights are settled for it
/// only where that cannot be done: memory that is not write-watched, or a
/// copy in the card's memory with more changed runs than a submission
/// should send up one by one. Settling there instead settled the flights
/// five times a frame of twelve in one run, each time with the card's work
/// still to wait for: 172 ms a frame of waiting were left of 200. What
/// differs from settling first: a byte both the title and a flight's
/// shader wrote is the title's if the shader wrote it first, the shader's
/// if it wrote it afterwards; settled first it was always the shader's.
/// The title writing a byte a shader of its own is writing is a race on
/// the console too.
///
/// The present is no point where flights are settled either. The copy to
/// the back buffer is sent as a flight of its own (`Host::execute_own`, a
/// list of its own for each present in the air) and the swap chain is told
/// to present behind it; the queue's call returns, and the card finishes
/// the frame while the title records the next one. What is left out with
/// it: the look whether the presented frame is black (diagnostics; it
/// reads the frame back at once). A frame that is saved or listed is
/// presented the old way. Once every second and a half a submission
/// settles the flights all the same, for the sweep that lets idle host
/// objects go (it needs nothing in the air).
///
/// What it assumes beyond today: memory the title rewrites between two of
/// its submissions, without waiting for the first, may be seen by the
/// first's shaders (as on the console, where the card reads title memory
/// when it runs, not when the list is submitted).
pub(crate) fn late() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TEMPO_GPU_TIMING").is_none())
}

/// Told when something joins [`LINE`], for the thread that lands flights
/// ([`late`]); [`LINE_MOVED`] stays the word for the thread that looks at
/// what queues hold.
static RELAY_MOVED: std::sync::Condvar = std::sync::Condvar::new();

/// Told when flights have landed ([`late`]): who waits for that looks
/// again, and the lander ([`lander`]) takes their lists.
static LINE_LANDED: std::sync::Condvar = std::sync::Condvar::new();

/// With [`late`], the order of what we put on the queue: the number of
/// sends of changed ranges to copies in the card's memory so far
/// (`Host::card_before`). Held from the taking of the ranges until their
/// list is on the queue, and while a fetch of pieces goes to the queue: a
/// fetch sent with the count at N ran behind sends 1..N and ahead of every
/// later one.
static QUEUE_ORDER: Mutex<u64> = Mutex::new(0);

/// The relay's last fetch of card copies' pieces on the graphics queue
/// ([`Host::relay_card_back`]): its fence, the value signalled behind it,
/// and the value the compute queue was last told to wait for
/// ([`Host::behind_fetch`]). Set and read with [`QUEUE_ORDER`] held.
struct FetchMark {
    fence: ID3D12Fence,
    value: u64,
    told: u64,
}
// SAFETY: a D3D12 fence (free-threaded).
unsafe impl Send for FetchMark {}
static RELAY_FETCH: Mutex<Option<FetchMark>> = Mutex::new(None);

/// Since the last frame-rate line, of the thread that lands flights
/// ([`late`]): landings, flights landed, microseconds it waited for the
/// card with nothing to land, microseconds it waited for fetches of card
/// copies' pieces, microseconds of landing in all.
static RELAY_STATS: [std::sync::atomic::AtomicU64; 5] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 5];

/// Since the last frame-rate line, with [`inflight_fetch`]: pieces merged
/// from the slots their flights fetched them to, their bytes, landings that
/// went the old way because a plan's pieces overflowed the slots, and
/// landings that fetched the old way (for any reason, overflow too).
static INFLIGHT_STATS: [std::sync::atomic::AtomicU64; 4] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 4];

/// After a fetch the old way taken with the queue's count at `after`, for
/// plans whose highest send is `landed`: up to which send the notes of
/// sends to card copies may go (`crate::shadow::relay_fetched`).
///
/// Without [`inflight_fetch`] every later merge is of a later fetch, whose
/// count is `after` or more: notes up to `after` are of no use, as before.
/// With it, a flight still in the air, sent before the fetch, merges its
/// own slot with "fetched after" its own send, which may be below `after`:
/// it needs the notes of the sends between, or it takes the title's bytes
/// that went up in them for its shaders' writes and puts its older card
/// bytes over them. (Flights 5, 6, 7 in the air; 5 lands the old way with
/// the count at 7; a title byte went up in send 7 into a piece 6's shaders
/// write; 6 lands from its slot, which holds that byte from before send 7.)
/// So the mark goes only to the landed plans' highest send: every flight
/// still to land was sent after it, and every later fetch the old way
/// takes a count at least that high. (`CardInflight::brought` is another
/// matter: the card's bytes the fetch put in the CPU's side, not the
/// title's.)
pub(crate) fn fallback_fetched_mark(inflight: bool, after: u64, landed: Option<u64>) -> u64 {
    match (inflight, landed) {
        (false, _) => after,
        (true, Some(landed)) => landed.min(after),
        (true, None) => 0,
    }
}

/// The landed mark of [`CARD_FETCH`]'s tickets after ticket `k` landed: one
/// past `k` if that is ahead of `landed`, in wrapping order (tickets in the
/// air are always within 2^31 of the mark), else `landed`.
pub(crate) fn inflight_raise(landed: u32, k: u32) -> u32 {
    let next = k.wrapping_add(1);
    if (next.wrapping_sub(landed) as i32) > 0 {
        next
    } else {
        landed
    }
}

/// With [`inflight_fetch`], after a landing merged (either way): the tickets
/// these plans' fetches took are landed, and their slots may be written
/// over. Plans land in the line's order and tickets are taken in the
/// order the compares run (a UAV barrier opens every compare's list, and
/// two compares on different host queues are ordered by a wait, [`meet`]),
/// which is the line's, so every ticket of a plan in the air is ahead of
/// these.
///
/// The counter is never reset and wraps after 2^32 tickets: the mark is
/// raised in wrapping order ([`inflight_raise`]), and the slots are a power
/// of two, so `k % slots` runs on across the wrap. shortcut: ticket
/// 0xffff_ffff reads as [`INFLIGHT_NONE`]; a flagged piece that draws it
/// copies nothing and its landing goes the old way, once every 2^32.
fn inflight_tickets_landed(plans: &[&CardPlan]) {
    let mut work = CARD_WORK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(work) = work.as_mut() else {
        return;
    };
    let dwords = (work.differs.2 / 4) as usize;
    let Some(inflight) = work.inflight.as_mut() else {
        return;
    };
    // SAFETY: the mapping of the tickets; these plans' fetches have run.
    let table =
        unsafe { std::slice::from_raw_parts((inflight.table.1 as *const u32).add(1), dwords) };
    for plan in plans.iter().filter(|p| p.inflight) {
        for r in plan.ranges.iter().filter(|r| r.compared) {
            for p in 0..r.span.pieces {
                if let Some(&k) = table.get((r.at + p) as usize)
                    && k != INFLIGHT_NONE
                {
                    inflight.landed = inflight_raise(inflight.landed, k);
                }
            }
        }
    }
    // Every flight still to land was sent after these: what fetches the old
    // way brought up to them concerns none of them.
    if let Some(last) = plans.iter().map(|p| p.sent_as).max() {
        inflight.brought.retain(|b| b.3 > last);
    }
}

/// Of the line's things in order (a flight: its host queue and the value
/// signalled on that queue's fence behind it; a write or a signal behind a
/// flight: `None`): how many, from the front, can be landed when the card
/// has reached `completed` on each queue's fence: everything ahead of the
/// first flight it has not run. A later flight never lands before an
/// earlier one, whichever queue each ran on, and what follows a flight (its
/// bottom-of-pipe writes, signals) never before the flight.
fn landable(line: &[Option<(usize, u64)>], completed: [u64; 2]) -> usize {
    line.iter()
        .position(|f| f.is_some_and(|(q, f)| f > completed[q]))
        .unwrap_or(line.len())
}

/// For one plan of copies in the card's memory, with [`late`]: `flags`
/// holds, for every piece of every range of the plan, the copy, the
/// piece's number in the copy and whether the compare flagged it there (or
/// did not run). The pieces to fetch, under whichever range: all of them
/// flagged under any. Two ranges of a plan may hold parts of the same
/// 64 KiB piece; the compare hashes the whole piece for each and stores
/// the hash, so the second of them may find it stored already and not
/// flag it.
fn flagged_pieces(flags: &[(usize, u32, bool)]) -> std::collections::HashSet<(usize, u32)> {
    flags.iter().filter(|f| f.2).map(|f| (f.0, f.1)).collect()
}

/// The most host lists in the air before the submitting thread waits for
/// fewer (128 stopped the submitting thread twice a frame for 92-103 ms in
/// all while the card stood idle 64-113 ms a frame, in three runs;
/// 32 settled the flights three times a
/// frame in one run and 64 still 1.3-1.7 times in another, with 12,919 tables
/// asked and none refused; watch "tables asked, N refused"): their dynamic
/// descriptor slots, upload
/// memory and scratch chunks are held until then, and a frame's lists held
/// all at once ran the slots out before.
const LATE_MOST: usize = 256;

/// bandaid: [`LATE_MOST`], or `TEMPO_LATE_MOST` (pieces of lists, `crate::defer`, make a frame's
/// host lists more than its title lists: 202 title lists a frame were about 260 host lists
/// with pieces of 128 draws).
fn late_most() -> usize {
    static MOST: OnceLock<usize> = OnceLock::new();
    *MOST.get_or_init(|| {
        std::env::var("TEMPO_LATE_MOST")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .map_or(LATE_MOST, |n| n.clamp(32, 4096))
    })
}

/// Per host copy, the ranges a submission's shaders may write, as declared
/// (address, end).
type Declared = (std::sync::Arc<crate::shadow::Shadow>, Vec<(usize, usize)>);

/// Per host copy, ranges (address, end) a submission's card copies wrote
/// from another host copy ([`refresh_late`]), and that copy: kept closed
/// to the copy's refreshes until the submission lands, with nothing put
/// back into title memory from them (the other copy's own flight puts the
/// same bytes there). Until then they count as that other copy's writes
/// in the air.
type Closed = (
    std::sync::Arc<crate::shadow::Shadow>,
    Vec<(usize, usize)>,
    std::sync::Arc<crate::shadow::Shadow>,
);

/// A submission's [`Closed`] ranges, from its lists' notes, each once.
fn closed_ranges(runs: &[&HostList]) -> Vec<Closed> {
    let mut out: Vec<Closed> = Vec::new();
    for list in runs {
        for (copy, address, len, from) in list
            .card_closed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
        {
            let range = (*address, *address + *len);
            match out.iter_mut().find(|(c, _, f)| {
                std::sync::Arc::ptr_eq(c, copy) && std::sync::Arc::ptr_eq(f, from)
            }) {
                Some((_, ranges, _)) => {
                    if !ranges.contains(&range) {
                        ranges.push(range);
                    }
                }
                None => out.push((copy.clone(), vec![range], from.clone())),
            }
        }
    }
    out
}

/// What flights' [`Closed`] ranges add to the line: (address, end) and
/// (owner, address, end), the owner the copy the bytes came from.
fn closed_in_line(closed: &[Closed]) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
    closed.iter().flat_map(|(_, ranges, from)| {
        ranges
            .iter()
            .map(move |&(a, b)| (std::sync::Arc::as_ptr(from) as usize, a, b))
    })
}

/// A landed flight's declared ranges released: each declared range of a
/// copy once ([`crate::shadow::Shadow::copy_back_done`]), whether its
/// shaders write it (`back`), its card copies do ([`Closed`]), or both.
///
/// Each submission that declares a range counts once in the copy's
/// flights' counts, however it declares it (`writing` or `closing`, any
/// number of times). The landing released `back` and then each `Closed`
/// group: a range in both (a title buffer copy done on the card,
/// [`copy_late`], whose destination is also a piece of a refresh done on
/// the card, [`refresh_late`]) or in two groups was released twice, and
/// with another flight in the air holding it too, that flight's hold went
/// with it: the range open to refreshes (title bytes over what its
/// shaders write), its bytes taken again for a later snapshot, and with
/// nothing else declared the snapshot given back while that flight was
/// still to be compared with it.
///
/// The pages a flight's card copies wrote from another copy ([`Closed`])
/// keep that copy's bytes, and stay noted current, until the title writes
/// them: where the other copy's bytes were not the title's (bytes of it
/// the write watch did not flag, a merge left with title memory not
/// there), nothing takes the title's again.
///
/// With diagnostics, each range that is no longer held though a flight
/// still in the air declared it is said (`crate::shadow::RACE` 0), and
/// ranges that were released twice are counted (1) either way.
fn release(flight: &Flight) {
    let mut all: Vec<Declared> = flight.back.clone();
    for (shadow, ranges, _) in &flight.closed {
        match all
            .iter_mut()
            .find(|(s, _)| std::sync::Arc::ptr_eq(s, shadow))
        {
            Some((_, list)) => {
                for range in ranges {
                    if list.contains(range) {
                        let number = flight.number;
                        crate::shadow::race(1, || {
                            format!(
                                "flight {number}: {range:x?} both written and closed, or closed twice"
                            )
                        });
                    } else {
                        list.push(*range);
                    }
                }
            }
            None => all.push((shadow.clone(), ranges.clone())),
        }
    }
    for (shadow, ranges) in &all {
        shadow.copy_back_done(ranges);
    }
    #[cfg(feature = "diagnostics")]
    {
        let open: Vec<(&std::sync::Arc<crate::shadow::Shadow>, (usize, usize))> = all
            .iter()
            .flat_map(|(shadow, ranges)| ranges.iter().map(move |&range| (shadow, range)))
            .filter(|(shadow, range)| !shadow.holds(*range))
            .collect();
        if open.is_empty() {
            return;
        }
        let line = line();
        for (shadow, range) in open {
            let held = line.line.iter().find_map(|item| match item {
                Late::Run(f)
                    if f.back
                        .iter()
                        .any(|(s, r)| std::sync::Arc::ptr_eq(s, shadow) && r.contains(&range))
                        || f.closed.iter().any(|(s, r, _)| {
                            std::sync::Arc::ptr_eq(s, shadow) && r.contains(&range)
                        }) =>
                {
                    Some(f.number)
                }
                _ => None,
            });
            if let Some(later) = held {
                let number = flight.number;
                crate::shadow::race(0, || {
                    format!(
                        "flight {number} released {range:x?}, which flight {later} in the air declared"
                    )
                });
            }
        }
    }
}

/// What [`Host::submit`] hands back for a submission it sent and did not
/// wait for.
struct Sent {
    /// Its number among the submissions started.
    number: u64,
    /// The host queue its lists went to (`crate::queues`), and the value
    /// signalled on that queue's fence behind them.
    queue: usize,
    fence: u64,
    card: Option<CardPlan>,
    back: Vec<Declared>,
    /// Ranges its card copies wrote from other copies ([`Closed`]).
    closed: Vec<Closed>,
    /// Title memory ranges written by its texture read-backs on landing.
    backs: Vec<(usize, usize)>,
    /// Its bottom-of-pipe writes: address, what, bytes, and the value of
    /// its host queue's fence signalled behind the list that holds the
    /// write (at most `fence`: a list that ends at a write a queue may wait
    /// for ends a group of the submission's lists, [`Host::submit`]).
    writes: Vec<(usize, crate::queue::Written, usize, u64)>,
    /// What its lists touch, for the other host queue's work sent while
    /// it may run.
    touch: Option<Box<Touch>>,
    /// The marks of its lists of the layer's own (`crate::cardzones`).
    layers: Vec<crate::cardzones::Layer>,
    /// How its lists were sent (`crate::cardzones::sent_at`).
    sent_at: crate::cardzones::Sending,
}

/// A submission on the card that has not been waited for ([`late`]): its
/// host lists, taken from the title's (which it may reset meanwhile), and
/// what is to be done once it has run.
struct Flight {
    number: u64,
    /// The host queue its lists run on (`crate::queues`), and the value
    /// signalled on that queue's fence behind them.
    queue: usize,
    fence: u64,
    lists: Vec<crate::list::Detached>,
    order: Vec<usize>,
    card: Option<CardPlan>,
    back: Vec<Declared>,
    closed: Vec<Closed>,
    backs: Vec<(usize, usize)>,
    /// As [`Sent`]'s.
    touch: Option<Box<Touch>>,
    /// As [`Sent`]'s, landed with its lists.
    layers: Vec<crate::cardzones::Layer>,
    /// As [`Sent`]'s.
    sent_at: crate::cardzones::Sending,
}

/// What a submission's own work beside the title's commands did, for the
/// order between the host queues: the title textures its copies of
/// textures read back (`crate::copyback::behind`) took to a copy layout
/// and back (by host copy), and the host copies its fills on the card
/// read.
#[derive(Default)]
struct PreludeNotes {
    moves: Vec<usize>,
    read: Vec<usize>,
}

/// A texture as a submission uses it ([`Touch`]).
#[derive(Clone, Copy)]
struct TexUse {
    /// A list writes it ([`Named`]'s); else the lists only read it or
    /// state its layout.
    write: bool,
    /// The layer takes it to a copy layout and back behind the lists, for
    /// the copy of a texture read back (`crate::copyback::behind`): the
    /// one layout change that is not the title's.
    bracket: bool,
}

/// What a submission's lists and the layer's work in them touch, as far as
/// the layer tracks it: the textures they name and those the layer takes
/// to a copy layout, the ranges of host copies they bring up to date
/// and those their shaders and card copies write, what the layer's copies
/// on the card read, the copies of memory the GPU owns they name, the
/// copies their compare in the card's memory reads, the copies their fills
/// on the card read. What shaders read through views they pick from a heap
/// by a computed index is not in it.
#[derive(Default)]
struct Touch {
    textures: FastMap<usize, TexUse>,
    /// By host copy (its pointer): title address ranges, sorted and joined.
    reads: FastMap<usize, Vec<(usize, usize)>>,
    writes: FastMap<usize, Vec<(usize, usize)>>,
    /// What the layer's copies on the card read ([`HostList::card_constants`],
    /// the card copies of [`refresh_late`]).
    steps: FastMap<usize, Vec<(usize, usize)>>,
    /// Copies of memory the GPU owns and buffer objects the lists name
    /// (read or written: not told apart), a copy as often as lists name it,
    /// and those they hold by groups. Few ask ([`Touch::names`]): not a set,
    /// which some 6,000 copies a frame were put into for nothing.
    held: Vec<usize>,
    groups: Vec<HeldGroup>,
    /// The host copies the compare in the card's memory reads.
    card: FastSet<usize>,
    /// The host copies the fills of [`fill_late`] read in the preludes.
    fills: FastSet<usize>,
    /// Whether any list in this submission read or wrote host ray-tracing
    /// acceleration structures / positions pools.
    rt_read: bool,
    rt_write: bool,
    /// A submission of structure builds alone ([`HostList::structures`]): no shader runs in it,
    /// and what of the title's it reads lies in the copies it holds.
    builds: bool,
    /// The value of its host queue's fence signalled last before its
    /// lists: its marks (the signals behind its groups,
    /// [`Host::send_groups`]) and its fence are above it, and no other
    /// signal of that queue lies between them ([`bracketed`]).
    from: u64,
}

impl Touch {
    /// Of the lists `runs` of a submission, with its compare `card` and
    /// what its own work did, `noted`; `from`, its host queue's fence value
    /// signalled last before its lists.
    fn of(runs: &[&HostList], card: Option<&CardPlan>, noted: &PreludeNotes, from: u64) -> Touch {
        use std::sync::Arc;
        let mut t = Touch {
            from,
            ..Touch::default()
        };
        let add = |to: &mut FastMap<usize, Vec<(usize, usize)>>,
                   shadow: usize,
                   from: usize,
                   end: usize| {
            to.entry(shadow).or_default().push((from, end));
        };
        for list in runs {
            t.rt_read |= list.rt_read.load(Ordering::Relaxed);
            t.rt_write |= list.rt_write.load(Ordering::Relaxed);
            for (&key, n) in list.named.lock().iter() {
                t.textures
                    .entry(key)
                    .or_insert(TexUse {
                        write: false,
                        bracket: false,
                    })
                    .write |= n.write;
            }
            for &slot in list.read_slots.lock().iter() {
                if let Some(key) = crate::descriptor::stage::noted_texture(slot) {
                    t.textures.entry(key).or_insert(TexUse {
                        write: false,
                        bracket: false,
                    });
                }
            }
            {
                let deferred = list.deferred();
                for step in &deferred.copies {
                    match step {
                        Step::Refresh(shadow, address, len, _)
                        | Step::Exact(shadow, address, len, _) => add(
                            &mut t.reads,
                            Arc::as_ptr(shadow) as usize,
                            *address,
                            *address + *len,
                        ),
                        Step::GpuWrite(shadow, address, len) => add(
                            &mut t.writes,
                            Arc::as_ptr(shadow) as usize,
                            *address,
                            *address + *len,
                        ),
                        _ => {}
                    }
                }
                t.held.extend(deferred.copies_held.keys());
                t.groups.extend_from_slice(&deferred.groups_held);
            }
            for (shadow, address, len) in list
                .card_declared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
            {
                add(
                    &mut t.writes,
                    Arc::as_ptr(shadow) as usize,
                    *address,
                    *address + *len,
                );
            }
            for (shadow, address, len, from) in list
                .card_closed
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
            {
                add(
                    &mut t.writes,
                    Arc::as_ptr(shadow) as usize,
                    *address,
                    *address + *len,
                );
                add(
                    &mut t.steps,
                    Arc::as_ptr(from) as usize,
                    *address,
                    *address + *len,
                );
            }
            for &(shadow, from, end) in list
                .card_reads
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
            {
                add(&mut t.steps, shadow, from, end);
            }
        }
        t.builds = runs.iter().all(|list| list.structures());
        // The layer's own: a texture taken to a copy layout and back.
        for &key in &noted.moves {
            t.textures
                .entry(key)
                .or_insert(TexUse {
                    write: false,
                    bracket: false,
                })
                .bracket = true;
        }
        t.fills.extend(noted.read.iter().copied());
        if let Some(plan) = card {
            t.card
                .extend(plan.ranges.iter().map(|r| Arc::as_ptr(&r.shadow) as usize));
        }
        for ranges in t
            .reads
            .values_mut()
            .chain(t.writes.values_mut())
            .chain(t.steps.values_mut())
        {
            *ranges = crate::shadow::joined(std::mem::take(ranges));
        }
        t
    }

    /// The host copies in `held` and `groups`, by pointer.
    fn held(&self) -> impl Iterator<Item = usize> + '_ {
        let grouped = self.groups.iter().flat_map(|g| g.iter());
        (self.held.iter().copied()).chain(grouped.map(|s| std::sync::Arc::as_ptr(s) as usize))
    }

    /// Whether the submission names host copy `shadow` at all. (Looks at
    /// every copy held, for the few that ask: a readback object's bytes
    /// going up, and the counts of a diagnostics build.)
    fn names(&self, shadow: usize) -> bool {
        self.held().any(|k| k == shadow)
            || self.reads.contains_key(&shadow)
            || self.writes.contains_key(&shadow)
            || self.steps.contains_key(&shadow)
            || self.card.contains(&shadow)
            || self.fills.contains(&shadow)
    }
}

/// What a submission and a flight of the other host queue the card may
/// still run share ([`meet`]).
#[derive(Default)]
struct Shared {
    /// The submission's work goes behind the flight.
    order: bool,
    /// Of that, a texture one of the two writes by a title command, and a
    /// range of a host copy one writes and the other touches: the pairs the
    /// title's own fences are to order between its queues.
    textures: bool,
    ranges: bool,
    /// Both name a copy of memory the GPU owns or a buffer object (reads
    /// and writes not told apart). Looked for in a diagnostics build only.
    held: bool,
}

/// Whether submission `a` must go behind flight `b` of the other host
/// queue, by what both touch as the layer tracks it (the rule is the same
/// either way round):
/// - a texture both name, one of the two writing it (unless the title's
///   fences are left to order those, [`crate::queues::title_orders`]), or
///   taking it to a
///   copy layout and back for a copy back (a layout change of the layer's
///   own on one queue may not meet a use on the other). A layout change a
///   barrier of the title's states is no reason: it stands on the host
///   where it stands on the console, and the title orders it against its
///   other queue's uses by its fences as it does there;
/// - a range of a host copy one writes and the other reads or writes;
/// - a host copy one writes that the other's layer copies on the card,
///   compare in the card's memory or fills on the card read;
/// - a fill of one over a copy the other's compare reads;
/// - two compares in the card's memory, whatever copies they read: the
///   fetch behind a compare takes its tickets on the card in the order the
///   lists run, and the landings count on that being the line's order
///   ([`inflight_tickets_landed`]).
///
/// Copies of memory the GPU owns and buffer objects both name are not a
/// reason: in a list the layer neither copies into them nor moves them
/// (its sends to them go ahead of a submission's lists, ordered by
/// [`Host::graphics_send`] and the compute queue's wait for the sends), so
/// what both do there is the title's commands, ordered by its fences as on
/// the console. They are counted.
fn meet(a: &Touch, b: &Touch) -> Shared {
    let mut s = Shared::default();
    for (k, u) in &a.textures {
        let Some(v) = b.textures.get(k) else { continue };
        let written = u.write || v.write;
        s.textures |= written;
        s.order |= u.bracket || v.bracket || (written && !crate::queues::title_orders());
    }
    for (x, y) in [(a, b), (b, a)] {
        for (k, w) in &x.writes {
            if y.reads.get(k).is_some_and(|r| ranges_meet(r, w))
                || y.writes.get(k).is_some_and(|r| ranges_meet(r, w))
            {
                s.order = true;
                s.ranges = true;
            }
            if y.steps.get(k).is_some_and(|r| ranges_meet(r, w))
                || y.card.contains(k)
                || y.fills.contains(k)
            {
                s.order = true;
            }
        }
        if x.fills.iter().any(|k| y.card.contains(k)) {
            s.order = true;
        }
    }
    if !a.card.is_empty() && !b.card.is_empty() {
        s.order = true;
    }
    // Order cross-queue ray-tracing structure/positions writes against any RT
    // read or write on the other queue (non-RT compute still overlaps freely).
    if (a.rt_write && (b.rt_read || b.rt_write)) || (b.rt_write && a.rt_read) {
        s.order = true;
    }
    #[cfg(feature = "diagnostics")]
    {
        let named = |x: &Touch| -> FastSet<usize> {
            (x.held())
                .chain(x.reads.keys().copied())
                .chain(x.writes.keys().copied())
                .chain(x.steps.keys().copied())
                .chain(x.card.iter().copied())
                .chain(x.fills.iter().copied())
                .collect()
        };
        let (of_a, of_b) = (named(a), named(b));
        s.held = a.held().any(|k| of_b.contains(&k)) || b.held().any(|k| of_a.contains(&k));
    }
    s
}

/// The textures of submission `t` that the layer takes to a copy layout
/// and back for a copy back and that its lists do not write, which a
/// flight of the other host queue may read through a view picked from a
/// heap (which no [`Touch`] holds): each asks the wait for every flight of
/// the other queue. A texture the submission writes by the title's
/// commands is not asked about: the title orders its writes against every
/// read on its other queues by its fences. Nor is a layout change a
/// barrier of the title's states ([`meet`]). `newest` is the newest flight
/// of the other queue the submission is not behind yet: one that names the
/// texture is behind every flight before it on its queue, and [`meet`]
/// puts the submission behind it.
fn untold(t: &Touch, newest: &Touch) -> u32 {
    t.textures
        .iter()
        .filter(|(k, u)| u.bracket && !u.write && !newest.textures.contains_key(*k))
        .count() as u32
}

/// The other way round from [`untold`]: the textures flight `f` of the
/// other host queue takes to a copy layout and back for a copy back that
/// submission `t`, sent after it, does not name, which `t`'s lists may
/// reach through a view picked from a heap: each asks the wait for all of
/// `f`. The copy back follows `f`'s last list, behind every mark of `f`'s
/// (the signals behind its groups, [`Host::send_groups`]), so a value wait
/// of the title's met at a mark of `f`'s puts `t` behind `f`'s lists up to
/// it and not behind the copy back. A texture `f` writes by the title's
/// commands is asked about only where the title's waits put `t` behind a
/// mark of `f`'s (`floor`, the fence value of `f`'s queue they put it
/// behind, [`Host::title_ordered`], above `f`'s `from`): the title orders a
/// use of it on its other queues behind the write by its fences, and a use
/// behind none of `f` would meet the write on the console. One `f` does
/// not write (a first copy into a buffer just asked for) is asked about
/// whatever the title's waits. A texture `t` names is [`meet`]'s.
fn bracketed(t: &Touch, f: &Touch, floor: u64) -> u32 {
    let into = floor > f.from;
    f.textures
        .iter()
        .filter(|(k, u)| u.bracket && (into || !u.write) && !t.textures.contains_key(*k))
        .count() as u32
}

/// [`Host::graphics_lists`] and [`Host::compute_lists`]: submission `t` to
/// host queue `queue` against `flights` of the other queue, those above
/// the title's order (oldest first; `waited`: the other queue's fence value
/// `queue` was told to wait for so far; `floor`: the one the title's waits
/// put `t` behind, [`Host::title_ordered`]). The newest flight it shares
/// something with ([`meet`]; 0: none), and where [`untold`] found textures
/// the newest flight does not name or [`bracketed`] textures of a flight
/// `queue` is not behind yet, the newest such flight with what each found.
/// The pairs the title's waits leave unordered are counted.
fn across(
    queue: usize,
    t: &Touch,
    flights: &[(u64, Option<&Touch>)],
    waited: u64,
    floor: u64,
) -> (u64, Option<(u64, [u32; 2])>) {
    let mut shared = 0;
    let mut pairs = [0u64; 3];
    let (mut latest, mut found) = (0, [0u32; 2]);
    for &(fence, other) in flights {
        let Some(other) = other else {
            shared = fence;
            continue;
        };
        let s = meet(t, other);
        if s.order {
            shared = fence;
        }
        for (n, on) in pairs.iter_mut().zip([s.textures, s.ranges, s.held]) {
            *n += u64::from(on);
        }
        if fence > waited {
            let n = bracketed(t, other, floor);
            if n > 0 {
                latest = fence;
                found[1] += n;
            }
        }
    }
    crate::queues::unordered(queue, pairs);
    // (Builds of structures read no texture.)
    let newest = (flights.iter().rev()).find(|(_, f)| f.is_none_or(|f| !f.builds));
    if let Some(&(fence, Some(newest))) = newest
        && fence > waited
    {
        let n = untold(t, newest);
        if n > 0 {
            latest = fence;
            found[0] = n;
        }
    }
    (shared, (latest > 0).then_some((latest, found)))
}

/// Whether `ranges` (sorted and joined, of one host copy) meet any of
/// `other`'s.
fn ranges_meet(ranges: &[(usize, usize)], other: &[(usize, usize)]) -> bool {
    other.iter().any(|&(from, to)| touches(ranges, from, to))
}

/// One thing in the line of what waits for the card, in order. (A few
/// dozen in the line at most: the flights' size is not worth a box.)
#[allow(clippy::large_enum_variant)]
enum Late {
    Run(Flight),
    /// A bottom-of-pipe write of the flight before it: address, what,
    /// bytes, and the value of the flight's host queue fence from which the
    /// card has run everything before the write ([`Sent`]'s `writes`).
    Write(usize, crate::queue::Written, usize, u64),
    /// A fence signalled behind the flights before it.
    Signal(crate::fence::FenceRef, u64),
}

struct Line {
    line: Vec<Late>,
    /// The title memory the flights' shaders and read-backs may write
    /// (address, end), in order and joined.
    written: Vec<(usize, usize)>,
    /// `written` by owner (`Shadow` pointer, or `0` for read-backs), joined
    /// per owner so an aliased `Shadow` refresh sees writes of other copies.
    by_copy: Vec<(usize, usize, usize)>,
    /// Host lists in the flights.
    lists: usize,
    /// A settle has taken the line and is not done: a signal still goes
    /// behind it.
    settling: bool,
    /// Something was settled away from a queue's own calls: the helper
    /// thread looks at what queues hold.
    poke: bool,
    /// Host lists of landed flights, with when they landed: reset and given
    /// back by the lander ([`lander`]), on no thread a settle or the frame
    /// waits for. Only the relay adds to it, once the card has run them.
    landed: Vec<(std::time::Instant, Vec<crate::list::Detached>, Vec<usize>)>,
    /// With [`late`]: the bottom-of-pipe writes of the flights being
    /// landed (taken out of `line`, not done yet), for [`late_met`].
    in_hand: Vec<(usize, crate::queue::Written, usize)>,
}

// Bottom-of-pipe writes still in flight or being landed (labels, fence
// values: `Late::Write`) do not hold back a submission whose CPU-side
// reads touch them: 18-34 such writes are in the air each frame, and if
// one sits inside a range refreshed every submission (the frame heap,
// say) nearly every submission would wait; where they lie has not been
// looked at in a run.

// SAFETY: D3D12 objects (free-threaded) and host lists nothing records
// into; touched under the lock.
unsafe impl Send for Line {}

impl Line {
    const fn new() -> Self {
        Self {
            line: Vec::new(),
            written: Vec::new(),
            by_copy: Vec::new(),
            lists: 0,
            settling: false,
            poke: false,
            landed: Vec::new(),
            in_hand: Vec::new(),
        }
    }

    fn push_signal(&mut self, fence: crate::object::This, value: u64) -> bool {
        if self.line.is_empty() && !self.settling {
            return false;
        }
        self.line
            .push(Late::Signal(crate::fence::FenceRef::retain(fence), value));
        true
    }
}

fn settle_late_signal(fence: crate::fence::FenceRef, value: u64) {
    crate::fence::set(fence.as_this(), value);
}

static LINE: Mutex<Line> = Mutex::new(Line::new());
/// Told when a flight joins [`LINE`] or it is poked.
static LINE_MOVED: std::sync::Condvar = std::sync::Condvar::new();

fn line() -> std::sync::MutexGuard<'static, Line> {
    LINE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Why flights were settled ([`LATE_STATS`]' places from 2 on).
const WHY_SYNC: usize = 2;
const WHY_VALUE: usize = 4;
const WHY_STALE: usize = 5;
const WHY_READ: usize = 6;
const WHY_RUN: usize = 7;
const WHY_MOST: usize = 8;
const WHY_FENCE: usize = 10;

/// Since the last frame-rate line: submissions sent without a wait;
/// settles; settles by reason ([`WHY_SYNC`]..; 3, 9 and 11 unused);
/// microseconds settles waited for the card; value waits met by a flight's
/// bottom-of-pipe write; fence signals set behind flights.
/// Then: the settles for title memory read, by what read it (a buffer
/// copy, a fill of upload memory, another host copy).
static LATE_STATS: [std::sync::atomic::AtomicU64; 18] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 18];

/// Since the last frame-rate line: the microseconds settles waited for the
/// card, by why they settled (the `WHY_` places).
static LATE_WAITED: [std::sync::atomic::AtomicU64; 11] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 11];

/// Diagnostics, since the last frame-rate line: the settles for title
/// memory read with the relay: settles, flights in the air
/// when each began, flights still in the air when each ended, microseconds
/// waited, microseconds of the relay's waits for fetches of card copies'
/// pieces that ended meanwhile, settles that left nothing in the air (the
/// card had nothing of ours queued when the submission went on preparing).
/// Then the settles made for the sweep ([`SWEEP_SETTLE_MS`]) and their
/// microseconds. Then, of the settling submissions' steps, those before
/// the first that the flights block (which could be done while waiting),
/// and all of them.
#[cfg(feature = "diagnostics")]
static READ_SETTLES: [std::sync::atomic::AtomicU64; 10] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 10];

/// Diagnostics, since the last frame-rate line: the first step of a
/// settling submission that the flights block, by kind: a fill of upload
/// memory whose bytes only one host copy's shaders may write (so a copy on
/// the card, behind the flights, would read them as the fill does after
/// the settle), another fill, a title buffer copy, a read of ours, a
/// refresh of a copy over bytes another copy's shaders write, a step of
/// ours that may write title memory; then the bytes that step reads, and
/// the bytes of the declared shader writes it meets.
#[cfg(feature = "diagnostics")]
static READ_FIRST: [std::sync::atomic::AtomicU64; 8] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 8];

/// Diagnostics: [`READ_FIRST`] for `step`, the first that the flights
/// block.
#[cfg(feature = "diagnostics")]
fn read_first(step: &Step, written: &[(usize, usize)], by_copy: &[(usize, usize, usize)]) {
    let (kind, from, len) = match *step {
        Step::Fill(_, src, len, _) => {
            let only = crate::shadow::find(src as u64, len as u64).is_some_and(|c| {
                let owner = std::sync::Arc::as_ptr(&c) as usize;
                by_copy
                    .iter()
                    .filter(|&&(_, a, b)| a < src + len && src < b)
                    .all(|&(o, _, _)| o == owner)
            });
            (if only { 0 } else { 1 }, src, len)
        }
        Step::Copy(_, src, len, _) => (2, src, len),
        Step::HostRead(src, len, _) => (3, src, len),
        Step::Refresh(_, at, len, _) => (4, at, len),
        Step::Exact(_, at, len, _) => (4, at, len),
        _ => (5, 0, 0),
    };
    READ_FIRST[kind].fetch_add(1, Ordering::Relaxed);
    READ_FIRST[6].fetch_add(len as u64, Ordering::Relaxed);
    let met: usize = written
        .iter()
        .filter(|r| r.0 < from + len && from < r.1)
        .map(|r| r.1 - r.0)
        .sum();
    READ_FIRST[7].fetch_add(met as u64, Ordering::Relaxed);
}

/// Diagnostics: a settle for title memory read under way ([`READ_SETTLES`]).
#[cfg(feature = "diagnostics")]
struct ReadSettle {
    started: std::time::Instant,
    fetching: u64,
}

#[cfg(feature = "diagnostics")]
impl ReadSettle {
    fn flying() -> u64 {
        line()
            .line
            .iter()
            .filter(|l| matches!(l, Late::Run(_)))
            .count() as u64
    }

    fn begin(runs: &[&HostList]) -> Self {
        READ_SETTLES[1].fetch_add(Self::flying(), Ordering::Relaxed);
        let (written, by_copy) = {
            let line = line();
            (line.written.clone(), line.by_copy.clone())
        };
        let (mut before, mut total) = (None, 0u64);
        for list in runs {
            for step in &list.deferred().copies {
                if before.is_none()
                    && blocked_by_steps(&written, &by_copy, std::iter::once(step)).is_some()
                {
                    before = Some(total);
                    read_first(step, &written, &by_copy);
                }
                total += 1;
            }
        }
        READ_SETTLES[8].fetch_add(before.unwrap_or(total), Ordering::Relaxed);
        READ_SETTLES[9].fetch_add(total, Ordering::Relaxed);
        ReadSettle {
            started: std::time::Instant::now(),
            fetching: RELAY_STATS[3].load(Ordering::Relaxed),
        }
    }

    fn end(self) {
        let left = Self::flying();
        READ_SETTLES[0].fetch_add(1, Ordering::Relaxed);
        READ_SETTLES[2].fetch_add(left, Ordering::Relaxed);
        READ_SETTLES[3].fetch_add(self.started.elapsed().as_micros() as u64, Ordering::Relaxed);
        READ_SETTLES[4].fetch_add(
            RELAY_STATS[3]
                .load(Ordering::Relaxed)
                .saturating_sub(self.fetching),
            Ordering::Relaxed,
        );
        READ_SETTLES[5].fetch_add(u64::from(left == 0), Ordering::Relaxed);
    }
}

/// With the present sent ahead ([`late`]): at least this many
/// milliseconds between the settles made so that the sweep finds nothing
/// in the air. Each settles every flight, with the card's work and the
/// copy-back still to wait for: one run (3.6 frames a second) made 0.2 a
/// frame, 15 ms a frame of waiting. A longer time keeps idle host objects
/// (copies of windows) that long before they are let go.
const SWEEP_SETTLE_MS: u64 = 5000;

/// What the flights in the air may write ([`Line`]'s `written` and
/// `by_copy`) as they were last changed, written under the line's lock
/// ([`in_air_changed`]): the recording threads ask at every constant view,
/// and do not wait for the line or for each other.
#[allow(clippy::type_complexity)]
static IN_AIR: std::sync::RwLock<(Vec<(usize, usize)>, Vec<(usize, usize, usize)>)> =
    std::sync::RwLock::new((Vec::new(), Vec::new()));

/// The line's `written` and `by_copy` are these now.
fn in_air_changed(written: &[(usize, usize)], by_copy: &[(usize, usize, usize)]) {
    let mut now = IN_AIR.write().unwrap_or_else(|e| e.into_inner());
    now.0.clear();
    now.0.extend_from_slice(written);
    now.1.clear();
    now.1.extend_from_slice(by_copy);
}

/// Whether title memory `[from, to)` lies in what flights in the air may
/// write (with [`late`]).
pub(crate) fn flights_write(from: usize, to: usize) -> bool {
    touches(
        &IN_AIR.read().unwrap_or_else(|e| e.into_inner()).0,
        from,
        to,
    )
}

/// Whether what flights in the air may write of title memory `[from, to)`
/// is all written through the host copy `copy` (its shaders write that
/// copy's buffer; a texture read-back, or another copy over the same bytes,
/// lands in title memory only, so `copy`'s card side would not hold it).
pub(crate) fn flights_write_only(copy: &crate::shadow::Shadow, from: usize, to: usize) -> bool {
    let owner = copy as *const crate::shadow::Shadow as usize;
    let now = IN_AIR.read().unwrap_or_else(|e| e.into_inner());
    now.1
        .iter()
        .filter(|&&(_, a, b)| a < to && from < b)
        .all(|&(o, _, _)| o == owner)
}

/// Whether a fill of upload memory (`Step::Fill`: a table's or a root
/// constant buffer view in the list's scratch memory) that reads bytes a
/// flight's shaders write is done on the card instead of settling the
/// submission (with the relay's exact mode).
///
/// When the submission is planned ([`plan_card_order`]): if only one host
/// copy's shaders write those bytes, no bottom-of-pipe write lands in them,
/// the list's scratch is in a GPU upload heap, and no list of the
/// submission before this one declares a write of those bytes, then at its
/// turn the copy's range is refreshed (around what the shaders write) and
/// the card copies the bytes from the copy's buffer into the scratch in the
/// list's prelude, behind the flights (on the same host queue by its
/// order, on the other by a wait, [`meet`]), as
/// [`HostList::card_constants`] does for what it sees at recording. A fill where that cannot be done
/// (or whose copy the title wrote under the flights' writes, found after
/// the submission's write-watch asking: [`recheck_plan`]) is done on the
/// CPU at its turn as before, the flights it meets waited for just before
/// its list's steps: the lists before it are prepared meanwhile, and by
/// then those flights have often landed. (The first form of the switch
/// waited at the fill itself, with its list's steps held, which a landing
/// that needs the same list's steps could not get past.)
///
/// Two runs: 2.0 and 1.0 settles for title memory read a frame began at
/// such a fill. A third (with the first form of the switch, which waited at
/// the fill itself where it could not copy on the card): the fill settles
/// were gone, and the fills' line counted none met at their turn: the
/// only way that line counts nothing is that by then the flights they met
/// at the start of the submission had landed, so the fills were done on
/// the CPU, after the landing, with the right bytes.
/// The line now also counts the fills that met flights' writes when their
/// submission began.
pub(crate) fn fill_late() -> bool {
    late()
}

/// Since the last frame-rate line, with [`fill_late`]: fills done on the
/// card, waits before a list for its fills' flights and their time
/// (microseconds), fills that met a flight's writes when their submission
/// began; the bytes the card copied, and the preludes that did.
static FILL_LATE: [std::sync::atomic::AtomicU64; 6] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 6];

/// Since the last frame-rate line: tables' constant views in the fed
/// graphics heap read where they are, in the heap view
/// (`crate::draw`'s `table_constants`).
pub(crate) static CONSTANTS_IN_PLACE: crate::hotcount::Counters<1> =
    crate::hotcount::Counters::new();
/// Since the last frame-rate line: binds of tables' constant views read
/// through root CBVs of their own (`crate::draw` `promoted_constants`): in
/// the fed graphics heap where they are; on the card where they are; read
/// from a piece's system copy; copied on the card; filled from title memory
/// at submission; of no bytes (zeros). And of those in the fed graphics
/// heap, not read there: for not lying where a binding may begin (on 16
/// bytes, or on 256 where the shader adds no rows), for the room. Those
/// filled at submission by an earlier bind of the list. And buffer views
/// read as constants (`crate::draw` `promoted_buffer`): with no host copy
/// (zeros); in their copy where they are; copied on the card; with no room
/// to copy (zeros).
pub(crate) static PROMOTED_CONSTANTS: crate::hotcount::Counters<13> =
    crate::hotcount::Counters::new();
/// Tables' images read through one-view tables of their own (`crate::draw`
/// `listed_slot`): bound at the slot of their list's word; at the title's
/// null slot.
pub(crate) static PROMOTED_IMAGES: crate::hotcount::Counters<2> = crate::hotcount::Counters::new();
/// Likewise for tables' texture UAVs.
pub(crate) static PROMOTED_UAVS: crate::hotcount::Counters<2> = crate::hotcount::Counters::new();
/// The title's barrier calls recorded in the `Barrier` call of the calls
/// before them, and texture transitions joined into a neighbour's range
/// (`crate::barriers` `title_run`, `transition_runs`).
pub(crate) static BARRIER_BATCHES: crate::hotcount::Counters<2> = crate::hotcount::Counters::new();
/// Constant views whose bytes are in a buffer on the card
/// (`crate::draw` `table_constants`, `root_view`). Tables' views of what
/// flights write: bound where they are, copied for not lying on 256 bytes,
/// copied for the view's room; the same three of memory the GPU owns; root
/// views of memory the GPU owns not on 256 bytes, copied; of the tables'
/// views not on 256 bytes, those whose title address is on 256 bytes and
/// those inside a piece (`crate::pieces`); of the latter, those filled on
/// the CPU from the piece's system copy (`crate::draw` `piece_constants`;
/// not copied, so in neither count of copies), and those still copied on
/// the card: of a piece a program was declared to write, with no scratch
/// memory.
pub(crate) static CARD_CONSTANTS: crate::hotcount::Counters<12> = crate::hotcount::Counters::new();

/// Whether a title buffer copy (`Step::Copy`) whose source bytes a
/// flight's shaders write is done on the card in queue order instead of
/// settling the submission (with the relay's exact mode).
///
/// At submission, if the flights' writes the copy's source meets are all
/// one host copy's (the source's own), the destination is a host copy too,
/// no flight writes the destination, and no other step of the submission
/// reads or writes the destination's bytes in title memory (or through
/// another copy): the source copy's range is brought up to date (around
/// what the flights' shaders write, as any refresh), the destination
/// copy's range too, and that range is declared written by this
/// submission, as a shader's write is. In the list's prelude the card then
/// copies the bytes from the source copy into the destination copy, behind
/// the flights (on the same host queue by its order, on the other by a
/// wait, [`meet`]). Title memory at the destination is not
/// written now: the flight's landing puts the bytes there, as for any
/// shader write, before anything that tells the title its work is done.
///
/// What could read the destination's stale title bytes meanwhile: our
/// refreshes of that copy (they leave declared ranges alone), of other
/// copies over those bytes and other steps reading them (they meet this
/// flight's declared write and wait for it, as for any shader write); the
/// title's CPU (the copy is GPU work: only after the fence, which waits for
/// the landing). Anything else keeps the old way: the submission settles
/// before its steps.
///
/// One run: 1.0 settle a frame began at such a copy (0.34 MB read on
/// average), each draining all flights in the air.
pub(crate) fn copy_late() -> bool {
    late()
}

/// Whether a refresh of a host copy over bytes another copy's shaders
/// write in a flight (`Step::Refresh`, the settle "a refresh of a copy over
/// bytes another copy's shaders write") is done without settling
/// (with the relay's exact mode).
///
/// The bytes the other copy's shaders write are closed to this copy's
/// refreshes ([`Closed`]: declared as this submission's, with nothing put
/// back from them when it lands), the refresh is done around them, and
/// ahead of the submission's lists the card copies them from that copy into
/// this one, behind the flights (on the same host queue by its order, on
/// the other by a wait, [`meet`]): on the card this copy
/// holds what the flight wrote, as it would after a settle. Where each such
/// byte is written by one other copy's flights and by none of this copy's
/// (in the air or in this submission), in any host copy but one in title
/// memory itself: one in the card's memory (its CPU side keeps what it had
/// there) or a window the card reads where the CPU writes it (in the PC's
/// memory, or mapped from the card's: in one run every such refresh was of a
/// 4 MiB window over 8-64-byte writes of other copies).
///
/// Exact: the copy's bytes there are the writing flight's, as after the
/// settle. Until this submission lands they stay closed, so no refresh puts
/// title memory's older bytes over them while its lists may read them, and
/// later submissions find them as the other copy's writes in the air (a
/// refresh of this copy over them is planned the same way again, or
/// settles; title memory read there waits for this flight). Nothing is put
/// back into title memory from them: the other copy's own flight landed
/// first and put the same bytes there, and a write of the title's CPU
/// there after that flight's fence is not overwritten. When this flight
/// lands the bytes open, title memory having changed there since the copy
/// took it, and the next refresh takes them.
///
/// Not chosen: refreshing around those bytes with no card copy, letting the
/// landing bring them. This submission's lists would read the copy's old
/// bytes there, not the flight's: inexact wherever they read them.
///
/// One run: 0.8 settle a frame began at such a refresh; another: 1.2, none taken
/// to the card while only copies in the card's memory were.
pub(crate) fn refresh_late() -> bool {
    late()
}

/// A copy between host copies on the card, ahead of a submission's lists:
/// from `src`'s buffer at `from` into `dst`'s at `to`, `len` bytes. Ahead
/// of all the lists, as the title buffer copies done on the CPU and the
/// refreshes are (their bytes go up before the lists).
struct CardCopy {
    src: std::sync::Arc<crate::shadow::Shadow>,
    from: u64,
    dst: std::sync::Arc<crate::shadow::Shadow>,
    to: u64,
    len: u64,
}

/// What a submission does on the card for a step instead of settling
/// ([`copy_late`], [`refresh_late`]), by the step's address.
enum Planned {
    /// A title buffer copy: from this copy into that one; its source
    /// (address, bytes); and other copies that hold destination bytes the
    /// submission refreshes, with the destination bytes each holds
    /// (address, end), copied into from the source too.
    Copy(
        std::sync::Arc<crate::shadow::Shadow>,
        std::sync::Arc<crate::shadow::Shadow>,
        usize,
        usize,
        Vec<(std::sync::Arc<crate::shadow::Shadow>, usize, usize)>,
    ),
    /// A refresh: these ranges (address, end) from these copies after it.
    Refresh(Vec<(std::sync::Arc<crate::shadow::Shadow>, usize, usize)>),
    /// A fill of upload memory ([`fill_late`]): from this copy (at this
    /// offset) into this scratch chunk (at that offset); its list in the
    /// submission and the title bytes it reads (from, to).
    Fill(
        std::sync::Arc<crate::shadow::Shadow>,
        ID3D12Resource,
        u64,
        u64,
        usize,
        usize,
        usize,
    ),
    /// A fill of upload memory ([`fill_late`]) that is done on the CPU as
    /// before, once the flights that write `[from, to)` have landed: they
    /// are waited for before the steps of its list (the list's index in
    /// the submission, from, to), not before the submission's.
    Wait(usize, usize, usize),
}

thread_local! {
    /// The card copies of the submission the thread prepares, sent in a
    /// list of their own right behind the send-up of host copies' changes
    /// and ahead of the submission's lists ([`Host::card_before`]).
    static CARD_COPIES: std::cell::RefCell<Vec<CardCopy>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The submitting thread's plan for the submission it prepares.
    static PLANNED: std::cell::RefCell<FastMap<usize, Planned>> = std::cell::RefCell::new(FastMap::default());
}

/// Whether the submission's plan takes `step` to the card.
fn planned(step: &Step) -> bool {
    PLANNED.with(|p| {
        let p = p.borrow();
        !p.is_empty() && p.contains_key(&(step as *const Step as usize))
    })
}

/// Since the last frame-rate line: title buffer copies done on the card
/// ([`copy_late`]), and their bytes; such copies left to the settle;
/// refreshes followed by card copies ([`refresh_late`]), and the bytes;
/// such refreshes left to the settle; steps taken off the plan after the
/// asking ([`recheck_plan`]), and the waits that made (microseconds); card
/// copies of a title buffer copy's bytes into other copies over its
/// destination; refreshes so followed of copies not in the card's memory.
static CARD_ORDER: [std::sync::atomic::AtomicU64; 10] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 10];

/// Since the last frame-rate line, [`recheck_plan`]: steps taken off the
/// plan by kind (a title buffer copy, a refresh, a fill) and why their
/// source counted as written under the flights' writes (`Shadow::stale_why`:
/// the memory not write-watched, the asking not covering it, a page of it
/// written since the copy took it), at `kind * 3 + why`.
static RECHECK: [std::sync::atomic::AtomicU64; 9] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 9];

/// Before a submission sent ahead is checked against the flights: which of
/// its steps the card can do in queue order instead ([`copy_late`],
/// [`refresh_late`]); and, with [`fill_late`], counts its fills that meet
/// a flight's writes now.
fn plan_card_order(runs: &[&HostList]) {
    let _zone = tempo_tracy::zone!("plan_card_order");
    use std::sync::Arc;
    PLANNED.with(|p| p.borrow_mut().clear());
    CARD_COPIES.with(|c| c.borrow_mut().clear());
    if !(copy_late() || refresh_late() || fill_late()) {
        return;
    }
    // The card copies go in a list of the card's own work.
    let card = CARD_WORK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some();
    let (written, by_copy, owners) = {
        let line = line();
        if line.written.is_empty() {
            return;
        }
        let mut owners: Vec<(usize, Arc<crate::shadow::Shadow>)> = Vec::new();
        for item in &line.line {
            if let Late::Run(flight) = item {
                // (Closed ranges count as the copy's they came from.)
                for shadow in flight
                    .back
                    .iter()
                    .map(|(s, _)| s)
                    .chain(flight.closed.iter().map(|(_, _, from)| from))
                {
                    let key = Arc::as_ptr(shadow) as usize;
                    if !owners.iter().any(|o| o.0 == key) {
                        owners.push((key, shadow.clone()));
                    }
                }
            }
        }
        (line.written.clone(), line.by_copy.clone(), owners)
    };
    let any_written = |from: usize, to: usize| touches(&written, from, to);
    // The steps, one list after another: (list, step address, kind, the
    // title bytes it touches, the copy it names). Kinds: 0 copy (and its
    // source second), 1 fill, 2 refresh, 3 other reads, 4 shader writes,
    // 5 a step that may write title memory anywhere.
    struct Item {
        list: usize,
        at: usize,
        kind: u8,
        from: usize,
        to: usize,
        src: usize,
        shadow: Option<Arc<crate::shadow::Shadow>>,
    }
    let mut items: Vec<Item> = Vec::new();
    for (i, list) in runs.iter().enumerate() {
        for step in &list.deferred().copies {
            let at = step as *const Step as usize;
            let item = |kind, from, len, src, shadow| Item {
                list: i,
                at,
                kind,
                from,
                to: from + len,
                src,
                shadow,
            };
            items.push(match step {
                &Step::Copy(dst, src, len, _) => item(0, dst, len, src, None),
                &Step::Fill(dst, src, len, _) => item(1, src, len, dst, None),
                Step::Refresh(shadow, address, len, _) => {
                    item(2, *address, *len, 0, Some(shadow.clone()))
                }
                Step::Exact(shadow, address, len, _) => {
                    item(3, *address, *len, 0, Some(shadow.clone()))
                }
                &Step::HostRead(src, len, _) => item(3, src, len, 0, None),
                Step::GpuWrite(shadow, address, len) => {
                    item(4, *address, *len, 0, Some(shadow.clone()))
                }
                Step::Run(_) => item(5, 0, 0, 0, None),
                Step::Host(_) => continue,
            });
        }
    }
    // The ranges each copy's shaders write in this submission (`GpuWrite`
    // steps), by copy, as (list, from, to): asked for each fill and each
    // refresh below, where a search of all the steps cost 1.9% of the
    // submitting thread (a run's profile, `plan_card_order`'s `any`).
    let mut gpu_writes: FastMap<usize, Vec<(usize, usize, usize)>> = FastMap::default();
    for t in items.iter().filter(|t| t.kind == 4) {
        if let Some(c) = &t.shadow {
            gpu_writes
                .entry(Arc::as_ptr(c) as usize)
                .or_default()
                .push((t.list, t.from, t.to));
        }
    }
    let shaders_write = |copy: usize, before_list: usize, from: usize, to: usize| {
        gpu_writes.get(&copy).is_some_and(|w| {
            w.iter()
                .any(|&(l, a, b)| l < before_list && a < to && from < b)
        })
    };
    // A step that may write title memory anywhere settles the submission
    // whatever is planned.
    if items.iter().any(|t| t.kind == 5) {
        return;
    }
    if fill_late() {
        let met = items
            .iter()
            .filter(|t| t.kind == 1 && any_written(t.from, t.to))
            .count();
        FILL_LATE[3].fetch_add(met as u64, Ordering::Relaxed);
    }
    let one_owner = |from: usize, to: usize| -> Option<usize> {
        let mut owners = by_copy
            .iter()
            .filter(|&&(_, a, b)| a < to && from < b)
            .map(|&(o, _, _)| o);
        let first = owners.next()?;
        owners.all(|o| o == first).then_some(first)
    };
    // (Not the fed heap: the layer puts no copy of its own into it.)
    let usable = |c: &crate::shadow::Shadow, from: usize, len: usize| {
        !c.writes_stay() && c.offset_in(from as u64).is_some() && c.left(from as u64) >= len as u64
    };
    let key = |c: &Arc<crate::shadow::Shadow>| Arc::as_ptr(c) as usize;
    let mut plan: FastMap<usize, Planned> = FastMap::default();
    // The buffers the card copies read and write: one list does them all,
    // and a buffer is not both (each stays in one state there).
    let mut reads: Vec<usize> = Vec::new();
    let mut writes: Vec<usize> = Vec::new();
    fn take(reads: &mut Vec<usize>, writes: &mut Vec<usize>, from: &[usize], to: usize) -> bool {
        if from.iter().any(|f| writes.contains(f) || *f == to) || reads.contains(&to) {
            return false;
        }
        reads.extend(from.iter().copied());
        writes.push(to);
        true
    }
    for (n, t) in items.iter().enumerate() {
        match t.kind {
            1 if fill_late() => {
                let (src, len, dst) = (t.from, t.to - t.from, t.src);
                if !any_written(src, src + len) {
                    continue;
                }
                if let Some(owner) = one_owner(src, src + len)
                    && let Some(shadow) = crate::shadow::find(src as u64, len as u64)
                    && key(&shadow) == owner
                    && usable(&shadow, src, len)
                    && let Some(from) = shadow.offset_in(src as u64)
                    && let Some((chunk, at)) = runs[t.list].fill_chunk(dst, len)
                    // The prelude runs after the submission's lists before
                    // this one: none of them may write the bytes (the fill
                    // on the CPU takes them as they were before all lists).
                    && !shaders_write(owner, t.list, src, src + len)
                {
                    plan.insert(
                        t.at,
                        Planned::Fill(shadow, chunk, at, from, t.list, src, src + len),
                    );
                } else {
                    plan.insert(t.at, Planned::Wait(t.list, src, src + len));
                }
            }
            0 if copy_late() && card => {
                let (dst, src, len) = (t.from, t.src, t.to - t.from);
                if !any_written(src, src + len) && !any_written(dst, dst + len) {
                    continue;
                }
                let why: Result<Planned, &str> = (|| {
                    if touches(&written, dst, dst + len) {
                        return Err("flights write its destination");
                    }
                    let source = crate::shadow::find(src as u64, len as u64)
                        .ok_or("no host copy of its source")?;
                    let dest = crate::shadow::find(dst as u64, len as u64)
                        .ok_or("no host copy of its destination")?;
                    if !usable(&source, src, len)
                        || !usable(&dest, dst, len)
                        || key(&source) == key(&dest)
                    {
                        return Err("the fed heap's copy, too short, or the same copy");
                    }
                    if by_copy
                        .iter()
                        .any(|&(o, a, b)| a < src + len && src < b && o != key(&source))
                    {
                        return Err("another copy's shaders write its source");
                    }
                    // The other steps over the destination's bytes. One before
                    // the copy that reads them reads title memory as it was
                    // before the copy, as on the CPU (title memory is not
                    // written now). A refresh after it of another copy that
                    // holds them gets them from the source on the card too
                    // (the copy on the CPU would have put them into title
                    // memory before that refresh read it); anything else
                    // after it that reads them, and anything that writes
                    // them, keeps the settle.
                    let mut extra: Vec<(Arc<crate::shadow::Shadow>, usize, usize)> = Vec::new();
                    for (m, u) in items.iter().enumerate() {
                        if m == n {
                            continue;
                        }
                        if m > n
                            && u.kind == 0
                            && u.src < dst + len
                            && dst < u.src + (u.to - u.from)
                        {
                            return Err("another title buffer copy after it reads its destination");
                        }
                        if !(u.from < dst + len && dst < u.to) {
                            continue;
                        }
                        match (u.kind, &u.shadow) {
                            (2 | 4, Some(c)) if key(c) == key(&dest) => {}
                            // (Not a fill the plan may take to the card: that
                            // reads a copy's buffer after the card copies.)
                            (1, _) if m < n && !(fill_late() && any_written(u.from, u.to)) => {}
                            (2 | 3, _) if m < n => {}
                            (2, Some(c)) => {
                                if key(c) == key(&source) {
                                    return Err("its source's copy holds its destination's bytes");
                                }
                                if extra.iter().any(|e| key(&e.0) == key(c)) {
                                    continue;
                                }
                                // All the destination's bytes the copy holds.
                                let (start, n) = c.span();
                                let (a, b) = (
                                    dst.max(start as usize),
                                    (dst + len).min((start + n) as usize),
                                );
                                if a >= b || !usable(c, a, b - a) {
                                    return Err(
                                        "another copy over its destination is the fed heap's, or too short",
                                    );
                                }
                                extra.push((c.clone(), a, b));
                            }
                            (4, _) => {
                                return Err(
                                    "another copy's shaders write its destination in this submission",
                                );
                            }
                            (0, _) => {
                                return Err("another title buffer copy writes its destination");
                            }
                            (1, _) => return Err("a fill after it reads its destination"),
                            (3, _) => {
                                return Err(
                                    "a texture, a read on the CPU or an exact refresh after it reads its destination",
                                );
                            }
                            _ => {
                                return Err(
                                    "another step of the submission touches its destination",
                                );
                            }
                        }
                    }
                    // One list does the card copies: the source is read
                    // there, each destination written, none both.
                    let tos: Vec<usize> = std::iter::once(key(&dest))
                        .chain(extra.iter().map(|e| key(&e.0)))
                        .collect();
                    if tos
                        .iter()
                        .any(|&to| to == key(&source) || reads.contains(&to))
                        || writes.contains(&key(&source))
                    {
                        return Err("its copies meet another card copy of the list");
                    }
                    for &to in &tos {
                        take(&mut reads, &mut writes, &[key(&source)], to);
                    }
                    Ok(Planned::Copy(source, dest, src, len, extra))
                })();
                #[cfg(feature = "diagnostics")]
                say_blocked_copy(
                    runs[t.list],
                    dst,
                    src,
                    len,
                    &by_copy,
                    why.as_ref().err().copied(),
                );
                match why {
                    Ok(p) => {
                        plan.insert(t.at, p);
                    }
                    Err(_) => {
                        CARD_ORDER[2].fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            2 if refresh_late() && card => {
                let Some(copy) = &t.shadow else { continue };
                let (from, to) = (t.from, t.to);
                let mine = key(copy);
                if !touches_other(&written, &by_copy, mine, from, to) {
                    continue;
                }
                let why: Result<Planned, &str> = (|| {
                    // Any host copy: in the card's memory (the CPU's side
                    // stays as the refresh leaves it), or one the card reads
                    // where the CPU writes it (a window in the PC's memory or
                    // mapped from the card's): either way the bytes are
                    // closed to its refreshes until this flight lands, so the
                    // CPU writes nothing there that the card copy wrote.
                    let mut pieces = Vec::new();
                    let mut sources = Vec::new();
                    for &(o, a, b) in by_copy
                        .iter()
                        .filter(|&&(o, a, b)| o != mine && a < to && from < b)
                    {
                        let (a, b) = (a.max(from), b.min(to));
                        if o == 0 {
                            return Err("a read-back writes those bytes");
                        }
                        if by_copy.iter().any(|&(p, c, d)| p != o && c < b && a < d) {
                            return Err("two copies' shaders write the same bytes");
                        }
                        let source = owners
                            .iter()
                            .find(|w| w.0 == o)
                            .map(|w| w.1.clone())
                            .ok_or("the writing flight is being landed")?;
                        if !usable(&source, a, b - a) || !usable(copy, a, b - a) {
                            return Err("the fed heap's copy, or too short");
                        }
                        if shaders_write(mine, usize::MAX, a, b) {
                            return Err("its own shaders write those bytes in this submission");
                        }
                        sources.push(o);
                        pieces.push((source, a, b));
                    }
                    if !take(&mut reads, &mut writes, &sources, mine) {
                        return Err("its copies meet another card copy of the list");
                    }
                    Ok(Planned::Refresh(pieces))
                })();
                #[cfg(feature = "diagnostics")]
                say_blocked_refresh(copy, from, to, &by_copy, why.as_ref().err().copied());
                match why {
                    Ok(p) => {
                        plan.insert(t.at, p);
                    }
                    Err(_) => {
                        CARD_ORDER[5].fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            _ => {}
        }
    }
    PLANNED.with(|p| *p.borrow_mut() = plan);
}

/// After the submission's write-watch asking: takes off the plan
/// ([`plan_card_order`]) each step whose source copy the title wrote under
/// the flights' declared writes since the copy took it
/// (`Shadow::stale_why`): on the card that copy holds older bytes
/// there than title memory where the flights' shaders write nothing, and
/// the card would copy those. A fill so taken off is done on the CPU once
/// its flights have landed (`Planned::Wait`); whether a copy or a refresh
/// was taken off (the submission may then be blocked).
fn recheck_plan() -> bool {
    // Whether the source piece `[a, a + n)` of `w` still holds bytes the
    // title changed after the copy took them (`kind`: 0 a copy, 1 a
    // refresh, 2 a fill; counted in `RECHECK`).
    let stale = |w: &crate::shadow::Shadow, a: usize, n: usize, kind: usize| -> bool {
        let Some(why) = w.stale_why(a, n) else {
            return false;
        };
        RECHECK[kind * 3 + why].fetch_add(1, Ordering::Relaxed);
        true
    };
    PLANNED.with(|p| {
        let mut p = p.borrow_mut();
        let before = p.len();
        let mut waits = Vec::new();
        p.retain(|at, planned| match planned {
            Planned::Copy(source, _, src, len, _) => !stale(source, *src, *len, 0),
            &mut Planned::Fill(ref shadow, _, _, _, list, from, to) => {
                if stale(shadow, from, to - from, 2) {
                    // On the CPU after all, once its flights have landed.
                    waits.push((*at, Planned::Wait(list, from, to)));
                    return false;
                }
                true
            }
            // Each piece looked at (and counted), not only up to the first
            // stale one.
            Planned::Refresh(pieces) => !pieces
                .iter()
                .fold(false, |any, (w, a, b)| stale(w, *a, b - a, 1) || any),
            Planned::Wait(..) => true,
        });
        let dropped = before - p.len();
        CARD_ORDER[6].fetch_add(dropped as u64, Ordering::Relaxed);
        p.extend(waits);
        before > p.len()
    })
}

/// Diagnostics: a title buffer copy whose bytes flights write, said for
/// the first 24 (destination, source, bytes): the copies on both sides,
/// whose writes it meets, the pipelines its list binds, and why it is not
/// done on the card if it is not.
#[cfg(feature = "diagnostics")]
fn say_blocked_copy(
    list: &HostList,
    dst: usize,
    src: usize,
    len: usize,
    by_copy: &[(usize, usize, usize)],
    why: Option<&str>,
) {
    static SAID: Mutex<Vec<(usize, usize, usize)>> = Mutex::new(Vec::new());
    {
        let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
        if said.len() >= 24 || said.contains(&(dst, src, len)) {
            return;
        }
        said.push((dst, src, len));
    }
    let span = |at: usize| {
        crate::shadow::find(at as u64, len as u64).map(|c| {
            let (a, n) = c.span();
            format!(
                "{a:#x}+{n:#x}{}",
                if c.carded() { " on the card" } else { "" }
            )
        })
    };
    let met: Vec<String> = by_copy
        .iter()
        .filter(|&&(_, a, b)| a < src + len && src < b || a < dst + len && dst < b)
        .map(|&(o, a, b)| format!("{a:#x}..{b:#x} by {o:#x}"))
        .collect();
    let pipelines: Vec<_> = list.pipelines_used().into_iter().take(4).collect();
    tracing::debug!(
        dst = format_args!("{dst:#x}"),
        src = format_args!("{src:#x}"),
        len,
        source = ?span(src),
        destination = ?span(dst),
        met = ?met,
        pipelines = ?pipelines,
        on_card = why.is_none(),
        why_not = why.unwrap_or(""),
        "settles: a title buffer copy reads or writes bytes flights' shaders write (the first 24)"
    );
}

/// Diagnostics: as [`say_blocked_copy`], for a refresh over bytes another
/// copy's shaders write (the first 24 copies and ranges).
#[cfg(feature = "diagnostics")]
fn say_blocked_refresh(
    copy: &crate::shadow::Shadow,
    from: usize,
    to: usize,
    by_copy: &[(usize, usize, usize)],
    why: Option<&str>,
) {
    static SAID: Mutex<Vec<(u64, usize, usize)>> = Mutex::new(Vec::new());
    let (start, n) = copy.span();
    {
        let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
        if said.len() >= 24 || said.contains(&(start, from, to)) {
            return;
        }
        said.push((start, from, to));
    }
    let met: Vec<String> = by_copy
        .iter()
        .filter(|&&(_, a, b)| a < to && from < b)
        .map(|&(o, a, b)| format!("{a:#x}..{b:#x} by {o:#x}"))
        .collect();
    tracing::debug!(
        copy = format_args!("{start:#x}+{n:#x}{}", if copy.carded() { " on the card" } else { "" }),
        id = format_args!("{:#x}", copy as *const _ as usize),
        range = format_args!("{from:#x}..{to:#x}"),
        met = ?met,
        on_card = why.is_none(),
        why_not = why.unwrap_or(""),
        "settles: a refresh meets bytes another copy's shaders write (the first 24)"
    );
}

/// Whether `[from, to)` touches one of `ranges` (in order, joined).
fn touches(ranges: &[(usize, usize)], from: usize, to: usize) -> bool {
    if from >= to {
        return false;
    }
    let at = ranges.partition_point(|r| r.1 <= from);
    ranges.get(at).is_some_and(|r| r.0 < to)
}

/// Whether `[from, to)` of `copy` overlaps an in-flight write belonging to
/// another host copy or to a read-back (`owner == 0`).
fn touches_other(
    written: &[(usize, usize)],
    by_copy: &[(usize, usize, usize)],
    copy: usize,
    from: usize,
    to: usize,
) -> bool {
    touches(written, from, to)
        && by_copy
            .iter()
            .any(|&(owner, a, b)| owner != copy && a < to && b > from)
}

/// `ranges` with `more`, in order, joined where they overlap or touch.
fn join_ranges(ranges: &mut Vec<(usize, usize)>, more: impl IntoIterator<Item = (usize, usize)>) {
    ranges.extend(more.into_iter().filter(|r| r.0 < r.1));
    ranges.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for &(from, to) in ranges.iter() {
        match out.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => out.push((from, to)),
        }
    }
    *ranges = out;
}

/// `(owner, from, to)` ranges joined per `owner` where they overlap or touch.
fn join_copy_ranges(
    ranges: &mut Vec<(usize, usize, usize)>,
    more: impl IntoIterator<Item = (usize, usize, usize)>,
) {
    ranges.extend(more.into_iter().filter(|r| r.1 < r.2));
    ranges.sort_unstable();
    let mut out: Vec<(usize, usize, usize)> = Vec::with_capacity(ranges.len());
    for &(owner, from, to) in ranges.iter() {
        match out.last_mut() {
            Some(last) if last.0 == owner && from <= last.2 => last.2 = last.2.max(to),
            _ => out.push((owner, from, to)),
        }
    }
    *ranges = out;
}

/// Whether anything is in the air.
fn flying() -> bool {
    if !late() {
        return false;
    }
    let line = line();
    // (With the relay: also while flights are being landed.)
    line.settling || line.line.iter().any(|l| matches!(l, Late::Run(_)))
}

/// With flights in the air ([`late`]): why `runs` cannot be prepared
/// before they are settled, if so. Preparing reads title memory on the
/// CPU (the title's buffer copies, fills of upload memory, textures, or
/// another host copy over the same bytes) and runs steps of ours that may
/// read or write it anywhere; what the flights write is not there yet.
fn late_blocked(runs: &[&HostList]) -> Option<usize> {
    let _zone = tempo_tracy::zone!("late_blocked");
    let (written, by_copy) = {
        let line = line();
        if line.written.is_empty() {
            return None;
        }
        (line.written.clone(), line.by_copy.clone())
    };
    blocked_by(&written, &by_copy, runs, true)
}

/// [`blocked_by`] over one slice of steps against `written` (joined) and
/// `by_copy` (per owner): `(reason,
/// read_stat)`, with `WHY_RUN` taking precedence over an earlier `WHY_READ`.
/// Merges #191 (aliased refreshes, read-backs, late writes) and #207
/// (`Step::HostRead`, run-first ordering).
fn blocked_by_steps<'a>(
    written: &[(usize, usize)],
    by_copy: &[(usize, usize, usize)],
    steps: impl IntoIterator<Item = &'a Step>,
) -> Option<(usize, Option<usize>)> {
    if written.is_empty() {
        return None;
    }
    let any_written = |from: usize, to: usize| touches(written, from, to);
    let mut read_stat: Option<Option<usize>> = None;
    for step in steps {
        match step {
            &Step::Copy(dst, src, len, _) => {
                // Done on the card in queue order ([`copy_late`]).
                if planned(step) {
                    continue;
                }
                if read_stat.is_none()
                    && (any_written(src, src + len) || any_written(dst, dst + len))
                {
                    read_stat = Some(Some(15));
                }
            }
            &Step::Fill(_, src, len, _) => {
                // Done on the card in the list's prelude ([`fill_late`]).
                if read_stat.is_none() && !planned(step) && any_written(src, src + len) {
                    read_stat = Some(Some(16));
                }
            }
            &Step::HostRead(src, len, _) => {
                if read_stat.is_none() && any_written(src, src + len) {
                    read_stat = Some(Some(16));
                }
            }
            Step::Refresh(shadow, address, len, _) => {
                if read_stat.is_none() && !planned(step) {
                    let (from, to) = (*address, *address + *len);
                    let copy = std::sync::Arc::as_ptr(shadow) as usize;
                    if touches_other(written, by_copy, copy, from, to) {
                        read_stat = Some(Some(17));
                    }
                }
            }
            // A refresh of exactly a range reads title memory as a refresh does.
            Step::Exact(shadow, address, len, _) => {
                if read_stat.is_none() {
                    let (from, to) = (*address, *address + *len);
                    let copy = std::sync::Arc::as_ptr(shadow) as usize;
                    if touches_other(written, by_copy, copy, from, to) {
                        read_stat = Some(Some(17));
                    }
                }
            }
            Step::Run(_) => return Some((WHY_RUN, None)),
            Step::GpuWrite(..) | Step::Host(_) => {}
        }
    }
    read_stat.map(|stat| (WHY_READ, stat))
}

/// [`late_blocked`] against `written` (joined) and `by_copy` (per owner);
/// `count` whether the kind of read is
/// counted for the frame line.
fn blocked_by(
    written: &[(usize, usize)],
    by_copy: &[(usize, usize, usize)],
    runs: &[&HostList],
    count: bool,
) -> Option<usize> {
    if written.is_empty() {
        return None;
    }
    let mut read_stat: Option<Option<usize>> = None;
    for list in runs {
        let deferred = list.deferred();
        if let Some((why, stat)) = blocked_by_steps(written, by_copy, &deferred.copies) {
            if why == WHY_RUN {
                return Some(WHY_RUN);
            }
            if read_stat.is_none() {
                read_stat = Some(stat);
            }
        }
    }
    if let Some(stat) = read_stat {
        if count && let Some(slot) = stat {
            LATE_STATS[slot].fetch_add(1, Ordering::Relaxed);
        }
        return Some(WHY_READ);
    }
    None
}

/// With flights in the air, after the submission's write-watch asking:
/// whether `runs` refresh a range of a host copy that a flight's shaders
/// may write and that the title wrote since it was last copied. The
/// refresh leaves ranges shaders are writing alone (`Shadow::update`), so
/// the title's bytes there would reach the card a submission late.
fn stale_under_flights(runs: &[&HostList]) -> bool {
    use std::sync::Arc;
    // Per copy, the span of what is refreshed (a flush brings that much
    // up to date at most).
    let mut spans: Vec<(Arc<crate::shadow::Shadow>, usize, usize)> = Vec::new();
    for list in runs {
        for step in &list.deferred().copies {
            // A range brought up to date exactly by the engine's size
            // (`Step::Exact`) leaves what shaders may be writing alone just
            // as a plain refresh does.
            let refreshed = match step {
                Step::Refresh(shadow, address, len, _) => Some((shadow, address, len)),
                Step::Exact(shadow, address, len, _) => Some((shadow, address, len)),
                _ => None,
            };
            if let Some((shadow, address, len)) = refreshed
                && shadow.writes_pending()
            {
                match spans.iter_mut().find(|s| Arc::ptr_eq(&s.0, shadow)) {
                    Some(s) => (s.1, s.2) = (s.1.min(*address), s.2.max(*address + *len)),
                    None => spans.push((shadow.clone(), *address, *address + *len)),
                }
            }
        }
    }
    // The title's bytes are put in beside the flights' writes; a settle is
    // still due where that could not be done. At most this many changed
    // runs go up to copies in the card's memory, each a copy of its own
    // there.
    let mut runs_left = 512;
    spans
        .iter()
        .any(|(shadow, from, to)| shadow.merge_under_writes(*from, *to - *from, &mut runs_left))
}

/// A fence signal on a queue ([`late`]): goes behind the flights in the
/// air, if there are any, and is set when they are settled. Whether it
/// did; if not the caller sets the fence now.
pub(crate) fn late_signal(fence: crate::object::This, value: u64) -> bool {
    if !late() {
        return false;
    }
    let mut line = line();
    if !line.push_signal(fence, value) {
        return false;
    }
    LATE_STATS[14].fetch_add(1, Ordering::Relaxed);
    drop(line);
    // A signal alone (behind a settle under way) has no flight to wake
    // the helper thread for it.
    LINE_MOVED.notify_one();
    RELAY_MOVED.notify_one();
    true
}

// From LarpCity 06f513b8 (#5507, GPL-3.0-or-later).
#[cfg(test)]
mod rt_order_tests {
    use super::{TexUse, Touch, across, meet};

    #[test]
    fn meet_orders_cross_queue_rt_writes_without_serializing_non_rt_work() {
        let none = Touch::default();
        let read = Touch {
            rt_read: true,
            ..Touch::default()
        };
        let write = Touch {
            rt_write: true,
            ..Touch::default()
        };
        let both = Touch {
            rt_read: true,
            rt_write: true,
            ..Touch::default()
        };

        // RT write meets RT read or RT write in either direction.
        assert!(meet(&write, &read).order);
        assert!(meet(&read, &write).order);
        assert!(meet(&write, &write).order);
        assert!(meet(&both, &read).order);
        assert!(meet(&read, &both).order);

        // Concurrent RT reads and non-RT compute still overlap freely.
        assert!(!meet(&read, &read).order);
        assert!(!meet(&write, &none).order);
        assert!(!meet(&none, &write).order);
        assert!(!meet(&read, &none).order);
        assert!(!meet(&none, &none).order);
    }

    #[test]
    fn builds_of_structures_are_waited_for_by_what_uses_one_alone() {
        let texture = |bracket| {
            let u = TexUse {
                write: false,
                bracket,
            };
            Touch {
                textures: [(1, u)].into_iter().collect(),
                ..Touch::default()
            }
        };
        let builds = Touch {
            rt_write: true,
            builds: true,
            ..Touch::default()
        };
        let traces = Touch {
            rt_read: true,
            ..texture(true)
        };
        let other = Touch::default();
        // A list that takes a texture to a copy layout waits for what may read it through a
        // heap: not for builds, but for the flight before them.
        assert_eq!(
            across(0, &texture(true), &[(5, Some(&builds))], 0, 0),
            (0, None)
        );
        let both = [(4, Some(&other)), (5, Some(&builds))];
        assert_eq!(
            across(0, &texture(true), &both, 0, 0),
            (0, Some((4, [1, 0])))
        );
        assert_eq!(across(0, &traces, &both, 0, 0).0, 5);
    }
}

#[cfg(test)]
mod late_signal_tests {
    use super::{Late, Line, settle_late_signal};
    use crate::object::{self, S_OK, This};

    #[test]
    fn late_signal_retains_fence_until_settled_or_dropped() {
        let make_fence = |initial: u64| -> This {
            let mut out: This = std::ptr::null();
            assert_eq!(
                crate::fence::create(
                    std::ptr::null(),
                    initial,
                    0,
                    &crate::fence::FENCE_IIDS[0],
                    &mut out,
                ),
                S_OK
            );
            out
        };
        let release_com = |obj: This| -> u32 {
            let rel: extern "system" fn(This) -> u32 =
                unsafe { std::mem::transmute(*(*obj).table().add(2)) };
            rel(obj)
        };
        let refs = |obj: This| -> u32 {
            object::add_ref(obj);
            release_com(obj)
        };

        let mut line = Line::new();
        let f1 = make_fence(0);
        let f2 = make_fence(0);
        let f3 = make_fence(0);

        // Idle line does not enqueue or retain.
        assert!(!line.push_signal(f1, 7));
        assert_eq!(refs(f1), 1);

        // While a flight is settling, late signals retain their fence.
        line.settling = true;
        assert!(line.push_signal(f1, 7));
        assert_eq!(refs(f1), 2);
        assert!(line.push_signal(f2, 9));
        assert_eq!(refs(f2), 2);

        // Title releases f1 before settle: the deferred Late::Signal keeps it alive.
        assert_eq!(release_com(f1), 1);
        assert_eq!(crate::fence::value(f1), 0);

        // Settle both signals: f1 is written safely then freed on drop; f2 reaches 9 and drops to 1.
        for item in line.line.drain(..) {
            match item {
                Late::Signal(fence, value) => settle_late_signal(fence, value),
                _ => unreachable!("only Late::Signal items queued"),
            }
        }
        assert_eq!(crate::fence::value(f2), 9);
        assert_eq!(refs(f2), 1);
        assert_eq!(release_com(f2), 0);

        // Dropping an unsettled Late::Signal also releases its fence reference.
        assert!(line.push_signal(f3, 11));
        assert_eq!(refs(f3), 2);
        line.line.clear();
        assert_eq!(refs(f3), 1);
        assert_eq!(release_com(f3), 0);
    }
}

/// A queue stands at `wait`, which memory does not meet now ([`late`]):
/// whether it is met once the flights in the air have run. A flight's
/// bottom-of-pipe write of a value that meets it says yes without a wait
/// for the card: the part behind the wait goes to the card behind the
/// write's mark (the fence signal behind the list that holds the write,
/// [`Sent`]'s `writes`), which is the order the wait asks for; on the
/// flight's own host queue that is the queue's order, on the other a wait
/// for that value of the flight's queue's fence. If the flights may write
/// the value in a way not known here (shaders, a timestamp, another
/// width), they are settled and memory is asked again. If it is met: per
/// host queue (`crate::queues`) the fence value it waits behind (0: none).
pub(crate) fn late_met(wait: &crate::list::ValueWait) -> Option<[u64; 2]> {
    let (address, bytes) = wait.place();
    {
        let line = line();
        if line.line.is_empty() && line.in_hand.is_empty() {
            return None;
        }
        let mut unsure = touches(&line.written, address, address + bytes);
        // (With the relay: first the writes of flights being landed, which
        // the card has run.)
        // A write of a flight in the air counts from its own mark: the value
        // of the flight's host queue fence signalled behind the list that
        // holds it, which is the flight's own fence unless that list ends
        // at the write.
        let mut flight = None;
        let writes = line
            .in_hand
            .iter()
            .map(|(at, what, n)| (None, at, what, n))
            .chain(line.line.iter().filter_map(|item| match item {
                Late::Run(f) => {
                    flight = Some((f.queue, f.fence));
                    None
                }
                Late::Write(at, what, n, mark) => {
                    Some((flight.map(|(q, f)| (q, f, *mark)), at, what, n))
                }
                Late::Signal(..) => None,
            }));
        for (by, at, what, n) in writes {
            if *at >= address + bytes || address >= *at + *n {
                continue;
            }
            match what {
                crate::queue::Written::Value(v) if *at == address && *n >= bytes => {
                    if wait.holds_for(*v) {
                        LATE_STATS[13].fetch_add(1, Ordering::Relaxed);
                        let mut after = [0; 2];
                        if let Some((queue, fence, mark)) = by {
                            after[queue] = if mark == 0 { fence } else { mark.min(fence) };
                            crate::queues::met_at(mark != 0 && mark < fence);
                        }
                        return Some(after);
                    }
                }
                _ => unsure = true,
            }
        }
        if !unsure {
            return None;
        }
    }
    settle_now(WHY_VALUE);
    wait.met().then_some([0; 2])
}

/// Settles the flights in the air, if any ([`Host::settle`]), for reason
/// `why` (one of the `WHY_` places). Not from inside a submission.
pub(crate) fn settle_now(why: usize) {
    if !late() {
        return;
    }
    let Some(host) = host() else {
        return;
    };
    let locking = crate::submitzones::within(crate::submitzones::Kind::Lock);
    let mut submitted = host.submitted.lock().unwrap_or_else(|e| e.into_inner());
    drop(locking);
    host.settle(&mut submitted, why);
}

/// [`settle_now`] for a fence the title blocks on.
pub(crate) fn settle_for_fence() {
    settle_now(WHY_FENCE);
}

/// Since the last frame-rate line, with [`late`]: the most host lists
/// waiting in [`Line::landed`] at once, and the longest time in
/// microseconds from a flight's landing to the reset of its lists.
static LAND_STATS: [std::sync::atomic::AtomicU64; 2] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// The lander ([`late`]): resets the host lists of landed flights and keeps
/// them for reuse, as a queue does for the lists it ran
/// (`crate::list::recycle`: descriptor slots, scratch chunks, allocator
/// leases, each behind a lock of its own). A thread of its own, so that a
/// wait elsewhere (the helper's for the card or for a queue's release)
/// never leaves landed lists piling up with what they hold. It waits only
/// on the line's lock and [`LINE_LANDED`], and takes the whole list at
/// once; it is the only thread that takes from it, so nothing is given
/// back twice. No one waits for the list to drain: the count of lists in
/// the air ([`LATE_MOST`]) leaves landed lists out. It never ends; the
/// process ends it.
fn lander() {
    frame_thread();
    crate::front::critical();
    loop {
        let landed = {
            let mut line = line();
            while line.landed.is_empty() {
                let _noted = crate::stall::doing(crate::stall::Doing::Idle, 0);
                line = LINE_LANDED.wait(line).unwrap_or_else(|e| e.into_inner());
            }
            std::mem::take(&mut line.landed)
        };
        let _zones = crate::submitzones::enter(crate::submitzones::Place::Land);
        for (at, lists, order) in landed {
            crate::list::recycle(lists, &order);
            LAND_STATS[1].fetch_max(at.elapsed().as_micros() as u64, Ordering::Relaxed);
        }
    }
}

/// The thread that looks at what queues hold once something was landed
/// away from a queue's own calls ([`late`]; it takes locks a waiter may
/// hold). It never ends; the process ends it.
fn late_helper() {
    frame_thread();
    loop {
        {
            let mut line = line();
            while !line.poke {
                let _noted = crate::stall::doing(crate::stall::Doing::Idle, 0);
                line = LINE_MOVED.wait(line).unwrap_or_else(|e| e.into_inner());
            }
            line.poke = false;
        }
        let _zone = tempo_tracy::zone!("queues looked at after a landing");
        crate::queue::release_held(false, crate::queue::Releaser::Helper);
    }
}

/// Starts the threads of [`late`], once: the one that looks at what
/// queues hold, the lander, and the one that lands flights.
fn late_threads() {
    static HELPER: std::sync::Once = std::sync::Once::new();
    HELPER.call_once(|| {
        if let Err(e) = std::thread::Builder::new().name("tempo-late-wait".into()).spawn(late_helper) {
            tracing::warn!(error = %e, "submissions: no thread to look at what queues hold once flights land");
        }
        // Without it landed lists would never come back for reuse.
        if let Err(e) = std::thread::Builder::new().name("tempo-land".into()).spawn(lander) {
            fail(format_args!("no thread to reset the lists of landed submissions: {e}"));
        }
        tracing::debug!("submissions: sent to the card without a wait for each, landed by a thread of their own");
        // Without it nothing would ever land.
        if let Err(e) = std::thread::Builder::new().name("tempo-relay".into()).spawn(relay_worker) {
            fail(format_args!("no thread to land submissions sent ahead: {e}"));
        }
        presend_start();
    });
}

// ---------------------------------------------------------------- bandaid: TEMPO_PRESEND
//
// `TEMPO_PRESEND=<ms>` (off by default; `1` means 2 ms): a thread `tempo-presend` makes a submission of no title list
// (`Host::presend`) when the title's submitting thread has been out of every ExecuteCommandLists for at least that
// long and the last such submission is that old too. Such a submission runs the stages every submission runs ahead
// of its lists (sweep, the slots that waited for textures, freed slots, the video planes, the pieces' uploads, the
// texture events' uploads and slots, the buffer objects' and taken buffers' bytes, the fed heap's copies, the tile
// mappings, the card's copies) and a signal: the work the title's next execute would find waiting is done in the
// title's idle stretch (in the heavy scene between execute 1, returned at ms 3.5, and execute 2, called at ms 12),
// not inside execute 2 while the card runs dry. Work moves; nothing is added but the stages' fixed part and one
// signal per presend. Not while a queue holds lists at a wait (`crate::queue::holding`: those would run after
// uploads made after their submission) or with `TEMPO_BEHIND`. Counted in "bandaid presend" with the frame line.

thread_local! {
    /// This thread is making a presend: the fed heap's send is left to the next submission of the title's.
    static PRESENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Microseconds since [`EPOCH`] when the title's last execute returned; executes under way.
pub(crate) static EXEC_LAST_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(crate) static EXEC_BUSY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Presends made, their microseconds, skipped for a held queue, skipped for the submission lock held.
static PRESEND_STATS: [std::sync::atomic::AtomicU64; 4] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 4];

pub(crate) fn epoch_us() -> u64 {
    static EPOCH: OnceLock<std::time::Instant> = OnceLock::new();
    EPOCH
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_micros() as u64
}

/// `TEMPO_PRESEND`'s gap in microseconds, 0: off.
fn presend_gap_us() -> u64 {
    static GAP: OnceLock<u64> = OnceLock::new();
    *GAP.get_or_init(|| {
        match std::env::var("TEMPO_PRESEND")
            .ok()
            .map(|v| v.trim().to_owned())
            .as_deref()
        {
            None | Some("" | "0") => 0,
            Some("1") => 2000,
            Some(ms) => ms
                .parse::<f64>()
                .map_or(0, |ms| (ms.clamp(0.5, 20.0) * 1000.0) as u64),
        }
    })
}

/// The title's execute begins (`crate::queue::execute`).
pub(crate) fn exec_begins() {
    EXEC_BUSY.fetch_add(1, Ordering::AcqRel);
}

/// The title's execute returns.
pub(crate) fn exec_ends() {
    EXEC_LAST_US.store(epoch_us(), Ordering::Release);
    EXEC_SINCE_PRESENT.fetch_add(1, Ordering::AcqRel);
    EXEC_BUSY.fetch_sub(1, Ordering::AcqRel);
}

/// The title's executes returned since its last present (`crate::front::frame`): a presend waits for the
/// frame's first execute (presends right after the present held execute 1 at the submission lock).
pub(crate) static EXEC_SINCE_PRESENT: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// The title presented.
pub(crate) fn exec_presented() {
    EXEC_SINCE_PRESENT.store(0, Ordering::Release);
}

fn presend_start() {
    let gap = presend_gap_us();
    if gap == 0 {
        return;
    }
    if crate::behind::on() {
        tracing::info!("TEMPO_PRESEND: not with TEMPO_BEHIND; off");
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("tempo-presend".into())
        .spawn(move || {
            frame_thread();
            crate::front::critical();
            let Some(host) = host() else { return };
            let mut last = 0u64;
            loop {
                std::thread::sleep(std::time::Duration::from_micros(500));
                let now = epoch_us();
                if EXEC_BUSY.load(Ordering::Acquire) != 0
                    || EXEC_SINCE_PRESENT.load(Ordering::Acquire) == 0
                {
                    continue;
                }
                let ended = EXEC_LAST_US.load(Ordering::Acquire);
                if ended == 0 || now < ended + gap || now < last + gap {
                    continue;
                }
                // (Not for the fed heap's copies: its own thread prepares them, and a presend that took them recorded
                // thousands on this thread and held execute 2 at the submission lock.)
                if !(crate::shadow::owned_sends_waiting()
                    || crate::texevents::waiting()
                    || crate::pieces::waiting())
                {
                    continue;
                }
                if crate::queue::holding() || crate::queue::batch_pending() {
                    PRESEND_STATS[2].fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                // Not into a submission under way (the title's present, a compute submission): the next look.
                match host.submitted.try_lock() {
                    Ok(guard) => drop(guard),
                    Err(_) => {
                        PRESEND_STATS[3].fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                }
                let began = std::time::Instant::now();
                PRESENDING.set(true);
                host.presend();
                PRESENDING.set(false);
                last = epoch_us();
                PRESEND_STATS[0].fetch_add(1, Ordering::Relaxed);
                PRESEND_STATS[1].fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
            }
        });
    match spawned {
        Ok(_) => tracing::info!(
            "TEMPO_PRESEND: a thread makes the submissions' sends after {} ms out of the title's executes",
            gap as f64 / 1000.0
        ),
        Err(e) => tracing::warn!(error = %e, "TEMPO_PRESEND: no thread; off"),
    }
}

/// The presend line (with the frame line), over `frames`.
pub(crate) fn presend_line(frames: f64) {
    if presend_gap_us() == 0 || frames <= 0.0 {
        return;
    }
    let s: Vec<u64> = PRESEND_STATS
        .iter()
        .map(|a| a.swap(0, Ordering::Relaxed))
        .collect();
    tracing::info!(
        "bandaid presend (TEMPO_PRESEND), a frame: {:.2} submissions of no title list, {:.3} ms in all on tempo-presend; \
         skipped for a queue holding lists {:.2}, for the submission lock held {:.2}",
        s[0] as f64 / frames,
        s[1] as f64 / 1000.0 / frames,
        s[2] as f64 / frames,
        s[3] as f64 / frames
    );
}

/// With [`late`]: waits until `done` says so of the line, looked at each
/// time flights have landed. Counted as a settle for `why`, and its time
/// as waiting for the card. The caller may hold the submission lock: the
/// thread that lands flights never takes it.
fn relay_wait(why: usize, done: impl Fn(&Line) -> bool) {
    let mut line = line();
    if done(&line) {
        return;
    }
    LATE_STATS[1].fetch_add(1, Ordering::Relaxed);
    LATE_STATS[why].fetch_add(1, Ordering::Relaxed);
    let _par = crate::parwaits::waiting(why, line.lists);
    if line
        .line
        .iter()
        .any(|item| matches!(item, Late::Run(f) if f.queue == crate::queues::COMPUTE))
    {
        crate::queues::settled();
    }
    let was_working = working(false);
    let zone = crate::submitzones::within(crate::submitzones::Kind::Landings);
    let waiting = std::time::Instant::now();
    let noted = crate::stall::doing(crate::stall::Doing::LineWait, why as u64);
    while !done(&line) {
        line = LINE_LANDED.wait(line).unwrap_or_else(|e| e.into_inner());
    }
    drop(noted);
    drop(line);
    drop(zone);
    stood(waiting);
    working(was_working);
    let us = waiting.elapsed().as_micros() as u64;
    LATE_STATS[12].fetch_add(us, Ordering::Relaxed);
    LATE_WAITED[why.min(10)].fetch_add(us, Ordering::Relaxed);
    SUBMISSION_US[1].fetch_add(us, Ordering::Relaxed);
    crate::reflex::waited_for_card(us);
}

/// What the thread that lands flights fetches card copies' pieces with
/// ([`late`]): a list, a fence and an event of its own (the host's are
/// behind the submission lock), and the memory the pieces come down to.
struct RelayFetch {
    list: Prelude,
    fence: ID3D12Fence,
    event: HANDLE,
    /// The last value signalled on `fence`.
    sent: u64,
    /// Buffer, mapping, bytes.
    buffer: Option<(ID3D12Resource, usize, u64)>,
}

/// The thread that lands flights ([`late`]): as soon as the card has run
/// the first flights of the line it takes them, with what follows them,
/// and does what they left to do ([`Host::relay_land`]); else it waits for
/// the card, or for a flight. It takes neither the submission lock nor
/// anything a caller of [`Host::settle`] may hold: resetting the landed
/// lists is left to [`lander`], looking at what queues hold to
/// [`late_helper`].
fn relay_worker() {
    frame_thread();
    crate::front::critical();
    let Some(host) = host() else {
        return;
    };
    #[cfg(feature = "diagnostics")]
    crate::copystat::own_thread();
    // Its merges spread over threads are counted apart from the submitting
    // thread's refreshes and snapshots.
    crate::shadow::wide_behind();
    // SAFETY: a plain event of our own.
    let Ok(event) = (unsafe { CreateEventW(None, false, false, None) }) else {
        fail(format_args!(
            "no event for the thread that lands submissions sent ahead"
        ));
    };
    let mut fetch: Option<RelayFetch> = None;
    loop {
        // bandaid (`TEMPO_CHAIN_PRIO`): at the level found now.
        crate::front::chain_thread();
        let next = {
            let mut line = line();
            loop {
                if line.line.is_empty() {
                    let _noted = crate::stall::doing(crate::stall::Doing::Idle, 0);
                    line = RELAY_MOVED.wait(line).unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                let fences: Vec<Option<(usize, u64)>> = line
                    .line
                    .iter()
                    .map(|l| match l {
                        Late::Run(flight) => Some((flight.queue, flight.fence)),
                        _ => None,
                    })
                    .collect();
                // SAFETY: plain queries.
                let completed = host
                    .fences
                    .each_ref()
                    .map(|f| unsafe { f.GetCompletedValue() });
                let n = landable(&fences, completed);
                if n == 0 {
                    // The first thing is a flight the card has not run.
                    break Err(fences[0].unwrap_or((crate::queues::GRAPHICS, 0)));
                }
                line.settling = true;
                let items: Vec<Late> = line.line.drain(..n).collect();
                line.in_hand = items
                    .iter()
                    .filter_map(|l| match l {
                        Late::Write(at, what, bytes, _) => Some((*at, *what, *bytes)),
                        _ => None,
                    })
                    .collect();
                break Ok(items);
            }
        };
        match next {
            Ok(items) => host.relay_land(items, &mut fetch),
            Err((queue, target)) => {
                let waiting = std::time::Instant::now();
                // SAFETY: the flight's queue's fence and this thread's event.
                let waited = unsafe {
                    host.fences[queue]
                        .SetEventOnCompletion(target, event)
                        .map(|()| {
                            wait_card(event, "the relay");
                        })
                };
                if waited.is_err() {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                RELAY_STATS[2].fetch_add(waiting.elapsed().as_micros() as u64, Ordering::Relaxed);
            }
        }
    }
}

/// [`late`]: what shaders wrote to the declared ranges `back` of copies
/// in the PC's memory goes into title memory. As [`hand_back`], each byte
/// once, the pieces that differ found on several threads; but the merge is
/// `Shadow::relay_merge`, which does not write the copy, and the ranges
/// are not done with here (each flight's are, afterwards).
fn relay_hand_back(back: &[Declared]) {
    let _zone = tempo_tracy::zone!("relay: hand back what shaders wrote");
    let mut work: Vec<(std::sync::Arc<crate::shadow::Shadow>, usize, usize)> = Vec::new();
    for (shadow, declared) in back {
        if shadow.carded() {
            continue;
        }
        let mut spans: Vec<(usize, usize)> = Vec::new();
        join_ranges(&mut spans, declared.iter().copied());
        for &(from, to) in &spans {
            shadow.relay_compared(from, to - from);
        }
        work.extend(
            spans
                .into_iter()
                .map(|(from, to)| (shadow.clone(), from, to)),
        );
    }
    if work.is_empty() {
        return;
    }
    #[cfg(feature = "diagnostics")]
    let scanning = std::time::Instant::now();
    // Looked through without a lock: a piece that changes meanwhile (a
    // later flight writing, the title's bytes going in) is found now or by
    // that flight's landing, and the merge looks again under the lock.
    let found = crate::shadow::find_all(&work);
    #[cfg(feature = "diagnostics")]
    crate::copystat::add(
        crate::copystat::C::BackScanUs,
        scanning.elapsed().as_micros() as u64,
    );
    let (mut now, mut title) = (Vec::new(), Vec::new());
    for ((shadow, from, to), found) in work.iter().zip(found) {
        let mut written = 0;
        for (at, n) in found {
            written += shadow.relay_merge(at, n, &mut now, &mut title);
        }
        COPY_BACK[1].fetch_add(written as u64, Ordering::Relaxed);
        #[cfg(feature = "diagnostics")]
        crate::copystat::compared(*from, to - from, written);
        let _ = (from, to);
    }
}

/// For the frame-rate line: where the tables' constant views read through
/// root CBVs of their own were bound since the last one
/// ([`PROMOTED_CONSTANTS`]).
fn promoted_line(frames: f64) {
    let p: [f64; 13] = std::array::from_fn(|i| PROMOTED_CONSTANTS.take(i) as f64 / frames);
    tracing::debug!(
        "  tables' views bound as root CBVs of their own, a frame: {:.1} in the fed graphics heap \
         where they are, {:.1} on the card where they are, {:.1} from a piece's system copy, {:.1} copied on \
         the card, {:.1} filled at submission, {:.1} of no bytes; of the fed heap's not read there, {:.1} \
         not where a binding may begin, {:.1} for the room; {:.1} filled by an earlier bind of the list; buffer views read as \
         constants: {:.1} with no host copy, {:.1} in it where they are, {:.1} copied on the card, {:.1} with no \
         room",
        p[0],
        p[1],
        p[2],
        p[3],
        p[4],
        p[5],
        p[6],
        p[7],
        p[8],
        p[9],
        p[10],
        p[11],
        p[12],
    );
    let [bound, null] = [0, 1].map(|i| PROMOTED_IMAGES.take(i) as f64 / frames);
    tracing::debug!(
        "  tables' images bound as one-view tables of their own, a frame: {bound:.1}, {null:.1} of them at the \
         null slot"
    );
    let [bound, null] = [0, 1].map(|i| PROMOTED_UAVS.take(i) as f64 / frames);
    tracing::debug!(
        "  tables' texture UAVs bound as one-view tables of their own, a frame: {bound:.1}, {null:.1} of them at \
         the null slot"
    );
    let [calls, joined] = [0, 1].map(|i| BARRIER_BATCHES.take(i) as f64 / frames);
    tracing::debug!(
        "  title barrier calls recorded with the calls before them, a frame: {calls:.1}; texture transitions \
         joined into a neighbour's range: {joined:.1}"
    );
}

/// For the frame-rate line, with [`late`]: what the line of flights did
/// per frame since the last one.
fn late_line(frames: f64) {
    if !late() {
        return;
    }
    let s: Vec<f64> = LATE_STATS
        .iter()
        .map(|s| s.swap(0, Ordering::Relaxed) as f64 / frames)
        .collect();
    tracing::debug!(
        "submissions sent ahead per frame: {:.1} in {:.1} settles, {:.1} ms waiting for the card in them; \
         settled for: a synchronous submission or present {:.1}, a wait for a memory value {:.1}, \
         title memory changed under shader writes {:.1}, title memory read {:.1} (by a buffer copy {:.1}, a fill of upload memory {:.1}, \
         another copy {:.1}), a step of ours {:.1}, lists in the air {:.1}, \
         a blocking fence wait {:.1}; \
         {:.1} waits for memory values met by a flight's bottom-of-pipe write, {:.1} fence signals set behind flights",
        s[0],
        s[1],
        s[12] / 1000.0,
        s[WHY_SYNC],
        s[WHY_VALUE],
        s[WHY_STALE],
        s[WHY_READ],
        s[15],
        s[16],
        s[17],
        s[WHY_RUN],
        s[WHY_MOST],
        s[WHY_FENCE],
        s[13],
        s[14],
    );
    {
        let most = LAND_STATS[0].swap(0, Ordering::Relaxed);
        let longest = LAND_STATS[1].swap(0, Ordering::Relaxed) as f64 / 1000.0;
        let r = crate::queue::release_waited().map(|us| us as f64 / 1000.0 / frames);
        tracing::debug!(
            "landed lists: at most {most} waiting at once for their reset, {longest:.2} ms the longest from a landing to its reset; \
             waiting to look at what queues hold, per frame: the title's queue calls {:.2} ms, its presents {:.2}, \
             fence signals {:.2}, the thread that looks after a landing {:.2}, the memory value watcher {:.2}",
            r[0],
            r[1],
            r[2],
            r[3],
            r[4],
        );
    }
    {
        let w: Vec<f64> = LATE_WAITED
            .iter()
            .map(|w| w.swap(0, Ordering::Relaxed) as f64 / 1000.0 / frames)
            .collect();
        tracing::debug!(
            "of the waiting for the card in settles, per frame, by what settled: a synchronous submission or present {:.1} ms, \
             a wait for a memory value {:.1}, title memory changed under shader writes {:.1}, \
             title memory read {:.1}, a step of ours {:.1}, lists in the air {:.1}, a blocking fence wait {:.1}",
            w[WHY_SYNC],
            w[WHY_VALUE],
            w[WHY_STALE],
            w[WHY_READ],
            w[WHY_RUN],
            w[WHY_MOST],
            w[WHY_FENCE],
        );
    }
    #[cfg(feature = "diagnostics")]
    {
        let r: Vec<u64> = READ_SETTLES
            .iter()
            .map(|r| r.swap(0, Ordering::Relaxed))
            .collect();
        let n = r[0].max(1) as f64;
        tracing::debug!(
            "settles for title memory read per frame (with the relay): {:.1}, each {:.1} ms; flights in the air when \
             one began {:.1}, still in the air when it ended {:.1} (the card kept busy behind it), {:.1} of them \
             left nothing in the air (the card idle until the next submission is prepared); {:.1} ms of the \
             relay's waits for fetches of card copies' pieces ended inside them (a fetch runs behind every flight \
             sent before it, so pieces come down inside their own flight where they can); \
             of the settling submissions' steps, {:.0} of {:.0} came before the first one the flights block (those \
             could be done while waiting); settles for the sweep (at least {} ms apart): {:.2} a frame, {:.1} \
             ms a frame",
            r[0] as f64 / frames,
            r[3] as f64 / 1e3 / n,
            r[1] as f64 / n,
            r[2] as f64 / n,
            r[5] as f64 / frames,
            r[4] as f64 / 1e3 / frames,
            r[8] as f64 / n,
            r[9] as f64 / n,
            SWEEP_SETTLE_MS,
            r[6] as f64 / frames,
            r[7] as f64 / 1e3 / frames,
        );
        let l: Vec<u64> = FILL_LATE
            .iter()
            .map(|r| r.swap(0, Ordering::Relaxed))
            .collect();
        tracing::debug!(
            "  fills of upload memory that met flights' writes when their submission began, per frame \
             (on: {}): {:.1}; done on the card in their list's prelude {:.1} ({:.3} MB, in {:.1} \
             lists' preludes, each a barrier that waits for the work before it, the copies and a barrier for the \
             scratch); the others on the CPU after the flights they meet: before their list's steps {:.1} waits \
             ({:.1} ms), the rest found those flights landed by then",
            u8::from(fill_late()),
            l[3] as f64 / frames,
            l[0] as f64 / frames,
            l[4] as f64 / 1e6 / frames,
            l[5] as f64 / frames,
            l[1] as f64 / frames,
            l[2] as f64 / 1e3 / frames,
        );
        tracing::debug!(
            "  tables' constant views in the fed graphics heap, read in the heap view with no copy: {:.1} a frame",
            CONSTANTS_IN_PLACE.take(0) as f64 / frames,
        );
        let c: [f64; 12] = std::array::from_fn(|i| CARD_CONSTANTS.take(i) as f64 / frames);
        tracing::debug!(
            "  constant views of bytes in a buffer on the card, a frame: tables' views of what flights write {:.1} \
             bound where they are, {:.1} copied on the card for not lying on 256 bytes, {:.1} for the view's room; \
             of memory the GPU owns {:.1} bound where they are, {:.1} copied for not lying on 256 bytes, {:.1} for \
             the view's room; root views of memory the GPU owns not on 256 bytes, copied {:.1}; of the tables' \
             views not on 256 bytes of their host buffer, {:.1} at a title address on 256 bytes, {:.1} inside a \
             piece: {:.1} filled on the CPU from its system copy (no copy), and copied on the card {:.1} of a \
             piece a program was declared to write, {:.1} with no scratch memory (a copy on the card is three \
             legacy barrier calls and ends an open render pass)",
            c[0],
            c[1],
            c[2],
            c[3],
            c[4],
            c[5],
            c[6],
            c[7],
            c[8],
            c[9],
            c[10],
            c[11],
        );
        let w: Vec<f64> = WIDE_REFRESH
            .iter()
            .map(|r| r.swap(0, Ordering::Relaxed) as f64)
            .collect();
        let lw: Vec<f64> = crate::watch::LOCK_WAITS
            .iter()
            .map(|r| r.swap(0, Ordering::Relaxed) as f64)
            .collect();
        tracing::debug!(
            "the refreshes spread over threads per frame: {:.1} flushes, {:.1} ms of wall time, \
             {:.0} jobs (a copy each) of {:.1} ms in all (so {:.1} threads at once on average), the longest job of each \
             flush {:.1} ms summed, the submitting thread in jobs itself {:.1} ms (it stood {:.1} ms waiting for the \
             others); waits for the guards' lock {:.1} ms ({:.0} of 0.1 ms or more), for the write-watch journal's {:.1} \
             ms ({:.0}), all threads",
            w[0] / frames,
            w[1] / 1e3 / frames,
            w[2] / frames,
            w[3] / 1e3 / frames,
            w[3] / w[1].max(1.0),
            w[4] / 1e3 / frames,
            w[5] / 1e3 / frames,
            (w[1] - w[5]).max(0.0) / 1e3 / frames,
            lw[0] / 1e3 / frames,
            lw[2] / frames,
            lw[1] / 1e3 / frames,
            lw[3] / frames,
        );
        let p = crate::shadow::wide_stats().map(|v| v as f64);
        let notes = crate::stall::notes();
        tracing::debug!(
            "  the threads kept for work spread over threads, per frame: calls from the submitting side {:.1}, {:.1} ms \
             of wall time, {:.1} ms of it waiting for the kept threads after its own jobs; calls from the thread that \
             lands flights {:.1}, {:.1} ms, {:.1} ms waiting; jobs of another call run by a caller {:.1}; the stall \
             diagnostic's notes {:.0} and lock takers noted {:.0}",
            p[0] / frames,
            p[1] / 1e3 / frames,
            p[2] / 1e3 / frames,
            p[3] / frames,
            p[4] / 1e3 / frames,
            p[5] / 1e3 / frames,
            p[6] / frames,
            notes[0] as f64 / frames,
            notes[1] as f64 / frames,
        );
        let g = crate::shadow::gaps_stats().map(|v| v as f64);
        tracing::debug!(
            "  refreshes around ranges shaders of flights in the air may be writing, per frame: {:.0}, in {:.0} gaps",
            g[0] / frames,
            g[1] / frames,
        );
        let d = crate::shadow::snap_stats().map(|v| v as f64);
        tracing::debug!(
            "  shader-written ranges declared per frame: {:.0} declarations (their time: the phase \
             \"submission: shader-written ranges declared\"; {:.1} ms waiting for the copy's declared ranges' lock, {:.1} for the flights' counts', {:.1} for the snapshot's), each finding {:.1} \
             declared ranges and {:.1} flights' counted ranges in its copy on average; {:.0} found the snapshot's memory \
             without its lock, {:.1} snapshot buffers made ({:.1} ms); {:.1} MB noted for snapshots, taken in {:.1} \
             takings of {:.1} ms",
            d[0] / frames,
            d[2] / 1e3 / frames,
            d[3] / 1e3 / frames,
            d[4] / 1e3 / frames,
            d[1] / d[0].max(1.0),
            d[11] / d[0].max(1.0),
            d[12] / frames,
            d[6] / frames,
            d[7] / 1e3 / frames,
            d[10] / 1e6 / frames,
            d[8] / frames,
            d[9] / 1e3 / frames,
        );
        let k: Vec<[f64; 2]> = crate::safecopy::NOT_IN_PLACE
            .iter()
            .map(|r| {
                [
                    r[0].swap(0, Ordering::Relaxed) as f64 / frames,
                    r[1].swap(0, Ordering::Relaxed) as f64 / 1e6 / frames,
                ]
            })
            .collect();
        tracing::debug!(
            "reads of title memory through the kernel per frame, by why not in place: into title memory {:.0} \
             ({:.1} MB), the runtime changing the mapping {:.0} ({:.1} MB), the guards' lock held {:.0} ({:.1} MB), view \
             memory not read-only by us now (open for writing, absent, an alias) {:.0} ({:.1} MB), memory the guards \
             do not keep (write-watched heaps, windows) {:.0} ({:.1} MB)",
            k[0][0],
            k[0][1],
            k[2][0],
            k[2][1],
            k[3][0],
            k[3][1],
            k[4][0],
            k[4][1],
            k[5][0],
            k[5][1],
        );
        let c: Vec<u64> = CARD_ORDER
            .iter()
            .map(|r| r.swap(0, Ordering::Relaxed))
            .collect();
        tracing::debug!(
            "  done on the card in queue order instead of settling, per frame: title buffer copies whose bytes \
             flights write (on: {}) {:.1} ({:.3} MB; with {:.1} card copies of their bytes into other \
             copies over the destination that the submission refreshes after the copy), {:.1} left to the settle; \
             refreshes over bytes another copy's shaders write (on: {}) {:.1} followed by card \
             copies ({:.3} MB; {:.1} of them of copies not in the card's memory: windows), {:.1} left to the settle \
             (the first ones of each kind are said once, with why); {:.1} steps taken off the plan after the asking \
             (the title wrote their source under the flights' writes: copies, refreshes and fills), \
             and the waits that made {:.1} ms",
            u8::from(copy_late()),
            c[0] as f64 / frames,
            c[1] as f64 / 1e6 / frames,
            c[8] as f64 / frames,
            c[2] as f64 / frames,
            u8::from(refresh_late()),
            c[3] as f64 / frames,
            c[4] as f64 / 1e6 / frames,
            c[9] as f64 / frames,
            c[5] as f64 / frames,
            c[6] as f64 / frames,
            c[7] as f64 / 1e3 / frames,
        );
        let r: Vec<f64> = RECHECK
            .iter()
            .map(|r| r.swap(0, Ordering::Relaxed) as f64 / frames)
            .collect();
        tracing::debug!(
            "  steps taken off the plan after the asking, per frame, by why their source counted as written under \
             the flights' writes (not write-watched / the asking did not cover it / a 64 KiB page of it written \
             since the copy took it): title buffer copies {:.1} / {:.1} / {:.1}, refreshes (by piece) {:.1} / {:.1} / \
             {:.1}, fills {:.1} / {:.1} / {:.1}",
            r[0],
            r[1],
            r[2],
            r[3],
            r[4],
            r[5],
            r[6],
            r[7],
            r[8],
        );
        let f: Vec<u64> = READ_FIRST
            .iter()
            .map(|r| r.swap(0, Ordering::Relaxed))
            .collect();
        tracing::debug!(
            "  the first blocked step of those settles, per frame: a fill of upload memory only one host copy's \
             shaders may write {:.1} (a copy on the card behind the flights could take it without the settle), \
             another fill {:.1}, a title buffer copy {:.1}, a read of ours {:.1}, a refresh of a copy over bytes \
             another copy's shaders write {:.1}, a step that may write title memory {:.1}; it read {:.3} MB on \
             average, and met {:.1} MB of declared shader writes",
            f[0] as f64 / frames,
            f[1] as f64 / frames,
            f[2] as f64 / frames,
            f[3] as f64 / frames,
            f[4] as f64 / frames,
            f[5] as f64 / frames,
            f[6] as f64 / 1e6 / n,
            f[7] as f64 / 1e6 / n,
        );
    }
    {
        let r: Vec<f64> = RELAY_STATS
            .iter()
            .map(|r| r.swap(0, Ordering::Relaxed) as f64 / frames)
            .collect();
        tracing::debug!(
            "the relay per frame: {:.1} flights landed in {:.1} landings by the thread that copies back, \
             beside the submitting thread; that thread waited {:.1} ms for the card with nothing to land and {:.1} ms for \
             fetches of card copies' pieces, and was {:.1} ms landing in all (the frame line's \"copying back\" is its time; \
             \"settles\" above are waits of other threads for it)",
            r[1],
            r[0],
            r[2] / 1000.0,
            r[3] / 1000.0,
            r[4] / 1000.0,
        );
        if inflight_fetch() {
            let i: Vec<f64> = INFLIGHT_STATS
                .iter()
                .map(|i| i.swap(0, Ordering::Relaxed) as f64 / frames)
                .collect();
            tracing::debug!(
                "card copies' pieces fetched inside their flights per frame: {:.1} pieces \
                 ({:.2} MB) merged with no fetch of their own; {:.1} landings fetched after their flight (the wait above), {:.1} of \
                 them because a flight's pieces overflowed the slots",
                i[0],
                i[1] / (1 << 20) as f64,
                i[3],
                i[2],
            );
        }
    }
    {
        let [pages, runs, bytes] = crate::shadow::merged_stats().map(|n| n as f64 / frames);
        tracing::debug!(
            "title bytes put in under flights' shader writes per frame: {pages:.0} pages looked at, \
             {runs:.0} changed runs, {:.2} MB",
            bytes / (1 << 20) as f64
        );
    }
}

/// The ranges the shaders of `runs` may write, per host copy, as declared.
/// One list's lock at a time: a submission may name a list twice.
fn declared_writes(runs: &[&HostList]) -> Vec<Declared> {
    let mut back: Vec<Declared> = Vec::new();
    let mut add = |shadow: &std::sync::Arc<crate::shadow::Shadow>, address: usize, len: usize| {
        let range = (address, address + len);
        match back
            .iter_mut()
            .find(|(s, _)| std::sync::Arc::ptr_eq(s, shadow))
        {
            Some((_, ranges)) => {
                if !ranges.contains(&range) {
                    ranges.push(range);
                }
            }
            None => back.push((shadow.clone(), vec![range])),
        }
    };
    for list in runs {
        for step in &list.deferred().copies {
            if let Step::GpuWrite(shadow, address, len) = step {
                add(shadow, *address, *len);
            }
        }
        // What the list's card copies write ([`copy_late`]).
        for (shadow, address, len) in list
            .card_declared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
        {
            add(shadow, *address, *len);
        }
    }
    back
}

/// After `list` has run: the texels its read-backs copied into host
/// buffers of ours go to the title's memory (`HostList::defer_read_back`).
///
/// A submission that is waited for did this itself. One sent ahead
/// ([`late`]) did not, at any stage: the flights' lists were settled
/// without it, so the title read a buffer nobody wrote, as before read-backs
/// were made (the exposure metering's two small float targets, every frame).
fn read_backs(list: &HostList) {
    // Diagnostics: the constants the list read in the heap view, against
    // what they held at its submission.
    #[cfg(feature = "diagnostics")]
    list.deferred().heap_constants.compare();
    let texture_backs = std::mem::take(&mut list.deferred().texture_backs);
    if !texture_backs.is_empty() {
        crate::copyback::ran(texture_backs);
    }
    let readback_backs = std::mem::take(&mut list.deferred().readback_backs);
    if !readback_backs.is_empty() {
        crate::copyback::readbacks::land(readback_backs);
    }
    for (buffer, at, [row, rows, pitch]) in &list.deferred().backs {
        let mut data = std::ptr::null_mut();
        // SAFETY: a read-back buffer of ours, written by the list that has
        // run; the title's destination holds every row (checked when the
        // copy was recorded).
        unsafe {
            if buffer.Map(0, None, Some(&mut data)).is_ok() && !data.is_null() {
                let from = data.cast::<u8>().cast_const();
                for line in 0..*rows {
                    std::ptr::copy_nonoverlapping(
                        from.add(line * row.next_multiple_of(256)),
                        (*at as *mut u8).add(line * pitch),
                        *row,
                    );
                }
                buffer.Unmap(0, None);
            }
        }
    }
}

/// After the card ran what declared `back`: what shaders wrote there goes
/// into title memory, and the ranges are done with.
fn hand_back(back: &[Declared]) {
    let _zone = tempo_tracy::zone!("hand back what shaders wrote");
    // Every range first (the pieces that differ, found on several threads),
    // then the merges, in order. Each byte compared once: the world
    // declares dozens of views of its 174 MB heap that overlap almost
    // entirely, and comparing every one whole was gigabytes a frame
    // (0.3-0.5 s) for the few MB shaders wrote. Only ranges that overlap or
    // touch are joined: what lies between two was not given to shaders
    // (the snapshot does not hold it).
    let mut work: Vec<(std::sync::Arc<crate::shadow::Shadow>, usize, usize)> = Vec::new();
    for (shadow, declared) in back {
        if shadow.carded() {
            // Done before (`Host::card_back`).
            continue;
        }
        let mut sorted = declared.clone();
        sorted.sort_unstable();
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for (from, to) in sorted {
            match spans.last_mut() {
                Some(last) if from <= last.1 => last.1 = last.1.max(to),
                _ => spans.push((from, to)),
            }
        }
        work.extend(
            spans
                .into_iter()
                .map(|(from, to)| (shadow.clone(), from, to)),
        );
    }
    #[cfg(feature = "diagnostics")]
    let scanning = std::time::Instant::now();
    let found = crate::shadow::find_all(&work);
    #[cfg(feature = "diagnostics")]
    crate::copystat::add(
        crate::copystat::C::BackScanUs,
        scanning.elapsed().as_micros() as u64,
    );
    for ((shadow, from, to), found) in work.iter().zip(found) {
        let written = shadow.copy_back_with(*from, to - from, found);
        COPY_BACK[1].fetch_add(written as u64, Ordering::Relaxed);
        #[cfg(feature = "diagnostics")]
        crate::copystat::compared(*from, to - from, written);
    }
    for (shadow, declared) in back {
        shadow.copy_back_done(declared);
    }
}

impl Host {
    /// Whether the host runs mesh shaders at shader model 6.6 (translated
    /// mesh shaders need both); logged once.
    pub(crate) fn mesh_shaders(&self) -> bool {
        static MESH: OnceLock<bool> = OnceLock::new();
        *MESH.get_or_init(|| {
            let mesh = crate::check::mesh_shaders(&self.device);
            tracing::info!(supported = mesh, "host device: mesh shaders");
            mesh
        })
    }

    /// The host device as `ID3D12Device10` if it reports relaxed format
    /// casting (`D3D12_OPTIONS12.RelaxedFormatCastingSupported`): what makes
    /// a texture castable to formats outside its family
    /// (`crate::formatviews`); with the answer and whether the device has
    /// that interface. Asked once.
    pub(crate) fn format_casting(&self) -> (Option<&'static ID3D12Device10>, bool, bool) {
        static CASTING: OnceLock<(Option<ID3D12Device10>, bool, bool)> = OnceLock::new();
        let (device, relaxed, device10) = CASTING.get_or_init(|| {
            let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
            // SAFETY: writes `options` of the given size.
            let ok = unsafe {
                self.device
                    .CheckFeatureSupport(
                        D3D12_FEATURE_D3D12_OPTIONS12,
                        (&raw mut options).cast(),
                        size_of_val(&options) as u32,
                    )
                    .is_ok()
            };
            let relaxed = ok && options.RelaxedFormatCastingSupported.as_bool();
            let device = self.device.cast::<ID3D12Device10>().ok();
            let device10 = device.is_some();
            (device.filter(|_| relaxed), relaxed, device10)
        });
        (device.as_ref(), *relaxed, *device10)
    }

    /// The host device as `ID3D12Device10`, whose creation calls take a
    /// texture's first layout (`crate::resource` `host_texture`).
    pub(crate) fn device10(&self) -> Option<&'static ID3D12Device10> {
        static DEVICE: OnceLock<Option<ID3D12Device10>> = OnceLock::new();
        DEVICE.get_or_init(|| self.device.cast().ok()).as_ref()
    }

    /// Whether the host GPU supports the depth bounds test; logged once.
    pub(crate) fn depth_bounds(&self) -> bool {
        static BOUNDS: OnceLock<bool> = OnceLock::new();
        *BOUNDS.get_or_init(|| {
            let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS2::default();
            // SAFETY: writes `options` of the given size.
            let ok = unsafe {
                self.device
                    .CheckFeatureSupport(
                        D3D12_FEATURE_D3D12_OPTIONS2,
                        (&raw mut options).cast(),
                        size_of_val(&options) as u32,
                    )
                    .is_ok()
            };
            let supported = ok && options.DepthBoundsTestSupported.as_bool();
            tracing::info!(supported, "host device: depth bounds test");
            supported
        })
    }

    /// Whether the host has dynamic depth bias (`D3D12_OPTIONS16`: a
    /// pipeline made with `D3D12_PIPELINE_STATE_FLAG_DYNAMIC_DEPTH_BIAS`
    /// takes its bias from the list's `RSSetDepthBias`); logged once.
    pub(crate) fn dynamic_depth_bias(&self) -> bool {
        static HAS: OnceLock<bool> = OnceLock::new();
        *HAS.get_or_init(|| {
            let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
            // SAFETY: writes `options` of the given size.
            let ok = unsafe {
                self.device
                    .CheckFeatureSupport(
                        D3D12_FEATURE_D3D12_OPTIONS16,
                        (&raw mut options).cast(),
                        size_of_val(&options) as u32,
                    )
                    .is_ok()
            };
            let supported = ok && options.DynamicDepthBiasSupported.as_bool();
            tracing::info!(supported, "host device: dynamic depth bias");
            supported
        })
    }

    /// A new list, open for recording on one of this thread's allocators.
    #[track_caller]
    pub(crate) fn new_list(&self) -> windows::core::Result<HostList> {
        self.counted_list(true, false)
    }

    /// [`Host::new_list`] for the title's queue of `compute`: of the type
    /// of the host queue it runs on (`crate::queues::list_kind`).
    #[track_caller]
    pub(crate) fn new_list_for(&self, compute: bool) -> windows::core::Result<HostList> {
        self.counted_list(true, compute)
    }

    /// A new list, closed and on no allocator, as one given back is
    /// ([`HostList::release`]): [`HostList::reset`] opens it.
    #[track_caller]
    pub(crate) fn new_closed_list(&self, compute: bool) -> windows::core::Result<HostList> {
        self.counted_list(false, compute)
    }

    #[track_caller]
    fn counted_list(&self, open: bool, compute: bool) -> windows::core::Result<HostList> {
        crate::made::at("host list", 0);
        #[cfg(feature = "diagnostics")]
        let started = std::time::Instant::now();
        #[cfg(feature = "diagnostics")]
        let before = private_bytes();
        let list = self.make_list(open, crate::queues::list_kind(compute));
        LISTS[0].fetch_add(1, Ordering::Relaxed);
        // (May shrink while a list is made, on another thread's account:
        // added as it is, the sum is what counts.)
        #[cfg(feature = "diagnostics")]
        LISTS[2].fetch_add(private_bytes().wrapping_sub(before), Ordering::Relaxed);
        #[cfg(feature = "diagnostics")]
        {
            use crate::copystat::{C, add};
            add(C::HostLists, 1);
            add(C::HostListNs, started.elapsed().as_nanos() as u64);
        }
        list
    }

    /// An allocator and a closed list of their own, for the card copies'
    /// lists ([`CardWork`], [`RelayFetch`]): sent and waited for on threads
    /// of their own, they keep their allocators.
    #[track_caller]
    fn own_pair(&self) -> Option<Prelude> {
        self.own_pair_of(D3D12_COMMAND_LIST_TYPE_DIRECT)
    }

    /// [`Host::own_pair`], of type `kind`.
    #[track_caller]
    fn own_pair_of(&self, kind: D3D12_COMMAND_LIST_TYPE) -> Option<Prelude> {
        crate::made::at("allocator and list", 0);
        // SAFETY: plain object creation.
        let made: windows::core::Result<Prelude> = unsafe {
            (|| {
                let allocator: ID3D12CommandAllocator =
                    self.device.par_made(1).CreateCommandAllocator(kind)?;
                let list: ID3D12GraphicsCommandList = self
                    .device
                    .par_made(0)
                    .CreateCommandList(0, kind, &allocator, None)?;
                list.Close()?;
                Ok((allocator, list))
            })()
        };
        match made {
            Ok(pair) => Some(pair),
            Err(e) => {
                tracing::warn!(error = %e, "copies in the card's memory: no allocator and list");
                None
            }
        }
    }

    /// A closed list of `kind` (`crate::allocators`) on no allocator, for a
    /// list of ours opened on the allocators of the thread that records it
    /// (preludes, lists behind, the sends ahead of a submission).
    #[track_caller]
    fn closed_list(&self, kind: usize) -> Option<ID3D12GraphicsCommandList> {
        crate::made::at(
            if kind == crate::allocators::COPY {
                "copy list"
            } else {
                "list"
            },
            0,
        );
        match crate::allocators::closed_list(kind, &self.device) {
            Ok(list) => Some(list),
            Err(e) => {
                tracing::warn!(error = %e, "host lists: no list of our own");
                None
            }
        }
    }

    /// [`Host::closed_list`] for a host list's prelude or list behind,
    /// counted as a prelude ([`LISTS`]).
    #[track_caller]
    fn prelude_list(&self, compute: bool) -> Option<ID3D12GraphicsCommandList> {
        LISTS[1].fetch_add(1, Ordering::Relaxed);
        self.closed_list(crate::queues::list_kind(compute))
    }

    /// A host list of `kind` (`crate::allocators`), open on one of this
    /// thread's allocators or closed on none.
    fn make_list(&self, open: bool, kind: usize) -> windows::core::Result<HostList> {
        let _zone = tempo_tracy::zone!("host list made");
        let (lease, list) = if open {
            let (lease, list) = crate::allocators::create(kind, &self.device)?;
            (Some(lease), list)
        } else {
            (None, crate::allocators::closed_list(kind, &self.device)?)
        };
        {
            let prelude = OnceLock::new();
            #[cfg(feature = "diagnostics")]
            crate::passes::watch(&list);
            let list7 = list.cast::<ID3D12GraphicsCommandList7>()?;
            let list9 = list.cast::<ID3D12GraphicsCommandList9>().ok();
            // SAFETY: a host list is recorded by one thread, then read by the one that submits it, then emptied by
            // the one that lands it, each handed it by the one before under a lock (the title's list, the line).
            let (deferred, scratch, named, read_slots, entries, pipelines) = unsafe {
                (
                    Own::new(Deferred::default()),
                    Own::new(Scratch::default()),
                    Own::new(FastMap::default()),
                    Own::new(Vec::new()),
                    Own::new(Vec::new()),
                    Own::new(Vec::new()),
                )
            };
            Ok(HostList {
                list,
                list7,
                list9,
                compute: kind == crate::allocators::COMPUTE,
                deferred,
                scratch,
                named,
                read_slots,
                entries,
                away: Mutex::default(),
                twins: Mutex::default(),
                pass_state: std::sync::atomic::AtomicBool::new(false),
                uses_changed: std::sync::atomic::AtomicU64::new(0),
                texture_writes: std::sync::atomic::AtomicU64::new(0),
                prelude,
                behind: OnceLock::new(),
                leases: Mutex::new([lease, None, None]),
                pipelines,
                budget: OnceLock::new(),
                card_budget: OnceLock::new(),
                indirect_args: Mutex::default(),
                card_constants: Mutex::default(),
                card_reads: Mutex::default(),
                rt_read: std::sync::atomic::AtomicBool::new(false),
                rt_write: std::sync::atomic::AtomicBool::new(false),
                structures: std::sync::atomic::AtomicU8::new(0),
                repeat: std::sync::atomic::AtomicU8::new(0),
                hudless: std::sync::atomic::AtomicU64::new(0),
                hudless_scene: std::sync::atomic::AtomicU64::new(0),
                card_fills: Mutex::default(),
                card_declared: Mutex::default(),
                card_closed: Mutex::default(),
                id: std::sync::atomic::AtomicU64::new(fresh_id()),
                refresh_epoch: std::sync::atomic::AtomicU64::new(0),
                _alive: Counted::new(),
                queries: crate::query::OnList::default(),
                zones: crate::cardzones::OnList::default(),
                notes: Mutex::default(),
                #[cfg(feature = "diagnostics")]
                stamps: OnceLock::new(),
                #[cfg(feature = "diagnostics")]
                barrier_marks: Mutex::default(),
            })
        }
    }

    /// The card's clock ([`CARD_CLOCK_US`]), made at the first send.
    fn card_clock(&self) -> Option<&'static CardClock> {
        static CLOCK: OnceLock<Option<CardClock>> = OnceLock::new();
        static WATCH: std::sync::Once = std::sync::Once::new();
        let clock = CLOCK
            .get_or_init(|| {
                // SAFETY: plain fences on our device.
                let fence = || {
                    unsafe {
                        self.device
                            .par_made(8)
                            .CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE)
                    }
                    .ok()
                };
                let now = std::time::Instant::now();
                Some(CardClock {
                    fences: [fence()?, fence()?],
                    host: self.fences.clone(),
                    state: Mutex::new(ClockState {
                        sent: [0; 2],
                        idle: [Some(now); 2],
                        none: None,
                        waits: Default::default(),
                        held: [None; 2],
                        both: None,
                    }),
                    sent: [std::sync::Condvar::new(), std::sync::Condvar::new()],
                    waits: [std::sync::Condvar::new(), std::sync::Condvar::new()],
                })
            })
            .as_ref()?;
        WATCH.call_once(|| {
            for queue in [crate::queues::GRAPHICS, crate::queues::COMPUTE] {
                let name = format!("tempo-card-clock-{}", crate::queues::name(queue));
                if let Err(e) = std::thread::Builder::new()
                    .name(name)
                    .spawn(move || card_clock_watch(clock, queue))
                {
                    tracing::warn!(error = %e, "card's clock: no thread; its idle times stay 0");
                }
                let name = format!("tempo-card-clock-{}-held", crate::queues::name(queue));
                if let Err(e) = std::thread::Builder::new()
                    .name(name)
                    .spawn(move || card_clock_held(clock, queue))
                {
                    tracing::warn!(error = %e, "card's clock: no thread; its held times stay 0");
                }
            }
        });
        Some(clock)
    }

    /// This thread's own view heaps ([`TargetViews`]): the start of each,
    /// render target and depth.
    fn target_views(&self) -> (D3D12_CPU_DESCRIPTOR_HANDLE, D3D12_CPU_DESCRIPTOR_HANDLE) {
        TARGET_VIEWS.with(|views| {
            let views = views.get_or_init(|| {
                let heap = |kind, count| {
                    // SAFETY: a plain creation on our device.
                    unsafe {
                        self.device
                            .par_made(6)
                            .CreateDescriptorHeap::<ID3D12DescriptorHeap>(
                                &D3D12_DESCRIPTOR_HEAP_DESC {
                                    Type: kind,
                                    NumDescriptors: count,
                                    ..Default::default()
                                },
                            )
                    }
                    .unwrap_or_else(|e| {
                        fail(format_args!("no heap for a thread's target views ({e})"))
                    })
                };
                TargetViews {
                    rtvs: heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, TARGET_SLOTS),
                    dsvs: heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 1),
                }
            });
            // SAFETY: plain queries of live heaps.
            unsafe {
                (
                    views.rtvs.GetCPUDescriptorHandleForHeapStart(),
                    views.dsvs.GetCPUDescriptorHandleForHeapStart(),
                )
            }
        })
    }

    /// A host render target view of `resource` in this thread's render
    /// target slot `slot` (below [`TARGET_SLOTS`]), valid until it is
    /// recorded or this thread makes another view at that slot
    /// ([`TargetViews`]).
    pub(crate) fn rtv(
        &self,
        slot: u32,
        resource: Option<&ID3D12Resource>,
        desc: Option<&D3D12_RENDER_TARGET_VIEW_DESC>,
    ) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        debug_assert!(slot < TARGET_SLOTS, "render target slot {slot}");
        // (A list binds no more targets than there are slots.)
        let slot = slot % TARGET_SLOTS;
        // A view of a mip or slice the host texture does not have is a
        // typed null view instead (`descriptor::host::in_texture`: a render
        // target view's description is laid out as an unordered access
        // view's): the host would draw into memory that is not the
        // texture's.
        let resource = match (resource, desc) {
            (Some(texture), Some(d))
                if !crate::descriptor::host::in_texture(
                    texture,
                    &crate::descriptor::host::view_words(d),
                    2,
                    true,
                ) =>
            {
                None
            }
            _ => resource,
        };
        // SAFETY: a slot of this thread's heap and a live resource, or none
        // with a description (a typed null view).
        unsafe {
            let mut handle = self.target_views().0;
            handle.ptr += (slot * self.rtv_size) as usize;
            self.device
                .CreateRenderTargetView(resource, desc.map(|d| d as *const _), handle);
            handle
        }
    }

    /// A host depth view of `resource` in this thread's depth slot, valid
    /// until it is recorded or this thread makes another depth view
    /// ([`TargetViews`]).
    pub(crate) fn dsv(
        &self,
        resource: &ID3D12Resource,
        desc: Option<&D3D12_DEPTH_STENCIL_VIEW_DESC>,
    ) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        // SAFETY: this thread's depth slot and a live resource.
        unsafe {
            let handle = self.target_views().1;
            self.device
                .CreateDepthStencilView(resource, desc.map(|d| d as *const _), handle);
            handle
        }
    }
}

impl HostList {
    /// The timestamp heap and its read-back buffer (diagnostics, timing on).
    #[cfg(feature = "diagnostics")]
    fn stamps(&self) -> Option<&(ID3D12QueryHeap, ID3D12Resource)> {
        if !timing() {
            return None;
        }
        self.stamps
            .get_or_init(|| {
                let device = &host()?.device;
                let mut heap: Option<ID3D12QueryHeap> = None;
                let mut back: Option<ID3D12Resource> = None;
                let readback = D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_READBACK,
                    ..Default::default()
                };
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: u64::from(STAMPS) * 8,
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    ..Default::default()
                };
                // SAFETY: plain object creation.
                unsafe {
                    device
                        .par_made(9)
                        .CreateQueryHeap(
                            &D3D12_QUERY_HEAP_DESC {
                                Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
                                Count: STAMPS,
                                NodeMask: 0,
                            },
                            &mut heap,
                        )
                        .ok()?;
                    device
                        .par_made(2)
                        .CreateCommittedResource(
                            &readback,
                            D3D12_HEAP_FLAG_NONE,
                            &desc,
                            D3D12_RESOURCE_STATE_COPY_DEST,
                            None,
                            &mut back,
                        )
                        .ok()?;
                }
                crate::hostmem::committed(Pool::Diagnostics, &readback, back.as_ref()?);
                Some((heap?, back?))
            })
            .as_ref()
    }

    /// The noted commands that took longest on the GPU, longest first, as
    /// (milliseconds, text) (diagnostics, timing on, after the list ran).
    #[cfg(feature = "diagnostics")]
    fn slowest(&self, frequency: u64, n: usize) -> Vec<(f64, String)> {
        let notes = self.notes.lock().unwrap_or_else(|e| e.into_inner());
        let (Some((_, back)), count) = (self.stamps(), notes.len().min(STAMPS as usize - 1)) else {
            return Vec::new();
        };
        let mut data = std::ptr::null_mut();
        let range = D3D12_RANGE {
            Begin: 0,
            End: (count + 1) * 8,
        };
        // SAFETY: a read-back buffer the finished list resolved into.
        let stamps: Vec<u64> = unsafe {
            if back.Map(0, Some(&range), Some(&mut data)).is_err() {
                return Vec::new();
            }
            let s = std::slice::from_raw_parts(data.cast::<u64>(), count + 1).to_vec();
            back.Unmap(0, None);
            s
        };
        let mut times: Vec<(f64, String)> = (0..count)
            .map(|i| {
                let ticks = stamps[i + 1].saturating_sub(stamps[i]);
                // The head, and the placements the note ends with (`{mem
                // ...}`, which the sums by placement read): a dispatch's
                // note runs to thousands of characters, and cut at 300
                // those sums saw only the shortest notes.
                let full = &notes[i].0;
                let mut text: String = full.chars().take(300).collect();
                if text.len() < full.len()
                    && let Some(at) = full.rfind(" {mem ")
                {
                    text.push_str(&full[at..]);
                }
                (ticks as f64 * 1e3 / frequency.max(1) as f64, text)
            })
            .collect();
        times.sort_by(|a, b| b.0.total_cmp(&a.0));
        times.truncate(n);
        times
    }

    pub(crate) fn close(&self) {
        crate::query::close(self);
        self.card_budget_out();
        // The fills held for the close (`crate::fillclose`), on the thread
        // that closes the list.
        self.deferred().at_close.run(true);
        // After everything else the list records.
        self.own_back();
        crate::cardzones::close(self);
        #[cfg(feature = "diagnostics")]
        if let Some((heap, back)) = self.stamps() {
            let count =
                (self.notes.lock().unwrap_or_else(|e| e.into_inner()).len() as u32).min(STAMPS - 1);
            // SAFETY: an open list, our heap and read-back buffer.
            unsafe {
                self.list.EndQuery(heap, D3D12_QUERY_TYPE_TIMESTAMP, count);
                self.list
                    .ResolveQueryData(heap, D3D12_QUERY_TYPE_TIMESTAMP, 0, count + 1, back, 0);
            }
        }
        // SAFETY: our list.
        if let Err(e) = unsafe { self.list.Close() } {
            fail(format_args!(
                "a host command list did not close ({e}): a command recorded into it was invalid"
            ));
        }
        self.closed_side(LEASE_LIST);
    }

    /// Opens the list for recording on one of this thread's allocators,
    /// with nothing of its last recording kept. Only after the list's last
    /// submission finished (a host list is submitted again only after
    /// that), and with the list closed.
    pub(crate) fn reset(&self) {
        #[cfg(feature = "diagnostics")]
        let started = std::time::Instant::now();
        self.clear();
        self.open();
        #[cfg(feature = "diagnostics")]
        crate::copystat::add(
            crate::copystat::C::ResetNs,
            started.elapsed().as_nanos() as u64,
        );
    }

    /// [`HostList::reset`] for a list given back ([`HostList::release`]) or
    /// with nothing recorded since: it is opened, and holds nothing of what
    /// it held before.
    pub(crate) fn open(&self) {
        if let Err(e) = self.open_side(LEASE_LIST, &self.list) {
            fail(format_args!("a host command list did not reset ({e})"));
        }
    }

    /// Once the list's last submission finished, with the list closed: what
    /// it kept for its commands goes, as at [`HostList::reset`], and its
    /// recording, its prelude's and its list behind's give their
    /// allocators back. It stays closed and holds nothing to run
    /// ([`HostList::released`]) until it is opened again.
    pub(crate) fn release(&self) {
        self.clear();
        *self.leases.lock().unwrap_or_else(|e| e.into_inner()) = [None, None, None];
    }

    /// This list, closed with no command recorded in it (what it holds is
    /// work for submission time: `crate::heapahead`'s pass), for a
    /// submission to the host queue of the title's compute queues: where
    /// that takes compute lists, the same work on one.
    pub(crate) fn for_compute_queue(mut self) -> HostList {
        if self.compute || !crate::queues::compute_lists() {
            return self;
        }
        let Some(mut shell) = crate::list::spare_list(2) else {
            fail(format_args!("no compute list for the heap's pass"));
        };
        shell.reset();
        shell.close();
        use std::mem::swap;
        swap(&mut self.list, &mut shell.list);
        swap(&mut self.list7, &mut shell.list7);
        swap(&mut self.list9, &mut shell.list9);
        swap(&mut self.compute, &mut shell.compute);
        swap(&mut self.prelude, &mut shell.prelude);
        swap(&mut self.behind, &mut shell.behind);
        swap(&mut self.leases, &mut shell.leases);
        swap(&mut self.zones, &mut shell.zones);
        self
    }

    /// Whether the list was given back ([`HostList::release`]) and not
    /// opened since: it holds nothing, and its allocator may have been
    /// reset, so it is not to be run.
    pub(crate) fn released(&self) -> bool {
        self.leases.lock().unwrap_or_else(|e| e.into_inner())[LEASE_LIST].is_none()
    }

    /// Opens `list` (this list, its prelude or its list behind: `side`, a
    /// place in [`HostList::leases`]) on one of this thread's allocators;
    /// the side's last recording gives its allocator back first. Only once
    /// the side's last submission has finished.
    fn open_side(
        &self,
        side: usize,
        list: &ID3D12GraphicsCommandList,
    ) -> windows::core::Result<()> {
        let mut leases = self.leases.lock().unwrap_or_else(|e| e.into_inner());
        leases[side] = None;
        let kind = crate::queues::list_kind(self.compute);
        let lease = crate::submitzones::host(|| crate::allocators::open(kind, list))?;
        leases[side] = Some(lease);
        Ok(())
    }

    /// The side `side` was closed ([`HostList::open_side`]).
    fn closed_side(&self, side: usize) {
        if let Some(lease) = &self.leases.lock().unwrap_or_else(|e| e.into_inner())[side] {
            lease.closed();
        }
    }

    /// What the list kept for its last recording goes. Only after the
    /// list's last submission finished.
    fn clear(&self) {
        self._alive.used();
        self.id.store(fresh_id(), Ordering::Relaxed);
        {
            let mut deferred = self.deferred();
            deferred.clear();
        }
        #[cfg(feature = "diagnostics")]
        crate::texlevels::reset(std::ptr::from_ref(self) as usize);
        crate::query::reset(self);
        self.zones.reset();
        self.named.lock().clear();
        self.read_slots.lock().clear();
        self.entries.lock().clear();
        self.away.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.twins.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.pass_state.store(false, Ordering::Relaxed);
        self.pipelines.lock().clear();
        self.card_reads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.rt_read.store(false, Ordering::Relaxed);
        self.rt_write.store(false, Ordering::Relaxed);
        self.structures.store(0, Ordering::Relaxed);
        self.repeat.store(0, Ordering::Relaxed);
        if let Some(c) = self
            .card_constants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            // Every submission of the list has run: the buffer is free, and
            // in the common state again.
            (c.1, c.2) = (0, false);
        }
        self.notes.lock().unwrap_or_else(|e| e.into_inner()).clear();
        {
            let mut scratch = self.scratch.lock();
            (scratch.current, scratch.used) = (0, 0);
            // Every submission of the list has run: nothing reads its
            // scratch memory any more, and the next list to ask takes it.
            give_chunks(std::mem::take(&mut scratch.chunks));
        }
    }

    /// At submission: the list that runs just before this one with the
    /// fills done on the card ([`fill_late`]), if it has any. What it
    /// reads goes into `noted`.
    fn prelude(&self, noted: &mut PreludeNotes) -> Option<ID3D12CommandList> {
        let _zone = tempo_tracy::zone!("list prelude");
        let fills = std::mem::take(&mut *self.card_fills.lock().unwrap_or_else(|e| e.into_inner()));
        noted.read.extend(
            fills
                .iter()
                .map(|(_, _, shadow, _, _)| std::sync::Arc::as_ptr(shadow) as usize),
        );
        if fills.is_empty() {
            return None;
        }
        let Some(list) = self
            .prelude
            .get_or_init(|| host().and_then(|h| h.prelude_list(self.compute)))
            .as_ref()
        else {
            fail(format_args!("no host list for a prelude"));
        };
        // SAFETY: the prelude's last submission has finished (the list's
        // has: a host list is submitted again only after that); the
        // buffers are live.
        let recorded = unsafe {
            self.open_side(LEASE_PRELUDE, list).and_then(|()| {
                crate::cardzones::layer(list, false, "layer: preludes");
                // Behind what the flights' shaders wrote to the copies,
                // into the scratch (a GPU upload heap's buffer, in the
                // common state, taken to the copy state by the copy),
                // which the list's draws then read.
                FILL_LATE[5].fetch_add(1, Ordering::Relaxed);
                list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                    Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
                    ..Default::default()
                }]);
                let mut chunks: Vec<&ID3D12Resource> = Vec::new();
                for (chunk, at, shadow, from, len) in &fills {
                    list.CopyBufferRegion(chunk, *at, &shadow.buffer, *from, *len);
                    if !chunks.iter().any(|c| c.as_raw() == chunk.as_raw()) {
                        chunks.push(chunk);
                    }
                }
                let read: Vec<D3D12_RESOURCE_BARRIER> = chunks
                    .iter()
                    .map(|c| transition(c, D3D12_RESOURCE_STATE_COPY_DEST, self.read_state()))
                    .collect();
                list.ResourceBarrier(&read);
                crate::cardzones::layer_close(list);
                list.Close()
            })
        };
        if let Err(e) = recorded {
            fail(format_args!("a host prelude did not record ({e})"));
        }
        self.closed_side(LEASE_PRELUDE);
        // The copies are held by the list's steps until it is reset.
        drop(fills);
        list.cast().ok()
    }

    /// Notes what the command about to be recorded does, as a marker
    /// command whose text the list keeps (diagnostics, with device-removed
    /// data on): the report pairs the breadcrumbs' marker commands with the
    /// texts in order and names the commands a fault stopped among.
    #[cfg(feature = "diagnostics")]
    pub(crate) fn note_op(&self, what: impl FnOnce() -> String) {
        self.note(what, None);
    }

    /// As [`HostList::note_op`], for a copy that reads the host GPU range
    /// `(address, bytes)`: the report places the faulting address in it.
    #[cfg(feature = "diagnostics")]
    pub(crate) fn note_read(&self, what: impl FnOnce() -> String, range: (u64, u64)) {
        self.note(what, Some(range));
    }

    #[cfg(feature = "diagnostics")]
    fn note(&self, what: impl FnOnce() -> String, range: Option<(u64, u64)>) {
        if !dred_on() {
            if crate::pix::capturing() {
                // (a captured frame's events are read by these markers)
                let what = what();
                crate::capture::op(std::ptr::from_ref(self) as usize, || what.clone());
                self.marker(what, range);
            } else {
                crate::capture::op(std::ptr::from_ref(self) as usize, what);
            }
            return;
        }
        {
            let started = std::time::Instant::now();
            let at = self.notes.lock().unwrap_or_else(|e| e.into_inner()).len() as u32;
            if let Some((heap, _)) = self.stamps()
                && at < STAMPS - 1
            {
                // SAFETY: an open list and our query heap.
                unsafe { self.list.EndQuery(heap, D3D12_QUERY_TYPE_TIMESTAMP, at) };
            }
            let what = what();
            crate::capture::op(std::ptr::from_ref(self) as usize, || what.clone());
            self.marker(what, range);
            crate::copystat::add(
                crate::copystat::C::NoteNs,
                started.elapsed().as_nanos() as u64,
            );
        }
    }

    /// In a build without diagnostics, with device-removed data on: notes
    /// the program the title's draw or dispatch about to be recorded runs
    /// (`what`: its kind and the pipeline's name), as [`HostList::note_op`]
    /// notes the whole command in a diagnostics build. Called where that
    /// is, so the report reads the two alike; with nothing else noted, a
    /// command of the layer's own has no marker before it.
    #[cfg(not(feature = "diagnostics"))]
    pub(crate) fn note_program(&self, what: impl FnOnce() -> String) {
        // (with PIX's capture library in the process too: a captured
        // frame's events are read by these markers, `crate::pix`)
        if dred_on() || crate::pix::capturing() {
            self.marker(what(), None);
        }
    }

    /// A marker command with `what` as its text, and the text kept in the
    /// order recorded: the runtime's history of a list has the marker
    /// commands and not their texts, so the k-th marker is the k-th note.
    fn marker(&self, what: String, range: Option<(u64, u64)>) {
        let text: Vec<u16> = what.encode_utf16().chain([0]).collect();
        const UNICODE: u32 = 0;
        // SAFETY: an open list; the marker is copied when recorded.
        unsafe {
            self.list
                .SetMarker(UNICODE, Some(text.as_ptr().cast()), 2 * text.len() as u32)
        };
        self.notes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((what, range));
    }

    /// A submission takes this host list for a title list holding `repeat`.
    pub(crate) fn mark(&self, repeat: Repeat) {
        let bits =
            u8::from(repeat.syncs) | (u8::from(repeat.again) << 1) | (u8::from(repeat.worked) << 2);
        self.repeat.store(bits, Ordering::Relaxed);
    }

    /// What [`HostList::mark`] was told.
    fn repeat(&self) -> Repeat {
        let bits = self.repeat.load(Ordering::Relaxed);
        Repeat {
            syncs: bits & 1 != 0,
            again: bits & 2 != 0,
            worked: bits & 4 != 0,
        }
    }

    /// A HUD-less copy of the colour without the interface was recorded into the list
    /// (`crate::hudless`): its id, taken at the submission.
    pub(crate) fn mark_hudless(&self, id: u64) {
        self.hudless.store(id, Ordering::Relaxed);
    }

    /// The HUD-less copy the list recorded, if any.
    pub(crate) fn hudless(&self) -> u64 {
        self.hudless.load(Ordering::Relaxed)
    }

    /// As [`HostList::hudless`], taken.
    pub(crate) fn take_hudless(&self) -> u64 {
        self.hudless.swap(0, Ordering::Relaxed)
    }

    /// The same three of the scene an HDR10 output's interface is composed over.
    pub(crate) fn mark_hudless_scene(&self, id: u64) {
        self.hudless_scene.store(id, Ordering::Relaxed);
    }

    pub(crate) fn hudless_scene(&self) -> u64 {
        self.hudless_scene.load(Ordering::Relaxed)
    }

    pub(crate) fn take_hudless_scene(&self) -> u64 {
        self.hudless_scene.swap(0, Ordering::Relaxed)
    }

    /// The host layout `copy` is in at this point of the list's recording:
    /// the layouts the lists submitted so far left it in
    /// ([`crate::resource::HostTexture::layouts`]) with this list's own
    /// barrier entries of it applied in order. Only a texture of one
    /// subresource (a presented frame's): `None` for any other.
    pub(crate) fn layout_now(
        &self,
        copy: &std::sync::Arc<crate::resource::HostTexture>,
    ) -> Option<u32> {
        if copy.shape() != [1, 1, 1] {
            return None;
        }
        let mut layout = copy.layouts().first()?.1;
        for (held, _sub, stated) in self.entries.lock().iter() {
            if std::sync::Arc::ptr_eq(held, copy) {
                layout = *stated;
            }
        }
        Some(layout)
    }

    /// The layout `copy` is in at this point, where a program the list is
    /// about to run reads it: [`HostList::layout_now`]'s if a read is made
    /// from that one, else (a list submitted ahead of this one, not yet, takes
    /// it there) the one the title's reads are made from.
    pub(crate) fn layout_read(&self, copy: &std::sync::Arc<crate::resource::HostTexture>) -> u32 {
        let now = self.layout_now(copy);
        crate::barriers::read_from(now.unwrap_or(crate::barriers::LAYOUT_UNDEFINED))
    }

    /// Whether nothing recorded since the list was opened does any work:
    /// no draw or dispatch (the first keeps its pipeline), no copy, clear,
    /// upload or resolve (they defer a step or name a texture), no barrier
    /// of a texture, no bottom-of-pipe write. State set on the list does not count.
    pub(crate) fn untouched(&self) -> bool {
        {
            let deferred = self.deferred();
            if !(deferred.copies.is_empty()
                && deferred.uploads.is_empty()
                && deferred.kept.is_empty()
                && deferred.copies_held.is_empty()
                && deferred.groups_held.is_empty()
                && deferred.held.is_empty()
                && deferred.textures.is_empty()
                && deferred.writes.is_empty()
                && deferred.backs.is_empty()
                && deferred.at_close.is_empty())
            {
                return false;
            }
        }
        self.named.lock().is_empty()
    }

    /// Notes a pipeline the list binds (its caller asks once per list for most:
    /// one named again is put in again).
    pub(crate) fn used_pipeline(&self, name: &std::sync::Arc<str>) {
        self.pipelines.lock().push(name.clone());
    }

    /// The pipelines the list bound, by name.
    pub(crate) fn pipelines_used(&self) -> std::collections::BTreeSet<std::sync::Arc<str>> {
        self.pipelines.lock().iter().cloned().collect()
    }
}

/// A submission's refreshes of host copies run on several threads, a copy
/// to a thread, when a flush holds four or more.
///
/// A submission brings some sixty copies up to date: for each, the pages
/// the title wrote are asked for and read through the kernel into the
/// copy. One after the other on the submitting thread that was the frame
/// line's "copies", 45-50 ms a frame, and the copies have nothing to do
/// with one another: each refresh writes its own copy and its own notes,
/// and reads title memory. So the copies of a flush are spread over the
/// threads kept for the snapshots (`crate::shadow::wide`). The write-watch
/// journal and the guards are behind their own locks, as they are for the
/// title's threads.
const WIDE_FROM: usize = 4;

/// Since the last frame-rate line: flushes spread
/// over threads, their wall time (us), their jobs (a copy each), the jobs'
/// summed time, the longest job of each flush summed, and the time the
/// submitting thread spent in jobs itself.
static WIDE_REFRESH: [std::sync::atomic::AtomicU64; 6] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 6];

/// A submission's refreshes not done yet, merged per buffer copy into the
/// range that covers them: done before a step that writes title memory or
/// gives a range to shaders, and before the lists run.
///
/// Also the textures brought up to date in the submission so far: most
/// lists of a world submission sample the same textures, and a texture in
/// physical-page memory is hashed whole each time it is checked. Checked
/// once, it is checked again only after a step that writes title memory.
#[derive(Default)]
struct Batch {
    refreshes: Vec<Gathered>,
    /// Where each copy (by address) is in `refreshes`: the list that makes
    /// the heap's buffers ready adds some 4,100 copies, and searching them
    /// for every refresh of a submission was tens of millions of
    /// comparisons a frame.
    index: std::collections::HashMap<usize, usize>,
}

/// What a batch has gathered for one copy.
struct Gathered {
    shadow: std::sync::Arc<crate::shadow::Shadow>,
    /// The span that covers its plain refreshes (`Step::Refresh`; `from >
    /// to`: none).
    from: usize,
    to: usize,
    /// The ranges to bring up to date exactly (`Step::Exact`).
    exact: Vec<(usize, usize)>,
    /// With `TEMPO_ASK_WHY=1`: the plain refreshes (address, bytes, who
    /// asked) and the exact ones (`crate::askwhy`), in order.
    #[cfg(feature = "diagnostics")]
    members: Vec<(usize, usize, Ask)>,
    #[cfg(feature = "diagnostics")]
    exact_members: Vec<(usize, usize, Ask)>,
}

impl Batch {
    /// The copy's entry, made if it has none.
    fn entry(&mut self, shadow: &std::sync::Arc<crate::shadow::Shadow>) -> &mut Gathered {
        let key = std::sync::Arc::as_ptr(shadow) as usize;
        let at = match self.index.get(&key) {
            Some(&at) => at,
            None => {
                self.index.insert(key, self.refreshes.len());
                self.refreshes.push(Gathered {
                    shadow: shadow.clone(),
                    from: usize::MAX,
                    to: 0,
                    exact: Vec::new(),
                    #[cfg(feature = "diagnostics")]
                    members: Vec::new(),
                    #[cfg(feature = "diagnostics")]
                    exact_members: Vec::new(),
                });
                self.refreshes.len() - 1
            }
        };
        &mut self.refreshes[at]
    }

    fn add(
        &mut self,
        shadow: &std::sync::Arc<crate::shadow::Shadow>,
        address: usize,
        len: usize,
        ask: Ask,
    ) {
        let end = address + len;
        let r = self.entry(shadow);
        (r.from, r.to) = (r.from.min(address), r.to.max(end));
        #[cfg(feature = "diagnostics")]
        if crate::askwhy::on() {
            r.members.push((address, len, ask));
        }
        #[cfg(not(feature = "diagnostics"))]
        let _ = ask;
    }

    /// A range of `shadow`'s copy to bring up to date exactly
    /// (`Step::Exact`).
    fn add_exact(
        &mut self,
        shadow: &std::sync::Arc<crate::shadow::Shadow>,
        address: usize,
        len: usize,
        ask: Ask,
    ) {
        let r = self.entry(shadow);
        r.exact.push((address, address + len));
        #[cfg(feature = "diagnostics")]
        if crate::askwhy::on() {
            r.exact_members.push((address, len, ask));
        }
        #[cfg(not(feature = "diagnostics"))]
        let _ = ask;
    }

    /// Whether a refresh of `shadow`'s copy is gathered.
    fn has(&self, shadow: &std::sync::Arc<crate::shadow::Shadow>) -> bool {
        self.index
            .contains_key(&(std::sync::Arc::as_ptr(shadow) as usize))
    }

    /// Before shaders are given a range of `shadow`'s copy: its pending
    /// refresh is done, the others stay pending.
    fn flush_one(&mut self, shadow: &std::sync::Arc<crate::shadow::Shadow>) {
        let Some(at) = self
            .index
            .remove(&(std::sync::Arc::as_ptr(shadow) as usize))
        else {
            return;
        };
        let gathered = self.refreshes.swap_remove(at);
        // The last entry took its place.
        if let Some(moved) = self.refreshes.get(at) {
            self.index
                .insert(std::sync::Arc::as_ptr(&moved.shadow) as usize, at);
        }
        Self::update(gathered);
    }

    /// Brings what was gathered for a copy up to date, timed.
    fn update(gathered: Gathered) {
        let Gathered {
            shadow, from, to, ..
        } = &gathered;
        // (Plain refreshes there were: `from` is their lowest address.)
        if from <= to {
            // Why it asks (`crate::askwhy`).
            #[cfg(feature = "diagnostics")]
            let why = !gathered.members.is_empty();
            #[cfg(feature = "diagnostics")]
            if why {
                crate::askwhy::begin();
            }
            let started = std::time::Instant::now();
            let copied = shadow.update(*from, to - from);
            let us = started.elapsed().as_micros() as u64;
            #[cfg(feature = "diagnostics")]
            if why {
                crate::askwhy::end(
                    shadow,
                    *from,
                    *to,
                    &gathered.members,
                    crate::askwhy::Unit::Update,
                );
            }
            #[cfg(feature = "diagnostics")]
            crate::copystat::range(*from, to - from, us, 0);
            PREPARING[0].fetch_add(us, Ordering::Relaxed);
            PREPARING[1].fetch_add(copied as u64, Ordering::Relaxed);
        }
        if !gathered.exact.is_empty() {
            let started = std::time::Instant::now();
            let (ranges, copied, busy) = shadow.take_exact(&gathered.exact);
            let us = started.elapsed().as_micros() as u64;
            #[cfg(feature = "diagnostics")]
            crate::rootsize::taken_exact(ranges, copied as u64, busy as u64, us);
            #[cfg(not(feature = "diagnostics"))]
            let _ = (ranges, busy);
            #[cfg(feature = "diagnostics")]
            if !gathered.exact_members.is_empty() {
                let low = gathered.exact.iter().map(|r| r.0).min().unwrap_or(0);
                let high = gathered.exact.iter().map(|r| r.1).max().unwrap_or(0);
                crate::askwhy::end(
                    shadow,
                    low,
                    high,
                    &gathered.exact_members,
                    crate::askwhy::Unit::Exact,
                );
            }
            PREPARING[0].fetch_add(us, Ordering::Relaxed);
            PREPARING[1].fetch_add(copied as u64, Ordering::Relaxed);
        }
    }

    /// Before a step that writes title memory: pending refreshes are done
    /// first.
    fn title_written(&mut self) {
        self.flush();
    }

    fn flush(&mut self) {
        let _zone = tempo_tracy::zone!("flush: refreshes");
        self.index.clear();
        let _phase = crate::vmcalls::enter(if self.refreshes.len() >= WIDE_FROM {
            crate::vmcalls::Phase::RefreshWide
        } else {
            crate::vmcalls::Phase::RefreshSmall
        });
        // One write-watch asking for the copies that lie close together,
        // not one per copy.
        let ahead = self.refreshes.len() > 1;
        if ahead {
            let started = std::time::Instant::now();
            let ranges: Vec<(usize, usize)> = self
                .refreshes
                .iter()
                .filter(|r| r.from <= r.to && !r.shadow.unwatched())
                .map(|r| (r.from, r.to))
                .collect();
            crate::watch::ask_ahead(&ranges);
            PREPARING[0].fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
        }
        if self.refreshes.len() >= WIDE_FROM {
            // Each copy on its own, several at a time: a copy's refresh
            // writes that copy and reads title memory, nothing of another's.
            // The time counted is the time it took, not the threads' sum.
            let started = std::time::Instant::now();
            let before = PREPARING[0].load(Ordering::Relaxed);
            // Diagnostics ([`WIDE_REFRESH`]): each job's time, the longest,
            // and the submitting thread's own share.
            let me = std::thread::current().id();
            let times = std::sync::Arc::new([const { std::sync::atomic::AtomicU64::new(0) }; 3]);
            let n = self.refreshes.len() as u64;
            let jobs: Vec<Box<dyn FnOnce() + Send>> = self
                .refreshes
                .drain(..)
                .map(|gathered| {
                    let times = times.clone();
                    Box::new(move || {
                        let at = std::time::Instant::now();
                        Self::update(gathered);
                        let us = at.elapsed().as_micros() as u64;
                        times[0].fetch_add(us, Ordering::Relaxed);
                        times[1].fetch_max(us, Ordering::Relaxed);
                        if std::thread::current().id() == me {
                            times[2].fetch_add(us, Ordering::Relaxed);
                        }
                    }) as Box<dyn FnOnce() + Send>
                })
                .collect();
            crate::shadow::wide_run(jobs);
            let wall = started.elapsed().as_micros() as u64;
            for (i, v) in [
                1,
                wall,
                n,
                times[0].load(Ordering::Relaxed),
                times[1].load(Ordering::Relaxed),
                times[2].load(Ordering::Relaxed),
            ]
            .into_iter()
            .enumerate()
            {
                WIDE_REFRESH[i].fetch_add(v, Ordering::Relaxed);
            }
            let summed = PREPARING[0].load(Ordering::Relaxed).saturating_sub(before);
            PREPARING[0].fetch_sub(
                summed.saturating_sub(started.elapsed().as_micros() as u64),
                Ordering::Relaxed,
            );
        } else {
            for gathered in self.refreshes.drain(..) {
                Self::update(gathered);
            }
        }
        if ahead {
            crate::watch::ask_ahead_done();
        }
    }
}

/// Copies title memory at submission. The ranges were checked against their
/// resources when recorded, but the title may since have unmapped pages of
/// them (tiled memory, page mappings), which read as zeros here; a title
/// destination (`title_dst`) that is not all mapped is left alone.
///
/// The source is read through the kernel (`ReadProcessMemory`), which
/// reports an unmapped page instead of faulting. Asking `VirtualQuery` first
/// cost about 2 ms per copy in the title's big pools (it walks the page
/// tables to the region's end), which made copies run at 100-200 MB/s.
#[track_caller]
pub(crate) fn copy_mapped(dst: *mut u8, src: *const u8, len: usize, title_dst: bool) {
    let _zone = tempo_tracy::zone_fine!("copy of title memory");
    // A title copy to or from a piece's address (`crate::pieces`) is made
    // on the card (`crate::list` `copy_owned`); here it is refused.
    if title_dst
        && (crate::pieces::holds(dst as u64, len as u64)
            || crate::pieces::holds(src as u64, len as u64))
    {
        crate::pieces::refused(crate::pieces::Refused::TitleCopy, dst as u64, len as u64);
        return;
    }
    // Into a live piece's system copy: the piece does not see it (counted).
    #[cfg(feature = "diagnostics")]
    if title_dst {
        crate::pieces::ours(dst as usize, len, crate::pieces::Ours::TitleCopy);
    }
    // A source in a buffer the GPU owns (`crate::wcheap`): its bytes there
    // are not the GPU's; counted by reader.
    if crate::regions::touches_taken(src as usize, len) {
        crate::regions::stale_read(src as usize, len, std::panic::Location::caller());
    }
    if len == 0 {
        return;
    }
    #[cfg(feature = "diagnostics")]
    crate::regions::read_any(src as usize, len);
    #[cfg(feature = "diagnostics")]
    if title_dst {
        crate::regions::into(dst as usize, len);
    }
    // A title destination that is not all mapped is left alone. Asking
    // Windows first (`VirtualQuery`) walks the page tables to the end of
    // the destination's region: in the title's big blocks that is
    // milliseconds a copy, and it was a seventh of the submitting thread's
    // time in gameplay (one run: 71 of 500 looks). The kernel's copy below
    // says the same when it fails, so the question is only asked then.
    // The kernel writes the destination: it must not be guarded. Its
    // consumers are told when this is dropped, at the function's end,
    // whichever way below the bytes went in.
    let _written = title_dst.then(|| {
        // A title copy carried out in title memory: buffer objects of
        // `crate::bufobj`'s class there leave it.
        crate::bufobj::layer_writes(dst as usize, len);
        crate::watch::writing(dst as usize, len)
    });
    #[cfg(feature = "diagnostics")]
    let moved = std::time::Instant::now();
    // Into title memory: through the kernel (its protection is the
    // title's, or ours just given back; `crate::safecopy` reads in place
    // only into memory of ours).
    let whole = read_to(src, dst, len, !title_dst);
    #[cfg(feature = "diagnostics")]
    crate::copystat::add(
        crate::copystat::C::MoveUs,
        moved.elapsed().as_micros() as u64,
    );
    if whole {
        return;
    }
    // The copy failed: a source page is not there, or the destination is
    // not all mapped. Then the destination stays as it is (the kernel may
    // have written its first pages).
    if title_dst && !crate::texture::committed(dst, len) {
        return;
    }
    #[cfg(feature = "diagnostics")]
    crate::copystat::add(crate::copystat::C::Fallbacks, 1);
    #[cfg(feature = "diagnostics")]
    let sparse = std::time::Instant::now();
    if !title_dst && len >= 64 << 10 {
        read_sparse(src, dst, len);
    } else {
        read_pieces(src, dst, len, !title_dst);
    }
    #[cfg(feature = "diagnostics")]
    crate::copystat::add(
        crate::copystat::C::SparseUs,
        sparse.elapsed().as_micros() as u64,
    );
}

/// After a failed bulk read into host memory, skip contiguous holes. Never
/// cache the query across copies: the title may remap the same address.
fn read_sparse(src: *const u8, dst: *mut u8, len: usize) {
    let _zone = tempo_tracy::zone!("read around unmapped pages");
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_NOACCESS, VirtualQuery,
    };
    let mut offset = 0;
    while offset < len {
        let at = src.wrapping_add(offset);
        let to = dst.wrapping_add(offset);
        let remaining = len - offset;
        // SAFETY: the query inspects an address and fills a local structure.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        let vq = tempo_tracy::vq::begin();
        let size = unsafe { VirtualQuery(at.cast(), &mut info, size_of_val(&info)) };
        tempo_tracy::vq::end(vq, tempo_tracy::vq::HOST_COPY, at as usize, info.RegionSize);
        let n = (info.BaseAddress as usize)
            .saturating_add(info.RegionSize)
            .saturating_sub(at as usize)
            .min(remaining);
        if size != size_of_val(&info) || n == 0 {
            read_pieces(at, to, remaining, true);
            break;
        }
        // Diagnostics: a guard page in a copy's range (a thread's stack
        // beside title memory), said once per region.
        #[cfg(feature = "diagnostics")]
        if info.State == MEM_COMMIT
            && info.Protect & windows_sys::Win32::System::Memory::PAGE_GUARD != 0
        {
            static SAID: Mutex<Vec<usize>> = Mutex::new(Vec::new());
            let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
            if said.len() < 64 && !said.contains(&(info.AllocationBase as usize)) {
                said.push(info.AllocationBase as usize);
                tracing::debug!(
                    copy = format_args!("{:#x}+{:#x}", src as usize, len),
                    region =
                        format_args!("{:#x}+{:#x}", info.BaseAddress as usize, info.RegionSize),
                    allocation = format_args!("{:#x}", info.AllocationBase as usize),
                    "title memory copies: a copy spans a guard page, read as zeros (said once per region, the first 64)"
                );
            }
        }
        // A guard page (a thread's stack beside title memory)
        // holds nothing of the title's GPU data: zeros, without touching it
        // (reading it takes the guard off, or overflows a stack). Two runs
        // found copies of title memory reaching ten guard pages at
        // the bottom of thread stacks (a window at 0, windows in the low
        // heaps), each read through the kernel.
        let guard = info.Protect & windows_sys::Win32::System::Memory::PAGE_GUARD != 0;
        if info.State != MEM_COMMIT || info.Protect == PAGE_NOACCESS || guard {
            #[cfg(feature = "diagnostics")]
            crate::copystat::add(crate::copystat::C::Unmapped, n as u64);
            // SAFETY: this path is only used with a writable host destination.
            unsafe { to.write_bytes(0, n) };
        } else if !read(at, to, n) {
            // A mapping may change between query and read.
            read_pieces(at, to, n, true);
        }
        offset += n;
    }
}

fn read_pieces(src: *const u8, dst: *mut u8, len: usize, in_place: bool) {
    // Something is unmapped: page by page (64 KiB, then 4 KiB in a piece
    // that fails), zeros for what cannot be read.
    for_pieces(src as usize, len, 64 << 10, |at, n| {
        let to = dst.wrapping_add(at - src as usize);
        if !read_to(at as *const u8, to, n, in_place) {
            for_pieces(at, n, 4 << 10, |at, n| {
                let to = dst.wrapping_add(at - src as usize);
                if !read_to(at as *const u8, to, n, in_place) {
                    #[cfg(feature = "diagnostics")]
                    crate::copystat::add(crate::copystat::C::Unmapped, n as u64);
                    // SAFETY: inside the destination, which is mapped.
                    unsafe { to.write_bytes(0, n) };
                }
            });
        }
    });
}

/// The flights in `line`, oldest first.
fn flights_of(line: &Line) -> Vec<&Flight> {
    line.line
        .iter()
        .filter_map(|l| match l {
            Late::Run(flight) => Some(flight),
            _ => None,
        })
        .collect()
}

/// Says `flights` (oldest first, the order they land in; each host queue
/// runs its own in that order): their numbers, then each one's lists in
/// the order they run, each with its
/// pipelines (the title's programs it binds, and of the layer's own passes
/// the host ray-tracing builds and position copies) and, for the
/// first `noted` flights in a diagnostics build, the commands it noted
/// (`TEMPO_D3D12_DRED`). `what` heads every line; `error` says them as
/// errors, else as warnings.
fn say_flights(flights: &[&Flight], what: &str, noted: usize, error: bool) {
    macro_rules! say {
        ($($t:tt)*) => {
            if error { tracing::error!($($t)*) } else { tracing::warn!($($t)*) }
        };
    }
    let numbers: Vec<u64> = flights.iter().map(|f| f.number).collect();
    say!(
        "{what}: {} flights, oldest first (the order they land in): submissions {numbers:?}",
        flights.len()
    );
    for (i, f) in flights.iter().enumerate() {
        #[cfg(not(feature = "diagnostics"))]
        let _ = (i, noted);
        for (k, &n) in f.order.iter().enumerate() {
            let Some(list) = f.lists.get(n).map(crate::list::Detached::host) else {
                continue;
            };
            let pipelines = list.pipelines_used();
            #[cfg(feature = "diagnostics")]
            let notes = list.notes.lock().unwrap_or_else(|e| e.into_inner());
            #[cfg(feature = "diagnostics")]
            let count = format!("{} commands noted, ", notes.len());
            #[cfg(not(feature = "diagnostics"))]
            let count = "";
            say!(
                "{what}, submission {} ({} queue, fence {}), list {n} ({} of {} as they run): {count}pipelines {pipelines:?}",
                f.number,
                crate::queues::name(f.queue),
                f.fence,
                k + 1,
                f.order.len()
            );
            #[cfg(feature = "diagnostics")]
            if i < noted {
                for note in notes.iter().take(400) {
                    say!(
                        "{what}, submission {}, list {n} command: {}",
                        f.number,
                        note.0.chars().take(6000).collect::<String>()
                    );
                }
            }
        }
    }
}

/// Diagnostics: the flights the card has not finished, as the line holds
/// them now, each with its lists' pipelines and host queue, and the first
/// one's noted commands (each host queue runs its flights in order, so the
/// card stands in that one or in the first of the other queue's). Said
/// when a wait for the card does not end ([`wait_card`]).
#[cfg(feature = "diagnostics")]
fn unfinished_flights() {
    let line = line();
    let flights = flights_of(&line);
    if flights.is_empty() {
        tracing::warn!("unfinished: no flight in the line");
        return;
    }
    say_flights(&flights, "unfinished", 1, false);
}

/// Diagnostics: the rest of a wait for the card that already took long, in
/// 1 s slices; a removed host device ends the run here. With vkd3d-proton's
/// fault report or breadcrumbs on (`VKD3D_CONFIG=fault`, `breadcrumbs`) a
/// removed device's fences stay where they were (its `command.c`,
/// `d3d12_device_removed_unblocks_fences`), so the wait would never end.
#[cfg(feature = "diagnostics")]
fn wait_long(event: HANDLE, what: &str) {
    loop {
        // SAFETY: an event of ours.
        if unsafe { WaitForSingleObject(event, 1000) } != windows::Win32::Foundation::WAIT_TIMEOUT {
            return;
        }
        // SAFETY: a plain query.
        if let Some(host) = host()
            && unsafe { host.device.GetDeviceRemovedReason() }.is_err()
        {
            fail(format_args!(
                "host GPU device removed while {what} waited for the card"
            ));
        }
    }
}

/// Waits for `event`, which the card sets at a fence value. With the
/// debugging aids, a wait of more than 10 s is said (once per wait, and
/// again when it ends): a title that stops making frames with no other
/// line then shows whether the card is what it waits for (a shader that
/// does not end, a fence nothing signals) or not; a removed device found
/// after that ends the run ([`wait_long`]).
fn wait_card(event: HANDLE, what: &'static str) {
    let _noted = crate::stall::doing(crate::stall::Doing::CardWait, 0);
    #[cfg(feature = "diagnostics")]
    {
        let started = std::time::Instant::now();
        // SAFETY: an event of ours.
        if unsafe { WaitForSingleObject(event, 10_000) } != windows::Win32::Foundation::WAIT_TIMEOUT
        {
            return;
        }
        tracing::warn!(what, "card wait: not ended after 10 s");
        unfinished_flights();
        wait_long(event, what);
        tracing::warn!(
            what,
            ms = started.elapsed().as_millis() as u64,
            "card wait: ended after all"
        );
    }
    #[cfg(not(feature = "diagnostics"))]
    {
        let _ = what;
        // SAFETY: an event of ours.
        unsafe { WaitForSingleObject(event, INFINITE) };
    }
}

/// Reads title memory at `src` into `dst`; false if a page of it is not
/// readable.
#[track_caller]
pub(crate) fn read_into(src: *const u8, dst: &mut [u8]) -> bool {
    // In a buffer the GPU owns (`crate::wcheap`): counted by reader.
    if crate::regions::touches_taken(src as usize, dst.len()) {
        crate::regions::stale_read(src as usize, dst.len(), std::panic::Location::caller());
    }
    read_title(src, dst)
}

/// [`read_into`] with no count of reads inside buffers the GPU owns: for
/// the one reader that is meant to read them, the upload of a taken
/// buffer's bytes to its copy on the card (`crate::shadow`).
pub(crate) fn read_title(src: *const u8, dst: &mut [u8]) -> bool {
    #[cfg(feature = "diagnostics")]
    crate::regions::read_any(src as usize, dst.len());
    read(src, dst.as_mut_ptr(), dst.len())
}

/// Copies `len` bytes from `src` to `dst` unless a source page is not
/// readable.
fn read(src: *const u8, dst: *mut u8, len: usize) -> bool {
    read_to(src, dst, len, true)
}

/// [`read`]; in place ([`crate::safecopy`]) only with `in_place` (the
/// destination is memory of ours) and where the source is known readable.
fn read_to(src: *const u8, dst: *mut u8, len: usize, in_place: bool) -> bool {
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // In place, with no call into the system (`crate::safecopy`), where
    // the source is known readable; else the kernel, as before.
    if in_place && crate::safecopy::read(src, dst, len) {
        return true;
    }
    if !in_place {
        crate::safecopy::not_in_place(0, len);
        crate::safecopy::step_read(crate::safecopy::how::TITLE_DST);
    }
    let mut done = 0;
    // SAFETY: the destination is mapped writable memory of `len` bytes; the
    // kernel checks the source.
    // (timed with `crate::vmcalls` in diagnostics builds)
    crate::vmcalls::timed(
        || unsafe {
            ReadProcessMemory(GetCurrentProcess(), src.cast(), dst.cast(), len, &mut done)
        },
        |_| crate::vmcalls::Vm::Read,
    ) != 0
}

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    /// The kernel's write into a process's memory, `(process, address,
    /// bytes, length, written out)`: an NTSTATUS, negative when a page of
    /// the range is not there or not writable. It changes no protection.
    fn NtWriteVirtualMemory(
        process: *mut std::ffi::c_void,
        base: *mut std::ffi::c_void,
        buffer: *const std::ffi::c_void,
        size: usize,
        written: *mut usize,
    ) -> i32;
}

/// Whether the card runs waves of 32 lanes ([`waves_of_32`]).
static WAVES_OF_32: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the host GPU can be asked for waves of 32 lanes (`WaveSize`).
pub(crate) fn waves_of_32() -> bool {
    WAVES_OF_32.load(Ordering::Relaxed)
}

/// Whether we run under Wine (ntdll exports `wine_get_version`).
pub(crate) fn on_wine() -> bool {
    static WINE: OnceLock<bool> = OnceLock::new();
    *WINE.get_or_init(|| {
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
        // SAFETY: plain lookups in ntdll, always loaded.
        unsafe {
            let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
            !ntdll.is_null() && GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()).is_some()
        }
    })
}

/// Copies host memory into title memory after a submission (what shaders
/// wrote), leaving pages that are not mapped alone. Whether every byte was
/// written: if not, a 4 KiB piece or more was not (others may have been).
pub(crate) fn write_mapped(dst: *mut u8, src: *const u8, len: usize) -> bool {
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // Under Wine, writes into our own process (`NtWriteVirtualMemory`,
    // `WriteProcessMemory`) are wineserver requests, thousands a second
    // in gameplay behind one busy server thread; a read of our own process
    // is copied in place, and checks that its destination is writable
    // first. So there the write is a read from the host copy into the
    // title page.
    let wine = on_wine();
    let write = |at: usize, n: usize| {
        let from = src.wrapping_add(at - dst as usize);
        let mut done = 0;
        if wine {
            // SAFETY: the source is our mapped host copy; Wine checks the
            // destination before it copies.
            return unsafe {
                ReadProcessMemory(GetCurrentProcess(), from.cast(), at as _, n, &mut done) != 0
            };
        }
        // Elsewhere with the kernel's own call (`NtWriteVirtualMemory`) and
        // not `WriteProcessMemory`, which first asks what the pages are (as
        // `VirtualQuery` does: about 2 ms a call in the title's big pools,
        // see [`copy_mapped`]): putting back what shaders wrote cost
        // 1.2-1.9 s a frame for 430-800 pieces, 2 ms each whatever their
        // size.
        // SAFETY: the source is our mapped host copy; the kernel checks the
        // destination and writes nothing it cannot (the caller opened its
        // guards: `crate::watch::writing`).
        unsafe {
            NtWriteVirtualMemory(GetCurrentProcess(), at as _, from.cast(), n, &mut done) >= 0
        }
    };
    // (timed with `crate::vmcalls` in diagnostics builds)
    let write =
        |at: usize, n: usize| crate::vmcalls::timed(|| write(at, n), |_| crate::vmcalls::Vm::Write);
    if len == 0 || write(dst as usize, len) {
        return true;
    }
    let mut all = true;
    for_pieces(dst as usize, len, 64 << 10, |at, n| {
        if !write(at, n) {
            for_pieces(at, n, 4 << 10, |at, n| {
                if !write(at, n) {
                    all = false;
                    crate::shadow::race(7, || {
                        format!("our write into title memory at {at:#x}+{n:#x} failed")
                    });
                }
            });
        }
    });
    all
}

/// Calls `f` with the pieces of `[start, start + len)` cut at multiples of
/// `step`.
fn for_pieces(start: usize, len: usize, step: usize, mut f: impl FnMut(usize, usize)) {
    let end = start + len;
    let mut at = start;
    while at < end {
        let next = ((at / step + 1) * step).min(end);
        f(at, next - at);
        at = next;
    }
}

impl Host {
    /// A buffer of `size` bytes the card writes and we read (a read back),
    /// in the state copies into it need, counted in `pool`
    /// (`crate::hostmem`).
    #[track_caller]
    pub(crate) fn read_back_buffer(&self, pool: Pool, size: u64) -> Option<ID3D12Resource> {
        // A piece of a heap of ours (`crate::heaps`): a copy fills what is
        // read from it.
        if let Some(buffer) = crate::heaps::buffer(
            &self.device,
            crate::heaps::Kind::ReadBack,
            pool,
            size,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_FLAG_NONE,
        ) {
            note_buffer("read-back", &buffer, size);
            return Some(buffer);
        }
        crate::made::at("read-back buffer", size);
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_READBACK,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size.max(1),
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut buffer: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a read-back buffer.
        let made = unsafe {
            self.device.par_made(2).CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut buffer,
            )
        };
        match made {
            Ok(()) => buffer.inspect(|b| {
                crate::hostmem::committed(pool, &heap, b);
                crate::residency::set_resource(&self.device, b, crate::residency::Priority::Low);
                note_buffer("read-back", b, size);
            }),
            Err(e) => {
                tracing::warn!(error = %e, size, "host buffers: no read-back buffer");
                None
            }
        }
    }

    /// A buffer in the upload heap, mapped for writing, counted in `pool`
    /// (`crate::hostmem`).
    #[track_caller]
    pub(crate) fn upload_buffer(&self, pool: Pool, size: u64) -> Option<(ID3D12Resource, *mut u8)> {
        MADE[0].fetch_add(1, Ordering::Relaxed);
        MADE[1].fetch_add(size, Ordering::Relaxed);
        // A piece of a heap of ours (`crate::heaps`): the CPU fills what it
        // sends, so what the piece held before does not matter.
        if let Some(buffer) = crate::heaps::buffer(
            &self.device,
            crate::heaps::Kind::Upload,
            pool,
            size,
            D3D12_RESOURCE_STATE_GENERIC_READ,
            D3D12_RESOURCE_FLAG_NONE,
        ) {
            let mut data = std::ptr::null_mut();
            // SAFETY: a live upload buffer, mapped whole.
            if unsafe { buffer.Map(0, None, Some(&mut data)) }.is_ok() {
                note_buffer("upload", &buffer, size);
                return Some((buffer, data.cast()));
            }
        }
        crate::made::at("upload buffer", size);
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_UPLOAD,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size.max(1),
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut buffer: Option<ID3D12Resource> = None;
        let mut data = std::ptr::null_mut();
        // SAFETY: plain creation and mapping of an upload buffer.
        let made = unsafe {
            self.device
                .par_made(2)
                .CreateCommittedResource(
                    &heap,
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                    None,
                    &mut buffer,
                )
                .and_then(|()| {
                    let b = buffer.as_ref().ok_or_else(windows::core::Error::empty)?;
                    b.Map(0, None, Some(&mut data))
                })
        };
        match made {
            Ok(()) => Some((
                buffer.inspect(|b| {
                    crate::hostmem::committed(pool, &heap, b);
                    crate::residency::set_resource(
                        &self.device,
                        b,
                        crate::residency::Priority::Low,
                    );
                    note_buffer("upload", b, size);
                })?,
                data.cast(),
            )),
            Err(e) => {
                tracing::warn!(error = %e, size, "host buffers: no upload buffer");
                None
            }
        }
    }
}

/// The swap chain formats a presented texture can be copied into: its own
/// family's.
pub(crate) fn swap_format(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    Some(match format.0 {
        27..=32 => DXGI_FORMAT_R8G8B8A8_UNORM,
        87 | 90 | 91 => DXGI_FORMAT_B8G8R8A8_UNORM,
        23..=25 => DXGI_FORMAT_R10G10B10A2_UNORM,
        9..=14 => DXGI_FORMAT_R16G16B16A16_FLOAT,
        _ => return None,
    })
}

const BUFFERS: u32 = 2;

/// Whether the swap chain was made to present without waiting for the
/// screen's refresh and with tearing allowed (the system says it can:
/// `DXGI_FEATURE_PRESENT_ALLOW_TEARING`). A present that names it goes to the
/// screen when it is made, which a screen of variable refresh follows
/// (G-SYNC, FreeSync); one that does not is held to the fixed refresh, in a
/// window as on the whole screen. Set where the swap chain is made.
static TEARING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The swap chain's flags, at its making and at every resize (which must
/// name them again).
fn swap_chain_flags() -> DXGI_SWAP_CHAIN_FLAG {
    if TEARING.load(Ordering::Relaxed) {
        DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING
    } else {
        DXGI_SWAP_CHAIN_FLAG(0)
    }
}

/// The `vsync` option: whether a frame waits for the screen's refresh.
static VSYNC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The next frames wait for the screen's refresh, or go to it when they are made.
pub fn ask_vsync(on: bool) {
    VSYNC.store(on, Ordering::Relaxed);
}

/// The interval and the flags of the next present. DLSS frame generation refuses an interval of 1
/// where it says it has no vertical sync: under V-sync its presents then name no tearing instead.
pub(crate) fn present_how() -> (u32, DXGI_PRESENT) {
    // (a benchmark's frames wait for no screen)
    match VSYNC.load(Ordering::Relaxed) && !crate::benchmark::on() {
        true if generation::generating() > 0 && !generation::takes_vsync() => (0, DXGI_PRESENT(0)),
        true => (1, DXGI_PRESENT(0)),
        false if TEARING.load(Ordering::Relaxed) => (0, DXGI_PRESENT_ALLOW_TEARING),
        false => (0, DXGI_PRESENT(0)),
    }
}

struct Presenter {
    swap_chain: IDXGISwapChain3,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    copy: HostList,
    /// With presents sent ahead ([`late`]): a list for each
    /// present in the air, and the submission it last flew as (it is used
    /// again once that one has finished).
    ahead: Vec<(HostList, u64)>,
    hwnd: HWND,
    meter: Meter,
}

/// Each present's share of counters, some of which the lines below take
/// every second (`Second`) or every five (`Lines`, diagnostics builds):
/// read at every present (a few atomic loads), plotted when the profiler
/// runs (`tempo_tracy`), and said for a frame that took long
/// ([`Meter::hitch`]); a counter taken by a line counts from 0 again.
struct Plots {
    at: Option<std::time::Instant>,
    last: [u64; PLOTTED],
}

/// [`Plots::read`]'s figures, and those of them the one-second lines take.
const PLOTTED: usize = 37;
const TAKEN_EACH_SECOND: [usize; 17] =
    [2, 4, 5, 6, 7, 8, 9, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34];
/// The settles' reasons [`Plots::read`] takes the waits of ([`LATE_WAITED`]),
/// from place 25 on, and their words in the line of a frame that took long.
const SETTLED_FOR: [(usize, &str); 7] = [
    (WHY_SYNC, "a synchronous submission or present"),
    (WHY_VALUE, "a wait for a memory value"),
    (WHY_STALE, "title memory changed under shader writes"),
    (WHY_READ, "title memory read"),
    (WHY_RUN, "a step of ours"),
    (WHY_MOST, "lists in the air"),
    (WHY_FENCE, "a blocking fence wait"),
];
#[cfg(feature = "diagnostics")]
const TAKEN_BY_LINES: [usize; 7] = [10, 11, 12, 13, 14, 15, 16];

impl Plots {
    fn new() -> Plots {
        Plots {
            at: None,
            last: Plots::read(),
        }
    }

    fn read() -> [u64; PLOTTED] {
        let mut v = [0; PLOTTED];
        v[0] = crate::draw::drawn();
        v[1] = crate::draw::dispatched();
        v[2] = crate::draw::dropped_now();
        v[3] = STARTED.load(Ordering::Relaxed);
        v[4] = SUBMISSION_US[0].load(Ordering::Relaxed);
        v[5] = SUBMISSION_US[1].load(Ordering::Relaxed);
        for i in 0..2 {
            v[6 + i] = PREPARING[i].load(Ordering::Relaxed);
        }
        v[8] = COPY_BACK[0].load(Ordering::Relaxed);
        v[9] = COPY_BACK[1].load(Ordering::Relaxed);
        #[cfg(feature = "diagnostics")]
        {
            use crate::copystat::{C, count};
            for (i, c) in [
                C::Copies,
                C::CopyBytes,
                C::Refreshes,
                C::RefreshBytes,
                C::RecordCalls,
                C::RecordNs,
                C::WatchUs,
            ]
            .into_iter()
            .enumerate()
            {
                v[10 + i] = count(c);
            }
        }
        v[17] = crate::frame::current();
        let [created, made, waited] = crate::pipeline::counts();
        (v[18], v[19], v[20]) = (created, made, waited);
        v[21..25].copy_from_slice(&crate::rt::recorded());
        for (i, (why, _)) in SETTLED_FOR.iter().enumerate() {
            v[25 + i] = LATE_WAITED[*why].load(Ordering::Relaxed);
        }
        // The relay's flights landed, its wait for the card, its landing.
        for (i, at) in [1, 2, 4].into_iter().enumerate() {
            v[32 + i] = RELAY_STATS[at].load(Ordering::Relaxed);
        }
        v[35] = crate::hostmem::made_on_card();
        v[36] = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps);
        v
    }

    /// A frame was presented: its share of the counters, plotted.
    fn frame(&mut self) -> [f64; PLOTTED] {
        let now = Plots::read();
        let d: [f64; PLOTTED] = std::array::from_fn(|i| now[i].saturating_sub(self.last[i]) as f64);
        self.last = now;
        if tempo_tracy::ON {
            self.plot(&d);
        }
        d
    }

    fn plot(&mut self, d: &[f64; PLOTTED]) {
        let at = std::time::Instant::now();
        if let Some(before) = self.at.replace(at) {
            tempo_tracy::plot!("frame ms", (at - before).as_secs_f64() * 1e3);
        }
        tempo_tracy::plot!("draws", d[0]);
        tempo_tracy::plot!("dispatches", d[1]);
        tempo_tracy::plot!("draws dropped", d[2]);
        tempo_tracy::plot!("pipelines being made", crate::pipeline::making() as f64);
        tempo_tracy::plot!("submissions", d[3]);
        tempo_tracy::plot!("submissions: preparing ms", d[4] / 1e3);
        tempo_tracy::plot!("submissions: waiting for the card ms", d[5] / 1e3);
        tempo_tracy::plot!("copies ms", d[6] / 1e3);
        tempo_tracy::plot!("copies MB", d[7] / 1e6);
        tempo_tracy::plot!("copying back ms", d[8] / 1e3);
        tempo_tracy::plot!("copying back MB", d[9] / 1e6);
        #[cfg(feature = "diagnostics")]
        {
            tempo_tracy::plot!("title copies", d[10]);
            tempo_tracy::plot!("title copies MB", d[11] / 1e6);
            tempo_tracy::plot!("refreshes", d[12]);
            tempo_tracy::plot!("refreshes MB", d[13] / 1e6);
            tempo_tracy::plot!("list calls", d[14]);
            tempo_tracy::plot!("list calls ms", d[15] / 1e6);
            tempo_tracy::plot!("write-watch askings ms", d[16] / 1e3);
        }
    }

    /// The counters `which` were taken (set to 0) by a line.
    fn taken(&mut self, which: &[usize]) {
        for &i in which {
            self.last[i] = 0;
        }
    }
}

/// The frame rate, shown in the window's caption every second and logged
/// every few seconds.
struct Meter {
    since: std::time::Instant,
    frames: u32,
    #[cfg(feature = "diagnostics")]
    copy_stats_frames: u64,
    drawn: u64,
    logged: std::time::Instant,
    /// When the frame before was presented, and the times between
    /// presents since the last logged line, in microseconds
    /// ([`Meter::intervals_line`]).
    presented: Option<std::time::Instant>,
    intervals: Vec<u32>,
    /// The caption the window had, once read.
    caption: Option<Vec<u16>>,
    plots: Plots,
    /// `TEMPO_AB`: the switch alternated window by window, each measured.
    paired: Option<crate::paired::Paired>,
    /// Lines of frames that took long ([`Meter::hitch`]) said since the
    /// frame-rate line, and such frames not said since the last one was.
    hitches: [u32; 2],
}

/// A frame that took this long or longer from the present before has a
/// line of its own ([`Meter::hitch`]): two frames of the title's 30, and
/// some. The card's frame of this length has its line too (`crate::cardzones`).
pub(crate) const HITCH_MS: f64 = 65.0;

/// Lines of frames that took long said at most between two frame-rate
/// lines (about a second); the frames past them are counted into the next.
const HITCHES_A_SECOND: u32 = 4;

/// Where the present that ended a frame spent its time: from its call to
/// its end, and in the swap chain's `Present` (`None` when frame generation
/// presents).
struct PresentTimes {
    entered: std::time::Instant,
    swap_present: Option<std::time::Duration>,
}

impl Meter {
    fn new() -> Self {
        let now = std::time::Instant::now();
        Meter {
            since: now,
            frames: 0,
            #[cfg(feature = "diagnostics")]
            copy_stats_frames: 0,
            drawn: crate::draw::drawn(),
            logged: now,
            presented: None,
            intervals: Vec::new(),
            caption: None,
            plots: Plots::new(),
            paired: crate::paired::Paired::from_switch(),
            hitches: [0; 2],
        }
    }

    /// The line of a frame that took [`HITCH_MS`] or longer from the present
    /// before (`took`), with what the layer did meanwhile (`d`, the counters'
    /// shares of it, [`Plots::frame`]): what the frame line's average and
    /// the intervals' percentiles cannot say, where one long frame's time
    /// went. Time not in these is the title's own (its threads' work, its
    /// waits for one another) or the card's beyond what we waited for.
    fn hitch(&mut self, took: std::time::Duration, d: &[f64; PLOTTED], present: &PresentTimes) {
        let ms = took.as_secs_f64() * 1e3;
        if ms < HITCH_MS {
            return;
        }
        if self.hitches[0] >= HITCHES_A_SECOND {
            self.hitches[1] += 1;
            return;
        }
        self.hitches[0] += 1;
        let unsaid = std::mem::take(&mut self.hitches[1]);
        let ours = present.entered.elapsed().as_secs_f64() * 1e3;
        let settled: Vec<String> = SETTLED_FOR
            .iter()
            .enumerate()
            .filter(|(i, _)| d[25 + i] >= 100.0)
            .map(|(i, (_, what))| format!("{what} {:.1} ms", d[25 + i] / 1e3))
            .collect();
        let settled = if settled.is_empty() {
            "none".to_owned()
        } else {
            settled.join(", ")
        };
        let swap = present.swap_present.map_or_else(
            || "frame generation's".to_owned(),
            |t| format!("{:.1} ms", t.as_secs_f64() * 1e3),
        );
        tracing::info!(
            "a frame took {ms:.0} ms from the present before: the title began {} frames in it; our present {ours:.1} ms \
             (the swap chain's Present {swap}); {} submissions, preparing them {:.1} ms (title memory copies {:.1} ms, \
             {:.1} MB), waiting for the card {:.1} ms (settling flights for: {settled}); the relay landed {} flights, \
             waited {:.1} ms for the card and was {:.1} ms landing; copying back {:.1} ms, {:.1} MB; {} draws, {} dispatches, {} \
             draws dropped; pipelines: {} created by the title, {} made, title threads waited for them {:.1} ms; \
             ray-tracing structures recorded: {} bottom levels built, {} rehydrated, {} updated, {} top levels; \
             memory made on the card: the layer's {:.1} MB, the placed textures' heaps grew {:.1} MB; \
             {unsaid} such frames since the last line not said",
            d[17],
            d[3],
            d[4] / 1e3,
            d[6] / 1e3,
            d[7] / 1e6,
            d[5] / 1e3,
            d[32],
            d[33] / 1e3,
            d[34] / 1e3,
            d[8] / 1e3,
            d[9] / 1e6,
            d[0],
            d[1],
            d[2],
            d[18],
            d[19],
            d[20] / 1e3,
            d[21],
            d[22],
            d[23],
            d[24],
            d[35] / 1e6,
            d[36] / 1e6,
        );
    }

    /// The line of the times between the title's presents since the last
    /// such line, each taken where the present call returned: how even
    /// the frames reach the screen, which the frame line's average does
    /// not say. The title moves its world by the time its frame before took,
    /// so what shows as uneven motion is the change from
    /// one time to the next.
    fn intervals_line(&mut self) {
        let mut times = std::mem::take(&mut self.intervals);
        if times.len() >= 2 {
            let mut steps: Vec<u32> = times.windows(2).map(|w| w[0].abs_diff(w[1])).collect();
            times.sort_unstable();
            steps.sort_unstable();
            let at = |sorted: &[u32], share: f64| {
                f64::from(sorted[((sorted.len() - 1) as f64 * share).round() as usize]) / 1e3
            };
            tracing::info!(
                "times between presents over {} frames: shortest {:.1} ms, median {:.1}, 95th percentile {:.1}, 99th \
                 {:.1}, longest {:.1}; change from one to the next: median {:.1} ms, 95th percentile {:.1}, largest {:.1}",
                times.len(),
                at(&times, 0.0),
                at(&times, 0.5),
                at(&times, 0.95),
                at(&times, 0.99),
                at(&times, 1.0),
                at(&steps, 0.5),
                at(&steps, 0.95),
                at(&steps, 1.0),
            );
        }
        times.clear();
        self.intervals = times;
    }

    /// Counts a presented frame of `size`, whose present spent `present`.
    fn frame(&mut self, hwnd: HWND, size: [u32; 2], present: PresentTimes) {
        let now = std::time::Instant::now();
        let took = self.presented.replace(now).map(|before| now - before);
        if let Some(took) = took {
            self.intervals
                .push(took.as_micros().min(u128::from(u32::MAX)) as u32);
        }
        if let Some(paired) = &mut self.paired {
            paired.frame(now, took);
        }
        crate::benchmark::frame(now, took, size);
        let shares = self.plots.frame();
        if let Some(took) = took {
            // Whether the processor limits the frame rate, for the driver's sleep.
            let in_present = present.swap_present.unwrap_or_default();
            crate::reflex::frame_presented(in_present.as_micros() as u64);
            self.hitch(took, &shares, &present);
        }
        #[cfg(feature = "diagnostics")]
        tracing::trace!(target: "tempo_gpu::frame", token = crate::frame::current(), "present: counted");
        #[cfg(feature = "diagnostics")]
        crate::copystat::presented();
        self.frames += 1;
        #[cfg(feature = "diagnostics")]
        {
            self.copy_stats_frames += 1;
        }
        crate::overlay::perf::frame();
        crate::cardzones::frame();
        crate::copyslab::frame(); // `TEMPO_COPY_SLABS`: per-frame counts, the worker's nudge
        // bandaid: whether the game's window is the one in front, counted once a frame.
        crate::front::frame(hwnd);
        let elapsed = self.since.elapsed();
        if elapsed < std::time::Duration::from_secs(1) {
            return;
        }
        let drawn = crate::draw::drawn();
        let frames = f64::from(self.frames);
        let fps = frames / elapsed.as_secs_f64();
        let ms = elapsed.as_secs_f64() * 1000.0 / frames;
        let draws = (drawn - self.drawn) as f64 / frames;
        crate::PAR_DRAWS_A_FRAME.store(draws as u64, Ordering::Relaxed);
        crate::PAR_FRAMES.fetch_add(u64::from(self.frames), Ordering::Relaxed);
        (self.since, self.frames, self.drawn) = (std::time::Instant::now(), 0, drawn);
        self.hitches[0] = 0;
        // Of a frame, ms preparing submissions and ms waiting for the GPU.
        let [cpu, gpu] =
            [0, 1].map(|i| SUBMISSION_US[i].swap(0, Ordering::Relaxed) as f64 / 1000.0 / frames);
        let [copy_ms, copy_mb] = [0, 1].map(|i| {
            let scale = if i % 2 == 0 { 1e3 } else { 1e6 };
            PREPARING[i].swap(0, Ordering::Relaxed) as f64 / scale / frames
        });
        let [back_ms, back_mb] =
            [0, 1].map(|i| COPY_BACK[i].swap(0, Ordering::Relaxed) as f64 / [1e3, 1e6][i] / frames);
        let dropped = crate::draw::take_dropped() as f64 / frames;
        self.plots.taken(&TAKEN_EACH_SECOND);
        let indirect = crate::list::take_indirect() as f64 / frames;
        let mesh_largest = MESH_GROUPS[0].swap(0, Ordering::Relaxed);
        let mesh_groups = MESH_GROUPS[1].swap(0, Ordering::Relaxed) as f64 / frames;
        let [spent, full] = [0, 1].map(|i| BUDGET_SPENT[i].swap(0, Ordering::Relaxed));
        tracing::debug!(
            "indirect mesh dispatches: the largest group count asked for {mesh_largest} (run: at most 65535), {mesh_groups:.0} groups asked per frame \
             by records clamped for their own draw (alone or replayed); the most of a list's indirect budget one run spent {:.2}%, \
             {full} runs spent all of it (their later records ran empty)",
            spent as f64 * 100.0 / f64::from(1u32 << 27),
        );
        {
            let n = CLAMP_NOTES
                .each_ref()
                .map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
            tracing::debug!(
                "indirect records the clamp bounded per frame: for their own execution {:.1}, the counts of {:.2} of them \
                 changed (bounds or budget)",
                n[1],
                n[0],
            );
        }
        {
            let m = |i: usize| crate::shadow::MAPPED[i].load(Ordering::Relaxed);
            let c = |i: usize| SCRATCH_ON_CARD[i].load(Ordering::Relaxed);
            tracing::debug!(
                "buffers in the card's memory that the CPU maps (GPU upload heaps), since the start: windows outside buffers \
                 {} MB alive ({} made, {} left in the PC's memory for room), {} declarations of \
                 shader writes to them (the CPU reads those over the bus); list scratch {} chunks {} MB",
                m(0) >> 20,
                m(1),
                m(2),
                m(3),
                c(0),
                c(1) >> 20
            );
            let r = crate::shadow::MAPPED_READ
                .each_ref()
                .map(|r| r.swap(0, Ordering::Relaxed) as f64 / 1e6 / frames);
            tracing::debug!(
                "  read by the CPU from copies mapped in the card's memory (write-combined, over the bus; each megabyte \
                 costs some tens of milliseconds), MB per frame: snapshots of declared ranges {:.3}, the compare after \
                 the card {:.3}, the landing's merges {:.3}, diagnostics {:.3}",
                r[0],
                r[1],
                r[3],
                r[4],
            );
        }
        {
            let r = crate::shadow::RACE
                .each_ref()
                .map(|r| r.swap(0, Ordering::Relaxed));
            tracing::debug!(
                "  shader-written bytes at risk since the last line (each kind warned the first 8 times): declared ranges \
                 released while a flight in the air still declared them {} (diagnostics builds), released twice by one \
                 landing {}, snapshots given back with parts not yet taken {}, compares or merges that \
                 found no snapshot {}, merges left with title memory not there {}; snapshot parts taken {}; \
                 4 KiB pieces of our writes into title memory that failed {}",
                r[0],
                r[1],
                r[2],
                r[4],
                r[5],
                r[6],
                r[7],
            );
        }
        late_line(frames);
        promoted_line(frames);
        #[cfg(feature = "diagnostics")]
        crate::queues::line(frames);
        #[cfg(feature = "diagnostics")]
        crate::safecopy::steps_line(frames);
        #[cfg(feature = "diagnostics")]
        crate::fillclose::line(frames);
        #[cfg(feature = "diagnostics")]
        crate::constcheck::line(frames);
        #[cfg(feature = "diagnostics")]
        crate::passrec::line(frames);
        #[cfg(feature = "diagnostics")]
        crate::descriptor::host::drawstat::line(frames);
        #[cfg(feature = "diagnostics")]
        crate::descriptor::stage::line(frames);
        #[cfg(feature = "diagnostics")]
        crate::list::dispatch_x_line(frames);
        #[cfg(feature = "diagnostics")]
        crate::skinstat::line(frames);
        #[cfg(feature = "diagnostics")]
        crate::nullviews::line(frames);
        let (busy, idle, stood) = card_clock_line(frames, ms);
        crate::overlay::perf::second(busy, copy_mb, ms, idle, stood);
        crate::benchmark::second(ms, idle, stood);
        crate::overlay::feed::second([
            ms, cpu, copy_ms, gpu, back_ms, copy_mb, back_mb, busy, draws,
        ]);
        crate::hostmem::second();
        crate::drivercache::second();
        for report in EACH_SECOND.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            report(frames);
        }
        crate::heapfeed::line(frames);
        copy_line(frames);
        presents_ahead_line();
        crate::shadow::back_line(frames);
        {
            let [passes, pieces, compares] =
                [0, 1, 2].map(|i| CARD_PASSES[i].swap(0, Ordering::Relaxed) as f64 / frames);
            if passes + compares > 0.0 {
                tracing::debug!(
                    "our passes over copies in the card's memory per frame: {passes:.0} hash passes over {pieces:.0} pieces after \
                     ranges were sent up, {compares:.0} compare passes"
                );
            }
        }
        {
            #[cfg(feature = "diagnostics")]
            crate::texture::unfed_line(frames);
            let [changes, waiting, under_way] = [0, 1, 2].map(|i| {
                crate::watch::REMAPS[i].swap(0, Ordering::Relaxed) as f64
                    / [1.0, 1e3, 1e3][i]
                    / frames
            });
            if changes > 0.0 {
                let [
                    maps,
                    mapped,
                    unmaps,
                    unmapped,
                    cuts,
                    again,
                    faults,
                    late,
                    section,
                    place,
                    singly,
                    joined,
                ] = crate::watch::VIEW_CALLS
                    .each_ref()
                    .map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
                tracing::debug!(
                    "changes of title memory's mapping per frame: {changes:.0}, {waiting:.1} ms of them waiting for reads in place, \
                     {under_way:.1} ms under way (each holds the bytes it changes); views mapped {maps:.1} showing {mapped:.1} \
                     pages, taken away {unmaps:.1} showing {unmapped:.1} pages, of them {cuts:.1} for a part only ({again:.1} \
                     pages mapped again) and {joined:.1} to be mapped again as part of a longer view; views that \
                     ended short of the pages asked for: {section:.1} at a page of another section, {place:.1} at a page not at the next place of the section, {singly:.1} pages \
                     mapped one by one over placeholders that would not join; title threads' faults in such a gap: \
                     {faults:.2} waited out, {late:.2} that found the address mapped again; views alive now {}",
                    crate::watch::VIEWS_ALIVE.load(Ordering::Relaxed)
                );
            }
            // The layer's allocator makes no such changes: its own line.
            crate::pager::line(frames);
            crate::mips::line(frames);
            crate::slotfree::line(frames);
            #[cfg(feature = "diagnostics")]
            crate::shows::line();
            #[cfg(feature = "diagnostics")]
            crate::tableslots::line(frames);
        }
        // Passes over the heap's buffer views for shaders that pick them by index.
        let picked = crate::draw::HEAP_BUFFER_PASSES.swap(0, Ordering::Relaxed) as f64 / frames;
        let picked_ms =
            crate::draw::HEAP_BUFFER_MICROS.swap(0, Ordering::Relaxed) as f64 / 1e3 / frames;
        let [picked_views, picked_copies] = [0, 1]
            .map(|i| crate::draw::HEAP_PASS_VIEWS[i].swap(0, Ordering::Relaxed) as f64 / frames);
        // Copies between depth textures and their colour twins, each way.
        let [twin_to_depth, twin_to_colour] =
            [2, 3].map(|i| crate::resource::TWINS[i].swap(0, Ordering::Relaxed) as f64 / frames);
        // Depth planes drawn from their twins.
        let planes = crate::resource::PLANES[0].swap(0, Ordering::Relaxed) as f64 / frames;
        // Copies in the card's memory (`crate::shadow::cards`).
        let card = crate::shadow::card_stats();
        #[cfg(feature = "diagnostics")]
        let slow = crate::watch::slow_asks();
        // Over the same frames as the counts above.
        #[cfg(feature = "diagnostics")]
        let drops = crate::pipeline::take_drops();
        if self.logged.elapsed() >= std::time::Duration::from_secs(5) {
            self.logged = std::time::Instant::now();
            // The frames since the last of these lines, for the counts that only they take
            // (`frames` is the last second's, for those taken above).
            let since = crate::PAR_FRAMES.load(Ordering::Relaxed) as f64;
            self.intervals_line();
            crate::front::line();
            crate::reflex::line();
            #[cfg(feature = "diagnostics")]
            crate::descriptor::makings_line();
            #[cfg(feature = "diagnostics")]
            tracing::debug!(
                "write-watch askings of a millisecond or more: {:.1} a frame, {:.1} ms a frame; the longest asking {:.1} ms",
                slow[0] as f64 / frames,
                slow[1] as f64 / 1e3 / frames,
                slow[2] as f64 / 1e3
            );
            {
                use crate::shadow::SMALL;
                let taken: [f64; 2] =
                    std::array::from_fn(|i| SMALL[1 + i].swap(0, Ordering::Relaxed) as f64 / since);
                let merge: [f64; 4] = std::array::from_fn(|i| {
                    crate::shadow::MERGE_SETTLES[i].swap(0, Ordering::Relaxed) as f64 / since
                });
                tracing::debug!(
                    "small title buffers' copies (under the least size of a copy in the card's memory) alive: {} in the \
                     PC's memory; per frame: {:.0} asked for in the card's memory, {:.0} in the PC's memory only; \
                     settles asked by the merge of title bytes under flights' writes, per frame, by why: not \
                     write-watched {:.2}, the journal could not say {:.2}, no snapshot {:.2}, too many changed runs for \
                     copies in the card's memory {:.2}",
                    SMALL[0].load(Ordering::Relaxed),
                    taken[0],
                    taken[1],
                    merge[0],
                    merge[1],
                    merge[2],
                    merge[3],
                );
            }
            {
                let per_frame = |i: usize| card[i] as f64 / frames;
                tracing::debug!(
                    "host copies in the card's memory: {} copies {} MB, their bytes from before {} MB; per frame: \
                     {:.1} MB sent up in {:.0} ranges, {:.0} pieces compared on the card, {:.0} of them fetched \
                     ({:.1} MB) with {:.1} more waits for the card ({:.1} ms)",
                    card[7],
                    card[8] >> 20,
                    card[9] >> 20,
                    per_frame(0) / 1e6,
                    per_frame(1),
                    per_frame(2),
                    per_frame(3),
                    per_frame(4) / 1e6,
                    per_frame(5),
                    per_frame(6) / 1e3
                );
            }
            crate::made::log(since);
            crate::allocators::log(since);
            crate::rt::log_switches(since);
            {
                let why = [0, 1, 2, 3, 4].map(|i| {
                    crate::draw::HEAP_PASS_WHY[i].swap(0, Ordering::Relaxed) as f64 / since
                });
                let freed = [0, 1].map(|i| {
                    crate::descriptor::host::FREED_SLOTS[i].swap(0, Ordering::Relaxed) as f64
                        / since
                });
                // The sweep is a diagnostics build's (`crate::draw`'s pass).
                #[cfg(feature = "diagnostics")]
                let sweep = {
                    let found = [0, 1, 2, 3, 4]
                        .map(|i| crate::draw::HEAP_SWEEP_FOUND[i].load(Ordering::Relaxed));
                    format!(
                        "{:.0} as the sweep's share; slots the sweep found changed that none of those had named, so far: {} \
                         whose view had ended, {} whose memory has no copy any more, {} with a copy where there was none, {} \
                         with another copy, {} reading another range of the same copy",
                        why[4], found[0], found[1], found[2], found[3], found[4],
                    )
                };
                #[cfg(not(feature = "diagnostics"))]
                let sweep = "no sweep in this build";
                tracing::debug!(
                    "buffer views picked by index, looked at per frame by what named them: {:.0} written, {:.0} whose \
                     view a release ended, {:.0} whose memory's host copies changed, {:.0} in a pass over all of them, \
                     {sweep}; view slots the title freed per frame: {:.0}, {:.0} of them holding a buffer view (named as \
                     written)",
                    why[0],
                    why[1],
                    why[2],
                    why[3],
                    freed[0],
                    freed[1],
                );
            }
            tracing::debug!(
                "heap buffer views picked by index per frame: {picked:.1} passes, {picked_ms:.1} ms, {picked_views:.0} \
                 buffer views looked at, {picked_copies:.0} host copies refreshed; texture slots written so far: {placed} \
                 placed, {objects} of objects; buffer views left null as the host would refuse them, so far: {refused}",
                placed = crate::descriptor::host::PLACED_TEXTURE_SLOTS.load(Ordering::Relaxed),
                objects = crate::descriptor::host::OBJECT_TEXTURE_SLOTS.load(Ordering::Relaxed),
                refused = crate::descriptor::host::REFUSED_VIEWS.load(Ordering::Relaxed),
            );
            tracing::debug!(
                "depth textures with unordered access, so far: {du0} made, bound as depth {du1} times, cleared as depth \
                 {du2} times, unordered views refused {du3} times; depth twins: {} alive, {} depth textures left without \
                 one; per frame: twin copies {twin_to_depth:.1} into depth textures and {twin_to_colour:.1} into twins, \
                 depth planes drawn from their twins {planes:.1}; depth planes not given back to a twin, so far: {}",
                crate::resource::TWINS[0].load(Ordering::Relaxed),
                crate::resource::TWINS[1].load(Ordering::Relaxed),
                crate::resource::PLANES[1].load(Ordering::Relaxed),
                du0 = crate::resource::DEPTH_UNORDERED[0].load(Ordering::Relaxed),
                du1 = crate::resource::DEPTH_UNORDERED[1].load(Ordering::Relaxed),
                du2 = crate::resource::DEPTH_UNORDERED[2].load(Ordering::Relaxed),
                du3 = crate::resource::DEPTH_UNORDERED[3].load(Ordering::Relaxed),
            );
            tracing::info!(
                "{fps:.1} fps, {ms:.1} ms/frame ({cpu:.1} ms preparing: copies {copy_ms:.1} ms {copy_mb:.1} MB; {gpu:.1} ms \
                 on the GPU; {back_ms:.1} ms copying back {back_mb:.1} MB), {draws:.0} draws/frame; dropped per frame: \
                 {dropped:.0} without a host pipeline ({making} being made), {indirect:.0} indirect executions",
                making = crate::pipeline::making(),
            );
            crate::cardzones::report();
            crate::copyslab::report(); // `TEMPO_COPY_SLABS`, `TEMPO_ONE_MAKER`
            {
                // bandaid: its lines with the frame line (every five seconds), over the frames since the last.
                let frames = crate::PAR_FRAMES.swap(0, Ordering::Relaxed) as f64;
                crate::noteprobe::report(frames);
                crate::defer::report(frames);
                crate::native::check::report(frames);
                crate::draw::hostcalls::report(frames);
                mirror_ahead::report(frames);
                crate::parwaits::report(frames);
                crate::shadow::taken_written_report(frames);
                // bandaid: the card's memory as the system counts it, with the counters' lines (a played Series X
                // session fell from 50 to 350-550 ms a frame at a frame reset, the time on the card, and its log had no
                // memory figure to say whether the card was over its budget).
                if crate::parwaits::on()
                    && let Some([budget, used, _, shared]) =
                        crate::host::host().and_then(|h| h.video_memory())
                {
                    tracing::info!(
                        "bandaid card memory (TEMPO_PAR_WAITS): the card's own: budget {} MB, in use {} MB; the PC's memory shared with the card: in use {} MB",
                        budget >> 20,
                        used >> 20,
                        shared >> 20
                    );
                }
                crate::behind::report(frames);
            }
            if let Some(report) = ON_EVERY_REPORT.get() {
                report();
            }
            #[cfg(feature = "diagnostics")]
            {
                crate::copystat::log(std::mem::take(&mut self.copy_stats_frames) as f64);
                let reports = ON_REPORT.lock().unwrap_or_else(|e| e.into_inner()).clone();
                for report in reports {
                    report();
                }
                self.plots.taken(&TAKEN_BY_LINES);
                for (why, n) in drops.iter().take(40) {
                    tracing::debug!(
                        "draws dropped without a host pipeline: {:.1} a frame, {why}",
                        *n as f64 / frames
                    );
                }
            }
        }
        if self.caption.is_none() {
            // The window's own text, read without a message.
            let mut buffer = vec![0u16; 512];
            // SAFETY: a window handle and a buffer of that length.
            let n = unsafe { InternalGetWindowText(hwnd, &mut buffer) };
            buffer.truncate(n.max(0) as usize);
            self.caption = Some(buffer);
        }
        let Some(caption) = &self.caption else { return };
        let text = format!(" | tempo {fps:.0} fps {ms:.1} ms/frame {draws:.0} draws/frame");
        let mut text: Vec<u16> = caption.iter().copied().chain(text.encode_utf16()).collect();
        text.push(0);
        // Setting the text waits for the window's thread (a title thread,
        // which may not pump for a while), so a thread of ours does it and
        // presenting never waits; it takes the newest text when free.
        static PENDING: Mutex<Option<(usize, Vec<u16>)>> = Mutex::new(None);
        static SETTER: std::sync::Once = std::sync::Once::new();
        *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some((hwnd.0 as usize, text));
        SETTER.call_once(|| {
            let _ = std::thread::Builder::new()
                .name("tempo-caption".into())
                .spawn(|| {
                    loop {
                        let next = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take();
                        match next {
                            // SAFETY: a window handle and a NUL-terminated text.
                            Some((hwnd, text)) => unsafe {
                                let _ = SetWindowTextW(HWND(hwnd as *mut _), PCWSTR(text.as_ptr()));
                            },
                            None => std::thread::sleep(std::time::Duration::from_millis(100)),
                        }
                    }
                });
        });
    }
}

impl Host {
    /// Shows `shown`, a title texture's host copy, as frame `frame` (saved
    /// if captures are on), with the planes `over` laid over it in their
    /// order (`crate::planes`); the window's picture has the size of the
    /// largest of them. The title has handed them to the display, which
    /// on the host is the common layout (`crate::barriers`): the copy and
    /// the draws read them there, bracketed like any of the layer's own at
    /// a submission if they are not. `None` if nothing was shown; else, in
    /// diagnostics builds, whether the frame was black.
    pub(crate) fn present(
        &self,
        shown: &crate::resource::HostTexture,
        over: &[std::sync::Arc<crate::resource::HostTexture>],
        frame: u64,
    ) -> Option<bool> {
        let _zone = tempo_tracy::zone!("present: copy and Present");
        let entered = std::time::Instant::now();
        crate::pix::present(frame);
        let texture = &shown.texture;
        // SAFETY: a live resource.
        let desc = unsafe { texture.GetDesc() };
        let Some(format) = swap_format(desc.Format) else {
            tracing::warn!(
                format = desc.Format.0,
                "present: a picture of this format cannot be presented"
            );
            return None;
        };
        // The planes laid over the first, each with the format it is read
        // in: its own as the window has it.
        let over: Vec<(&crate::resource::HostTexture, DXGI_FORMAT, u32, u32)> = over
            .iter()
            .filter_map(|plane| {
                // SAFETY: a live resource.
                let of = unsafe { plane.texture.GetDesc() };
                let Some(viewed) = swap_format(of.Format) else {
                    static ONCE: std::sync::atomic::AtomicBool =
                        std::sync::atomic::AtomicBool::new(false);
                    if !ONCE.swap(true, Ordering::Relaxed) {
                        tracing::warn!(
                            format = of.Format.0,
                            "present: a plane of this format is not shown (said once)"
                        );
                    }
                    return None;
                };
                Some((&**plane, viewed, of.Width as u32, of.Height))
            })
            .collect();
        let own = (desc.Width as u32, desc.Height);
        // A native ultrawide output (`tempo_core::NATIVE_OUTPUT`) is the window's
        // size; otherwise the run's output size (the 4K UI plane is drawn down
        // into it), or the largest plane's before the title's settings are known
        // (`output_mode::for_planes`, gamingwithhomie/larp 3bde1023c by yyc160).
        let (width, height) = tempo_core::NATIVE_OUTPUT.get().copied().unwrap_or_else(|| {
            crate::output_mode::for_planes(own, over.iter().map(|p| (p.2, p.3)))
        });
        // The first plane is copied where it has the picture's size and no
        // exposure adjustment or letterbox applies; otherwise it is drawn
        // through `planes`.
        let whole = own == (width, height)
            && !crate::planes::exposure_active()
            && crate::planes::picture_part([width, height])
                == crate::planes::Part::whole([width, height]);
        if !over.is_empty() {
            static ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !ONCE.swap(true, Ordering::Relaxed) {
                tracing::debug!(
                    first = ?own,
                    over = ?over.iter().map(|plane| (plane.2, plane.3)).collect::<Vec<_>>(),
                    picture = ?(width, height),
                    frame,
                    "present: the title presents more than one plane; the later ones are blended over the first"
                );
            }
        }
        let mut presenter = self.presenter.lock().unwrap_or_else(|e| e.into_inner());
        // DLSS frame generation has its place in a swap chain from its making
        // (`crate::streamline::generation`): chosen or let go of, the window
        // gets another.
        if !generation::fits(crate::framegen::through_streamline())
            && let Some(before) = presenter.take()
        {
            // Presents sent ahead hold back buffers until they have run.
            settle_now(WHY_SYNC);
            crate::framegen::before_new_swap_chain();
            let (width, height, format, hwnd) =
                (before.width, before.height, before.format, before.hwnd);
            // A window has one swap chain at a time.
            drop(before.swap_chain);
            match self.swap_chain(hwnd, width, height, format) {
                Ok(swap_chain) => {
                    *presenter = Some(Presenter {
                        swap_chain,
                        ..before
                    })
                }
                Err(e) => tracing::warn!(error = %e, "swap chain: not made again"),
            }
        }
        if presenter.is_none() {
            *presenter = match self.presenter(width, height, format) {
                Ok(p) => Some(p),
                Err(e) => {
                    tracing::warn!(error = %e, "swap chain: not made");
                    return None;
                }
            };
        }
        let p = presenter.as_mut()?;
        if (p.width, p.height, p.format) != (width, height, format) {
            // Presents sent ahead hold back buffers until they have run.
            settle_now(WHY_SYNC);
            crate::framegen::before_resize();
            // As many as it was made with (0).
            // SAFETY: no back buffer is held; every submission was waited for.
            let resized = unsafe {
                p.swap_chain
                    .ResizeBuffers(0, width, height, format, swap_chain_flags())
            };
            match resized {
                Ok(()) => {
                    (p.width, p.height, p.format) = (width, height, format);
                    crate::hdr::apply_swap_chain(&p.swap_chain, format);
                    tracing::info!(
                        width,
                        height,
                        format = format.0,
                        frame,
                        "swap chain: buffers made again for another size or format"
                    );
                    self.log_video_memory("right after the swap chain's buffers were made again");
                }
                Err(e) => {
                    tracing::warn!(error = %e, width, height, "swap chain: not resized");
                    return None;
                }
            }
        }
        // Frame generation shows the frame itself, behind the frames it
        // generates before it, unless the frame is read back at once.
        let read_now = crate::capture::wanted(frame) || crate::capture::listed(frame);
        let laid: Vec<crate::framegen::Over> =
            over.iter().map(|plane| (plane.0, plane.1)).collect();
        if crate::framegen::present(
            self,
            &p.swap_chain,
            shown,
            &laid,
            [own.0, own.1],
            [width, height],
            format,
            read_now,
        ) {
            let times = PresentTimes {
                entered,
                swap_present: None,
            };
            p.meter.frame(p.hwnd, [p.width, p.height], times);
            return Some(false);
        }
        // SAFETY: our swap chain, list and a live source texture.
        unsafe {
            let index = p.swap_chain.GetCurrentBackBufferIndex();
            let Ok(back) = p.swap_chain.GetBuffer::<ID3D12Resource>(index) else {
                return None;
            };
            // Sent ahead ([`late`]) unless the frame is to be
            // read back at once (a saved or listed frame): then a list of
            // its own, one whose last flight has finished or a new one.
            let mut air = 0;
            let slot = if late() && !read_now {
                let finished = FINISHED.load(Ordering::Acquire);
                air = p
                    .ahead
                    .iter()
                    .filter(|(_, flown)| *flown > finished)
                    .count() as u64;
                p.ahead
                    .iter()
                    .position(|(_, flown)| *flown <= finished)
                    .or_else(|| {
                        let list = self.new_list().ok()?;
                        list.close();
                        p.ahead.push((list, 0));
                        Some(p.ahead.len() - 1)
                    })
            } else {
                None
            };
            let copy = match slot {
                Some(i) => &p.ahead[i].0,
                None => &p.copy,
            };
            copy.reset();
            let list = &copy.list;
            // Its card time under its own name; it goes with the
            // submission made of it below (`crate::cardzones::layer`).
            crate::cardzones::layer(list, false, crate::cardzones::PRESENT_COPY);
            let reads = if whole {
                crate::barriers::ACCESS_COPY_SOURCE
            } else {
                crate::barriers::ACCESS_SHADER_RESOURCE
            };
            let (mut read, mut unread) = crate::barriers::bracket(shown, reads);
            for plane in &over {
                let (there, from) =
                    crate::barriers::bracket(plane.0, crate::barriers::ACCESS_SHADER_RESOURCE);
                read.extend(there);
                unread.extend(from);
            }
            crate::barriers::record_textures(list, &read);
            // Intel's swap chain (`crate::xefg`) takes the frame's depth, motion vectors and
            // the picture before the interface planes; the copies it reads stay with the list.
            if crate::xefg::presents() {
                let state = if whole {
                    D3D12_RESOURCE_STATE_COPY_SOURCE
                } else {
                    D3D12_RESOURCE_STATE_ALL_SHADER_RESOURCE
                };
                let picture = (texture, state, format);
                if let Some(inputs) =
                    crate::xefg::tag(list, picture, whole, [width, height], format)
                {
                    copy.hold(Box::new(inputs));
                }
            }
            // The picture: the first plane, then the others over it. With
            // planes drawn, a saved frame is read from the picture.
            let drawn = !whole || !over.is_empty();
            let mut state = D3D12_RESOURCE_STATE_PRESENT;
            let to = |state: &mut D3D12_RESOURCE_STATES, next: D3D12_RESOURCE_STATES| {
                list.ResourceBarrier(&[transition(&back, *state, next)]);
                *state = next;
            };
            if whole {
                to(&mut state, D3D12_RESOURCE_STATE_COPY_DEST);
                list.CopyResource(&back, texture);
            }
            if drawn {
                to(&mut state, D3D12_RESOURCE_STATE_RENDER_TARGET);
                // `TEMPO_PLANE_COMPOSITE=1`: the scene and one interface plane in one draw.
                let composed = !whole
                    && match &over[..] {
                        [(ui, viewed, _, _)] => crate::planes::record_composite(
                            self,
                            list,
                            &back,
                            [width, height],
                            format,
                            (texture, format),
                            (&ui.texture, *viewed),
                        ),
                        _ => false,
                    };
                if !composed {
                    if !whole {
                        crate::planes::record(
                            self,
                            list,
                            &back,
                            [width, height],
                            format,
                            texture,
                            format,
                            false,
                        );
                    }
                    for plane in &over {
                        crate::planes::record(
                            self,
                            list,
                            &back,
                            [width, height],
                            format,
                            &plane.0.texture,
                            plane.1,
                            true,
                        );
                    }
                }
            }
            let capture = crate::capture::wanted(frame)
                .then(|| {
                    if drawn {
                        to(&mut state, D3D12_RESOURCE_STATE_COPY_SOURCE);
                        crate::capture::read_back(&self.device, list, &back)
                    } else {
                        crate::capture::read_back(&self.device, list, texture)
                    }
                })
                .flatten();
            if state != D3D12_RESOURCE_STATE_COPY_DEST {
                to(&mut state, D3D12_RESOURCE_STATE_COPY_DEST);
            }
            // The layer's panel over the frame, if one shows.
            let overlay = if crate::overlay::shown() {
                crate::overlay::record(self, list, &back, format, width, height)
            } else {
                None
            };
            #[cfg(feature = "diagnostics")]
            let probe = if slot.is_some() {
                None
            } else {
                crate::capture::probe(&self.device, list, texture)
            };
            // Diagnostics: rows for the pass recorder's flash detector.
            #[cfg(feature = "diagnostics")]
            let rows = crate::passrec::rows(list, texture, frame);
            crate::barriers::record_textures(list, &unread);
            list.ResourceBarrier(&[transition(
                &back,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_PRESENT,
            )]);
            crate::cardzones::layer_close(list);
            copy.close();
            let flown = match slot {
                Some(i) => {
                    let flown = self.execute_own(copy);
                    p.ahead[i].1 = flown;
                    flown
                }
                None => {
                    self.execute(&[copy]);
                    0
                }
            };
            #[cfg(feature = "diagnostics")]
            crate::passrec::rows_sent(rows, flown);
            if let Some(panel) = overlay {
                // Until the list that copies from it has run.
                retire(panel);
            }
            if let Some((buffer, footprint)) = capture {
                crate::capture::save_read_back(frame, &buffer, &footprint);
            }
            let swap_present;
            {
                let _zone = tempo_tracy::zone!("swap chain Present");
                let called = std::time::Instant::now();
                crate::xefg::before_present();
                let (interval, flags) = present_how();
                let streamline = generation::present_guard();
                presented(p.swap_chain.Present(interval, flags));
                drop(streamline);
                swap_present = called.elapsed();
                crate::xefg::after_present();
                generation::presented();
                // bandaid: how DXGI says the frames reach the screen, asked once a logged line.
                crate::front::presented(&p.swap_chain);
                if flown != 0 {
                    present_ahead(flown, air, called.elapsed());
                }
            }
            let times = PresentTimes {
                entered,
                swap_present: Some(swap_present),
            };
            p.meter.frame(p.hwnd, [p.width, p.height], times);
            #[cfg(feature = "diagnostics")]
            return Some(probe.is_some_and(|b| crate::capture::black(&b)));
            #[cfg(not(feature = "diagnostics"))]
            Some(false)
        }
    }

    /// A swap chain for the window `hwnd`, which has none, with DLSS frame
    /// generation in it where that is chosen.
    fn swap_chain(
        &self,
        hwnd: HWND,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
    ) -> windows::core::Result<IDXGISwapChain3> {
        self.log_video_memory("right before the swap chain is made");
        generation::load(crate::framegen::through_streamline());
        // SAFETY: plain object creation for our window.
        unsafe {
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            // Presents that the screen's refresh does not hold, where the
            // system has them ([`TEARING`]).
            let mut tearing = windows::core::BOOL(0);
            let asked = factory.cast::<IDXGIFactory5>().and_then(|f| {
                f.CheckFeatureSupport(
                    DXGI_FEATURE_PRESENT_ALLOW_TEARING,
                    std::ptr::from_mut(&mut tearing).cast(),
                    std::mem::size_of::<windows::core::BOOL>() as u32,
                )
            });
            TEARING.store(asked.is_ok() && tearing.as_bool(), Ordering::Relaxed);
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                // Two, or more where DLSS generates 3x or 4x (`crate::framegen`).
                BufferCount: BUFFERS.max(crate::framegen::swap_chain_buffers()),
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                Flags: swap_chain_flags().0 as u32,
                ..Default::default()
            };
            // Intel's where XeSS frame generation is asked for (`crate::xefg`): its swap
            // chain generates and paces the frames at each present.
            let intel = crate::xefg::swap_chain(
                &factory,
                &self.device,
                &self.queues[crate::queues::GRAPHICS],
                hwnd,
                &desc,
            );
            // Else through Streamline's proxies where it is there, which
            // shows the frames DLSS generates.
            let proxied = match &intel {
                Some(_) => None,
                None => {
                    crate::streamline::swap_chain_factory(&factory).and_then(|(proxy, queue)| {
                        proxy
                            .CreateSwapChainForHwnd(&queue, hwnd, &desc, None, None)
                            .and_then(|s| s.cast::<IDXGISwapChain3>())
                            .inspect_err(|e| {
                                tracing::warn!(error = %e, "Streamline: no swap chain through it");
                            })
                            .ok()
                    })
                }
            };
            let swap_chain = match proxied {
                Some(swap_chain) => swap_chain,
                None => crate::streamline::swap_chain_of_another(match intel {
                    Some(swap_chain) => swap_chain,
                    None => factory
                        .CreateSwapChainForHwnd(
                            &self.queues[crate::queues::GRAPHICS],
                            hwnd,
                            &desc,
                            None,
                            None,
                        )?
                        .cast::<IDXGISwapChain3>()?,
                }),
            };
            crate::hdr::apply_swap_chain(&swap_chain, format);
            // DXGI's own Alt+Enter puts the swap chain into its full-screen
            // state, where a flip-model swap chain presents nothing until
            // its buffers are made again for the screen; ours follow the
            // title's picture. The layer takes the key itself
            // ([`alt_enter`]). On the factory the swap chain names as its
            // parent, which is the one whose association counts.
            let associated = swap_chain
                .GetParent::<IDXGIFactory1>()
                .and_then(|parent| parent.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER));
            if let Err(e) = associated {
                tracing::warn!(error = %e, "window: DXGI still handles Alt+Enter (its full-screen state shows nothing)");
            }
            Ok(swap_chain)
        }
    }

    fn presenter(
        &self,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
    ) -> windows::core::Result<Presenter> {
        let hwnd = match title_window() {
            Some(hwnd) => hwnd,
            None => window(width, height)?,
        };
        let swap_chain = self.swap_chain(hwnd, width, height, format)?;
        // SAFETY: a message to our window.
        unsafe {
            SHOWN_IN.store(hwnd.0 as usize, Ordering::Release);
            // `TEMPO_DISPLAY_MODE=borderless` (options.ini `display_mode`): the window starts as a borderless
            // window over its monitor, as Alt+Enter makes it; Alt+Enter switches back (larp-dilih's
            // `window_mode`; no exclusive full screen, which shows nothing with this swap chain).
            if start_borderless() {
                // Alt held (bit 29); posted, so the window's own thread switches it.
                let _ = PostMessageW(Some(hwnd), WM_SYSKEYDOWN, WPARAM(0x0D), LPARAM(1 << 29));
                tracing::info!(
                    "window: borderless at the start (TEMPO_DISPLAY_MODE; Alt+Enter switches back)"
                );
            }
            let copy = self.new_list()?;
            copy.close();
            tracing::info!(
                width,
                height,
                format = format.0,
                tearing = TEARING.load(Ordering::Relaxed),
                "swap chain: presenting to a window"
            );
            self.log_video_memory("right after the swap chain is made");
            Ok(Presenter {
                swap_chain,
                width,
                height,
                format,
                copy,
                ahead: Vec::new(),
                hwnd,
                meter: Meter::new(),
            })
        }
    }
}

/// A visible top-level window of this process: the one the title made, if
/// it made one.
fn title_window() -> Option<HWND> {
    extern "system" fn visit(hwnd: HWND, found: LPARAM) -> windows::core::BOOL {
        let mut process = 0;
        // SAFETY: a window handle from the enumeration; `found` is ours.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut process));
            if process == windows::Win32::System::Threading::GetCurrentProcessId()
                && IsWindowVisible(hwnd).as_bool()
            {
                *(found.0 as *mut Option<HWND>) = Some(hwnd);
                return false.into();
            }
        }
        true.into()
    }
    let mut found: Option<HWND> = None;
    // SAFETY: the callback only writes `found`, which outlives the call.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&raw mut found as isize)) };
    found
}

/// The window the swap chain shows the picture in; 0 before there is one.
static SHOWN_IN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Client-area dimensions (`[width, height]`) of the window the swap chain presents into.
pub(crate) fn shown_client_size() -> Option<[u32; 2]> {
    let hwnd = HWND(SHOWN_IN.load(Ordering::Acquire) as *mut _);
    if hwnd.0.is_null() {
        return None;
    }
    let mut rc = RECT::default();
    // SAFETY: plain client-rect query on the presentation window.
    if unsafe { GetClientRect(hwnd, &mut rc) }.is_err() {
        return None;
    }
    let w = (rc.right - rc.left).max(0) as u32;
    let h = (rc.bottom - rc.top).max(0) as u32;
    (w > 0 && h > 0).then_some([w, h])
}

/// The DPI of the monitor the picture's window is on, and the height of the
/// window's client area in that monitor's pixels: for the size of what the
/// layer draws over the picture (`crate::overlay`). Asked as a thread that
/// knows each monitor's DPI, whatever the process declared of itself (one
/// that declared nothing is told 96 and a client area scaled to match).
pub(crate) fn shown_dpi() -> Option<(u32, u32)> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetThreadDpiAwarenessContext(context: isize) -> isize;
    }
    #[link(name = "shcore")]
    unsafe extern "system" {
        fn GetDpiForMonitor(
            monitor: *mut std::ffi::c_void,
            kind: u32,
            x: *mut u32,
            y: *mut u32,
        ) -> i32;
    }
    /// `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`.
    const PER_MONITOR: isize = -4;
    /// `MDT_EFFECTIVE_DPI`.
    const EFFECTIVE: u32 = 0;
    let hwnd = HWND(SHOWN_IN.load(Ordering::Acquire) as *mut _);
    if hwnd.0.is_null() {
        return None;
    }
    // SAFETY: plain queries of a window of this process; the thread's
    // context is put back as it was.
    unsafe {
        let was = SetThreadDpiAwarenessContext(PER_MONITOR);
        let (mut x, mut y) = (0u32, 0u32);
        let asked = GetDpiForMonitor(
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST).0,
            EFFECTIVE,
            &mut x,
            &mut y,
        );
        let mut client = RECT::default();
        let sized = GetClientRect(hwnd, &mut client);
        if was != 0 {
            SetThreadDpiAwarenessContext(was);
        }
        (asked >= 0 && y > 0 && sized.is_ok() && client.bottom > client.top)
            .then(|| (y, (client.bottom - client.top) as u32))
    }
}

/// The result of a swap chain's Present: one other than plain success is
/// said once for each result, since a swap chain that shows nothing says
/// why only there.
pub(crate) fn presented(result: windows::core::HRESULT) {
    crate::overlay::perf::presented();
    if result.0 == 0 {
        return;
    }
    static SAID: Mutex<Vec<i32>> = Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if !said.contains(&result.0) {
        said.push(result.0);
        tracing::warn!(
            result = format_args!("{:#010x}", result.0 as u32),
            message = %result.message(),
            "swap chain: Present did not plainly succeed (said once per result)"
        );
    }
}

/// What a list notes as its last use of a texture for every use that
/// reads it ([`use_class`]): by shaders through a view (both shader read
/// states), by a depth view that writes no plane (the depth read state),
/// as a copy's or resolve's source. One for every read: a depth texture
/// one draw tests and another's shaders read is used the same way by
/// both.
pub(crate) const TEXTURE_READ: u32 = 0x20 | 0x40 | 0x80;

/// A use that needs legacy state `state` as a list notes it
/// (`HostList::uses`): the state for one that writes the texture,
/// [`TEXTURE_READ`] for one that reads it.
pub(crate) fn use_class(state: u32) -> u32 {
    if state & WRITE_STATES != 0 {
        state
    } else {
        TEXTURE_READ
    }
}

/// `state` without the bits a host texture's flags `flags` forbid: the
/// console lets the title name states its own resources allow (unordered
/// access on a depth target, whose host copy cannot have both).
pub(crate) fn legal_for(flags: u32, state: u32) -> u32 {
    // (flag, set or clear forbids, state bits): render target, unordered
    // access, depth, denied shader resource.
    const FORBIDDEN: [(u32, bool, u32); 4] = [
        (0x1, false, 0x4),
        (0x4, false, 0x8),
        (0x2, false, 0x10 | 0x20),
        (0x8, true, 0x40 | 0x80),
    ];
    FORBIDDEN
        .iter()
        .filter(|&&(flag, deny, _)| (flags & flag != 0) == deny)
        .fold(state, |s, &(_, _, bits)| s & !bits)
}

impl Host {
    /// The card's memory as the system accounts it to this process, in
    /// bytes: the budget and the use of the card's own memory, then of the
    /// PC's memory shared with the card (where the system moves what does
    /// not fit on the card).
    pub(crate) fn video_memory(&self) -> Option<[u64; 4]> {
        let adapter = self.adapter.as_ref()?;
        let mut own = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        let mut shared = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: plain queries that fill our structures.
        unsafe {
            adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut own)
                .ok()?;
            adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, &mut shared)
                .ok()?;
        }
        // The card's budget moved by 256 MB or more since the last look:
        // said at once, with what was in use at the last look, so the log
        // has the moment. (It fell from 11,242 MB to some 10,300 MB with
        // the first world frame in seven runs, and the memory line,
        // seconds later, was the first to show it. We reserve nothing
        // and make the swap chain once, at the start.)
        static LAST: [std::sync::atomic::AtomicU64; 3] =
            [const { std::sync::atomic::AtomicU64::new(0) }; 3];
        let now = [own.Budget, own.CurrentUsage, shared.CurrentUsage];
        let last = [0, 1, 2].map(|i| LAST[i].swap(now[i], Ordering::Relaxed));
        if last[0] != 0 && last[0].abs_diff(own.Budget) >= (256u64 << 20) {
            tracing::debug!(
                "card memory: the system changed its budget from {} MB to {} MB (frame {}); at the last look {} MB of \
                 the card's and {} MB of the PC's shared memory were in use",
                last[0] >> 20,
                own.Budget >> 20,
                crate::frame::current(),
                last[1] >> 20,
                last[2] >> 20
            );
            self.log_video_memory("right after that change");
        }
        Some([
            own.Budget,
            own.CurrentUsage,
            shared.Budget,
            shared.CurrentUsage,
        ])
    }

    /// A discrete NVIDIA card (`crate::nvapi`'s CPU-visible video memory, `TEMPO_CVV=1`).
    pub(crate) fn is_discrete_nvidia(&self) -> bool {
        self.adapter
            .as_ref()
            // SAFETY: a plain query.
            .and_then(|a| unsafe { a.GetDesc1() }.ok())
            .is_some_and(|d| d.VendorId == 0x10de && d.DedicatedVideoMemory > 0)
    }

    /// Both of the system's memory groups for this process, in bytes: for
    /// the card's own memory and then for the PC's memory shared with the
    /// card, the budget, the use, what could still be reserved and what
    /// is reserved (the layer reserves none).
    pub(crate) fn video_memory_groups(&self) -> Option<[[u64; 4]; 2]> {
        let adapter = self.adapter.as_ref()?;
        let mut own = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        let mut shared = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: plain queries that fill our structures.
        unsafe {
            adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut own)
                .ok()?;
            adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, &mut shared)
                .ok()?;
        }
        let all = |m: &DXGI_QUERY_VIDEO_MEMORY_INFO| {
            [
                m.Budget,
                m.CurrentUsage,
                m.AvailableForReservation,
                m.CurrentReservation,
            ]
        };
        Some([all(&own), all(&shared)])
    }

    /// Logs [`Self::video_memory_groups`], with `when` it is said.
    pub(crate) fn log_video_memory(&self, when: &str) {
        let Some([own, shared]) = self.video_memory_groups() else {
            return;
        };
        tracing::debug!(
            "video memory as the system counts it, {}: the card's own: budget {} MB, in use {} MB, {} MB could still be \
             reserved, {} MB reserved; the PC's shared with the card: budget {} MB, in use {} MB, {} MB could still be \
             reserved, {} MB reserved",
            when,
            own[0] >> 20,
            own[1] >> 20,
            own[2] >> 20,
            own[3] >> 20,
            shared[0] >> 20,
            shared[1] >> 20,
            shared[2] >> 20,
            shared[3] >> 20
        );
    }

    /// A buffer in system memory that the CPU maps (write-back, so reading
    /// it is fast too) and shaders read and write: for host copies of title
    /// memory that shaders write, which upload memory cannot be. Starts in
    /// the common state (buffers move out of it implicitly).
    /// [`Host::shared_buffer`] for a taker that writes every byte it later
    /// reads: a piece of a heap of ours (`crate::heaps`), not zeroed; a
    /// committed one where none can be placed.
    #[track_caller]
    pub(crate) fn shared_scratch(
        &self,
        pool: Pool,
        size: u64,
    ) -> Option<(ID3D12Resource, *mut u8)> {
        if let Some(buffer) = crate::heaps::buffer(
            &self.device,
            crate::heaps::Kind::Shared,
            pool,
            size,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ) {
            let mut data = std::ptr::null_mut();
            // SAFETY: a live buffer in memory the CPU maps, mapped whole.
            if unsafe { buffer.Map(0, None, Some(&mut data)) }.is_ok() {
                return Some((buffer, data.cast()));
            }
        }
        self.shared_buffer(pool, size)
    }

    /// A buffer in system memory the CPU maps and shaders read and write,
    /// counted in `pool` (`crate::hostmem`); committed, so zeroed.
    #[track_caller]
    pub(crate) fn shared_buffer(&self, pool: Pool, size: u64) -> Option<(ID3D12Resource, *mut u8)> {
        crate::made::at("shared buffer", size);
        MADE[2].fetch_add(1, Ordering::Relaxed);
        MADE[3].fetch_add(size, Ordering::Relaxed);
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size.max(1),
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let mut buffer: Option<ID3D12Resource> = None;
        let mut data = std::ptr::null_mut();
        // SAFETY: plain creation and mapping of a CPU-visible buffer.
        let made = unsafe {
            self.device
                .par_made(2)
                .CreateCommittedResource(
                    &heap,
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut buffer,
                )
                .and_then(|()| {
                    let b = buffer.as_ref().ok_or_else(windows::core::Error::empty)?;
                    b.Map(0, None, Some(&mut data))
                })
        };
        match made {
            Ok(()) => Some((
                buffer.inspect(|b| {
                    crate::hostmem::committed(pool, &heap, b);
                    crate::residency::set_resource(
                        &self.device,
                        b,
                        crate::residency::Priority::Low,
                    );
                    note_buffer("shared", b, size);
                })?,
                data.cast(),
            )),
            Err(e) => {
                tracing::warn!(error = %e, size, "host buffers: no shared buffer");
                None
            }
        }
    }

    /// A buffer in the card's memory that the CPU maps (write-combined, over
    /// the bus: the CPU should write it and not read it) and shaders read,
    /// if the host has such heaps (`GPUUploadHeapSupported`; a large BAR).
    /// Starts in the common state. Counted in `pool` (`crate::hostmem`).
    pub(crate) fn card_mapped_buffer(
        &self,
        pool: Pool,
        size: u64,
    ) -> Option<(ID3D12Resource, *mut u8)> {
        self.card_mapped_buffer_as(pool, size, false)
    }

    /// [`Host::card_mapped_buffer`], with `uav` one shaders may also write
    /// (unordered access). Uses `D3D12_HEAP_TYPE_GPU_UPLOAD` when advertised,
    /// or opt-in NVAPI CPU-visible VRAM (`nvapi_cvv = on` / `TEMPO_CVV=1`) on
    /// discrete NVIDIA cards whose BAR1 exceeds 256 MiB (e.g. RTX 20 Turing
    /// with expanded BAR1 or Windows 10 / pre-24H2 RTX 30/40/50 with ReBAR).
    pub(crate) fn card_mapped_buffer_as(
        &self,
        pool: Pool,
        size: u64,
        uav: bool,
    ) -> Option<(ID3D12Resource, *mut u8)> {
        #[derive(Clone, Copy)]
        enum Kind {
            GpuUpload,
            Cvv,
        }
        static KIND: OnceLock<Option<Kind>> = OnceLock::new();
        let kind = (*KIND.get_or_init(|| {
            let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
            // SAFETY: a plain query into a struct of its size.
            let asked = unsafe {
                self.device.CheckFeatureSupport(
                    D3D12_FEATURE_D3D12_OPTIONS16,
                    (&raw mut options).cast(),
                    size_of_val(&options) as u32,
                )
            };
            if asked.is_ok() && options.GPUUploadHeapSupported.as_bool() {
                tracing::info!(
                    supported = true,
                    way = "GPU_UPLOAD",
                    "card memory the CPU maps"
                );
                crate::nvapi::note_status("D3D12 GPU_UPLOAD already active (CVV not needed)");
                Some(Kind::GpuUpload)
            } else if self.is_discrete_nvidia()
                && let Some(total) = crate::nvapi::cpu_visible_vidmem(&self.device)
            {
                if crate::nvapi::has_expanded_bar(total) {
                    let mib = total >> 20;
                    tracing::info!(
                        supported = true,
                        way = "NVAPI CVV",
                        cvv_mib = mib,
                        "card memory the CPU maps"
                    );
                    crate::nvapi::note_status(format!("active: NVAPI CVV ({mib} MiB BAR1)"));
                    Some(Kind::Cvv)
                } else {
                    let mib = total >> 20;
                    tracing::info!(
                        supported = false,
                        cvv_mib = mib,
                        "card memory the CPU maps (NVAPI CVV is not larger than 256 MiB)"
                    );
                    crate::nvapi::note_status(format!(
                        "inactive: BAR1 only {mib} MiB (needs > 256 MiB)"
                    ));
                    None
                }
            } else {
                tracing::info!(supported = false, "card memory the CPU maps");
                crate::nvapi::note_status("off or unavailable");
                None
            }
        }))?;
        let reported_heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_GPU_UPLOAD,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size.max(1),
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: if uav {
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS
            } else {
                D3D12_RESOURCE_FLAG_NONE
            },
            ..Default::default()
        };
        // Keep `placed_heap` declared before `buffer` so on any error path `buffer` drops first.
        let mut placed_heap: Option<ID3D12Heap> = None;
        let mut buffer: Option<ID3D12Resource> = None;
        let mut data = std::ptr::null_mut();
        // SAFETY: plain creation and mapping of a CPU-visible buffer.
        let made = unsafe {
            let created = match kind {
                Kind::GpuUpload => self.device.par_made(2).CreateCommittedResource(
                    &reported_heap,
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut buffer,
                ),
                Kind::Cvv => {
                    let heap = crate::nvapi::create_cpu_visible_heap(&self.device, size);
                    match heap {
                        Ok(heap) => {
                            let r = self.device.CreatePlacedResource(
                                &heap,
                                0,
                                &desc,
                                D3D12_RESOURCE_STATE_COMMON,
                                None,
                                &mut buffer,
                            );
                            placed_heap = Some(heap);
                            r
                        }
                        Err(e) => Err(e),
                    }
                }
            };
            created.and_then(|()| {
                let b = buffer.as_ref().ok_or_else(windows::core::Error::empty)?;
                if let Some(heap) = &placed_heap {
                    // Keep the NVAPI CVV heap alive at least as long as its placed buffer.
                    const CVV_HEAP_KEY: windows::core::GUID =
                        windows::core::GUID::from_u128(0x4f78_1c83_9b0a_4d62_a3f1_28e9_6c0d_5a11);
                    b.SetPrivateDataInterface(&CVV_HEAP_KEY, heap)?;
                }
                b.Map(0, None, Some(&mut data))
            })
        };
        match made {
            Ok(()) => Some((
                buffer.inspect(|b| {
                    crate::hostmem::committed(pool, &reported_heap, b);
                    crate::residency::set_resource(
                        &self.device,
                        b,
                        crate::residency::Priority::Elevated,
                    );
                    note_buffer("mapped in the card's memory", b, size);
                })?,
                data.cast(),
            )),
            Err(e) => {
                tracing::warn!(error = %e, size, "host buffers: no buffer in the card's memory that the CPU maps");
                None
            }
        }
    }

    /// A device-local buffer shaders may write (unordered access) and indirect
    /// execution may read, starting in the common state, counted in `pool`
    /// (`crate::hostmem`).
    #[track_caller]
    pub(crate) fn uav_buffer(&self, pool: Pool, size: u64) -> Option<ID3D12Resource> {
        // bandaid (`TEMPO_PAR_WAITS`): a card buffer made inside the heap pass, timed (`descriptor::host::pass_split`).
        let _in_pass = crate::descriptor::host::PassCopy::begin();
        crate::made::at("card buffer", size);
        MADE[4].fetch_add(1, Ordering::Relaxed);
        MADE[5].fetch_add(size, Ordering::Relaxed);
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size.max(1),
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let mut buffer: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a device-local buffer.
        let made = unsafe {
            self.device.par_made(2).CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut buffer,
            )
        };
        match made {
            Ok(()) => buffer.inspect(|b| {
                crate::hostmem::committed(pool, &heap, b);
                crate::residency::set_resource(
                    &self.device,
                    b,
                    crate::residency::Priority::Elevated,
                );
                note_buffer("unordered access", b, size);
            }),
            Err(e) => {
                tracing::warn!(error = %e, size, "host buffers: no unordered-access buffer");
                None
            }
        }
    }

    /// Title memory synchronized with enhanced barriers. Creating the buffer
    /// with an initial layout keeps copies and shader accesses in the same
    /// barrier model, including when a copy destination becomes a source in
    /// one ExecuteCommandLists scope. Placed at `placement`'s heap and
    /// offset if given, else committed.
    // From LarpCity c2821e4 (GPL-3.0-or-later).
    #[track_caller]
    pub(crate) fn owned_title_buffer(
        &self,
        size: u64,
        placement: Option<(&ID3D12Heap, u64)>,
    ) -> Option<ID3D12Resource> {
        let device = self.device.cast::<ID3D12Device10>().ok()?;
        let desc = D3D12_RESOURCE_DESC1 {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size.max(1),
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let mut buffer: Option<ID3D12Resource> = None;
        // SAFETY: a plain buffer, with a live heap for a placed allocation.
        let made = unsafe {
            if let Some((heap, offset)) = placement {
                device.CreatePlacedResource2(
                    heap,
                    offset,
                    &desc,
                    D3D12_BARRIER_LAYOUT_UNDEFINED,
                    None,
                    None,
                    &mut buffer,
                )
            } else {
                crate::made::at("card buffer", size);
                MADE[4].fetch_add(1, Ordering::Relaxed);
                MADE[5].fetch_add(size, Ordering::Relaxed);
                let heap = D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_DEFAULT,
                    ..Default::default()
                };
                device
                    .CreateCommittedResource3(
                        &heap,
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_BARRIER_LAYOUT_UNDEFINED,
                        None,
                        None,
                        None,
                        &mut buffer,
                    )
                    .map(|()| {
                        if let Some(buffer) = &buffer {
                            crate::hostmem::committed(Pool::Copies, &heap, buffer);
                            crate::residency::set_resource(
                                &self.device,
                                buffer,
                                crate::residency::Priority::Elevated,
                            );
                            note_buffer("unordered access", buffer, size);
                        }
                    })
            }
        };
        match made {
            Ok(()) => buffer,
            Err(error) => {
                tracing::warn!(%error, size, placed = placement.is_some(), "host buffers: no GPU-owned title buffer");
                None
            }
        }
    }

    /// A buffer as [`Host::uav_buffer`]'s of `size` bytes (a multiple of
    /// 64 KiB) placed over the whole of a heap of its own in the card's
    /// memory, with the heap: the buffer's bytes are the heap's, so a
    /// further buffer placed in the heap shows the same bytes from another
    /// first byte ([`Host::uav_buffer_from`]). Zeroed, as a committed buffer
    /// is: the heap is new and made zeroed. The heap is counted in `pool`
    /// (`crate::hostmem`).
    #[track_caller]
    /// (bandaid: `lead`, from larp-homie a582c51 by smacket-dev: the buffer is placed at byte `lead`, a multiple
    /// of 64 KiB, of a heap of `lead + size` bytes, so a buffer can also be placed below it.)
    pub(crate) fn uav_buffer_in_heap(
        &self,
        pool: Pool,
        size: u64,
        lead: u64,
    ) -> Option<(ID3D12Resource, ID3D12Heap)> {
        crate::made::at("card buffer", size);
        MADE[4].fetch_add(1, Ordering::Relaxed);
        MADE[5].fetch_add(size, Ordering::Relaxed);
        // bandaid, `TEMPO_FEED_HEAP=system` (a measuring switch, off by default): the fed heap's buffer is
        // made in the PC's memory (a custom heap: write-back pages, pool L0, the kind a heap opened from
        // an address is) and not in the card's, everything else as it is. It measures what the card's
        // reads and writes of that buffer cost over the bus, before anything is built that would let the
        // card read title memory in place.
        let system = pool == Pool::FedHeap && {
            static ON: OnceLock<bool> = OnceLock::new();
            *ON.get_or_init(|| std::env::var("TEMPO_FEED_HEAP").is_ok_and(|v| v.trim() == "system"))
        };
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: lead.saturating_add(size).max(1),
            Properties: if system {
                D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_CUSTOM,
                    CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
                    MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
                    ..Default::default()
                }
            } else {
                D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_DEFAULT,
                    ..Default::default()
                }
            },
            Alignment: 0,
            Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
        };
        let mut heap: Option<ID3D12Heap> = None;
        // SAFETY: plain creation.
        let made = unsafe { self.device.par_made(5).CreateHeap(&desc, &mut heap) };
        if system {
            match &made {
                Ok(()) => tracing::info!(
                    size,
                    "the fed graphics heap: its buffer's heap is made in the PC's memory (custom heap, write-back pages, pool L0; TEMPO_FEED_HEAP=system)"
                ),
                Err(e) => {
                    tracing::error!(error = %e, size, "the fed graphics heap: the host refused a heap in the PC's memory (custom heap, write-back pages, pool L0; TEMPO_FEED_HEAP=system)")
                }
            }
        }
        let heap = match made.ok().and(heap) {
            Some(heap) => heap,
            None => {
                tracing::warn!(
                    size,
                    "host buffers: no heap in the card's memory for an unordered-access buffer"
                );
                return None;
            }
        };
        crate::hostmem::heap(pool, &heap);
        crate::residency::set_heap(&self.device, &heap, crate::residency::Priority::Elevated);
        let buffer = self.uav_buffer_from(&heap, lead, size)?;
        note_buffer("unordered access, over a heap of its own", &buffer, size);
        Some((buffer, heap))
    }

    /// [`Host::uav_buffer_in_heap`], in card memory the CPU maps (a `GPU_UPLOAD` heap, which the host has with
    /// a large BAR: `GPUUploadHeapSupported`), with the buffer's bytes mapped for the run: written from the
    /// CPU where they lie (write-combined: never read), with no upload memory and no copy between. `None`
    /// where the host has no such heaps, or refuses the heap or the mapping.
    ///
    /// larp-more-better (`crates/larp-gpu/src/host.rs`, `uav_buffer_in_gpu_upload_heap`), a fork of
    /// larp-frontier.
    #[track_caller]
    pub(crate) fn uav_buffer_in_mapped_heap(
        &self,
        pool: Pool,
        size: u64,
        lead: u64,
    ) -> Option<(ID3D12Resource, ID3D12Heap, *mut u8)> {
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
        // SAFETY: a plain query into a struct of its size.
        let asked = unsafe {
            self.device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS16,
                (&raw mut options).cast(),
                size_of_val(&options) as u32,
            )
        };
        if asked.is_err() || !options.GPUUploadHeapSupported.as_bool() {
            return None;
        }
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: lead.saturating_add(size).max(1),
            Properties: D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_GPU_UPLOAD,
                ..Default::default()
            },
            Alignment: 0,
            Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
        };
        let mut heap: Option<ID3D12Heap> = None;
        // SAFETY: plain creation.
        let made = unsafe { self.device.par_made(5).CreateHeap(&desc, &mut heap) };
        let heap = match made.ok().and(heap) {
            Some(heap) => heap,
            None => {
                tracing::warn!(
                    size,
                    "host buffers: no heap in card memory the CPU maps for an unordered-access buffer"
                );
                return None;
            }
        };
        let buffer = self.uav_buffer_from(&heap, lead, size)?;
        let nothing_read = D3D12_RANGE { Begin: 0, End: 0 };
        let mut data = std::ptr::null_mut();
        // SAFETY: a live buffer in a heap the CPU maps; it stays mapped while it lives.
        let mapped = unsafe { buffer.Map(0, Some(&nothing_read), Some(&mut data)) };
        if mapped.is_err() || data.is_null() {
            tracing::warn!(
                size,
                "host buffers: an unordered-access buffer in card memory the CPU maps could not be mapped"
            );
            return None;
        }
        crate::made::at("card buffer", size);
        MADE[4].fetch_add(1, Ordering::Relaxed);
        MADE[5].fetch_add(size, Ordering::Relaxed);
        crate::hostmem::heap(pool, &heap);
        crate::residency::set_heap(&self.device, &heap, crate::residency::Priority::Elevated);
        note_buffer(
            "unordered access, over a heap of its own the CPU maps",
            &buffer,
            size,
        );
        Some((buffer, heap, data.cast()))
    }

    /// A buffer as [`Host::uav_buffer`]'s of `size` bytes placed at byte
    /// `from` (a multiple of 64 KiB) of `heap`, a heap of
    /// [`Host::uav_buffer_in_heap`]'s: it takes no memory of its own and
    /// shows the heap's bytes from `from` on.
    pub(crate) fn uav_buffer_from(
        &self,
        heap: &ID3D12Heap,
        from: u64,
        size: u64,
    ) -> Option<ID3D12Resource> {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size.max(1),
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let mut buffer: Option<ID3D12Resource> = None;
        // SAFETY: plain creation in a live heap.
        let made = unsafe {
            self.device.par_made(3).CreatePlacedResource(
                heap,
                from,
                &desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut buffer,
            )
        };
        match made {
            Ok(()) => buffer,
            Err(e) => {
                tracing::warn!(error = %e, from, size, "host buffers: no unordered-access buffer placed in its heap");
                None
            }
        }
    }
}

/// For adapters without device-removed data (the software one): the last
/// commands each list of the failed submission noted (with
/// `TEMPO_D3D12_DRED`).
fn last_notes(runs: &[&HostList]) -> String {
    let mut text = String::new();
    for (i, r) in runs.iter().enumerate() {
        let notes = r.notes.lock().unwrap_or_else(|e| e.into_inner());
        for (n, _) in notes.iter().rev().take(6).rev() {
            text.push_str(&format!(
                "; list {i} of {}, of its {}: {n}",
                runs.len(),
                notes.len()
            ));
        }
    }
    text
}

/// Where the faulting address `va` lies against a range `(start, bytes)` a
/// command reads.
fn fault_in(va: u64, (start, bytes): (u64, u64)) -> String {
    let end = start + bytes;
    if va < start {
        format!(" (fault {:#x} below its source)", start - va)
    } else if va < end {
        format!(" (fault at source +{:#x})", va - start)
    } else {
        format!(" (fault {:#x} past its source's end)", va - end)
    }
}

/// The commands that may have been running where a list stopped at
/// command `done`: those between the barriers around it (work between
/// barriers overlaps on the GPU), by kind, and what the markers just
/// before them say (`HostList::note_op`, `HostList::note_program`: with
/// device-removed data on).
fn in_flight(
    history: &[D3D12_AUTO_BREADCRUMB_OP],
    markers: &[(u32, String)],
    done: usize,
) -> String {
    let barrier = |op: &D3D12_AUTO_BREADCRUMB_OP| *op == D3D12_AUTO_BREADCRUMB_OP_RESOURCEBARRIER;
    let from = history[..done]
        .iter()
        .rposition(barrier)
        .map_or(0, |b| b + 1);
    let to = history[done..]
        .iter()
        .position(barrier)
        .map_or(history.len(), |b| (done + b).max(done + 1));
    let mut text = format!(", commands {from}..{to} between its barriers:");
    let mut shown = 0;
    // From just before the command the GPU had not finished: the first
    // twelve after the barrier named draws long done when a list of 79
    // mesh draws stopped at its 45th.
    for i in from.max(done.saturating_sub(4))..to {
        let op = history[i];
        if op == D3D12_AUTO_BREADCRUMB_OP_SETMARKER || shown == 12 {
            continue;
        }
        shown += 1;
        let marker = i
            .checked_sub(1)
            .filter(|&m| history[m] == D3D12_AUTO_BREADCRUMB_OP_SETMARKER)
            .and_then(|m| markers.iter().find(|(at, _)| *at as usize == m))
            .map_or("no marker", |(_, s)| s.as_str());
        text.push_str(&format!("; command {i} (op {}): {marker}", op.0));
    }
    text
}

pub(crate) fn transition(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: a borrowed pointer; the barrier never releases it.
                pResource: unsafe { std::mem::transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

/// What the input side (`tempo-hle` gameinput's mouse and keyboard) does
/// with a window message: `Some(result)` when it handled it (the procedure
/// returns that), `None` to go on. (As upstream tempo has it.)
pub type WindowInput =
    fn(hwnd: *mut std::ffi::c_void, message: u32, wparam: usize, lparam: isize) -> Option<isize>;

static WINDOW_INPUT: std::sync::OnceLock<WindowInput> = std::sync::OnceLock::new();

/// Sets the input side's handler of window messages, once.
pub fn on_window_input(f: WindowInput) {
    let _ = WINDOW_INPUT.set(f);
}

/// For the procedure of a window (the title's, through `tempo-hle`, or
/// ours), after [`alt_enter`]: what the input side made of `message`.
pub fn window_input(
    hwnd: *mut std::ffi::c_void,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> Option<isize> {
    WINDOW_INPUT
        .get()
        .and_then(|f| f(hwnd, message, wparam, lparam))
}

/// A window of the given client size, owned by its own message thread.
fn window(width: u32, height: u32) -> windows::core::Result<HWND> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("tempo-window".into())
        .spawn(move || {
            let made = make_window(width, height);
            let ok = made.is_ok();
            let _ = sender.send(made.map(|h| h.0 as usize));
            if ok {
                pump();
            }
        })
        .map_err(|_| windows::core::Error::empty())?;
    let hwnd = receiver
        .recv()
        .map_err(|_| windows::core::Error::empty())??;
    Ok(HWND(hwnd as *mut _))
}

extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if alt_enter(hwnd.0, message, wparam.0, lparam.0) {
        return LRESULT(0);
    }
    if let Some(handled) = window_input(hwnd.0, message, wparam.0, lparam.0) {
        return LRESULT(handled);
    }
    // SAFETY: the default handling for our window.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// Dresses a window the picture is shown in as tempo's: its title bar dark
/// while the system's apps are (Settings, Personalisation, Colours), and
/// tempo's icon (the executable's first). Called as the window is made and
/// again when the system's colours change (`WM_SETTINGCHANGE`), from the
/// window's thread. `hwnd` is the window's handle, as a number.
pub fn dress_window(hwnd: usize) {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXICON,
        SM_CXSMICON, SendMessageW, WM_SETICON,
    };
    if hwnd == 0 {
        return;
    }
    let hwnd = hwnd as *mut std::ffi::c_void;
    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let value: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
    let mut light: u32 = 1;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: NUL-terminated names and a DWORD to fill, its size given.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut light).cast(),
            &mut size,
        )
    };
    let dark: i32 = i32::from(read == 0 && light == 0);
    // SAFETY: a window of this process and a BOOL of the attribute's size.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&raw const dark).cast(),
            size_of::<i32>() as u32,
        );
    }
    // The icons, once: the executable's first icon resource at the
    // system's two sizes.
    static ICONS: std::sync::OnceLock<(usize, usize)> = std::sync::OnceLock::new();
    let (big, small) = *ICONS.get_or_init(|| {
        // SAFETY: this executable's module and its icon resource 1 (none: null).
        unsafe {
            let module = GetModuleHandleW(std::ptr::null());
            let load = |metric| {
                let side = GetSystemMetrics(metric);
                LoadImageW(module, 1 as _, IMAGE_ICON, side, side, LR_DEFAULTCOLOR) as usize
            };
            (load(SM_CXICON), load(SM_CXSMICON))
        }
    });
    for (which, icon) in [(ICON_BIG, big), (ICON_SMALL, small)] {
        if icon != 0 {
            // SAFETY: a window of this process and an icon that lives as long as it.
            unsafe { SendMessageW(hwnd, WM_SETICON, which as usize, icon as isize) };
        }
    }
}

/// For the procedure of a window (the title's, through `tempo-hle`, or
/// ours), before anything else sees `message`: true if it is Alt+Enter in
/// the window the picture is shown in, which then goes no further. The key
/// switches that window between how it was and a borderless window over
/// its monitor ([`switch_borderless`]). The swap chain is not touched: its
/// buffers keep the title's size and stretch to the window, as they do to
/// a window of any size, so neither the copy into them nor frame
/// generation (made for the picture's size) is told anything.
pub fn alt_enter(hwnd: *mut std::ffi::c_void, message: u32, wparam: usize, lparam: isize) -> bool {
    // Alt held: bit 29 of the key's flags.
    const ALT: isize = 1 << 29;
    // The key was already down: a repeat.
    const REPEAT: isize = 1 << 30;
    const VK_RETURN: usize = 0x0D;
    let enter = match message {
        WM_SYSKEYDOWN => wparam == VK_RETURN,
        // The character the key makes, which the default procedure would
        // turn into the window menu's key.
        WM_SYSCHAR => wparam == usize::from(b'\r'),
        _ => false,
    };
    if !enter || lparam & ALT == 0 || hwnd as usize != SHOWN_IN.load(Ordering::Acquire) {
        return false;
    }
    if message == WM_SYSKEYDOWN && lparam & REPEAT == 0 {
        switch_borderless(HWND(hwnd));
    }
    true
}

/// Whether `TEMPO_DISPLAY_MODE` asks for a borderless window at the start
/// (`fullscreen` and `exclusive` are taken as borderless: exclusive full
/// screen shows nothing with this flip-model swap chain).
fn start_borderless() -> bool {
    let mode = std::env::var("TEMPO_DISPLAY_MODE")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    matches!(
        mode.as_str(),
        "borderless"
            | "borderless-fullscreen"
            | "borderless_fullscreen"
            | "fullscreen"
            | "exclusive"
    )
}

/// How a window was before [`switch_borderless`] made it cover its monitor.
struct Windowed {
    hwnd: usize,
    style: isize,
    ex_style: isize,
    placement: WINDOWPLACEMENT,
}

// SAFETY: a window's handle as a number and plain values.
unsafe impl Send for Windowed {}

static WINDOWED: Mutex<Option<Windowed>> = Mutex::new(None);

/// Makes `hwnd` a borderless window over the monitor it is on, or, if it
/// is one, puts back its frame, place and size. On the window's thread.
fn switch_borderless(hwnd: HWND) {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    // Not held while the window is moved: that sends it messages.
    let was = WINDOWED.lock().unwrap_or_else(|e| e.into_inner()).take();
    // SAFETY: our caller's window, on its own thread; plain calls on it.
    unsafe {
        if let Some(was) = was.filter(|w| w.hwnd == hwnd.0 as usize) {
            SetWindowLongPtrW(hwnd, GWL_STYLE, was.style);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, was.ex_style);
            let _ = SetWindowPlacement(hwnd, &was.placement);
            // The frame put back is drawn.
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
            );
            tracing::debug!("Alt+Enter: the window is back as it was");
            return;
        }
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetWindowPlacement(hwnd, &mut placement).is_err()
            || !GetMonitorInfoW(
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            )
            .as_bool()
        {
            tracing::warn!(
                "Alt+Enter: the window's place or its monitor is not known; the window stays as it is"
            );
            return;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let frame = WS_OVERLAPPEDWINDOW.0 as isize;
        let edges = (WS_EX_DLGMODALFRAME | WS_EX_WINDOWEDGE | WS_EX_CLIENTEDGE | WS_EX_STATICEDGE).0
            as isize;
        SetWindowLongPtrW(hwnd, GWL_STYLE, style & !frame);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style & !edges);
        let m = monitor.rcMonitor;
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            m.left,
            m.top,
            m.right - m.left,
            m.bottom - m.top,
            SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
        );
        *WINDOWED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Windowed {
            hwnd: hwnd.0 as usize,
            style,
            ex_style,
            placement,
        });
        tracing::debug!(
            left = m.left,
            top = m.top,
            width = m.right - m.left,
            height = m.bottom - m.top,
            "Alt+Enter: the window covers its monitor, without a frame"
        );
    }
}

/// The client size of a window for a picture of `client`, whose frame adds
/// `frame`, inside a work area of `work`: as it is where it fits, else made
/// smaller with its shape kept.
fn fit_window(client: (u32, u32), frame: (i32, i32), work: (i32, i32)) -> (u32, u32) {
    let room = (
        (work.0 - frame.0).max(1) as f64,
        (work.1 - frame.1).max(1) as f64,
    );
    let (w, h) = (f64::from(client.0.max(1)), f64::from(client.1.max(1)));
    let scale = (room.0 / w).min(room.1 / h);
    if scale >= 1.0 || work.0 <= 0 || work.1 <= 0 {
        return client;
    }
    (
        ((w * scale).floor() as u32).max(1),
        ((h * scale).floor() as u32).max(1),
    )
}

/// The display `TEMPO_MONITOR` names by its Windows number (2 is `\\.\DISPLAY2`, as Settings > Display numbers
/// them), if it is connected; `main`, unset or one not connected is none (the main display).
fn chosen_monitor() -> Option<windows::Win32::Graphics::Gdi::MONITORINFO> {
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
    };
    let wanted = std::env::var("TEMPO_MONITOR")
        .ok()?
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|n| *n > 0)?;
    unsafe extern "system" fn each(
        m: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> windows::core::BOOL {
        // SAFETY: `data` is the Vec below, alive for the enumeration.
        let found = unsafe { &mut *(data.0 as *mut Vec<MONITORINFOEXW>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: a MONITORINFOEXW with its size set.
        if unsafe { GetMonitorInfoW(m, (&raw mut info).cast()) }.as_bool() {
            found.push(info);
        }
        true.into()
    }
    let mut found: Vec<MONITORINFOEXW> = Vec::new();
    // SAFETY: the callback only writes into `found`.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut found as isize)) };
    let name = |i: &MONITORINFOEXW| {
        let n = i
            .szDevice
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(i.szDevice.len());
        String::from_utf16_lossy(&i.szDevice[..n])
    };
    let hit = found
        .iter()
        .find(|i| name(i).eq_ignore_ascii_case(&format!(r"\\.\DISPLAY{wanted}")));
    match hit {
        Some(i) => {
            let r = i.monitorInfo.rcMonitor;
            tracing::info!(
                monitor = wanted,
                width = r.right - r.left,
                height = r.bottom - r.top,
                "window: on the display TEMPO_MONITOR names"
            );
            Some(i.monitorInfo)
        }
        None => {
            let names = found.iter().map(name).collect::<Vec<_>>().join(", ");
            tracing::warn!(
                monitor = wanted,
                connected = names,
                "window: TEMPO_MONITOR names no connected display; the main one is used"
            );
            None
        }
    }
}

fn make_window(width: u32, height: u32) -> windows::core::Result<HWND> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    };
    const CLASS: PCWSTR = w!("tempo");
    // SAFETY: registers our class once and creates a window of it.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassExW(&class);
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        AdjustWindowRect(&mut rect, WS_OVERLAPPEDWINDOW, false)?;
        // A window larger than the monitor's work area (a 4K picture on a 1440p
        // screen) is made smaller, its picture's shape kept; the swap chain
        // stretches its buffers over the window.
        // `TEMPO_MONITOR` (options.ini `monitor`): the window opens on that display, centred in its work area, so a
        // borderless start covers it too; else the main display, where Windows places it.
        let chosen = chosen_monitor();
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let known = match chosen {
            Some(m) => {
                monitor = m;
                true
            }
            None => GetMonitorInfoW(
                MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY),
                &mut monitor,
            )
            .as_bool(),
        };
        if known {
            let w = monitor.rcWork;
            let frame = (
                (rect.right - rect.left) - width as i32,
                (rect.bottom - rect.top) - height as i32,
            );
            let (cw, ch) = fit_window((width, height), frame, (w.right - w.left, w.bottom - w.top));
            if (cw, ch) != (width, height) {
                tracing::info!(
                    width,
                    height,
                    fitted_width = cw,
                    fitted_height = ch,
                    "window: made to fit the monitor's work area"
                );
                rect = RECT {
                    left: 0,
                    top: 0,
                    right: cw as i32,
                    bottom: ch as i32,
                };
                AdjustWindowRect(&mut rect, WS_OVERLAPPEDWINDOW, false)?;
            }
        }
        let place = match chosen {
            Some(_) => {
                let w = monitor.rcWork;
                let centred = |lo: i32, hi: i32, size: i32| lo.max(lo + (hi - lo - size) / 2);
                (
                    centred(w.left, w.right, rect.right - rect.left),
                    centred(w.top, w.bottom, rect.bottom - rect.top),
                )
            }
            None => (CW_USEDEFAULT, CW_USEDEFAULT),
        };
        let made = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            w!("tempo"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            place.0,
            place.1,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        dress_window(made.0 as usize);
        Ok(made)
    }
}

fn pump() {
    let mut message = MSG::default();
    // SAFETY: the standard message loop of this thread's window.
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

// bandaid: host objects counted where they are made (`crate::parwaits::Made`).
#[allow(unused_imports)]
use crate::parwaits::Made as _;

#[cfg(test)]
mod keep_tests {
    use super::{Reuse, kb_to_bytes, keep_bytes};

    #[test]
    fn a_container_past_the_bound_starts_empty_one_under_keeps_its_room() {
        assert_eq!(kb_to_bytes(64), 64 << 10);
        let bound = keep_bytes();
        let mut small: Vec<u8> = Vec::with_capacity(bound / 2);
        small.push(1);
        small.reuse();
        assert!(small.is_empty() && small.capacity() >= bound / 2);
        let mut large: Vec<u8> = Vec::with_capacity(bound + 1);
        large.push(1);
        large.reuse();
        assert_eq!(large.capacity(), 0);
    }
}

#[cfg(test)]
mod window_fit_tests {
    use super::fit_window;

    #[test]
    fn a_window_larger_than_the_work_area_shrinks_with_its_shape() {
        // 4K picture on a 3440x1440 screen (frame 16x39, work area 3440x1400).
        let (w, h) = fit_window((3840, 2160), (16, 39), (3440, 1400));
        assert!(w + 16 <= 3440 && h + 39 <= 1400);
        assert!(((w as f64 / h as f64) - 16.0 / 9.0).abs() < 0.01);
        // Fits already: unchanged.
        assert_eq!(
            fit_window((1920, 1080), (16, 39), (3440, 1400)),
            (1920, 1080)
        );
        // Unknown work area: unchanged.
        assert_eq!(fit_window((3840, 2160), (16, 39), (0, 0)), (3840, 2160));
    }
}
