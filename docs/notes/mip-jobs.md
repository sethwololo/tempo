# The title's mip jobs: all that are due run in one frame

The title changes its textures' levels by jobs, each a list of changes. Once a frame, a loop at
+0x4fd22d0 runs the pending ones in order. It stops at the first whose word at +0x88 is past the render
thread's count of frames (+0xa9437ac), and has no other limit; called to empty the list, it does not
look at that word. The word has a second use, once the job's levels are in: the frame its old memory
may go. The title writes it anew for that before it reads it again, so what it held while the job was
pending is gone by then and another value put there does no harm.

Source: observed — the title disassembled at +0x4fd22d0..+0x4fd2560.
Used by: `run_job` in `apps/tempo/src/mips/streaming.rs`.

## A new place asks for tens of jobs at once

A job of 128 changes takes 0.6 to 1.2 ms on the render thread, one of 512 some 2 to 3 ms, and a few with
large textures 5 ms or more. In play most frames have one or none. In the second after the player is put
somewhere else they come together: 12 jobs in one frame took 17 ms, 16 took 21 ms.

With `TEMPO_MIP_FRAME_US` (3000 by default), once a frame's jobs have taken that long the next has its
word set to the next frame, which stops the loop. At least one job runs a frame, so the list always
moves. What is left over the limit is one large job.

| Time of a frame's jobs, the slowest of 300 frames | No limit | 3 ms |
|---|---|---|
| The first place | 22.6 ms | 10.0 ms |
| Put in the second | 11.8 ms | 8.7 ms |
| Driving through it | 8.0, 7.0 and 8.2 ms | 5.7, 2.4 and 3.6 ms |

The jobs run were as many (4,014 without the limit, 4,056 with it, in 16 windows of 300 frames), so
nothing stays behind.

Source: measured 2026-12-28 — RTX 4090, Ryzen 7 9800X3D, 1920x1080 with the title's own upscaler, two of
the benchmark's scenes, one run a side.
Used by: `run_job` in `apps/tempo/src/mips/streaming.rs`.
