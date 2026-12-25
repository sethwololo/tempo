# The title's software occlusion

Offsets are of the one build whose table is in `tempo_game::hooks` (executable BLAKE3
`b99f876b74d4a77f…`).

## A thousand small meshes a frame are drawn by the processor into a depth buffer of 256 by 144

Source: observed 2026-12-25, in the title's running code and by calling it beside ours. Each frame the
title takes simple meshes that stand for walls and large objects, sets their triangles up
(`<exe>+0x4de9760`), and draws them into a depth buffer cut into 12 tiles of 64 by 48 samples
(`<exe>+0x52836e0` for triangles of at most four cells a side, a cell being 2 by 2 samples, and
`<exe>+0x5283bf0` for the others). It keeps the nearest depth of each sample, and leaves out of the
frame what lies behind. Worker threads do it, each with a block of its own for the triangles.

A record is 64 bytes: three edges and a plane of depth, as the coefficients of x, of y and the
constant, and the triangle's box. A tile's list holds triangle numbers: the larger triangles from the
start up, the small from the end down. The reciprocals are the processor's 12-bit estimate refined by
two Newton steps, so the title's own results differ between makers of processors in their last bits;
ours start from the same instruction and give the same bits as the title's on the same processor.

By a hotel's pool a frame brings some 960 meshes with 92,000 triangles, of which about one in six is
drawn, and lists of some 10,000 small triangles and 7,400 larger ones; on a drive through the city
about a third of that.

Used by: `tempo::occlusion`

## With 512-bit vectors the same bits take about half the processor's time

Source: measured 2026-12-25 on a Ryzen 7 9800X3D (Zen 5), in play by a hotel's pool. The code was
written anew from a description of what the functions do, and is held to a plain version of that
description by its tests (`apps/tempo/src/occlusion/reference.rs`).

Against the title's functions: one call in 32 was given to both, on a copy of the same data, and
compared bit for bit. 56,524 meshes (5.1 million triangles), 8,943 lists of small triangles and
11,784 of larger ones, through two scenes: no difference. The other calls went to one or the other at
random, in cycles of the processor's clock:

| | The title's | With 512-bit vectors |
|---|---|---|
| Mesh, a triangle | 84 | 40 |
| Small triangles, each | 83 | 56 |
| Larger triangles, each | 345 | 217 |

That is about 1.1 ms of processor time a frame there, of the 2 ms the three take. It is spread over the
title's worker threads, so the frame itself gains about a tenth of it: by turns in one run with 12
logical processors, -0.22 ms (-0.52 to 0.00), which does not stand clear of the noise.

Alone and with the same few meshes over and over, the mesh function takes 11 cycles a triangle. In play
two threads share a core, and its 512-bit units.

Not measured: Zen 4, which does a 512-bit operation in two halves, and Intel's processors with AVX-512.

Used by: `tempo::occlusion`
