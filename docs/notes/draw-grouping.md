# Draws in a row are not joined into one indirect execution

A frame of the benchmark's drive scene has 5,600 indirect mesh draws and 1,500 direct ones. Joining
those of one pipeline into one `ExecuteIndirect`, with each draw's root arguments in its record, was
looked at as a way to spare the recording threads (larp-more-better 0.9 does it for the draws of its
own mesh producer, `crates/larp-gpu/src/mesh_multidraw.rs`). It costs the card more than it spares.

## Seven in ten indirect mesh draws follow one of the same pipeline with only root arguments between

Of the 5,600, 4,000 do, and 3,800 are in runs of four or more; of the 1,500 direct ones 900 and 800.
All of a run read their counts from one buffer, but never from records that lie behind one another,
so joining them would also take a pass of the card's that gathers the counts. The driver takes 0.9 ms
of processor time a frame for the indirect calls (160 ns each, the clock's own time in it) and 0.12
ms for the direct ones, over eight threads that record beside each other.

Source: measured, 2026-12-28, an RTX 4090 and a Ryzen 7 9800X3D, 3840x2160: counters in the replay of
the lists, since removed.
Used by: nothing (below).

## One execution with the root arguments in its records costs the card more than the draws alone

A program of its own draws 5,600 mesh draws of 64 vertices with two constant buffers and four root
constants each, two pipelines in turn, a pipeline a run. Medians of 40 frames each, the card's time
and the processor's time of recording in ms:

| | runs of 1 | runs of 4 | runs of 32 |
|---|---|---|---|
| root arguments and `DispatchMesh` | 0.641, 0.448 | 0.188, 0.267 | 0.056, 0.184 |
| root arguments and an `ExecuteIndirect` of one | 0.643, 0.678 | 0.189, 0.451 | 0.057, 0.345 |
| one `ExecuteIndirect` a run, root arguments in the records | 0.958, 0.669 | 0.434, 0.178 | 0.281, 0.022 |
| one `ExecuteIndirect` a run, no root arguments | 0.633, 0.484 | 0.292, 0.135 | 0.150, 0.017 |

- An indirect draw of one costs the card what a direct one does.
- Joined, 5,600 draws cost 0.22 to 0.32 ms more of the card and spare at most 0.32 ms of the
  processor, which eight threads share: some 0.04 ms of a frame that waits for them.
- A change of pipeline costs the card about 0.1 us, more than a draw does.

Not measured: another vendor's card.

Source: measured, 2026-12-28, the same computer, driver and card; public:
https://learn.microsoft.com/en-us/windows/win32/direct3d12/indirect-drawing.
Used by: nothing: `tempo_gpu::draw` records each draw as the title made it.
