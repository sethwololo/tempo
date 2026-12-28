# The console's command queues

## The title's first queue is a direct queue: CreateCommandQueue with type 0, priority 0, flags 0, node mask 1

After the heap property queries (d3d12-device.md) the title copies 16 bytes from its `.rdata`
(+0x615b0b0: `00000000 00000000 00000000 01000000`) to the stack and calls the device's table entry
at +0x40 with `rcx` = the device, `rdx` = those 16 bytes, `r8` = an IID in `.rdata` (+0x61e0648,
{0EC870A6-5D7E-4C22-8CFC-5BAAE07616ED}, `IID_ID3D12CommandQueue` in the Windows SDK's `d3d12.h`),
`r9` = a global (+0x8759ff8) that receives the queue. A negative HRESULT makes it release the device
and return.

`CreateCommandQueue(const D3D12_COMMAND_QUEUE_DESC*, REFIID, void**)`; the description is
`{ D3D12_COMMAND_LIST_TYPE Type; INT Priority; D3D12_COMMAND_QUEUE_FLAGS Flags; UINT NodeMask; }`,
16 bytes. Type 0 is `D3D12_COMMAND_LIST_TYPE_DIRECT`, priority 0 `NORMAL`, flags 0 `NONE`. For a
single GPU the node mask may be 0, or the bit of node 0.

Source: observed: the title disassembled at +0x247875e..+0x24787a7, the bytes read from the file,
the trap at the call (`ID3D12Device::CreateCommandQueue, called from <exe>+0x247878d`);
public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-createcommandqueue,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_command_queue_desc, the
Windows SDK's `um/d3d12.h` (`IID_ID3D12CommandQueue`, the enums).
Used by: `tempo_gpu::queue::CreateCommandQueue`, which creates a host queue with the same
description (architecture decision 5: one host queue per title queue).

## The title creates its fences with initial value 0 and the shared flag, asking for ID3D12Fence

A helper at +0x1d0b2b0 calls the device's table entry at +0x120 with `rcx` = the device,
`rdx` = 0, `r8` = 1, `r9` = an IID in `.rdata` (+0x61e0618, {0A753DCF-C4D8-4B91-ADF6-BE5A60D95A76},
`IID_ID3D12Fence` in the Windows SDK's `d3d12.h`) and, on the stack, a local that receives the
fence, which the helper returns. On a negative HRESULT it releases the fence through its table
entry at +0x10 if one was written, and returns null.

`CreateFence(UINT64 InitialValue, D3D12_FENCE_FLAGS Flags, REFIID, void**)`; flag 1 is
`D3D12_FENCE_FLAG_SHARED`, "the fence is shared".

Source: observed: the title disassembled at +0x1d0b2b0..+0x1d0b363, the IID read from the file,
the trap at the call (`ID3D12Device::CreateFence, called from <exe>+0x1d0b300`);
public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-createfence,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_fence_flags.
Used by: `tempo_gpu::fence::CreateFence`, which creates a host fence with the same value and flags
(architecture decision 5: mirrored fences).

## Then the title creates four compute queues through the device's entry at +0x180, and four more fences

Right after its direct queue the title calls the device's table entry at +0x180 four times
(call sites +0x2478813, +0x2478853, +0x2478893, +0x24788d3), each with a 16-byte description
copied from `.rdata` to the stack, the IID of `ID3D12CommandQueue` (+0x61e0648, as above) and a
global for the queue; each HRESULT goes to the same check as the first queue's. The descriptions
are four u32: (2, 0, 1, 0), (2, 0, 2, 0), (2, 0, 3, 0), (2, 0, 0, 1); the first two words have
the type and flags of `D3D12_COMMAND_QUEUE_DESC` (type 2 is `D3D12_COMMAND_LIST_TYPE_COMPUTE`).
After them the title creates four fences as above (initial value 0, flag 1).

Source: observed: the title disassembled at +0x24787d1..+0x24788dd, the first description read
from the file (+0x615c130: `02000000 00000000 01000000 00000000`), the four logged by
`tempo run` with the entry implemented.
Used by: `tempo_gpu::queue::CreateConsoleCommandQueue`.

## The title asks a queue's timestamp frequency and keeps its inverse as the tick period

A function at +0x2484180 calls a queue's table entry at +0x90 (slot 18, `GetTimestampFrequency`
as on the PC) with a zeroed u64 on the stack; the HRESULT goes to the error path at +0x4e9b660.
On success with a nonzero frequency it converts it to a float and stores a constant divided by it
(+0x24841eb..+0x24841f7): the length of one tick.

`gpu` answers the host queue's frequency, since the timestamps the title will read are the host's
queries; on this machine (NVIDIA) 1000000000 Hz.

Source: observed: the title disassembled at +0x2484180..+0x24841f7, the call logged by `tempo run`;
public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12commandqueue-gettimestampfrequency.
Used by: `tempo_gpu::queue::GetTimestampFrequency`.

## The title submits a list with the frame's token, and the commands run at once

A function at +0x2482660 calls the queue's table entry at +0x118 with the queue, 1, the address
of one list from an array (+0x75e7300, indexed by its second argument), the 8 bytes of the global
where the frame origin's wait left the token (+0x75e0e88, docs/notes/frame-pacing.md), and a zero
u32 on the stack. The first list it submits is the first one it recorded: two syncs, closed. The
next submission passes 3 in that last word; nothing it recorded changes with it.

Until drawing, no command makes host GPU work, so `gpu` runs a list's commands in order when it
is submitted: syncs and descriptor heaps do nothing; a value write lands in the title's
memory at once, since no work comes before it, the GPU timestamp read from the host queue's clock
(`GetClockCalibration`, in the frequency `GetTimestampFrequency` gave); a wait for a value goes
past when the value is already there, and panics otherwise. A list that is still recording, or
not one of ours, panics, as do bits of the last word other than 1 and 2, the ones seen.

Source: observed: the title disassembled at +0x2482660..+0x2482694, its run past the call under
`tempo run` with the submitted list logged; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12commandqueue-getclockcalibration.
Used by: `tempo_gpu::queue::ExecuteCommandListsForFrame`, `tempo_gpu::execute`, `tempo_gpu::list::submitted`.

## The title signals a fence from its direct queue after submitting

Code at +0x24825ff..+0x248260e calls the queue's table entry at +0x80 with the queue, a fence of
ours and a value, and hands the returned u32 to a function at +0x4e9b660: the PC's
`ID3D12CommandQueue::Signal(ID3D12Fence*, UINT64)`, which sets the fence to the value once the
queue's work submitted before it is done.

`gpu` has the host queue signal the fence's host fence with the value (architecture decision 5:
mirrored fences).

Source: observed: the title disassembled at +0x24825e1..+0x2482622, its run past the call under
`tempo run`; public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12commandqueue-signal.
Used by: `tempo_gpu::queue::Signal`, `tempo_gpu::fence::host`.

## The title reads a fence's value from memory, at an address the fence gives

A function at +0x4fb0ad0, given a fence of ours, calls the fence's table entry at +0x60 (slot 12;
the PC's `ID3D12Fence` has 11 methods and `ID3D12Fence1` adds `GetCreationFlags` as the 12th) with
only the fence, takes the returned u64 as an address and reads 8 bytes there: it compares them
with `UINT64_MAX`, and the difference between them and a value it was given, bit 55, to decide
whether that value is reached. Before our fences answered slot 12, the call went past the end of
their table (`fault: ... #1 <exe>+0x4fb0aef`, the fence in `rcx`).

So a fence's value lives in memory, where the title reads it. `gpu` keeps it in the fence, gives
its address for slot 12, and sets it when a queue signals the fence: the title's work submitted
before has run at its submission. The host fence is signalled as before.

Source: observed: the title disassembled at +0x4fb0ad0..+0x4fb0b3b, the fault report and the
fence's creation logged by `tempo run`, its run past the call; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nn-d3d12-id3d12fence1.
Used by: `tempo_gpu::fence::{GetValueAddress, set}`, `tempo_gpu::queue::Signal`.

## The title also asks a fence's completed value, and takes UINT64_MAX as a removed device

Code at +0x4dad090..+0x4dad0b2 calls a fence's table entry at +0x40 (slot 8, `GetCompletedValue`
as on the PC: "the current value of the fence", `UINT64_MAX` if the device has been removed) and,
when it returns `UINT64_MAX`, calls +0x2474870 before returning it.

`gpu` returns the value where the title reads it (above): the one signals and the title's lists
set.

Source: observed: the title disassembled at +0x4dad090..+0x4dad0b2, its run past the call under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12fence-getcompletedvalue.
Used by: `tempo_gpu::fence::GetCompletedValue`.

## The title maps the GPU's view of its paged memory with MapPageRanges, from a pool of pages

The function at +0xf2c4c0 keeps a table of 64 KiB virtual pages, each given a page of a pool (a free
list whose head is the u32 at +0x71bfcd8) or none. For each change it fills, on the stack, batches
of 24 bytes (a u64 address, a u32 count of runs at +8, a pointer to the runs at +0x10) and runs of
12 bytes (three u32: a kind, a page index in the pool, a count). A page given a pool page becomes a
run of kind 1 with the pool page's index and count 1 (+0xf2c6af..+0xf2c6c4), in a batch at that
page's index shifted left by 16 plus the u64 at +0x9e1dad0; a run of pages given none is one batch
of one run of kind 2 with the pages' count (+0xf2ca63..+0xf2ca8a). It maps the CPU's view of the
same pages with `xmem!XMemMapPhysicalPagesScatter` (+0xf2cc3e; docs/notes/hle-memory.md) at the
index shifted left by 16 plus the u64 at +0x9e1dac0, then calls the queue at +0x71bfce8 at its entry
+0xf8 (slot 31, `MapPageRanges`) with the batch count, the batches, the u64 at +0x71bfaa8,
the u32 at +0x71bfaca and 0.

The call changes the GPU's page tables, not the CPU's: each batch's pages, from its address on,
map a page of the source pool (kind 1: the page at that index of the pool, repeated over the run)
or nothing (kind 2: null pages); the fourth and fifth arguments are the pool's address and its
count of pages, the last flags.

Source: observed: the title disassembled at +0xf2c4c0..+0xf2cc86 and the trap in the run's log
(`ID3D12CommandQueue::MapPageRanges, called from <exe>+0xf2cc86`), then
a run of kind 1 in a panic; the call's meaning, its arguments and the kinds: pending.
Used by: `tempo_gpu::queue::{MapPageRanges, PageBatch, PageRange}`, which maps each page
with `tempo_mem::physical::copy_page`: a view of the same physical page, since the GPU sees the
title's memory at the CPU's addresses (architecture decision 2), and so the CPU sees it there too.

## A submission's work runs on the host queue, and the title's writes after it land once it is done

The title's lists mix work for the GPU (barriers, clears, draws) with values written to its
memory once the work before is done and waits for values (above, and
docs/notes/d3d12-command-lists.md). `gpu` runs a submitted list as runs: the commands between two
writes or waits are recorded into a host list, which the title's host queue executes; the queue
then signals a host fence, and `ID3D12Fence::SetEventOnCompletion` with a null event ("this API
will not return until the specified fence value(s) have been reached") waits for it before the
write or wait that follows is done. So a write lands after the work before it, as the title asks,
and every list has run by the time `ExecuteCommandListsForFrame` returns: correct first, and a host
object the title lets go is never in use. Running ahead is for later, measured.

Source: public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12fence-seteventoncompletion.
Used by: `tempo_gpu::execute`, `tempo_gpu::record`, `tempo_gpu::queue::ExecuteCommandListsForFrame`.

## The title's asynchronous compute on a compute queue of the host's: measured, and slower here than eight recording threads without it

The title sends work to its compute queues only with its own five recording threads: the layer turns
its asynchronous compute off to give it eight (`apps/tempo/src/subrender.rs`; the option
`async_compute_enabled` does not turn it off). With five threads a frame has about 33 submissions
instead of 9, 22 of them to compute queues.

`TEMPO_COMPUTE_QUEUE=1` runs those on a host queue of the compute type. Its lists take no state of a
draw (`OMSetRenderTargets` on one stops it from closing) and no barrier with a stage, an access or a
layout only a graphics queue has. `TEMPO_QUEUE_ORDER=title` leaves the textures both queues use to the
title's fences; without it the layer adds about 3 of the graphics queue's 8 waits a frame and 6 of the
compute queue's 9.

VIrage zones, 3840x2160, an RTX 4090 at 2,775 MHz and a Ryzen 7 9800X3D, 2026-12-24, frames a second
(each number a run):

| | a house | the same, render scale 1/1 | downtown |
|---|---|---|---|
| eight threads, no asynchronous compute (the default) | 62.2 | 44.6, 44.4 | 60.3, 59.4 |
| five threads, a second graphics queue | 52.2, 52.1, 52.3 | | |
| five threads, a compute queue, the title's order | 60.6, 59.8, 60.4 | 43.0, 42.8 | 55.5 |

So the compute queue gives 15 % over the second graphics queue, which is the comparison other forks
publish, and loses 3 to 8 % to the default. By the lists' timestamps at the house the compute queue
takes 2.7 ms of work a frame and the graphics queue loses about 2, but the graphics queue's gaps grow
from 2.4 to 3.9 to 4.3 ms: seven waits for the compute queue at about 0.2 ms each, and the more
submissions. Downtown the title is also slower to submit with five threads (the card with nothing of
ours 1.9 ms a frame, against 0.5). High priority for the compute queue changed nothing. Not tried: a
card of another vendor.

One of the sixteen runs with the compute queue ended in an access violation as the scene appeared (a jump into
the thread's own stack, below the title's code); not explained, and not seen in the runs without it.

The ray-tracing structures the title builds on its graphics queue go to that queue whatever the number
of threads: rt-structures-queue.md.

Source: observed: the runs above (`TEMPO_CARD_TIMES=1`, a diagnostics build's queue lines, D3D12's
debug layer); public:
https://microsoft.github.io/DirectX-Specs/d3d/D3D12EnhancedBarriers.html,
https://learn.microsoft.com/en-us/windows/win32/direct3d12/user-mode-heap-synchronization.
Used by: `tempo_gpu::queues::{compute_lists, title_orders}`, `tempo_gpu::barriers::compute`.

## No kind of the title's asynchronous work pays on an RTX 4090, so its contexts are not lent to eight threads

The title has twelve track slots for its contexts and each recording thread would take two, so eight
threads cannot have asynchronous compute as they are. larp-more-better 0.9 lends three contexts among
the eight and sends some kinds of work alone (`apps/larp/src/native/async_lend.rs`,
GPL-3.0-or-later: the kinds, and where they are asked for, are from there). What a lent context could
give was measured first, with the title's own five threads, whose code for it is whole.

A function at `<exe>+0x522DDA0` answers whether a kind of work, a mask of bits, is asynchronous: all
its bits are in a word that an initializer sets to 0xDE4F (`<exe>+0x1CA31F0`), and asynchronous
compute is on. 0x40 is the builds of ray-tracing structures, 0x4 the rays behind them, 0x1800 one
more pass; 0x1844 is what that fork sends unless told otherwise.

The benchmark's scenes at 3840x2160, the title's upscaler, HDR off, five threads, a compute queue, an
RTX 4090 and a Ryzen 7 9800X3D, 2026-12-28; the median frame in ms, each number a run:

| | pool | neon | drive |
|---|---|---|---|
| asynchronous compute off | 18.16, 18.18 | 19.14, 18.84 | 17.52, 17.87 |
| on, the title's kinds (0xDE4F) | 19.86, 19.53 | 21.41, 20.31 | 19.89, 19.73 |
| the same, the title's order (`TEMPO_QUEUE_ORDER=title`) | 19.68 | 21.29 | 19.88 |
| on, 0x1844 | 18.96 | 20.93 | 19.81 |
| on, 0x1800 | 18.71 | 21.31 | 19.08 |
| on, 0x44 | 18.67 | 19.70 | 19.48 |
| on, no kind | 18.41 | 19.70 | 19.78 |
| eight threads, off (the default) | 17.85, 18.02 | 19.03, 18.41 | 17.26, 17.14 |

The title's kinds cost 1.2 to 2.6 ms a frame, and the card's own time of a frame grows by 0.5 to 2.2
of them. No choice of kinds is faster than none beyond what two runs differ by, and none reaches
asynchronous compute off. What there was to gain, the structures' builds, the layer takes on its own
without the title's contexts (rt-structures-queue.md; it was on in every run above). A card that runs
two queues beside each other at less cost may answer otherwise.

Source: observed: the runs above, with the word at `<exe>+0x1CA31F0` and the switch of asynchronous
compute patched by a build made for it; the title disassembled at `<exe>+0x522DDA0`.
Used by: nothing; it is why `apps/tempo/src/subrender.rs` leaves asynchronous compute off.
