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
| +0x20, +0x24, +0x28 (i32): the opaque, see-through and water reflections traced at half the render size each way | 1, 1, 1 | 1, 1, 1 | 1, 1, 1 | 0, 0, 0 |
| +0x2C, +0x30, +0x38 (i32) | 2, 2, 4 | 2, 2, 4 | 2, 2, 4 | 16, 16, 16 |
| +0x40 (i32) | 12 | 24 | 24 | 32 |
| +0x60 (four f32) | 0.5, 1, 0.5, 0.5 | 0.5, 1, 0.5, 0.5 | 1, 2, 1, 1 | 1, 1, 1, 1 |
| +0x70 | 0.25, 0.75, … | 0.25, 0.75, … | 0.5, 0.75, … | 1, 1, 1, 1 |
| +0x80, +0x90, +0xA0: the angles over which the same three get their rays, `e0, e1` | 0.5, 1, … | 0.75, 1, … | 0, 0.25, … | 1, 1, 1, 1 |
| +0xB0, +0xB4, +0xB8 (f32): the same three's budget of rays | 1, 1, 1 | 1, 1, 1 | 1, 1, 1 | 1, 1, 1 |
| +0xF0 (i32) | 16 | 16 | 16 | 32 |

Source: observed — 2026-12-20, the running title's memory read at those places (a read of the
process this tree started), with the settings as the title has them and with
`global_illumination_quality = ultra`. Where the table and the tier are, and what the probes'
fields and the vectors are: larp-frontier `crates/larp-hle/src/rtultra.rs` (GPL-3.0-or-later),
after sov87's larp-rt-ultra 2.0.0. The budgets, and whose each of the fields at +0x20, +0x80 and
+0xB0 is: 2026-12-21, the code that copies them to the reflections' constants, and the targets of
a frame dumped with one signal's fields changed at a time.
Used by: `tempo_game::hooks::RtTiers`, `tempo_hle::rtrays`.

## The three fields at +0x20 make the reflections' trace full size, at any tier

With the fields at +0x20, +0x24 and +0x28 of the medium tier's row made 0 before the title runs,
and nothing else changed, the reflections' trace (`6d7fe7745ab9c6d8`) costs what it costs at the
ultra tier, 0.151 ms a frame against 0.106, and the programs that shade its hits 1.02 ms against
0.85: the trace has a texel a pixel of the render size where the title's own has one to a 2x2
quad. How many of the texels get a ray is another matter (the next section). The tier stays 1:
the global illumination's programs cost what they did.

Source: measured — 2026-12-20, GeForce RTX 4090, 3840x2160 output, DLSS Performance (1920x1088
render) with Ray Reconstruction, a balcony by a glass door, the card's time by program
(`TEMPO_CARD_TIMES=1`, `TEMPO_CARD_MARKS=off`, `TEMPO_CARD_FIND=compute`) over 17 five-second
lines, the fields written in the running process right after it was mapped.
Used by: `tempo_hle::rtrays` (`rt_reflection_rays = full`).

## Two limits leave texels of the trace without a ray, and on glass they leave out three of four

After each signal's pre-pass (`d2b169b82f67ec5b`, `CS_RayPrePass_Alpha`, for glass), the pass
`03e3e26783a5799b` (`CS_RayBudgeting_Cull_RayBinning`) gives each texel of the trace a level from
0 (one texel of each 2x2 block has a ray) to 3 (all have), the lesser of two:

- the signal's budget: the tier's field at +0xB0 on (1.0 everywhere), held under a ceiling from
  the title's data (`<exe>+0xAB4A580`, `+0xAB4A584`, `+0xAB4A588`, written again each frame): 1.0
  for the opaque reflections and water, **0.2 for glass**, which is level 0;
- the angle: `3 * saturate((x - e0) / (e1 - e0))` with the tier's range at +0x80 on, where `x` is
  0 for a surface seen head-on and 1 for one seen along. The medium tier's `[0.75, 1]` thins
  whatever is not seen nearly along.

A texel left out carries a bit of its own (29) in the ray word; all ones is a texel with nothing
to reflect. After the trace, `09a73f5bcb3ee2e8` fills the ones left out: with the upscale switch
at 0 with the colour of the traced neighbour nearest in depth, with 1 with nothing. The texel
traced is the same in every block of the screen and another in another frame. So:

| | Texels of the trace with a ray, glass | Pixels to a ray, glass | Pixels to a ray, opaque |
|---|---|---|---|
| The title's own, medium tier | 25 % | 16 | 5.9 |
| Full size alone (the fields at +0x20 made 0) | 25 %, copied to the other three | 4 | – |
| Half size, both limits lifted (`quarter`) | 100 % | 4 | 4 |
| Full size, both limits lifted (`full`) | 100 % | 1 | 1 |

Lifting one of the two changes nothing on glass: the other still holds.

Source: observed and measured — 2026-12-21, GeForce RTX 4090, 3840x2160 render and output, DLSS's
DLAA (preset K) without Ray Reconstruction, the start of VIrage 0.7.3's jason-house zone (a glass
door that fills the screen, the camera still): every target of one frame dumped (diagnostics
build, `TEMPO_CAPTURE`) a configuration, the ray words' bits and the texels equal to a neighbour
counted; the two programs' translations, disassembled (`dxc -dumpbin`); the ceilings read in the
running process, and the three instructions that take the lesser (`<exe>+0x358EDBE`,
`+0x358EE59`, `+0x358EEE8`).
Used by: `tempo_game::hooks::RtTiers::ceilings`, `tempo_hle::rtrays` (`EVERY_ANGLE`), the
`rt_reflection_rays` row (`tempo_game::settings`).

## With both limits lifted, half size is steadier and more whole on glass than full size

One frame of either trace has a chain-link fence seen in glass as dots: the wires are thinner
than a texel. What the picture shows is what the title's resolve makes of the frames. The
half-size one (`34992f2b65a789a5`), given a ray to every texel, brings the fence out whole. The
full-size one (`1069ceb574bc92ca`), with no neighbour blur before it, leaves the fence dotted and
the reflected edges jagged, with four times the rays; what in it makes the difference was not
followed. Of a glass door that fills the screen, the camera still:

| `rt_reflection_rays` | Render 2560x1440: moving pixels | the fence's p99 | DLAA at 3840x2160: moving pixels | the fence's p99 |
|---|---|---|---|---|
| the title's own | 0.10 % | 3.35 | 1.21 % | 10.67 |
| `quarter` | 0.06 % | 1.40 | 0.18 % | 4.28 |
| `full` | 0.02 % | 1.60 | 0.23 % (as `quarter`) | 3.86 |

A moving pixel is one whose standard deviation over eight frames in a row passes 5 of 255; the
p99 is that deviation's 99th percentile in the part of the screen with the fence.

Over VIrage's reference track the frame takes 16.65 ms at the title's own rate, 16.60 at
`quarter` (every zone's range of runs crosses the title's) and 18.43 at `full`; the zone over
open water loses the most at `full`, 75.2 to 57.3 frames a second.

Source: observed and measured — 2026-12-21, the same scene and card, 3840x2160 output, one run a
cell: the title's own upscaler at two thirds, and DLSS's DLAA (preset K) without Ray
Reconstruction; the traced colour of one frame dumped at both sizes. The frame times: VIrage
0.7.3, virage-reference, the title's default settings, no frame-rate cap, the median of each
zone's runs with nothing else loading the computer (four to six at the title's rate, two or three
at the others).
Used by: the `rt_reflection_rays` row's help, `README.md`.

## The title's programs lose rays of a trace past 5.6 million texels

The trace (`6d7fe7745ab9c6d8`) and the programs that shade its hits find a ray's three words at
`uint(3.0 * float(y * width + x))`, in 32-bit floats, which hold no odd number past 2^24. Past
2^24 / 3 = 5,592,405 texels neighbours share their words. With a trace of 3840x2160 and a ray to
every texel, every other column of the reflections is black from row 1456 down
(1456 * 3840 = 5,591,040); above it the picture is whole. 2560x1440, what the title renders at for a
3840x2160 output, is 3,686,400 texels and is under it. At full size without the limits lifted the
loss does not show: the texels left out are filled from the ones traced.

So `full` traces at full size only where the render size is under that, and as `quarter` over it,
at the reflections' reset, which follows a change of the render size.

A full-size trace also asks for more than 65,535 thread groups in some of its indirect dispatches
(246,304 of `f41afb810c1e29c6` at 3840x2160, 115,217 of `0873f80dd84a3c5c`, the shadows of what
the rays hit, at 2560x1440), more than D3D12 allows in one. The RTX 4090 runs them whole; the
layer gives them in parts while the reflections are at full size
(`tempo_gpu::indirect::reflections_at_full_size`), as it does the title's others
([d3d12-command-signatures.md](d3d12-command-signatures.md)).

Source: observed — 2026-12-21, the same scene and card: the picture and the targets dumped at
3840x2160, the row the black columns start at, the multiply in the programs' translations,
disassembled; the group counts from the diagnostics build's report.
Used by: `tempo_hle::rtrays` (`counted`), `tempo_gpu::indirect` (`OVER_FULL`).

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
tile arrays' shared entries twice with a full-rate trace; the next section shows the arrays
shared.
Used by: `tempo_hle::rtrays` (`make_finite`, `tearing_down`).

## Leaving the ultra tier while the title runs leaves its tile arrays shared and its probes' spacing

The reflections hold two pairs of tile arrays, three u64 each: buffers at `<exe>+0x876E640` and
`<exe>+0x876E680`, their views at `<exe>+0x876E660` and `<exe>+0x876E6A0`. At a half-size trace
the first and the second of a pair name different tiles. The reset that starts a full-size trace
copies the second array of each pair into the first and leaves the first's own tiles where they
are, neither freed nor used. The reset that starts a half-size trace makes the first array's
tiles again from what it holds, and keeps a tile that fits: given the second's, the first keeps
them. So after `global_illumination_quality` goes from `ultra` back to a lower tier while the
title runs, both arrays name the same tiles at the half size, and cars, lorries and shaded walls
are covered by a grid of light squares about 32 pixels apart (2560x1440 render) that stays until
the title is closed.

With the first arrays given back their own tiles at the reset's entry where they hold the
second's, the reset keeps them (the same six pointers stay after it) and the picture has no
squares, through two changes to `ultra` and back. The teardown frees both arrays of each pair:
given back the first's own there too, each tile is freed once.

A title that starts at the ultra tier (the row at `ultra` in the settings, as the "Beyond the
consoles" preset has it) has never made tiles of the first arrays' own: they were empty at its
first reset, a full-size one, which put the second's there. There is nothing to give back, and at
the first live change to a lower tier the squares come: on glass the reflection shows in one tile of
each 2x2 alone, and tiles with other parts of the scene float over the rest. Made empty at the
reset's entry, as they are at a start, the first arrays get tiles of their own from the reset.

The i32 at `<exe>+0x6B4DC88` holds 32 when the title starts; the ultra tier makes it 8, and
back at the medium tier it stays 8. The frame then keeps the cost of four of the global
illumination's programs that the medium tier does not run (`8cb27ccf2d50c606`,
`4078fdca31351a73`, `17e736204a05a105`, `cb6adcc6da2613ff`), about 2.3 ms a frame of the card's
time at 2560x1440, for as long as the title runs. Made 32 again at each reset's entry, after
`ultra` and back the frame takes what it took before (the card's frame 16.55 ms before, 16.6 to
16.7 after each of two returns) and none of the four runs.

Source: observed — 2026-12-21, GeForce RTX 4090, 2560x1440 render and output, the save's street
with the clock and the title stopped (a script of the VISE mod), the setting changed from the
F10 menu's code: the four arrays read from the running title at each state (a read of the
process this tree started) and the pictures; the reset's code read where it writes the first
arrays (`<exe>+0x1EECDF0` to `<exe>+0x1EECE96`); the title's whole data section read at each
state, and the card's time by program (`TEMPO_CARD_TIMES=1`, `TEMPO_CARD_MARKS=off`). That `<exe>+0x6B4DC88` is the probes' spacing
and only ever shrinks: larp-frontier `crates/larp-hle/src/rtultra.rs`.
The start at the ultra tier: 2026-12-24, the same card, 2560x1440 with DLSS quality and Ray
Reconstruction, a hotel's balcony by its glass door, a script's camera, `ultra` to `high` from the
F10 menu: the pictures before the change and after it, without and with the arrays emptied.
Used by: `tempo_hle::rtrays` (`own_tiles`, `RtTiers::least_spacing`).


## The high tier with its probes 16 pixels apart stands between it and ultra

The high tier's row has the medium's three fields for the screen probes (32, 4, 2.0): what it adds is
rays for the reflections. With its spacing alone made 16, four times the probes, the title runs whole
and the frame costs a third of what ultra adds. The `high+` choice of `global_illumination_quality`
does that. The title's field for the setting takes whole numbers, so `high+` gives it high's 2, and the
title finds no change between the two: the layer asks for its frame reset itself, and writes the row
as the reset begins. Going up and down through high, `high+`, ultra, `high+`, high and medium in one
run, each took its own frame rate again and the picture was whole.

| `global_illumination_quality` | The card's frame | Frames a second |
|---|---|---|
| medium, the title's own | 14.97 ms | 60.3 |
| high | 15.37 ms | 57.2 |
| `high+` | 16.74 ms | 51.3 |
| ultra | 19.56 ms | 47.0 |

What it costs besides is steadiness beside small bright sources. A sign's panel lit by its own neon
tubes gets more of their light (its green 81 of 255 against 69 at high), but few rays hit tubes so thin,
and the light comes in soft stains that move. How much a block of 4 pixels varies in 64 frames in a
row, the 90th block in a hundred, in % of its light, at periods of 16 frames and less, and in the wave
of 32 frames ([screen-probe-history.md](screen-probe-history.md)):

| | Panel, fast | Panel, wave | Bare wall, wave |
|---|---|---|---|
| medium | 4.6 | 5.2 | 0.87 |
| high | 4.0 | 4.6 | 0.80 |
| high, 16 apart | 29.5 | 15.3 | 1.25 |
| high, 16 apart, `rt_light_history = long` | 21.9 | 12.4 | 1.03 |

Ultra flickers there too, by another measure (photographs of the window, the panel's 90th pixel in a
hundred): 17.5 with the row's own fields and 16 apart, 15.5 with the medium's fields and 16 apart, 3.0
at medium.

Source: measured — 2026-12-27, GeForce RTX 4090, one run each. The costs: 3840x2160 with the title's
own upscaler (2560x1440 render), a street in the rain, `TEMPO_CARD_TIMES=1`. The flicker: 2560x1440,
DLSS Quality, a street of neon signs at 22:00 with the camera still.
Used by: `tempo_hle::rtrays` (`ask_tier`, `frame_resetting`), `tempo_game::settings::HIGH_PLUS`.
