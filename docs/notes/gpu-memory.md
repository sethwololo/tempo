# The title's memory the GPU reads

## A root view is an address alone, so the GPU's copy of a buffer is the whole buffer

A root shader resource view is given as a GPU virtual address and nothing else
(`SetGraphicsRootShaderResourceView(RootParameterIndex, BufferLocation)`): how far the shader reads
from it is not part of the binding. The first screen's background shows the reach depends on the
data: its vertex program reads two words at the view's offsets 0 and 12, and takes from each bits
3 to 6 as a stride and bits 7 to 31 as an offset, from which it reads each vertex's position
(three words) and colour (four). In a run the words were 0x8e3 and 0xee4: positions from offset 16
with stride 12, colours from offset 28 with stride 16; the positions (-1, 1), (-1, -3) and (3, 1)
make one triangle covering the target, and every vertex's colour is (0, 0, 0, 1).

So the GPU's copy of a buffer the title's work reads is the whole buffer: a host buffer in video
memory as large as the title's, the same offset in it for the same address. The first screen's
root view is inside a buffer of 0xae00000 bytes placed at the start of the title's low
reservation for physical pages.

Source: public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-setgraphicsrootshaderresourceview;
observed: the translation of the background's vertex program (HLSL of the local census), and the
words logged at the root view's address in a `tempo run` of the title.
Used by: `tempo_gpu::mirror::{of, make}`.

## The CPU's writes since a copy are caught by making the copied pages read-only

The host tracks writes to memory only where it was allocated with `VirtualAlloc` and
`MEM_WRITE_WATCH` (`GetWriteWatch`: "This address must be in a memory region that is allocated by
the VirtualAlloc function using MEM_WRITE_WATCH"). The title's physical pages are views of
sections (docs/notes/hle-memory.md), so they cannot be watched that way.

Instead each watched block of 64 KiB, once copied, is made read-only. The first write to it is an
access violation whose record gives the kind of access, 1 for a write, and the address
(`EXCEPTION_RECORD`: "If this value is 1, the thread attempted to write to an inaccessible
address. ... The second array element specifies the virtual address of the inaccessible data").
A vectored handler, called before frame-based handlers, gives the block its protection back,
marks it written, and returns `EXCEPTION_CONTINUE_EXECUTION` (0xffffffff), "to return control to
the point at which the exception occurred": the write runs again. Before the GPU's work runs, each
written block is made read-only again, then copied, so a write while it is copied is caught by the
next copy.

One block may be watched for several copies (the GPU's copy of a buffer, and what else `gpu`
keeps from the same memory), each a watcher of its own: a block is dirty or clean for each, read-only
while it is clean for any, and a write makes it dirty for all; each copy then takes the write once.

Protection changes one block at a time: `VirtualProtect` requires all pages of a call to be in one
reserved region, and a block of 64 KiB is one view of a section (views are mapped in physical
pages of 64 KiB). Mapping pages anew into a watched block marks it written: a new view has the
reservation's protection.

The handler's documentation advises against acquiring synchronization objects; it takes one lock,
whose holders only read the title's memory and change protections, so none of them can fault while
holding it. One limit stays: a host call that writes a read-only block (a file read into it) fails
instead of faulting. hle's own writes to physical pages through their section (DirectStorage into
pages, docs/notes/hle-dstorage.md) go through no title address: after each, the blocks where those
pages are mapped get their protection back and are marked written, as a write there would have
done.

The title maps one physical page at several addresses and writes it through one while its GPU
work reads it through another. Past A, the intro's video planes (`R8_UNORM`, 3840 x 2160 and two
of 1920 x 1080, three sets used in turn) are placed resources whose every page is mapped at three
addresses; the video's decoder writes them where no view reads them. Watched only where read, the
GPU's copy kept the first frames it took, and the screen showed three of them in turn, each frame
the same as three frames before, though the memory under the planes changed every frame. So while a
block of a physical page is clean, every address that page is mapped at is read-only, each keeping
the protection it had; a write at any of them makes every clean block of the page dirty and gives
each address its protection back. Mapping the page at another address, or mapping over an address
it is at, does the same: a view the title maps anew has its reservation's protection, which would
let a write through unseen. Unmapping part of a view maps the rest of it anew, so all of a view
that is hit counts as mapped anew.

Measured past A (release build, RTX 4090): before, the frames at 30 a second with 0.19 MiB uploaded
a frame and the video still; after, 30 a second with 12.3 MiB uploaded a frame and the video
moving: per frame about 1170 protection changes (1.1 ms) and 197 faults, the copies of the written
blocks 4.3 ms in all. Finding a page's addresses by walking every view made the copies take 36 to
60 ms (the frames at 14 to 22 a second): each page's addresses are kept in an index.

Source: public: https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-getwritewatch,
https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-virtualprotect,
https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-exception_record,
https://learn.microsoft.com/en-us/windows/win32/api/winnt/nc-winnt-pvectored_exception_handler;
observed: the presented frames past A, three apart identical, the planes' memory hashed at each
fill, its protection (`VirtualQuery`) and the addresses each page is mapped at (local logs and
frame dumps of a `tempo run`); measured: the frame stats of a `tempo run` with local counters.
Used by: `tempo_mem::watch`, and `tempo_mem::physical`, which tells it of pages mapped anew and of
pages it wrote (`physical::write`), and gives it the addresses a page is mapped at.

## Written blocks go up through an upload buffer, executed and fenced before the work that reads them

Before a run's host list is executed (docs/notes/d3d12-queues.md), the blocks the CPU wrote of each
buffer the run reads are copied into an upload buffer of 32 MiB, which stays mapped, and
`CopyBufferRegion` copies them into the buffer's copy. A global barrier ends that list, from copy
writes (`SYNC_COPY`, `ACCESS_COPY_DEST`) to every stage's buffer reads (vertex, index, constant
and shader resource access), and it is executed on the same queue just before the run's list. When
the upload buffer fills, the copies so far are executed and waited for, and it is filled again.

Measured on the title's first screen (RTX 4090, release build, 2026-12-06): the copy of the
0xae00000-byte buffer is made in 6 ms; its first upload is the whole buffer, 174 MiB, over the
first two frames; after that, 0.06 MiB a frame (one block), the frames still at the title's 30 a
second.

Source: public: https://microsoft.github.io/DirectX-Specs/d3d/D3D12EnhancedBarriers.html (global
barriers, `D3D12_BARRIER_SYNC_COPY`, `D3D12_BARRIER_ACCESS_COPY_DEST`); measured: the frame stats of
a `tempo run` of the title.
Used by: `tempo_gpu::mirror::Uploader`, `tempo_gpu::record::Recorder::run`.

## Memory outside the title's buffers that its views cover is copied by the blocks around them

The first screen's text is drawn from vertex and index buffers that are in no resource of the
title's: its views point into the 0x49400000 bytes the title commits at boot with `XMemVirtualAlloc`
protection 0x22004 (docs/notes/hle-memory.md), which is `PAGE_READWRITE` 0x4 with
`PAGE_GRAPHICS_READWRITE` 0x2000 and `PAGE_GRAPHICS_COHERENT` 0x20000: memory the title gives the
GPU read and write access to at its own addresses. One frame's ten indexed draws read vertices at
offsets 0x4a02400 to 0x4a22120 of it (strides of 16 bytes, views to 0x120000 bytes) and 16-bit
indices from just past them (0x60000 bytes).

A view of such memory (a vertex, index or table buffer view whose address no buffer of the title's
holds) gets a GPU copy of the whole blocks around the bytes it covers, watched like a buffer's. A
view reaching past the copies made so far gets a copy of the blocks of it and of every copy it
overlaps, which it replaces; work already recorded with a replaced copy is brought up to date by
copying it whole, and the copy lives until that work is done. A copy overlapping a buffer that has
one panics: one block of memory has one copy.

Measured on the first screen (release build, RTX 4090): the first indexed draw's vertex buffer
gives a copy of 0x130000 bytes, made in 0.4 ms, its index buffer one of 0x190000 bytes that
replaces it, made in 1.5 ms; no other copy is made after.

Source: public: `um/winnt.h` in the Windows SDK 10.0.26100.0 (the protection bits, as in
docs/notes/hle-memory.md); observed: the views of the first screen's indexed draws and the host
region holding them (`VirtualQuery`, a local log of a `tempo run`); measured: the log of a
`tempo run`.
Used by: `tempo_gpu::mirror::covering`, `tempo_mem::watch::read`.

## A texture GPU work has not written holds what the title's memory holds

The 2D texture the first screen's dispatch reads (2 x 2, `R32G32B32A32_FLOAT`, layout 0x102, flags
0x300004, made in layout 3) is in a placed resource of the title's, and our GPU work never writes
the title's memory. Yet when the dispatch ran its memory held, in each of two rows 256 bytes apart
(our layout, docs/notes/xg-texture-layouts.md), the texels (1, 1, 1, 1) and (6500, 0, 6500, 0),
the same when it read them for the 1st, 301st and 601st time. The CPU wrote them, and the host
texture, which only GPU work fills, held none of it.

So a host texture remembers whether GPU work has written it: as a render target (a clear or a
draw), as a depth-stencil target, or through an unordered access view. Until then it holds what
the title's memory holds: each time a table's view of it is written for work that reads it, the
texture is filled before that work from the GPU's copy of the memory under it, the copy of the
blocks around it (above), kept current like every copy. The fill takes the texture from the layout
it is read in to `COPY_DEST`, after every earlier read (`SYNC_ALL`, `ACCESS_SHADER_RESOURCE`),
copies the footprint of our layout with `CopyTextureRegion`, and gives the layout back before what
reads it. The upload's barrier ends at copy reads too (`ACCESS_COPY_SOURCE`). Our layout is
copied as it is: each subresource from the footprint `GetCopyableFootprints` gives it, from the
texture's address (docs/notes/xg-texture-layouts.md), every offset there a multiple of
`D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT`. A texture in the console's tiling (a swizzle mode's
layout, or layout 0) is read out of the title's memory, every subresource, into those footprints
in an upload buffer, which the copy reads. Another layout panics.

Measured on the first screen (release build, RTX 4090, 60 s): one texture filled a frame (the
2D texture of the dispatch), the frames at 30 a second, 0.07 MiB uploaded a frame.

Source: public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-copytextureregion,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-getcopyablefootprints,
https://microsoft.github.io/DirectX-Specs/d3d/D3D12EnhancedBarriers.html (layouts, `SYNC_COPY`,
`ACCESS_COPY_DEST`, `ACCESS_COPY_SOURCE`); observed: the texture's memory when the dispatch read it
(a local log of a `tempo run`); measured: the frame stats of a `tempo run`.
Used by: `tempo_gpu::hosted::Texture::{write, written}`, `tempo_gpu::table::Tables::fill`,
`tempo_gpu::record::Recorder::fill`, `tempo_gpu::layout::Linear::footprint`.

## A level the title has not streamed in yet is left as the host texture holds it

Past the first screen the title places textures it streams level by level (a 1024 x 1024
`BC7_UNORM_SRGB` texture of 9 mips in layout 0x10a, 64 KiB display order) and commits memory only
under the levels it has streamed: reading such a texture's every subresource out of its memory
faulted at its start plus 0x60000, the first byte of mip 0 (after the tail's block, mip 2's block
and mip 1's four, docs/notes/xg-texture-layouts.md), where no memory was committed.

So a fill from the console's tiling reads only the subresources whose bytes are all committed
memory (`VirtualQuery`, `MEM_COMMIT`): a level's blocks, the tail's block for a level in it, the
whole texture for a thick one, whose levels share slabs. The others are not copied and keep what the
host texture holds. The title's views do not read a level it has not streamed in (an inference: the
console's GPU would fault there as our read did); a texture is filled again each time work reads
it, so a level streamed in later is read then.

Source: observed: the access violation in a local log of a `tempo run` (2026-12-08), the stack
symbolized with dbghelp to `Tiled::detile` under `Tables::fill_detiled`, the texture's description
in the same log; public:
https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-virtualquery,
https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-memory_basic_information
(`MEM_COMMIT`).
Used by: `tempo_mem::committed`, `tempo_gpu::tiled::Tiled::span`,
`tempo_gpu::table::Tables::fill_detiled`.

## A target in layout 0 read before GPU work wrote it holds zeros

As its 3D rendering begins (about 33 s in) the title reads render targets and depth stencils it
made in layout 0 (2560 x 1440, among them a depth stencil in `R32G8X24_TYPELESS`, created in the
barrier layout `UNDEFINED`) before any GPU work of ours wrote them. Layout 0 leaves a target's
tiling to the driver, and the console's tiling of targets is not laid out here; but the title's
memory under them held only zeros when they were read (0 of 14,745,600 bytes not 0 for a
2560 x 1440 target of 4-byte texels), and zeros are zeros in any tiling.

So such a target is filled with zeros, from an upload buffer of ours, every subresource of every
plane (`D3D12_FEATURE_FORMAT_INFO`'s plane count: two for depth with stencil), as the host's
copyable footprints lay them out, after `gpu` checks that every byte of the memory the host would
allocate it at its address is 0. A byte that is not panics, naming it. The buffer of zeros grows
when a larger target needs it, and each one a fill uses is kept until the run is done, as the
detiled fills' buffers are: the debug layer's message 921 ("resource deleted prior to executing")
and a hung device came from a buffer replaced while a recorded fill still read it.

Source: public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_feature
(`D3D12_FEATURE_FORMAT_INFO`),
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-getcopyablefootprints;
observed: the targets' descriptions and the count of bytes not 0 under them in local logs of
`tempo run` (with `TEMPO_D3D12_DEBUG=1` for the message and the hang).
Used by: `tempo_gpu::table::Tables::{fill, fill_zeros}`.

## A multisampled target that holds zeros is cleared, since no copy reaches its samples

Among the targets the title reads before GPU work wrote them (above) are multisampled ones. A
copy into a multisampled texture needs a source of the same sample count: "source and destination
resources [...] should have identical sample count values", and an upload buffer has none. Filling
one from the buffer of zeros gave the debug layer's message 849
(`COPYTEXTUREREGION_INVALIDDSTRESOURCE`).

So a multisampled target whose memory holds zeros is cleared instead, before the work that reads
it: taken to the render target (or depth-stencil write) layout, cleared to 0 through a view of
ours (a depth format's own for a typeless depth texture, depth and stencil both where it has a
stencil), and given back its layout; it counts as written from then on. One of more than one mip or
slice panics.

Source: public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-copytextureregion
(Remarks, the note on depth-stencil and multisampled resources); observed: message 849 in a
local log of a `tempo run` under `TEMPO_D3D12_DEBUG=1` (2026-12-08).
Used by: `tempo_gpu::table::Tables::{fill_zeros, clears}`, `tempo_gpu::record::Recorder::clear_zeros`.

## A root view outside the title's buffers reads the committed memory from its address

Some of the title's draws (the mesh dispatches of its 3D rendering) set root shader resource views
at addresses that no buffer of the title's holds: in regions that `VirtualQuery` gives as
`MEM_MAPPED`, 64 KiB each, among the memory the title maps for the GPU. A root view has no size
(the first section), so how far such a view reads is not known.

So the GPU's copy for such a view is that of the memory from its address to the end of the
committed run there (`VirtualQuery`, `MEM_COMMIT`, regions taken in turn until one is not
committed), made as other memory outside buffers is (above), at most 16 MiB: a bound of ours, not
a fact of the title's. An address that is not committed panics.

Source: public:
https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-virtualquery,
https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-memory_basic_information
(`MEM_MAPPED`, `MEM_COMMIT`); observed: the root views' addresses and their regions in a local log
of a `tempo run` (2026-12-08).
Used by: `tempo_mem::committed_run`, `tempo_gpu::mirror::root_view`.

## The title's cache write-back of a range writes its lines back and returns its last byte

`xmem_cache_writeback_range(address, len)`, one of the functions the heap events hook
(`tempo_game::hooks`, `HeapEvents::writeback`), is, in the build that table names, these
instructions at `<exe>+0x4E4B670` and no others:

| Bytes | Instruction |
|---|---|
| `48 8D 44 0A FF` | `lea rax, [rdx + rcx - 1]` |
| `48 83 E1 C0` | `and rcx, -64` |
| `0F 1F 80 00 00 00 00` | `nop` (seven bytes, aligning the loop) |
| `66 0F AE 31` | `clwb [rcx]` |
| `48 83 C1 40` | `add rcx, 64` |
| `48 39 C1` | `cmp rcx, rax` |
| `76 F3` | `jbe` back to the `clwb` |
| `C3` | `ret` |

So it returns the address of the range's last byte (wrapping as the `lea` does), stores nothing,
and fences nothing: each 64-byte line from the one holding `address` to the one holding the last
byte is written back to memory, one line even for a length of 0. `clwb` changes no byte a later
read returns and is ordered against other stores only by a fence, which this function does not
issue. On the console that write-back is what hands lines the CPU wrote to the GPU; here the
heap's bytes reach the card by the feed (`tempo_gpu::heapfeed`), which the hook has told of the
range before the function would run, so the function is not run while the heap is fed.

What it costs, timed around each call with the function run (city save at night, 4K, 18 reports
of 5 s at 193 frames each): 4,587 calls a frame, 16.6 MB written back, 0.477 ms in the function,
the title's threads added up (104 ns and 3.6 KB a call on average; the timing's own two clock
reads a call are in that figure).

Source: observed: the bytes read from the title's image at that place (2026-12-22); measured:
run `rs121` (2026-12-22); public:
the `CLWB` entry of Intel's instruction set reference,
https://www.felixcloutier.com/x86/clwb.
Used by: `written_back` in `apps/tempo/src/heap_events.rs` (`TEMPO_SKIP_TITLE_CLWB`).

## Frame stats

Once a second the log has one line: frames a second, and per frame the draws and dispatches run,
the textures filled from the title's memory, the bytes uploaded and the host objects made, with
the host's local video memory (our usage and the budget, `IDXGIAdapter3::QueryVideoMemoryInfo`) and the process's committed private bytes and
working set (`GetProcessMemoryInfo`).

Source: public:
https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_4/nf-dxgi1_4-idxgiadapter3-queryvideomemoryinfo,
https://learn.microsoft.com/en-us/windows/win32/api/psapi/nf-psapi-getprocessmemoryinfo.
Used by: `tempo_gpu::stats`.
