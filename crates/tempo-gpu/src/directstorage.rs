//! The PC's DirectStorage (Microsoft.Direct3D.DirectStorage 1.4.0, two libraries the launcher puts in
//! `directstorage\`): its GDeflate codec, and a queue that reads packed units of a file and has the
//! card unpack them straight into a texture's levels.
//!
//! The interfaces are declared from its public header (`dstorage.h` of that package, MIT). What the
//! title calls by the same name is the console's, answered by `tempo_hle::modules::dstorage`.
//!
//! A queue finishes what it was given in order: a batch's signal is raised once every request before
//! it is done. So one thread of ours takes the batches as they were submitted, waits for each one's
//! signal and says how it ended.

use std::ffi::{CStr, c_char, c_void};
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_FENCE_FLAG_NONE, ID3D12Device, ID3D12Fence, ID3D12Resource,
};
use windows::core::{GUID, HRESULT, Interface};

use abi::*;

/// Its interfaces and structures, as `dstorage.h` declares them.
#[allow(
    non_snake_case,
    clippy::missing_safety_doc,
    reason = "the header's names; every call is unsafe for the reasons its documentation gives"
)]
mod abi {
    use super::*;
    use windows_core::{IUnknown, IUnknown_Vtbl, interface};

    #[interface("6924ea0c-c3cd-4826-b10a-f64f4ed927c1")]
    pub unsafe trait IDStorageFactory: IUnknown {
        pub fn CreateQueue(&self, desc: *const c_void, iid: *const GUID, out: Out) -> HRESULT;
        pub fn OpenFile(&self, path: *const u16, iid: *const GUID, out: Out) -> HRESULT;
        pub fn CreateStatusArray(
            &self,
            capacity: u32,
            name: *const c_char,
            iid: *const GUID,
            out: Out,
        ) -> HRESULT;
        pub fn SetDebugFlags(&self, flags: u32);
        pub fn SetStagingBufferSize(&self, size: u32) -> HRESULT;
    }

    #[interface("1e0da17e-b6d9-4c17-91b0-e57ae9bda12e")]
    pub unsafe trait IDStorageFactory1: IDStorageFactory {
        pub fn CreateQueue1(&self, desc: *const QueueDesc1, iid: *const GUID, out: Out) -> HRESULT;
    }

    #[interface("5de95e7b-955a-4868-a73c-243b29f4b8da")]
    pub unsafe trait IDStorageFile: IUnknown {
        pub fn Close(&self);
        pub fn GetFileInformation(&self, info: *mut c_void) -> HRESULT;
    }

    #[interface("82397587-7cd5-453b-a02e-31379bd64656")]
    pub unsafe trait IDStorageStatusArray: IUnknown {
        pub fn IsComplete(&self, index: u32) -> bool;
        pub fn GetHResult(&self, index: u32) -> HRESULT;
    }

    #[interface("cfdbd83f-9e06-4fda-8ea5-69042137f49b")]
    pub unsafe trait IDStorageQueue: IUnknown {
        pub fn EnqueueRequest(&self, request: *const Request);
        pub fn EnqueueStatus(&self, array: *mut c_void, index: u32);
        pub fn EnqueueSignal(&self, fence: *mut c_void, value: u64);
        pub fn Submit(&self);
        pub fn CancelRequestsWithTag(&self, mask: u64, value: u64);
        pub fn Close(&self);
        pub fn GetErrorEvent(&self) -> HANDLE;
        pub fn RetrieveErrorRecord(&self, record: *mut c_void);
        pub fn Query(&self, info: *mut c_void);
    }

    #[interface("dd2f482c-5eff-41e8-9c9e-d2374b278128")]
    pub unsafe trait IDStorageQueue1: IDStorageQueue {
        pub fn EnqueueSetEvent(&self, event: HANDLE);
    }

    #[interface("b1c9d643-3a49-44a2-b46f-653649470d18")]
    pub unsafe trait IDStorageQueue2: IDStorageQueue1 {
        pub fn GetCompressionSupport(&self, format: u8) -> u32;
    }

    #[interface("84ef5121-9b43-4d03-b5c1-cc34606b262d")]
    pub unsafe trait IDStorageCompressionCodec: IUnknown {
        pub fn CompressBuffer(
            &self,
            from: *const c_void,
            size: usize,
            setting: i32,
            to: *mut c_void,
            room: usize,
            written: *mut usize,
        ) -> HRESULT;
        pub fn DecompressBuffer(
            &self,
            from: *const c_void,
            size: usize,
            to: *mut c_void,
            room: usize,
            written: *mut usize,
        ) -> HRESULT;
        pub fn CompressBufferBound(&self, size: usize) -> usize;
    }

    pub type Out = *mut *mut c_void;

    /// `DSTORAGE_COMPRESSION_FORMAT_GDEFLATE`.
    pub const GDEFLATE: u8 = 1;
    /// `DSTORAGE_COMPRESSION_SUPPORT_CPU_FALLBACK`: the processor would unpack, not the card.
    pub const ON_THE_PROCESSOR: u32 = 4;
    /// `DSTORAGE_COMPRESSION_SUPPORT_GPU_OPTIMIZED` or `_GPU_FALLBACK`.
    pub const ON_THE_CARD: u32 = 1 | 2;
    /// `DSTORAGE_MAX_QUEUE_CAPACITY`.
    pub const MOST_REQUESTS: u16 = 0x2000;

    /// `DSTORAGE_QUEUE_DESC1`.
    #[repr(C)]
    pub struct QueueDesc1 {
        /// 0: files.
        pub source: u64,
        pub capacity: u16,
        pub priority: i8,
        pub name: *const c_char,
        pub device: *mut c_void,
        pub format: u8,
        pub shuffled: i32,
    }

    /// `DSTORAGE_CONFIGURATION1`: zero is each field's default.
    #[repr(C)]
    #[derive(Default)]
    pub struct Configuration1 {
        pub submit_threads: u32,
        pub unpack_threads: i32,
        pub force_mapping_layer: i32,
        pub no_bypass_io: i32,
        pub no_telemetry: i32,
        pub no_metacommand: i32,
        pub no_card: i32,
        pub force_buffering: i32,
    }

    /// `DSTORAGE_REQUEST` from a file into a range of a texture's subresources
    /// (`DSTORAGE_REQUEST_DESTINATION_MULTIPLE_SUBRESOURCES_RANGE`).
    #[repr(C)]
    pub struct Request {
        pub format: u8,
        pub shuffle: u8,
        pub reserved: [u8; 6],
        /// Bit 0 the source's kind (0: a file), bits 1 to 7 the destination's.
        pub kinds: u64,
        pub file: *mut c_void,
        pub offset: u64,
        pub stored: u32,
        pub resource: *mut c_void,
        pub first: u32,
        pub count: u32,
        /// The destination's union is as large as its largest member.
        pub rest: [u64; 3],
        pub size: u32,
        pub tag: u64,
        pub name: *const c_char,
    }

    /// The destination's kind in [`Request::kinds`].
    pub const SUBRESOURCES: u64 = 5 << 1;

    const _: () = {
        assert!(size_of::<QueueDesc1>() == 40);
        assert!(size_of::<Configuration1>() == 32);
        assert!(std::mem::offset_of!(Request, file) == 16);
        assert!(std::mem::offset_of!(Request, resource) == 40);
        assert!(std::mem::offset_of!(Request, size) == 80);
        assert!(std::mem::offset_of!(Request, tag) == 88);
        assert!(size_of::<Request>() == 104);
    };
}

/// An interface of DirectStorage's: they may be called from any thread.
struct Shared<T>(T);
// SAFETY: DirectStorage's objects are free-threaded (its documentation, "Threading").
unsafe impl<T> Send for Shared<T> {}
// SAFETY: as above.
unsafe impl<T> Sync for Shared<T> {}

type SetConfiguration1 = unsafe extern "system" fn(*const Configuration1) -> HRESULT;
type GetFactory = unsafe extern "system" fn(*const GUID, Out) -> HRESULT;
type CreateCodec = unsafe extern "system" fn(u8, u32, *const GUID, Out) -> HRESULT;

struct Library {
    configure: SetConfiguration1,
    factory: GetFactory,
    codec: CreateCodec,
}

/// `dstorage.dll` of this run's folder, for the run.
fn library() -> Result<&'static Library, String> {
    static LIBRARY: OnceLock<Result<Library, String>> = OnceLock::new();
    LIBRARY
        .get_or_init(|| {
            let folder = tempo_core::vendor::DIRECTSTORAGE
                .of_this_run()
                .ok_or("no folder of ours")?;
            // The second looks for the first beside the program, and says the call is not implemented
            // where it is not there: it takes one already loaded.
            load(&folder.join("dstoragecore.dll"))?;
            open(&folder.join("dstorage.dll"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Whether this run's folder has the libraries.
pub fn installed() -> bool {
    library().is_ok()
}

fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn load(path: &Path) -> Result<windows_sys::Win32::Foundation::HMODULE, String> {
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    let file = wide(path);
    // Its own folder and System32 only, never the current folder.
    // SAFETY: a terminated full path.
    let module = unsafe {
        LoadLibraryExW(
            file.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    if module.is_null() {
        let error = std::io::Error::last_os_error();
        return Err(format!("{} did not load ({error})", path.display()));
    }
    Ok(module)
}

fn open(path: &Path) -> Result<Library, String> {
    use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
    let module = load(path)?;
    let find = |name: &CStr| {
        // SAFETY: a loaded module and a terminated name.
        unsafe { GetProcAddress(module, name.as_ptr().cast()) }
            .map(|f| f as *const c_void)
            .ok_or_else(|| format!("dstorage.dll has no {}", name.to_string_lossy()))
    };
    // SAFETY: the exports of those names have the header's signatures.
    unsafe {
        Ok(Library {
            configure: std::mem::transmute::<*const c_void, SetConfiguration1>(find(
                c"DStorageSetConfiguration1",
            )?),
            factory: std::mem::transmute::<*const c_void, GetFactory>(find(c"DStorageGetFactory")?),
            codec: std::mem::transmute::<*const c_void, CreateCodec>(find(
                c"DStorageCreateCompressionCodec",
            )?),
        })
    }
}

/// What a call that gives an interface gave.
fn made<T: Interface>(
    what: &str,
    call: impl FnOnce(*const GUID, Out) -> HRESULT,
) -> Result<T, String> {
    let mut out = std::ptr::null_mut();
    let hr = call(&T::IID, &mut out);
    if hr.is_err() || out.is_null() {
        return Err(format!("{what}: {:#010x}", hr.0));
    }
    // SAFETY: the call succeeded, so `out` is one reference to a `T`, ours.
    Ok(unsafe { T::from_raw(out) })
}

/// How hard the codec tries (`DSTORAGE_COMPRESSION`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Effort {
    Fastest = -1,
    Default = 0,
    BestRatio = 1,
}

/// GDeflate on the processor. One a thread: a codec works on one buffer at a time.
pub struct Codec(Shared<IDStorageCompressionCodec>);

impl Codec {
    pub fn new() -> Result<Codec, String> {
        let library = library()?;
        // One thread of its own: the caller spreads the work.
        // SAFETY: as the header has it.
        made("a GDeflate codec", |iid, out| unsafe {
            (library.codec)(GDEFLATE, 1, iid, out)
        })
        .map(|codec| Codec(Shared(codec)))
    }

    /// `from` packed, as a request with GDeflate takes it.
    pub fn pack(&self, from: &[u8], effort: Effort) -> Result<Vec<u8>, String> {
        let codec = &self.0.0;
        // SAFETY: a live codec, and buffers of the sizes given.
        unsafe {
            let mut to = vec![0u8; codec.CompressBufferBound(from.len())];
            let mut written = 0;
            let hr = codec.CompressBuffer(
                from.as_ptr().cast(),
                from.len(),
                effort as i32,
                to.as_mut_ptr().cast(),
                to.len(),
                &mut written,
            );
            if hr.is_err() || written > to.len() {
                return Err(format!("packing {} bytes: {:#010x}", from.len(), hr.0));
            }
            to.truncate(written);
            Ok(to)
        }
    }

    /// Unpacks `from` into `to`, all of it.
    pub fn unpack(&self, from: &[u8], to: &mut [u8]) -> Result<(), String> {
        let mut written = 0;
        // SAFETY: as in `pack`.
        let hr = unsafe {
            self.0.0.DecompressBuffer(
                from.as_ptr().cast(),
                from.len(),
                to.as_mut_ptr().cast(),
                to.len(),
                &mut written,
            )
        };
        if hr.is_err() || written != to.len() {
            return Err(format!(
                "unpacking {} bytes: {written} came out ({:#010x})",
                to.len(),
                hr.0
            ));
        }
        Ok(())
    }
}

/// The most a unit may hold, packed or not: the staging buffer the card unpacks from.
pub const STAGING: u32 = 64 << 20;

/// DirectStorage's factory, set up for the run: no telemetry, and [`STAGING`].
fn factory() -> Result<&'static IDStorageFactory1, String> {
    static FACTORY: OnceLock<Result<Shared<IDStorageFactory1>, String>> = OnceLock::new();
    FACTORY
        .get_or_init(|| {
            let library = library()?;
            let configuration = Configuration1 {
                no_telemetry: 1,
                ..Default::default()
            };
            // SAFETY: before the first factory, as the call asks.
            let hr = unsafe { (library.configure)(&configuration) };
            if hr.is_err() {
                return Err(format!("its configuration: {:#010x}", hr.0));
            }
            let factory: IDStorageFactory1 =
                // SAFETY: as the header has it.
                made("its factory", |iid, out| unsafe { (library.factory)(iid, out) })?;
            // SAFETY: a live factory with no queue yet.
            let hr = unsafe { factory.SetStagingBufferSize(STAGING) };
            if hr.is_err() {
                return Err(format!("its staging buffer: {:#010x}", hr.0));
            }
            Ok(Shared(factory))
        })
        .as_ref()
        .map(|f| &f.0)
        .map_err(Clone::clone)
}

/// A file opened for a [`Queue`].
pub struct File(Shared<IDStorageFile>);

impl File {
    pub fn open(path: &Path) -> Result<File, String> {
        let factory = factory()?;
        let path = wide(path);
        // SAFETY: a terminated path.
        made("opening a file", |iid, out| unsafe {
            factory.OpenFile(path.as_ptr(), iid, out)
        })
        .map(|file| File(Shared(file)))
    }
}

/// A packed unit of a file and the texture's subresources it fills, `count` from `first` on, laid
/// out as `GetCopyableFootprints` gives them.
#[derive(Clone, Copy, Debug)]
pub struct Fill {
    pub at: u64,
    pub stored: u32,
    pub size: u32,
    pub first: u32,
    pub count: u32,
}

type Done = Box<dyn FnOnce(bool) + Send>;

/// What a batch holds until it ends.
struct Batch {
    ticket: u64,
    slot: u32,
    _file: Arc<File>,
    _into: ID3D12Resource,
    done: Done,
}

/// Batches in flight at once.
const SLOTS: u32 = 1024;

/// How many batches have ended, their slots read.
#[derive(Default)]
struct Ended {
    count: Mutex<u64>,
    more: Condvar,
}

/// Units of files unpacked by the card into textures.
pub struct Queue {
    queue: Shared<IDStorageQueue2>,
    fence: ID3D12Fence,
    status: Arc<Shared<IDStorageStatusArray>>,
    ended: Arc<Ended>,
    /// The last ticket given, and the thread that waits for them, in order. Held while a batch is
    /// written, so batches never mix.
    line: Mutex<(u64, mpsc::Sender<Batch>)>,
}

impl Queue {
    /// A queue on `device`; refused where the card would not be the one to unpack.
    pub fn new(device: &ID3D12Device) -> Result<Queue, String> {
        let factory = factory()?;
        let desc = QueueDesc1 {
            source: 0,
            capacity: MOST_REQUESTS,
            priority: 0,
            name: c"tempo textures".as_ptr(),
            device: device.as_raw(),
            format: GDEFLATE,
            shuffled: 0,
        };
        // SAFETY: a description that outlives the call.
        let queue: IDStorageQueue2 = made("its queue", |iid, out| unsafe {
            factory.CreateQueue1(&desc, iid, out)
        })?;
        // SAFETY: a live queue.
        let support = unsafe { queue.GetCompressionSupport(GDEFLATE) };
        if support & ON_THE_CARD == 0 || support & ON_THE_PROCESSOR != 0 {
            return Err(format!("the card does not unpack GDeflate ({support:#x})"));
        }
        // SAFETY: as the header has it.
        let status: IDStorageStatusArray = made("its status array", |iid, out| unsafe {
            factory.CreateStatusArray(SLOTS, c"tempo textures".as_ptr(), iid, out)
        })?;
        // SAFETY: a live device.
        let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
            .map_err(|e| format!("its fence: {e}"))?;
        let status = Arc::new(Shared(status));
        let (send, batches) = mpsc::channel();
        let ended = Arc::new(Ended::default());
        let (theirs, results, count) = (fence.clone(), status.clone(), ended.clone());
        std::thread::Builder::new()
            .name("tempo-textures".into())
            .spawn(move || finish(&theirs, &results.0, &count, batches))
            .map_err(|e| format!("its thread: {e}"))?;
        tracing::info!(support, "directstorage: the card unpacks GDeflate");
        Ok(Queue {
            queue: Shared(queue),
            fence,
            status,
            ended,
            line: Mutex::new((0, send)),
        })
    }

    /// Has the card fill `into` with `fills` of `file`, and calls `done` once they are there (`true`)
    /// or one failed, from a thread of this module's.
    ///
    /// # Safety
    /// `into` rests in the common state, nothing else uses its subresources until `done`, and each
    /// fill's size is that of its subresources' footprints.
    pub unsafe fn fill(&self, file: &Arc<File>, into: &ID3D12Resource, fills: &[Fill], done: Done) {
        let mut line = self.line.lock().unwrap_or_else(|e| e.into_inner());
        line.0 += 1;
        let ticket = line.0;
        let slot = (ticket % u64::from(SLOTS)) as u32;
        // A slot is taken again once how its last batch ended has been read.
        let count = self.ended.count.lock().unwrap_or_else(|e| e.into_inner());
        drop(
            self.ended
                .more
                .wait_while(count, |ended| *ended + u64::from(SLOTS) < ticket)
                .unwrap_or_else(|e| e.into_inner()),
        );
        // SAFETY: live objects, held by the batch until it ends; the caller's word for the rest.
        unsafe {
            for f in fills {
                self.queue.0.EnqueueRequest(&Request {
                    format: GDEFLATE,
                    shuffle: 0,
                    reserved: [0; 6],
                    kinds: SUBRESOURCES,
                    file: file.0.0.as_raw(),
                    offset: f.at,
                    stored: f.stored,
                    resource: into.as_raw(),
                    first: f.first,
                    count: f.count,
                    rest: [0; 3],
                    size: f.size,
                    tag: 0,
                    name: std::ptr::null(),
                });
            }
            self.queue.0.EnqueueStatus(self.status.0.as_raw(), slot);
            self.queue.0.EnqueueSignal(self.fence.as_raw(), ticket);
            self.queue.0.Submit();
        }
        let batch = Batch {
            ticket,
            slot,
            _file: file.clone(),
            _into: into.clone(),
            done,
        };
        if let Err(mpsc::SendError(batch)) = line.1.send(batch) {
            // The thread ended (it never should): nobody else will say it.
            wait(&self.fence, batch.ticket);
            (batch.done)(false);
        }
    }
}

/// Waits until `fence` has reached `value`.
fn wait(fence: &ID3D12Fence, value: u64) {
    // SAFETY: a live fence; with no event the call returns once it is reached.
    unsafe {
        if fence.GetCompletedValue() < value {
            let _ = fence.SetEventOnCompletion(value, HANDLE::default());
        }
    }
}

/// Ends each batch once its signal is raised.
fn finish(
    fence: &ID3D12Fence,
    status: &IDStorageStatusArray,
    ended: &Ended,
    batches: mpsc::Receiver<Batch>,
) {
    for batch in batches {
        wait(fence, batch.ticket);
        // A removed device raises every fence to its last value.
        // SAFETY: live objects.
        let hr = unsafe {
            if fence.GetCompletedValue() == u64::MAX {
                HRESULT(-1)
            } else {
                status.GetHResult(batch.slot)
            }
        };
        *ended.count.lock().unwrap_or_else(|e| e.into_inner()) = batch.ticket;
        ended.more.notify_all();
        if hr.is_err() {
            static FAILED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            if FAILED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 16 {
                tracing::warn!("directstorage: a batch failed ({:#010x})", hr.0);
            }
        }
        (batch.done)(hr.is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the libraries: `TEMPO_DIRECTSTORAGE_DIR=<folder> cargo test -p tempo-gpu directstorage
    /// -- --ignored`.
    #[test]
    #[ignore = "needs DirectStorage's libraries"]
    fn a_unit_packed_here_comes_back_the_same() {
        let codec = Codec::new().unwrap();
        let from: Vec<u8> = (0..300_000u32).map(|i| (i / 7 % 251) as u8).collect();
        for effort in [Effort::Fastest, Effort::Default, Effort::BestRatio] {
            let packed = codec.pack(&from, effort).unwrap();
            assert!(
                packed.len() < from.len() / 2,
                "{effort:?}: {}",
                packed.len()
            );
            let mut back = vec![0; from.len()];
            codec.unpack(&packed, &mut back).unwrap();
            assert!(back == from, "{effort:?}");
        }
        assert!(codec.unpack(&[0; 16], &mut [0; 64]).is_err());
    }
}
