# The jitter the title gives its FidelityFX upscaler

What DLSS, XeSS and FSR are told of the sub-pixel offset of each frame. Places are offsets in the
image (`<exe>+0x…`) of the build this tree runs (1.0.2.1 for the Series X, BLAKE3 `b99f876b…`).

## The offsets are the title's own sequence, over the number of phases the layer answers

The function at `<exe>+0x28EF560` makes a frame's offset. A byte of the upscaler's object (`+0x149`)
is 1 as the title runs, and then the offset is the R2 sequence of the phase `n` (the fractional
parts of `0.75488 n` and `0.56984 n`), and FidelityFX's jitter query is never made; with the byte at
0 it would be. The phase is a frame counter modulo the count at `+0x10C`, which the reset asks for
with the phase count query: the layer's answer, `8 (output / render)^2`, 8 phases with DLAA and 32
with DLSS Performance. The title's own upscaler has a function of its own (`<exe>+0x6E30D0`, one of
three sequences).

Source: observed — 2026-12-21, the two functions disassembled; the offset of every dispatch of two
runs logged, a period of 8 with DLAA and of 32 with Performance.
Used by: `tempo_gpu::dlss::query`.

## The sequence repeats in step with the reflections' four phases, and undoing that changes nothing

The ray-traced reflections trace another pixel of a quad each frame, four frames a round
([rt-reflection-denoiser.md](rt-reflection-denoiser.md)). Both counts are multiples of four, and
four steps of the sequence move the offset 0.02 pixels across, so each pixel of a quad is traced
at nearly one place of its width: the four pixels' mean offsets are up to 0.755 pixels apart.

That is not what makes the reflections grainy. With the branch at `<exe>+0x28EF582` taken always, so
that the title makes the query, and a sequence answered whose four pixels each cover the whole
pixel (steps of 0.3854 and 0.7213, four times the phases), the reflection in a glass door is the
same picture: the same dots on thin lines, and pixels that move by more than 5 of 255 from 1.11 %
to 1.60 % of the screen with DLAA, 2.34 % to 2.82 % with Performance, 0.74 % to 0.73 % with DLAA
and one reflection ray a pixel. The title's sequence stays.

Source: measured — 2026-12-21, GeForce RTX 4090, 3840x2160 output, the start of VIrage 0.7.3's
jason-house zone (the camera still), eight frames in a row, one run each.
Used by: nothing; kept so that it is not tried again.
