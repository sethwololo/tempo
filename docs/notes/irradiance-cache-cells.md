# The title's irradiance cache: how long a cell lives, and why far reflections go dark

What the title's irradiance cache keeps for each of its cells, which programs keep a cell in
use, and why, at a wide view, what a reflection shows far away loses the sun for a second or so
every few seconds. Programs are named by their hash (the first 16 hex digits of the BLAKE3 of
the container); the names beside them are the ones the programs carry. Frame numbers are the
layer's count of presented frames.

## The cache is five levels of 32x32x32 cells, with a byte of activation and a byte of sun shadow each

The cache is a clipmap of five levels of 32x32x32 cells around the camera (163,840 cells; the
half-extents across are 16, 32, 64, 128 and 256 m). Each cell has, in buffers of one element a
cell:

- an activation byte: 0 for a cell not in use;
- an entry of a map, the probe the cell was given or -1 (the probes are a pool of 32,768);
- a sun-shadow byte: 255 for a cell not in use, 127 for one whose ray toward the sun was free,
  0 for one in shadow.

Every frame `CS_IrradianceCache_UpdateActivation` (`4fcf26015f70eecf`) writes each cell's
activation as the frame before's less one, not below 0, and
`CS_IrradianceCache_RegisterShadowTraceRequests` (`b2efa9e53e9aa087`) writes 255 in the
sun-shadow byte of a cell whose activation is 0.

Source: observed — 2026-12-20, the buffers the two programs bind copied back from the card each
frame over 1,573 and 881 frames of the world (probes of this tree, not kept), and the programs'
console code as `tempo shader-info --disasm` lists it.

## A mark is 64, so a cell lives 64 frames after the last program that marked it

The programs that mark a cell store 64 in its activation byte: the reflections' trace
(`CS_RaytraceVBuffer_RayBinning_ShaderBinning_Mixed_WithFar`, `6d7fe7745ab9c6d8`), the primary
gather (`3592426e3e9142d8`), the light mixer's (`741447eb077ae6d3`), the screen probes'
(`f22a76fcb967ee59`) and the cache's own probe gather
(`CS_IrradianceCache_GatherVBuffer_WithFar`, `b58eb3ca6ee46427`). A cell nothing marks again
counts down from 64 to 0 and is given up: its sun-shadow byte goes back to 255 and its probe to
the pool.

The reflections' trace marks one cell a hit: of the eight cells around the hit, the one most
toward the ray's origin. Over 300 frames it marked 145 cells a frame of the finest level and 83
of the next, and almost none of the three coarser ones (2.3, 0.5 and 0.3 a frame). The cache's
own gather marked 756, 905, 725, 721 and 512 a frame in the five levels: the cells far from the
camera are kept in use by the cache's own rays.

Source: measured — 2026-12-20, the activation buffer copied back before each program that
writes it, 300 frames (2100 to 2400) of a run standing on a high balcony over a beach, the
settings as the title has them at 2560x1440 with DLSS at quality.

## The cache comes back to a probe every 154 frames or so at a wide view, and 64 is not enough

The cache's scheduler (`CS_IrradianceCache_Schedule`, `29cb081b31c4db70`, run twice a frame for
two lists) takes 256 probes a frame for each list; probes just given are taken beyond that. In
the run above the pool was at its 32,768 probes within seconds of the world, with 34,000 cells
in use, and then held 30,500 to 31,500 probes with 15,000 to 17,000 waiting in each list: the
cache came back to a probe, and so marked the cells its rays reach, every 154 frames or so. A
cell of the fourth level that only those rays reach was marked at frames 2092, 2209, 2252,
2363, 2405 and 2517 (two probes, each every 154 frames): in use for 64 frames, given up for 50
to 90, in turns.

What the glass of a balcony door reflected of trees some 100 m away went dark and bright with
those cells: 65 to 145 frames with the sun, 8 to 85 without, in every run. The cells the
reflections' trace marked beside them (those toward the camera) were marked in 144 to 294 of 400
frames and never given up; the cells that went dark were the ones beyond. The resolve that
shades a reflection's hit picks its cell among the eight around the hit by its own rule, and
reads cells the trace did not mark.

Whether the console shows the same at this view is not known. Sixteen thousand probes are what
256 a frame come back to within 64 frames; this view holds twice that.

Not the cause, each checked by a run: the sun shadow's quality, the tree and imposter
qualities, DLSS and Ray Reconstruction, the rate of the reflections' rays, the layer's own
structure compaction and the driver's structure positions, the cache's inside-geometry check
(`efc24eb5fd16cf7a`) and its verify pass (`5a51983c7d66607b`); the cap on a walk's passes the
reflections' trace reads from its constants is 0xFFFF.

Source: measured — 2026-12-20, the same runs; the picture's series from bursts of 500 captured
frames, the mean brightness of the reflected tree's box.

## With the gather's marks at 255 the far reflections keep their sun

With the two marks of the cache's own gather stored as 255 (the value -1 in an 8-bit element)
and every other mark left at 64, the reflected trees kept the sun over two bursts of 500 frames
(1,000 frames; before, three dark stretches in each burst). The cells in use stayed 33,700
(34,000 at the most before), the pool at 32,768.

This is the default since 2026-12-27; `rt_cache_cells` at the game's own (`TEMPO_RT_CACHE_CELLS=title`)
puts the 64 back.

Source: measured — 2026-12-20, two runs of the same view with the marks changed, the first also
changing the reflections' trace's marks (not needed).
Used by: `tempo_shader::emit::by_hash` (`by_hash/long_cache_cells.rs`).
