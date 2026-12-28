# Leaves in reflections: solid cards past some 48 m, and past a few leaves

Why trees stood in still water as solid cards, their leaves' texture not cut out, and what the layer
changes. Programs are named by their hash (the first 16 hex digits of the BLAKE3 of the container); code
offsets are bytes into the program's GFX10 code as stored.

## The test and its two limits

`CS_RaytraceVBuffer_RayBinning_ShaderBinning_Mixed_WithFar` (`6d7fe7745ab9c6d8`) traces the
reflections. Where a ray meets a triangle that is not opaque it finds the texture's coordinates at the
hit, samples the texture (0x1a30) and takes the hit if the alpha is 0.1 or more (0x1a54). It gets
there past two gates, and at either one the whole triangle is the hit, its texture unread:

1. **A count of leaves** (0x1398). The ray counts the hits it has gone through (`v26`) and stops testing
   at a most (`v19`), which the ray-tracing tier gives: 0 has the test off, and the high tier lowers
   it from 4 near the camera to 1 far off, by a distance of 50 m. For one kind of material (the low three bits of its record are 3) a single hit gone
   through adds the most itself (0x1a4c), so the second leaf of such a tree is always solid, whatever the
   tier says.
2. **Bit 23 of the instance's ID** (0x13c4–0x13cc). The title sets it on the instances near the camera.

The program has three walks, each with both gates. Five more programs of the family have the same
two: `41d9434155880e8a`, `08e50a381bf0a55d`, `0fa0a1fcb90a8d21` (one walk each), `381ef16494cc782d` and
`8e5d070d8d4793ea` (three each).

Source: observed — `tempo shader-info --disasm` of the programs; the tier's numbers read from the
running title.

The bit, from the instance descriptions of the main top level as the title writes them, in three places
(a swamp by day, a street in rain, a street at night; 4,890 to 5,794 instances, 146 to 269 with the
bit): 3 to 11 bottom levels a frame are named both with it and without it, and in each of them every
instance with the bit is nearer than every one without. In 53 frames the farthest with it stood
at 48.0 m and the nearest without at 48.4 m. Other bottom levels have it, or not, at any distance.

Source: observed — 2026-12-27, the descriptions copied at the title's build calls.

## Is it so on the console?

By the program, yes; no picture of the console was compared yet, and a player reports none of these cards
there (2026-12-28). One cause of ours was tried and ruled out: the order in which the card hands over the
triangles a ray meets. The count above only goes far enough if the near leaves come first, and a ray query
gives them in no order. A probe of its own, rays through a synthetic wood with the title's rule for the
count, on a GeForce RTX 4090: the triangles came out of order in 97.8 % of the rays and the first was not
the nearest in 28.8 %, none came twice, and yet as many rays ended on a card's empty part as when they are
taken nearest first:

| the most | nearest first | the card's order |
| --- | --- | --- |
| 1 | 36.3 % | 37.9 % |
| 2 | 22.1 % | 23.0 % |
| 3 | 13.4 % | 14.0 % |
| 4 | 8.0 % | 8.7 % |

Which code of the title sets the bit was not found.

Source: measured — 2026-12-28, the probe; the report is a player's, not checked.

## What the layer changes

By default both gates let every leaf through (`by_hash/reflected_leaves.rs`): the count's compare
becomes "the most is not 0", so a tier that has the test off keeps it off, and the bit is not looked at.
`TEMPO_RT_REFLECTION_LEAVES=title` puts the title's back.

In a swamp by day, looking over still water, the far trees' cards become branches with the second gate
open; the near bushes' stay solid with it alone, and with the tier's most raised to 64, and go when the
first is open too.

The milliseconds of a frame, one run each, 18 s a place:

| place | the reflections' trace, title's | both open | every tracing program, title's | both open |
| --- | --- | --- | --- | --- |
| swamp by day | 0.105 | 0.140 | 0.238 | 0.279 |
| street in rain | 0.102 | 0.098 | 0.225 | 0.216 |
| street at night | 0.110 | 0.106 | 0.255 | 0.248 |

So it costs about 0.04 ms where the water shows a wood, and nothing that can be told apart on a street.

Source: measured — 2026-12-27, GeForce RTX 4090, 3840x2160 with the title's upscaler, global
illumination at high, `TEMPO_CARD_TIMES`.

Not looked at: the leaves in ray-traced shadows and in the global illumination's rays, which are other
programs.
