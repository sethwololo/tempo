# The title's ray-traced signals and their denoisers

Which programs trace and filter each ray-traced signal of the title with its ray-tracing rows at
the title's own values, and what was seen of each when DLSS Ray Reconstruction was given the
signal with less of the title's filtering. The opaque reflections have a note of their own
([rt-reflection-denoiser.md](rt-reflection-denoiser.md)). Programs are named by their hash (the
first 16 hex digits of the BLAKE3 of the container); the names beside them are the ones the
programs carry.

## What runs each frame

With every ray-tracing row at the title's value, a frame of the world dispatches, among its 988
compute programs:

| Signal | Traced by | Filtered by |
|---|---|---|
| Opaque reflections | `6d7fe7745ab9c6d8` (`CS_RaytraceVBuffer_RayBinning_ShaderBinning_Mixed_WithFar`), then some 350 permutations of `CS_RaytracingResolve` that shade the hits | `63381c3250b287fa` (`CS_SpatialFilter_Std`), `71883e40620a567a` (`CS_TemporalResolve2_Opaque_FrameStatistics`) |
| Reflections in glass and other see-through surfaces | a pre-pass of their own, `d2b169b82f67ec5b` (`CS_RayPrePass_Alpha`) | `0b922bb75dab88ed` (`CS_SpatialFilterAlpha`), `5964b734c70b91eb` (`CS_VarianceFilterAlpha`), `34992f2b65a789a5` (`CS_TemporalResolve1_Alpha`) |
| Reflections in water | a pre-pass of their own, `11276d0c8bbe180a` (`CS_RayPrePass_Water_SSR`) | `9a33a94e28209a2f` (`CS_TemporalResolve2_Water`) |
| Light through see-through surfaces | | `559fb027c6d5b1db` (`CS_AlphaTransmissionDenoise`), `2c3592e9bbad543f` (`CS_AlphaTransmissionHistoryResolve`), two Gaussian blurs |
| Local lights' shadows | `559d9f0184e15fe3` (`CS_TraceShadowRays_Checkerboard`) | `0ea6fac38d096770` (`CS_DenoiseShadowMaskLDSPacked`) |
| Distant lights' shadows | `a1b20bc47e3c9597` (`CS_RTDistantShadowTrace32_Tiled`) | |
| Global illumination | `f22a76fcb967ee59` (screen probes), `f607780aa8e502d0` (the irradiance cache's shadow rays) | `34fb51b8a0312e82` (`CS_ScreenProbes_TemporalResolve_ReflectiveCaustics`), `8cb27ccf2d50c606`, `51b2cf55e244b3f5`, `24da8a76ee9d2bda` |

The card's time for them, in ms a frame at a 1920x1088 render: the reflections' trace 0.106, the
resolves 0.85 in all, the opaque temporal resolve 0.062, the glass's 0.058, the water's 0.018;
the local shadows' trace 0.011 and their denoiser 0.004; the screen probes' temporal resolve
0.131. The global illumination works in the space of its probes, not of the screen: there is no
per-pixel signal of it to hand to another denoiser.

With `rt_local_shadows` at medium or high (the title's value is low) the local shadows are
traced by tile at four rates, `96ccb14ef981fd85` (`_Eighth`, 0.104 ms), `0e64f14fae060d04`
(`_Quarter`), `002e93a6cc2aa355` (`_Half`), `dbdbf36298727135` (`_FullAdaptive`), and filtered
by `b1eb5db361c10621` (`CS_DenoiseShadowMaskPoissonDisc`, 0.115 ms) and `a7ea75e2653e54d1`
(`CS_DenoiseShadowMaskLDS`, 0.015 ms).

Source: measured — 2026-12-20, GeForce RTX 4090, 3840x2160 output, DLSS Performance with Ray
Reconstruction, standing on a balcony by a glass door at sunset, the card's time by program
(`TEMPO_CARD_TIMES=1`, `TEMPO_CARD_MARKS=off`, `TEMPO_CARD_FIND=compute`), averaged over 17
five-second lines; the same with `rt_local_shadows = high`. Which programs belong to which
signal: their names, and larp-frontier `docs/rt-denoisers.md` (GPL-3.0-or-later).
Used by: `tempo_shader::emit::by_hash::rr_signal_of`.

## The glass's temporal resolve blends its history as the opaque one does

The translation of `34992f2b65a789a5` holds one maximum with the constant 0.25 as an operand,
whose result is a factor of exactly three multiply-adds of the form
`(history - current) * weight + current`: the shape of the opaque resolve's blend
([rt-reflection-denoiser.md](rt-reflection-denoiser.md)). The pass that caps the opaque
resolve's history weight finds the same three places in it, on a host of 32-lane waves and of
64-lane waves, and the capped program validates.

The water's resolve, `9a33a94e28209a2f`, is another program: no maximum with 0.25, its only
multiply-adds of that form have the constant 0.5 for a weight, it reads two textures some 96
and 86 times each (wide filters of its own) and stores four texels a thread. The pass changes
nothing in it.

Source: observed — 2026-12-20, `tempo translate <program> --rr-variant --list --validate` at
both wave sizes ("3 places changed" for the glass's, "0 places changed" for the water's), and
the DXIL emitted for the water's resolve, disassembled (`dxc -dumpbin`).
Used by: `tempo_shader::emit::by_hash::rr_variant_of`.

## Ray Reconstruction given the glass's reflections with their history capped

With the glass resolve's history weight held to 0.9 while Ray Reconstruction denoises, a glass
door standing still looks as it does with the title's own weight: no bright points, the same
grain, the same change from frame to frame. The outline of a figure reflected in the door was
ragged in one burst with the title's weight, taken while the figure moved, and smooth in the
others of both: too little to tell the two apart in motion.

| Glass door, a pane clear of what moves | Change between frames | Grain |
|---|---|---|
| The title's weight (two runs) | 1.02, 0.98; 1.02, 1.02 | 2.38, 2.36; 2.43, 2.43 |
| Weight held to 0.9 | 1.06, 1.11 | 2.28, 2.26 |

Source: measured — 2026-12-20, the same card and settings, two bursts of eight presented
frames a run with the game's camera still: the standard deviation over the burst of each
pixel's luma (of 255), averaged over the pane, and the mean absolute Laplacian of the burst's
median. A flat wall beside it gives 0.88 and 2.23 in every run (the title's film grain).
The outline: the frames side by side. In motion it is not measured.
Used by: the `rr_glass` row (`tempo_game::settings`), off by default.

## The local shadows' denoisers work in place, and little shows without them

With the dispatches of `0ea6fac38d096770` left out (and at high, of `b1eb5db361c10621` and
`a7ea75e2653e54d1`) the frame is whole: the shadow mask the lighting reads is the one the
denoiser would have filtered. In the scenes tried nothing else changed either, by eye or by
number: at the title's level the local shadows' rays are a hundredth of a millisecond of the
frame, and a wall at high, and at night the room behind the glass lit by its lamps, give the
same deviation and grain as with the denoisers (the wall 0.87 and 2.21 to 2.24 either way, the
room 0.93 to 1.03 and 4.22 to 4.25). Where a lamp's penumbra fills part of the screen (the bed
of the room next to the balcony at sunset, reached on 2026-12-22), Ray Reconstruction given the
mask without its denoiser draws stripes across it, and with the denoiser it does not
([shadow-checkerboard.md](shadow-checkerboard.md)).

Source: measured — 2026-12-20, the same card and settings: the balcony at sunset with
`rt_local_shadows` at the title's value and at high, and at night (the room behind the glass
lit by its lamps) at the title's value; `TEMPO_RR_SIGNALS=shadows` against none.
Used by: `tempo_gpu::rrsignal` (`TEMPO_RR_SIGNALS=shadows`, an experiment's switch; no row).

## What Ray Reconstruction asks of a signal

NVIDIA's integration guide for DLSS Ray Reconstruction asks for the noisy signal at the render
size, says the model "assumes independent samples" from pixel to pixel and frame to frame, and
names checkerboard rendering, screen-space dithering and sampling patterns shared between
pixels as things to avoid; it adds that less noise in the input helps, and that a simple
temporal accumulation in front of it is acceptable where the signal is too sparse. The title's
reflections are one ray to a 2x2 quad and its local shadows a checkerboard at the title's
level: both are what the guide advises against, which is why a part of the title's own history
is kept in front of Ray Reconstruction rather than none.

Source: public — NVIDIA, "DLSS Ray Reconstruction Integration Guide" (github.com/NVIDIA/DLSS,
`doc/`), sections 3.4.5 and 3.5.
Used by: `tempo_shader::emit::by_hash::rr_variant_of` (the history weight kept at 0.9).
