# The title's HDR output

What the title does with an HDR display, and which of its own settings shape its HDR picture.
The layer's side (the swap chain's colour space, the planes, the panels) is in
`tempo_gpu::hdr`. Addresses are offsets in the title's image; the settings block is the one of
`tempo_game::settings` (0x6F8 bytes, its graphics part at +0x460).

## The title asks whether the display is in HDR once, as it starts, and a frame reset does not ask again

The title calls `XDisplayTryEnableHdrMode` six times, all in the first four seconds of a run.
One call uses the answer: at +0x5a38971, in the set-up of an object that holds what the display
can do, with a pointer to the three luminances. On `Enabled` it sets bit 2 of the flags at
+0x268 of that object, keeps the luminances at +0x274 and lists three formats for the display's
modes in place of one (R8G8B8A8 alone; with HDR also R10G10B10A2 and R16G16B16A16F). The other
five calls (+0x2481d68, before the display's modes are listed) pass no pointer and do not read
the result.

A frame reset raised two minutes into a run made no further call, and the title's back buffer
stayed R10G10B10A2 in the HDR10 colour space. So the answer says what the display can do, for
the whole run: HDR output cannot be turned on or off while the title runs, and the `hdr` row is
taken at the start.

Source: observed — 2026-12-18, a build that logged the return addresses of each call and raised
the title's frame reset 95 s into a run (Windows' HDR on, display peak 1400 nits); the two call
sites disassembled. The function and its result: `docs/notes/game-runtime.md`.
Used by: `tempo_game::settings` (the `hdr` row is given at the launch),
`tempo_hle::modules::display`.

## Three numbers of the graphics settings shape the HDR picture, and a change of one is taken at once

In the settings block, as unsigned 32-bit numbers:

| Offset | What | Title's own value | In a run on a 1400-nit display |
|---|---|---|---|
| +0x474 | brightness, 0 to 100 | 50 | 25 |
| +0x484 | peak, in nits | 1000 | 1400 |
| +0x488 | black level, 0 to 100 | 50 | 15 |

The first two applies of a run carry the title's own values; the third, about two seconds in,
carries the second column's, the peak being the display's maximum as the layer answered it.

Each was changed while the title ran, through the settings manager's set, and the frame the
layer presents was captured (PQ code values, decoded to nits; a night street, 3840x2160, the
other two numbers as in the last column):

| Changed to | Darkest | Median | 99.9th percentile | Brightest |
|---|---|---|---|---|
| (none: 25, 1400, 15) | 0.0012 | 0.22 | 222 | 585 |
| brightness 0 | 0.0015 | 0.08 | 100 | 313 |
| brightness 50 | 0.0008 | 0.60 | 527 | 1311 |
| brightness 100 | 0.0008 | 1.21 | 876 | 1468 |
| peak 400 | 0.0010 | 0.31 | 153 | 247 |
| black level 0 | 0 | 0.19 | 221 | 585 |
| black level 50 | 0.037 | 0.30 | 215 | 586 |
| black level 100 | 0.48 | 0.84 | 213 | 585 |

None of the three raises the manager's restart flag: the change is in the picture within the
next frames, with no frame reset. The block has more numbers beside them (+0x470, 1; +0x478,
600; +0x47c, 1000; +0x480, 0 then 1 at the third apply). Setting +0x470 to 0 raises the restart
flag and a frame reset follows, with no change in the picture; setting +0x480 to 0 changes
nothing seen.

Source: observed — 2026-12-18, a build that changed one field of the manager's current block at
set times and handed the copy to the manager's set; frames captured as 16-bit PNGs of the PQ
codes (`tempo_gpu::capture`) and read with a script (2 % of each border left out; SMPTE ST 2084
decode, BT.2020 luminance). GeForce RTX 4090, Windows' HDR on, display 1400 nits. The lead to
the four offsets: larp-more-better (`crates/larp-hle/src/native_settings/rows.rs`,
GPL-3.0-or-later) takes the title's own HDR rows out of its menu by the fields they are bound
to (+0x470, +0x474, +0x484, +0x488).
Used by: `tempo_game::settings` (`hdr_brightness`, `hdr_peak`, `hdr_black_level`).

## At the start the three numbers do not always reach the picture until one of them changes

In four of six runs the frames of the world, before anything was changed, were not the picture
of the block's values (25, 1400, 15): no black level (darkest 0), the brightest at 630 nits and
the median near 0.37 nit, against 585 and 0.22 in the other two runs and in every run once one
of the three numbers had been set. A run with the rows set to brightness 50, peak 1000 and
black level 0 gave those same figures (darkest 0, median 0.35, brightest 630), so the picture
of the four runs is the title's own brightness and peak with no black level: the values of the
third apply had not reached it. Setting +0x480 or +0x470 did not bring them in; setting the
brightness, the peak or the black level did, all three at once.

So the layer hands the manager the brightness one off and, a frame later, back, once the title
presents in HDR10:

| Runs | Darkest, nits | Brightest, nits | Runs with the block's values in the picture |
|---|---|---|---|
| six, as the title starts | 0 or 0.0012 | 630 or 585 | 2 of 6 |
| three, with the brightness handed over again | 0.0012 | 585 to 586 | 3 of 3 |

Source: observed — the runs of the entry above (their first captured frames of the world), and
2026-12-18, three more runs of the same scene with the hand-over, each logging the three values
it gave (25, 1400, 15), and one with the three rows set.
Used by: `tempo_hle::settings` (`hdr_again`).

## The HDR picture is tone mapped through a table baked every frame, and brightness is a gain given after it

Under HDR a compute program of the title's
(`CS_BakeACESWithGamutCompressTonemapOnlyLUT_QuasiLogShaper`, hash `9cf35ba02ea589f6`) writes a
3D table of 64 x 64 x 64 cells of 16-bit floats, once every frame (more than 4,096 dispatches in
a run that presented 4,914 frames, its loading screens among them). A cell's coordinates are the scene colour through the shaper
`u = 0.4183773 + log2((c + 0.00310498) / 0.18) / 14` (the origin's, `tempo_gpu::tonemap`), and
it holds the tone-mapped colour in AP1 primaries, in nits.

The pixel program that puts the result on the output (`PS_BlitHDRACES`, hash
`76cf21306691cd0c`) does not read the table: it reads the tone-mapped scene from a 2D texture
and, before the PQ encoding (a multiply by 1/10000), does this to each channel `c`, with five
floats of a constant buffer of 160 bytes in its table (rows of four floats, row and column
from 0):

| Float | At | With brightness 25, peak 1400, black level 15 |
|---|---|---|
| peak, nits | row 5, column 1 | 1400 |
| where the shoulder starts, as a share of the peak | row 5, column 3 | 0.9 |
| the shoulder's rate | row 6, column 0 | 0.5 |
| pivot `p` | row 7, column 2 | 0.002 |
| first factor `a` | row 8, column 3 | 1.0 |
| second factor `g` | row 9, column 1 | 0.451166 |

`c' = g * (a * c - p) + p`, then, on the luminance `l` of `c'` (AP1 weights), a shoulder: with
`k` the peak times the share, `l` stays below `k` and becomes
`k + (l - k) / (1 + rate * (l - k) / (peak - k))` above it, each channel scaled alike. The same
buffer holds 221 next to the peak (row 0 and row 5, column 0).

So the title's HDR brightness is a gain after the table: 0.451 at 25, and about none at 50,
where the title's own frame peaked at 1,311 nits against 585 at 25 (the entry above:
585 / 1,311 = 0.446).
The table is baked up to the peak whatever the brightness, so with the brightness under 50 the
title's highlights end below the peak, at the peak times the gain; and the black level is the
pivot (a floor of `p * (1 - g)`: 0.0011 nit here, 0.0012 measured).

A bake of the layer's written over the table right after the title's (RenoDRT, the
`hdr_tonemap` row), same scene, brightness 25, peak 1400, in nits by share of the frame's pixels:

| Table | 10% | 50% | 90% | 99% | 99.9% | Brightest |
|---|---|---|---|---|---|---|
| the title's | 0.0095 | 0.195 | 7.53 | 26.5 | 217 | 586 |
| the origin's bake: mid grey at a tenth of a 203-nit paper white | 0.0020 | 0.089 | 5.46 | 18.4 | 156 | 565 |
| mid grey at the title's own (read from its table) | 0.0023 | 0.105 | 7.98 | 22.8 | 193 | 580 |
| the same, the title's table below mid grey, and up to the peak over the gain | 0.0093 | 0.194 | 7.99 | 27.2 | 257 | 1,190 |

Source: observed — 2026-12-18, RTX 4090, 4K, DLSS at performance, the night street, display
peak 1400 nits: a build that counted the dispatches and printed the blit's constant buffers at
its draws; the layer's translation of the blit disassembled (`dxc -dumpbin`); frames captured as
10-bit PQ and measured. The shaper and the units of the table: LarpCity's
`crates/larp-gpu/src/renodx.rs` (pull request #4702); a bake that takes them so meets the
title's picture in the mid tones (the table's third row).
Used by: `tempo_gpu::tonemap`, `tempo_gpu::draw` (`tonemap_gain`).

## A cell of the table can be rewritten from the table itself, so the scene is graded under either tone mapper

The table's coordinate is the scene colour through the shaper (the entry above), so the title's
tone-mapped value for any scene colour is one sample of its table. A bake that, for each cell,
grades the cell's scene colour and writes what the copy of the title's table holds for the graded
colour grades the picture before the tone mapper, the title's or the layer's, with no change to
a program of the title's.

Same scene and settings as the entry above, in nits by share of the frame's pixels, and the
mean saturation of the pixels above 1 nit:

| Bake | 10% | 50% | 90% | 99% | 99.9% | Brightest | Saturation |
|---|---|---|---|---|---|---|---|
| none (the title's) | 0.0095 | 0.195 | 7.53 | 26.5 | 217 | 586 | |
| the title's tone mapper, shadows 1.5 | 0.072 | 0.73 | 9.13 | 27.4 | 222 | 585 | 0.883 |
| RenoDRT | 0.0093 | 0.194 | 7.99 | 27.2 | 257 | 1,190 | 0.909 |
| RenoDRT, saturation 0 | 0.0089 | 0.153 | 8.83 | 25.2 | 244 | 1,195 | 0.007 |

Shadows at 1.5 lift what is under mid grey and leave the title's highlights where they were;
saturation at 0 leaves a grey picture of the same light.

Source: observed — 2026-12-18, RTX 4090, 4K, DLSS at performance, the night street, display
peak 1400 nits, brightness 25: frames captured as 10-bit PQ and measured. The dials' maths:
hdr-larp (sov87), `src/build_renodx_shader.py`.
Used by: `tempo_gpu::tonemap` (`Dial`, the bake's `grade` and `vanilla_at`).

## In HDR the final composite writes nits into a float target, and PQ comes only at the blit

With the HDR output on, the target of the title's final composite (`PS_Composite` and its
variants) is `R11G11B10_FLOAT`, not the 8-bit target of SDR, and holds what the blit of the entry
above reads: nits, in the primaries of the tone-map table. PQ is the blit's alone. A pass on the
composite's target that takes its values for a coded picture (0 to 1) therefore does next to
nothing in HDR: the luma sharpening, at 1.0 with its clamp of 0.035, and
vibrance at 0.5 left the frame as it was, and do their work once each colour is coded against the
paper white first (`(c / 203)^(1/2.2)`) and taken back after.

Same scene and settings as the entries above, luma sharpening 1.0 and vibrance 0.5: the mean
absolute Laplacian of the frame's PQ luma, in 10-bit codes, and the median saturation of the
pixels above 1 nit.

| Picture pass | Laplacian | Saturation |
|---|---|---|
| off | 13.2 | 0.948 |
| on, maths on the nits as they are | 15.1 | 0.949 |
| on, coded against the paper white | 20.6 | 0.997 |

Source: observed — 2026-12-18, RTX 4090, 4K, DLSS at performance, the night street, display
peak 1400 nits: the format of the composite's target as the layer's pass logs it (26), frames
captured as 10-bit PQ and measured.

The pass has several filters since, chosen by the player. LumaSharpen is given each colour coded as
above. AMD's CAS and RCAS want a picture from 0 to 1 and leave alone what is brighter, so they are
given each colour as it is coded over the peak's; NVIDIA Image Scaling has a mode of its own for a
picture in nits, which takes 80 of them as 1.0.
Used by: `tempo_gpu::postfx` (`white_of`, `constants`), `tempo_gpu::sharpen` (`config`).

## Upscalers, sharpeners and frame generators leave the light as it is

One view held for each, a street under neon at night, 1920x1080 from a render at quality, changed while
the title ran: the light of the frames captured (10-bit PQ, in nits) and their sharpness (the mean absolute
Laplacian of the PQ luma, in codes), the median of the 3 to 6 frames of each step.

| Step | Median | 99.9 % | Brightest | Sharpness |
|---|---|---|---|---|
| DLSS, no sharpener (at the start; after the sharpeners; after the upscalers) | 0.84; 0.97; 0.84 | 879; 881; 885 | 955 | 41.4; 42.0; 41.7 |
| NVIDIA Image Scaling | 0.87 | 936 | 1,022 | 56.2 |
| CAS | 0.90 | 891 | 965 | 47.6 |
| RCAS | 0.94 | 885 | 984 | 47.6 |
| LumaSharpen | 0.94 | 913 | 972 | 51.8 |
| XeSS, no sharpener | 0.95 | 908 | 956 | 34.3 |
| FSR | 0.88 | 837 | 956 | 37.9 |
| the title's upscaler | 0.72 | 619 | 955 | 32.4 |
| DLSS, frame generation by DLSS | 0.83; 0.85 | 884; 885 | 957 | 41.0; 41.4 |
| the same by FSR | 0.82 | 882 | 955 | 41.0 |
| the same by MVFG | 0.82 | 885 | 955 | 41.4 |
| DLSS Ray Reconstruction | 0.94 | 911 | 955 | 37.3 |

With the native path on, the same schedule gave the same numbers, the sharpness within 1 of these.

(The median follows the scene: people and lights move in it, and it rose and fell by as much with nothing
changed.) 1.97 to 2.00 frames were shown for each of the title's with every generator, XeSS's in a run of
its own among them. The frames as
the display was given them, the generated ones among them, were recorded while the camera moved, for
DLSS's generator and FSR's: the light does not alternate between a frame of the title's and one
generated (0.4 % at most).

Source: observed — 2026-12-26, RTX 4090, Windows' HDR on, the display's peak 1400 nits: two runs of the
same schedule and two of a drive.
Used by: `tempo_gpu::streamline::generation` (no HDR mark is given there), `tempo_gpu::sharpen`,
`tempo_gpu::upscale`.
