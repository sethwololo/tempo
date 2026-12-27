# 16-bit mesh outputs, handed on two to a component

## A mesh draw costs an RTX 4090 more once its pixel program reads some forty components

Sixteen mesh groups of 128 vertices, a trivial pixel program, by the components the pixel program
reads (2,000 repetitions, the median of 10; one card, one driver):

| Components read | µs |
|---|---|
| 24 | 0.60 |
| 36 | 0.73 |
| 40 | 1.03 |
| 44 | 1.4 to 1.9 |
| 52 | 2.05 |

Outputs that are declared and not read cost nothing: the driver leaves them out. Declaring outputs
as `half` changes nothing either: the driver gives each a component. With 28 of 44 values packed in
pairs into `uint` components, and weighed by the pixel program, 1.41 µs became 0.69; with four groups
a draw, 0.21 became 0.16.

Source: measured, 2026-12-27, by a program that draws nothing but these.
Used by: `tempo_shader::emit::handed` (`FREE_COMPONENTS`, `SPARED`).

## The title packs them so, and the translation did not

Many of the title's mesh programs export 16-bit values in pairs, two to a component
([shader-metadata.md](shader-metadata.md): `fp16_mode`, `fp16_pack2`), and its pixel programs
interpolate each half. A D3D12 interpolated input is one component a value, so the usual translation
hands each on as a 32-bit float: a pedestrian's pixel program that reads 30 components on the console
reads 44 here, past the step above.

## What is done

A pair of a mesh and a pixel program is translated for one another where that is worth it
(`handed::worth_pairing`): the pixel program reads more than 36 components, and pairing spares at
least 4. Its 16-bit values travel as the console exports them, two to a `uint` component that nothing
interpolates, and the pixel program reads the three vertices' (`GetAttributeAtVertex`), makes each
half a float (`f16tof32`) and weighs them with `SV_Barycentrics` (P0 + i (P1 - P0) + j (P2 - P0)), of
the interpolation the input had. D3D12 interpolates a row of a signature one way, so a row is paired
whole or not at all. The usual translations are as they were: a program is translated again for the
pairs that need it, as those past the output limit are ([mesh-output-limit.md](mesh-output-limit.md)).

What a pixel gets is weighed in 32-bit floats from the vertices' 16-bit values, where the host's
interpolator did it before: it may differ in the last places.

Of the 9,050 pairs in the pipelines earlier runs made, 853 are translated so; all validate, and an RTX
4090 makes their pipelines.

In the title, 3840x2160 with the title's upscaler, two runs without and two with it, the card's time a
frame. The scenes are not the same from run to run (the crowd and the traffic are not), so each pair is
counted by its time a stretch of draws, over the same number of stretches:

| | Without | With |
|---|---|---|
| A crowded avenue at night, the 15 such pairs in all four runs | 0.739, 0.723 ms | 0.464, 0.544 ms |
| the same, the 232 other pairs in all four | 4.23, 3.81 ms | 3.73, 3.90 ms |
| a stretch of a pedestrian's (`4ee6e34d8e008c63` with `a0f0a3c97bd2074d`) | 30.8, 31.5 µs | 18.4, 19.2 µs |
| Driving, the 14 such pairs in all four | 0.479, 0.509 ms | 0.449, 0.356 ms |
| the same, the 195 other pairs | 5.11, 4.69 ms | 4.63, 5.11 ms |

About 0.23 ms less a frame in the crowd and 0.09 driving. The other pairs, which nothing changed, move by
0.4 ms on their own: the time of all the mesh draws of one run against another says nothing of this.

It is on by default on NVIDIA's cards, where the step was measured. Whether another vendor's cards have
it is not known: `TEMPO_PACK_HALVES=1` asks for it there.

Source: measured, 2026-12-27; `tempo pairs --pipelines` over the recorded pipelines; HLSL's
`GetAttributeAtVertex` and `SV_Barycentrics` are public
(https://github.com/microsoft/DirectXShaderCompiler/wiki/SV_Barycentrics).
Used by: `tempo_shader::emit::handed` (`worth_pairing`, `in_pairs`), `tempo_gpu::pipeline::fitted`.
