# DirectStorage (XCRDAPI)

The title imports one function from `XCRDAPI`, `DStorageGetFactory`, and reaches the rest of the
console's DirectStorage through the objects it gives. Reference pages below are under
`https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/dstorage/` (shortened to
`…/dstorage/`), the overview at
https://learn.microsoft.com/en-us/gaming/gdk/docs/features/console/storage/directstorage/directstorage-overview.

## DStorageGetFactory(riid, void** out) gives the one static factory; the title asks for {62959D11-D45F-4884-A0A3-F7862EA243AE}

`HRESULT DStorageGetFactory(REFIID riid, void **ppv)` returns the static factory object
(`IDStorageFactoryX2`), which creates queues and status arrays and opens files. The title calls it
once, with the IID above, then calls the factory's slot 8 with 0x2000000 and stops at an `int3` if
the HRESULT is negative.

Source: public — `…/dstorage/functions/dstoragegetfactory`; observed — `tempo run` on the title, the
IID logged by hle, and the call site (title +0x1d8e4d0: the factory is kept in a global, its table
entry at +0x40 is called with edx = 0x2000000).
Used by: `tempo_hle::dstorage::DStorageGetFactory`.

## The title calls the factory's SetStagingBufferSize, OpenFile, CreateStatusArray and CreateQueue1

Each call site loads the factory from its global and calls a table entry: +0x40 (slot 8) with a
size, +0x20 (slot 4) with a wide path built on the stack and an IID, +0x28 (slot 5) with 1, a name
and an IID, +0x50 (slot 10) with a 32-byte description on the stack (source type 0 or 1 at +0, a
16-bit capacity at +8, a priority byte at +0xA, a name at +0x10 and 1 at +0x18), and +0x10 (slot 2,
Release). Before `OpenFile` the title checks the file with `GetFileAttributesW`; the first file it
opens is one of its archives on `G:`, asking for `{43704F9F-27C6-4A9F-8815-D16527894DF4}`.

Source: observed — the title's references to the factory's global (+0x1d8e4f5, +0x28c8c06,
+0x28c94f4, +0x28c95b0, +0x28c9d44, +0x28cb1f3), disassembled; `tempo run` with hle logging each
method's arguments.
Used by: `tempo_hle::dstorage` (the factory's table).

## The factory's methods

- `SetStagingBufferSize(UINT32 size)`: the staging buffer holds data read from storage before it is
  decrypted or decompressed; valid sizes are 0, 16, 20, 24, 28 and 32 MiB (32 MiB is the default).
- `OpenFile(const WCHAR* path, REFIID, void**)`: opens a file for DirectStorage. The file is open
  with GENERIC_READ and FILE_SHARE_READ; it closes when its object's last reference is released, or
  on `IDStorageFileX::Close`, either way blocking until its outstanding reads are done; a closed file
  can no longer be used in requests.
- `CreateStatusArray(UINT32 capacity, PCSTR name, REFIID, void**)`: an array of `capacity` status
  entries; the name is for debugging.
- `CreateQueue1(const DSTORAGE_QUEUE_DESC1*, REFIID, void**)`: a queue, whose description can turn
  automatic submission off.

Source: public — `…/dstorage/interfaces/idstoragefactoryx/methods/idstoragefactoryx_setstagingbuffersize`,
`…/idstoragefactoryx_openfile`, `…/idstoragefactoryx_createstatusarray`,
`…/dstorage/interfaces/idstoragefactoryx2/methods/idstoragefactoryx_createqueue1`,
`…/dstorage/interfaces/idstoragefilex/methods/idstoragefilex_close`; the overview's "Staging
buffer" and "IDStorageFileX" sections.
Used by: `tempo_hle::dstorage`.

## DSTORAGE_QUEUE_DESC1 and DSTORAGE_QUEUE_OPTIONS

`{ DSTORAGE_REQUEST_SOURCE_TYPE SourceType (UINT64: 0 file, 1 memory); UINT16 Capacity;
DSTORAGE_PRIORITY Priority (INT8); const CHAR* Name; DSTORAGE_QUEUE_OPTIONS Options (UINT64) }`.
In the x64 C layout: SourceType at 0, Capacity at 8, Priority at 10, Name at 16, Options at 24, 32
bytes. Options bit 0 is `AutoSubmitDisabled`; the other 63 bits are reserved, zero. A file-sourced
queue takes only file-sourced requests, a memory-sourced queue only memory-sourced ones.

Source: public — `…/dstorage/structs/dstorage_queue_desc1`, `…/dstorage/structs/dstorage_queue_options`,
`…/dstorage/enums/dstorage_request_source_type`, the overview ("Memory-to-memory decompression").
Used by: `tempo_hle::dstorage::CreateQueue1`.

## A queue holds entries until Submit, or until half its capacity is enqueued; entries complete in order

Requests, status writes, fence signals and set-events wait in the queue until the title calls
`Submit`, or until an `Enqueue*` call fills half the queue's capacity since the last submission,
which submits then (automatic submission), unless the queue's options turned it off. With it off,
enqueueing into a full queue blocks the calling thread until another thread calls `Submit`. All
entries complete in the order they were enqueued: when a status, fence or event entry is signaled,
every request before it in the queue is done.

Source: public — `…/dstorage/interfaces/idstoragequeuex/idstoragequeuex`,
`…/idstoragequeuex_enqueuerequest`, `…/idstoragequeuex_submit`, `…/dstorage/structs/dstorage_queue_options`,
the overview ("IDStorageQueueX", "Notification").
Used by: `tempo_hle::dstorage` (`enqueue`, `submit`, `run`).

## DSTORAGE_REQUEST and DSTORAGE_REQUEST_OPTIONS

`DSTORAGE_REQUEST`: `{ DSTORAGE_REQUEST_OPTIONS Options (UINT64); union { void* Destination;
{ PULONG_PTR DestinationPageArray; UINT16 DestinationPageOffset; } }; UINT32 DestinationSize;
union { { IDStorageFileX* File; UINT64 FileOffset; }; void* Source; { PULONG_PTR SourcePageArray;
UINT16 SourcePageOffset; } }; UINT32 SourceSize; UINT32 IntermediateSize; UINT64 CancellationTag;
const CHAR* Name; }`. In the x64 C layout each union is 16 bytes: Destination at 8, DestinationSize at
24, File/Source at 32, FileOffset at 40, SourceSize at 48, IntermediateSize at 52, CancellationTag at
56, Name at 64, 72 bytes. DestinationSize is the size of the request's final result: without
decompression it equals SourceSize, with it it is larger. The structure may be reused once
`EnqueueRequest` returns.

Options, from bit 0: `ZlibDecompress` 1 bit (RFC 1950), `BcpackMode` 4, `SwizzleMode` 16,
`DestinationIsPhysicalPages` 1, `SourceType` 1, `SourceIsPhysicalPages` 1, reserved 40. With
several, decompression applies DEFLATE, then BCPack, then swizzle.

Source: public — `…/dstorage/structs/dstorage_request`, `…/dstorage/structs/dstorage_request_options`,
the overview ("Decompression").
Used by: `tempo_hle::dstorage::{Request, Options, read, inflate}`.

## A status entry is E_PENDING until the requests before it complete

`EnqueueStatus(IDStorageStatusArrayX*, UINT32 index)`: the entry's state is undefined until this is
called; it is signaled when every request enqueued before it is complete. `GetHResult(index)` is
E_PENDING while any is not, then the first failure since the previous status entry or fence, or
S_OK; `IsComplete(index)` (a C++ `bool`) is `GetHResult(index) != E_PENDING`.
`EnqueueSetEvent(HANDLE)` (`IDStorageQueueX1`) signals the event the same way.

Source: public — `…/dstorage/interfaces/idstoragequeuex/methods/idstoragequeuex_enqueuestatus`,
`…/dstorage/interfaces/idstoragestatusarrayx/methods/idstoragestatusarrayx_gethresult`,
`…/idstoragestatusarrayx_iscomplete`,
`…/dstorage/interfaces/idstoragequeuex1/methods/idstoragequeuex_enqueuesetevent`.
Used by: `tempo_hle::dstorage` (`EnqueueStatus`, `GetHResult`, `IsComplete`, `EnqueueSetEvent`).

## A request into physical pages names them in a page array: page numbers, with an offset into the first

With `DestinationIsPhysicalPages`, the destination is `DestinationPageArray`, an array with one
entry per 64 KiB page the result spans, each "a 64-KB page number", and `DestinationPageOffset` is
where the result starts in the first page. The pages are ones allocated through
`XMemAllocatePhysicalPages`. The title's first such request (queue "fiDeviceDirectStorage", zlib,
0x1000 bytes at offset 0) gives entries such as 0x80070 and 0x80080: the numbers hle's
`XMemAllocatePhysicalPages` gave, which count 4 KiB frames (docs/notes/hle-memory.md), not 64 KiB
pages. A page need not be mapped anywhere when the request runs; where it is mapped, at one
address or several, the result is there.

The title fills a page array after it enqueues the request. Past A, requests of 0x10000 bytes into
one page each name arrays 16 bytes apart whose entry is 0 when `EnqueueRequest` returns; read when
the queue runs the request, the same entries are pages the title allocated, and every such request
lands. So hle reads the array when the request runs, not when it is enqueued.

Source: public — `…/dstorage/structs/dstorage_request` (DestinationPageArray: "Each entry is a
64-KB page number"; DestinationPageOffset), `…/dstorage/structs/dstorage_request_options`
(DestinationIsPhysicalPages: "an array of physical pages allocated through
XMemAllocatePhysicalPages"); observed — `tempo run` on the title, past A, the request and its page
array logged when enqueued and when run (local logs).
Used by: `tempo_hle::dstorage::{destination_pages, read}`, which read the entries when the request
runs and write the result through `tempo_mem::physical::write`: a view of each page's
section, after which the watched blocks where it is mapped are dirty (docs/notes/gpu-memory.md).

## A request's result is read into a buffer of ours, then copied to its destination

A block of the title's memory that the GPU has a copy of is read-only until the CPU writes it, and
the write's fault gives the block its protection back (docs/notes/gpu-memory.md). A file read by
the host into such a block does not fault: the kernel's write fails, and the read returns
`ERROR_NOACCESS` (998, "Invalid access to memory location"). Past the start of 3D rendering a
request into the title's memory (not physical pages, not zlib) failed so.

So every request is read, and inflated when it asks for zlib, into a buffer of ours of its
destination size, which is then copied to its destination: into memory by the CPU, whose writes to
a watched block fault and go through as the title's do, or into physical pages through
`tempo_mem::physical::write` (above).

Source: public: https://learn.microsoft.com/en-us/windows/win32/debug/system-error-codes--500-999-
(`ERROR_NOACCESS`, 998); observed: the panic naming the read and error 998 in a `tempo run`
(2026-12-08).
Used by: `tempo_hle::dstorage::read`.
