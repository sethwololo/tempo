# What the host card reaches in the process's own memory

Measured by `tempo probe-memory` (`crates/tempo-gpu/src/memprobe.rs`), 2026-12-09, on an NVIDIA
GeForce RTX 4090 (24 GB, ReBAR on), driver 32.0.16.2147, Agility SDK 620, Windows 11 26300.
Each measure is over 256 MiB, the best of 5 passes timed by the queue's timestamps.

## A heap opens over every kind of memory the runtime gives the title

`ID3D12Device3::OpenExistingHeapFromAddress` "creates a special-purpose diagnostic heap in system
memory from an address"; "it wraps the entire VirtualAlloc region".
`ID3D12Device13::OpenExistingHeapFromAddress1(address, size)` is the same call with the size given.
It opened over:

- committed memory reserved below 2^40;
- the same reserved with write watching;
- a view of a pagefile-backed section put in place of a placeholder, which is how the runtime maps
  physical pages.

The heap is a custom heap: type 4, CPU page write-back (3), pool L0 (1). Its flags are 0x421:
shared, shared across adapters, and shader atomics. A buffer placed over all of it, with
`ALLOW_CROSS_ADAPTER`, takes root views and unordered access. The card reads what the CPU wrote, and
the CPU reads what the card wrote, in place and with no copy.

Opening pins the memory. The working set grows by the heap's size at the open, 19 to 65 ms for
256 MiB.

A heap does not open over two views of different sections that lie side by side ("parameter
incorrect"), as "the entire VirtualAlloc region" says: one heap serves one view at most. Making
one over a 64 KiB view, placing a buffer and letting both go costs 274 to 305 µs a view; the open
alone costs 174 to 192 µs.

The same section mapped at two addresses, each with its own heap: the card wrote through the
second, and the CPU read the bytes at the first.

Write watching sees the CPU's writes (65,536 of 65,536 pages), not the card's: after a card pass
wrote every page, `GetWriteWatch` found none.

A reserved buffer whose tiles were mapped onto an opened heap (`UpdateTileMappings`) removed the
device at its first use ("the application made an invalid call"). One card address range over many
opened heaps is not possible this way.

## A section opened by its handle stays committed after the process ends

`ID3D12Device3::OpenExistingHeapFromFileMapping` opens a section by its handle. On this Windows
(11, 10.0.26300) the section's memory is then not given back when the process ends, whether or not
the heap was let go first: it counts as committed until Windows starts again, and belongs to no
process. CoinTosser's build says so of the same version of Windows, and that is where to look came from.

Measured 2026-12-24 on the same PC, with a pagefile-backed section of 256 MiB (`SEC_COMMIT`)
written whole by a process that then ended; the system's committed memory
(`GetPerformanceInfo`) 2.5 s after its end, less before its start:

| What the process did with the section | Still committed |
|---|---|
| nothing, or made a device only | -28 to +12 MB |
| opened it by its handle, twice | +294 and +252 MB |
| opened it by its handle and let the heap go before ending | +236 MB |
| opened a view of it by address | -17 MB |
| opened a second view of it by address, with a buffer placed over it | +5 MB |

With the second view open, the first one could still be protected, written and unmapped, and what
was written through it was seen through the second. The second view must be writable: over a view
mapped for reading only the opening is refused (`E_INVALIDARG`).

Opening one 256 MiB window took 67 ms (the pages are pinned, see above).

Source: measured (a script making the calls above in a child process).
Used by: `tempo_gpu::inplace`

## Speeds

| Memory | Card reads | Card writes, 4-byte stores | Card writes, 16-byte stores | Copy to/from the card's memory | CPU writes | CPU reads |
|---|---|---|---|---|---|---|
| The card's (DEFAULT) | 923–933 GB/s | 585 GB/s | 489–565 GB/s | 463–465 GB/s | — | — |
| GPU upload heap (the card's, mapped) | 923–936 GB/s | 585 GB/s | 488–528 GB/s | 465–466 GB/s | 22.6 GB/s | **0.01 GB/s** |
| The PC's, custom write-back | 23.7 GB/s | 26.4 GB/s | **0.1 GB/s** | 26.1–26.4 GB/s | 35.5 GB/s | 24.6 GB/s |
| The PC's, custom write-combined | 25.1 GB/s | 26.3 GB/s | **0.1–0.2 GB/s** | 26.1–26.5 GB/s | 30.9 GB/s | 0.10 GB/s |
| Opened heap (any kind above) | 20.8–22.7 GB/s | 26.3 GB/s | **0.1 GB/s** | 26.1–26.5 GB/s | 9–36 GB/s | 25–41 GB/s |

- The card reaches the PC's memory at the bus's speed, ~25 GB/s, about 40 times slower than its
  own.
- The exception is a shader's 16-byte stores into the PC's memory, which run at 0.1 GB/s whatever
  heap holds them: the runtime's own custom heaps and opened heaps alike. The same stores into the
  card's memory run at full speed, and 4-byte stores into the PC's memory reach the bus's speed. It
  holds for FXC's code (`cs_5_1`, `RWByteAddressBuffer::Store4`) and for DXIL's (`dxc -T cs_6_0`,
  `tempo probe-memory --shader`: `dx.op.bufferStore.i32` with mask 15), the store the translator
  makes of a 16-byte buffer store (`rawBufferStore.i32`, mask 15).
- A GPU upload heap is the card's memory at the card's speed. But the CPU reads it at 10 MB/s, its
  mapping lay above 2^40 (0x1e0'9d23'0000 and others), and `VirtualProtect` on it fails. So it cannot
  hold memory the title's CPU reads or that must lie below 2^40, and it cannot be guarded.

Source: measured (the probe above); the method's description is public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device3-openexistingheapfromaddress
Used by: `tempo_gpu::memprobe` (the plan to reach title memory in place, not yet code)

## The title's graphics heap in a GPU upload heap

Measured 2026-12-18 on the same card, release build, 3840x2160 with DLSS at
half the size, the day balcony's heavy view (12,700 draws a frame; `TEMPO_PAR_WAITS=1`, means over
the 5 s windows of that view).

A heap of type `GPU_UPLOAD` with `ALLOW_ONLY_BUFFERS` takes a placed buffer with unordered access
that stays mapped, and further buffers placed over the same bytes; shaders read and write it as
they do a buffer of a default heap. The title's graphics heap (174 MiB here) is fed into such a
buffer by plain copies from title memory at the title's announcements, 13,600 a frame in that view:

| A frame | Through the copy queue | Written where the card reads it |
|---|---|---|
| Bytes that go up | 30 MiB in 13,300 copies | 30.7 MiB in 13,600 writes |
| Processor time of the announcements | 15.3 ms | 6.5 ms (2.7 ms of it the copies: 11.8 GB/s) |
| Processor time recording and sending the copies | 7.9 ms | none |
| The card without work, at the 60 frames a second cap (city street) | 0.19 ms | 0.70 ms |

With the process held to six cores and twelve threads of the same processor (an affinity mask
the game inherits), where the processor limits that view, it ran at 43.8 frames a second through
the copy queue and at 46.2, 46.8 and 46.9 written where the card reads it.

Source: measured (runs `fdp1`/`fdp0` and `fdr1`/`fdr0`; on six cores `cf2` against `cf0`, `cf3`,
`cf9`); GPU upload heaps are public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_heap_type
Used by: `tempo_gpu::heapfeed` (the direct path), `tempo_gpu::host::Host::uav_buffer_in_mapped_heap`
