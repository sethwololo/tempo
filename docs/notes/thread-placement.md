# Where the threads of a frame run, and how high

In a dense scene the processor is full: by a hotel's pool (some 10,300 draws a frame, 1440p, DLSS
balanced, RTX 4090, Ryzen 7 9800X3D with 8 cores and 16 logical processors) the process uses about 92 %
of all sixteen, and what a frame takes hangs on who waits for a processor. Which threads do can be read
from outside, with no administrator's rights: `NtQuerySystemInformation(SystemProcessInformation)` gives
every thread's state, and a snapshot every few milliseconds says how much of its time each spends
running, waiting, or ready with no processor.

## A thread kept to the cores' second hardware threads waits for one while others stand free

`TEMPO_CORES=smt`, from bandaid, keeps every thread of the title that is not frame-critical to the
"siblings" (the second hardware thread of each fast core) and the slower cores, so that the first ones
run nothing else. On a host with slower cores that gives those threads somewhere to go. Where the cores
are all alike it gives them nothing: only half the places.

On the PC above, five of the title's thirteen busy workers (the pool it puts on console processors 8 to
12) were kept so. They stood ready with no processor 12 to 28 % of the time; the other eight, free to
run anywhere, 1 to 6 %. Lifting it in play, by turns in one run (19 quartets of 0.8 s windows):
-0.42 ms between presents (-0.55 to -0.30), shorter in 18 of the 19.

So `smt` does nothing on a host whose processors are all of one class under one third-level cache. With
slower cores, or with two third-level caches, it is as it was: neither was measured here.

Used by: `tempo_gpu::front::smt_sets`

## Below the title's workers the translating threads are not run, and the card waits for their lists

The title's workers run at priority 10 (its own `SetThreadPriority`, two steps over normal). The
translating threads started at normal, 8, and were raised to 10 while an execute waited for them. Raised
for good was only one that had made a piece of a streamed buffer, which each does sooner or later, so
in play they reached the title's level one by one: in a snapshot half a minute after the start two of the
eight were there, and the others stood ready as long as they ran.

Kept at normal, against the title's level, by turns in one run (19 quartets, twice): 1.5 ms longer
between presents (1.2 to 1.9), longer in all 19. Put at the level from the start, against left to get
there, in whole runs by turns (three each): 17.33 ± 0.03 ms against 17.57 ± 0.40, with 1 % lows of 38, 35
and 32 fps against 31, 29 and 28.

One step above the title's workers is worse: 18.60 ± 0.11 ms (three runs; the title's threads held at
"above normal", the translating ones at "highest").

Used by: `tempo_gpu::front::xlate_level_now`

## Both together, on fewer processors

The program before and after both, in whole runs by turns, the process held to the first processors:

| Logical processors | Before | After | Runs each |
|---|---|---|---|
| 16 | 17.6 ms (17.1 to 17.9) | 17.1 ms (16.8 to 17.6) | 3 and 7 |
| 12 | 22.7 ms (21.8, 23.6) | 21.2 ms (21.0, 21.4) | 2 |
| 8 | 34.3 ms | 32.3 ms | 1 |

At 16 one run more of the program before is left out: it had a long hitch (18.9 ms, a 1 % low of 7 fps).

Source: measured 2026-12-25, standing still by the pool, the PC untouched. A run's own mean moves by up to
1 fps between equal runs, so an effect below 0.3 ms needs the paired windows, and a pair repeated.
