# Ray-tracing structures built on the compute queue

The title records its builds of ray-tracing structures into a graphics list and never sends them to
a compute queue here: the layer turns its asynchronous compute off (d3d12-queues.md). The layer
builds the host's structures beside the graphics work instead (`TEMPO_RT_QUEUE`, on by default on
NVIDIA's cards, the only ones it was run on).

## A frame's builds are one stretch, and nothing reads them for 1.5 ms

In the benchmark's drive scene at 3840x2160 a frame has one stretch of builds, right behind the
G-buffer, in three or four calls with no other work between them: updates of 27 to 33 bottom levels
(skinned and moving things), then the five top levels. They take 0.28 to 0.58 ms of the card. The
first list that reads a structure is in a later submission, 1.5 to 1.8 ms of graphics work behind
them.

What the builds read lies in three places, and that decides what may run beside the title's later
work:

- Skinned vertices are in the pool of memory the title's passes share, and so is the scratch the
  title names: a later pass writes there. The vertices are copied before the title goes on
  (`rt_inputs.hlsl`); the scratch is the layer's own.
- The instance arrays are in the write-combined heap, where a shader writes them; the layer's pass
  that puts the host's addresses in reads them before the title goes on, as it always did.
- The rest is geometry that stays where it is until the title frees it, by a fence behind the
  frame's last submission.

Source: observed — 2026-12-28, the timestamps of every host list of one frame in 64 and, of each
build call, which copies it reads and where they lie (a probe since removed).

## What runs where

At the first build of a stretch the title's host list so far becomes the part that readies the
inputs (the decoding of indices and positions, the instances, the copies above), a list of the
compute queue's takes the builds alone, and the title goes on in a new list. The submission goes out
as up to four (`queues::beside`): the lists up to the inputs, the builds, the lists beside them, and
those from the first that reads or writes a structure on.

- The builds wait for all the graphics queue was sent before them.
- A graphics submission waits for the builds only if a list in it reads or writes a structure, if
  the layer is about to write a copy the builds hold, or if it changes the mapping of tiles.
- A fence the title signals is behind the builds, as they have their place in the line of
  submissions: the title does not take back memory they still read.

D3D12's debug layer says nothing about it that it does not say with the switch at 0.

The idea of builds of moving things on a queue of their own is also in larp-more-better 0.9
(`LARP_ASYNC_BLAS`, off there by default, no numbers given); nothing here comes from its code. Its
list is of moving bottom levels alone, with the top levels left on the graphics queue.

## Measured: less of the card's time in every scene, 0.4 to 0.7 ms a frame where it was run four times

3840x2160, the title's own upscaler, HDR off, no limit of frames, an RTX 4090 and a Ryzen 7
9800X3D, 2026-12-28. Three of the benchmark's scenes, four runs in the order off, on, on, off, the
settings as they come; the median frame in ms:

| Scene | off | on |
|---|---|---|
| pool | 18.29, 18.44 | 17.85, 18.02 |
| neon | 19.49, 19.11 | 19.03, 18.41 |
| drive | 18.03, 17.87 | 17.26, 17.14 |

The eight scenes with the Series X preset, one run of each (on, then off), so that a scene's
difference is no better than its traffic's; the card's time of a frame in ms:

| | pool | neon | rain | noon | beach | house | wild | drive | frames a second, all |
|---|---|---|---|---|---|---|---|---|---|
| off | 18.12 | 18.96 | 15.05 | 15.36 | 13.73 | 14.24 | 14.03 | 16.44 | 63.4 |
| on | 17.65 | 17.56 | 14.85 | 15.27 | 13.33 | 14.05 | 13.89 | 16.25 | 64.3 |

The slowest 1 % of the frames went both ways: in the eight scenes better in pool and neon and worse
in rain, noon and drive; in the four runs of three the other way round, drive better and neon
worse. Not told apart from chance. Not run: a card of another vendor, and one of NVIDIA's with less
memory.

Source: observed, the runs above; public:
https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html (builds are allowed on compute
lists), https://learn.microsoft.com/en-us/windows/win32/direct3d12/user-mode-heap-synchronization.
Used by: `tempo_gpu::queues::{structures_beside, beside}`, `tempo_gpu::list::with_structures`,
`Host::execute_beside`, `tempo_gpu::rt` (`Job::passing`, `Scratch`).
