# The title's textures: who asks for their memory, and what reads it

A texture's memory is an address in the title, at +0x18 of the texture. Here a handle of the layer's
stands there, with bit 62 set (`tempo_gpu::mips`), and the title's own functions go on working with it:
only what they do to the memory itself is the layer's. This note has the facts that rests on.

## The title's code bears a value that is no address

What the title does with the field is compare it with 0, add an offset to it, hand it to the device
with a view or a resource, and move it from one of the pager's two windows to the other. The move is
made only for a value inside a window; a handle lies above both, and goes through unchanged. Where the
title rounds an address down (an old range, before it is given back) the handle is put back whole.

Source: observed — the title disassembled at the functions named in `crates/tempo-game/src/mips.rs`, and
the runs below.
Used by: `apps/tempo/src/mips.rs`.

## Streamed textures: a job asks for its ranges in the order of its entries

A class of textures says how many levels, the coarsest, make a range of their own. A change to so many
levels or fewer asks one allocator (+0x34bc70) for a range that holds just those. A change from there
to more asks another (+0x43c4830) for a range with room for all, and what comes after stays in that
range: the title maps the pages of the levels that come and unmaps those of the levels that go. The
allocators are told a size, not a texture. They are asked while the job's update runs, once an entry
that needs a range, in the order of the entries, and by nothing else.

The small ranges of the first allocator are pieces of shared blocks, and the title counts the blocks
in its use of the pool; a size is small when it is no multiple of 64 KiB. Here each is counted by its
own size, on both sides.

Whether a range can be given back, or levels can go, the title asks of its pages (is one still being
read into?). It asks each frame, and a "no" holds up the jobs behind.

Source: observed — as above, and in play: no job asked for a range that its entries did not call for, or
left one it did.
Used by: `apps/tempo/src/mips/streaming.rs`.

## A cube in a range of its own is described from its first level

Ranges hold the coarser levels first. For a view of a cube the title describes a smaller texture, that
of the finest level the range holds, with the finer levels off, and shows it from its first level. Every
other view names the whole description and a first level. The layer turns the first form into the
second.

Source: observed — as above.
Used by: `tempo_gpu::mips::shifted_by`.

## Loaded textures: the processor reads few, and by the title's own layout

A texture that comes inside a resource is placed where the resource was read, by one function, which
makes its resource object with one call (+0x325141). Most are the card's alone. The title reads the
texels of these on the processor:

- eight textures its samplers on the processor show, each through a view with the address of the
  texels and an object that says where a texel lies;
- the textures it makes an item for (+0x979750), of the same two parts;
- tables of rows of numbers, read straight from the start of the memory (long-frames-driving.md);
- one small streamed texture, once.

The views are given the address by one function (+0x4fd2980), which nine readers and a few others ask;
an item takes the texture's own. Given a copy of the memory as it was placed, tiled, the title's
objects for the layout find every texel in it.

Source: observed — as above.
Used by: `apps/tempo/src/mips/loaded.rs`.

## The title's functions do what the transcription of them did

Until 2026-12-28 the layer had its own version of 22 of these functions, written from the title's code
branch for branch. Before it went, the title's functions ran for real, on the layer's memory, and the
old version on what the memory held before each call, with its calls answered from the real run's; what
each asked of the layer and what each left in the title's memory were compared.

| What ran | Times | Different |
|---|---|---|
| a job's update | 4,183 | 0 |
| new levels shown | 135,629 | 0 |
| old memory given back | 38,835 | 0 |
| a slot emptied | 57,816 | 0 |
| a loaded texture placed | 34,146 | 0 |
| a texture released | 78,480 | 0 |
| a view written | 90,609 | 0 |
| a view moved to another first level | 85,216 | 0 |
| a table of rows read | 86 | 0 |

One loaded texture in eight had its memory made again from the card's texture and compared with what
was placed: 3,750 textures of 74 shapes, every byte that belongs to a texel the same. Of the eight
textures the samplers show, seven were made in these scenes, and every texel read through the title's
layout was the plain image's; so were 4,096 texels of each of ten items. The eighth, and the ramp of
colours that is read the same way, did not come up.

Source: measured 2026-12-28 — three of the benchmark's scenes in one run, 3840x2160 with the title's own
upscaler.

## Textures the card writes: five calls ask for their memory, and an item says where to read

One function of the title's (+0x4fd2940) gives the processor's address of a texture's memory. For
textures the card writes it is called in five places, all of the water's: the ocean's region maps
(three), the targets of the simulation around the player, and the targets of the height queries. What
the title does with the address is read texels there, by an object that says where each lies. These
textures all have one level, in plain rows of a multiple of 256 bytes, so a copy of the level in a
buffer reads the same. A target of the simulation forgets the address when the title releases it.

Any other reading is an item: its size, a layout, and where to read, with a copy's destination if the
title wants one. The title then records a copy of the texture's memory to that destination, whatever it
is. It wants one only when the pager's two windows are two; here they are at one address, so its test of
that is taken out and the rest of its choice stands. An item over a texture the card writes gets a block
of the layer's as its destination, and a plain layout, which the title makes from the item's own
description with the swizzle mode 0.

Source: observed — the title disassembled at the functions named in `crates/tempo-game/src/hooks.rs`
(`CopyBack`), and the runs below.
Used by: `apps/tempo/src/copyback.rs`, `tempo_gpu::copyback::buffers`.

Here too the layer had its own versions, of six functions, and the title's ran against them before they
went:

| What ran | Times | Different |
|---|---|---|
| a height query read | 826,708 | 0 |
| a query's target made | 32 | 0 |
| a target of the simulation made | 34 | 0 |
| a region map's view made | 16 | 0 |
| an item sized and given where to read | 11 | 0 |

No item over a texture the card writes came up by itself. One was asked for by hand, of a region map of
the ocean that has a buffer of its own: the title made it, recorded its copy, read it and freed it, and
its 65,536 texels were those of the map's buffer.

Source: measured 2026-12-28 — as above.
