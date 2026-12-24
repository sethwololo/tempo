//! bandaid, `TEMPO_INPLACE` (on by default, `off` turns it off): the fed graphics heap's copies read the title's
//! own memory where it lies, through the card's copy engine, instead of a processor copy of the bytes
//! into upload memory first (`crate::heapfeed`'s take, about 14 ms a frame of title threads in a heavy scene for
//! cache write-backs alone).
//!
//! How: the title's physical pages are sections the runtime makes (`tempo_hle` xmem,
//! `XMemAllocatePhysicalPages`), each mapped at the title's addresses through views
//! (`crate::titleviews`). Of a section committed whole (`SEC_COMMIT`), the [`WINDOW`]s that are read
//! are each mapped once more, in a view of the layer's own, and that view is opened as a heap of the
//! host's (`OpenExistingHeapFromAddress`) with one buffer over it ([`Placed`]), made when first wanted
//! and kept until the section goes ([`section_gone`]). A copy of title bytes `[a, b)` then reads from
//! such a buffer at the section offset the view shows at `a` ([`sources`]); where any byte of a range
//! is no view of a whole section, or the host turns a window down, the range is copied as before
//! (counted, [`line`]).
//!
//! Why a view of our own: a section opened by its handle (`OpenExistingHeapFromFileMapping`) stays
//! committed after the process ends, until Windows starts again (docs/notes/host-memory-reach.md), and
//! opening the title's own addresses would pin what it may protect or unmap. The pages of a window are
//! pinned while it is open; the title's views of them stay its own.
//!
//! When the bytes are read: at the copy's execution on the copy queue, which is ahead of the
//! submission's own lists, and the title's fences for that submission are signalled only once it
//! finished; so the card reads bytes at least as new as the snapshot would hold, and none newer than
//! the title could have written before its own work ran.
//!
//! What is never done with such a heap: tile mappings into it (they remove the device, jaxe's
//! finding).
//!
//! The method follows jaxe's `inplace.rs` (`open`, `place`), copied with credit; that a section opened
//! by its handle outlives the process, and the opening by address in pieces, are CoinTosser's.
//!
//! `TEMPO_INPLACE=probe`: nothing is copied in place; at the fed heap's fill, the sections behind it
//! are listed and a window of each whole one is opened, with what the host answered
//! ([`probe_heap`]).

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::core::Interface;

/// What `TEMPO_INPLACE` asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Not set: today's copies, nothing of this module runs.
    Off,
    /// `1` (or `on`): cache write-backs and transient releases of the fed heap copy in place.
    On,
    /// `probe`: the sections behind the fed heap listed and opened once at its fill; copies as today.
    Probe,
}

pub(crate) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(
        || match tempo_switch::value_or("TEMPO_INPLACE", "1").as_deref() {
            Some("1" | "on") => Mode::On,
            Some("probe") => Mode::Probe,
            _ => Mode::Off,
        },
    )
}

/// Whether copies read in place ([`Mode::On`]).
#[inline]
pub(crate) fn on() -> bool {
    mode() == Mode::On
}

/// The bytes of a section one placed buffer covers: a section of the title's can be 6.1 GiB, more
/// than one buffer is asked to span; windows apart, so no two buffers of a heap overlap.
pub(crate) const WINDOW: u64 = 256 << 20;

/// A section of the title's physical pages, by its handle.
struct Section {
    size: u64,
    /// Made with `SEC_COMMIT`: every page committed, the kind the host opens.
    whole: bool,
    /// By window number: what was opened there, or `None` if the host turned it down (not asked again).
    windows: HashMap<u64, Option<Arc<Placed>>>,
}

/// One [`WINDOW`] of a section, open to the card: a view of the layer's own, the host's heap over it
/// and a buffer over the heap. Let go in that order backwards (the fields' order), once nothing holds
/// it: the section's list, a thread's last answer, the copies queued from it.
pub(crate) struct Placed {
    pub(crate) buffer: ID3D12Resource,
    _heap: ID3D12Heap,
    _view: View,
}

/// A view of a section, mapped by [`View::new`].
struct View(*mut std::ffi::c_void);

// SAFETY: a mapping of the process's, not of a thread's; nothing is read or written through it here.
unsafe impl Send for View {}
// SAFETY: as above.
unsafe impl Sync for View {}

impl View {
    /// Bytes `[offset, offset + size)` of `section`, mapped where the host likes from 4 GiB up (what
    /// lies below is kept for the title's 32-bit memory).
    fn new(section: usize, offset: u64, size: u64) -> windows::core::Result<Self> {
        use windows_sys::Win32::System::Memory::{
            MEM_ADDRESS_REQUIREMENTS, MEM_EXTENDED_PARAMETER, MapViewOfFile3,
            MemExtendedParameterAddressRequirements, PAGE_READWRITE,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut requirements = MEM_ADDRESS_REQUIREMENTS {
            LowestStartingAddress: (1usize << 32) as *mut std::ffi::c_void,
            HighestEndingAddress: std::ptr::null_mut(),
            Alignment: 0,
        };
        let mut parameter = MEM_EXTENDED_PARAMETER::default();
        parameter.Anonymous1._bitfield = MemExtendedParameterAddressRequirements as u64;
        parameter.Anonymous2.Pointer = (&raw mut requirements).cast();
        // SAFETY: a new view of a live section; the parameter points at `requirements`.
        let view = unsafe {
            MapViewOfFile3(
                section as *mut std::ffi::c_void,
                GetCurrentProcess(),
                std::ptr::null(),
                offset,
                size as usize,
                0,
                PAGE_READWRITE,
                &mut parameter,
                1,
            )
        };
        if view.Value.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        Ok(Self(view.Value))
    }
}

impl Drop for View {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Memory::{MEMORY_MAPPED_VIEW_ADDRESS, UnmapViewOfFile};
        // SAFETY: a view of ours, mapped by `new`, and nothing over it is left ([`Placed`]).
        unsafe { UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.0 }) };
    }
}

/// The sections the runtime made while this module is on, by handle. The lock is never held while
/// another lock of the layer's is taken (the host's calls under it take none of ours).
static SECTIONS: Mutex<BTreeMap<usize, Section>> = Mutex::new(BTreeMap::new());

fn sections() -> std::sync::MutexGuard<'static, BTreeMap<usize, Section>> {
    SECTIONS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The runtime made section `handle` of `size` bytes, committed whole or not (`tempo_hle` xmem).
pub fn section_made(handle: usize, size: u64, whole: bool) {
    if mode() == Mode::Off {
        return;
    }
    let old = {
        let mut sections = sections();
        let old = sections.insert(
            handle,
            Section {
                size,
                whole,
                windows: HashMap::new(),
            },
        );
        forget();
        old
    };
    if let Some(old) = old {
        let_go(old);
    }
}

/// Section `handle` is about to be closed (its last view and page are gone): what was opened of it is
/// let go once the submissions running now have finished, before the handle can name another section.
/// A copy queued and not yet sent holds its buffer itself.
pub fn section_gone(handle: usize) {
    if mode() == Mode::Off {
        return;
    }
    let gone = {
        let mut sections = sections();
        let gone = sections.remove(&handle);
        forget();
        gone
    };
    if let Some(gone) = gone {
        STATS[GONE].fetch_add(1, Ordering::Relaxed);
        let_go(gone);
    }
}

fn let_go(section: Section) {
    let placed: Vec<Arc<Placed>> = section.windows.into_values().flatten().collect();
    if !placed.is_empty() {
        crate::host::retire(placed);
    }
}

/// Opens bytes `[offset, offset + size)` of section `handle` to the card, readable by the copy queue
/// from the common state (after jaxe's `inplace::open` and `place`; a heap over memory that exists
/// takes only cross-adapter resources).
pub(crate) fn open(
    device: &ID3D12Device,
    handle: usize,
    offset: u64,
    size: u64,
) -> windows::core::Result<Placed> {
    // (Not under Wine, where this has never been run: the ranges are copied.)
    if crate::host::on_wine() {
        return Err(windows::Win32::Foundation::E_NOTIMPL.into());
    }
    let view = View::new(handle, offset, size)?;
    // SAFETY: `view` is mapped, and outlives the heap ([`Placed`]).
    let heap: ID3D12Heap = unsafe {
        device
            .cast::<ID3D12Device3>()?
            .OpenExistingHeapFromAddress(view.0)?
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER,
        ..Default::default()
    };
    let mut buffer: Option<ID3D12Resource> = None;
    // SAFETY: a buffer description; `heap` is the host's.
    unsafe {
        device.CreatePlacedResource(
            &heap,
            0,
            &desc,
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut buffer,
        )?
    };
    Ok(Placed {
        buffer: buffer.ok_or_else(windows::core::Error::empty)?,
        _heap: heap,
        _view: view,
    })
}

/// Section bytes `[offset, offset + len)` of a section of `size` bytes, cut at [`WINDOW`]s: (window,
/// offset in it, bytes, the window's own size).
pub(crate) fn windows_of(
    offset: u64,
    len: u64,
    size: u64,
) -> impl Iterator<Item = (u64, u64, u64, u64)> {
    let end = (offset + len).min(size);
    let mut at = offset;
    std::iter::from_fn(move || {
        if at >= end {
            return None;
        }
        let w = at / WINDOW;
        let from = w * WINDOW;
        let stop = end.min(from + WINDOW);
        let piece = (w, at - from, stop - at, size.min(from + WINDOW) - from);
        at = stop;
        Some(piece)
    })
}

/// One piece of a range to copy in place: `len` bytes of title memory at `at`, which the buffer of
/// `placed` holds at `offset`.
pub(crate) struct Source {
    pub(crate) at: usize,
    pub(crate) len: u64,
    pub(crate) placed: Arc<Placed>,
    pub(crate) offset: u64,
}

/// Why a range was copied as before ([`STATS`]).
const NOT_SHOWN: usize = 0;
const NOT_WHOLE: usize = 1;
const REFUSED: usize = 2;
const NO_HOST: usize = 3;
/// Ranges copied in place and their bytes; ranges of the two events copied as before and their bytes.
const IN_PLACE: usize = 4;
const IN_PLACE_BYTES: usize = 5;
const SNAPSHOT: usize = 6;
const SNAPSHOT_BYTES: usize = 7;
/// Windows opened, sections let go (never reset).
const OPENED: usize = 8;
const GONE: usize = 9;

/// The counts, kept only with `TEMPO_PAR_EXTRA=1` (but for [`OPENED`], [`GONE`], rare).
static STATS: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];

#[inline]
fn fallback(why: usize, len: usize) -> bool {
    if crate::parwaits::extra() {
        STATS[why].fetch_add(1, Ordering::Relaxed);
        STATS[SNAPSHOT].fetch_add(1, Ordering::Relaxed);
        STATS[SNAPSHOT_BYTES].fetch_add(len as u64, Ordering::Relaxed);
    }
    false
}

/// Copies of `len` bytes queued in place (`crate::heapfeed`, counted with `TEMPO_PAR_EXTRA=1`).
#[inline]
pub(crate) fn counted_in_place(len: u64) {
    if crate::parwaits::extra() {
        STATS[IN_PLACE].fetch_add(1, Ordering::Relaxed);
        STATS[IN_PLACE_BYTES].fetch_add(len, Ordering::Relaxed);
    }
}

/// A thread's last answer of [`sources`] that one buffer gave: the title memory the buffer holds
/// around what was asked (a run of views of one section, inside one [`WINDOW`]), and where. An ask
/// inside it is answered with no lock of the views or of this module, while neither changed.
///
/// Why: a heavy scene asks some thirteen thousand times a frame from the title's recording threads,
/// nearly always inside the same run (the fed heap is one), and each ask took the views' lock and
/// this module's (measured 2026-12-17 by samples of the title's threads in a scene of 12,700 draws:
/// 0.27 of a thread running in [`sources`], two thirds of it at the two locks).
struct Last {
    /// [`stamp`] read before the views and the sections were.
    stamp: (u64, u64),
    at: usize,
    len: usize,
    placed: Arc<Placed>,
    /// Where its buffer holds the byte at `at`.
    offset: u64,
}

/// The changes of the sections ([`section_made`], [`section_gone`]), counted under their lock. On
/// lines of memory of its own: every ask reads it, and the statics beside it are written.
static CHANGES: Apart = Apart(AtomicU64::new(0));

#[repr(align(128))]
struct Apart(AtomicU64);

/// Every thread's [`Last`]. A thread's own is kept under [`SECTIONS`]' lock and emptied under it when
/// a section goes ([`forget`]), so none holds a buffer past its section; a thread's own lock is
/// otherwise taken by that thread alone.
static MEMOS: Mutex<Vec<Arc<Memo>>> = Mutex::new(Vec::new());

/// A thread's place for its [`Last`], on lines of memory of its own (the place is locked at every
/// ask, and what the allocator puts beside it may be another thread's to write).
#[repr(align(128))]
struct Memo(Mutex<Option<Last>>);

thread_local!(static MEMO: Arc<Memo> = {
    let memo = Arc::new(Memo(Mutex::new(None)));
    MEMOS.lock().unwrap_or_else(|e| e.into_inner()).push(memo.clone());
    memo
});

/// What an answer of [`sources`] stands under: the counts of the views' changes and the sections'.
fn stamp() -> (u64, u64) {
    (
        crate::titleviews::changes(),
        CHANGES.0.load(Ordering::Acquire),
    )
}

/// A section came or went (under [`SECTIONS`]' lock): no thread's last answer stands, and none holds
/// a buffer. The places of threads that ended go.
fn forget() {
    CHANGES.0.fetch_add(1, Ordering::AcqRel);
    let mut memos = MEMOS.lock().unwrap_or_else(|e| e.into_inner());
    memos.retain(|memo| {
        *memo.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Arc::strong_count(memo) > 1
    });
}

/// Where title memory `[at, at + len)` can be copied from in place, into `out` (cleared first), in
/// address order: true if every byte can, false (and `out` empty) if any cannot, the range then to be
/// copied as before. Takes the views' lock and then this module's, never a lock of the feed's; call
/// with no lock held (the host's calls that make the heap and the buffers are made here). An ask
/// inside the thread's last answer takes neither ([`Last`]).
pub(crate) fn sources(at: usize, len: usize, out: &mut Vec<Source>) -> bool {
    out.clear();
    // Before anything is read: a change after this leaves the stamp behind the counts.
    let stamp = stamp();
    let kept = len != 0
        && MEMO
            .try_with(|memo| {
                let last = memo.0.lock().unwrap_or_else(|e| e.into_inner());
                let Some(last) = last.as_ref().filter(|last| {
                    last.stamp == stamp
                        && at >= last.at
                        && len <= last.len
                        && at - last.at <= last.len - len
                }) else {
                    return false;
                };
                out.push(Source {
                    at,
                    len: len as u64,
                    placed: last.placed.clone(),
                    offset: last.offset + (at - last.at) as u64,
                });
                true
            })
            .unwrap_or(false);
    if kept {
        return true;
    }
    thread_local!(static RUNS: std::cell::RefCell<Vec<(usize, u64, usize, usize)>> = const { std::cell::RefCell::new(Vec::new()) });
    RUNS.with_borrow_mut(|runs| {
        if !crate::titleviews::runs(at, len, runs) {
            return fallback(NOT_SHOWN, len);
        }
        let around = crate::titleviews::run_holding(at);
        let Some(host) = crate::host::host() else {
            return fallback(NO_HOST, len);
        };
        let mut sections = sections();
        for &(handle, offset, a, n) in runs.iter() {
            let Some(section) = sections.get_mut(&handle).filter(|s| s.whole) else {
                out.clear();
                return fallback(NOT_WHOLE, len);
            };
            let mut title = a;
            for (w, off, bytes, window) in windows_of(offset, n as u64, section.size) {
                let placed = section.windows.entry(w).or_insert_with(|| match open(&host.device, handle, w * WINDOW, window) {
                    Ok(placed) => {
                        STATS[OPENED].fetch_add(1, Ordering::Relaxed);
                        Some(Arc::new(placed))
                    }
                    Err(error) => {
                        refused_once("a window of a section was not opened; its ranges are copied as before", handle, &error);
                        None
                    }
                });
                let Some(placed) = placed.clone() else {
                    out.clear();
                    return fallback(REFUSED, len);
                };
                out.push(Source { at: title, len: bytes, placed, offset: off });
                title += bytes as usize;
            }
            if title != a + n {
                // (The view reaches past the section's end: not the runtime's way; copied as before.)
                out.clear();
                return fallback(NOT_WHOLE, len);
            }
        }
        // One buffer gave it all: kept with what else of the run it holds, under the sections' lock.
        if let ([only], [(handle, ..)], Some((start, bytes, section, first))) =
            (out.as_slice(), runs.as_slice(), around)
            && section == *handle
            && let Some(size) = sections.get(handle).map(|s| s.size)
        {
            let asked = first + (at - start) as u64;
            let window = asked / WINDOW * WINDOW;
            let from = window.max(first);
            let to = (window + WINDOW).min(size).min(first + bytes as u64);
            if only.at == at && asked - window == only.offset && from <= asked && asked < to {
                let last = Last {
                    stamp,
                    at: start + (from - first) as usize,
                    len: (to - from) as usize,
                    placed: only.placed.clone(),
                    offset: from - window,
                };
                // (A thread that is ending keeps none.)
                let _ = MEMO.try_with(|memo| {
                    *memo.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(last);
                });
            }
        }
        true
    })
}

fn refused_once(what: &str, handle: usize, error: &windows::core::Error) {
    static SAID: AtomicU64 = AtomicU64::new(0);
    if SAID.fetch_add(1, Ordering::Relaxed) < 4 {
        tracing::warn!(section = format_args!("{handle:#x}"), %error, "bandaid in place (TEMPO_INPLACE): {what}");
    }
}

/// The line of [`STATS`], a frame (`TEMPO_PAR_EXTRA=1`, with the feed's takes line).
pub(crate) fn line(frames: f64) {
    if mode() == Mode::Off || !crate::parwaits::extra() {
        return;
    }
    let s: [f64; 8] = std::array::from_fn(|k| STATS[k].swap(0, Ordering::Relaxed) as f64 / frames);
    let kept: [u64; 2] = [OPENED, GONE].map(|k| STATS[k].load(Ordering::Relaxed));
    tracing::info!(
        "bandaid in place (TEMPO_INPLACE={:?}), a frame, cache write-backs and transient releases of the fed heap: in place {:.1} \
         ranges {:.0} KiB; copied as before {:.1} ranges {:.0} KiB, of them not shown by views {:.1}, not a section committed \
         whole {:.1}, refused by the host {:.1}, no host {:.1}; so far {} windows opened, {} sections let go",
        mode(),
        s[IN_PLACE],
        s[IN_PLACE_BYTES] / 1024.0,
        s[SNAPSHOT],
        s[SNAPSHOT_BYTES] / 1024.0,
        s[NOT_SHOWN],
        s[NOT_WHOLE],
        s[REFUSED],
        s[NO_HOST],
        kept[0],
        kept[1],
    );
}

/// `TEMPO_INPLACE=probe`, at the fed heap's fill: the sections behind title memory `[start,
/// end)` listed (handle, size, committed whole, the heap's bytes they show), and of each whole one the
/// first window shown opened, with what the host answered; where views do not show the range,
/// the kinds of memory there (`VirtualQuery`). Once, at the fill.
pub(crate) fn probe_heap(device: &ID3D12Device, start: usize, end: usize) {
    let mut runs = Vec::new();
    let shown = crate::titleviews::runs(start, end - start, &mut runs);
    let reached = runs.last().map_or(start, |r| r.2 + r.3);
    let mut by_section: BTreeMap<usize, (u64, u64, usize)> = BTreeMap::new();
    for &(handle, offset, _, n) in &runs {
        let e = by_section.entry(handle).or_insert((offset, 0, 0));
        e.0 = e.0.min(offset);
        e.1 += n as u64;
        e.2 += 1;
    }
    tracing::info!(
        "bandaid in place probe: the fed heap {start:#x}..{end:#x} ({} KiB): views show {} ({} KiB reached), {} runs over {} sections",
        (end - start) >> 10,
        if shown { "all of it" } else { "not all of it" },
        (reached - start) >> 10,
        runs.len(),
        by_section.len()
    );
    if !shown {
        memory_kinds(reached, end);
    }
    let known: Vec<(usize, Option<(u64, bool)>)> = {
        let s = sections();
        by_section
            .keys()
            .map(|&h| (h, s.get(&h).map(|s| (s.size, s.whole))))
            .collect()
    };
    for (handle, about) in known {
        let (low, bytes, n) = by_section[&handle];
        let Some((size, whole)) = about else {
            tracing::info!(
                "bandaid in place probe: section {handle:#x}: not among those made since the switch was read; shows {} KiB of the heap \
                 in {n} runs from offset {low:#x}",
                bytes >> 10
            );
            continue;
        };
        let answer = if !whole {
            "not committed whole: not opened".to_string()
        } else {
            let w = (low / WINDOW) * WINDOW;
            let window = size.min(w + WINDOW) - w;
            match open(device, handle, w, window) {
                Err(error) => {
                    format!(
                        "a window of {} KiB at {w:#x} refused: {error}",
                        window >> 10
                    )
                }
                Ok(placed) => {
                    // SAFETY: a heap and a buffer of the host's.
                    let (d, gpu) =
                        unsafe { (placed._heap.GetDesc(), placed.buffer.GetGPUVirtualAddress()) };
                    format!(
                        "a window at {w:#x} opened (heap of {} KiB, type {}, page property {}, pool {}, flags {:#x}; card address {gpu:#x})",
                        d.SizeInBytes >> 10,
                        d.Properties.Type.0,
                        d.Properties.CPUPageProperty.0,
                        d.Properties.MemoryPoolPreference.0,
                        d.Flags.0
                    )
                }
            }
        };
        tracing::info!(
            "bandaid in place probe: section {handle:#x} of {} KiB, {}; shows {} KiB of the heap in {n} runs from offset {low:#x}: {answer}",
            size >> 10,
            if whole { "committed whole" } else { "reserved" },
            bytes >> 10
        );
    }
    // SAFETY: a device of the host's.
    let removed = unsafe { device.GetDeviceRemovedReason() };
    tracing::info!("bandaid in place probe: done, the device's removed reason {removed:?}");
}

/// The kinds of memory in `[from, to)` by `VirtualQuery`, summed (the probe, where views do not show
/// the range).
fn memory_kinds(from: usize, to: usize) {
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    let mut kinds: BTreeMap<(u32, u32), u64> = BTreeMap::new();
    let mut at = from;
    while at < to {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a query of our own process's address space into a local.
        if unsafe {
            VirtualQuery(
                at as *const _,
                &mut info,
                size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        } == 0
        {
            break;
        }
        let end = (info.BaseAddress as usize + info.RegionSize).min(to);
        *kinds.entry((info.Type, info.State)).or_default() += (end - at) as u64;
        at = end.max(at + 1);
    }
    let words: Vec<String> = kinds
        .iter()
        .map(|(&(t, s), &n)| format!("type {t:#x} state {s:#x}: {} KiB", n >> 10))
        .collect();
    tracing::info!(
        "bandaid in place probe: the heap's memory views do not show, by kind: {}",
        words.join("; ")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_cut_at_their_bounds() {
        let size = WINDOW + (32 << 20);
        let v: Vec<_> = windows_of(WINDOW - 4096, 8192, size).collect();
        assert_eq!(
            v,
            vec![(0, WINDOW - 4096, 4096, WINDOW), (1, 0, 4096, 32 << 20)]
        );
        let v: Vec<_> = windows_of(10, 20, size).collect();
        assert_eq!(v, vec![(0, 10, 20, WINDOW)]);
        // Clipped at the section's end.
        let v: Vec<_> = windows_of(size - 100, 1000, size).collect();
        assert_eq!(v, vec![(1, (32 << 20) - 100, 100, 32 << 20)]);
        assert_eq!(windows_of(size, 10, size).count(), 0);
    }

    /// The driver test (run by hand, `--ignored`): a section committed whole, its two windows
    /// opened, copied from on the copy queue into the card's memory and back; the
    /// bytes written into the section after the lists were recorded and before they ran are the ones
    /// that arrive (the copy reads in place, at its execution).
    #[test]
    #[ignore = "driver test: needs the card"]
    fn driver_copies_from_a_section_in_place() {
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Memory::{
            CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
            PAGE_READWRITE, SEC_COMMIT, UnmapViewOfFile,
        };

        let size: u64 = WINDOW + (32 << 20);
        // SAFETY: plain Win32 and D3D12 calls on objects made here; every pointer is checked.
        unsafe {
            let handle = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE | SEC_COMMIT,
                (size >> 32) as u32,
                size as u32,
                std::ptr::null(),
            );
            assert!(!handle.is_null(), "CreateFileMappingW");
            let view = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, size as usize);
            assert!(!view.Value.is_null(), "MapViewOfFile");
            let bytes = std::slice::from_raw_parts_mut(view.Value as *mut u8, size as usize);
            let pattern = |i: usize, salt: u8| {
                (i as u8).wrapping_mul(31).wrapping_add(salt) ^ (i >> 12) as u8
            };
            for (i, b) in bytes.iter_mut().enumerate() {
                *b = pattern(i, 1);
            }

            let mut device: Option<ID3D12Device> = None;
            windows::Win32::Graphics::Direct3D12::D3D12CreateDevice(
                None,
                D3D_FEATURE_LEVEL_12_0,
                &mut device,
            )
            .unwrap();
            let device = device.unwrap();
            let opened = std::time::Instant::now();
            let p0 = open(&device, handle as usize, 0, WINDOW).expect("window 0 opened");
            let took = opened.elapsed();
            let p1 =
                open(&device, handle as usize, WINDOW, size - WINDOW).expect("window 1 opened");
            let d = p0._heap.GetDesc();
            println!(
                "window 0 opened in {took:?}: {} KiB, type {}, page property {}, pool {}, flags {:#x}",
                d.SizeInBytes >> 10,
                d.Properties.Type.0,
                d.Properties.CPUPageProperty.0,
                d.Properties.MemoryPoolPreference.0,
                d.Flags.0
            );
            let (w0, w1) = (&p0.buffer, &p1.buffer);

            // The card's buffer and a readback buffer.
            let buffer = |kind: D3D12_HEAP_TYPE, len: u64, state: D3D12_RESOURCE_STATES| {
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: len,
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
                let props = D3D12_HEAP_PROPERTIES {
                    Type: kind,
                    ..Default::default()
                };
                let mut r: Option<ID3D12Resource> = None;
                device
                    .CreateCommittedResource(
                        &props,
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        state,
                        None,
                        &mut r,
                    )
                    .unwrap();
                r.unwrap()
            };
            const N: u64 = 14 << 20;
            let card = buffer(D3D12_HEAP_TYPE_DEFAULT, 2 * N, D3D12_RESOURCE_STATE_COMMON);
            let back = buffer(
                D3D12_HEAP_TYPE_READBACK,
                2 * N,
                D3D12_RESOURCE_STATE_COPY_DEST,
            );

            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_COPY,
                    ..Default::default()
                })
                .unwrap();
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let list_of = |record: &dyn Fn(&ID3D12GraphicsCommandList)| {
                let alloc: ID3D12CommandAllocator = device
                    .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY)
                    .unwrap();
                let list: ID3D12GraphicsCommandList = device
                    .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &alloc, None)
                    .unwrap();
                record(&list);
                list.Close().unwrap();
                (alloc, list)
            };
            let run = |list: &ID3D12GraphicsCommandList, value: u64| {
                let since = std::time::Instant::now();
                queue.ExecuteCommandLists(&[Some(list.cast::<ID3D12CommandList>().unwrap())]);
                queue.Signal(&fence, value).unwrap();
                fence
                    .SetEventOnCompletion(value, HANDLE::default())
                    .unwrap();
                since.elapsed()
            };

            // From near the end of window 0 (crossing into nothing: within it) and from window 1.
            let a = WINDOW - N - 4096;
            let b = 4096u64;
            let (_k1, first) = list_of(&|l| {
                l.CopyBufferRegion(&card, 0, w0, a, N);
                l.CopyBufferRegion(&card, N, w1, b, N);
            });
            // Written after the recording, before the execution: these must arrive.
            for i in a as usize..(a + N) as usize {
                bytes[i] = pattern(i, 7);
            }
            for i in (WINDOW + b) as usize..(WINDOW + b + N) as usize {
                bytes[i] = pattern(i, 7);
            }
            let took = run(&first, 1);
            println!(
                "{} MiB copied from the section in place into the card's memory in {took:?} (submit to fence)",
                (2 * N) >> 20
            );
            let (_k2, second) = list_of(&|l| l.CopyBufferRegion(&back, 0, &card, 0, 2 * N));
            run(&second, 2);

            let mut p: *mut std::ffi::c_void = std::ptr::null_mut();
            back.Map(0, None, Some(&mut p)).unwrap();
            let got = std::slice::from_raw_parts(p as *const u8, (2 * N) as usize);
            let want_a = &bytes[a as usize..(a + N) as usize];
            let want_b = &bytes[(WINDOW + b) as usize..(WINDOW + b + N) as usize];
            assert!(got[..N as usize] == *want_a, "window 0's bytes differ");
            assert!(got[N as usize..] == *want_b, "window 1's bytes differ");
            back.Unmap(0, None);

            // A second round, timed, as the feed would: 64 copies of 64 KiB scattered over both windows.
            let (_k3, many) = list_of(&|l| {
                for k in 0..64u64 {
                    let (src, off) = if k % 2 == 0 {
                        (w0, (k * 3_000_017) % (WINDOW - 65536))
                    } else {
                        (w1, (k * 300_007) % (size - WINDOW - 65536))
                    };
                    l.CopyBufferRegion(&card, k * 65536, src, off, 65536);
                }
            });
            let took = run(&many, 3);
            println!("64 copies of 64 KiB in place in {took:?} (submit to fence)");
            assert!(device.GetDeviceRemovedReason().is_ok(), "device removed");

            // The title's own view goes first: the windows do not hold it, and are still open.
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: view.Value });
            drop((p0, p1));
            assert!(device.GetDeviceRemovedReason().is_ok(), "device removed");
            CloseHandle(handle);
        }
    }
}
