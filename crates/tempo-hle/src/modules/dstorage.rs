//! The console's DirectStorage (`XCRDAPI.dll`): a factory that opens files
//! and creates request queues and status arrays the title polls. Its
//! interfaces have grown since 2020 (new interface ids, new slots); the
//! slots here are the ones the title calls, read from its call
//! sites. Slots nobody has needed yet log their offset.
//!
//! Submitted requests of every queue run on one pool of workers, as the
//! console's hardware runs them: in parallel, started in queue order,
//! queues served by weighted round robin over their priorities (about 10x
//! per level, counted in bytes), with at most the staging buffer's worth of
//! compressed source in flight. Each request reads its source (a file or
//! memory), inflates zlib data and/or unpacks BCPack data, and writes the
//! destination, an address (a request whose destination is physical pages
//! fails, [`execute`]). Completion is what stays
//! in order: a status entry is written once every request enqueued before
//! it on its queue has finished, with the first failure (in queue order)
//! since the previous status entry, or success.
//!
//! A BCPack request from a file is served from the decoded-result store
//! when it holds the same request's bytes, and its decoded bytes are kept
//! there when not ([`store`]); every other request is decoded.
//! Diagnostics builds count the requests and their time ([`stats`]).
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::{CStr, c_char, c_void};
use std::os::windows::fs::FileExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};

use tempo_formats::bcpack::{self, Tables};
use tempo_gpu::mips::Destination;

mod stats;
mod store;

use stats::{Phase, Served, Stamp};

use super::xasync::{E_INVALIDARG, E_NOTIMPL, E_PENDING};
use super::xgameruntime::{Guid, HRESULT, Methods, Object, S_OK, add_ref, missing, put};
use crate::{HleModule, hle_export};

/// The factory interface the title asks for.
const FACTORY: Guid = Guid::new(
    0x6295_9d11,
    0xd45f,
    0x4884,
    [0xa0, 0xa3, 0xf7, 0x86, 0x2e, 0xa2, 0x43, 0xae],
);
const E_NOINTERFACE: HRESULT = 0x8000_4002_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;
/// What a request reports when running it panicked on a worker: the
/// worker fails it with this rather than dying and leaving its lane's
/// staging held, its status unwritten and `close_lane` waiting on its
/// `running` set forever. `E_FAIL`: the panic is a fault on our side, not
/// something wrong with the title's request. (The panic itself is still
/// printed and appended to the crash log by the panic hook.)
///
/// From LarpCity's open PR #4371 (GPL-3.0-or-later).
const WORKER_PANICKED: HRESULT = 0x8000_4005_u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_HANDLE_EOF)`: the source ends early.
const END_OF_FILE: HRESULT = 0x8007_0026_u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_INVALID_DATA)`: a bad compressed stream.
const INVALID_DATA: HRESULT = 0x8007_000D_u32 as i32;

type Out = *mut *mut c_void;

static FACTORY_OBJECT: Object = Object::new("dstorage factory", &FACTORY_VTABLE);

pub extern "system" fn DStorageGetFactory(iid: *const Guid, out: Out) -> HRESULT {
    // SAFETY: the title passes a GUID (null tolerated).
    match unsafe { iid.as_ref() } {
        Some(&iid) if iid == FACTORY => {
            put(out, std::ptr::from_ref(&FACTORY_OBJECT).cast_mut().cast())
        }
        iid => {
            tracing::warn!(iid = ?iid.map(Guid::to_string), "DStorageGetFactory: unknown interface");
            E_NOINTERFACE
        }
    }
}

/// One of our objects with state: the runtime's object header (method
/// table first), a reference count, then `T`.
#[repr(C)]
struct Instance<T> {
    base: Object,
    refs: AtomicU32,
    state: T,
}

impl<T> Instance<T> {
    fn create(base: Object, state: T) -> *mut c_void {
        Box::into_raw(Box::new(Instance {
            base,
            refs: AtomicU32::new(1),
            state,
        }))
        .cast()
    }
}

extern "system" fn add_ref_instance<T>(this: *const Instance<T>) -> u32 {
    // SAFETY: an instance we created and the title still holds.
    unsafe { &*this }.refs.fetch_add(1, Ordering::Relaxed) + 1
}

extern "system" fn release<T>(this: *mut Instance<T>) -> u32 {
    // SAFETY: as above.
    let left = unsafe { &*this }.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        // SAFETY: the last reference; created by `Instance::create`.
        drop(unsafe { Box::from_raw(this) });
    }
    left
}

fn iid_text(iid: *const Guid) -> String {
    // SAFETY: the title passes a GUID (null tolerated).
    unsafe { iid.as_ref() }.map_or_else(|| "null".into(), Guid::to_string)
}

/// `HRESULT_FROM_WIN32` of a host error.
fn from_win32(error: &std::io::Error) -> HRESULT {
    error
        .raw_os_error()
        .map_or(E_INVALIDARG, |e| (0x8007_0000 | (e as u32 & 0xffff)) as i32)
}

// The factory.

type Factory = *const Object;

/// Opens `path` for reading; the file object owns the handle.
extern "system" fn open_file(_: Factory, path: *const u16, iid: *const Guid, out: Out) -> HRESULT {
    const GENERIC_READ: u32 = 0x8000_0000;
    const FILE_SHARE_READ: u32 = 1;
    const OPEN_EXISTING: u32 = 3;
    if path.is_null() {
        return E_INVALIDARG;
    }
    // Goes through `files`, so paths on our virtual drives work too.
    let handle = super::files::CreateFileW(
        path,
        GENERIC_READ,
        FILE_SHARE_READ,
        std::ptr::null(),
        OPEN_EXISTING,
        0,
        std::ptr::null_mut(),
    );
    // SAFETY: the title passes a NUL-terminated path.
    let name = unsafe {
        let len = (0..).take_while(|&i| *path.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(path, len))
    };
    if handle as isize == -1 {
        let error = std::io::Error::last_os_error();
        tracing::warn!(path = name, %error, "dstorage: opening a file failed");
        return from_win32(&error);
    }
    // SAFETY: a handle we just opened and nobody else owns.
    let file = unsafe { std::fs::File::from_raw_handle(handle) };
    let seeks = seek_penalty(&file);
    tracing::debug!(path = name, iid = iid_text(iid), seek_penalty = ?seeks, "dstorage: file opened");
    let id = store::FileId::of(&name, &file);
    let file = Instance::create(
        Object::new("dstorage file", &FILE_VTABLE),
        File::new(file, seeks, id),
    );
    put(out, file)
}

/// `(capacity, name, iid, out)`.
extern "system" fn create_status_array(
    _: Factory,
    capacity: u32,
    name: *const c_char,
    iid: *const Guid,
    out: Out,
) -> HRESULT {
    tracing::debug!(
        capacity,
        name = text(name),
        iid = iid_text(iid),
        "dstorage: status array"
    );
    let entries = (0..capacity).map(|_| AtomicI32::new(S_OK)).collect();
    let array = Instance::create(
        Object::new("dstorage status array", &STATUS_VTABLE),
        StatusArray { entries },
    );
    put(out, array)
}

/// The queue's description: as in 2020 (source type, capacity, priority,
/// name), plus a field the title sets to 1.
#[repr(C)]
struct QueueDesc {
    source_type: u64,
    capacity: u16,
    priority: i8,
    name: *const c_char,
    unknown: u64,
}

extern "system" fn create_queue(
    _: Factory,
    desc: *const QueueDesc,
    iid: *const Guid,
    out: Out,
) -> HRESULT {
    // SAFETY: the title passes its description (null tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    let name = text(desc.name);
    tracing::debug!(
        source = desc.source_type,
        capacity = desc.capacity,
        priority = desc.priority,
        name,
        unknown = desc.unknown,
        iid = iid_text(iid),
        "dstorage: queue"
    );
    let Some(scheduler) = scheduler() else {
        return E_OUTOFMEMORY;
    };
    let mut lanes = scheduler.lock();
    let id = lanes.next_id;
    lanes.next_id += 1;
    let lane = Lane::new(desc.priority, desc.capacity);
    lanes.lanes.insert(id, lane);
    drop(lanes);
    put(
        out,
        Instance::create(Object::new("dstorage queue", &QUEUE_VTABLE), Queue { id }),
    )
}

/// The title asks for 32 MiB and stops if this fails.
extern "system" fn set_staging_buffer_size(_: Factory, size: u32) -> HRESULT {
    tracing::debug!(size, "dstorage: staging buffer size");
    if let Some(scheduler) = scheduler() {
        scheduler.lock().staging = u64::from(size);
    }
    S_OK
}

fn text(name: *const c_char) -> String {
    if name.is_null() {
        return String::new();
    }
    // SAFETY: a NUL-terminated name from the title.
    unsafe { CStr::from_ptr(name) }
        .to_string_lossy()
        .into_owned()
}

static FACTORY_VTABLE: Methods<16> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    missing::<3> as *const (),            // 0x18 (2020: queue creation)
    open_file as *const (),               // 0x20
    create_status_array as *const (),     // 0x28
    missing::<6> as *const (),            // 0x30 (2020: CPU affinity)
    missing::<7> as *const (),            // 0x38 (2020: debug flags)
    set_staging_buffer_size as *const (), // 0x40
    missing::<9> as *const (),
    create_queue as *const (), // 0x50
    missing::<11> as *const (),
    missing::<12> as *const (),
    missing::<13> as *const (),
    missing::<14> as *const (),
    missing::<15> as *const (),
]);

// Files.

struct File {
    file: std::fs::File,
    /// Handles the workers read through, reopened from `file` and given
    /// back after each read. A synchronous handle runs one read at a time,
    /// so workers sharing `file` would wait for each other's reads.
    readers: Mutex<Vec<std::fs::File>>,
    /// No more handles are opened: `file` is on a drive that seeks (or one
    /// the host can't tell), or the host refused to reopen it. Reads that
    /// find `readers` empty go through `file`, one at a time as before.
    no_readers: AtomicBool,
    /// What the decoded-result store knows it by (`None`: its size and
    /// time could not be read; nothing of it is stored).
    id: Option<store::FileId>,
}

impl File {
    /// `seeks`: whether the drive under `file` pays for seeks (`None`: the
    /// host can't tell). Reads go side by side only where it's known not to.
    fn new(file: std::fs::File, seeks: Option<bool>, id: Option<store::FileId>) -> Self {
        File {
            file,
            readers: Mutex::new(Vec::new()),
            no_readers: AtomicBool::new(seeks != Some(false)),
            id,
        }
    }

    /// A handle of its own for one read: a returned one, else `file`
    /// reopened (`None` if the host refuses; read through `file` then).
    fn reader(&self) -> Option<std::fs::File> {
        if let Some(reader) = self.readers.lock().unwrap_or_else(|e| e.into_inner()).pop() {
            return Some(reader);
        }
        if self.no_readers.load(Ordering::Relaxed) {
            return None;
        }
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, ReOpenFile};
        const GENERIC_READ: u32 = 0x8000_0000;
        // SAFETY: `file` is an open handle; the new one is ours alone.
        let handle =
            unsafe { ReOpenFile(self.file.as_raw_handle(), GENERIC_READ, FILE_SHARE_READ, 0) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            if !self.no_readers.swap(true, Ordering::Relaxed) {
                tracing::debug!(error = %std::io::Error::last_os_error(), "dstorage: reopening a file failed");
            }
            return None;
        }
        // SAFETY: a handle we just opened and nobody else owns.
        Some(unsafe { std::fs::File::from_raw_handle(handle) })
    }
}

/// Whether the drive under `file` pays for seeks (a spinning disk), where
/// reads side by side could cost more seeks than they save. `None` if the
/// host can't tell.
fn seek_penalty(file: &std::fs::File) -> Option<bool> {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetFinalPathNameByHandleW, OPEN_EXISTING,
        VOLUME_NAME_GUID,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{
        DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery,
        STORAGE_PROPERTY_QUERY, StorageDeviceSeekPenaltyProperty,
    };
    // `\\?\Volume{...}\the\path`: the volume is the part before the 4th `\`.
    let mut path = vec![0u16; 512];
    loop {
        // SAFETY: `path` holds `path.len()` characters.
        let n = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                path.as_mut_ptr(),
                path.len() as u32,
                VOLUME_NAME_GUID,
            )
        } as usize;
        match n {
            0 => return None,
            n if n >= path.len() => path.resize(n + 1, 0),
            n => break path.truncate(n),
        }
    }
    let end = path
        .iter()
        .enumerate()
        .filter(|&(_, &c)| c == u16::from(b'\\'))
        .nth(3)?
        .0;
    path.truncate(end);
    path.push(0);
    // SAFETY: a NUL-terminated path; no access is asked, only queries.
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    // SAFETY: a handle we just opened and nobody else owns; closed on drop.
    let volume = unsafe { std::fs::File::from_raw_handle(handle) };
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut answer = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    let mut size = 0u32;
    // SAFETY: both buffers are the sizes passed; the call is synchronous.
    let ok = unsafe {
        DeviceIoControl(
            volume.as_raw_handle(),
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&raw const query).cast(),
            size_of_val(&query) as u32,
            (&raw mut answer).cast(),
            size_of_val(&answer) as u32,
            &mut size,
            std::ptr::null_mut(),
        )
    };
    (ok != 0 && size as usize >= size_of_val(&answer)).then_some(answer.IncursSeekPenalty)
}

static FILE_VTABLE: Methods<8> = Methods([
    missing::<0> as *const (),
    add_ref_instance::<File> as *const (),
    release::<File> as *const (),
    missing::<3> as *const (),
    missing::<4> as *const (),
    missing::<5> as *const (),
    missing::<6> as *const (),
    missing::<7> as *const (),
]);

// Status arrays.

struct StatusArray {
    entries: Box<[AtomicI32]>,
}

type Array = *mut Instance<StatusArray>;

/// The result of the requests before entry `index`: pending, the first
/// failure, or success.
extern "system" fn status_result(this: Array, index: u32) -> HRESULT {
    // SAFETY: an array we created and the title still holds.
    let entries = &unsafe { &*this }.state.entries;
    entries
        .get(index as usize)
        .map_or(E_INVALIDARG, |e| e.load(Ordering::Acquire))
}

/// The title polls this (entry 0, a `Sleep(1)` loop) and never
/// reads the result itself.
extern "system" fn is_complete(this: Array, index: u32) -> bool {
    let done = status_result(this, index) != E_PENDING;
    if !help::on() {
        return done;
    }
    help::polled(this as usize, index, done)
}

/// bandaid, `TEMPO_STORAGE_HELP=1` (off by default): storage the title waits for is not left to the
/// slow side. In the slowest frames the title stands at a status entry (its `Sleep(1)` loop over
/// `IsComplete`) while the storage worker that would end it stands ready with no processor. A thread that asks
/// about the same pending entry twice in a row waits for it: it runs the entry's earliest read no worker has begun
/// itself (as a worker would); when every read before the entry has begun, the workers running them are raised to
/// the title's level and the fast class until their read is done ([`tempo_gpu::waited_thread`]). Reads nobody waits
/// for stay with the workers as they are placed. Counted: waits, their ms, reads run by a waiting thread, workers
/// raised.
/// bandaid (`TEMPO_STORAGE_WAKE=1`): the title's `Sleep(ms)` on this thread, taken here if it polls a pending status
/// entry (see `help::wake_on`); false: the caller sleeps as before.
pub(crate) fn sleep_for_status(ms: u32) -> bool {
    help::sleep_for_status(ms)
}

mod help {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

    pub(super) fn on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| {
            let on = std::env::var("TEMPO_STORAGE_HELP").is_ok_and(|v| v.trim() == "1") || tempo_gpu::demand_on();
            if on {
                tracing::info!(
                    "dstorage: a title thread that waits at a status entry runs its earliest unbegun read itself, or has \
                     the workers on its reads raised (TEMPO_STORAGE_HELP=1)"
                );
                let _ = std::thread::Builder::new().name("tempo-storage-help".into()).spawn(report);
            }
            on
        })
    }

    /// Waits seen to their end, their microseconds, reads run by a waiting thread, workers raised.
    static N: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
    /// The workers' handles (to raise them) and whether each is raised now.
    pub(super) static WORKERS: Mutex<Vec<isize>> = Mutex::new(Vec::new());
    pub(super) static RAISED: [AtomicBool; 64] = [const { AtomicBool::new(false) }; 64];

    thread_local! {
        /// The entry this thread asked about last while it was pending, and when it first did.
        static ASKED: std::cell::Cell<(usize, u32, Option<std::time::Instant>)> = const { std::cell::Cell::new((0, 0, None)) };
    }

    /// The title asked whether entry `index` of `array` is complete, and it was (`done`) or not: the answer, after
    /// the help a wait gets.
    pub(super) fn polled(array: usize, index: u32, done: bool) -> bool {
        let (a, i, since) = ASKED.get();
        let same = a == array && i == index && since.is_some();
        if done {
            if same {
                if let Some(since) = since {
                    let waited = since.elapsed();
                    N[0].fetch_add(1, Relaxed);
                    N[1].fetch_add(waited.as_micros() as u64, Relaxed);
                    // bandaid (`TEMPO_PAR_WAITS`): by the waiting thread.
                    tempo_gpu::wait_by_thread(tempo_gpu::WAIT_STORAGE, waited.as_nanos() as u64);
                }
                ASKED.set((0, 0, None));
            }
            return true;
        }
        if !same {
            ASKED.set((array, index, Some(std::time::Instant::now())));
            return false;
        }
        help(array, index);
        status_result(array as Array, index) != E_PENDING
    }

    /// One step of help for the wait at entry `index` of `array`.
    fn help(array: usize, index: u32) {
        let Some(scheduler) = scheduler() else { return };
        let mut lanes = scheduler.lock();
        let found = lanes.lanes.iter().find_map(|(id, l)| {
            l.statuses
                .iter()
                .find(|(_, st)| st.array as usize == array && st.index == index)
                .map(|(seq, _)| (*id, *seq))
        });
        let Some((id, seq)) = found else { return };
        let Some(lane) = lanes.lanes.get_mut(&id) else {
            return;
        };
        lane.waited = true;
        if lane.reads.front().is_some_and(|r| r.0 < seq) {
            let Some((rseq, request, queued, into)) = lane.reads.pop_front() else {
                return;
            };
            lane.running.insert(rseq, request.address_destination());
            let staging = staging_bytes(&request);
            lanes.staged += staging;
            let job = Job {
                lane: id,
                seq: rseq,
                request,
                into,
                staging,
                queued,
                waited: true,
            };
            drop(lanes);
            N[2].fetch_add(1, Relaxed);
            run_job(scheduler, job);
            return;
        }
        // (Raising the workers on its reads: with `TEMPO_PLACE=demand` only.)
        if !tempo_gpu::demand_on() {
            return;
        }
        let running: Vec<u64> = lane.running.range(..seq).map(|(s, _)| *s).collect();
        let raise: Vec<usize> = running
            .iter()
            .filter_map(|s| lanes.runners.get(&(id, *s)).copied())
            .collect();
        drop(lanes);
        let handles = WORKERS.lock().unwrap_or_else(|e| e.into_inner());
        for w in raise {
            if let (Some(&h), Some(r)) = (handles.get(w), RAISED.get(w))
                && h != 0
                && !r.swap(true, Relaxed)
            {
                tempo_gpu::waited_thread(h, true, true);
                N[3].fetch_add(1, Relaxed);
                tempo_gpu::DEMAND_RAISED[1].fetch_add(1, Relaxed);
            }
        }
    }

    /// After worker `w`'s read: back as it was placed, if a wait raised it.
    pub(super) fn after_job(w: usize) {
        if RAISED.get(w).is_some_and(|r| r.swap(false, Relaxed))
            && let Some(&h) = WORKERS.lock().unwrap_or_else(|e| e.into_inner()).get(w)
        {
            tempo_gpu::waited_thread(h, false, !storage_fast());
        }
    }

    /// bandaid (`TEMPO_STORAGE_WAKE=1`, off by default): the title waits at a status entry by polling
    /// `IsComplete` with `Sleep(1)` between (about 2 ms a sleep at the 1 ms timer tempo asks for). A `Sleep` of at most
    /// 2 ms on a thread whose last `IsComplete` answered pending ends when that entry is written (or when its time is
    /// up), so the title's next poll sees the completion at once. The title sees the same answers, only sooner;
    /// other sleeps are untouched.
    pub(crate) fn wake_on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| {
            let on = on() && std::env::var("TEMPO_STORAGE_WAKE").is_ok_and(|v| v.trim() == "1");
            if on {
                tracing::info!("dstorage: a title thread's Sleep(<=2) between polls of a pending status entry ends at its write (TEMPO_STORAGE_WAKE=1)");
            }
            on
        })
    }

    static WAKE: (Mutex<()>, std::sync::Condvar) = (Mutex::new(()), std::sync::Condvar::new());
    static WAKE_WAITERS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    /// Sleeps taken over, and of them ended by the write before their time.
    pub(super) static WAKES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

    /// A status entry was written: sleepers polling one are woken (each looks at its own).
    pub(super) fn status_written() {
        if WAKE_WAITERS.load(Relaxed) != 0 {
            drop(WAKE.0.lock().unwrap_or_else(|e| e.into_inner()));
            WAKE.1.notify_all();
        }
    }

    /// The title's `Sleep(ms)` on this thread: true if it was taken here (see [`wake_on`]).
    pub(crate) fn sleep_for_status(ms: u32) -> bool {
        if ms == 0 || ms > 2 || !wake_on() {
            return false;
        }
        let (array, index, since) = ASKED.get();
        if since.is_none() || array == 0 {
            return false;
        }
        let pending = || status_result(array as Array, index) == E_PENDING;
        // Only while the entry the thread polled is still pending: a thread whose entry completed since (its next
        // IsComplete has not asked yet), or that sleeps for something else, sleeps as before. (Without this the
        // title's other short sleeps on that thread returned at once, up to 75,000 sleeps a second.)
        if !pending() {
            return false;
        }
        let began = std::time::Instant::now();
        let limit = std::time::Duration::from_millis(u64::from(ms));
        WAKE_WAITERS.fetch_add(1, Relaxed);
        let mut guard = WAKE.0.lock().unwrap_or_else(|e| e.into_inner());
        while pending() {
            let left = limit.saturating_sub(began.elapsed());
            if left.is_zero() {
                break;
            }
            guard = WAKE
                .1
                .wait_timeout(guard, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        drop(guard);
        WAKE_WAITERS.fetch_sub(1, Relaxed);
        WAKES[0].fetch_add(1, Relaxed);
        if began.elapsed() < limit {
            WAKES[1].fetch_add(1, Relaxed);
        }
        true
    }

    fn storage_fast() -> bool {
        std::env::var("TEMPO_STORAGE_PLACE").is_ok_and(|v| v.trim() == "fast")
    }

    fn report() {
        let mut before = tempo_gpu::frame::current();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let now = tempo_gpu::frame::current();
            let frames = now.saturating_sub(before) as f64;
            before = now;
            let v: Vec<f64> = N.iter().map(|n| n.swap(0, Relaxed) as f64).collect();
            if frames < 1.0 {
                continue;
            }
            tracing::info!(
                "bandaid storage waits (TEMPO_STORAGE_HELP=1), a frame: {:.2} title waits at a status entry, {:.2} ms \
                 waited; {:.2} reads run by the waiting thread, {:.2} workers raised while waited for; since the start (TEMPO_STORAGE_SPLIT=1) {} of {} worker reads run raised; (TEMPO_STORAGE_WAKE=1) {} sleeps taken, {} of them ended by the write",
                v[0] / frames,
                v[1] / 1e3 / frames,
                v[2] / frames,
                v[3] / frames,
                super::SPLIT_COUNTS[0].load(Relaxed),
                super::SPLIT_COUNTS[1].load(Relaxed),
                WAKES[0].load(Relaxed),
                WAKES[1].load(Relaxed),
            );
        }
    }
}

static STATUS_VTABLE: Methods<5> = Methods([
    missing::<0> as *const (),
    add_ref_instance::<StatusArray> as *const (),
    release::<StatusArray> as *const (),
    is_complete as *const (),   // 0x18
    status_result as *const (), // 0x20
]);

// Queues.

/// A queue object: its lane in the scheduler.
struct Queue {
    id: u64,
}

impl Drop for Queue {
    fn drop(&mut self) {
        close_lane(self.id);
    }
}

type QueueRef = *const Instance<Queue>;

/// Every queue's requests, run by a pool of workers.
struct Scheduler {
    lanes: Mutex<Lanes>,
    /// Requests to start, or staging space freed.
    work: Condvar,
    /// A request finished (for full queues and `close`).
    finished: Condvar,
}

/// Priority weights per class (low, normal, high and real-time), as the
/// console's: about 10x per level, counted against request sizes.
const COST: [u64; 3] = [100, 10, 1];
/// The console's default staging buffer.
const STAGING: u64 = 32 << 20;

struct Lanes {
    lanes: HashMap<u64, Lane>,
    next_id: u64,
    /// Submission order over all queues.
    next_seq: u64,
    /// Bytes of staging held by running requests, and the limit.
    staged: u64,
    staging: u64,
    /// A start waited for staging space since the last finish.
    starved: bool,
    /// Weighted round robin: each class's virtual time (bytes × cost), and
    /// the time of the last start; within a class, the lane clock of the
    /// last start.
    clock: [u64; 3],
    now: u64,
    lane_now: [u64; 3],
    /// bandaid (`TEMPO_STORAGE_HELP=1`): the worker running each read (lane, sequence number).
    runners: HashMap<(u64, u64), usize>,
}

/// A queue's requests in the scheduler.
struct Lane {
    class: usize,
    capacity: usize,
    /// Bytes started, for round robin among the lanes of a class.
    clock: u64,
    /// Enqueued, not yet submitted.
    unsubmitted: Vec<Command>,
    /// Submitted, by sequence number: reads not started (with when they
    /// were submitted, and their destination: [`Command::Read`]), status
    /// entries not written, reads running, and failures not yet reported.
    reads: VecDeque<(u64, QueuedRequest, Stamp, Option<Destination>)>,
    statuses: VecDeque<(u64, Status)>,
    /// Reads running, each with its destination range if it names an
    /// address ([`Request::address_destination`]).
    running: BTreeMap<u64, Option<(usize, usize)>>,
    failures: BTreeMap<u64, HRESULT>,
    closed: bool,
    /// bandaid (`TEMPO_STORAGE_HELP=1`): a title thread waits at one of its status entries: its reads start first.
    waited: bool,
}

// SAFETY: requests point into title memory and our own objects; file sources
// and status arrays count their references atomically, and title buffers stay
// valid until the title has seen them complete.
unsafe impl Send for Lane {}

/// A read a worker runs.
struct Job {
    lane: u64,
    seq: u64,
    request: QueuedRequest,
    /// Its destination ([`Command::Read`]), taken when it has run.
    into: Option<Destination>,
    staging: u64,
    queued: Stamp,
    /// bandaid (`TEMPO_STORAGE_SPLIT=1`): started from a lane a title thread waits at.
    waited: bool,
}

// SAFETY: as for `Lane`.
unsafe impl Send for Job {}

/// bandaid (`TEMPO_STORAGE_SPLIT=1`, off by default): the storage workers stay on the slow side (the
/// throughput sets, `TEMPO_XLATE_PLACE=slow-first`; on a processor with one class of cores nothing changes) for reads
/// nobody waits on, so their inflate does not take cores from the translators in streaming; a worker that starts a
/// read of a lane the title waits at (its reads go first already, `TEMPO_STORAGE_HELP=1`) runs it as chain work
/// (raised, fast side) and goes back after. Ordering by waited / not waited, fixed; no demand placement.
fn split() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("TEMPO_STORAGE_SPLIT").is_ok_and(|v| v.trim() == "1") && help::on();
        if on {
            tracing::info!("dstorage: reads nobody waits on run on the slow side, reads the title waits on raised (TEMPO_STORAGE_SPLIT=1)");
        }
        on
    })
}

/// Since the start: reads started raised (`TEMPO_STORAGE_SPLIT=1`), and all reads the workers started.
static SPLIT_COUNTS: [std::sync::atomic::AtomicU64; 2] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// The scheduler, with its workers started on first use; `None` if not
/// even one worker could start.
fn scheduler() -> Option<&'static Scheduler> {
    static SCHEDULER: OnceLock<Option<Scheduler>> = OnceLock::new();
    static STARTED: std::sync::Once = std::sync::Once::new();
    let scheduler = SCHEDULER
        .get_or_init(|| {
            Some(Scheduler {
                lanes: Mutex::new(Lanes {
                    lanes: HashMap::new(),
                    next_id: 0,
                    next_seq: 0,
                    staged: 0,
                    staging: STAGING,
                    starved: false,
                    clock: [0; 3],
                    now: 0,
                    lane_now: [0; 3],
                    runners: HashMap::new(),
                }),
                work: Condvar::new(),
                finished: Condvar::new(),
            })
        })
        .as_ref()?;
    STARTED.call_once(|| {
        // bandaid (`TEMPO_THREADS_AUTO=1`; DropItLikeItsHot's `cpu_budget`, larp-dilih 1.1 `cpus.rs`): half the
        // process's logical processors, 2 to 8, from the host's topology.
        let workers = if tempo_gpu::cpus::auto() {
            tempo_gpu::cpus::threads(tempo_gpu::cpus::Pool::Storage)
        } else {
            std::thread::available_parallelism().map_or(4, |n| n.get())
        };
        let started = (0..workers)
            .filter(|&i| {
                std::thread::Builder::new()
                    .name(format!("dstorage {i}"))
                    .spawn(move || work(scheduler, i))
                    .is_ok()
            })
            .count();
        tracing::debug!(workers = started, "dstorage: workers");
        #[cfg(feature = "diagnostics")]
        tempo_gpu::on_report(stats::report);
    });
    Some(scheduler)
}

impl Scheduler {
    fn lock(&self) -> MutexGuard<'_, Lanes> {
        self.lanes.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Keeps BCPack requests' decoded bytes in `dir` (a folder of the cache)
/// across runs ([`store`]).
pub fn use_cache(dir: std::path::PathBuf) {
    store::open(dir);
}

/// Requests waiting for a worker and running, over every queue.
#[cfg(feature = "diagnostics")]
fn depth_now() -> (usize, usize) {
    let Some(scheduler) = scheduler() else {
        return (0, 0);
    };
    let lanes = scheduler.lock();
    lanes
        .lanes
        .values()
        .fold((0, 0), |(w, r), l| (w + l.reads.len(), r + l.running.len()))
}

/// A worker: runs the next read of the most deserving queue.
fn work(scheduler: &'static Scheduler, me: usize) {
    // bandaid (`TEMPO_XLATE_PLACE=slow-first`): storage work prefers the efficient processors.
    tempo_gpu::throughput_thread();
    // bandaid (`TEMPO_STORAGE_HELP=1`): a handle to raise this worker with while the title waits for its read.
    if help::on() {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn OpenThread(access: u32, inherit: i32, id: u32) -> isize;
            fn GetCurrentThreadId() -> u32;
        }
        // THREAD_SET_INFORMATION | THREAD_QUERY_INFORMATION. SAFETY: plain calls.
        let h = unsafe { OpenThread(0x0060, 0, GetCurrentThreadId()) };
        let mut w = help::WORKERS.lock().unwrap_or_else(|e| e.into_inner());
        if w.len() <= me {
            w.resize(me + 1, 0);
        }
        w[me] = h;
    }
    let mut lanes = scheduler.lock();
    loop {
        let Some(job) = lanes.start() else {
            lanes = scheduler
                .work
                .wait(lanes)
                .unwrap_or_else(|e| e.into_inner());
            continue;
        };
        if help::on() {
            lanes.runners.insert((job.lane, job.seq), me);
        }
        drop(lanes);
        let raised = split() && job.waited;
        let handle = if split() {
            help::WORKERS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(me)
                .copied()
                .unwrap_or(0)
        } else {
            0
        };
        if split() {
            SPLIT_COUNTS[1].fetch_add(1, Ordering::Relaxed);
        }
        if raised && handle != 0 {
            SPLIT_COUNTS[0].fetch_add(1, Ordering::Relaxed);
            tempo_gpu::waited_thread(handle, true, true);
        }
        run_job(scheduler, job);
        if raised && handle != 0 {
            tempo_gpu::waited_thread(handle, false, true);
        }
        help::after_job(me);
        lanes = scheduler.lock();
    }
}

/// Runs a started read `job` and finishes it (a worker's, or a waiting title thread's with `TEMPO_STORAGE_HELP=1`).
fn run_job(scheduler: &'static Scheduler, mut job: Job) {
    {
        stats::started(job.queued);
        // A panic in the request or the landing fails the request instead
        // of killing this worker, after whose death no job of its running
        // ones would finish. Neither runs with the scheduler lock held.
        let mut result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            execute(&job.request, job.into.as_ref())
        }))
        .unwrap_or_else(|_| {
            tracing::error!(
                lane = job.lane,
                seq = job.seq,
                name = text(job.request.name),
                "dstorage: request panicked; failing it and keeping the worker"
            );
            Err(WORKER_PANICKED)
        });
        // A read into a mip handle's transient buffer: its bytes are in
        // (or failed), and the buffer it completes is detiled and its copy
        // queued here, before the status entry after it is written
        // (`Lanes::finish`): a view the title writes after the status never
        // names a level whose copy is not queued. Its hold on the buffer's
        // memory goes with it.
        if let Some(into) = job.into.take() {
            let ok = result.is_ok();
            let landed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                tempo_gpu::mips::landed(into, ok)
            }));
            if landed.is_err() {
                tracing::error!(
                    lane = job.lane,
                    seq = job.seq,
                    name = text(job.request.name),
                    "dstorage: landing a read panicked; failing the request and keeping the worker"
                );
                result = Err(WORKER_PANICKED);
            }
        }
        stats::finished(&job.request, *result.as_ref().unwrap_or(&Served::Failed));
        // bandaid (counted only with TEMPO_PAR_WAITS=1): the frame's storage requests, for naming a hitch.
        tempo_gpu::par_storage(u64::from(job.request.destination_size));
        // Release the file handle before taking the scheduler lock and before
        // `Lanes::finish` publishes status completion.
        job.request.release_file();
        let mut lanes = scheduler.lock();
        lanes.runners.remove(&(job.lane, job.seq));
        lanes.finish(&job, result.map(drop));
        if std::mem::take(&mut lanes.starved) {
            scheduler.work.notify_all();
        }
        scheduler.finished.notify_all();
    }
}

impl Lanes {
    /// Starts the next read of the class with the least virtual time, from
    /// its lane that has started the fewest bytes, if the staging buffer
    /// has room for it (or nothing else holds any).
    fn start(&mut self) -> Option<Job> {
        let busy = || self.lanes.iter().filter(|(_, l)| !l.reads.is_empty());
        // bandaid (`TEMPO_STORAGE_HELP=1`): a lane the title waits at goes first.
        let waited = busy()
            .filter(|(_, l)| l.waited)
            .filter_map(|(&id, l)| Some((l.reads.front()?.0, id, l.class)))
            .min();
        let (id, class) = match waited {
            Some((_, id, class)) => (id, class),
            None => {
                let (_, class) = busy().map(|(_, l)| (self.clock[l.class], l.class)).min()?;
                let (_, _, id) = busy()
                    .filter(|(_, l)| l.class == class)
                    .filter_map(|(&id, l)| Some((l.clock, l.reads.front()?.0, id)))
                    .min()?;
                (id, class)
            }
        };
        let lane = self.lanes.get_mut(&id)?;
        let staging = staging_bytes(&lane.reads.front()?.1);
        if self.staged > 0 && self.staged + staging > self.staging {
            self.starved = true;
            stats::refused();
            return None;
        }
        let lane_waited = lane.waited;
        let (seq, request, queued, into) = lane.reads.pop_front()?;
        lane.running.insert(seq, request.address_destination());
        self.staged += staging;
        let size = u64::from(request.destination_size.max(request.source_size)).max(1);
        self.now = self.clock[class];
        self.clock[class] += size * COST[class];
        self.lane_now[class] = lane.clock;
        lane.clock += size;
        Some(Job {
            lane: id,
            seq,
            request,
            into,
            staging,
            queued,
            waited: lane_waited,
        })
    }

    fn finish(&mut self, job: &Job, result: Result<(), HRESULT>) {
        self.staged -= job.staging;
        if let Some(lane) = self.lanes.get_mut(&job.lane) {
            lane.running.remove(&job.seq);
            if let Err(hr) = result {
                lane.failures.insert(job.seq, hr);
            }
            lane.flush();
        }
    }

    /// Moves a queue's enqueued commands to the workers (on the title's
    /// Submit, or because the queue fills).
    fn submit(&mut self, id: u64) {
        let Some(class) = self.lanes.get(&id).map(|l| l.class) else {
            return;
        };
        // A class that had nothing waiting starts from now, not from the
        // credit it left behind.
        if !self
            .lanes
            .values()
            .any(|l| l.class == class && !l.reads.is_empty())
        {
            self.clock[class] = self.clock[class].max(self.now);
        }
        let Some(lane) = self.lanes.get_mut(&id) else {
            return;
        };
        if lane.reads.is_empty() {
            lane.clock = lane.clock.max(self.lane_now[class]);
        }
        let now = Stamp::now();
        for command in std::mem::take(&mut lane.unsubmitted) {
            let seq = self.next_seq;
            self.next_seq += 1;
            match command {
                Command::Read(request, into) => lane.reads.push_back((seq, request, now, into)),
                Command::Status(mut status) => {
                    status.submitted = now;
                    lane.statuses.push_back((seq, status));
                }
            }
        }
        lane.flush();
        stats::depth(self.lanes.values().map(|l| l.reads.len()).sum());
    }
}

impl Lane {
    fn new(priority: i8, capacity: u16) -> Lane {
        Lane {
            class: priority.clamp(-1, 1).wrapping_add(1) as usize,
            capacity: usize::from(capacity),
            clock: 0,
            unsubmitted: Vec::new(),
            reads: VecDeque::new(),
            statuses: VecDeque::new(),
            running: BTreeMap::new(),
            failures: BTreeMap::new(),
            closed: false,
            waited: false,
        }
    }

    /// Requests and status entries held, submitted or not.
    fn entries(&self) -> usize {
        self.unsubmitted.len() + self.reads.len() + self.statuses.len() + self.running.len()
    }

    /// Writes the status entries whose earlier reads have all finished.
    fn flush(&mut self) {
        while let Some(&(seq, _)) = self.statuses.front() {
            let waiting = self.reads.front().map(|r| r.0);
            if waiting
                .into_iter()
                .chain(self.running.first_key_value().map(|r| *r.0))
                .any(|s| s < seq)
            {
                return;
            }
            let Some((_, status)) = self.statuses.pop_front() else {
                return;
            };
            let later = self.failures.split_off(&seq);
            let first = std::mem::replace(&mut self.failures, later)
                .into_values()
                .next();
            status
                .entry()
                .store(first.unwrap_or(S_OK), Ordering::Release);
            help::status_written();
            self.waited = false;
            stats::status_written(status.submitted);
        }
    }
}

/// Staging bytes a request holds while it runs: what it buffers between
/// the file and the destination. Raw reads go straight to their
/// destination, memory sources need none (as on the console).
fn staging_bytes(request: &Request) -> u64 {
    let buffered = request.options & (ZLIB | BCPACK) != 0;
    if buffered && request.options & MEMORY_SOURCE == 0 {
        u64::from(request.source_size)
    } else {
        0
    }
}

/// Notifies `tempo_gpu::mips` that an unrun read's transient mip buffer failed
/// so its buffer and open mip-change counter are released. Must be called
/// without holding the scheduler lock.
fn drop_unrun(command: Command) {
    if let Command::Read(_, Some(into)) = command {
        tempo_gpu::mips::landed(into, false);
    }
}

/// Ends a queue: what was not started is dropped, and this waits for the
/// reads already running (they write title memory).
fn close_lane(id: u64) {
    let Some(scheduler) = scheduler() else {
        return;
    };
    let mut lanes = scheduler.lock();
    let Some(lane) = lanes.lanes.get_mut(&id) else {
        return;
    };
    lane.closed = true;
    let mut dropped = Vec::new();
    // (their file references are released outside the scheduler lock)
    let mut dropped_requests = Vec::new();
    for command in lane.unsubmitted.drain(..) {
        if let Command::Read(r, into) = command {
            dropped_requests.push(r);
            if let Some(into) = into {
                dropped.push(into);
            }
        }
    }
    for (_, r, _, into) in lane.reads.drain(..) {
        dropped_requests.push(r);
        if let Some(into) = into {
            dropped.push(into);
        }
    }
    lane.statuses.clear(); // releases their arrays
    while lanes.lanes.get(&id).is_some_and(|l| !l.running.is_empty()) {
        lanes = scheduler
            .finished
            .wait(lanes)
            .unwrap_or_else(|e| e.into_inner());
    }
    lanes.lanes.remove(&id);
    scheduler.finished.notify_all();
    drop(lanes);
    drop(dropped_requests);
    for into in dropped {
        tempo_gpu::mips::landed(into, false);
    }
}

/// A read request as the title builds it, 0x48 bytes.
#[repr(C)]
#[derive(Clone, Copy)]
struct Request {
    options: u64,
    /// An address, or with `PAGE_DESTINATION` an array of 64 KiB page
    /// numbers (such a request fails, [`execute`]).
    destination: *mut c_void,
    /// With `PAGE_DESTINATION`, the low 16 bits are where in the first page
    /// the destination starts.
    _page_offset: u64,
    destination_size: u32,
    /// Our file object, or with `MEMORY_SOURCE` an address.
    source: *const c_void,
    offset: u64,
    source_size: u32,
    /// Compressed size between two decompression stages; unused here.
    intermediate_size: u32,
    /// Matched by cancellation; the title leaves it 0.
    tag: u64,
    name: *const c_char,
}

impl Request {
    /// The range of title memory the read writes, if it names it by address
    /// (not with `PAGE_DESTINATION`).
    fn address_destination(&self) -> Option<(usize, usize)> {
        (self.options & PAGE_DESTINATION == 0)
            .then_some((self.destination as usize, self.destination_size as usize))
    }

    /// Our file object for a file-backed request (`None` for memory sources,
    /// unsupported options that never dereference `source`, or null).
    fn file_source(&self) -> Option<*mut Instance<File>> {
        (self.options & !(ZLIB | BCPACK) == 0 && !self.source.is_null())
            .then(|| self.source.cast_mut().cast())
    }
}

// From LarpCity 45a1509f (#5461, GPL-3.0-or-later).
/// A queued read request, holding a reference on its file source (if any) so
/// releasing an `IDStorageFile` after enqueueing cannot free it while the
/// request is still queued or running.
struct QueuedRequest {
    request: Request,
}

impl QueuedRequest {
    fn new(request: Request) -> Self {
        if let Some(file) = request.file_source() {
            add_ref_instance(file);
        }
        Self { request }
    }

    /// Releases the held file reference early (outside the scheduler lock and
    /// before status completion is published).
    fn release_file(&mut self) {
        if let Some(file) = self.request.file_source() {
            self.request.source = std::ptr::null();
            release(file);
        }
    }
}

impl Drop for QueuedRequest {
    fn drop(&mut self) {
        self.release_file();
    }
}

impl std::ops::Deref for QueuedRequest {
    type Target = Request;

    fn deref(&self) -> &Request {
        &self.request
    }
}

/// Whether a read the layer serves, enqueued and not finished or dropped,
/// writes title memory in `[at, at + len)` by address: the streaming
/// allocator's question before it hands a released block out again
/// (`tempo_gpu::pager` `install`).
pub fn destination_in_flight(at: usize, len: usize) -> bool {
    let Some(scheduler) = scheduler() else {
        return false;
    };
    let end = at.saturating_add(len.max(1));
    let meets = |d: Option<(usize, usize)>| {
        d.is_some_and(|(a, n)| a < end && at < a.saturating_add(n.max(1)))
    };
    let lanes = scheduler.lock();
    lanes.lanes.values().any(|l| {
        l.unsubmitted
            .iter()
            .any(|c| matches!(c, Command::Read(r, _) if meets(r.address_destination())))
            || l.reads.iter().any(|r| meets(r.1.address_destination()))
            || l.running.values().any(|&d| meets(d))
    })
}

// Request options.
/// Inflate zlib (RFC 1950) data.
const ZLIB: u64 = 1;
/// Bits 1-4: decode BCPack data of this BC format number (0: none).
const BCPACK: u64 = 0xf << 1;
/// The destination is physical pages: the title's streaming pager's pool
/// named its pages so, and it does not run (`tempo_gpu::pager`), so every
/// read names its destination by address. A request with it fails, said
/// once ([`execute`]).
const PAGE_DESTINATION: u64 = 1 << 21;
const MEMORY_SOURCE: u64 = 1 << 22;
// Bits 5-20 select a further transform, bit 23 a source in physical pages;
// The title's packages need neither, so requests with them fail.

enum Command {
    /// A read, with where its address destination lies, asked at its
    /// enqueue (`tempo_gpu::mips::destination`; none for page
    /// destinations): from then on the request names that memory, and one
    /// in a mip handle's transient buffer holds the buffer's memory until
    /// the request has run (`tempo_gpu::mips::landed`) or is dropped
    /// unrun (a queue closed).
    Read(QueuedRequest, Option<Destination>),
    Status(Status),
}

/// A status entry to write, holding a reference on its array.
struct Status {
    array: Array,
    index: u32,
    /// When the title submitted it.
    submitted: Stamp,
}

impl Drop for Status {
    fn drop(&mut self) {
        release(self.array);
    }
}

impl Status {
    fn entry(&self) -> &AtomicI32 {
        // SAFETY: we hold a reference; the index was checked when enqueued.
        &unsafe { &*self.array }.state.entries[self.index as usize]
    }
}

extern "system" fn enqueue_request(this: QueueRef, request: *const Request) {
    // SAFETY: the title passes its request (null tolerated).
    let Some(&request) = (unsafe { request.as_ref() }) else {
        return;
    };
    let into = request
        .address_destination()
        .map(|(at, len)| tempo_gpu::mips::destination(at, len));
    queue(this, Command::Read(QueuedRequest::new(request), into));
}

extern "system" fn enqueue_status(this: QueueRef, array: Array, index: u32) {
    // SAFETY: the title passes an array we created (null tolerated).
    let Some(entries) = (unsafe { array.as_ref() }).map(|a| &a.state.entries) else {
        return;
    };
    let Some(entry) = entries.get(index as usize) else {
        tracing::warn!(index, "dstorage: status entry out of range");
        return;
    };
    entry.store(E_PENDING, Ordering::Release);
    add_ref_instance(array);
    queue(
        this,
        Command::Status(Status {
            array,
            index,
            submitted: Stamp::now(),
        }),
    );
}

/// Adds a command to the queue; blocks while the queue is full. A queue's
/// requests start at the title's Submit and not before.
///
/// The title fills a batch of up to 4,095 requests into a queue of 4,159
/// (`g_xmem_stream_batch_request_limit` 4095, set by sub_1428CB7D0; the
/// queue line in the log says its capacity) and only at its own Submit
/// (`xmem_pager_submit_vfn` 0x1400E88F0) makes their destinations: first
/// `xmem_pager_flush` 0x140F2C470 maps the batch's pages in its CPU window
/// (`XMemMapPhysicalPagesScatter`) and its GPU window (the page-mapping
/// copies) and writes each mapped page's physical frame into
/// `g_xmem_pager_page_frames` (`xmem_pager_set_page_frame` 0x1455AA6A0,
/// called only there), the array a page-destination request names; then
/// it enqueues the status entry and submits. A request started before
/// that reads the page array of the last mapping of those pages (no code
/// clears an entry when a page is unmapped: `xmem_pager_take_page_frame`
/// 0x14221BA60 leaves it) or zeros (`filled`), and an address destination
/// in the CPU window is written before its pages are mapped there: the
/// bytes go to the pages of the range's previous owner, and the pages the
/// title's resource gets keep what they held. The title sees the request
/// complete all the same and places the resource.
///
/// A queue submits on its own only when it is full and the title could
/// otherwise wait for room forever (never with the title's batches, which
/// fit).
fn queue(this: QueueRef, command: Command) {
    // SAFETY: a queue we created and the title still holds.
    let id = unsafe { &*this }.state.id;
    let Some(scheduler) = scheduler() else {
        drop_unrun(command);
        return;
    };
    let mut lanes = scheduler.lock();
    loop {
        let Some(lane) = lanes.lanes.get(&id).filter(|l| !l.closed) else {
            drop(lanes);
            drop_unrun(command);
            return; // closed: dropped (a status releases its array; mip reads land failed)
        };
        // One slot stays free, as the console's count of empty slots says.
        if lane.entries() + 1 < lane.capacity.max(2) {
            break;
        }
        // Full with commands the title has not submitted: nothing would
        // ever make room. They go now.
        if !lane.unsubmitted.is_empty() {
            lanes.submit(id);
            scheduler.work.notify_all();
            continue;
        }
        lanes = scheduler
            .finished
            .wait(lanes)
            .unwrap_or_else(|e| e.into_inner());
    }
    let Some(lane) = lanes.lanes.get_mut(&id) else {
        return;
    };
    lane.unsubmitted.push(command);
}

extern "system" fn submit(this: QueueRef) {
    let _zone = tempo_tracy::zone!("dstorage: the title submits");
    // SAFETY: as above.
    let id = unsafe { &*this }.state.id;
    let Some(scheduler) = scheduler() else {
        return;
    };
    let mut lanes = scheduler.lock();
    let pending = lanes.lanes.get(&id).map_or(0, |l| l.unsubmitted.len());
    tracing::trace!(commands = pending, "dstorage: submit");
    lanes.submit(id);
    scheduler.work.notify_all();
}

/// Ends the queue whatever its reference count: what was not started never
/// completes, and this returns once the reads already running have
/// finished. The title calls this, not `Release`.
extern "system" fn close(this: QueueRef) {
    // SAFETY: as above.
    close_lane(unsafe { &*this }.state.id);
}

/// Says why a request failed; its result.
fn fail(request: &Request, hr: HRESULT, why: &str) -> HRESULT {
    tracing::warn!(
        options = format_args!("{:#x}", request.options),
        offset = request.offset,
        source_size = request.source_size,
        destination_size = request.destination_size,
        intermediate_size = request.intermediate_size,
        tag = request.tag,
        name = text(request.name),
        hr = format_args!("{:#010x}", hr as u32),
        "dstorage: request failed: {why}"
    );
    hr
}

/// Reads, inflates and/or unpacks, and writes one request; how it was
/// served.
/// bandaid, `TEMPO_DSTORAGE_READ_FIRST=1` (off by default; yyc160, larp-homie af51f8f, via larp-dilih 1.1): a plain
/// file read finishes before the title's guarded pages are opened.
fn read_first() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("TEMPO_DSTORAGE_READ_FIRST").is_ok_and(|v| v.trim() == "1"))
}

fn execute(request: &Request, into: Option<&Destination>) -> Result<Served, HRESULT> {
    let _zone = tempo_tracy::zone!("dstorage: request", "{} B", request.destination_size);
    let options = request.options;
    let fail = |hr: HRESULT, why: &str| fail(request, hr, why);
    if options & PAGE_DESTINATION != 0 {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::error!(
                options = format_args!("{options:#x}"),
                destination_size = request.destination_size,
                name = text(request.name),
                "dstorage: requests that name their destination by physical pages are not supported: they fail \
                 with their destinations unwritten"
            );
        });
        return Err(E_NOTIMPL);
    }
    if options & !(ZLIB | BCPACK | MEMORY_SOURCE) != 0 {
        return Err(fail(E_NOTIMPL, "unsupported options"));
    }
    if request.source.is_null() || request.destination.is_null() {
        return Err(fail(E_INVALIDARG, "no source or destination"));
    }
    let bc = ((options & BCPACK) >> 1) as u8;
    let size = request.destination_size as usize;
    if options & (ZLIB | BCPACK) == 0 {
        if request.source_size > request.destination_size {
            return Err(fail(E_INVALIDARG, "source larger than destination"));
        }
        let size = request.source_size as usize;
        // A file read into a title address is the kernel's write, and the
        // kernel does not fault into the GPU side's guard: a block guarded
        // again between `kernel_write_begins` and the read (the guard over all
        // the views of a page protects other views from other threads) made
        // the read fail with ERROR_INVALID_USER_BUFFER, and the title stops
        // at the failed request (seconds after the
        // world's first frame). It is read beside and copied in: our copy
        // faults into the guard like the title's own writes.
        let bounce = options & MEMORY_SOURCE == 0;
        // bandaid (`TEMPO_DSTORAGE_READ_FIRST=1`; yyc160, larp-homie af51f8f, as larp-dilih 1.1 carries it): the file
        // is read before the title pages are opened, so they are not open through the disk wait.
        if bounce && read_first() {
            if !matches!(into, Some(Destination::Title | Destination::Buffer(_))) {
                return Err(fail(E_INVALIDARG, "copying"));
            }
            let mut data = Scratch::sized(size);
            read_into(request, &mut data).map_err(|hr| fail(hr, "reading the plain source"))?;
            return stats::timed(Phase::Write, || {
                into_destination(request, into, size, |out| {
                    out.copy_from_slice(&data);
                    Ok(size)
                })
            })
            .map(|()| Served::Plain)
            .map_err(|hr| fail(hr, "copying"));
        }
        return stats::timed(Phase::Write, || {
            into_destination(request, into, size, |out| {
                if !bounce {
                    return read_into(request, out).map(|()| size);
                }
                let mut data = Scratch::sized(size);
                read_into(request, &mut data)?;
                out.copy_from_slice(&data);
                Ok(size)
            })
        })
        .map(|()| Served::Plain)
        .map_err(|hr| fail(hr, "copying"));
    }
    let tables = if bc != 0 {
        Some(bcpack_tables()?)
    } else {
        None
    };
    // The store: a BCPack request from a file it holds is written from
    // there, through the same destination path as a decode.
    let wanted = store::wanted(request, file_id(request));
    // bandaid (`TEMPO_DSTORAGE_HIT_DIRECT=1`; DropItLikeItsHot 0d6870a78, as larp-dilih 1.1 carries it): into a
    // transient buffer, our own memory, the record is read straight in (a bad one is decoded over). A title address
    // keeps the copy: the kernel's read does not fault into the guards.
    let direct = store::direct() && !store::check() && matches!(into, Some(Destination::Buffer(_)));
    let stored = match &wanted {
        Some(w) if direct => match stats::timed(Phase::Store, || w.find()) {
            Some(loc) if loc.decoded_len() <= size => {
                let read = stats::timed(Phase::Store, || {
                    into_destination(request, into, size, |out| {
                        w.fetch_into(loc, out).ok_or(INVALID_DATA)
                    })
                });
                if read.is_ok() {
                    return Ok(Served::Stored);
                }
                None
            }
            Some(loc) => stats::timed(Phase::Store, || w.fetch(loc)),
            None => None,
        },
        Some(w) => stats::timed(Phase::Store, || w.get()),
        None => None,
    };
    if let (Some(wanted), Some(stored)) = (&wanted, stored) {
        let bytes = stored.bytes();
        if store::check() {
            let mut decoded = vec![0; size];
            let n = unpacked_source(request, bc)
                .and_then(|source| unpack(request, bc, tables, &source, &mut decoded))
                .ok();
            wanted.checked(request, bytes, n.map(|n| &decoded[..n]));
        }
        let n = bytes.len().min(size);
        stats::timed(Phase::Write, || {
            into_destination(request, into, size, |out| {
                out[..n].copy_from_slice(&bytes[..n]);
                Ok(n)
            })
        })?;
        return Ok(Served::Stored);
    }
    repeats::seen(request);
    let source = unpacked_source(request, bc)?;
    let mut kept = None;
    stats::timed(Phase::Write, || {
        into_destination(request, into, size, |out| {
            let n = unpack(request, bc, tables, &source, out)?;
            if let Some(wanted) = &wanted {
                kept = stats::timed(Phase::Store, || wanted.keep(&out[..n]));
            }
            Ok(n)
        })
    })?;
    if let (Some(wanted), Some(kept)) = (wanted, kept) {
        wanted.put(kept);
    }
    tracing::trace!(
        options = format_args!("{options:#x}"),
        offset = request.offset,
        size,
        "dstorage: request done"
    );
    Ok(Served::Decoded)
}

/// The store's name for a request's file (none for a memory source).
fn file_id(request: &Request) -> Option<&store::FileId> {
    if request.options & MEMORY_SOURCE != 0 {
        return None;
    }
    // SAFETY: a file object we created; `QueuedRequest` holds a reference on
    // it until the request finishes.
    unsafe { &*request.source.cast::<Instance<File>>() }
        .state
        .id
        .as_ref()
}

/// A compressed request's source as the last stage takes it: read, and
/// with zlib before BCPack (the console's order) inflated.
fn unpacked_source(request: &Request, bc: u8) -> Result<Source, HRESULT> {
    let source = read_source(request).map_err(|hr| fail(request, hr, "reading the source"))?;
    if bc != 0 && request.options & ZLIB != 0 {
        let mut packed = Scratch::sized(request.intermediate_size as usize);
        let n = inflate(&source, &mut packed).map_err(|hr| fail(request, hr, "zlib"))?;
        packed.truncate(n);
        return Ok(Source::Read(packed));
    }
    Ok(source)
}

/// The last stage into `out` (the destination's size): BCPack with
/// `tables`, else zlib. Returns the bytes it produced.
fn unpack(
    request: &Request,
    bc: u8,
    tables: Option<&Tables>,
    source: &[u8],
    out: &mut [u8],
) -> Result<usize, HRESULT> {
    match tables {
        Some(tables) => stats::timed(Phase::Unpack, || bcpack::decode(bc, source, out, tables))
            .map(|()| out.len())
            .map_err(|e| fail(request, INVALID_DATA, &e.to_string())),
        None => inflate(source, out).map_err(|hr| fail(request, hr, "zlib")),
    }
}

/// Inflates a zlib stream into `out`, returning the bytes written. A stream
/// that ends short of `out` passes: the title's chunks fill it exactly, and
/// nothing says that is required.
fn inflate(source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    let _zone = tempo_tracy::zone!("dstorage: inflate");
    stats::timed(Phase::Inflate, || inflate_into(source, out))
        .or_else(|hr| inflate_unchecked(source, out).ok_or(hr))
}

/// A zlib stream whose DEFLATE data ends where it should, inside `out`, but whose Adler-32 does
/// not match the bytes it inflates to: those bytes. A package of the title's holds such a stream
/// (at 3,247,648,784: 71,271 bytes that inflate to 131,071 whose Adler-32 is 0x92a30bac, where
/// the trailer says 0x0df6ff23; observed 2026-12-11, read twice in play at the same moment), and
/// the title ends the process when the request fails, so the console's decompression gives its
/// bytes. Only the check is waived: a header that is not zlib's, or DEFLATE data that is cut
/// short, runs past `out` or is not DEFLATE, still fails. Said once, then at debug.
fn inflate_unchecked(source: &[u8], out: &mut [u8]) -> Option<usize> {
    static SAID: AtomicBool = AtomicBool::new(false);
    // RFC 1950: compression method 8, a window of at most 32 KiB, no preset dictionary, and the
    // two bytes a multiple of 31.
    let [cmf, flg, ..] = *source else {
        return None;
    };
    if cmf & 0x0f != 8
        || cmf >> 4 > 7
        || flg & 0x20 != 0
        || (u16::from(cmf) << 8 | u16::from(flg)) % 31 != 0
    {
        return None;
    }
    let mut state = zlib_rs::Inflate::new(false, 15);
    let n = inflate_with(&mut state, &source[2..], out)?;
    if SAID.swap(true, Ordering::Relaxed) {
        tracing::debug!(
            source = source.len(),
            bytes = n,
            "dstorage: a zlib stream whose Adler-32 does not match its bytes, taken"
        );
    } else {
        tracing::warn!(
            source = source.len(),
            bytes = n,
            "dstorage: a zlib stream whose Adler-32 does not match its bytes, taken as the console takes it (said once)"
        );
    }
    Some(n)
}

// ---------------------------------------------------------------- bandaid: TEMPO_INFLATE
//
// In a heavy scene the storage threads took about 47 ms of processor a frame, 57 % of it in zlib_rs's streaming
// inflate. A request's zlib stream is inflated whole into a buffer of known size, which is the case libdeflate's
// whole-buffer decompressor is made for. `TEMPO_INFLATE=libdeflate` (off by default: zlib_rs, as before) inflates with
// libdeflate 1.27 (`tempo_deflate`, built from its sources, its fast paths chosen at run time), one decompressor a
// thread; `check` inflates with both, gives zlib_rs's bytes, and compares the results exactly (DEFLATE is exact: any
// difference is an error, said). The same answers as before: the stream must end within the buffer (it may be
// shorter); anything else is invalid data. Every 5 s a line says the MB inflated a second, the ms a second and the
// MB/s of each path.

/// `TEMPO_INFLATE`: 0 zlib_rs, 1 libdeflate, 2 check; read once.
fn inflate_mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    *MODE.get_or_init(|| {
        let m = match std::env::var("TEMPO_INFLATE").as_deref().map(str::trim) {
            Ok("libdeflate") => 1,
            Ok("check") => 2,
            _ => 0,
        };
        if m != 0 {
            tracing::info!(
                mode = if m == 1 { "libdeflate" } else { "check" },
                "dstorage: zlib streams inflated with libdeflate 1.27 (TEMPO_INFLATE)"
            );
        }
        m
    })
}

/// By path (zlib_rs, libdeflate): streams, bytes out, nanoseconds; the check's streams compared and differing.
static INFLATED: [[std::sync::atomic::AtomicU64; 3]; 2] =
    [const { [const { std::sync::atomic::AtomicU64::new(0) }; 3] }; 2];
static INFLATE_CHECKED: [std::sync::atomic::AtomicU64; 2] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 2];

fn inflate_timed(
    path: usize,
    f: impl FnOnce() -> Result<usize, HRESULT>,
) -> Result<usize, HRESULT> {
    let began = std::time::Instant::now();
    let r = f();
    let c = &INFLATED[path];
    c[0].fetch_add(1, Ordering::Relaxed);
    c[1].fetch_add(*r.as_ref().unwrap_or(&0) as u64, Ordering::Relaxed);
    c[2].fetch_add(began.elapsed().as_nanos() as u64, Ordering::Relaxed);
    r
}

fn inflate_into(source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    let r = match inflate_mode() {
        0 => return inflate_zlib(source, out),
        1 => inflate_timed(1, || inflate_libdeflate(source, out)),
        _ => {
            let r = inflate_timed(0, || inflate_zlib(source, out));
            thread_local! {
                static OTHER: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
            }
            OTHER.with_borrow_mut(|other| {
                other.clear();
                other.resize(out.len(), 0);
                let s = inflate_timed(1, || inflate_libdeflate(source, other));
                INFLATE_CHECKED[0].fetch_add(1, Ordering::Relaxed);
                let same = match (&r, &s) {
                    (Ok(n), Ok(m)) => n == m && out[..*n] == other[..*m],
                    (Err(_), Err(_)) => true,
                    _ => false,
                };
                if !same && INFLATE_CHECKED[1].fetch_add(1, Ordering::Relaxed) < 8 {
                    let first = match (&r, &s) {
                        (Ok(n), Ok(m)) => out[..*n.min(m)].iter().zip(&other[..*n.min(m)]).position(|(a, b)| a != b),
                        _ => None,
                    };
                    tracing::error!(
                        source = source.len(),
                        room = out.len(),
                        zlib_rs = ?r,
                        libdeflate = ?s,
                        first_difference = ?first,
                        "dstorage (TEMPO_INFLATE=check): libdeflate and zlib_rs inflate a stream differently (the first 8 said)"
                    );
                }
            });
            r
        }
    };
    inflate_report();
    r
}

// ---------------------------------------------------------------- bandaid: storage counts
//
// Always on, cheap. (a) Repeats: a compressed request read from a file whose (file, offset, compressed size) was
// inflated or decoded already in the last 60 s and the last 2 GB of decoded bytes: its decoded MB a second against
// all, in the inflate line. (b) The inflate's speed: one stream in 16 is inflated a second time, into a warm buffer
// of the thread's own, and both are timed (MB/s into the real destination against the warm buffer), by stream size.
mod repeats {
    use super::*;
    use std::collections::{HashMap, VecDeque};
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    const WINDOW: std::time::Duration = std::time::Duration::from_secs(60);
    const BYTES: u64 = 2 << 30;
    struct Seen {
        map: HashMap<(u64, u64, u32), u32>,
        order: VecDeque<(std::time::Instant, (u64, u64, u32), u64)>,
        bytes: u64,
    }
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    /// Since the last line: decoded bytes of compressed file requests, and of repeats among them.
    pub(super) static N: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

    pub(super) fn seen(request: &Request) {
        // (Only with TEMPO_PAR_EXTRA=1 beside TEMPO_PAR_WAITS=1.)
        if request.options & (ZLIB | BCPACK) == 0 || !tempo_gpu::par_extra() {
            return;
        }
        let Some(id) = file_id(request) else { return };
        let key = (id.key(), request.offset, request.source_size);
        let size = u64::from(request.destination_size);
        let now = std::time::Instant::now();
        let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        let s = g.get_or_insert_with(|| Seen {
            map: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
        });
        while let Some(&(t, k, b)) = s.order.front() {
            if now.duration_since(t) < WINDOW && s.bytes <= BYTES {
                break;
            }
            s.order.pop_front();
            s.bytes -= b;
            if let Some(c) = s.map.get_mut(&k) {
                *c -= 1;
                if *c == 0 {
                    s.map.remove(&k);
                }
            }
        }
        let repeat = s.map.contains_key(&key);
        *s.map.entry(key).or_default() += 1;
        s.order.push_back((now, key, size));
        s.bytes += size;
        drop(g);
        N[0].fetch_add(size, Relaxed);
        if repeat {
            N[1].fetch_add(size, Relaxed);
        }
    }
}

/// Sampled streams ([`repeats`] (b)), by size (<64 KiB, 64-128, 128+): count, bytes, ns into the destination, ns
/// into a warm buffer.
static SAMPLED: [[std::sync::atomic::AtomicU64; 4]; 3] =
    [const { [const { std::sync::atomic::AtomicU64::new(0) }; 4] }; 3];

/// libdeflate, one decompressor a thread: as [`inflate_zlib`] answers. (One stream in 16 is timed against a warm
/// buffer as well: [`SAMPLED`].)
fn inflate_libdeflate(source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    thread_local! {
        static NTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        static WARM: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    // (The second inflate only with TEMPO_PAR_EXTRA=1 beside TEMPO_PAR_WAITS=1.)
    if !tempo_gpu::par_extra() {
        return inflate_libdeflate_into(source, out);
    }
    let n = NTH.get().wrapping_add(1);
    NTH.set(n);
    if !n.is_multiple_of(16) {
        return inflate_libdeflate_into(source, out);
    }
    let a = std::time::Instant::now();
    let r = inflate_libdeflate_into(source, out);
    let real = a.elapsed().as_nanos() as u64;
    if let Ok(len) = r {
        WARM.with_borrow_mut(|w| {
            if w.len() < out.len() {
                w.resize(out.len(), 0);
            }
            // (Warm: written once before, so its pages are in and not watched.)
            let b = std::time::Instant::now();
            let _ = inflate_libdeflate_into(source, &mut w[..out.len()]);
            let warm = b.elapsed().as_nanos() as u64;
            let k = match len {
                0..65536 => 0,
                65536..131072 => 1,
                _ => 2,
            };
            let s = &SAMPLED[k];
            s[0].fetch_add(1, Ordering::Relaxed);
            s[1].fetch_add(len as u64, Ordering::Relaxed);
            s[2].fetch_add(real, Ordering::Relaxed);
            s[3].fetch_add(warm, Ordering::Relaxed);
        });
    }
    r
}

fn inflate_libdeflate_into(source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    thread_local! {
        static D: std::cell::RefCell<Option<tempo_deflate::Decompressor>> = const { std::cell::RefCell::new(None) };
    }
    D.with_borrow_mut(|d| {
        if d.is_none() {
            *d = tempo_deflate::Decompressor::new();
        }
        let Some(d) = d.as_mut() else {
            tracing::debug!("dstorage: libdeflate: no decompressor");
            return Err(INVALID_DATA);
        };
        d.zlib(source, out).map_err(|e| {
            tracing::debug!(result = e.0, "dstorage: zlib stream (libdeflate)");
            INVALID_DATA
        })
    })
}

/// Every 5 s, with `TEMPO_INFLATE` set: each path's MB a second, ms a second, MB/s, and the check's counts.
fn inflate_report() {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    let Ok(mut last) = LAST.try_lock() else {
        return;
    };
    let now = std::time::Instant::now();
    let then = *last.get_or_insert(now);
    let secs = now.duration_since(then).as_secs_f64();
    if secs < 5.0 {
        return;
    }
    *last = Some(now);
    let c: [[f64; 3]; 2] = std::array::from_fn(|p| {
        std::array::from_fn(|k| INFLATED[p][k].swap(0, Ordering::Relaxed) as f64)
    });
    let line = |p: usize| {
        let [n, bytes, ns] = c[p];
        format!(
            "{:.0} streams, {:.1} MB a second, {:.1} ms a second, {:.0} MB/s",
            n / secs,
            bytes / 1e6 / secs,
            ns / 1e6 / secs,
            if ns > 0.0 {
                bytes / 1e6 / (ns / 1e9)
            } else {
                0.0
            }
        )
    };
    let rep: [f64; 2] = std::array::from_fn(|k| repeats::N[k].swap(0, Ordering::Relaxed) as f64);
    let sampled: Vec<String> = ["<64 KiB", "64-128 KiB", "128 KiB+"]
        .iter()
        .enumerate()
        .map(|(k, name)| {
            let v: [f64; 4] = std::array::from_fn(|i| SAMPLED[k][i].swap(0, Ordering::Relaxed) as f64);
            let mbs = |ns: f64| if ns > 0.0 { v[1] / 1e6 / (ns / 1e9) } else { 0.0 };
            format!("{name} {:.0} streams, {:.0} MB/s into the destination, {:.0} MB/s into a warm buffer", v[0], mbs(v[2]), mbs(v[3]))
        })
        .collect();
    tracing::info!(
        "bandaid inflate (TEMPO_INFLATE): zlib_rs {}; libdeflate {}; compared since the start {}, differing {}; compressed \
         file requests decoded {:.1} MB a second, of them repeats of one in the last 60 s / 2 GB {:.1} MB a second; one \
         stream in 16 timed twice: {}",
        line(0),
        line(1),
        INFLATE_CHECKED[0].load(Ordering::Relaxed),
        INFLATE_CHECKED[1].load(Ordering::Relaxed),
        rep[0] / 1e6 / secs,
        rep[1] / 1e6 / secs,
        sampled.join("; "),
    );
}

fn inflate_zlib(source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    thread_local! {
        static INFLATE: std::cell::RefCell<zlib_rs::Inflate> =
            std::cell::RefCell::new(zlib_rs::Inflate::new(true, 15));
    }
    INFLATE.with_borrow_mut(|state| {
        state.reset(true);
        inflate_with(state, source, out).ok_or(INVALID_DATA)
    })
}

/// Inflates `source` into `out` with `state` (a zlib stream or raw DEFLATE, as `state` was made):
/// the bytes written, where the stream ends inside `out`.
fn inflate_with(state: &mut zlib_rs::Inflate, source: &[u8], out: &mut [u8]) -> Option<usize> {
    // `Inflate::decompress` cannot distinguish a valid empty stream from
    // an insufficient buffer when `avail_out == 0`, so use a 1-byte scratch
    // destination and verify `written <= out_len` afterward.
    let out_len = out.len();
    let mut scratch = [0u8; 1];
    let dest = if out_len == 0 { &mut scratch[..] } else { out };
    let (mut in_pos, mut out_pos) = (0usize, 0usize);
    let status = loop {
        match state.decompress(
            &source[in_pos..],
            &mut dest[out_pos..],
            zlib_rs::InflateFlush::NoFlush,
        ) {
            Ok(zlib_rs::Status::StreamEnd) => break Ok(zlib_rs::Status::StreamEnd),
            Ok(zlib_rs::Status::Ok) => {
                let next_in = state.total_in() as usize;
                let next_out = state.total_out() as usize;
                if next_in == in_pos && next_out == out_pos {
                    break Ok(zlib_rs::Status::BufError);
                }
                in_pos = next_in;
                out_pos = next_out;
            }
            other => break other,
        }
    };
    let written = state.total_out() as usize;
    match status {
        Ok(zlib_rs::Status::StreamEnd) if written <= out_len => Some(written),
        other => {
            tracing::debug!(?other, "dstorage: zlib stream");
            None
        }
    }
}

/// The BCPack format's constant tables, parsed once for the process. If
/// they do not parse every BCPack request fails: one warning, then debug.
fn bcpack_tables() -> Result<&'static Tables, HRESULT> {
    static TABLES: OnceLock<Result<Tables, String>> = OnceLock::new();
    static WARNED: AtomicBool = AtomicBool::new(false);
    match TABLES.get_or_init(load_bcpack_tables) {
        Ok(tables) => Ok(tables),
        Err(why) if !WARNED.swap(true, Ordering::Relaxed) => {
            tracing::warn!("dstorage: BCPack requests fail: {why}");
            Err(E_NOTIMPL)
        }
        Err(_) => {
            tracing::trace!("dstorage: BCPack request failed: no tables");
            Err(E_NOTIMPL)
        }
    }
}

/// The tables tempo ships with.
fn load_bcpack_tables() -> Result<Tables, String> {
    Tables::builtin().map_err(|e| format!("the built-in BCPack tables: {e}"))
}

/// A compressed request's source: borrowed from memory, or read from the
/// file.
fn read_source(request: &Request) -> Result<Source, HRESULT> {
    let _zone = tempo_tracy::zone!("dstorage: read the source");
    let size = request.source_size as usize;
    if request.options & MEMORY_SOURCE != 0 {
        // SAFETY: the title's source holds `size` bytes until completion.
        let bytes = unsafe { std::slice::from_raw_parts(request.source.cast(), size) };
        return Ok(Source::Title(bytes));
    }
    let mut bytes = Scratch::sized(size);
    read_into(request, &mut bytes)?;
    Ok(Source::Read(bytes))
}

/// A compressed request's source: the title's memory, or bytes read or
/// inflated into a [`Scratch`].
enum Source {
    Title(&'static [u8]),
    Read(Scratch),
}

impl std::ops::Deref for Source {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Source::Title(bytes) => bytes,
            Source::Read(scratch) => &scratch[..],
        }
    }
}

// ---------------------------------------------------------------- bandaid: TEMPO_DSTORAGE_SCRATCH
//
// A request read beside its destination (a plain request's bounce, a compressed request's source, the zlib stage
// before BCPack) read into a buffer made for it, zeroed, and freed after: a large one fresh pages from the system
// each time, each page faulted in and zeroed by the kernel. `TEMPO_DSTORAGE_SCRATCH=1` (off by default) keeps up to
// two such buffers a storage thread, each of up to 2 MiB (at most 64 MiB over 16 threads), and reads into them
// again. Every byte read from one is written first (a read fills its buffer whole or fails; an inflate's buffer is
// cut to the bytes it wrote), so a kept buffer is not zeroed again, only what it grows by.

/// The most a kept buffer may hold.
const SCRATCH_KEEP: usize = 2 << 20;
/// Kept buffers a thread.
const SCRATCH_SPARES: usize = 2;

/// `TEMPO_DSTORAGE_SCRATCH=1`, read once.
fn scratch_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("TEMPO_DSTORAGE_SCRATCH").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::info!(
                "dstorage: requests read beside their destination into buffers each storage thread keeps (up to                  {SCRATCH_SPARES} of up to {} MiB) (TEMPO_DSTORAGE_SCRATCH=1)",
                SCRATCH_KEEP >> 20
            );
        }
        on
    })
}

thread_local! {
    static SPARES: std::cell::RefCell<Vec<Vec<u8>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Bytes a request is read or inflated into: a thread's kept buffer with the switch on, else a new one.
struct Scratch(Vec<u8>);

impl Scratch {
    /// `size` bytes. Those of a kept buffer hold what it held last: the caller writes them before reading them.
    fn sized(size: usize) -> Self {
        if !scratch_on() || size > SCRATCH_KEEP {
            return Self(vec![0; size]);
        }
        let mut bytes = SPARES.with(|s| s.borrow_mut().pop()).unwrap_or_default();
        bytes.resize(size, 0);
        Self(bytes)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if !scratch_on() || self.0.capacity() > SCRATCH_KEEP || self.0.capacity() == 0 {
            return;
        }
        let bytes = std::mem::take(&mut self.0);
        SPARES.with(|s| {
            let mut s = s.borrow_mut();
            if s.len() < SCRATCH_SPARES {
                s.push(bytes);
            }
        });
    }
}

impl std::ops::Deref for Scratch {
    type Target = Vec<u8>;
    fn deref(&self) -> &Vec<u8> {
        &self.0
    }
}

impl std::ops::DerefMut for Scratch {
    fn deref_mut(&mut self) -> &mut Vec<u8> {
        &mut self.0
    }
}

/// Fills `out` (the source size) from the request's file or memory.
fn read_into(request: &Request, out: &mut [u8]) -> Result<(), HRESULT> {
    let _zone = tempo_tracy::zone!("dstorage: read");
    stats::timed(Phase::Read, || read_from(request, out))
}

fn read_from(request: &Request, out: &mut [u8]) -> Result<(), HRESULT> {
    if request.options & MEMORY_SOURCE != 0 {
        // SAFETY: the title's source holds `out.len()` bytes until completion.
        out.copy_from_slice(unsafe {
            std::slice::from_raw_parts(request.source.cast(), out.len())
        });
        return Ok(());
    }
    // SAFETY: a file object we created; `QueuedRequest` holds a reference on
    // it until the request finishes.
    let state = &unsafe { &*request.source.cast::<Instance<File>>() }.state;
    let reader = state.reader();
    let file = reader.as_ref().unwrap_or(&state.file);
    let mut done = 0;
    let read = loop {
        if done == out.len() {
            break Ok(());
        }
        match file.seek_read(&mut out[done..], request.offset + done as u64) {
            Ok(0) => break Err(END_OF_FILE),
            Ok(n) => done += n,
            Err(error) => break Err(from_win32(&error)),
        }
    };
    if let Some(reader) = reader {
        state
            .readers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(reader);
    }
    read
}

/// Runs `fill` on the destination's first `len` bytes; `fill` returns how
/// many it produced. GPU-visible destinations are host memory like the
/// rest (GPU address = CPU address), so the address is written in place.
/// `into` is where the destination lies, asked at the request's enqueue
/// ([`Command::Read`]). One inside a mip handle's transient buffer
/// (`tempo_gpu::mips::read_into`) is the layer's own memory: written
/// there, with nothing announced. One that is a handle, or that runs past
/// such a buffer, is no memory to write: the request fails.
fn into_destination(
    request: &Request,
    into: Option<&Destination>,
    len: usize,
    fill: impl FnOnce(&mut [u8]) -> Result<usize, HRESULT>,
) -> Result<(), HRESULT> {
    let _zone = tempo_tracy::zone!("dstorage: into the destination");
    match into {
        Some(Destination::Title) => {}
        Some(Destination::Buffer(_)) => {
            // SAFETY: the buffer holds the request's `destination_size`
            // bytes, at least `len`, and the request's hold keeps them until
            // it has run.
            let out =
                unsafe { std::slice::from_raw_parts_mut(request.destination.cast::<u8>(), len) };
            return fill(out).map(drop);
        }
        // (None: a page destination, which `execute` fails before.)
        Some(Destination::Refused) | None => return Err(E_INVALIDARG),
    }
    // Opens the guarded blocks. `fill` writes from user mode (a file read is
    // read beside first, see `execute`), so a block guarded again meanwhile
    // faults into the guard instead of failing the write.
    tempo_gpu::kernel_write_begins(request.destination as usize, len);
    // SAFETY: the title's destination holds `destination_size` bytes, at
    // least `len`, and nothing else writes it until completion.
    let out = unsafe { std::slice::from_raw_parts_mut(request.destination.cast::<u8>(), len) };
    let done = fill(out);
    // The GPU side is told the bytes changed once they are in: `fill` reads
    // the file and decodes, and told before it a submission or a texture
    // drain that began meanwhile took the destination half written, with
    // nothing to tell it again. (After a failure too: part may be written.)
    tempo_gpu::kernel_wrote(request.destination as usize, len);
    done.map(drop)
}

/// Slots by the 2020 order, which the argument shapes at
/// the title's call sites match (0x18, 0x20, 0x30 and 0x40 are called).
static QUEUE_VTABLE: Methods<12> = Methods([
    missing::<0> as *const (),
    add_ref_instance::<Queue> as *const (),
    release::<Queue> as *const (),
    enqueue_request as *const (), // 0x18
    enqueue_status as *const (),  // 0x20
    missing::<5> as *const (),    // 0x28 (2020: fence signal)
    submit as *const (),          // 0x30
    missing::<7> as *const (),    // 0x38 (2020: cancel by tag)
    close as *const (),           // 0x40
    missing::<9> as *const (),    // 0x48 (2020: error event)
    missing::<10> as *const (),   // 0x50 (2020: error record)
    missing::<11> as *const (),   // 0x58 (2020: queue info)
]);

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "dstorage",
        dlls: &["xcrdapi.dll"],
        exports: vec![hle_export!(DStorageGetFactory)],
    }
}

// From LarpCity 447b9cb (GPL-3.0-or-later).
#[cfg(test)]
mod reader_tests {
    use super::*;

    /// A zlib stream of one stored block holding "hello", with `adler` as its trailer.
    fn hello(adler: u32) -> Vec<u8> {
        let mut s = vec![0x78, 0x9c, 0x01, 0x05, 0x00, 0xfa, 0xff];
        s.extend_from_slice(b"hello");
        s.extend_from_slice(&adler.to_be_bytes());
        s
    }

    /// A stream whose Adler-32 matches inflates as before; one whose Adler-32 does not still gives
    /// its bytes; a header that is not zlib's, or DEFLATE data cut short, fails.
    #[test]
    fn a_zlib_stream_with_a_wrong_adler_32_gives_its_bytes() {
        let mut out = [0u8; 8];
        assert_eq!(inflate_zlib(&hello(0x062c_0215), &mut out), Ok(5));
        assert_eq!(
            inflate_zlib(&hello(0x1234_5678), &mut out),
            Err(INVALID_DATA)
        );
        out.fill(0);
        assert_eq!(inflate(&hello(0x1234_5678), &mut out), Ok(5));
        assert_eq!(&out[..5], b"hello");
        let mut other = hello(0x1234_5678);
        other[0] = 0x79;
        assert_eq!(inflate(&other, &mut out), Err(INVALID_DATA));
        let cut = &hello(0x062c_0215)[..9];
        assert_eq!(inflate(cut, &mut out), Err(INVALID_DATA));
    }

    /// Workers reading one file at once each read through a handle of
    /// their own, which is kept for the next read.
    #[test]
    fn concurrent_reads_of_a_file_take_handles_of_their_own() {
        let path =
            std::env::temp_dir().join(format!("tempo-dstorage-readers-{}", std::process::id()));
        let bytes: Vec<u8> = (0..64u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        let state = File {
            file: std::fs::File::open(&path).unwrap(),
            readers: Mutex::new(Vec::new()),
            no_readers: AtomicBool::new(false),
            id: None,
        };
        let (mut a, mut b) = (state.reader().unwrap(), state.reader().unwrap());
        let handles = [
            state.file.as_raw_handle(),
            a.as_raw_handle(),
            b.as_raw_handle(),
        ];
        assert!(handles[0] != handles[1] && handles[0] != handles[2] && handles[1] != handles[2]);
        // Each its own file object (a duplicated handle would share one, and
        // its reads would still wait for each other): positions are apart.
        use std::io::Seek;
        a.seek(std::io::SeekFrom::Start(9)).unwrap();
        assert_eq!(b.stream_position().unwrap(), 0);
        state.readers.lock().unwrap().extend([a, b]);

        let file = Instance::create(Object::new("dstorage file", &FILE_VTABLE), state);
        let request = Request {
            options: 0,
            destination: std::ptr::null_mut(),
            _page_offset: 0,
            destination_size: 16,
            source: file.cast_const(),
            offset: 40,
            source_size: 16,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        let mut out = [0u8; 16];
        assert_eq!(read_from(&request, &mut out), Ok(()));
        assert_eq!(out[..], bytes[40..56]);
        let mut past = [0u8; 32];
        assert_eq!(read_from(&request, &mut past), Err(END_OF_FILE));
        // SAFETY: created above and not shared.
        assert_eq!(
            unsafe { &*file.cast::<Instance<File>>() }
                .state
                .readers
                .lock()
                .unwrap()
                .len(),
            2
        );
        release::<File>(file.cast());
        std::fs::remove_file(&path).unwrap();
    }

    /// Only a drive known not to seek reads side by side: one that seeks,
    /// or one the host can't tell, keeps reading through its one handle.
    #[test]
    fn only_a_drive_known_not_to_seek_reads_side_by_side() {
        let path =
            std::env::temp_dir().join(format!("tempo-dstorage-seeks-{}", std::process::id()));
        let bytes: Vec<u8> = (0..64u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        for (seeks, side_by_side) in [(Some(false), true), (Some(true), false), (None, false)] {
            let state = File::new(std::fs::File::open(&path).unwrap(), seeks, None);
            assert_eq!(state.reader().is_some(), side_by_side, "{seeks:?}");
            let file = Instance::create(Object::new("dstorage file", &FILE_VTABLE), state);
            let request = Request {
                options: 0,
                destination: std::ptr::null_mut(),
                _page_offset: 0,
                destination_size: 16,
                source: file.cast_const(),
                offset: 8,
                source_size: 16,
                intermediate_size: 0,
                tag: 0,
                name: std::ptr::null(),
            };
            let mut out = [0u8; 16];
            assert_eq!(read_from(&request, &mut out), Ok(()));
            assert_eq!(out[..], bytes[8..24]);
            // A reopened handle is kept for the next read; none is opened otherwise.
            // SAFETY: created above and not shared.
            let kept = unsafe { &*file.cast::<Instance<File>>() }
                .state
                .readers
                .lock()
                .unwrap()
                .len();
            assert_eq!(kept, usize::from(side_by_side), "{seeks:?}");
            release::<File>(file.cast());
        }

        // The real query, through `open_file`: the file starts the way
        // `File::new` says for whatever this drive answers.
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut raw = std::ptr::null_mut();
        assert_eq!(
            open_file(std::ptr::null(), wide.as_ptr(), std::ptr::null(), &mut raw),
            0
        );
        // SAFETY: just created and not shared.
        let state = &unsafe { &*raw.cast::<Instance<File>>() }.state;
        assert_eq!(
            state.no_readers.load(Ordering::Relaxed),
            seek_penalty(&state.file) != Some(false)
        );
        release::<File>(raw.cast());
        std::fs::remove_file(&path).unwrap();
    }

    /// A file the host refuses to reopen (here: held without sharing)
    /// stops trying and reads through its own handle, to the end and past.
    #[test]
    fn a_file_that_cannot_be_reopened_reads_through_its_own_handle() {
        use std::os::windows::fs::OpenOptionsExt;
        let path =
            std::env::temp_dir().join(format!("tempo-dstorage-unshared-{}", std::process::id()));
        let bytes: Vec<u8> = (0..64u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        let state = File {
            file: std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&path)
                .unwrap(),
            readers: Mutex::new(Vec::new()),
            no_readers: AtomicBool::new(false),
            id: None,
        };
        assert!(state.reader().is_none());
        assert!(state.no_readers.load(Ordering::Relaxed));

        let file = Instance::create(Object::new("dstorage file", &FILE_VTABLE), state);
        let request = |offset| Request {
            options: 0,
            destination: std::ptr::null_mut(),
            _page_offset: 0,
            destination_size: 16,
            source: file.cast_const(),
            offset,
            source_size: 16,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        for _ in 0..2 {
            let mut out = [0u8; 16];
            assert_eq!(read_from(&request(48), &mut out), Ok(()));
            assert_eq!(out[..], bytes[48..64]);
            assert_eq!(read_from(&request(56), &mut out), Err(END_OF_FILE));
        }
        // SAFETY: created above and not shared.
        assert!(
            unsafe { &*file.cast::<Instance<File>>() }
                .state
                .readers
                .lock()
                .unwrap()
                .is_empty()
        );
        release::<File>(file.cast());
        std::fs::remove_file(&path).unwrap();
    }

    fn queue_for_test() -> *mut Instance<Queue> {
        let desc = QueueDesc {
            source_type: 0,
            capacity: 8,
            priority: 0,
            name: std::ptr::null(),
            unknown: 1,
        };
        let mut raw = std::ptr::null_mut();
        assert_eq!(
            create_queue(std::ptr::null(), &desc, std::ptr::null(), &mut raw),
            S_OK
        );
        raw.cast()
    }

    fn status_array_for_test(count: u32) -> Array {
        let mut raw = std::ptr::null_mut();
        assert_eq!(
            create_status_array(
                std::ptr::null(),
                count,
                std::ptr::null(),
                std::ptr::null(),
                &mut raw
            ),
            S_OK
        );
        raw.cast()
    }

    fn open_file_for_test(path: &std::path::Path) -> *mut Instance<File> {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut raw = std::ptr::null_mut();
        assert_eq!(
            open_file(std::ptr::null(), wide.as_ptr(), std::ptr::null(), &mut raw),
            S_OK
        );
        raw.cast()
    }

    #[test]
    fn file_read_completes_after_title_releases_file_handle() {
        let path =
            std::env::temp_dir().join(format!("tempo-dstorage-file-addref-{}", std::process::id()));
        let expected: Vec<u8> = (0..64u8)
            .map(|b| b.wrapping_mul(3).wrapping_add(7))
            .collect();
        std::fs::write(&path, &expected).unwrap();

        let file = open_file_for_test(&path);
        // SAFETY: newly created file with refcount 1.
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 1);

        let q = queue_for_test();
        let array = status_array_for_test(1);
        let mut out = [0u8; 32];
        let req = Request {
            options: 0,
            destination: out.as_mut_ptr().cast(),
            _page_offset: 0,
            destination_size: out.len() as u32,
            source: file.cast(),
            offset: 16,
            source_size: out.len() as u32,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        enqueue_request(q, &req);
        // SAFETY: queue now holds a second reference on `file`.
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 2);

        // Title drops its own reference immediately after enqueueing, before Submit.
        assert_eq!(release::<File>(file), 1);

        enqueue_status(q, array, 0);
        submit(q);

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !is_complete(array, 0) {
            assert!(
                std::time::Instant::now() < deadline,
                "file read did not complete in time"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }

        assert_eq!(status_result(array, 0), S_OK);
        assert_eq!(&out[..], &expected[16..48]);
        // `open_file` opens without `FILE_SHARE_DELETE`; immediate removal proves
        // the worker released the last `IDStorageFile` reference and closed its
        // OS handles before publishing status completion.
        std::fs::remove_file(&path).unwrap();

        release(array);
        release(q);
    }

    #[test]
    fn closing_queue_and_closed_enqueue_release_file_reference() {
        let path =
            std::env::temp_dir().join(format!("tempo-dstorage-file-close-{}", std::process::id()));
        std::fs::write(&path, [0x5Au8; 64]).unwrap();
        let file = open_file_for_test(&path);

        let make_req = |options: u64, source_size: u32| Request {
            options,
            destination: std::ptr::null_mut(),
            _page_offset: 0,
            destination_size: source_size,
            source: file.cast(),
            offset: 0,
            source_size,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };

        // 1. Unsubmitted file read dropped by `close(q)` releases its reference.
        let q1 = queue_for_test();
        enqueue_request(q1, &make_req(0, 16));
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 2);
        close(q1);
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 1);
        release(q1);

        // 2. Submitted-but-unstarted file read dropped by `close(q)` releases its reference.
        let q2 = queue_for_test();
        let scheduler = scheduler().unwrap();
        let source_size = {
            let mut lanes = scheduler.lock();
            lanes.staged += 1;
            u32::try_from(lanes.staging.max(1)).unwrap_or(u32::MAX)
        };
        enqueue_request(q2, &make_req(0, source_size));
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 2);
        {
            let mut lanes = scheduler.lock();
            // SAFETY: test holds `q2` until `release(q2)`.
            let q_id = unsafe { (*q2).state.id };
            lanes.submit(q_id);
            assert_eq!(lanes.lanes[&q_id].reads.len(), 1);
        }
        close(q2);
        {
            let mut lanes = scheduler.lock();
            lanes.staged -= 1;
            scheduler.work.notify_all();
        }
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 1);
        release(q2);

        // 3. Enqueueing onto an already-closed queue releases its reference immediately.
        let q3 = queue_for_test();
        close(q3);
        enqueue_request(q3, &make_req(0, 16));
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 1);

        // 4. Memory-source and unsupported-option requests do not touch `file`'s refcount.
        let q4 = queue_for_test();
        enqueue_request(q4, &make_req(MEMORY_SOURCE, 16));
        enqueue_request(q4, &make_req(PAGE_DESTINATION, 16));
        enqueue_request(q4, &make_req(1 << 23, 16));
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 1);
        close(q4);
        release(q3);
        release(q4);

        assert_eq!(release::<File>(file), 0);
        std::fs::remove_file(&path).unwrap();
    }
}
