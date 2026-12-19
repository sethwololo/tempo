# A hit triangle's positions read from the host's structure (NVIDIA)

The title's ray-tracing programs read the three vertices of the triangle a ray hit. The layer
gives them from a copy of each bottom level's positions in a pool buffer (`crates/tempo-gpu/src/rt.rs`,
36 bytes a triangle, written by a pass of ours at every build and update). On NVIDIA's cards the
structure itself can give them, through a shader extension of the driver: the copy, its pass and
its memory are then not needed.

On by default where the check below passes; `TEMPO_RT_STRUCTURE_POSITIONS=0` keeps the pool.

## What the driver offers

All of it is in NVIDIA's public NVAPI headers (github.com/NVIDIA/nvapi, MIT):

- `nvapi_interface.h`: the IDs `nvapi_QueryInterface` takes for
  `NvAPI_D3D12_SetNvShaderExtnSlotSpaceLocalThread` (0x43d867c0),
  `NvAPI_D3D12_IsNvShaderExtnOpCodeSupported` (0x3dfacec8),
  `NvAPI_D3D12_GetRaytracingAccelerationStructurePrebuildInfoEx` (0x8d025b77) and
  `NvAPI_D3D12_BuildRaytracingAccelerationStructureEx` (0xe24ead45).
- `nvapi.h`: the build flag `NVAPI_D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_ALLOW_DATA_ACCESS_EX`
  (bit 9: "Allows triangle and micro-triangle data to be accessed through the BLAS via shader
  intrinsics"), the structures the two ray-tracing entry points take (D3D12's inputs with a
  geometry description of 248 bytes and its stride), and what the extension slot is: a UAV slot
  and space told to the driver for the pipelines a thread makes, which the application binds a
  null view to.
- `nvShaderExtnEnums.h`: `NV_EXTN_OP_RT_COMMITTED_TRIANGLE_OBJECT_POSITIONS` = 98.
- `nvHLSLExtnsInternal.h`: what a shader does to ask. The slot is a structured buffer of 256-byte
  elements with a counter. `IncrementCounter()` gives the element the request is stored in (the
  opcode at byte 0, the ray query's flags at byte 76), and nine more `IncrementCounter()` give the
  answer, the bits of nine floats: the triangle's three vertices in its bottom level's space, in
  the order of its indices.

The translator emits that sequence as DXC compiles it (`structure_corners` in
`crates/tempo-shader/src/emit/rayquery.rs`): the driver finds it by its shape, so the index is
stored through as the counter gave it, where every other buffer index of a translation is bounded.

## Measured (2026-12-18, GeForce RTX 4090, driver 32.0.16.2147, 4K with DLSS performance)

- **The structure does not grow.** Each bottom level sized in a run to the balcony view was also
  sized through the driver's entry point, with and without the flag: 627,712 structures, 203.4 GB
  of result bytes summed in D3D12's answer, in the driver's and in the driver's with the flag, the
  three equal to the byte; the scratch sizes too. Their copies of positions would be 114.1 GB.
- **Memory.** The layer's ray-tracing memory on the card at the balcony view: 355 to 357 MB with
  the copies, 210 to 211 MB without (two runs each).
- **Speed.** No change that the runs tell. On twelve logical processors (six cores, where the
  heavy view is limited by the processor and repeats to ±0.4 fps): 46.7 fps with the copies, 46.6
  without. On sixteen, the card was 88 to 92 % busy at the 60 fps cap in both. The driver's
  size query takes 1.8 µs a structure and its build call 2.4 µs (D3D12's size query: 1.4 µs).
- **Picture.** The glass door's reflections and the ladder of the balcony view alike in both.

Source: runs `da1` (sizes), `sp0`/`sp3` against `sp1`/`sp2` (memory, card), `sq0` against `sq1`
(six cores), `sp4` (call times); logs `overlay-<run>-dia-on.log`.

## The check when the device is made

The driver says whether the card supports the extension, and the layer asks it. Nothing in that
says the sequence the translator emits is still the one the driver finds: a driver that stopped
finding it would give programs the counter's values for positions (wrong shading of what rays
hit, and no fault). So before anything is translated the layer runs a program of its own, from
the same emitter and with the same sequence, over a structure it knows
(`crates/tempo-gpu/src/rt/read_check.rs`, `structure_check` in
`crates/tempo-shader/src/emit/rayquery.rs`):

- a bottom level of one triangle, built through the driver's entry point as the title's are, with
  16-bit indices that are not in the vertices' order;
- a top level of one instance of it, moved away from the origin;
- a ray through the triangle, and ten dwords read back: the committed status and the nine
  coordinates, compared bit for bit with the vertices in the order of the indices, in the bottom
  level's space.

Where it passes, programs are translated to read the structure; where it fails (or cannot be
run), a warning says what came back and the pool is kept. A replacement shader that reads the
pool keeps it too, and no check is run.

Measured (2026-12-19, GeForce RTX 4090, driver 32.0.16.2147): the check passes. It takes 174 ms of
the start with the driver's cache of its pipeline (41 ms its buffers and sizes, 8 ms the
pipeline, 88 ms the card's work, the rest the driver's answer about the extension), and 3.1 s
the first time, when the driver compiles the pipeline. With the mode on by default at the balcony
view: 114 to 119 MB of ray-tracing memory on the card, 59.9 fps in the light view and 52.5 in the
heavy one (59.8 and 51.9 with the switch, before the check), the glass door's reflections alike.

Source: runs `rc7` (first time) and `rc8`; logs `overlay-<run>-dia-on.log`, the lines "the
structure gave the check's triangle" and "programs read a hit triangle's positions".
