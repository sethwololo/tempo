# The jitter the title gives its FidelityFX upscaler

What DLSS, XeSS and FSR are told of the sub-pixel offset of each frame. Places are offsets in the
image (`<exe>+0x…`) of the build this tree runs (1.0.2.1 for the Series X, BLAKE3 `b99f876b…`).

## The offsets are the title's own sequence, over the number of phases the layer answers

The function at `<exe>+0x28EF560` makes a frame's offset. A byte of the upscaler's object (`+0x149`)
is 1 as the title runs, and then the offset is the R2 sequence of the phase `n` (the fractional
parts of `0.75488 n` and `0.56984 n`), and FidelityFX's jitter query is never made; with the byte at
0 it would be. The phase is a frame counter modulo the count at `+0x10C`, which the reset asks for
with the phase count query: the layer's answer, `8 (output / render)^2` brought up to a count in
step with 32 frames (below), 8 phases with DLAA and 32 with DLSS Performance. The title's own
upscaler has a function of its own (`<exe>+0x6E30D0`, one of three sequences).

Source: observed — 2026-12-21, the two functions disassembled; the offset of every dispatch of two
runs logged, a period of 8 with DLAA and of 32 with Performance.
Used by: `tempo_gpu::upscale::query`.

## A count of phases out of step with the global illumination's 32 frames makes the light drift

The rays of the global illumination's screen probes repeat every 32 frames
([screen-probe-history.md](screen-probe-history.md)). With DLSS at quality the ratio asks for 18
phases, and the two together repeat only every 288 frames. Flat walls then vary in periods past 40
frames as well, which 16 or 32 phases halve while the wave of 32 frames stays:

| DLSS at quality | Periods past 40 frames | Periods of 24 to 40 |
|---|---|---|
| 18 phases | 0.20 (0.86) | 0.23 (1.07) |
| 16 phases | 0.10 (0.34) | 0.25 (1.01) |
| 32 phases | 0.12 (0.40) | 0.22 (1.17) |
| 32 phases, with 32 frames of history | 0.06 (0.18) | 0.13 (0.43) |

(In % of a flat block's light, the median block and the 90th in a hundred.) The layer answers the
ratio's count brought up to a power of two, or past 32 to a multiple of it: 8 with DLAA, 16 with
ultra quality, 32 from quality to performance, 96 with ultra performance. Never fewer than the
ratio asks for.

Source: measured — 2026-12-22, GeForce RTX 4090, 2560x1440, the view and the bursts of
[screen-probe-history.md](screen-probe-history.md), one run each.
Used by: `tempo_gpu::upscale::jitter_phases`.

## The sequence repeats in step with the reflections' four phases, and undoing that changes nothing

The ray-traced reflections trace another pixel of a quad each frame, four frames a round
([rt-reflection-denoiser.md](rt-reflection-denoiser.md)). Both counts are multiples of four, and
four steps of the sequence move the offset 0.02 pixels across, so each pixel of a quad is traced
at nearly one place of its width: the four pixels' mean offsets are up to 0.755 pixels apart.

That is not what makes the reflections grainy. With the branch at `<exe>+0x28EF582` taken always, so
that the title makes the query, and a sequence answered whose four pixels each cover the whole
pixel (steps of 0.3854 and 0.7213, four times the phases), the reflection in a glass door is the
same picture: the same dots on thin lines, and pixels that move by more than 5 of 255 from 1.11 %
to 1.60 % of the screen with DLAA, 2.34 % to 2.82 % with Performance, 0.74 % to 0.73 % with DLAA
and one reflection ray a pixel. The title's sequence stays.

Source: measured — 2026-12-21, GeForce RTX 4090, 3840x2160 output, the start of VIrage 0.7.3's
house zone (the camera still), eight frames in a row, one run each.
Used by: nothing; kept so that it is not tried again.

## The FidelityFX path differs from the title's own upscaler in three more places, and they are not the noise

The title keeps its pick (6, its own temporal upscaler; 7, FidelityFX) in a global that a getter
(`<exe>+0x5400190`) returns; nineteen places call it. Most only ask whether there is a temporal
upscaler at all (`<exe>+0x5400180`, a mode of 2 or more). Three tell 6 from 7:

| Place | What it does with the mode |
|---|---|
| `<exe>+0xAA1256` | `cmp eax, 7; sete`: the second of a pair of floats goes into a field (`+0xcc`) of a block it fills |
| `<exe>+0x1002FCB` | `cmp eax, 7; cmove`: a mask gains bit 2 |
| `<exe>+0x119AD44` | `cmp eax, 6; sete`: an effect's pass 10 under the title's own upscaler, 11 under FidelityFX |

With DLSS's DLAA answering FidelityFX, ray-traced shadows and reflections boil more than with the
title's own upscaler at the same render size. Patched so that all three take the side of the
title's own upscaler, the frame is whole and the boiling barely moves: the 99th percentile of the
per-pixel standard deviation over eight frames, on a still wall and metal frame of a balcony, is
1.80 to 1.93 with the patches, 1.87 to 2.50 without, and 1.54 to 1.58 with the title's own
upscaler. What smooths the noise is the title's upscaler itself.

Source: observed — 2026-12-22, the getter's callers and the three places disassembled; measured —
the same day, GeForce RTX 4090, 3840x2160 output, rendering at 3840x2160 in all three, the
balcony of the save the test runs load, four bursts of eight frames a run (the patches as an
experiment, not kept).
Used by: nothing; kept so that it is not tried again.

## The textures' mip bias is not the noise either

With DLSS's DLAA, the `manual_mip_bias` row at −1, −0.5, 0 (the title's) and 0.5 left the boiling
of the ray-traced shadows and reflections on metal as it was, by eye, in the same scenes.

Source: observed — 2026-12-22, the user, in play, switching the row from the in-game menu.
Used by: nothing; kept so that it is not tried again.

## Thin bright things flicker at 1080p with the jitter's own period

At night, at 1920x1080 output, what a player sees sparkle far away (letters of a sign, a lit
railing, neon tubes, bulbs in trees) are still things a pixel or two wide and far brighter than
what is behind them. With the camera still, their light varies with the periods of the jitter: 4,
8 and 2 frames with the title's own upscaler, 32 and 16 with DLSS (its count of phases above). It
is the temporal upscaler answering a sample that falls on the thing in one frame and beside it in
the next, and it grows as the rendering resolution falls:

| At 1920x1080 | A sign's letters: pixels that move by more than 8 of 255 a frame | A lit railing |
|---|---|---|
| The title's upscaler, rendering at 1280x720 (its own 2/3) | 5.2 % | 5.6 % |
| The title's upscaler, rendering at 1920x1080 (`scaling_mode` 1/1) | 2.0 % | 4.7 % |
| DLSS at quality | 1.3 % | 0.2 % |
| DLSS at performance | 1.2 % | 0.0 % |

It is not the lights' shadows (at their lowest, without rays), nor the textures' level bias (a
level blurrier), which leave the whole view as it was: 0.34 % and 0.32 % of its pixels move so,
0.36 % as the title runs. The global illumination at low makes it worse (2.22 %), by its own
noise. The `taa` row at off changes nothing here: the title's upscaler jitters and joins frames
all the same. Nothing of the layer's is wrong, so nothing changed: `scaling_mode` 1/1 is the row
for a player at 1080p without DLSS.

Source: measured, 2026-12-27, GeForce RTX 4090, one run each of four bursts of 64 frames in a row,
the median burst of each pixel, a night view of a street with neon signs.
Used by: nothing; kept so that it is not looked for again.

## FSR 3.1 leaves ragged edges on cars that cross the view, and its constants do not mend it

On a card with no FSR 4, FSR 3.1.6 runs. At 2560x1440 in Quality, a still camera beside a road at night, cars
that cross the view have ragged outlines, shadows in steps, and loose dark dots over what they have just
uncovered; what stands still is clean. DLSS in Quality with Ray Reconstruction, the same place and hour, has
none of it. So a picture that looks pixelated in motion with DLSS chosen is a sign that DLSS did not start and
FSR ran in its place.

FSR 3.1 takes two constants meant for bright dots in motion: the velocity factor (0 for "temporal stability of
bright pixels") and the accumulation a pixel just uncovered starts from (more for less flicker of white pixels
about swaying thin objects). Set to 0 and 0.333, from 1 and -0.333, the edges, shadows and dots were as before,
so they stay at AMD's values.

Source: observed — 2026-12-28, ten photos a setting; public:
https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK (`ffx_upscale.h`).
