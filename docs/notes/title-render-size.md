# The size the title renders at with its own upscaler

What decides the render size while the title's own temporal upscaler is the one (upscaler `off` in
the settings), in the build this tree runs (1.0.2.1 for the Series X, BLAKE3 `b99f876b…`). Places are
offsets in the image (`<exe>+0x…`).

## The title makes a render size of its scaling mode, then puts its upscaler's over it

The function that sets the sizes (`<exe>+0x1DE4030`, called by the frame reset's callback at
`+0x26192A0`) reads the settings' scaling mode (`+0x594` in the settings block), looks up its
numerator and denominator (`+0x3E3FBF0`: 1/2, 2/3, 3/4, 4/5, 5/6, 7/8, 9/10, 11/12, 14/15 and 29/30
for modes 1 to 10, five above 1 for 11 to 15; 1/1 for 0) and writes the output size times that as
the render size. The next call (`+0x7E92F0`) asks the upscaler picked for its own two sizes and
writes them to the same place. The title's pick is always an upscaler (6, its own, or 7,
FidelityFX), so the size made of the mode is never the one used.

For the title's own upscaler the two sizes come from two ratios in its object:

| Field | Written at each reset (`+0x28F1E70`) | Size |
|---|---|---|
| `+0x90` | 0.6667, a constant | the render size, held between 0.2 and 1 of the output (`+0x7E9440`) |
| `+0x94` | the larger of `+0x90` and 0.6667, or 1 on a Series S (`+0x1FB4300`) | what the upscaler gives (`+0x7E9380`) |

So on a Series X with an output of 3840x2160 the title renders at 2560x1440 at every scaling mode,
and its upscaler gives 2560x1440 as well: it smooths edges over time and makes no pixels, and the
picture is brought to 3840x2160 after it. In the title's settings the mode is 0 (1/1) as they come.

Nothing else reads the two ratios: the rest of the title takes the two sizes from the globals they
are written to. The scaling mode is in the list of fields whose change makes the title reset the
frame (`+0x22448C0`), but writing 0 over its 0 is no change, so the layer asks for the reset itself.

Source: observed — 2026-12-21, the functions named, disassembled; the sizes the two entries were
asked for and gave, logged by the layer (`render size` in the log) at an output of 3840x2160.
Used by: `tempo_game::hooks::UpscalerMode`, `tempo_gpu::dlss::ask_own_scale`.

## The title's own upscaler works at other ratios, up to the output's size

With the render size's entry giving another part of the output, and the upscaled size's the larger
of that and the title's own, the title makes its targets at those sizes and the picture is right,
from the start and changed while it runs. At an output of 3840x2160:

| Part | Renders at | Its upscaler gives | fps | Frame, mean (ms) |
|---|---|---|---|---|
| the title's own | 2560x1440 | 2560x1440 | 62.1 | 16.10 |
| 1/1 | 3840x2160 | 3840x2160 | 44.3 | 22.58 |
| 1/2 | 1920x1088 | 2560x1440 | 67.7 | 14.76 |

Both sides are kept on the 16-pixel grid DLSS's sizes are kept on (1/2 of 2160 lines is 1088, and
1/1 of 1080 lines is 1072).

A change to or from a 3840x2160 render while the title runs brings the log's error of a window of
title memory made over a buffer the GPU owns (`tempo_gpu::regions`), with this scale and with
DLSS's DLAA alike (10 and 6 of them in two runs, 5 in one); none between 2560x1440 and 1920x1088.
Nothing was seen in the picture.

Source: measured — 2026-12-21, GeForce RTX 4090, VIrage 0.7.3's jason-house zone, one run of each
part; the changes made in the F10 menu, two and three a run.
Used by: `tempo_gpu::dlss::own_render_size`.
