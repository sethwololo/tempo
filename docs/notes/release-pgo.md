# Building the package's program with a played session's counts

`scripts/dist.ps1` can build `tempo.exe` twice: once counting, played for a few minutes, and once
more with those counts given to the compiler (profile-guided optimization: `-Cprofile-generate`,
then `-Cprofile-use`). The source and the program's behaviour are the same; the compiler lays the
machine code out for the paths the session took. The counts are an input of the build only:
nothing of them is in the package, and none is kept in the repository.

A hosted runner cannot play the session: a package built so is built on a developer's machine.

## What the session should hold

The counts say which of the layer's code runs and how often, not how heavy a place is. Code the
session never runs is laid out as cold, so the session should pass through what a player does,
with most of its time where the CPU limits the frame:

- a dense part of the city, on foot and driving (driving is what streams textures and makes
  pipelines; standing still does neither);
- a little of each of the rest: loading a save, night, rain, an interior, a cutscene, the menus
  and the map;
- the settings most players use: what sits behind an option (ray reconstruction, frame
  generation, HDR) counts only if it is on;
- with the shader cache warm, so that the first translation of every program does not outweigh
  the frames (a reasoning from how the counts are weighed, not a measurement).

Five to ten minutes are enough. The game runs slower while it counts. The counts come from the
card the session ran on: paths taken only on another vendor's card stay cold.

## The counters are written every 15 seconds, and zeroed after each write

Source: observed, 2026-12-19, this tree at 1.98.1.
Used by: `apps/tempo/src/run.rs` (`pgo_flusher`, feature `pgo-flush`), `scripts/dist.ps1`

The title's process does not end through the exit that writes the counters, so the counting
build writes them itself from a thread (`__llvm_profile_write_file`).

The file `-Cprofile-generate=<folder>` names is one that merges (`default_<signature>_0.profraw`):
a write first adds the file's counts to the counters in memory and then writes the sum, which is
what lets several sessions add up in one file. Writing again without zeroing the counters
therefore adds the whole file a second time:

- with a write every 15 seconds and no zeroing, a run of about four minutes gave a largest block
  count of 23,608,349,810,688; the same run with the counters zeroed after each write
  (`__llvm_profile_reset_counters`) gave 5,919,441,121. Every write had doubled what was counted
  before it, so the first seconds of the process (its start and the load) outweighed the frames
  by the number of writes that followed;
- a played session of 22 minutes (88 writes) overflowed the counters: `llvm-profdata merge`
  refused its file ("excessively large counter value suggests corrupted profile data").

What other threads count between the write and the zeroing is lost: a few microseconds of every
15 seconds.

## What it gives

Source: measured, 2026-12-19, this tree at `b554043` with the counting thread above, the
process limited to 6 cores/12 threads by an affinity mask (the view measured is then limited by the CPU),
NVIDIA card, 3840x2160, frame limit 60, one-minute runs of one scene alternated between the two
programs.
Used by: `scripts/dist.ps1`

Both programs built with the `dist` profile (one unit, whole-program optimization); the counts
came from one run of the same scene, which is the most the counts can do for it.

| | heavy view, fps | translation there, ns a note |
|---|---|---|
| with the counts | 48.4, 50.5, 49.0 | 876, 782, 866 |
| without | 48.8, 47.6, 49.1, 46.7 | 829, 876, 853, 894 |

About 1 fps and 2.5 % of the translation's time on average, with runs of one program apart by
as much: a small gain at best. A session spread over many places was not measured.

With the `release` profile (thin whole-program optimization) and counts that the doubling above
had weighed towards the process's start, the same comparison had given, hours earlier, 49.0 and
50.1 fps against 47.2 and 48.1, and 832 and 795 ns a note against 931 and 881. The two
comparisons were not run side by side, so they say nothing of one profile against the other.
