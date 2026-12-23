# What a balcony's glass reflects: a wall copied from the screen, and light drawn from one cell

Why the glass of a balcony door shows a white shape beside the character's reflection, with grain
in it, and what changes with a hit's light taken whole. Programs are named by their hash (the first
16 hex digits of the BLAKE3 of the container); the names beside them are the ones the programs
carry. The build is the one this tree runs (1.0.2.1 for the Series X).

## A glass's hit is copied from the screen wherever it is on it, and a metal wall is wrong there

The reflections' trace (`CS_RaytraceVBuffer_RayBinning_ShaderBinning_Mixed_WithFar`,
`6d7fe7745ab9c6d8`) finds what a ray hits and, where the hit is a point the screen shows, takes the
screen's colour for it. The rest is shaded by the resolves (`CS_RaytracingResolve`, some 1,000
programs, one for each material). For an opaque surface a draw against a constant says how many hits
are copied; for glass and water all are.

The screen's colour of a wall is what the camera sees of it. A metal wall shows the camera a dark
corner and shows the glass, from its side, the sky: shaded for the ray it was some 20 times as
bright as copied. What the camera does not see of the wall, because the character stands before it,
is shaded and so comes out right, and white: a white shape like the character, beside the true
reflection.

With every hit from a glass shaded the wall is one brightness, and the character a dark shape before
it, at the place a mirror has it. Water keeps the copies.

Source: observed — 2026-12-22, the trace's listing (`tempo shader-info --disasm`), and the hits, the
rays and the colours of one frame copied back from the card; runs with glass's hits copied and
shaded, the character standing against the wall beside the glass.
Used by: `tempo_shader::emit::by_hash` (`by_hash/glass_hits.rs`).

## A hit takes its indirect light from one cell in eight, by a draw that hardly changes

A resolve finds the hit's place between the cells of the irradiance cache
([irradiance-cache-cells.md](irradiance-cache-cells.md)) and draws one of the eight around it: on
each axis the next cell where a number in [0, 1) is under the hit's place between the two. The
number is a PCG hash of the hit's position, or of its normal, and takes nothing of the frame. A
mirror ray's hit is where it was as soon as the upscaler's jitter comes round, and draws the same
cell again: where a bright cell is beside a dark one the wall is a pattern of dots that no average
over frames removes.

What else a resolve does with the cells:

- A cell that weighs less than 0.01 (empty, or not seen from the hit) gives nothing. A hit that drew
  one goes through a loop over the eight and takes the first that gives.
- A drawn cell behind the surface (the sum of its offsets from the hit times the normal is under 0)
  is left for one before it.
- A cell's sun-shadow byte can say that it does not know. The hit then takes another value for the
  sun, worked out after the loop.

Source: observed — 2026-12-22, the listings of `230256e20bfd61ab` and `d43289c11944a7a1` (the two
that shade the wall of the view below) and the pass's own search over the 310 resolves the views
ran, which finds the same look-up 1,072 times; runs with the draws fixed (the dots go, hard edges at
the cells stay).
Used by: `tempo_shader::emit::hit_cells`.

## The mean of the eight leaves a third of the grain

The `rt_hit_light` row (on by default; `TEMPO_RT_HIT_LIGHT=title` for the title's own light) shades
a glass's hits and sends every hit through the title's own loop to its end, summing what each cell
gives by its share. In the table, the grain of three bare patches of the reflected wall, as the
spread of a frame and that of the mean of 32 frames, over the light there; and the light itself in
the brightest part.

| A glass's hits shaded, and | Frame | Mean of 32 | Light |
|---|---|---|---|
| the title's draw (the mean of 6 frames, not 32) | 0.133, 0.128, 0.091 | 0.112, 0.109, 0.078 | – |
| the title's draw, its number spread over the frames | 0.124, 0.124, 0.084 | 0.071, 0.071, 0.051 | 0.119 |
| the mean of the cells | 0.040, 0.031, 0.030 | 0.035, 0.025, 0.024 | 0.122 |

Two things the mean must take from the title or the picture is another. With the value for the sun
left out where a cell does not know, the wall was half as bright (0.064). With the cells behind the
surface counted, a white disc stood where one of them was.

With Ray Reconstruction and DLAA the white shape beside the character is there with the title's light
and gone with the row at exact, as with DLSS. The cost is under what two runs differ by: over a flight
through a downtown at 3840x2160 a frame took 18.27 and 18.19 ms with the title's light, 18.51 and
18.21 ms with this row and `rt_light_history` on.

Source: measured — 2026-12-22, GeForce RTX 4090, 2560x1440, DLSS at quality, a scripted still camera
on the balcony at one hour, 32 frames in a row, one run each. The cost: VIrage 0.7.3, one zone,
the two settings in turns.
Used by: the `rt_hit_light` row.
