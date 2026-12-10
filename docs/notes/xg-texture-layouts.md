# Texture layouts the title asks `xg_xs` for

## The title takes a texture's layout from its header, asking `xg_xs` only when the header leaves it open

A function at +0x4ecc940 fills a `D3D12_RESOURCE_DESC` (dimension at +0, width +0x10, height
+0x18, depth or array size +0x1c, mips +0x1e, format +0x20, sample count +0x24, layout +0x2c,
flags +0x30) from a texture's header. Then it sets the layout from the header's byte 8:

- 0 gives 0x100;
- 0xff makes it call `xg_xs!XGSuggestSwizzleMode` (import thunk +0x5f3ff50, the call at +0x4eccca2) with
  the description, 0, and the description's layout field as the place for the answer, and the
  HRESULT goes to the error path at +0x4e9b660;
- any other value `m` gives 0x100 | `m`.

Some flag combinations give 0x102 or 0x10a instead. Layouts from 0x100 are not the PC's (docs/notes/d3d12-resources.md).

## It sizes the texture's memory by the allocation info, then copies the texels in through a computer object

The caller, at +0x193df0d..+0x193df4b, takes that description and does three things in order:

1. It asks the allocation info through +0x343e80, the code of
   docs/notes/d3d12-resources.md (the device's slot 25).
2. It allocates that size at that alignment (+0x2474690).
3. It calls +0x16f7100 with the allocation, the texels, the header and the description.

+0x16f7100 calls `xg_xs!XGCreateTextureComputer` (thunk +0x5f3ff40) with a copy of the
description and a place for an object; the HRESULT is not checked. Then, for each array slice
and mip, it calls the object's table entry at +0x40 with these arguments:

- the object;
- the allocation;
- 0;
- mip + slice × mips;
- the texels plus the subresource's offset;
- a row pitch and a slice pitch.

The title computes those pitches from the subresource's width and height and the format's bits
per element, with nothing between rows. For block-compressed formats the row pitch is scaled to
a row of blocks. At the end it calls the object's entry at +8 and does not touch it again.

In our run the first texture through this path was 2D, 256 x 128, one mip, format 61
(`R8_UNORM`), one sample, layout 0, flags 0x300000 (the console hints of
docs/notes/d3d12-resources.md), and the header left the layout open.

## Our layout is the host's copyable footprints

`gpu` answers the question with 0x100. It is the layout the title itself writes for header
byte 0, and the only one `gpu` lays out. The computer object copies each row of texels to the
place the host's `GetCopyableFootprints` gives for the description:

- row pitches are aligned to 256 bytes (`D3D12_TEXTURE_DATA_PITCH_ALIGNMENT`);
- each subresource is placed at the offset the host gives it;
- the whole is `pTotalBytes` long.

For layout 0x100 the allocation info is the larger of that total and the host's size for the
texture, at 64 KiB, so both the copy and the host's texture placed there fit the memory the title
allocated. Drawing can copy the bytes to a host texture as from an upload buffer.

This is not the console's own linear layout, and the computer refuses any other layout. The
current tree lays out the console's swizzle modes (`crates/tempo-formats/src/texture.rs`).

Source: observed: the title disassembled at +0x4ecc940..+0x4eccd60, +0x193de10..+0x193df54 and
+0x16f7100..+0x16f724f, its imports named by the file, the description logged by a local `tempo run`;
public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-getcopyablefootprints.
Used by: `tempo_gpu::xg`, `tempo_gpu::layout`, `tempo_gpu::resource::GetResourceAllocationInfo`.

## The title asks a texture computer for its layout and keeps one plane of it

Code at +0x5121a70..+0x5121aa9 calls the computer's table entry at +0x10 (the third, after AddRef
and Release) with the computer and the address of a local (`rsp+0x60`), then Release, then copies
0x6c8 bytes from `rsp+0x78` plus 0x6c8 times an index the title keeps (`[rsp+0x1c00]`) into a
cache of its own. The local is a layout of the whole texture whose planes, 0x6c8 bytes each,
start at +0x18.

`gpu` describes our layout in that shape: the total size and the 64 KiB alignment, the mip count,
one plane of texels, and for each mip of the first slice its offset, sizes, pitch and extent in
texels and in elements, a block of a compressed format being one element as tall as the
footprint's rows are apart. Offsets are aligned to 512 bytes, the host's alignment for
subresources in a buffer.

Source: observed: the title disassembled at +0x5121a40..+0x5121aae, its run past the call under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-getcopyablefootprints.
Used by: `tempo_gpu::xg::{GetLayout, describe_layout}`, `tempo_gpu::layout::{Linear::mip, Mip}`.

## For a reserved texture the title asks a computer its tiling, in a 64 KiB swizzle mode

The function at +0x3441f0 goes on only when bit 0x10 of the byte at +0xc of its first argument is
set. It fills a description through +0x4ecc7f0, calls `xg_xs!XGCreateTextureComputer` (+0x344235),
then the computer's table entry at +0x50 (slot 10, `GetResourceTiling`) with six arguments: a u32
for the tile count, 12 bytes for the packed mips (a u8, a u8, two u32), 12 bytes for the tile shape
(three u32), a u32 count set to 16 before the call, 0, and an array of 12-byte entries (a u32, two
u16, a u32); then Release. In our run the description was 2D, 512 x 512, one mip, format 71
(`BC1_UNORM`), one sample, layout 0x10a, flags 0x300000. Layouts 0x108 to 0x10b are the four 64 KiB
swizzle modes (Z, S, D, R).

The arguments are `GetResourceTiling`'s: the tile count of the whole resource, the packed mips, the
tile shape of the non-packed mips, the count of subresource tilings to get, the first, and the
tilings; the structures have the shapes of the PC's `D3D12_PACKED_MIP_INFO`, `D3D12_TILE_SHAPE` and
`D3D12_SUBRESOURCE_TILING`, which `ID3D12Device::GetResourceTiling` fills for a reserved resource.

The title builds its mip streaming's class of such a texture from the answer (+0x51fbba9..+0x51fbc4f,
after +0x3441f0): for each level, its first tile, times 16, is the level's offset in 4 KiB pages
within a slice, and its tiles the level's pages; the tile count gives the texture's size. The
title then reads each level of each slice from its archive to that offset. In a run, a 512 x 512
BC7 array of 32 slices and 10 levels (layout 0x10a) is stored in the archive's chunks level by level, each
level's slices in turn: the tail (levels 2 to 9) in 32 chunks of 0x10000 bytes, then mip 1 in 32
of 0x10000, then mip 0 in 32 of 0x40000. Offsets of 0, 0x10 and 0x20 pages within a slice of
0x60 pages: the 64 KiB layout of the next section, tail first and mip 0 last. The host's tiling,
which `gpu` gave before, starts mip 0 at tile 0 and mip 1 at tile 4; with it the title read mip 1
from where its archive holds mip 0, a chunk of 0x40000 for a request of 0x10000, and its streaming
asserted (int3 at +0x4ffd879).

So `gpu` answers in the console's layout of the computer's 64 KiB mode: the tile count the
layout's size in 64 KiB; the packed mips the tail's levels, in one tile starting at tile 0; the
tile shape a block's elements in texels; for each subresource (mip + slice x mips) a level out of
the tail its extent in blocks and its first tile, (slice x slice size + level offset) / 64 KiB,
and a level in the tail packed (no extent, `D3D12_PACKED_TILE`). A computer of a texture in
another layout panics.

Source: observed: the title disassembled at +0x3441f0..+0x344290 and +0x51fbba9..+0x51fbc4f, the
call's caller taken with cdb on a `tempo run`, the panic's description, the streaming class's
offsets caught by a write breakpoint and the archive's chunk table read at the assertion (cdb, local
logs of `tempo run`s); the meaning of 0x108..0x10b: pending. Public: the arguments, after the
resource, of the PC's `GetResourceTiling`, whose name the slot takes
(docs/notes/console-method-tables.md),
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-getresourcetiling.
Used by: `tempo_gpu::xg::{XGCreateTextureComputer, GetResourceTiling, SWIZZLE_64KB}`,
`tempo_gpu::tiled::{Tiled::tiling, Tiling}`.

## Layouts 0x100 to 0x10b are 0x100 plus a GPU swizzle mode; the title places textures in 0x102

AMD's address library numbers its swizzle modes `ADDR_SW_LINEAR` 0, `ADDR_SW_256B_S` 1, `_D` 2,
`_R` 3, `ADDR_SW_4KB_Z` 4, `_S` 5, `_D` 6, `_R` 7, `ADDR_SW_64KB_Z` 8, `_S` 9, `_D` 10, `_R` 11:
the size of the block a mode tiles in, then how texels are ordered in it. The title's layouts match
0x100 plus that number: 0x100 is the linear layout it writes itself (above), header byte `m` gives
0x100 | `m`, and the reserved textures that tile in 64 KiB tiles are in 0x10a (an inference from
those observations).

The title creates placed textures in 0x102 (256 B, D) with unordered access (flags 0x300004): in
our run 1280 x 720 in formats 42 and 26, 160 x 90 in formats 16, 41 and 42, and more. It then makes
computers for some of them (2 x 2 and 1 x 1 in format 2) and asks their layout (slot 2), reading a
mip's size, slice size and row pitch (+0x979c75..+0x979cdd).

A 2D texture of one sample in 0x101 to 0x107 is laid out as the console lays out its mode (below,
for 0x108 to 0x10b, which lays out every block size), because the title's texels can arrive
already tiled. In our run the title reads textures in 0x105 (4 KiB, S) for which it makes no
computer: among them 512 x 512, 512 x 468 and 64 x 64 in `BC3_UNORM`, 2048 x 1024 in
`BC7_UNORM`, and a 64 x 64 array of 32 slices in `R16_UNORM` (and 32 x 64 `BC3_UNORM` and
12 x 44 `BC1_UNORM`, not looked at). Read out of their memory in each mode without XOR of 256 B,
4 KiB and 64 KiB (S and D), each of the first five is a picture only in mode 5: the BC ones a minimap's frame with its arrow, a logo, an arrow, the first-run settings'
backgrounds (their alpha a clean mask), the array blue noise (its first slice's energy at
frequencies under 1/8 of a cycle per texel is nil in mode 5, 0.4% in modes 1 and 2); read as our
layout, the screens showed stripes where they go. Those it makes a computer for (2 x 2 and 1 x 1
in `R32G32B32A32_FLOAT`, 0x102) it fills through `CopyTexelsIn`, rows 32 and 16 bytes
apart, so the computer tiles what it copies. A 3D texture in 0x105 is in the console's thick
tiling (below); other 3D textures in those layouts, and multisampled ones, keep our layout: the
address library's other 3D and multisample tilings are not laid out here.

Their allocation info is the larger of the layout's size and the host's, at 64 KiB (a 1280 x 720
texture of 4-byte texels is 3,686,400 bytes in our layout, but on the host it may take more).

Source: public —
https://github.com/GPUOpen-Drivers/pal/blob/dev/src/core/imported/addrlib/inc/addrtypes.h
(`AddrSwizzleMode`). Observed — hle's log of `PlaceResourceAtAddress` and `XGCreateTextureComputer`
in a `tempo run` of the title, and the panic of the computer before it took 0x102; the title
disassembled at +0x979c75..+0x979cdd; the textures the run reads in 0x105, read out of their
memory in each mode by a local `tempo run` and looked at (BC decoded by Pillow), the noise's
spectrum measured; the computers' calls in the run's debug log; the frames presented before and
after.
Used by: `tempo_gpu::layout::OURS`, `tempo_gpu::tiled::console_mode`, `tempo_gpu::resource::allocation`,
`tempo_gpu::xg::{XGCreateTextureComputer, CopyTexelsIn}`, `tempo_gpu::table`.

## Textures read in a 64 KiB swizzle mode get the console's layout: whole blocks, mip 0 last, a tail first

The title makes computers for textures whose header names a 64 KiB swizzle mode (header byte 9:
layout 0x109), not reserved ones: in our run a BC7 (format 98) texture of 1024 x 2112, one mip,
then others of formats 71, 56 and 28. Code at +0x979c40..+0x979d61 asks such a computer's layout
(slot 2) and keeps, for one mip, its row pitch in bytes, its size and its slice size, in an object
of its own with the computer. These textures' bytes arrive already in the console's layout, so the
layout must be the console's.

AMD's address library lays a thin (2D) texture of one sample out in 64 KiB blocks
(`Gfx10Lib::ComputeSurfaceInfoMacroTiled`, `Lib::ComputeThinBlockDimension`, `GetMipTailDim`,
`GetMaxNumMipsInTail`, `IsInMipTail`, `GetMipSize`):

- a block is 2^(16 − log2 bytes per element) elements, the width taking the odd power of two:
  256 x 256 for 1-byte elements, 256 x 128, 128 x 128, 128 x 64, 64 x 64 for 16-byte ones (a block
  of a compressed format is one element);
- mip i is ⌈width / 2^i⌉ x ⌈height / 2^i⌉ elements, each level padded to whole blocks;
- with more than one level, the levels at most half a block wide and one block tall, among the
  last 12, share one block, the tail, at offset 0; the larger levels follow it, the smallest first,
  so mip 0 is last; a tail level m levels from the tail's end (m = 11 for its first) is at
  16 << m bytes into it if m > 6, else m << 8;
- a slice is the whole chain, and slices follow one another.

`gpu` lays out a texture in 0x108 to 0x10b that way and describes it through the computer as it
describes ours, with the mode's number and the tail's levels marked. Its allocation info is the
larger of that size and the host's, at 64 KiB. Inside a block an element goes where the standard
and display modes' patterns put it (below); the computer copies texels in there, and drawing reads
them out of there. The Z and render target modes are only placed: copying into one, or reading
one, panics.

Source: public — `src/core/imported/addrlib/src/gfx10/gfx10addrlib.cpp`, `gfx10addrlib.h` and
`src/core/addrlib2.cpp` in https://github.com/GPUOpen-Drivers/pal (MIT; that the console's GPU is
of the generation `Gfx10Lib` serves, RDNA 2, and lays out as it does: an inference). Observed —
hle's log of `XGCreateTextureComputer` in a `tempo run`, the panic of `GetLayout` before
these layouts and the stack taken with cdb, the title disassembled at +0x979c40..+0x979d61.
Used by: `tempo_gpu::tiled`, `tempo_gpu::xg::{describe_tiled, GetLayout}`,
`tempo_gpu::resource::allocation`.

## A 3D texture in 0x105 is thick: 4 KiB standard blocks that span depth

The title streams 3D textures in layout 0x105 (0x100 plus mode 5, `ADDR_SW_4KB_S`) and sizes them
by their allocation info, as it does 2D ones (below): its mip streaming asserted (int3 at
+0x4ffd879) on a 256 x 32 x 8 `R16_FLOAT` texture of one level, whose chunk in the archive
inflates to 0x40000 bytes while our layout gave it 0x20000 (256 x 32 x 8 elements of 2 bytes).

For a 3D texture in an S mode the address library's tiling is thick: a block spans depth as
well. A 1 KiB thick block is `Block1K_3d` by log2 of the element's bytes
(16 x 8 x 8, 8 x 8 x 8, 8 x 8 x 4, 8 x 4 x 4, 4 x 4 x 4); a 2^b-byte block doubles it
(b - 10) / 3 times in every axis, then the remainder adds one doubling to depth and, for a
remainder of 2, one to height (`ComputeThickBlockDimension`). At 4 KiB and 2-byte elements that is
8 x 16 x 16, so that texture pads to 256 x 32 x 16: 0x40000, the chunk's size. The texture's
blocks go row by row, then plane by plane of blocks along depth. Inside a block the first 8 address
bits come from `GFX10_SW_4K_S3_RBPLUS` (for 2-byte elements x0 z0 y0 z1 y1 x1 z2 after the
element's own bit), then the next bit of y, of x and of z, in turn.

The title also makes computers for 64 x 64 x 64 and 64 x 64 x 32 `R16G16B16A16_FLOAT` textures in
0x105 (2 MiB and 1 MiB, no padding: the 4 KiB block for 8-byte elements is 8 x 8 x 8) and copies
their texels in through `CopyTexelsIn`, which tiles them in the same way, slice after slice.

Past the first screen a table reads a 32 x 32 x 32 `R8_UNORM` texture of 6 levels in 0x105, through
a view of a texture the title made no resource for. The address library lays out a thick chain in
slabs, each the block's depth (`ComputeSurfaceInfoMacroTiled`, `ComputeSurfaceAddrFromCoordMacroTiled`):

- level i is ⌈width / 2^i⌉ x ⌈height / 2^i⌉ x ⌈depth / 2^i⌉ elements, padded to whole blocks in
  width and height;
- with more than one level, the levels at most the tail's width and height among the last ones
  share one block, the tail: the tail is the block halved along height, width or depth as the
  block's log2 size divided by 3 leaves 0, 1 or 2 (`GetMipTailDim`), and holds at most as many
  levels as a thin tail of a block (b - 8) / 3 times smaller (`GetMaxNumMipsInTail`, 5 for 4 KiB);
- a slab holds, at its start, the tail's block, then each larger level's blocks of that depth, the
  smallest level first; the slabs follow one another along depth, as many as the first level's
  depth has blocks;
- a level in the tail starts at the element whose x is the tail offset's address bits 9, 11, 13 ..
  and whose y is its bits 8, 10, 12 .., in 256-byte thick blocks (`Block256_3d`: 8 x 4 for 1-byte
  elements); its offset in the tail is 16 << m if m > 6, else m << 8, m counting from the tail's
  end (4 for its first level with 5 in the tail).

For that texture, in 4 KiB blocks of 16 x 16 x 16, the tail is 16 x 8 and holds mips 2 to 5; a
slab is the tail's block, mip 1's block and mip 0's four (24 KiB), and two slabs take 48 KiB, the
address library's surface size (1536 bytes for each of 32 depth slices).

Source: public —
`src/core/imported/addrlib/src/core/addrlib2.cpp` (`ComputeThickBlockDimension`,
`GetMipTailDim`), `addrlib2.h` (`Block1K_3d`), `gfx10/gfx10addrlib.cpp`
(`ComputeSurfaceInfoMacroTiled`, `ComputeSurfaceAddrFromCoordMacroTiled`, `GetMaxNumMipsInTail`,
`Block256_3d`), `gfx10/gfx10SwizzlePattern.h` (`GFX10_SW_4K_S3_RBPLUS`), in
https://github.com/GPUOpen-Drivers/pal (MIT); larp (CNF), `crates/larp-formats/src/texture.rs`
(`Layout::tiled`), for the same patterns and the same chain. Observed — the assertion's registers
under cdb (a request of 0x20000 for the chunk of 0x40000) and the class's description, the
computers in the debug log of `tempo run`; the run past the assertion into the title's 3D
rendering with this layout; the panic naming the 32 x 32 x 32 texture of 6 levels, and the run
past its fill (2026-12-08).
Used by: `tempo_gpu::tiled` (`console_mode`, `thick_block_dimensions`, `lay_out_thick`,
`thick_tail_origin`, `Tiled::{offset, tile, detile, span}`), `tempo_gpu::xg::CopyTexelsIn`,
`tempo_gpu::table` (`fill_detiled`).

## A texture in layout 0 takes the address library's preferred block, 4 KiB or 64 KiB

The title sizes the textures it streams by the allocation info of their descriptions in layout 0
(`D3D12_TEXTURE_LAYOUT_UNKNOWN`) and keeps the sizes in a table of its own; the chunks it then
streams into them must fit those sizes, or an assertion of its mip streaming fires (int3 at
+0x4ffd879: a request of 0x2000 bytes for a chunk of 0x4000). The host's sizes are not the
console's. A 128 x 64 BC3 texture with its whole chain (8 levels) takes 8192 bytes on the host, but
its chunk in one of the title's texture archives (offset 0x543d6c00, 0x6c3 bytes of zlib) inflates to 16384.

The address library gives 16384 for that texture in 4 KiB blocks: 32 x 16 elements of 16 bytes,
blocks of 16 x 16 elements; mip 0 takes two blocks, mip 1 (16 x 8, padded to 16 x 16) one, and the
six smallest levels the tail's block. In 256-byte blocks it would be 12032 bytes; in 64 KiB blocks
the whole chain fits in the tail, 65536.

Layout 0 leaves the mode to the driver, and the address library has a rule for choosing one
(`Gfx10Lib::HwlGetPreferredSurfaceSetting`): it sizes the texture in each block size it may take,
smallest first, and moves to a bigger block when the size there is at most twice the size in the
block taken so far (`Addr2BlockTypeWithinMemoryBudget` with its default ratios 2 and 1); for a
block-compressed format it then takes the display order, for others it prefers render, display,
then standard. For that BC3 texture the rule takes 4 KiB (16384 against 12032) over 64 KiB (65536
against 16384). For a 512 x 512 BC7 texture of 10 levels it takes 64 KiB (0x60000 against
0x56000), and the title, after asking the size of a 32-slice array of it in layout 0, creates the
array in layout 0x10a, 64 KiB display order, at the place it sized.

With 256-byte blocks among the candidates, smaller textures fell to them (a 64 x 32 BC3 chain of 4
levels in 0xc00 bytes) and the title's streaming asserted again on that 0x4000-byte chunk (a request
of 0x1000); with 4 KiB as the smallest it does not. So `gpu` chooses between 4 KiB and 64 KiB by
that rule, in display order for block-compressed formats and in standard order for others (an
inference kept from before for them: none has been seen yet), for 2D textures of one sample that
are neither render targets nor depth stencils. Detiling a streamed texture and seeing its picture
whole will confirm the order. Render targets, depth stencils, 1D and 3D textures in layout 0 keep
the host's sizes until an observation says otherwise.

Inside a block, each mode puts element (x, y) at an offset whose bits are coordinate bits in a fixed
order: `GFX10_SW_256_S_RBPLUS` and `GFX10_SW_256_D_RBPLUS` for the first 8 address bits, then, for
4 KiB and 64 KiB blocks, the next bit of y, then of x, in turn. For example, 4-byte elements in
`ADDR_SW_4KB_S` take bits 2..11 from x0 x1 y0 y1 y2 x2 y3 x3 y4 x4. The address library uses these
RB+ patterns for every RDNA 2 part (Navi 21 to 24). A level in the tail starts at the element whose
offset in the tail's block is the level's offset there. With 256-byte blocks there is no tail: the
levels follow one another, the smallest first.

The title asks most of these sizes first with `Alignment` 4096 and, when the answer's alignment
is larger, again with 0. D3D12 lets a texture in layout 0 that is neither a render target nor a
depth stencil take 4 KiB alignment when its most detailed level, in tiles of 4 KiB, takes at most
16 of them. The console gives such a texture the 4 KiB block whatever the rule above says: with
the rule alone the title's streaming asserted again (int3 at +0x4ffd879) on a 256 x 256 `BC1_UNORM`
texture of one level, which the rule puts in 64 KiB (65536 against 32768) while the archive's
chunks around it (32 KiB, then 4 KiB, then 32 KiB at the next texture) end at 32768 bytes from its
start; our request of 65536 reached into the next texture's chunk. So a description asking 4096
that the host grants 4096 (the host applies the same rule) takes 4 KiB blocks, and the run then
goes past the assertion.

The allocation info of such a texture is that size, at its block's size, or more if the
description asks. A
table that reads one fills its host texture from the title's memory: each subresource is detiled
into the host's copyable footprints in an upload buffer, and copied from there.

Source: public: `src/core/imported/addrlib/src/gfx10/gfx10SwizzlePattern.h`
(`GFX10_SW_256_S_RBPLUS`, `GFX10_SW_256_D_RBPLUS`, `GFX10_SW_4K_S_RBPLUS`, `GFX10_SW_4K_D_RBPLUS`,
`GFX10_SW_64K_S_RBPLUS`, `GFX10_SW_64K_D_RBPLUS` and the nibble tables they index),
`gfx10addrlib.cpp` (`GetSwizzlePatternInfo`, `GetMaxNumMipsInTail`, `ComputeSurfaceInfoMicroTiled`,
`supportRbPlus` set for Navi 21 to 24, `HwlGetPreferredSurfaceSetting`), `addrlib2.cpp` and
`src/addrinterface.cpp` (`Addr2BlockTypeWithinMemoryBudget`), in
https://github.com/GPUOpen-Drivers/pal (MIT);
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_resource_desc (Alignment:
"If the number of tiles is equal to or less than 16, then the application can create a 4KB aligned
resource"). Observed: the chunk inflated from the title's archive
(the survey of phase 6, 2026-12-07); the second assertion's registers, the archive's chunk table
and the title's table of texture classes under cdb, with the order of the title's size queries; our allocation info for those descriptions and the textures the
title then creates in local logs of `tempo run`s, and the assertion's disassembly at
+0x4ffd520..+0x4ffd879.
Used by: `tempo_gpu::tiled` (`Mode`, `Tiled::offset`, `Tiled::detile`),
`tempo_gpu::resource::{streamed, streamed_mode, allocation}`, `tempo_gpu::table` (`fill_detiled`).

## The title asks a computer where a texel's element is

Code at +0x5151e15..+0x5151e81 calls the computer's slot 6 (+0x30) with 0, a mip level, a 64-bit x,
then on the stack a y, a slice (or a value it keeps instead), 0 and a null pointer, and uses the
64-bit result. `gpu` takes these as plane, level, element x and y, slice, sample and a place for a
bit position, and answers the element's byte offset from the texture's start: in our layout, the
subresource's footprint offset plus y row pitches and x elements; in a 64 KiB mode, the console's
offset of the element (`Tiled::offset`). The bit position, when asked, is 0. Another plane or
sample, or an element outside its level, panics.

Source: observed: the title disassembled at +0x5151e0b..+0x5151e81, the trap naming the slot and
its caller in a local log of a `tempo run`; the arguments' meaning: pending.
Used by: `tempo_gpu::xg::GetTexelOffset`.
