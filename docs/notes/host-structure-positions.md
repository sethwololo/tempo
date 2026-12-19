# A hit triangle's positions read from the host's structure (NVIDIA)

The title's ray-tracing programs read the three vertices of the triangle a ray hit. The layer
gives them from a copy of each bottom level's positions in a pool buffer (`crates/tempo-gpu/src/rt.rs`,
36 bytes a triangle, written by a pass of ours at every build and update). On NVIDIA's cards the
structure itself can give them, through a shader extension of the driver: the copy, its pass and
its memory are then not needed.

Off by default; `TEMPO_RT_STRUCTURE_POSITIONS=1` turns it on (an experiment: see "What is left").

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

## What is left

The driver says whether the card supports the extension, and the layer asks it. Nothing checks
that the answer of the sequence is the triangle: a driver that stopped finding the sequence would
give programs the counter's values for positions (wrong shading of what rays hit, no fault). A
check at start (a structure of one known triangle, a query, the nine values compared) would let
it be on by default.

A replacement shader that reads the pool keeps the copies (the mode stays off).
