//! What the host's Direct3D 12 lets the card reach in place, measured
//! (`tempo probe-memory`). Run in a process with no title, on the default
//! adapter, as `crate::check` is.
//!
//! The layer copies the title's memory into buffers of its own today
//! (`crate::shadow`). Reaching it in place instead needs a heap over memory
//! the process already has, at the address the title uses:
//! `ID3D12Device13::OpenExistingHeapFromAddress1`, the sized form of
//! `ID3D12Device3::OpenExistingHeapFromAddress`, which "creates a
//! special-purpose diagnostic heap in system memory from an address"
//! (Microsoft's reference for the method). What was found is in
//! docs/notes/host-memory-reach.md. Whether that holds for the kinds
//! of memory the title's lives in, and at what speed the card reads and
//! writes it, is what this asks:
//!
//! - the device's options (GPU upload heaps, tiled resources);
//! - for each kind of memory: whether a heap opens over it, what the heap
//!   is, whether a buffer can be placed in it, whether the card reads what
//!   the CPU wrote and the CPU reads what the card wrote with no copy, and
//!   the card's read and write speed (a compute pass over [`SIZE`] bytes,
//!   timed by the queue's timestamps, best of [`RUNS`]); the card's own
//!   memory and a GPU upload heap are measured beside them;
//! - the kinds: committed memory below 2^40; the same with write watching;
//!   a view of a pagefile-backed section put in place of a placeholder (how
//!   the runtime maps physical pages); the same section's second view at
//!   another address (an alias); two sections' views side by side (one heap
//!   over both);
//! - the cost of a heap per 64 KiB view, made and let go ([`CHURN`] times);
//! - a reserved buffer mapped onto an opened heap's tiles (one card address
//!   range over memory of many heaps), last, since a refusal may remove the
//!   device.

use std::ffi::c_void;
use std::time::Instant;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, s};
use windows_sys::Win32::Foundation::{GetLastError, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, GetWriteWatch, MEM_ADDRESS_REQUIREMENTS, MEM_COMMIT,
    MEM_EXTENDED_PARAMETER, MEM_PRESERVE_PLACEHOLDER, MEM_RELEASE, MEM_REPLACE_PLACEHOLDER,
    MEM_RESERVE, MEM_RESERVE_PLACEHOLDER, MapViewOfFile3, MemExtendedParameterAddressRequirements,
    PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE, SEC_COMMIT, UnmapViewOfFile2, VirtualAlloc2,
    VirtualFree, VirtualProtect,
};
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// The bytes each kind of memory is measured over.
const SIZE: usize = 256 << 20;
/// Passes per measure; the fastest counts (the first warms the caches).
const RUNS: usize = 5;
/// Heaps over a 64 KiB view made and let go, for their cost.
const CHURN: usize = 500;
/// The host's write watching (not in windows-sys' memory module).
const MEM_WRITE_WATCH: u32 = 0x20_0000;
/// A 64 KiB tile, the unit of views and tile mappings.
const TILE: usize = 64 << 10;

/// Each thread reads or writes 16 elements of 16 bytes, `stride` elements
/// apart, so that a wave's accesses are side by side. The read keeps what it
/// reads only where it equals nothing the probe writes, so that no load is
/// dropped; thread 0 stores the element at `probe` (bytes) into `dst`, for
/// the check that the card read what the CPU wrote.
const SHADER: &str = r"
ByteAddressBuffer src : register(t0);
RWByteAddressBuffer dst : register(u0);
cbuffer c : register(b0) { uint stride; uint probe; uint write; uint mark; };
[numthreads(256, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (write == 2) {
        dst.Store4(id.x * 16, uint4(id.x, 0, mark, id.x * 4));
        return;
    }
    if (write == 3) {
        dst.Store(id.x * 4, id.x);
        return;
    }
    if (write != 0) {
        for (uint k = 0; k < 16; k++) {
            uint e = id.x + k * stride;
            dst.Store4(e * 16, uint4(id.x, k, mark, e * 4));
        }
        return;
    }
    uint4 acc = 0;
    for (uint k = 0; k < 16; k++) {
        acc ^= src.Load4((id.x + k * stride) * 16);
    }
    if (id.x == 0) {
        dst.Store4(0, src.Load4(probe));
    }
    if (all(acc == uint4(1, 2, 3, 0x5eed))) {
        dst.Store4(16, acc);
    }
}
";

/// Elements (16 bytes) per slice of the pass: one per thread.
const STRIDE: usize = SIZE / 16 / 16;

/// Runs the probe; one line per finding. `shader`: a compiled form of
/// [`SHADER`] to run in place of FXC's (DXIL from `dxc -T cs_6_0`, for the
/// stores of another compiler).
pub fn run(shader: Option<Vec<u8>>) -> Vec<String> {
    let mut out = Vec::new();
    if shader.is_some() {
        out.push("shader: the one given, not FXC's".to_owned());
    }
    match Gpu::new(shader) {
        Ok(gpu) => gpu.all(&mut out),
        Err(e) => out.push(format!("no device to probe with: {e}")),
    }
    out
}

type Res<T> = Result<T, String>;

fn w(e: windows::core::Error) -> String {
    e.message()
}

fn last_error(what: &str) -> String {
    // SAFETY: reads the thread's last error.
    format!("{what} failed, error {}", unsafe { GetLastError() })
}

struct Gpu {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    event: HANDLE,
    next: std::cell::Cell<u64>,
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    stamps: ID3D12QueryHeap,
    stamped: ID3D12Resource,
    stamped_at: *const u64,
    result: ID3D12Resource,
    result_at: *const u32,
    frequency: u64,
    /// A buffer in the card's memory, the other end of the copies timed.
    source: ID3D12Resource,
}

/// What a measured kind of memory is reached through.
struct Target<'a> {
    name: &'a str,
    buffer: ID3D12Resource,
    /// Where the CPU reaches the same bytes, if it does.
    cpu: Option<*mut u8>,
}

fn buffer_desc(size: u64, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
    }
}

fn root_view(kind: D3D12_ROOT_PARAMETER_TYPE) -> D3D12_ROOT_PARAMETER {
    D3D12_ROOT_PARAMETER {
        ParameterType: kind,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR {
                ShaderRegister: 0,
                RegisterSpace: 0,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    }
}

/// The process's working set and committed bytes.
fn process_memory() -> (usize, usize) {
    let mut c = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: fills `c` of the given size for this process.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    (c.WorkingSetSize, c.PagefileUsage)
}

fn mib(bytes: usize) -> f64 {
    bytes as f64 / (1 << 20) as f64
}

/// Memory reserved by `kind` (plus `MEM_RESERVE`) below 2^40, as the
/// runtime reserves title memory (from 4 GiB up).
fn reserve(size: usize, kind: u32, protect: u32) -> Res<*mut u8> {
    let mut requirements = MEM_ADDRESS_REQUIREMENTS {
        LowestStartingAddress: (1usize << 32) as *mut c_void,
        HighestEndingAddress: ((1usize << 40) - 1) as *mut c_void,
        Alignment: 0,
    };
    let mut parameter = MEM_EXTENDED_PARAMETER::default();
    parameter.Anonymous1._bitfield = MemExtendedParameterAddressRequirements as u64;
    parameter.Anonymous2.Pointer = (&raw mut requirements).cast();
    // SAFETY: a new reservation; the parameter points at `requirements`.
    let at = unsafe {
        VirtualAlloc2(
            GetCurrentProcess(),
            std::ptr::null(),
            size,
            MEM_RESERVE | kind,
            protect,
            &mut parameter,
            1,
        )
    };
    if at.is_null() {
        return Err(last_error("VirtualAlloc2"));
    }
    Ok(at.cast())
}

/// A pagefile-backed section of `size` bytes, committed whole.
fn section(size: usize) -> Res<windows_sys::Win32::Foundation::HANDLE> {
    // SAFETY: a new unnamed section.
    let handle = unsafe {
        CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            std::ptr::null(),
            PAGE_READWRITE | SEC_COMMIT,
            (size as u64 >> 32) as u32,
            size as u32,
            std::ptr::null(),
        )
    };
    if handle.is_null() {
        return Err(last_error("CreateFileMappingW"));
    }
    Ok(handle)
}

/// Maps `len` bytes of `section` from `offset` in place of the placeholder
/// that is exactly `[base, base + len)`.
fn map_into(
    section: windows_sys::Win32::Foundation::HANDLE,
    base: *mut u8,
    offset: usize,
    len: usize,
) -> Res<()> {
    // SAFETY: replaces a placeholder of ours with a view of our section.
    let view = unsafe {
        MapViewOfFile3(
            section,
            GetCurrentProcess(),
            base.cast(),
            offset as u64,
            len,
            MEM_REPLACE_PLACEHOLDER,
            PAGE_READWRITE,
            std::ptr::null_mut(),
            0,
        )
    };
    if view.Value != base.cast() {
        return Err(last_error("MapViewOfFile3"));
    }
    Ok(())
}

/// Writes word `i` of `[at, at + SIZE)` as `i`.
fn fill(at: *mut u8) -> f64 {
    let started = Instant::now();
    // SAFETY: `at` is `SIZE` writable bytes of ours, 4-aligned.
    let words = unsafe { std::slice::from_raw_parts_mut(at.cast::<u32>(), SIZE / 4) };
    for (i, word) in words.iter_mut().enumerate() {
        *word = i as u32;
    }
    SIZE as f64 / started.elapsed().as_secs_f64() / 1e9
}

/// Whether `[at, at + SIZE)` holds what a write pass with `mark` wrote, at
/// some elements; `None` if it does, else the first element that does not.
fn written(at: *const u8, mark: u32) -> Option<String> {
    let last = SIZE / 16 - 1;
    for e in [0, 1, STRIDE - 1, STRIDE, STRIDE * 7 + 3, last] {
        let want = [
            (e % STRIDE) as u32,
            (e / STRIDE) as u32,
            mark,
            (e * 4) as u32,
        ];
        // SAFETY: inside the `SIZE` bytes, 16-aligned.
        let got = unsafe { std::ptr::read_volatile(at.add(e * 16).cast::<[u32; 4]>()) };
        if got != want {
            return Some(format!("element {e}: {got:x?}, expected {want:x?}"));
        }
    }
    None
}

impl Gpu {
    fn new(shader: Option<Vec<u8>>) -> Res<Gpu> {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain creations and queries on a device of our own; each
        // description lives through its call.
        unsafe {
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).map_err(w)?;
            let device = device.ok_or("no device")?;
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                })
                .map_err(w)?;
            let allocator: ID3D12CommandAllocator = device
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                .map_err(w)?;
            let list: ID3D12GraphicsCommandList = device
                .cast::<ID3D12Device4>()
                .map_err(w)?
                .CreateCommandList1(
                    0,
                    D3D12_COMMAND_LIST_TYPE_DIRECT,
                    D3D12_COMMAND_LIST_FLAG_NONE,
                )
                .map_err(w)?;
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(w)?;
            let event = CreateEventW(None, false, false, None).map_err(w)?;
            let params = [
                crate::host::root_param_constants(0, 4),
                root_view(D3D12_ROOT_PARAMETER_TYPE_SRV),
                root_view(D3D12_ROOT_PARAMETER_TYPE_UAV),
            ];
            let desc = D3D12_ROOT_SIGNATURE_DESC {
                NumParameters: params.len() as u32,
                pParameters: params.as_ptr(),
                ..Default::default()
            };
            let mut blob: Option<ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)
                .map_err(w)?;
            let blob = blob.ok_or("no root signature")?;
            let root: ID3D12RootSignature = device
                .CreateRootSignature(
                    0,
                    std::slice::from_raw_parts(
                        blob.GetBufferPointer().cast::<u8>(),
                        blob.GetBufferSize(),
                    ),
                )
                .map_err(w)?;
            let code = match shader {
                Some(code) => code,
                None => crate::host::compile(SHADER, s!("main"), s!("cs_5_1")).map_err(w)?,
            };
            let pipeline: ID3D12PipelineState = device
                .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: code.as_ptr().cast(),
                        BytecodeLength: code.len(),
                    },
                    ..Default::default()
                })
                .map_err(w)?;
            let mut stamps: Option<ID3D12QueryHeap> = None;
            device
                .CreateQueryHeap(
                    &D3D12_QUERY_HEAP_DESC {
                        Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
                        Count: 2,
                        NodeMask: 0,
                    },
                    &mut stamps,
                )
                .map_err(w)?;
            let stamped = Self::committed(
                &device,
                D3D12_HEAP_TYPE_READBACK,
                16,
                D3D12_RESOURCE_FLAG_NONE,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )?;
            let mut stamped_at = std::ptr::null_mut();
            stamped.Map(0, None, Some(&mut stamped_at)).map_err(w)?;
            let result = Self::committed_custom(&device, TILE as u64)?;
            let mut result_at = std::ptr::null_mut();
            result.Map(0, None, Some(&mut result_at)).map_err(w)?;
            let frequency = queue.GetTimestampFrequency().map_err(w)?;
            let source = Self::committed(
                &device,
                D3D12_HEAP_TYPE_DEFAULT,
                SIZE as u64,
                D3D12_RESOURCE_FLAG_NONE,
                D3D12_RESOURCE_STATE_COMMON,
            )?;
            Ok(Gpu {
                device,
                queue,
                allocator,
                list,
                fence,
                event,
                next: std::cell::Cell::new(0),
                root,
                pipeline,
                stamps: stamps.ok_or("no query heap")?,
                stamped,
                stamped_at: stamped_at.cast(),
                result,
                result_at: result_at.cast(),
                frequency,
                source,
            })
        }
    }

    fn committed(
        device: &ID3D12Device,
        kind: D3D12_HEAP_TYPE,
        size: u64,
        flags: D3D12_RESOURCE_FLAGS,
        state: D3D12_RESOURCE_STATES,
    ) -> Res<ID3D12Resource> {
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: a plain buffer creation; the descriptions live through it.
        unsafe {
            device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES {
                        Type: kind,
                        ..Default::default()
                    },
                    D3D12_HEAP_FLAG_NONE,
                    &buffer_desc(size, flags),
                    state,
                    None,
                    &mut made,
                )
                .map_err(w)?;
        }
        made.ok_or_else(|| "no buffer".to_owned())
    }

    /// A buffer in the PC's memory, cached for the CPU, that shaders write.
    fn committed_custom(device: &ID3D12Device, size: u64) -> Res<ID3D12Resource> {
        Self::committed_pc(device, size, D3D12_CPU_PAGE_PROPERTY_WRITE_BACK)
    }

    /// A buffer in the PC's memory with the CPU's `page` property, that
    /// shaders write.
    fn committed_pc(
        device: &ID3D12Device,
        size: u64,
        page: D3D12_CPU_PAGE_PROPERTY,
    ) -> Res<ID3D12Resource> {
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: a plain buffer creation; the descriptions live through it.
        unsafe {
            device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES {
                        Type: D3D12_HEAP_TYPE_CUSTOM,
                        CPUPageProperty: page,
                        MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
                        ..Default::default()
                    },
                    D3D12_HEAP_FLAG_NONE,
                    &buffer_desc(size, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS),
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut made,
                )
                .map_err(w)?;
        }
        made.ok_or_else(|| "no buffer".to_owned())
    }

    /// Runs one pass over `target` (`gpu`: its card address): a write of
    /// every element with `mark`, or a read with thread 0's copy of the
    /// element at `probe` into the result buffer. Returns its seconds on the
    /// card.
    fn pass(&self, gpu: u64, write: bool, probe: u32, mark: u32) -> Res<f64> {
        self.pass_as(gpu, u32::from(write), probe, mark)
    }

    /// [`Gpu::pass`] with the shader's mode: 0 read, 1 write, 2 one 16-byte
    /// store per thread side by side, 3 one 4-byte store per thread.
    fn pass_as(&self, gpu: u64, mode: u32, probe: u32, mark: u32) -> Res<f64> {
        let write = mode != 0;
        let constants = [STRIDE as u32, probe, mode, mark];
        // SAFETY: records and runs one list over buffers that outlive the
        // wait at its end; the constants live through the call.
        unsafe {
            self.allocator.Reset().map_err(w)?;
            self.list
                .Reset(&self.allocator, &self.pipeline)
                .map_err(w)?;
            self.list.SetComputeRootSignature(&self.root);
            self.list
                .SetComputeRoot32BitConstants(0, 4, constants.as_ptr().cast(), 0);
            self.list.SetComputeRootShaderResourceView(1, gpu);
            self.list.SetComputeRootUnorderedAccessView(
                2,
                if write {
                    gpu
                } else {
                    self.result.GetGPUVirtualAddress()
                },
            );
            self.list
                .EndQuery(&self.stamps, D3D12_QUERY_TYPE_TIMESTAMP, 0);
            self.list.Dispatch((STRIDE / 256) as u32, 1, 1);
            self.list
                .EndQuery(&self.stamps, D3D12_QUERY_TYPE_TIMESTAMP, 1);
            self.list.ResolveQueryData(
                &self.stamps,
                D3D12_QUERY_TYPE_TIMESTAMP,
                0,
                2,
                &self.stamped,
                0,
            );
            self.list.Close().map_err(w)?;
            self.queue
                .ExecuteCommandLists(&[Some(self.list.cast().map_err(w)?)]);
            self.wait()?;
            let [a, b] = std::ptr::read_volatile(self.stamped_at.cast::<[u64; 2]>());
            Ok(b.saturating_sub(a) as f64 / self.frequency as f64)
        }
    }

    /// Seconds on the card of a copy of [`SIZE`] bytes, `to` or from
    /// `target` against the card's buffer.
    fn copy(&self, target: &ID3D12Resource, to: bool) -> Res<f64> {
        let (dst, src) = if to {
            (target, &self.source)
        } else {
            (&self.source, target)
        };
        // SAFETY: records and runs one list over buffers that outlive the
        // wait at its end.
        unsafe {
            self.allocator.Reset().map_err(w)?;
            self.list.Reset(&self.allocator, None).map_err(w)?;
            self.list
                .EndQuery(&self.stamps, D3D12_QUERY_TYPE_TIMESTAMP, 0);
            self.list.CopyBufferRegion(dst, 0, src, 0, SIZE as u64);
            self.list
                .EndQuery(&self.stamps, D3D12_QUERY_TYPE_TIMESTAMP, 1);
            self.list.ResolveQueryData(
                &self.stamps,
                D3D12_QUERY_TYPE_TIMESTAMP,
                0,
                2,
                &self.stamped,
                0,
            );
            self.list.Close().map_err(w)?;
            self.queue
                .ExecuteCommandLists(&[Some(self.list.cast().map_err(w)?)]);
            self.wait()?;
            let [a, b] = std::ptr::read_volatile(self.stamped_at.cast::<[u64; 2]>());
            Ok(b.saturating_sub(a) as f64 / self.frequency as f64)
        }
    }

    fn wait(&self) -> Res<()> {
        let value = self.next.get() + 1;
        self.next.set(value);
        // SAFETY: plain fence calls; the event is ours.
        unsafe {
            self.queue.Signal(&self.fence, value).map_err(w)?;
            if self.fence.GetCompletedValue() < value {
                self.fence
                    .SetEventOnCompletion(value, self.event)
                    .map_err(w)?;
                WaitForSingleObject(self.event, 30_000);
            }
            self.device
                .GetDeviceRemovedReason()
                .map_err(|e| format!("the device was removed: {}", e.message()))?;
        }
        Ok(())
    }

    /// The best GB/s of [`RUNS`] passes.
    fn speed(&self, gpu: u64, write: bool) -> Res<f64> {
        let mut best = f64::MAX;
        for _ in 0..RUNS {
            best = best.min(self.pass(gpu, write, 0, 0x5eed)?);
        }
        Ok(SIZE as f64 / best / 1e9)
    }

    /// Measures `target`: the card reading what the CPU wrote (if the CPU
    /// reaches it), read and write speed, the CPU reading what the card
    /// wrote.
    fn measure(&self, target: &Target, out: &mut Vec<String>) {
        let gpu = unsafe { target.buffer.GetGPUVirtualAddress() };
        let mut said = format!("  {}: card address {gpu:#x}", target.name);
        if let Some(cpu) = target.cpu {
            said += &format!(
                ", CPU address {:#x} (below 2^40: {})",
                cpu as usize,
                (cpu as usize) < 1 << 40
            );
        }
        out.push(said);
        if let Some(cpu) = target.cpu {
            let filled = fill(cpu);
            out.push(format!("    CPU writes it at {filled:.2} GB/s"));
            let probe = (STRIDE * 5 + 7) * 16;
            match self.pass(gpu, false, probe as u32, 0) {
                Ok(_) => {
                    // SAFETY: the result buffer's first 16 bytes, mapped.
                    let got = unsafe { std::ptr::read_volatile(self.result_at.cast::<[u32; 4]>()) };
                    let w0 = (probe / 4) as u32;
                    let want = [w0, w0 + 1, w0 + 2, w0 + 3];
                    out.push(if got == want {
                        "    the card reads what the CPU wrote: yes".to_owned()
                    } else {
                        format!("    the card reads what the CPU wrote: NO ({got:x?}, expected {want:x?})")
                    });
                }
                Err(e) => {
                    out.push(format!("    read pass failed: {e}"));
                    return;
                }
            }
        }
        match self.speed(gpu, false) {
            Ok(v) => out.push(format!("    card reads at {v:.1} GB/s")),
            Err(e) => {
                out.push(format!("    read passes failed: {e}"));
                return;
            }
        }
        match self.speed(gpu, true) {
            Ok(v) => out.push(format!("    card writes at {v:.1} GB/s")),
            Err(e) => {
                out.push(format!("    write passes failed: {e}"));
                return;
            }
        }
        for (mode, bytes, what) in [
            (2u32, SIZE / 16, "one 16-byte store per thread"),
            (3, SIZE / 64, "one 4-byte store per thread"),
        ] {
            let mut best = f64::MAX;
            for _ in 0..RUNS {
                match self.pass_as(gpu, mode, 0, 0x5eed) {
                    Ok(t) => best = best.min(t),
                    Err(e) => {
                        out.push(format!("    write passes failed: {e}"));
                        return;
                    }
                }
            }
            out.push(format!(
                "    card writes at {:.1} GB/s ({what}, {} MiB)",
                bytes as f64 / best / 1e9,
                bytes >> 20
            ));
        }
        for to in [true, false] {
            let mut best = f64::MAX;
            for _ in 0..RUNS {
                match self.copy(&target.buffer, to) {
                    Ok(t) => best = best.min(t),
                    Err(e) => {
                        out.push(format!("    copy failed: {e}"));
                        return;
                    }
                }
            }
            out.push(format!(
                "    a copy {} the card's memory runs at {:.1} GB/s",
                if to { "into it from" } else { "from it into" },
                SIZE as f64 / best / 1e9
            ));
        }
        // The write pass again, as the copy left it: the CPU check below
        // reads what the pass wrote.
        if let Err(e) = self.pass(gpu, true, 0, 0x5eed) {
            out.push(format!("    write pass failed: {e}"));
            return;
        }
        if let Some(cpu) = target.cpu {
            out.push(match written(cpu, 0x5eed) {
                None => "    the CPU reads what the card wrote, in place: yes".to_owned(),
                Some(why) => format!("    the CPU reads what the card wrote, in place: NO ({why})"),
            });
            // The CPU's read speed over 16 MiB (uncached memory is slow).
            let started = Instant::now();
            let mut sum = 0u64;
            for i in (0..16 << 20).step_by(8) {
                // SAFETY: inside the `SIZE` bytes, 8-aligned.
                sum =
                    sum.wrapping_add(unsafe { std::ptr::read_volatile(cpu.add(i).cast::<u64>()) });
            }
            let speed = (16 << 20) as f64 / started.elapsed().as_secs_f64() / 1e9;
            out.push(format!(
                "    CPU reads it at {speed:.2} GB/s ({:x})",
                sum & 0xf
            ));
        }
    }

    /// A heap opened over `[at, at + size)` and a buffer placed over all of
    /// it, with what was found on the way.
    fn open(
        &self,
        at: *mut u8,
        size: usize,
        out: &mut Vec<String>,
    ) -> Option<(ID3D12Heap, ID3D12Resource)> {
        let device: ID3D12Device13 = match self.device.cast() {
            Ok(d) => d,
            Err(e) => {
                out.push(format!("    no ID3D12Device13: {}", e.message()));
                return None;
            }
        };
        let (set_before, _) = process_memory();
        let started = Instant::now();
        // SAFETY: memory of ours, alive while the heap is.
        let heap: ID3D12Heap = match unsafe { device.OpenExistingHeapFromAddress1(at.cast(), size) }
        {
            Ok(h) => h,
            Err(e) => {
                out.push(format!("    the heap does not open: {}", e.message()));
                return None;
            }
        };
        let took = started.elapsed();
        let (set_after, _) = process_memory();
        // SAFETY: a plain query.
        let desc = unsafe { heap.GetDesc() };
        out.push(format!(
            "    heap opened in {:.2} ms (working set {:+.1} MiB): {} bytes, type {}, CPU page {}, pool {}, flags {:#x}",
            took.as_secs_f64() * 1e3,
            mib(set_after) - mib(set_before),
            desc.SizeInBytes,
            desc.Properties.Type.0,
            desc.Properties.CPUPageProperty.0,
            desc.Properties.MemoryPoolPreference.0,
            desc.Flags.0
        ));
        let mut flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        if desc.Flags.0 & D3D12_HEAP_FLAG_SHARED_CROSS_ADAPTER.0 != 0 {
            flags |= D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER;
        }
        let mut buffer: Option<ID3D12Resource> = None;
        // SAFETY: a buffer over the whole heap.
        let placed = unsafe {
            self.device.CreatePlacedResource(
                &heap,
                0,
                &buffer_desc(size as u64, flags),
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut buffer,
            )
        };
        match (placed, buffer) {
            (Ok(()), Some(buffer)) => Some((heap, buffer)),
            (r, _) => {
                out.push(format!(
                    "    no buffer placed over it (flags {:#x}): {}",
                    flags.0,
                    r.err().map_or("none made".to_owned(), |e| e.message())
                ));
                None
            }
        }
    }

    fn all(&self, out: &mut Vec<String>) {
        // What the device offers.
        let mut o16 = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
        let mut o = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
        // SAFETY: each query writes its own structure of the given size.
        unsafe {
            let _ = self.device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS16,
                (&raw mut o16).cast(),
                size_of_val(&o16) as u32,
            );
            let _ = self.device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS,
                (&raw mut o).cast(),
                size_of_val(&o) as u32,
            );
        }
        out.push(format!(
            "device: GPU upload heaps {}, tiled resources tier {}, resource heap tier {}, ID3D12Device13 {}",
            o16.GPUUploadHeapSupported.as_bool(),
            o.TiledResourcesTier.0,
            o.ResourceHeapTier.0,
            self.device.cast::<ID3D12Device13>().is_ok()
        ));
        out.push(format!(
            "measures over {} MiB, best of {RUNS} passes",
            SIZE >> 20
        ));
        // Everything made lives to the end: no heap outlives its memory.
        let mut keep: Vec<(ID3D12Heap, ID3D12Resource)> = Vec::new();

        // The card's own memory.
        match Self::committed(
            &self.device,
            D3D12_HEAP_TYPE_DEFAULT,
            SIZE as u64,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_COMMON,
        ) {
            Ok(buffer) => self.measure(
                &Target {
                    name: "the card's memory (DEFAULT)",
                    buffer,
                    cpu: None,
                },
                out,
            ),
            Err(e) => out.push(format!("  the card's memory: no buffer: {e}")),
        }

        // A GPU upload heap: the card's memory, mapped for the CPU.
        if o16.GPUUploadHeapSupported.as_bool() {
            match Self::committed(
                &self.device,
                D3D12_HEAP_TYPE_GPU_UPLOAD,
                SIZE as u64,
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COMMON,
            ) {
                Ok(buffer) => {
                    let mut at = std::ptr::null_mut();
                    // SAFETY: maps the whole buffer.
                    match unsafe { buffer.Map(0, None, Some(&mut at)) } {
                        Ok(()) => {
                            let cpu = at.cast::<u8>();
                            let mut old = 0;
                            // SAFETY: the mapped first page; its protection is
                            // given back at once.
                            let guarded = unsafe {
                                VirtualProtect(cpu.cast(), 4096, PAGE_READONLY, &mut old)
                            } != 0;
                            if guarded {
                                // SAFETY: as above.
                                unsafe { VirtualProtect(cpu.cast(), 4096, old, &mut old) };
                            }
                            out.push(format!(
                                "  GPU upload heap: VirtualProtect on its mapping works: {guarded}"
                            ));
                            self.measure(
                                &Target {
                                    name: "GPU upload heap (the card's, mapped)",
                                    buffer,
                                    cpu: Some(cpu),
                                },
                                out,
                            );
                        }
                        Err(e) => {
                            out.push(format!("  GPU upload heap: no mapping: {}", e.message()))
                        }
                    }
                }
                Err(e) => out.push(format!("  GPU upload heap: no buffer: {e}")),
            }
        }

        // The PC's memory through the runtime's own heaps, for reference:
        // cached for the CPU (write-back) and write-combined.
        for (name, page) in [
            (
                "the PC's memory, write-back (CUSTOM L0)",
                D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            ),
            (
                "the PC's memory, write-combined (CUSTOM L0)",
                D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE,
            ),
        ] {
            match Self::committed_pc(&self.device, SIZE as u64, page) {
                Ok(buffer) => {
                    let mut at = std::ptr::null_mut();
                    // SAFETY: maps the whole buffer.
                    match unsafe { buffer.Map(0, None, Some(&mut at)) } {
                        Ok(()) => self.measure(
                            &Target {
                                name,
                                buffer,
                                cpu: Some(at.cast()),
                            },
                            out,
                        ),
                        Err(e) => out.push(format!("  {name}: no mapping: {}", e.message())),
                    }
                }
                Err(e) => out.push(format!("  {name}: no buffer: {e}")),
            }
        }

        // (a) Committed memory below 2^40, untouched when the heap opens.
        out.push("  (a) committed memory (VirtualAlloc2, below 2^40):".to_owned());
        let mut plain = None;
        match reserve(SIZE, MEM_COMMIT, PAGE_READWRITE) {
            Ok(at) => {
                if let Some((heap, buffer)) = self.open(at, SIZE, out) {
                    self.measure(
                        &Target {
                            name: "(a)",
                            buffer: buffer.clone(),
                            cpu: Some(at),
                        },
                        out,
                    );
                    plain = Some((at, heap.clone()));
                    keep.push((heap, buffer));
                }
            }
            Err(e) => out.push(format!("    {e}")),
        }

        // (b) The same, write-watched as title memory is.
        out.push("  (b) committed memory with write watching:".to_owned());
        match reserve(SIZE, MEM_COMMIT | MEM_WRITE_WATCH, PAGE_READWRITE) {
            Ok(at) => {
                if let Some((heap, buffer)) = self.open(at, SIZE, out) {
                    let pages = |reset: bool| {
                        let mut found = vec![std::ptr::null_mut(); SIZE / 4096];
                        let (mut count, mut granularity) = (found.len(), 0u32);
                        // SAFETY: `found` has room for `count` addresses.
                        let r = unsafe {
                            GetWriteWatch(
                                u32::from(reset),
                                at.cast(),
                                SIZE,
                                found.as_mut_ptr(),
                                &mut count,
                                &mut granularity,
                            )
                        };
                        if r == 0 { count as i64 } else { -1 }
                    };
                    fill(at);
                    let by_cpu = pages(true);
                    let _ = self.pass(unsafe { buffer.GetGPUVirtualAddress() }, true, 0, 0x5eed);
                    let by_card = pages(false);
                    out.push(format!(
                        "    pages written: by the CPU {by_cpu} of {}, by the card after that {by_card} (-1: the query failed)",
                        SIZE / 4096
                    ));
                    self.measure(
                        &Target {
                            name: "(b)",
                            buffer: buffer.clone(),
                            cpu: Some(at),
                        },
                        out,
                    );
                    keep.push((heap, buffer));
                }
            }
            Err(e) => out.push(format!("    {e}")),
        }

        // (c) A section's view in place of a placeholder, as physical pages
        // are mapped; (d) the same section at a second address.
        out.push("  (c) a pagefile section's view in place of a placeholder:".to_owned());
        let views = section(SIZE).and_then(|s| {
            let c = reserve(SIZE, MEM_RESERVE_PLACEHOLDER, PAGE_NOACCESS)?;
            map_into(s, c, 0, SIZE)?;
            let d = reserve(SIZE, MEM_RESERVE_PLACEHOLDER, PAGE_NOACCESS)?;
            map_into(s, d, 0, SIZE)?;
            Ok((c, d))
        });
        match views {
            Ok((c, d)) => {
                if let Some((heap, buffer)) = self.open(c, SIZE, out) {
                    self.measure(
                        &Target {
                            name: "(c)",
                            buffer: buffer.clone(),
                            cpu: Some(c),
                        },
                        out,
                    );
                    keep.push((heap, buffer));
                }
                out.push("  (d) the same section at a second address (an alias):".to_owned());
                if let Some((heap, buffer)) = self.open(d, SIZE, out) {
                    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
                    match self.pass(gpu, true, 0, 0xa11a5) {
                        Ok(_) => out.push(match written(c, 0xa11a5) {
                            None => "    the card writes through the second address, the CPU reads it at the first: yes".to_owned(),
                            Some(why) => format!("    the card writes through the second address, the CPU reads it at the first: NO ({why})"),
                        }),
                        Err(e) => out.push(format!("    write pass failed: {e}")),
                    }
                    keep.push((heap, buffer));
                }
            }
            Err(e) => out.push(format!("    {e}")),
        }

        // (e) Two sections' views side by side, one heap over both.
        out.push("  (e) two sections' views side by side, one heap over both:".to_owned());
        let pair = (|| {
            let (s1, s2) = (section(SIZE / 2)?, section(SIZE / 2)?);
            let at = reserve(SIZE, MEM_RESERVE_PLACEHOLDER, PAGE_NOACCESS)?;
            // SAFETY: splits our placeholder into two halves.
            if unsafe { VirtualFree(at.cast(), SIZE / 2, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER) }
                == 0
            {
                return Err(last_error("VirtualFree (split)"));
            }
            map_into(s1, at, 0, SIZE / 2)?;
            // SAFETY: the second half of the same reservation.
            map_into(s2, unsafe { at.add(SIZE / 2) }, 0, SIZE / 2)?;
            Ok(at)
        })();
        match pair {
            Ok(at) => {
                if let Some((heap, buffer)) = self.open(at, SIZE, out) {
                    self.measure(
                        &Target {
                            name: "(e)",
                            buffer: buffer.clone(),
                            cpu: Some(at),
                        },
                        out,
                    );
                    keep.push((heap, buffer));
                }
            }
            Err(e) => out.push(format!("    {e}")),
        }

        // A heap per 64 KiB view, made and let go.
        out.push(format!("  a heap per 64 KiB view, {CHURN} times:"));
        let churn = (|| {
            let s = section(TILE)?;
            let device: ID3D12Device13 = self.device.cast().map_err(w)?;
            let (mut open, mut place, total) = (0.0, 0.0, Instant::now());
            for _ in 0..CHURN {
                let at = reserve(TILE, MEM_RESERVE_PLACEHOLDER, PAGE_NOACCESS)?;
                map_into(s, at, 0, TILE)?;
                let t = Instant::now();
                // SAFETY: the view is ours and outlives the heap.
                let heap: ID3D12Heap =
                    unsafe { device.OpenExistingHeapFromAddress1(at.cast(), TILE) }.map_err(w)?;
                open += t.elapsed().as_secs_f64();
                let t = Instant::now();
                let desc = unsafe { heap.GetDesc() };
                let mut flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
                if desc.Flags.0 & D3D12_HEAP_FLAG_SHARED_CROSS_ADAPTER.0 != 0 {
                    flags |= D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER;
                }
                let mut buffer: Option<ID3D12Resource> = None;
                // SAFETY: a buffer over the whole heap.
                unsafe {
                    self.device
                        .CreatePlacedResource(
                            &heap,
                            0,
                            &buffer_desc(TILE as u64, flags),
                            D3D12_RESOURCE_STATE_COMMON,
                            None,
                            &mut buffer,
                        )
                        .map_err(w)?;
                }
                place += t.elapsed().as_secs_f64();
                drop(buffer);
                drop(heap);
                // SAFETY: unmaps our view; its range is free afterwards.
                unsafe {
                    UnmapViewOfFile2(
                        GetCurrentProcess(),
                        windows_sys::Win32::System::Memory::MEMORY_MAPPED_VIEW_ADDRESS {
                            Value: at.cast(),
                        },
                        0,
                    )
                };
            }
            let n = CHURN as f64;
            Ok::<_, String>(format!(
                "    open {:.1} us, place {:.1} us, whole cycle (map, open, place, let go, unmap) {:.1} us each",
                open / n * 1e6,
                place / n * 1e6,
                total.elapsed().as_secs_f64() / n * 1e6
            ))
        })();
        out.push(churn.unwrap_or_else(|e| format!("    {e}")));

        // One card address range over an opened heap's tiles: last, a
        // refusal may remove the device.
        out.push("  a reserved buffer mapped onto (a)'s tiles:".to_owned());
        match (plain, o.TiledResourcesTier.0 >= 1) {
            (None, _) => out.push("    (a) did not open".to_owned()),
            (_, false) => out.push("    no tiled resources".to_owned()),
            (Some((at, heap)), true) => {
                let mut reserved: Option<ID3D12Resource> = None;
                // SAFETY: a plain reserved buffer; the mapping's arrays live
                // through the call.
                let made = unsafe {
                    self.device.CreateReservedResource(
                        &buffer_desc(SIZE as u64, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS),
                        D3D12_RESOURCE_STATE_COMMON,
                        None,
                        &mut reserved,
                    )
                };
                match (made, reserved) {
                    (Ok(()), Some(reserved)) => {
                        let tiles = (SIZE / TILE) as u32;
                        let start = D3D12_TILED_RESOURCE_COORDINATE::default();
                        let region = D3D12_TILE_REGION_SIZE {
                            NumTiles: tiles,
                            ..Default::default()
                        };
                        let (flag, offset) = (D3D12_TILE_RANGE_FLAG_NONE, 0u32);
                        unsafe {
                            self.queue.UpdateTileMappings(
                                &reserved,
                                1,
                                Some(&start),
                                Some(&region),
                                &heap,
                                1,
                                Some(&flag),
                                Some(&offset),
                                Some(&tiles),
                                D3D12_TILE_MAPPING_FLAG_NONE,
                            );
                        }
                        let gpu = unsafe { reserved.GetGPUVirtualAddress() };
                        match self.pass(gpu, true, 0, 0x711e) {
                            Ok(_) => out.push(match written(at, 0x711e) {
                                None => "    the card writes through the reserved buffer into (a)'s memory: yes".to_owned(),
                                Some(why) => format!("    the card writes through the reserved buffer into (a)'s memory: NO ({why})"),
                            }),
                            Err(e) => out.push(format!("    write pass failed: {e}")),
                        }
                    }
                    (r, _) => out.push(format!(
                        "    no reserved buffer: {}",
                        r.err().map_or("none made".to_owned(), |e| e.message())
                    )),
                }
            }
        }
        let (set, committed) = process_memory();
        out.push(format!(
            "process at the end: working set {:.0} MiB, committed {:.0} MiB",
            mib(set),
            mib(committed)
        ));
        drop(keep);
    }
}
