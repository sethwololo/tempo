# Memory

How hle gives the title the memory it asks for. The title's memory is host memory at the same
addresses (architecture decision 2).

## A placeholder reserves addresses that views of a section can later replace, piece by piece

`VirtualAlloc2` with `MEM_RESERVE | MEM_RESERVE_PLACEHOLDER` and `PAGE_NOACCESS` reserves a
placeholder. `VirtualFree` with `MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER` (2) on part of one splits
it in two; with `MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS` (1) over adjacent placeholders, it joins
them. `MapViewOfFile3` with `MEM_REPLACE_PLACEHOLDER` maps a view of a section exactly over one
placeholder, and `UnmapViewOfFile2` with `MEM_PRESERVE_PLACEHOLDER` turns the view back into one.
Two views of the same part of a section are the same memory. `VirtualAlloc2` also takes
`MEM_ADDRESS_REQUIREMENTS` (alignment, highest ending address) when it chooses the address.

Source: public — https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-virtualalloc2,
https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-virtualfree,
https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-mapviewoffile3,
https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-unmapviewoffile2,
https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-mem_address_requirements
Used by: `tempo_mem::physical`, and `tempo_hle::xmem` for the placeholders the title asks for.

## Page protections carry the GPU's access and the cache mode in bits the host does not take

`winnt.h` defines `PAGE_NOCACHE` 0x200, `PAGE_WRITECOMBINE` 0x400 and `PAGE_GRAPHICS_NOACCESS`
0x800 through `PAGE_GRAPHICS_NOCACHE` 0x40000 (`READONLY` 0x1000, `READWRITE` 0x2000, `EXECUTE`
0x4000, `EXECUTE_READ` 0x8000, `EXECUTE_READWRITE` 0x10000, `COHERENT` 0x20000).

Source: public — `um/winnt.h` in the Windows SDK 10.0.26100.0.
Used by: `tempo_hle::xmem` (drops them: host memory is CPU memory, cached).

## At boot the title reserves 24 GiB twice and commits about 4.5 GiB, before opening a file

In order, `XMemVirtualAlloc` is called with (size, allocation type, flags, protection):
0x600000000, 0x20402000, 0x21, 0x4; 0x600000000, 0x20402000, 0x3, 0x801; 0x49400000, 0x20003000,
0x183, 0x22004; 0x89800000, 0x20003000, 0x283, 0x2404; 0x23400000 and 0x25400000, 0x20003000, 0x183,
0x22004; 0x1400000, 0x20403000, 0x181, 0x4. All of them have a null base address.

Source: observed — `tempo run` on the title, hle's log of each call.
Used by: sizing the host memory the title needs (about 4.5 GiB committed at boot).

## The title reserves a placeholder below 4 GiB, then replaces part of it with a reservation for physical pages

After its device and descriptor sizes, the title calls `XMemVirtualAlloc` with a null base, size
0xb900000, allocation type 0x42000 (`MEM_RESERVE | MEM_RESERVE_PLACEHOLDER`), flags 0x7 (the
low-4 GiB kind) and protection 0x1 (`PAGE_NOACCESS`): a placeholder, which our run put at
0x122c0000. Its next `XMemVirtualAlloc` has base 0x122c0000, size 0xa00000, type 0x20406000
(`MEM_REPLACE_PLACEHOLDER` 0x4000 | `MEM_RESERVE` 0x2000 with the 64 KiB page bits 0x20400000),
flags 0x27 (the mappable flag 0x20 with the low-4 GiB kind) and protection 0x1004
(`PAGE_READWRITE` with the GPU's read-only bit 0x1000). The base is the placeholder's but the size
is smaller, and `MEM_REPLACE_PLACEHOLDER` needs both to match a placeholder exactly: between the two
calls the placeholder was split, which only `VirtualFree` with `MEM_PRESERVE_PLACEHOLDER` does
(the first section of this note); hle passes such a `VirtualFree` to the host.

`MEM_REPLACE_PLACEHOLDER` "replaces a placeholder with a normal private allocation. When you
replace a placeholder, BaseAddress and Size must exactly match those of the placeholder".

Source: observed: `tempo run` on the title, hle's log of the first call and the arguments of the
second in its panic; public:
https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-virtualalloc2,
`um/winnt.h` in the Windows SDK 10.0.26100.0 (`MEM_REPLACE_PLACEHOLDER` 0x4000).
Used by: `tempo_hle::xmem::XMemVirtualAlloc`, which takes a placeholder the title replaces with a
mappable reservation as that reservation's one placeholder, after checking with `VirtualQuery`
that the host holds exactly that range reserved.

## The title's allocation hook passes the requests it does not answer to xmem's default allocator

The title's allocator (+0x4deb420, docs/notes/d3d12-descriptors.md) ends its chain of handlers
with the import `xmem!XMemAllocDefault`, called with the same size and attributes: the run trapped
there (`called from <exe>+0x4deb4ef`) when the device asked memory for a
descriptor heap the title had registered no address for. In our run, the device's heaps of 128
samplers (twice), 4096 render target views and 2048 depth stencil views came through it, with the
attributes of docs/notes/d3d12-descriptors.md.

Source: observed: the title disassembled at +0x4deb4db..+0x4deb4fc, the trap and the run's log.
Used by: `tempo_hle::xmem::{XMemAllocDefault, XMemFreeDefault}`, which serve small CPU
allocations from the process heap and the rest with memory of their own, aligned as asked and below
4 GiB if asked.

## XMemAlloc and XMemFree are the title's allocation hooks

`xmem!XMemAlloc(size, attributes)` calls the allocator the title exports as
`__XMemAllocationHooks__` (docs/notes/d3d12-descriptors.md) and returns what it gives, null
included; `xmem!XMemFree(address, attributes)` calls the second pointer of the export. The title
calls `XMemAlloc` at +0x1d6be2e for 0x60000 bytes with attributes 0xf0814000 (0 when the byte at
+0x9aea508 is set), keeps the result at `[rsi+0x490]` and handles null at +0x1d6c054.

The console's documentation states it: a title provides its hooks (an allocation routine
`(SIZE_T size, ULONGLONG attributes) -> PVOID` and a free routine `(PVOID, ULONGLONG attributes)`, both
or neither) with the `XMEM_SET_ALLOCATION_HOOKS` macro; "the title provided hooks are exported from
the game executable and are bound at load time of xmem.dll"; without them `XMemAllocDefault` and
`XMemFreeDefault` serve, and hooks may call those themselves.

Source: observed: the call site disassembled at +0x1d6be05..+0x1d6be38 and the trap in the run's log
(`xmem!XMemAlloc, called from <exe>+0x1d6be2e`). Public:
https://docs.xbox.com/reference/system/xmem/macros/xmem_set_allocation_hooks,
https://docs.xbox.com/reference/system/xmem/functions/xmemsetallocationhooks,
https://docs.xbox.com/reference/system/xmem/functions/xmemalloc_routine,
https://docs.xbox.com/reference/system/xmem/functions/xmemfree_routine (read 2026-12-07).
Used by: `tempo_hle::xmem::{XMemAlloc, XMemFree}`, through `tempo_mem::{alloc, title_free}`.

## Physical pages are 64 KiB, mapped into mappable reservations, replacing what was there

`XMemAllocatePhysicalPages` gives page numbers, each standing for 64 KiB of memory. They can be
mapped, one by one or in groups, into reservations made with `XMemVirtualAlloc` with `MEM_RESERVE`,
64 KiB pages (`MEM_64K_PAGES`) or 2 MiB pages (`MEM_2MB_PAGES`) and the `XMEM_MAPPABLE` flag. A 2 MiB
reservation takes pages allocated with `XMEM_2MB_CLUSTERS`, which come in 2 MiB-aligned runs of 32
consecutive pages, and its page array names only the first page of each run.

`XMemMapPhysicalPages(address, count, pages)` unmaps whatever was mapped in the range first; a null
array only unmaps, keeping the reservation. A page may be mapped any number of times, at different
addresses and protections, and every mapping is the same memory (the page's example writes through
one mapping and reads the same bytes through the other). `XMemMapPhysicalPagesScatter(addresses,
count, pages)` maps one page at each address of a parallel array; a null entry, or a null array,
unmaps.

`MEM_64K_PAGES` is `MEM_LARGE_PAGES | MEM_PHYSICAL` (0x20400000) in `winnt.h`. The title never asks for
`XMEM_2MB_CLUSTERS` (its three `XMemAllocatePhysicalPages` calls in our runs have flags 0x280 and
0x380), so only our tests use that flag; its value, 0x20000000: pending.

Source: public: https://docs.xbox.com/reference/system/xmem/functions/xmemmapphysicalpages,
https://docs.xbox.com/reference/system/xmem/functions/xmemmapphysicalpagesscatter,
https://docs.xbox.com/build/console-features/memory/system-memory-working (read 2026-12-07);
`um/winnt.h` in the Windows SDK 10.0.26100.0. Observed: hle's log of `XMemAllocatePhysicalPages` in
the runs of `local/`.
Used by: `tempo_hle::xmem::{XMemAllocatePhysicalPages, XMemMapPhysicalPages,
XMemMapPhysicalPagesScatter}`, `tempo_mem::physical::{allocate, map}`.

## Physical page numbers count 4 KiB frames: the title keeps them in 21 bits shifted right by 4

Before mapping pages one at a time with `xmem!XMemMapPhysicalPagesScatter` (the call at
+0xf2cc3e), the title rebuilds each page's number from a table of its own (+0xf2cbc1..+0xf2cbef):
entry i is the i % 3-th 21-bit field of the 8-byte word i / 3, and the number is that field
shifted left by 4 (`shl r9d, 4; and r9d, 0x1fffff0`). It therefore stores a page number as the
number shifted right by 4, and only numbers that are multiples of 16 below 1 << 25 survive.

With numbers that count 64 KiB pages (0x3820, 0x3821, ...), sixteen consecutive pages became the
same one: a probe on the scatter mapping saw page 0x3820 mapped under 16 consecutive virtual pages,
then 0x3830, and so on (420 pages, 6720 single mappings). Shader programs the title had read into
those pages were overwritten by their neighbours; the bytes the title then parsed as a program were
another record of the title's archive of shader programs, and the effect's programs stayed null until a draw faulted on one.

The numbers count 4 KiB frames, as the 16 shows: a 64 KiB page's number is a multiple of 16 and the
next page's is 16 more, which keeps 128 GiB of pages (1 << 25 frames) addressable.

Source: observed: the title disassembled at +0xf2cbc1..+0xf2cc3e, and the probe on
`XMemMapPhysicalPagesScatter` in a `tempo run` of the title.
Used by: `tempo_mem::physical::allocate`, which numbers pages in 4 KiB frames and panics past
1 << 25, and `Memory::map`, which finds a page's section and offset from such numbers.

## The title's second 24 GiB reservation is of 64 KiB physical pages that only the GPU's page copies fill

Of the two 24 GiB reservations at boot (above), the first has the mappable flag 0x20 (flags 0x21,
protection `PAGE_READWRITE`); the second has flags 0x3 and protection 0x801 (`PAGE_NOACCESS` with
`PAGE_GRAPHICS_NOACCESS` 0x800), allocation type 0x20402000 (`MEM_RESERVE` with the 64 KiB page bits
0x20400000), and no mappable flag. The title never maps pages there with `XMemMapPhysicalPages`;
the destinations of its first `ID3D12CommandQueue::MapPageRanges` lie in it (the run
panicked on 0x1b311b80000, 0x440000000 bytes into the reservation at 0x1aed1b80000), with pages of
the other reservation as the source (docs/notes/d3d12-queues.md).

Source: observed: hle's log of each `XMemVirtualAlloc` and the panic of a `tempo run` of the title
that reserved the second one without placeholders.
Used by: `tempo_hle::xmem::XMemVirtualAlloc`, which reserves every `MEM_RESERVE` of physical pages
as placeholders, mappable or not, and `tempo_mem::physical::copy_page`, which maps the source's page
there with the source's protection.
