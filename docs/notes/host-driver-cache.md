# The host driver's shader cache

## NVIDIA's driver maps its shader cache at the first pipeline it compiles, not at the first it makes

The driver keeps the shaders it has compiled in files under `%LOCALAPPDATA%\NVIDIA\DXCache` and maps
them into the process: a small view (1 MB here) from the first pipeline on, and a large one (16 GB
of address space here) only when it first compiles a pipeline. A pipeline made from a stored blob
(`CachedPSO`) does not bring the large view in. A start whose pipelines all come back from their
blobs therefore ends with the large view unmapped, and the driver maps it in play, at the first
pipeline that has no blob.

Source: observed — three runs of 2026-12-16 on an RTX card, the views found by walking the process's
address space once a minute (`tempo_gpu::drivercache::find`, the "driver shader cache" lines):

- a run whose pipelines were all stored (6,915 made at the start): only the 1 MB view in its five
  looks, 5 minutes;
- a run that made its first pipelines without a blob in play between minutes 4 and 5: the look
  before them found the 1 MB view alone, the look after them the 16 GB view too, with 9.3 GB of it
  in the working set (20,010 MB before it was taken out, 10,725 MB after);
- a run with the replacement programs, whose pipelines had no blobs: the 16 GB view at the first
  look, one minute in.

vodka v0.7.6 reports the same of its own runs (a40d8cf: "the first uncached in-world pipeline no
longer triggers a 4-12 s lazy DXCache map freeze").
Used by: `tempo_gpu::drivercache` (`needs_probe`, `warm`).

## While the driver maps the cache, the pipelines being compiled wait; the frames go on

In the second run above the frame lines of the ten seconds before the large view was found showed
1 to 3 pipelines being made at every sample (5 s apart), where a pipeline of the world otherwise
takes a tenth of a second, and no time between two presents over 44 ms in that minute: the draws
for those pipelines were skipped meanwhile (`TEMPO_COMPILE_ASYNC`), and nothing else stood still. A
draw or dispatch that waits for its pipeline (compute, the culling chain, a pass over the screen)
would have waited as long.

Source: observed — the same run's frame lines ("dropped per frame: N without a host pipeline (M
being made)", "times between presents").
Used by: `tempo_gpu::drivercache::warm` (why the map is brought forward to the loading screen).

## A pipeline no cache holds, compiled once the start's pipelines are made, brings the large view in; it takes 5 to 6 s

A compute pipeline of one store, whose stored number changes with every start so that no cache
holds it, was compiled on a thread of the layer's once the start's pipelines were made, at the
title's menu. Its creation took 5,804 ms in one run and 4,918 ms in another, and the driver's
views went from one of 1 MB before it to two of 16,385 MB (2,049 MB in the other run) after it. The look a minute later took
9.4 GB of them out of the working set (20,034 MB to 10,660 MB). The title reached its world as
fast as in the runs without it (44 s from its input to the world, against 44 and 45 s), with no
frame longer than in them. Four runs of the build before it, without the pipeline, showed the
1 MB view alone at their look.

Source: measured — 2026-12-16, an RTX card at 4K, runs to the world and 45 s standing in it, the
"driver shader cache" lines.
Used by: `tempo_gpu::drivercache::warm`, `compile_probe`.
