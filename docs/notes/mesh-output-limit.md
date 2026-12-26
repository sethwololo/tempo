# Mesh shaders past the host's output size

## A host mesh shader's declared outputs may not exceed 32 KiB

D3D12 measures a mesh shader's outputs from its declarations, not from what a run writes: 4 bytes
for each component of every vertex element times the declared maximum of vertices, plus the same
for the primitive elements and the maximum of primitives, the maxima rounded up to multiples of 32.
The sum may not pass 32 KiB (and neither maximum may pass 256). The DXIL validator refuses a shader
past it with "vertex plus primitive output size is greater than 32768".

Source: public — the DirectX mesh shader specification
(https://microsoft.github.io/DirectX-Specs/d3d/MeshShader.html, "Mesh shader output size limits":
`vert_attr_bytes * ALIGN32(n_verts) + prim_attr_bytes * ALIGN32(n_prims) <= 32,768`; the maxima
of 256 in "Amplification shader and Mesh shader"); observed — the validator's message on the three programs below.
Used by: `tempo_shader::emit::container::mesh_output_bytes`, `MESH_OUTPUT_LIMIT`,
`tempo_shader::emit::lower` (`mesh_prologue`).

## Three of the title's mesh programs stay past it after their maxima come down to the lane count

Lane n of a translated mesh program writes only vertex n and primitive n, so the translation
lowers the maxima to the lane count where the declared ones do not fit. Three programs run 128
lanes and export too many components for that to be enough:

| Program | Components per vertex | Bytes at 128 vertices |
|---|---|---|
| `60f9746372f4ad2d` | 66 (20 elements) | 33 792 |
| `8a621a22094767f3` | 66 (20 elements, the same signature) | 33 792 |
| `72da0ba1efaec1e0` | 68 (22 elements) | 34 816 |

At 128 vertices the limit is 64 components a vertex: the first two are 2 past it, the third 4.
All three are bound from the first screen on; `60f9…` and `72da…` are also in a capture of play.
What they draw is not identified yet.

They are emitted as they are. NVIDIA's driver makes their pipelines and draws them (seen on an
RTX 4090); a driver that holds to the limit would refuse the pipeline, and the GPU side then skips
and counts their draws, so what they draw would be missing. Nothing was run on another vendor's
card.

## Fifty of the mesh programs of play are past it, these three among them

Over the mesh programs saved from play with ray tracing (6,685 containers), the validator refuses
50 with the same message, the three above among them. All 50 run 128 lanes and hand nothing on per
primitive; a vertex has 65 to 69 components (33 of them 66), so each is 1 to 5 past the 64 that fit.

Source: observed — `tempo translate --validate --list` over those containers, 2026-12-11
(6,685 emitted, 6,635 validated, 50 refused); the components from the output signatures of their
translations, 2026-12-25.

## All fifty fit without the values their pixel program does not read

The pipelines a run has made pair those 50 with pixel programs in 85 ways, and in each the pixel
program reads 64 components or fewer of what the mesh program hands on. So a translation of the mesh
program for the pixel program it draws with, without the elements that one does not read, fits. Whole
elements are enough: none has to be shortened. A pair draws nothing different, as nothing read the
values left out.

A mesh program past the limit is so translated once for each pixel program it draws with, by what
that one reads, and the pixel program of the pair declares only the inputs it reads (D3D12 wants
every declared one handed on). A pair that would not fit even so runs whole, as before, with a
warning: NVIDIA's driver takes it.

Source: observed — the 85 pairs from the recorded pipelines of earlier runs, translated together by
`tempo pairs --pipelines`, 2026-12-25 and, in the form the game runs, 2026-12-26: all validate, and an
RTX 4090 makes all 85 pipelines. 900 other mesh pairs and 900 vertex pairs, taken at random, fit too.
Used by: `tempo_shader::emit::handed` (`hands_on_too_much`, `for_reader`, `only_what_is_read`),
`tempo_gpu::pipeline::fitted`.

## One pixel program declares two inputs of different interpolation in one row

`7d1e16a582692680` reads one input and declares another beside it in the same row, interpolated
otherwise, which the DXIL validator refuses (NVIDIA's driver takes it). It is translated with only
the inputs it reads, wherever it is used; no other pixel program of the census needs it.

Source: observed — `tempo translate --validate` over the pixel programs saved from play, 2026-12-26;
the translations of the whole census (19,051 programs) before and after differ in this one.
Used by: `tempo_shader::emit::handed` (`mix_a_row`).

## Other ways under the limit

None tried, and what each depends on:

- declare fewer vertices: the size counts the declared maximum in steps of 32, and 96 vertices
  take 66 or 68 components. That holds only if no draw of theirs writes more than 96, which is
  not known;
- pack components that are not interpolated: `72da…` has three unsigned scalars and the other
  two one each, so this alone does not free the 2 or 4 needed, and it needs their value ranges.
  Sharing a row between two short float elements frees nothing: the size counts components,
  not rows;
- run the program as two shaders of 64 lanes, two draws for one. A primitive of one half may
  name vertices the other half's lanes write, so this holds only if their primitives do not
  cross the halves, which is not known.

Source: observed — `tempo translate --validate --list` over the three containers saved from a run
(the validator's message above), and `dxc -dumpbin` of their translations (the output signatures,
`NumThreads=(128,1,1)`, `SetMeshOutputCounts(128, 128)`).
Used by: `tempo_shader::emit::lower` (`mesh_prologue`, the shortcut that emits them past the cap).
