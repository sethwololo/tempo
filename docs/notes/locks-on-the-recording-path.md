# Locks on the recording path

What the layer's own locks and shared counters cost while it records the title's lists, measured on
2026-12-24 (Ryzen 7 9800X3D, RTX 4090, Windows 11 26300; the process held to 6 cores, 12 threads;
1920x1080).

## What was found

Windows' event tracing, a sample of the processor every millisecond, each sample's address read back
to its instruction, in a street of the city: of the 46.3 ms of processor time a frame the layer's own
code takes on all its threads, 10.0 ms are instructions with a `lock` prefix or an exchange. 4.6 ms
of them are on the threads that translate the title's lists, 3.1 ms on the title's threads, 1.0 ms on
the thread that feeds the graphics heap ahead.

Nearly none of them met another thread. A host list is recorded by one thread, then submitted by
another, then emptied by a third, each handed it by the one before; the notes of a list the title
records are taken by another thread 0.0 times a frame. An uncontended lock costs its two atomic
instructions all the same, and each waits for the thread's earlier stores.

## What stands in their place

- `crate::own::Own`: a value one thread uses at a time by the rules of what holds it. A diagnostics
  build checks the rule at each use; none was broken in the city or in a full club.
- `crate::own::Biased`: a lock its owner takes by plain stores. The rare other thread has every
  processor empty its stores first (`FlushProcessWriteBuffers`, public, learn.microsoft.com).
- Counters in lanes of their own by thread (`crate::hotcount`), added up when they are read.
- Answers of the table of title buffers kept by thread, each good while no change was told in its
  2 MiB (`crate::shadow::answers_moved`): 93 % of the asks take no lock.
- Copies held for a list by whole groups (`HeldGroup`), one count for up to 256 of them.

## What it gives

Three runs a side, alternated, of a fixed camera that turns once inside a club full of people (a new
game, 22:00, 72 s a run), where the processor is the limit (11.4 of 12 threads busy):

| | before | after |
|---|---|---|
| processor time a frame | 245.4 ms | 236.9 ms |
| mean frame | 21.59 ms (46.3 fps) | 20.89 ms (47.9 fps) |
| slowest 1 % of frames | 33.6 ms | 30.9 ms |
| the translating threads, million cycles a frame | 264.9 | 247.4 |
| the thread that feeds the heap | 11.0 | 4.7 |

The ranges of the two sides do not cross in any row.

## What gave nothing

The words of a table's list found by the title's thread right after it fills the table, and taken by
the translating thread in place of reading the table's records: 0.76 ms (±0.50) less processor time a
frame in the street and no change in the frame (−0.01 ±0.14 ms), and none in the club (one run a side
with the same crowd: 48.5 fps without, 47.5 with). It is not in the code.
