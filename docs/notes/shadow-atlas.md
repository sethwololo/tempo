# The atlas of the lights' ray-traced shadows

With `rt_local_shadows` at medium or above the title keeps the shadows of the lights near the
camera in an atlas of one byte a pixel, which nine compute programs write and the lighting reads.
The console's own modes leave the row off, so on the console this path never runs.

Offsets are into each program's code; programs are named by the first 16 digits of their container's
hash, and by the name they carry where they carry one.

## The atlas's writers keep the root of the light's share, under the frames gathered

Source: observed — the code of the nine programs, disassembled with `tempo shader-info --disasm`.
Used by: `tempo_shader::emit::by_hash::CODE`

A writer stores `min(frames, 3) << 6 | round(63 sqrt(share))`: the share is the part of the light
that reaches the pixel, 0 to 1, and the frames are those the pixel has gathered. A reader among the
same programs takes the frames as `byte >> 6` and the share as the square of `(byte & 63) / 63`.

| Program | Name | Reads | Stores |
| --- | --- | --- | --- |
| `96ccb14ef981fd85` | CS_TraceShadowRays_Eighth | 8, first at 0x8abc | 4, first at 0xcf40 |
| `0e64f14fae060d04` | CS_TraceShadowRays_Quarter | 4 | 4 |
| `002e93a6cc2aa355` | CS_TraceShadowRays_Half | 2 | 2 |
| `07c93bfb77fecebb` | CS_TraceShadowRays_Full | 1 | 1 |
| `dbdbf36298727135` | CS_TraceShadowRays_FullAdaptive | 2 | 2 |
| `b1eb5db361c10621` | CS_DenoiseShadowMaskPoissonDisc | 9 | 2 |
| `c07823591d4c66c0` | a second build of that filter | 9 | 2 |
| `e6ac855a4cddb16d` | the screen's own shadows, a checkerboard | none | 2, share alone |
| `eb9a057a81d18c42` | the screen's own shadows, every pixel | none | 1, share alone |

## The lighting reads the same byte as the share itself

Source: observed — the same way, in `1cd9bc634417a981` (TL_PS_*) at 0x2ab0.
Used by: `tempo_shader::emit::by_hash::CODE`

The lighting multiplies the byte by 1/255 and lights the pixel by that, with no square and no mask
of the frames. A pixel in full shadow with 3 frames gathered, 0xC0, is so lit at 0.75; one that has
just come into view, 0x00, is black. Where the filter works in tiles, the frames differ from a tile
to the next and the shadow shows them as blocks (seen in play on 2026-12-24, in a room lit by lamps,
with the row at ultra).

At the row's default the atlas has 4 bits a pixel, and its writer (`559d9f0184e15fe3` at 0x2cb0)
stores `floor(15 share + 0.5)`: the share with no root, which is what the lighting expects.

## The filter stores the sum of nine shares

Source: observed — `b1eb5db361c10621` at 0x2418, `c07823591d4c66c0` at 0x23e0.
Used by: `tempo_shader::emit::by_hash::CODE`

The two builds of the filter add the pixel's share and eight around it and store the sum, clamped to
1, with no division by nine: one pixel in nine in the light is enough to light the middle one whole.

## What tempo changes

The nine programs keep `round(63 share) << 2 | min(frames, 3)`, all of them together: reads, stores
and the filter's mean. The lighting, which is not changed, then reads `byte / 255` within 3/255 of
the share, whatever the frames. The entries are patches of a few words applied when the program is
translated; `crates/tempo-shader/tests/shadow_atlas.rs` checks that the nine agree.

VODKA found the defect and the bits' order (efcd2ae, larp's issue #2806), and the filter's missing
mean (951bb66, after Zedjones, #4057). Their fix keeps the root of the share, and so differs from
this one in the half shadow.
