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
- with the shaders made already, so that the first translation of every program does not outweigh
  the frames. The first start after a change of the crates' version or of driver makes them all
  again: that start is not the session (see "A session that made its shaders" below).

Five to ten minutes are enough. The game runs slower while it counts. The counts come from the
card the session ran on: paths taken only on another vendor's card stay cold.

The launcher's benchmark can stand in for the player: its eight scenes hold crowds, night, rain, an
interior, open country and a fast drive, each start loads a game, and no key is pressed. 0.8.0's and
0.9.0's counts are two runs of it, one with DLSS, Ray Reconstruction and frame generation, one as tempo starts. What it
lacks are cutscenes, the map and the menus, which stay laid out as cold code.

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

## A session that made its shaders counted the translator, and the build with it did not end

Source: measured, 2026-12-24, the package of 0.6.0 at `02f1226`, 16 logical processors.
Used by: `scripts/dist.ps1` (`Build-Tempo`, `-Pgo`)

The session of 0.6.0 was played right after the change of version, so every shader was made again
while it counted: 36 % of all the block counts were the shader translator's (`tempo_shader`).

| the last step, for `tempo.exe` alone | time |
|---|---|
| 0.5.0: the `dist` profile (whole-program `fat`, one unit), the counts of a session with the shaders made | 2 min 15 s |
| 0.6.0: the same profile, every count | stopped after 25 min |
| 0.6.0: the same profile, without the translator's counts | stopped after 6 min |
| 0.6.0: `thin`, 16 units, without the translator's counts | 1 min 18 s |

So the script leaves the translator's counts out (`llvm-profdata merge --no-function=tempo_shader`),
warns when they were more than a tenth of the session's, and builds `tempo.exe` with `thin` over 16
units. The launcher keeps the `dist` profile. What `thin` costs in frames against `fat` was not
measured.

The counting build is cut in the same 16 units: the counts name a function private to its unit by
the unit too (`tempo_gpu.<hash>-cgu.0;<function>`), so one counted in another cut finds no counts.
(The session of 0.6.0 was counted with one unit and used with 16.)

`tempo.exe` is built for AVX2 and FMA (`-Ctarget-feature=+avx2,+fma`): a processor without them
does not run the title either, whose own code uses both. What it gives was not measured.

## What it gives

Source: measured, 2026-12-19, this tree at `5055355` with the counting thread above, the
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

## The counts go by names that hold the crates' version

Source: observed, 2026-12-24, the counts of 0.6.0's session (`llvm-profdata show --all-functions`).
Used by: CONTRIBUTING.md, "Versions and releases"

A function's name in the counts holds a hash of its crate (`Cs7SzQFMOmcnB_9tempo_gpu`), which Cargo
makes from the package's version among others. A release that changes the version of every crate has
no use for an earlier session's counts; one that changes only the two programs' keeps all but
`tempo`'s own, 0.75 % of them in that session.

The two builds are made with the same compiler's features too. The counting build of 0.9.0 was made in a
shell with `RUSTC_BOOTSTRAP=1`, which lets some crates (`anyhow`, for one) compile other code, and the
package without it: 40 functions differed, with 0.12 % of the counts, nearly all of them in one that runs
once, as the title is loaded. The script clears the variable for both since (observed, 2026-12-28).
