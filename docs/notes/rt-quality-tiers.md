# The title's ray-tracing quality tiers and the reflections' ray rate

What the title's table of ray-tracing tiers holds in the build this tree runs (1.0.2.1 for the
Series X, BLAKE3 `b99f876b…`), which of it decides how many rays trace the reflections, and what
breaks at the ultra tier. Places are offsets in the image (`<exe>+0x…`).

## The table has four rows of 0x100 bytes, and the settings' global illumination picks one

At `<exe>+0x6B4D760` four rows of 0x100 bytes follow one another: the low, medium, high and
ultra tiers. An i32 at `<exe>+0x6B4DEF4` holds the row in use: 1 (medium) with the settings as
the title has them, 3 with `global_illumination_quality = ultra`.

| Field | low | medium | high | ultra |
|---|---|---|---|---|
| +0x00, +0x04 (i32), +0x0C (f32): the screen probes' spacing, a multiplier, a scale | 32, 2, 2.0 | 32, 4, 2.0 | 32, 4, 2.0 | 8, 1, 4.0 |
| +0x20, +0x24, +0x28 (i32) | 1, 1, 1 | 1, 1, 1 | 1, 1, 1 | 0, 0, 0 |
| +0x2C, +0x30, +0x38 (i32) | 2, 2, 4 | 2, 2, 4 | 2, 2, 4 | 16, 16, 16 |
| +0x40 (i32) | 12 | 24 | 24 | 32 |
| +0x60 (four f32) | 0.5, 1, 0.5, 0.5 | 0.5, 1, 0.5, 0.5 | 1, 2, 1, 1 | 1, 1, 1, 1 |
| +0x70 | 0.25, 0.75, … | 0.25, 0.75, … | 0.5, 0.75, … | 1, 1, 1, 1 |
| +0x80, +0x90, +0xA0 | 0.5, 1, … | 0.75, 1, … | 0, 0.25, … | 1, 1, 1, 1 |
| +0xF0 (i32) | 16 | 16 | 16 | 32 |

Source: observed — 2026-12-20, the running title's memory read at those places (a read of the
process this tree started), with the settings as the title has them and with
`global_illumination_quality = ultra`. Where the table and the tier are, and what the probes'
fields and the vectors are: larp-frontier `crates/larp-hle/src/rtultra.rs` (GPL-3.0-or-later),
after sov87's larp-rt-ultra 2.0.0.
Used by: `tempo_game::hooks::RtTiers`, `tempo_hle::rtrays`.

## The three fields at +0x20 are what makes the reflections full rate, at any tier

With the fields at +0x20, +0x24 and +0x28 of the medium tier's row made 0 before the title runs,
and nothing else changed, the reflections' trace (`6d7fe7745ab9c6d8`) costs what it costs at the
ultra tier, 0.151 ms a frame against 0.106, and the programs that shade its hits 1.02 ms against
0.85: one ray a pixel of the render size where the title's own is one to a 2x2 quad. The tier
stays 1: the global illumination's programs cost what they did.

Which of the three fields is which signal's (the opaque reflections, the see-through ones, the
water's) is not known: they were only changed together.

Source: measured — 2026-12-20, GeForce RTX 4090, 3840x2160 output, DLSS Performance (1920x1088
render) with Ray Reconstruction, a balcony by a glass door, the card's time by program
(`TEMPO_CARD_TIMES=1`, `TEMPO_CARD_MARKS=off`, `TEMPO_CARD_FIND=compute`) over 17 five-second
lines, the fields written in the running process right after it was mapped.
Used by: `tempo_hle::rtrays` (`rt_reflection_rays = full`).

## At the title's rate, glass gets one ray to sixteen pixels a frame

The pre-pass of the see-through surfaces' reflections (`d2b169b82f67ec5b`, `CS_RayPrePass_Alpha`)
runs over every texel of its half-size targets, but lets one texel of each 2x2 block trace and
writes all ones, "not traced", in the other three of its ray target. The texel is the same one in
every block of the screen and another in another frame. So a frame has one ray to a 4x4 block of
render pixels there, where the opaque reflections have most of their blocks whole (one ray to a
2x2 quad) and only some thinned; the glass's temporal resolve (`34992f2b65a789a5`) fills the rest
from the neighbours and the history. It is the program's own choice, not rays the layer loses.

With one ray a pixel (`rt_reflection_rays = full`), on a glass door that fills the screen, the
camera still, DLAA: the pixels whose value moves by more than 5 of 255 (standard deviation over
eight frames in a row) go from 1.11 % to 0.74 % of the screen, the 99th percentile of that
deviation from 5.26 to 4.31, and the reflected outlines are sharp where they were soft with a
pale rim. Thin things in the reflection (a chain-link fence, the line above a railing) stay
dotted at both rates; why is not known.

Source: observed and measured — 2026-12-21, GeForce RTX 4090, 3840x2160 render and output, DLSS's
DLAA (preset K) without Ray Reconstruction, the start of VIrage 0.7.3's jason-house zone: every
target of one frame dumped (diagnostics build, `TEMPO_CAPTURE`) in two runs, in which 0.95 of the
traced colour's texels in one place of the 2x2 blocks held a value and none in the other three;
the store of all ones in the program's translation, disassembled (`dxc -dumpbin`); one run a rate
for the numbers.
Used by: the `rt_reflection_rays` row (`tempo_game::settings`).

## A full-rate trace needs the reflections' upscale switch at 0, and the title sets it to 1

The byte at `<exe>+0x6B4DF58` is 1 when the title runs, and the title writes 1 into it again
after it was made 0 at the start. With 1 over a full-rate trace, at the ultra tier or with the
three fields made 0, every reflection is crossed by a grid of dark vertical lines with blue
points: the pass that brings a half-size trace up to the render size reads the full-size one as
if it were half-size. With the byte made 0 at the reflections' reset and again once a frame, the
grid is gone and other programs resolve the reflections: `4031c6c05fa7ec48`
(`CS_TemporalResolveOpaque_FrameStatistics`) and `1069ceb574bc92ca` (`CS_TemporalResolveAlpha`)
in place of `71883e40620a567a` and `34992f2b65a789a5`, and no neighbour blur
(`63381c3250b287fa`) before them.

The two bytes after the switch hold 1 as well and are left as they are: what they switch is
not known. At full rate with only the first at 0, a glass door from two metres, a glass
facade from across a courtyard and the sea from a balcony show no grid.

At full rate with the switch in step, on a pane of the glass door: the change between frames is
0.94 to 0.96 (of 255; its 99th percentile 2.4 to 2.7) against 1.02 to 1.05 (4.1 to 4.7) at the
title's rate, the grain the same; the card's time for the trace, the shading of its hits and
the resolves together goes from 1.09 to 1.24 ms. The frame time did not change (16.7 ms, the 60 fps cap, in both).

The two temporal resolves of the full-rate path blend their history by other means than the
half-rate ones (the opaque one's weight comes out of a select, the see-through one's straight
out of a constant buffer): the pass that caps the history for Ray Reconstruction
([rt-reflection-denoiser.md](rt-reflection-denoiser.md)) finds nothing in them, and the hit
distance taken at `71883e40620a567a`'s dispatch is not taken. At full rate Ray Reconstruction
is given the reflections as the title's own denoiser leaves them.

Source: observed and measured — 2026-12-20, the same runs: the picture with the fields at 0 and
the byte left to the title; the byte read back as 1 a minute later; the same with
`tempo_hle::rtrays` keeping it at 0; the DXIL emitted for the two resolves, disassembled
(`dxc -dumpbin`). That the switch chooses between the 2x upscaler and the trace used as it is,
and that it must follow the tier: larp-frontier `crates/larp-hle/src/rtultra.rs`, after
larp-rt-ultra 2.0.0.
Used by: `tempo_hle::rtrays` (`upscale_in_step`).

## The ultra tier's vectors give NaN

The ultra tier's row holds `[1, 1, 1, 1]` in the five vectors at +0x60 to +0xA0, and so do the
live copies the reflections' reset makes of them (`<exe>+0x6B4DF70` on, `<exe>+0x876E160` on).
The reflections' constants take `1 / (e1 - e0)` of each. With
`global_illumination_quality = ultra` and nothing else changed, walls lit by reflected light
turn purple in vertical bands and the reflections carry the grid above. With the vectors made
finite (the row's and the live copies, at the reset and once a frame) and the upscale switch in
step, the picture at the ultra tier is whole; the frame takes 19.7 ms where the medium tier's
is held at 16.7 by the 60 fps cap, most of it the screen probes at a spacing of 8 (their
filter, trace, evaluation and injection: 1.35 ms against 0.16).

Source: observed — 2026-12-20, the same card and scene: the picture, and the live copies read
from the running title. That the vectors are the cause, and the high tier's ranges as finite
values for them (`[1, 2]` and `[0, 0.25]`): larp-frontier `crates/larp-hle/src/rtultra.rs`,
after larp-rt-ultra 2.0.0. The same source says the reflections' teardown frees two of its
tile arrays' shared entries twice with a full-rate trace; not seen here (no run changed the
tier while it ran).
Used by: `tempo_hle::rtrays` (`make_finite`, `tearing_down`).
