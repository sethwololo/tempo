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

## The view is as large as the cache's file: a cache the driver made anew is 64 KB, and the probe then takes milliseconds

The driver's views are of two files of the same key (the last eight digits of their names): one
whose name begins `7c2a`, of 1 MB, mapped from the first pipeline on, and one whose name begins
`0002`, mapped at the first compile. The second is the large one, and its size is not fixed: its
view was 8 GB in some runs, 16 GB in later ones, 2 GB in one after them, and in
the run after that the driver made the file anew (its creation time is that run's probe, to the
second) with 64 KB. In that run and the eight after it the probe took 13 to 30 ms (698 ms once) and the views
after it were the 1 MB file and the 64 KB one; nothing was left to take out of the working set
(10,371 MB before and after, in one). What made the driver drop its 16 GB file was not seen; the eight runs
that followed, each with the probe, kept the new file.

Source: observed — 2026-12-16, the "driver shader cache" lines of the runs of two days (the views'
sizes at their look) and, in the last three, the files' names in the probe's line; the files' sizes
and creation times in `%LOCALAPPDATA%\NVIDIA\DXCache`.
Used by: `tempo_gpu::drivercache::warm` (its line names the files and says when none is a gigabyte).

## Windows keeps the finished half of each pipeline per path of the program: tempo in a new folder has one start 38 s longer

Our cached blobs are not all a pipeline needs to be made fast. The driver gives the code it
finished to Windows, which keeps it in a folder of its own for each path of the executable
(`%LOCALAPPDATA%\D3DSCache\<number>`). A copy of the program in another folder, as a new version
unpacked beside the old one is, begins with none, and so does any program after a disk clean-up
took that folder; the blobs are ours, by our own path, and are still there.

The start covers it. It makes every pipeline an earlier run drew with, and keeps them, before the
title gets its input (`crate::pipeline::make`, `queue_listed`), so what is missing is made there and
not in play. One binary and one cache of ours, 8,521 pipelines, from the program's start to the
line "every queued one is made":

| the program's folder | seconds |
|---|---|
| used before | 12.4 |
| new, first start | 50.4 |
| new, second start | 12.2 |

The new folder's file was 422 MB after the two runs. A test that presses keys at fixed times has to
allow for the first start: the keys come before the title listens.

Source: measured — 2026-12-24, an RTX card with driver blobs on disk, three runs of one binary, the
`pipelines:` lines and the folder's files. That the finished code is Windows' and goes by the
program's path: CoinTosser's `docs/PC_RENDER.md`, "Pipelines before play", as the lead.
Used by: nothing yet; the start (`tempo_gpu::pipeline::make`) covers it as it is.
