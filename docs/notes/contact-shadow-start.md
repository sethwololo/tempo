# The lamps' contact shadows: a march that starts inside the wall where a pixel is wide

Why far walls lit by a lamp carry dark dashes that jump every frame at a low render resolution, and
what the layer changes. Programs are named by their hash (the first 16 hex digits of the BLAKE3 of
the container); code offsets are bytes into the program's GFX10 code as stored.

## The march

`CS_GenerateShadowMasks_Checkerboard_NoHair` (`5cf00dc39042edaf`), which writes the shadow mask of
the lamps ([shadow-checkerboard.md](shadow-checkerboard.md)), marches the depth image from the
pixel's point toward the lamp (0x66b0–0x71b8), for the short shadows a shadow map misses. The start
is pushed off the surface along its normal, so that the surface does not count as its own obstacle:

    start = point + normal * cb[0x104] * (0.5 + 0.5 * noise)

`cb[0x104]` was 0.004 (metres) in each frame read, and the noise is drawn anew every frame: a push of 2
to 4 mm at any distance and any render size. The same block holds the tangent of half the view's
height (byte 0x04), the image's width and height (0x44, 0x48) and their inverses (0x4c, 0x50).

A pixel's height at distance `d` is `2 * tan * d / height`. At 5 m, with the block's tangent of
0.466, that is 3.2 mm with 1440 lines, 4.3 mm with 1080 and 8.6 mm with 544 (1080p with DLSS on
performance). The depth image has one value a pixel, so on a wall seen at a slant the next pixel's
depth is off by about that much, and a push smaller than it leaves the wall in front of the march's first
steps. Which pixels fail is the noise's to say, so the dashes jump; an upscaler that takes them for
detail keeps them.

Source: observed and measured — 2026-12-26, GeForce RTX 4090, 1920x1080, DLSS on performance, a still
night scene with a wall lit by lamps; the constants read from the running title with
`TEMPO_DUMP_DRAW_BYTES`, `tempo shader-info --disasm` of the program. The number is the median jump of
a pixel between photographs 0.1 s apart, in levels of 255, over the wall:

| what ran | wall |
| --- | --- |
| the title's program | 1.39 |
| the shadow maps' bias raised by four half-texels | 1.40 |
| no shadow from the lamps' 2D maps; from their cube maps | 1.31; 1.38 |
| the mask's program ended at its start | 0.57 |
| the march alone skipped | 0.60 |
| the push at least 1 pixel | 0.57, a few dashes left |
| the push at least 2 pixels | 0.54, none left |

Used by: `tempo_shader::emit::by_hash::CONTACT_SHADOWS`.

## What the layer changes

The push is the larger of the title's and of two pixels at the point's distance, before the same
draw. On by default; `TEMPO_CONTACT_SHADOWS=title` is the title's own. `208e39fafbdf639d` and
`b53dd5baea7ac7da` hold the same march in the same registers and get the same change. The same wall,
the same measure, with the title's push and with ours:

| 1920x1080 | the title's | ours |
| --- | --- | --- |
| DLSS on performance (544 lines) | 1.39 | 0.58 |
| DLAA (1080 lines) | 1.32 | 0.71 |
| the title's own upscaler (720 lines) | 0.59 | 0.51 |

Under DLAA the title's push shows as stripes that shimmer, under its own upscaler as a pattern of small
bricks; both are gone from the photographs with ours. The short shadows of a plant, a loudspeaker
and window frames in the same view are where they were.

Others that march alike are left as they are. With `rt_local_shadows=ultra` the mask is another
program's (`47608b6c13152cd1`), and the same wall is smooth without a change (0.62). `0a5ecfee6b79e13b`
(`..._HairOnly`) shades hair, which has no plane to stand in its own way. No run read so far
dispatched `bc76c37f9fa3672b`, `12b0005a30bc18a9`, `2889c21328c69e58`, `888af37a584acf98`,
`e6ac855a4cddb16d` or `eb9a057a81d18c42`.

Source: measured — 2026-12-26, as above, one run of each. Of the 19,050 programs of the local census,
the translation of these three alone changed (`tempo translate --record` before, `--against` after),
and the three pass the validator and make their pipelines on the card.
Used by: `tempo_shader::emit::by_hash::CONTACT_SHADOWS`.
