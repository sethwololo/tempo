//! Reads of title memory in place, without a call into the system (x86_64
//! builds), where we know the pages are readable before touching them.
//!
//! A refresh reads title memory through the kernel
//! (`crate::host::copy_mapped`, `ReadProcessMemory` of our own process) so
//! that a page that is not there (the runtime remapping it, a streamed
//! texture's missing mips) makes the read fail instead of faulting. That is
//! a system call per range: 19,592 a frame in the refresh phase of one run,
//! 75.9 ms with their bytes, and under Wine each one also takes the lock
//! over the process's memory map.
//!
//! Here the bytes are copied by bounded loads and stores, only where the
//! source is known readable from our own notes, decided before the copy
//! (`crate::watch::read_only_why`): every 64 KiB block of the range is
//! view memory we made read-only ourselves and the runtime has not remapped
//! since, and the copy runs while the runtime cannot remap it
//! (`crate::watch::title_memory_reading_now`). Only into memory of ours
//! (`crate::host::read_to`). Anything else (write-watched heaps, whose
//! protection is the title's; blocks open for writing; memory that is no
//! title memory, such as the thread stack beside title memory that one run
//! read through its guard page) goes through the kernel, as before.
//!
//! Two kinds of memory are read in place with the guards not asked:
//! - a range that lies whole in one of the title's heaps committed at their
//!   reservation, the write-combined heap and the coherent heaps
//!   (`crate::regions::in_committed_heap`), with nothing asked at all: the
//!   title makes each with one call that reserves and commits it readable
//!   and writable, the runtime answers the call with plain committed memory
//!   and maps no view into it (`tempo_hle`, `XMemVirtualAlloc`), the
//!   title has no call that changes a protection, and it frees them only as
//!   it ends. Buffer objects' and taken buffers' bytes are read from them
//!   at every close of a lock;
//! - a range that views the runtime mapped show whole
//!   (`crate::titleviews::shown`), asked while the mapping holds still, for
//!   every reader ([`read`] says why such a view is readable).
//!
//! A vectored handler stays as a backstop: an access violation or in-page
//! error inside either routine's copy sends the thread to that routine's
//! failure return, and the kernel then reads the range. The reads above
//! expect none; one reader relies on it ([`copy_known`] of memory that
//! may be gone). Guard pages and stack overflows are not taken.
//!
//! The two copy routines, the handler's ranges and their tests are ported
//! from VODKA (skuza-oss/vodka, GPL-3.0-or-later, a modified version of
//! larp), `crates/larp-gpu/src/safecopy.rs` at v0.8.1 (its 82fd387, a89d025,
//! 8a34cee, 16e2d10 and 5be1e92, by skuza-oss and skuzadev), in place of
//! larp's one `rep movsb`: SSE2 loads and stores with overlapping heads and
//! tails under 256 bytes, a 256-byte AVX2 loop from there where the
//! processor has it. Its switch for the length where the second begins is
//! left out. Measured here (a Ryzen 7 9800X3D, each copy from another place
//! of a 256 MiB source) into write-combined memory, as the fed heap's
//! upload memory is: 200 bytes 131 to 20 ns, 1 KiB 98 to 51 ns, 3.6 KiB (the
//! fed heap's mean cache write-back) 252 to 162 ns, 16 KiB 775 to 720 ns,
//! 128 KiB the same; into plain memory 48 bytes 10.8 to 4.4 ns, 3.6 KiB 206
//! to 182 ns, 128 KiB 4.4 to 5.0 us.

#[cfg(target_arch = "x86_64")]
std::arch::global_asm!(
    ".section .text,\"xr\"",
    ".p2align 4",
    ".globl tempo_read_in_place",
    ".def tempo_read_in_place; .scl 2; .type 32; .endef",
    ".seh_proc tempo_read_in_place",
    "tempo_read_in_place:",
    ".seh_endprologue",
    ".globl tempo_read_in_place_at",
    "tempo_read_in_place_at:",
    // Only volatile Windows x64 registers. No AVX state on this path.
    "cmp r8, 64",
    "jb 8f",
    "2:",
    "movdqu xmm0, [rdx]",
    "movdqu xmm1, [rdx + 16]",
    "movdqu xmm2, [rdx + 32]",
    "movdqu xmm3, [rdx + 48]",
    "movdqu [rcx], xmm0",
    "movdqu [rcx + 16], xmm1",
    "movdqu [rcx + 32], xmm2",
    "movdqu [rcx + 48], xmm3",
    "add rdx, 64",
    "add rcx, 64",
    "sub r8, 64",
    "jz 7f",
    "cmp r8, 64",
    "jae 2b",
    "8:",
    "cmp r8, 32",
    "jb 3f",
    // Head and overlapping tail stay inside the remaining 32..63 bytes.
    "lea r9, [rdx + r8 - 32]",
    "lea r10, [rcx + r8 - 32]",
    "movdqu xmm0, [rdx]",
    "movdqu xmm1, [rdx + 16]",
    "movdqu [rcx], xmm0",
    "movdqu [rcx + 16], xmm1",
    "movdqu xmm0, [r9]",
    "movdqu xmm1, [r9 + 16]",
    "movdqu [r10], xmm0",
    "movdqu [r10 + 16], xmm1",
    "jmp 7f",
    "3:",
    "cmp r8, 16",
    "jb 4f",
    "movdqu xmm0, [rdx]",
    "movdqu xmm1, [rdx + r8 - 16]",
    "movdqu [rcx], xmm0",
    "movdqu [rcx + r8 - 16], xmm1",
    "jmp 7f",
    "4:",
    "cmp r8, 8",
    "jb 5f",
    "mov rax, [rdx]",
    "mov r9, [rdx + r8 - 8]",
    "mov [rcx], rax",
    "mov [rcx + r8 - 8], r9",
    "jmp 7f",
    "5:",
    "cmp r8, 4",
    "jb 6f",
    "mov eax, [rdx]",
    "mov r9d, [rdx + r8 - 4]",
    "mov [rcx], eax",
    "mov [rcx + r8 - 4], r9d",
    "jmp 7f",
    "6:",
    "test r8, r8",
    "jz 7f",
    // First, middle and last are all in range even for a single byte.
    "mov r9, r8",
    "shr r9, 1",
    "mov al, [rdx]",
    "mov r10b, [rdx + r9]",
    "mov r11b, [rdx + r8 - 1]",
    "mov [rcx], al",
    "mov [rcx + r9], r10b",
    "mov [rcx + r8 - 1], r11b",
    "7:",
    ".globl tempo_read_in_place_end",
    "tempo_read_in_place_end:",
    "xor eax, eax",
    "ret",
    ".globl tempo_read_in_place_fault",
    "tempo_read_in_place_fault:",
    "mov eax, 1",
    "ret",
    ".seh_endproc",
    ".p2align 4",
    ".globl tempo_read_in_place_avx2",
    ".def tempo_read_in_place_avx2; .scl 2; .type 32; .endef",
    ".seh_proc tempo_read_in_place_avx2",
    "tempo_read_in_place_avx2:",
    ".seh_endprologue",
    ".globl tempo_read_in_place_avx2_at",
    "tempo_read_in_place_avx2_at:",
    // Keep the Windows x64 arguments in volatile registers, including on
    // the fault exit. Two cache-line pairs per iteration, in store order.
    "cmp r8, 256",
    "jb 3f",
    "2:",
    "cmp r8, 512",
    "jb 8f",
    "prefetcht0 [rdx + 256]",
    "prefetcht0 [rdx + 384]",
    "8:",
    "vmovdqu ymm0, [rdx]",
    "vmovdqu ymm1, [rdx + 32]",
    "vmovdqu ymm2, [rdx + 64]",
    "vmovdqu ymm3, [rdx + 96]",
    "vmovdqu [rcx], ymm0",
    "vmovdqu [rcx + 32], ymm1",
    "vmovdqu [rcx + 64], ymm2",
    "vmovdqu [rcx + 96], ymm3",
    "vmovdqu ymm0, [rdx + 128]",
    "vmovdqu ymm1, [rdx + 160]",
    "vmovdqu ymm2, [rdx + 192]",
    "vmovdqu ymm3, [rdx + 224]",
    "vmovdqu [rcx + 128], ymm0",
    "vmovdqu [rcx + 160], ymm1",
    "vmovdqu [rcx + 192], ymm2",
    "vmovdqu [rcx + 224], ymm3",
    "add rdx, 256",
    "add rcx, 256",
    "sub r8, 256",
    "cmp r8, 256",
    "jae 2b",
    "test r8, r8",
    "jz 6f",
    "3:",
    "test r8b, 128",
    "jz 4f",
    "vmovdqu ymm0, [rdx]",
    "vmovdqu ymm1, [rdx + 32]",
    "vmovdqu ymm2, [rdx + 64]",
    "vmovdqu ymm3, [rdx + 96]",
    "vmovdqu [rcx], ymm0",
    "vmovdqu [rcx + 32], ymm1",
    "vmovdqu [rcx + 64], ymm2",
    "vmovdqu [rcx + 96], ymm3",
    "add rdx, 128",
    "add rcx, 128",
    "4:",
    "test r8b, 64",
    "jz 5f",
    "vmovdqu ymm0, [rdx]",
    "vmovdqu ymm1, [rdx + 32]",
    "vmovdqu [rcx], ymm0",
    "vmovdqu [rcx + 32], ymm1",
    "add rdx, 64",
    "add rcx, 64",
    "5:",
    "test r8b, 32",
    "jz 7f",
    "vmovdqu ymm0, [rdx]",
    "vmovdqu [rcx], ymm0",
    "add rdx, 32",
    "add rcx, 32",
    "7:",
    // Entry is at least 64 bytes, so even a one-byte remainder has a
    // complete final vector inside the original range.
    "and r8, 31",
    "jz 6f",
    "vmovdqu ymm0, [rdx + r8 - 32]",
    "vmovdqu [rcx + r8 - 32], ymm0",
    "6:",
    "vzeroupper",
    ".globl tempo_read_in_place_avx2_end",
    "tempo_read_in_place_avx2_end:",
    "xor eax, eax",
    "ret",
    ".globl tempo_read_in_place_avx2_fault",
    "tempo_read_in_place_avx2_fault:",
    "vzeroupper",
    "mov eax, 1",
    "ret",
    ".seh_endproc",
);

#[cfg(target_arch = "x86_64")]
unsafe extern "C" {
    /// Copies `len` bytes from `src` to `dst`; 0 if done, 1 if a page
    /// faulted (part of `dst` may be written).
    fn tempo_read_in_place(dst: *mut u8, src: *const u8, len: usize) -> u32;
    fn tempo_read_in_place_avx2(dst: *mut u8, src: *const u8, len: usize) -> u32;
    /// The copy instruction range `[at, end)`, and where a fault in it goes on.
    static tempo_read_in_place_at: u8;
    static tempo_read_in_place_end: u8;
    static tempo_read_in_place_fault: u8;
    static tempo_read_in_place_avx2_at: u8;
    static tempo_read_in_place_avx2_end: u8;
    static tempo_read_in_place_avx2_fault: u8;
}

/// The length from which a copy goes to the 256-byte loop, where the
/// processor has AVX2. That routine's tail backs up into the vector before
/// it, so nothing under 64 bytes may go there.
#[cfg(target_arch = "x86_64")]
const AVX2_FROM: usize = 256;

/// Copies `len` bytes from `src` to `dst` with the routine for their
/// length; 0 if done, 1 if a page faulted (part of `dst` may be written).
///
/// # Safety
/// `dst` is mapped writable memory of `len` bytes, apart from the source,
/// and the vectored handler is installed ([`install`]).
#[cfg(target_arch = "x86_64")]
#[inline]
unsafe fn read_in_place(dst: *mut u8, src: *const u8, len: usize) -> u32 {
    if len >= AVX2_FROM && std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the caller's; the processor has AVX2 and `len` is 64 or more.
        unsafe { tempo_read_in_place_avx2(dst, src, len) }
    } else {
        // SAFETY: the caller's.
        unsafe { tempo_read_in_place(dst, src, len) }
    }
}

#[cfg(target_arch = "x86_64")]
fn install() {
    use windows_sys::Win32::Foundation::{
        EXCEPTION_ACCESS_VIOLATION, EXCEPTION_IN_PAGE_ERROR, NTSTATUS,
    };
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
        EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn on_fault(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception being dispatched and the
        // faulting thread's context.
        unsafe {
            let r = &*(*info).ExceptionRecord;
            let code = r.ExceptionCode;
            if code != EXCEPTION_ACCESS_VIOLATION as NTSTATUS
                && code != EXCEPTION_IN_PAGE_ERROR as NTSTATUS
            {
                return EXCEPTION_CONTINUE_SEARCH;
            }
            let context = &mut *(*info).ContextRecord;
            let rip = context.Rip as usize;
            let within = |at: &u8, end: &u8| {
                rip >= std::ptr::from_ref(at) as usize && rip < std::ptr::from_ref(end) as usize
            };
            // Not expected (the source is known readable, the destination
            // is ours): the kernel reads the range, as it would have.
            if within(&tempo_read_in_place_at, &tempo_read_in_place_end) {
                context.Rip = std::ptr::addr_of!(tempo_read_in_place_fault) as u64;
                return EXCEPTION_CONTINUE_EXECUTION;
            }
            if within(&tempo_read_in_place_avx2_at, &tempo_read_in_place_avx2_end) {
                context.Rip = std::ptr::addr_of!(tempo_read_in_place_avx2_fault) as u64;
                return EXCEPTION_CONTINUE_EXECUTION;
            }
            EXCEPTION_CONTINUE_SEARCH
        }
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: the handler reads the exception and moves only a thread that
    // faulted inside one of our two copy routines to that routine's failure
    // return.
    ONCE.call_once(|| unsafe {
        AddVectoredExceptionHandler(1, Some(on_fault));
    });
}

/// Since the last frame-rate line, reads of title memory that went through
/// the kernel, by why, as (reads, bytes): 0 into title memory (a title
/// buffer copy), 1 unused, 2 the runtime was changing the
/// range's mapping, 3 the guards' lock was held, 4 view memory the guards
/// know but do not hold read-only now, 5 memory the guards do not keep.
pub(crate) static NOT_IN_PLACE: [[std::sync::atomic::AtomicU64; 2]; 6] =
    [const { [const { std::sync::atomic::AtomicU64::new(0) }; 2] }; 6];

/// Counts a read the kernel does, `why` as in [`NOT_IN_PLACE`].
pub(crate) fn not_in_place(why: usize, len: usize) {
    NOT_IN_PLACE[why][0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    NOT_IN_PLACE[why][1].fetch_add(len as u64, std::sync::atomic::Ordering::Relaxed);
}

/// How a copy or fill step's first read of title memory went
/// ([`step`]); the index of a row of [`STEPS`].
pub(crate) mod how {
    /// In place: views the runtime mapped show every byte ([`super::read`]).
    pub(crate) const VIEWS: u8 = 0;
    /// In place by the guards' rule (blocks read-only by our hand).
    pub(crate) const GUARDS: u8 = 1;
    /// Done on the card (`host::copy_late`, `host::fill_late`): no
    /// read on the CPU.
    #[cfg(feature = "diagnostics")]
    pub(crate) const CARD: u8 = 2;
    /// Through the kernel: the destination is title memory (a title buffer
    /// copy on the CPU), which is only written through it.
    pub(crate) const TITLE_DST: u8 = 3;
    /// Through the kernel: views do not show every byte and the guards'
    /// rule says no.
    pub(crate) const NOT_SHOWN: u8 = 4;
    /// Through the kernel: the runtime was changing the range's mapping.
    pub(crate) const CHANGING: u8 = 5;
    /// Through the kernel: the copy in place faulted (expected never).
    pub(crate) const FAULTED: u8 = 6;
    /// In place: the source lies whole in a heap of the title's committed
    /// at its reservation, for the run ([`super::read`]).
    pub(crate) const HEAPS: u8 = 7;
    /// No read of title memory (nothing to copy, or a diagnostics copy
    /// mode).
    pub(crate) const NONE: u8 = 8;
    #[cfg(feature = "diagnostics")]
    pub(crate) const N: usize = 9;
}

/// Outside a step.
const NOT_STEP: u8 = u8::MAX;

thread_local! {
    /// In a copy or fill step: [`how::NONE`] until its first read says how
    /// it went; [`NOT_STEP`] outside one.
    static STEP: std::cell::Cell<u8> = const { std::cell::Cell::new(NOT_STEP) };
}

/// While it lives, reads of title memory on this thread are a copy or
/// fill step's ([`step`]).
pub(crate) struct Step(());

impl Step {
    /// How the step's first read went ([`how`]).
    #[cfg(feature = "diagnostics")]
    pub(crate) fn how(&self) -> u8 {
        STEP.with(|s| s.get())
    }
}

impl Drop for Step {
    fn drop(&mut self) {
        STEP.with(|s| s.set(NOT_STEP));
    }
}

/// Reads of title memory on this thread are a copy or fill step's until
/// what it returns is dropped.
pub(crate) fn step() -> Step {
    STEP.with(|s| s.set(how::NONE));
    Step(())
}

/// Notes how a read went, if it is a step's first.
pub(crate) fn step_read(how: u8) {
    STEP.with(|s| {
        if s.get() == how::NONE {
            s.set(how);
        }
    });
}

/// Diagnostics: copy and fill steps since the last line, by producer
/// (`crate::host::StepFrom`) and [`how`] their first read went, as
/// (steps, bytes).
#[cfg(feature = "diagnostics")]
static STEPS: [[[std::sync::atomic::AtomicU64; 2]; how::N]; crate::host::StepFrom::N] =
    [const { [const { [const { std::sync::atomic::AtomicU64::new(0) }; 2] }; how::N] };
        crate::host::StepFrom::N];

/// Diagnostics: counts a step of `from` of `len` bytes that went `how`.
#[cfg(feature = "diagnostics")]
pub(crate) fn count_step(from: crate::host::StepFrom, how: u8, len: usize) {
    use std::sync::atomic::Ordering::Relaxed;
    let row = &STEPS[from as usize][usize::from(how).min(how::N - 1)];
    row[0].fetch_add(1, Relaxed);
    row[1].fetch_add(len as u64, Relaxed);
}

/// Diagnostics: the steps' lines, one per producer that made steps, per
/// frame.
#[cfg(feature = "diagnostics")]
pub(crate) fn steps_line(frames: f64) {
    use std::sync::atomic::Ordering::Relaxed;
    for from in crate::host::StepFrom::ALL {
        let r: Vec<[f64; 2]> = STEPS[from as usize]
            .iter()
            .map(|r| {
                [
                    r[0].swap(0, Relaxed) as f64 / frames,
                    r[1].swap(0, Relaxed) as f64 / 1e6 / frames,
                ]
            })
            .collect();
        let (steps, mb) = r.iter().fold((0.0, 0.0), |(n, b), r| (n + r[0], b + r[1]));
        if steps == 0.0 {
            continue;
        }
        let kernel: f64 = [how::TITLE_DST, how::NOT_SHOWN, how::CHANGING, how::FAULTED]
            .iter()
            .map(|&h| r[usize::from(h)][0])
            .sum();
        let f = |h: u8| {
            let r = r[usize::from(h)];
            format!("{:.0} ({:.2} MB)", r[0], r[1])
        };
        tracing::debug!(
            "  copy and fill steps per frame, {}: {steps:.0} steps, {mb:.2} MB; in place by the runtime's views {}, \
             by the guards' rule {}, in a heap committed at its reservation {}; on the card {}; through the kernel {kernel:.0}: the destination title memory {}, \
             views not showing every byte {}, the runtime changing the mapping {}, the copy in place faulted {}; \
             no read {}",
            from.name(),
            f(how::VIEWS),
            f(how::GUARDS),
            f(how::HEAPS),
            f(how::CARD),
            f(how::TITLE_DST),
            f(how::NOT_SHOWN),
            f(how::CHANGING),
            f(how::FAULTED),
            f(how::NONE),
        );
    }
}

/// Copies `len` bytes of title memory at `src` to `dst` with nothing asked
/// first: for a source the caller knows
/// committed (the fed heap's memory, `crate::heapfeed`, shown whole by the
/// runtime's views when its card buffer was made, and reserved for the
/// run), or for one that may be gone, where a failed read is the answer
/// (a piece's system copy in the streaming allocator's arena, read by the
/// rectangle expansion at submission: `crate::draw`). False if a page
/// faulted (the vectored handler's backstop; part of `dst` may be
/// written): the caller then reads through the kernel or gives up. `dst`
/// is mapped writable memory of ours of `len` bytes.
pub(crate) fn copy_known(src: *const u8, dst: *mut u8, len: usize) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        install();
        // SAFETY: `dst` is the caller's mapped writable memory of `len`
        // bytes; a fault reading the source goes to the failure return.
        unsafe { tempo_read_in_place(dst, src, len) == 0 }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (src, dst, len);
        false
    }
}

/// Copies `len` bytes of title memory at `src` to `dst` in place; false if
/// it did not (the source is not known readable, the runtime is changing
/// the range's mapping, or reads in place are off): the caller then reads
/// through the kernel. `dst` is mapped writable memory of ours of `len`
/// bytes.
///
/// A source that views the runtime mapped show whole is read in place,
/// whoever reads it. The guards' rule
/// ([`crate::watch::read_only_why`]) knows readable only what they made
/// read-only themselves; memory nothing guards would go to the kernel. A
/// view the runtime mapped and told of (`crate::titleviews::title_memory_view`) is
/// committed (`xmem` commits a reserved section's pages before it tells;
/// under Wine the section is committed whole) and read-write, or read-only
/// by the guards' hand; it stays so until the runtime changes the mapping,
/// which it does only under [`crate::watch::title_memory_remapping`] and
/// after taking the view out of the table
/// ([`crate::watch::title_memory_remapped`]). The read holds
/// [`crate::watch::title_memory_reading_now`] across the question and the
/// copy, so a view found there stays mapped until the bytes are read.
///
/// What it assumes, as the guards do: the title changes view memory's
/// mapping and protection only through the runtime. If not, the copy
/// faults, the vectored handler sends it to the failure return, and the
/// kernel reads the range (counted as "the copy faulted").
pub(crate) fn read(src: *const u8, dst: *mut u8, len: usize) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        install();
        // A heap the title committed at its reservation: no view of the
        // runtime's, so nothing there is remapped or guarded and neither is
        // asked.
        if crate::regions::in_committed_heap(src as usize, len) {
            // SAFETY: `dst` is the caller's mapped writable memory of `len`
            // bytes; the source is committed readable memory of the
            // title's for the run (a fault goes to the failure return).
            let done = crate::vmcalls::timed(
                || unsafe { read_in_place(dst, src, len) } == 0,
                |_| crate::vmcalls::Vm::ReadInPlace,
            );
            step_read(if done { how::HEAPS } else { how::FAULTED });
            return done;
        }
        // While the runtime cannot change what the range shows; if it is
        // changing it now, the kernel reads it (and waits for it there).
        let Some(_held) = crate::watch::title_memory_reading_now(src as usize, len) else {
            not_in_place(2, len);
            step_read(how::CHANGING);
            return false;
        };
        // A source that views the runtime mapped show whole, asked while
        // the mapping holds still: a step's or any other reader's.
        let shown = crate::titleviews::shown(src as usize, len);
        let taken = if shown {
            how::VIEWS
        } else {
            // Known readable, asked while the mapping holds still.
            let why = crate::watch::read_only_why(src as usize, len);
            if why != 0 {
                not_in_place(2 + usize::from(why), len);
                step_read(how::NOT_SHOWN);
                return false;
            }
            how::GUARDS
        };
        // SAFETY: `dst` is the caller's mapped writable memory of `len`
        // bytes; the source's pages are committed and read-only by our
        // hand, or shown by views the runtime mapped committed, and stay
        // committed while `_held` is held.
        let done = crate::vmcalls::timed(
            || unsafe { read_in_place(dst, src, len) } == 0,
            |_| crate::vmcalls::Vm::ReadInPlace,
        );
        step_read(if done { taken } else { how::FAULTED });
        done
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (src, dst, len);
        false
    }
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;

    #[test]
    fn the_avx2_routine_copies_every_length_from_64_exactly() {
        if !std::arch::is_x86_feature_detected!("avx2") {
            return;
        }
        install();
        let src: Vec<u8> = (0..2048).map(|i| (i ^ (i >> 7)) as u8).collect();
        let mut dst = [0xcc; 2048];
        for len in 64..=1536 {
            let from = len % 31;
            let to = 1 + len % 37;
            dst.fill(0xcc);
            // SAFETY: the handler is installed, the processor has AVX2, the
            // length is 64 or more and both buffers hold the whole range.
            let result = unsafe {
                tempo_read_in_place_avx2(dst[to..].as_mut_ptr(), src[from..].as_ptr(), len)
            };
            assert_eq!(result, 0);
            assert_eq!(&dst[to..to + len], &src[from..from + len]);
            assert!(dst[..to].iter().chain(&dst[to + len..]).all(|&b| b == 0xcc));
        }
    }

    #[test]
    fn every_length_to_512_and_around_a_page_is_copied_exactly_and_no_further() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, PAGE_READWRITE, VirtualAlloc,
            VirtualFree, VirtualProtect,
        };
        const PAGE: usize = 4096;
        let src: Vec<u8> = (0..2 * PAGE).map(|i| (i ^ (i >> 8)) as u8).collect();
        let mut dst = [0xcc; PAGE + 66];
        let mut expected = dst;
        install();
        for len in (0..=512).chain([PAGE - 1, PAGE, PAGE + 1]) {
            for from in 0..32 {
                for to in 0..32 {
                    let span = len + 65;
                    expected[..span].fill(0xcc);
                    expected[to..to + len].copy_from_slice(&src[from..from + len]);
                    dst[..span].fill(0xcc);
                    assert!(copy_known(
                        src[from..].as_ptr(),
                        dst[to..].as_mut_ptr(),
                        len
                    ));
                    assert_eq!(&dst[..span], &expected[..span], "{len} {from} {to}");
                    if len >= AVX2_FROM {
                        // The SSE2 routine's long loop too, where the
                        // processor's AVX2 keeps `copy_known` from it.
                        dst[..span].fill(0xcc);
                        // SAFETY: the same buffers and handler as above.
                        let result = unsafe {
                            tempo_read_in_place(dst[to..].as_mut_ptr(), src[from..].as_ptr(), len)
                        };
                        assert_eq!(result, 0);
                        assert_eq!(&dst[..span], &expected[..span], "SSE2 {len} {from} {to}");
                    }
                }
            }
        }
        // Two readable pages and a third with no access.
        // SAFETY: a new allocation of ours.
        let base = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                3 * PAGE,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            )
        }
        .cast::<u8>();
        assert!(!base.is_null());
        let mut old = 0;
        // SAFETY: the first two pages are written, the third only protected.
        unsafe {
            std::ptr::copy_nonoverlapping(src.as_ptr(), base, src.len());
            assert_ne!(
                VirtualProtect(base.add(src.len()).cast(), PAGE, PAGE_NOACCESS, &mut old),
                0
            );
        }
        for len in 1..=PAGE + 1 {
            let offset = src.len() - len;
            let start = base.wrapping_add(offset);
            // A copy whose last byte is in the third page faults; the one
            // that ends at the page's edge is whole.
            // SAFETY: the handler is installed and `dst` holds `len` bytes.
            assert_eq!(
                unsafe { read_in_place(dst.as_mut_ptr(), start.wrapping_add(1), len) },
                1
            );
            assert!(copy_known(start, dst.as_mut_ptr(), len));
            assert_eq!(&dst[..len], &src[offset..]);
        }
        // SAFETY: the allocation above, after its last use.
        assert_ne!(unsafe { VirtualFree(base.cast(), 0, MEM_RELEASE) }, 0);
    }

    #[test]
    fn a_source_that_faults_is_a_failed_copy_and_the_next_copy_is_whole() {
        let mut dst = [0xcc; 256];
        for len in [1, 8, 64, 128, 255, 256] {
            // The null page: both routines' failure returns, the
            // destination untouched.
            assert!(!copy_known(std::ptr::null(), dst.as_mut_ptr(), len));
            assert_eq!(dst, [0xcc; 256]);
        }
        assert!(copy_known([42; 256].as_ptr(), dst.as_mut_ptr(), dst.len()));
        assert_eq!(dst, [42; 256]);
    }
}
