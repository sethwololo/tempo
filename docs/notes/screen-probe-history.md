# The title's screen probes: noise that repeats every 32 frames, and a history of 16

Why walls in indirect light pulse with DLSS and DLAA and less with the title's own temporal
upscaler, and what a longer history of the global illumination changes. Places are offsets in the
image (`<exe>+0x…`) of the build this tree runs (1.0.2.1 for the Series X, BLAKE3 `b99f876b…`);
programs are named by their hash, as in [irradiance-cache-cells.md](irradiance-cache-cells.md).

## The probes draw their rays from a frame number that wraps at 32

The function at `<exe>+0x22A3B0` steps a frame number and wraps it with a mask, `mov edx, 1Fh` at
`<exe>+0x22A4A0` (0xFFFF where a flag at `<exe>+0x52053D0` is set). It reaches the screen probes'
programs as the word at +0x28 of a block of 544 bytes of constants, which the resolve below, the
final gather, the ray binning and the spatial filters all read. A second one, `mov edx, 3Fh` at
`<exe>+0x22AF90`, wraps at 64 and is the reflections'.

What is left of the noise in the picture is a wave of exactly 32 frames, with DLAA and with the
title's own upscaler alike. With the mask changed the wave is gone or has the new period; with the
reflections' mask changed nothing happens to it.

Source: observed — 2026-12-22, the two functions disassembled, the constants of the frame's compute
programs copied back over frames in a row, and runs with either mask changed (experiments, not
kept).
Used by: `tempo_gpu::upscale::jitter_phases`.

## The probes' temporal resolve averages 16 frames at most, so a third of the wave passes

`CS_ScreenProbes_TemporalResolve_ReflectiveCaustics` (`34fb51b8a0312e82`, the one of its family the
title runs here) mixes a frame into its history by `1 / n`. `n` is the least of 16 times how far
the history is trusted, a count kept with the probe in four bits (0 to 15, one added), and two
limits of its constants (+0x84 and +0x88, both 16). A mean that forgets by 1/16 a frame passes 31 %
of a wave of 32 frames; by 1/32, 16 %.

The global illumination hands DLAA and the title's upscaler the same noise: over still balconies the
90th block in a hundred varied as much in the final gather (18.3 % and 18.8 %), in this resolve (3.76 % and
3.80 %) and in the scene's colour before the upscaler (1.88 % and 1.84 %). The title's upscaler
smooths what is slower than its jitter; DLAA keeps it.

Source: observed — 2026-12-22, the program's listing (`tempo shader-info --disasm`) and its
constants copied back; measured — the same day, the textures of six frames in a row copied back in
two runs of the same view, one with each upscaler.
Used by: `tempo_shader::emit::by_hash` (`by_hash/light_history.rs`).

## In a corner the history is cut to 4 to 7 frames, by an openness that is noise there

How far the resolve trusts its history is a product: how far the depth and the normal of the
history's four samples are the pixel's, and two factors made of the point's openness. The final
gather hands the openness over in three bits (how much of the half-space round the point is free, 0
to 7) and the history keeps two of them. One factor falls with the openness itself; the other,
`v25` at +0x1094 of the code, with how far the frame's openness is from the history's.

In a corner, a balcony's niche for one, the frame's openness is noise: it steps by one or two from
frame to frame, and each step cuts the history. Over a hotel's facade seen from the beach the count
kept beside the history was 15 on the sand and on bare walls, 7 on average on the facade and 4 to 6
at the bottom of the niches, and there the probes' wave of 32 frames came through whole: stains
that move and white dots, at every scale of DLSS.

Each row is a run with factors left out; how much a block of 4 pixels of the still facade varies in
64 frames, in % of its light (the median block, the 90th and the 99th in a hundred), and the
pixels a frame that jump by a fifth of their light.

| DLSS at quality | Varies by | Jump |
|---|---|---|
| the title's | 3.14, 8.30, 21.39 | 645 |
| 16 frames, only the change of openness left out | 1.96, 4.35, 9.31 | 37 |
| 32 frames, nothing left out | 2.36, 6.39, 16.78 | 449 |
| 32 frames, only the change of openness left in | 2.26, 5.69, 17.04 | 402 |
| 32 frames, only the change of openness left out | 1.25, 2.71, 5.20 | 55 |
| 32 frames, both factors of the openness left out | 1.14, 2.61, 4.74 | 32 |
| 32 frames, no trust at all | 1.20, 2.64, 4.78 | 12 |
| the title's upscaler at 1/1, ultra global illumination | 0.89, 1.78, 3.10 | 10 |

So the layer leaves out the change of openness by default, with the title's 16 frames, and with 32
where `rt_light_history` is `long` (`TEMPO_RT_LIGHT_HISTORY=title` puts it back). With DLAA the same
facade goes from 3.42, 7.91, 19.41 (796) to 2.62, 5.84, 10.66 (284), and to 1.73, 3.81, 6.61 (263)
with 32 frames.

What the factor is for is light that lags where something moves away. With the character put against
a wall and taken away every 40 frames, what was left of the old shadow after 2, 8 and 16 frames was
0.80, 0.56 to 0.59 and 0.31 to 0.38 of it with the title's history, 0.74 to 0.84, 0.54 to 0.66 and
0.35 to 0.42 with 16 frames and the factor left out, and 0.77 to 0.79, 0.58 to 0.61 and 0.37 to 0.42
with 32: two or three frames more in both.

Source: observed — 2026-12-22, the program's listing, and the count and the openness copied back
over frames in a row; measured — 2026-12-22 and 23, GeForce RTX 4090, 2560x1440, a scripted still camera
on the beach at 18:00, one run each.
Used by: `tempo_shader::emit::by_hash` (`by_hash/corner_history.rs`).

## With 32 frames of history the wave halves, and the picture keeps its grain

The `rt_light_history` row (`TEMPO_RT_LIGHT_HISTORY=long`) makes a full history 32 frames. In the
table, how much a flat 16-pixel block varies in periods of 24 to 40 frames, in % of its light, the
median block and the 90th in a hundred; and the grain that stays in the mean of 64 frames, the 90th
in a hundred.

| | The title's 16 | 32 | Grain, the title's | Grain, 32 |
|---|---|---|---|---|
| DLAA | 0.35 (1.45) | 0.28 (0.67) | 5.5 | 5.7 |
| DLAA, at night | 0.37 (1.19) | 0.19 (0.62) | 5.7 | 5.7 |
| DLAA and Ray Reconstruction, ultra global illumination | 0.42 (0.80) | 0.18 (0.40), 0.30 (0.44) | 5.9 | 7.7, 7.6 |
| The title's upscaler, its render scale at 1/1 | 0.19 (0.66) | – | 6.2 | – |

What it costs is time: with the clock jumping between 18:00 and 22:00 every 90 frames or so, the
shaded walls had settled some 40 frames after a jump with the title's history and were still moving
at the next jump with 32. At 60 frames a second 32 frames last what 16 do at the console's 30. The
default stays 16.

With 32 frames DLSS is as steady as the title's own upscaler. Over a street at 22:00 lit by neon
signs, seen from above, the same measure for blocks of 4 pixels, the 90th in a hundred, each block's
median over the four bursts (so what passes by in one of them does not count), and beside it what
the periods next to the wave have (64 and 21 frames), which is not the probes':

| | DLSS, 16 | DLSS, 32 | The title's upscaler, 16 |
|---|---|---|---|
| A bare wall | 0.87 (0.28) | 0.43 (0.17) | 0.62 (0.27) |
| A canopy over a door | 1.18 (0.28) | 0.55 (0.17) | 0.60 (0.16) |
| A sign's panel lit by its own neon | 5.19 (1.37) | 3.66 (0.97) | 2.97 (0.95) |

Tried and left out:

- 64 and 80 frames. The wave falls to a quarter, but the light does not settle within the 90
  frames of a jump, and at the ultra tier with Ray Reconstruction single points stay on the walls.
- The frame number wrapped at 8, in step with DLAA's jitter. The wave is gone (0.05, 0.12) with no
  delay, but only eight sets of rays are ever drawn: where a small bright light lights a wall they
  stay as a pattern of dots (grain 7.1). At 16 with 32 frames of history, half of that pattern.

At the ultra tier dark stains stay on edges in shade with every upscaler, history and wrap: another
matter, not looked into.

Source: measured — 2026-12-22, GeForce RTX 4090, 2560x1440, a scripted still camera on a hotel's
facade at 18:00 and at 22:00, four bursts of 64 frames in a row a run, one run each (two where
two values stand); the neon signs, 2026-12-26, the same card and output, DLSS at quality and the
title's upscaler at 2/3, screen effects off, one run each.
Used by: the `rt_light_history` row.

## The probes' places are drawn by chance, and that is most of the wave

Each frame a probe stands on another pixel of its tile of 32x32 pixels. `CS_ScreenProbes_ActivateProbes`
(`b538852f58c99307`) places the tile's first probe and `CS_ScreenProbes_ActivateRays`
(`39f0e9aeb156a61c`) the up to three more a tile may have, both the same way: the tile's middle, plus
half a tile times +0x60 of the probes' constants (1.0, written as a constant at `<exe>+0x356724E`)
times a point of the R2 sequence, `fract(0.5 + n * (0.7549, 0.5698)) * 2 - 1`. Points of R2 with `n`
in a row cover the tile evenly, but `n` is the low six bits of a hash of the tile, the probe's slot
and the frame's number (0 to 31), so from frame to frame the places are plain chance. The history
averages 16 of them, and how the light differs over a tile goes into the mean as noise.

The rays are not what is missing. A probe traces 16 to 88 rays, 96 with the reflective caustics;
the least is an i32 at `<exe>+0x6B4DCE4` (16), read every frame. At 96 the rays traced double and the
probes' programs take 0.12 ms more of an RTX 4090 at a render of 2560x1440, and the wave does not move.

So the layer leaves the frame out of the hash and adds it to what comes out, 0 to 15: each probe
starts at a place of its own and takes 16 places of the sequence in order, over and over. The light's
mean stays (blocks of 8 pixels differ from the title's by 1.3 %, the median one; two runs of the
title's by 0.6 %), and so does the grain that stands still. `TEMPO_RT_LIGHT_HISTORY=title` puts the
title's places back.

How much blocks of 16 pixels vary in periods of 24 to 40 frames, in % of their light, the 90th in a
hundred, over the street of neon signs at 22:00, DLSS at quality, 16 frames of history:

| | A bare wall | A canopy over a door | A sign's panel lit by its own neon |
|---|---|---|---|
| High, the title's places | 0.62 | 0.89 | 3.66 |
| High, 96 rays a probe at least | 0.59, 0.66 | 0.81, 0.96 | 3.69, 3.83 |
| High, every probe in its tile's middle | 0.39, 0.41 | 0.35, 0.35 | 1.52, 1.52 |
| High, in order, 32 places | 0.44 | 0.70 | 3.47 |
| High, in order, 16 places | 0.30 | 0.43 | 1.49 |
| High, in order, 8 places | 0.43 | 0.41 | 2.20 |
| High, in order, 16 places, always four probes a tile | 0.27 | 0.43 | 1.27 |
| High+, the title's places | 1.20 | 1.22 | 12.25 |
| High+, in order, 16 places | 0.62 | 1.03 | 6.15 |
| Ultra, the title's places | 1.12 | 1.12 | 21.27 |
| Ultra, in order, 16 places | 1.06, 0.75 | 0.72, 0.68 | 6.22, 5.29 |

With the title's own upscaler the same three go from 0.62, 0.60 and 2.97 to 0.13, 0.15 and 0.48.

Tried and left out:

- Every probe in its tile's middle. As steady, but the light is wrong where a tile's middle does not
  stand for it: stains of 5 % (the median block) to 40 % on walls and signs, which would swim as the
  camera moves.
- 32 places, the frame's number as it comes. What is left repeats in 32 frames, the period the mean
  lets through.
- 96 rays a probe on top of the 16 places: no change at high+ nor at ultra.

Source: observed — 2026-12-27, the two programs' listings (`tempo shader-info --disasm`), the function
at `<exe>+0x3566BE0` that fills the constants disassembled, both values written in the running title;
measured — the same day, GeForce RTX 4090, output 2560x1440, a scripted still camera, screen effects
off, four bursts of 64 frames a run, one run each (two where two values stand).
Used by: `tempo_shader::emit::by_hash` (`by_hash/probe_places.rs`).

## A pixel with no history has one probe's light, so it takes the mean of those around

`34fb51b8a0312e82` gives a pixel with no history the frame's light as it is, which is one probe's, and
mixes the next frames in by `1 / n`: after a cut, or behind someone who walks, the indirect light is
as grainy as its probes are few until some 8 frames are in it.

Until the history has 8 frames, the layer puts in the place of the frame's light the mean of 16
pixels around, up to 6 away and in pairs opposite each other, each pair where the pixel's depth is
halfway between theirs (its plane, however it leans). It does so for the diffuse light, in the space
the history is in (the square root of what is above 1), and for what rough surfaces reflect, under the
title's own curve and without the pixels that are black, which had no sample. From 8 frames on the
light is the title's own.

In a kitchen in shade, after a cut, how much the walls vary from one visit to the next at the same
frame (of 255; fine: under 8 pixels, blotches: 8 and more), DLSS at performance: at the first frame
the fine noise goes from 0.74 to 0.46 and the blotches from 0.48 to 0.39, with this and the
reflections' (`docs/notes/rt-reflection-denoiser.md`) both on, and both stay lower at every age
measured, to 23 frames.

Source: observed — 2026-12-23, the program's listing (`tempo shader-info --disasm`); measured — the same
day, GeForce RTX 4090, 2560x1440, a scripted camera that cuts between two views every 24 frames, one
run each way.
Used by: `tempo_shader::emit::young_light` (`TEMPO_RT_YOUNG_LIGHT=title` puts the title's back).
