# The local lights' ray-traced shadows: a checkerboard that trades places every frame

How the title traces the shadows of its local lights (lamps and the like) at its own settings,
and what that looks like in front of an upscaler other than its own. Programs are named by their
hash (the first 16 hex digits of the BLAKE3 of the container); the names beside them are the ones
the programs carry. Code offsets are bytes into the program's GFX10 code as stored.

## Half the pixels are traced, the other half of each pair is given its neighbour's value

`CS_TraceShadowRays_Checkerboard` (`559d9f0184e15fe3`, wave32, groups of 4x8 threads) is given a
list of (8x8 tile, light) items; `CS_GenerateShadowMasks_Checkerboard_NoHair` (`5cf00dc39042edaf`,
wave32, 4x8) runs over the screen's tiles and writes the mask the lighting reads. In both, a thread
stands for two pixels of a row, and the one it traces is

    x = 2 * pair + ((row + frame) & 1)

where `frame` is a dword of the view's constants (byte 0x5f0) that counts frames: the tracer
takes the parity at 0x128 (`v_xor_b32 v4, s88, v1`), the mask at 0x88 (`v_add_nc_u32 v4, s0,
v17`). The tracer works out the pixel of the pair it did not trace from its four traced neighbours
(the rows above and below, and the pairs beside), weighted by how close their depth is (from
0x2920); it keeps both values, four bits each, in one texel of a block of its own for the tile
and light (written at 0x2ce4), blended with the pair's texel of a second image of such blocks
(read at 0x28d0). The mask writes both pixels of the pair (the stores at 0x7d84–0x7da0). The tracer also
uses the frame count as the seed of its noise (0xf1c). The mask holds the light's whole
shadowing: with `5cf00dc39042edaf`'s pipeline not made (`TEMPO_SKIP_PIPELINES`), the lamp's light
on the bed of the room next to the balcony is gone.

With `rt_local_shadows` at ultra the title classifies each tile for
a ray rate (`CS_RTConstantCostShadowsTileClassificationNormalCones`, `2620618869072a85`), traces
with `CS_TraceShadowRays_Eighth`, `_Quarter`, `_Half` and `_FullAdaptive`, and filters with
`CS_DenoiseShadowMaskPoissonDisc` and `CS_DenoiseShadowMaskLDS`, but its mask is still a
checkerboard (`CS_GenerateShadowMasksCheckerboard_SampleHairScreenSpace`, `47608b6c13152cd1`).
The title also has a pair that traces every pixel, `CS_TraceShadowRays_Fullres`
(`4e816e1ef600ddcf`) and `CS_GenerateShadowMasks_Raytraced` (`12b0005a30bc18a9`), which neither
the default nor ultra dispatches.

Source: observed — 2026-12-22, `tempo shader-info --disasm` of the census containers; the runs
rs147 (defaults), rs151 (`TEMPO_SKIP_PIPELINES=5cf00dc39042edaf`) and rs155 (`rt_local_shadows=ultra`
with `TEMPO_CARD_TIMES=1,TEMPO_CARD_MARKS=off,TEMPO_CARD_FIND=compute`: the programs each frame
dispatched), save at the balcony at sunset, 2560x1440, DLAA.
Used by: `tempo_shader::emit::by_hash::RT_LOCAL_SHADOW_DENOISERS` (what the mask's denoiser
works on).

## Under DLAA the penumbra keeps a grain the title's upscaler smooths away

On the bed, in the penumbra of the plant's leaves, DLAA shows a fine grain that the title's own
upscaler does not. It is in each frame, not between them: over a burst of eight frames the change
from one frame to the next is the same on the bed as on a plain wall beside it (rms 1.26 and 1.47
of 255 under DLAA; 0.96 and 1.06 under the title's), and its share at one pixel's period is the
same too. What differs is the burst's mean: its Laplacian is 8.2 on the bed and 5.4 on the wall
under DLAA, 3.2 and 2.9 under the title's upscaler. DLAA is sharper everywhere, and on the bed
by more. The grain is the lamp's shadow's, not the fabric's: in the folds the Laplacian is 13.9 %
of the mean brightness with the lamp's mask, 4.6 % with the mask's pipeline not made (the bed lit
by the rest of the scene alone) and 5.3 % under the title's upscaler; on the lit top of the bed
the three are alike (2.9, 4.4 and 2.3 %). Our dynamic depth bias is not the cause (the same with
`TEMPO_DYNAMIC_DEPTH_BIAS=0`), and nor is the ray rate: at ultra, with more rays and the stronger
denoisers above, the bed's Laplacian is 8.7 against 8.2.

Source: measured — 2026-12-22, GeForce RTX 4090, 2560x1440, the runs rs146 and rs147 (DLAA),
rs148 (the title's upscaler), rs150 (`rt_local_shadows=ultra`), rs151 (the mask's pipeline not
made), the bed at (2390, 960)–(2560, 1040) and the wall at
(2200, 560)–(2360, 640) of the first frames of the game's camera, eight-frame bursts.
Used by: nothing yet. The mask's march for contact shadows was found on 2026-12-26 to start inside
surfaces where a pixel is wide ([contact-shadow-start.md](contact-shadow-start.md)); whether this
grain was the same has not been measured.

## Ray Reconstruction given the mask without its denoiser draws stripes: a moiré

With Ray Reconstruction and the denoiser of the mask left out (`TEMPO_RR_SIGNALS=shadows`), the
same penumbra on the bed is crossed by wavy stripes a few pixels apart, which mostly stay where
they are (the high-passed crop of each frame of a burst correlates 0.63 to 0.95 with the first's):
a moiré of the mask's pattern (each pixel pair of a row holding one ray)
against what Ray Reconstruction makes of it. With the denoiser dispatched (Ray Reconstruction's
default here) there are none, and DLAA shows only the grain of the section above. The checkerboard
trading places is not the cause: with the frame left out of the parity in both programs, so that
the same pixels are traced every frame, the stripes are the same. That is what NVIDIA's guide for
Ray Reconstruction warns of when it asks for independent samples and names checkerboard rendering
among the things to avoid ([rt-signals.md](rt-signals.md)).

Source: observed — 2026-12-22, GeForce RTX 4090, 2560x1440, the runs rs144 (Ray Reconstruction,
`TEMPO_RR_SIGNALS=glass,shadows`, its reflections' switches), rs153 (`TEMPO_RR_SIGNALS=shadows`,
and the parity words replaced: 0x128 of the tracer by `v_mov_b32 v4, v1`, 0x88 of the mask by
`v_mov_b32 v4, v17`) and rs154 (Ray Reconstruction alone): the bed's crop in the first frames of
the game's camera, three times enlarged.
Used by: the `shadows` word of `TEMPO_RR_SIGNALS` (`tempo_gpu::rrsignal`), which the switch's row
warns of.
