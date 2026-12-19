# Prebuilt ray-tracing structures compacted by the layer

The title's prebuilt bottom levels (a rehydrate's: the console builder's output inside a
drawable's streamed resource) are full builds on the host, each in a range of a buffer of the
layer's (`crates/tempo-gpu/src/rt.rs`, `Slab`, `Lease`). The title compacts the structures it
builds itself, through its own copies, and never a prebuilt one: on the console a rehydrate's
output is the size its resource stores. The host's full build of the same inputs is larger than
it need be, so the layer compacts them itself.

On by default, but on AMD's cards (the origin leaves it off there, and no run of ours was on
one); `TEMPO_RT_OWN_COMPACTION=0` or `=1` says otherwise.

## What it does

- A rehydrate of a bottom level that takes no update is built with D3D12's `ALLOW_COMPACTION`
  and a compacted-size qword of the layer's (post-build information), and its name waits in a
  queue.
- At every fourth submission the submitting thread looks at the queue. For each name whose
  qword the card has written (the build has run) and whose compaction saves at least 1 KiB and
  a tenth of its range, it takes a range of the compacted size and records a
  `CopyRaytracingAccelerationStructure` in the compacting mode on a list of the layer's, at most
  64 structures and 16 MiB of sources a pass. The list goes to the graphics queue ahead of the
  submission.
- Once the list is on the queue the name is mapped in its compacted range. A list recorded
  before that names the structure where it was: the top levels built over it hold that range,
  and nothing writes it. A list recorded after is submitted behind the copy (on the compute
  queue, behind the layer's sends).
- Compacted copies lie in buffers of their own, so the buffers of the full builds empty and are
  released. With both kinds in the same buffers the bytes leased fell and the buffers stayed
  (first try, below).

## Measured (2026-12-18, GeForce RTX 4090, driver 32.0.16.2147, 4K with DLSS performance)

- **What a compaction leaves.** With the flag and the qword and no copy: 1,715 prebuilt bottom
  levels alive at the balcony view in 155.2 MB, the card's compacted sizes of the same ones
  66.4 MB (43 %). The flag does not change the sizes of the full builds (the layer's
  ray-tracing memory on the card 352 to 355 MB with it, 355 to 357 MB without).
- **Memory.** The layer's ray-tracing memory on the card at the balcony view: 355 to 357 MB
  before, 333 to 335 MB with compacted copies in the buffers of the full builds, 264 to 265 MB
  with buffers of their own. With the positions read from the structures too
  (`TEMPO_RT_STRUCTURE_POSITIONS=1`, [note](host-structure-positions.md)): 117 MB.
- **How many.** The title rehydrates all the time, standing still too: about 4,000 to 4,700
  structures compacted in a run of two and a half minutes (360 to 407 MB compacted to 154 to
  173 MB summed), for some 1,700 alive.
- **Speed.** No change that the runs tell: the light view 59.8 fps and the heavy one 52.4
  (59.9 and 52.5 before); on twelve logical processors (six cores, where the heavy view is
  limited by the processor) the heavy view 46.7 fps in both.
- **Picture.** The glass door's reflections of the balcony view alike, with and without the
  positions read from the structures.

Source: runs `rc1` (sizes, no copy), `rc2` (one kind of buffer), `rc3` (as committed), `rc4`
(with the structures' positions), `rc5` against `sq0` (six cores), `sp0` (before); logs
`overlay-<run>-dia-on.log`, the line "the layer's memory on the host device" and "prebuilt
bottom levels compacted by the layer so far".

## Origin

larp-more-better 0.7.0-experimental (`crates/larp-gpu/src/rt.rs`: `own_compaction`,
`plan_static_compactions`, `commit_static_compactions`; GPL-3.0-or-later): the pass at the
submission, its period and limits, what is worth a copy, and the buffers of the compacted
copies' own. Its bookkeeping (record ids, queue fences, reservation counts) is not taken: here
the plan, the send and the mapping are one step under the submission lock, and a build is told
from the one before it at the same name by its compacted-size qword.
