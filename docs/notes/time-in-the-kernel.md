# What the layer asked of Windows each frame

Standing still in the city, on six cores (12 threads) of a Ryzen 7 9800X3D with an RTX 4090, the
process spends 8.1 of its 158 ms of processor a frame inside the Windows kernel. Most of that is the
title's own events and waits, page faults and the driver's submissions. Three parts were the layer's,
and none of them was needed:

| What | A frame | Why it was there |
|---|---|---|
| `D3DKMTCreateAllocation2`, `D3DKMTDestroyAllocation2` | 0.54 + 0.15 ms | The title makes one texture object again some 65 times a second and fills it by a Map (a palette, 256x1, format 2, 4 KiB); its host copy was a committed texture each time |
| `GetAsyncKeyState` | 0.34 ms | About 244 keys asked at every poll until the first key message, which a player with a pad only never sends |
| `CreateToolhelp32Snapshot`, `Thread32Next` | 0.19 ms | The highest priority among the title's threads, looked for every two seconds in a snapshot of the whole system's threads (some 27 ms each); it is 1 from the start on |

The palette costs more than its kernel time says. Its copy is made inside the title's unlock, and with
the processor full a committed texture took 1.52 ms there, a texture placed in a heap that stays
0.04 ms (2,735 and 2,765 of them, by turns in one run). Over 31 paired quartets of 1.2 s windows the
placing gave -0.11 ms between presents (-0.34 to +0.03) and -1.7 ms of processor a frame (-4.0 to
+0.2): the right way, and within the noise of a run.

A texture may take a piece that another one used only where nothing can read it before it is filled
whole. The layer knows that at the copy's making: an event of the title's (a creation with data, an
Unmap) has told all of its memory written, and the making uploads all of it ahead of the next
submission. A texture with no such event yet stays committed, so it reads as zeros until the first.

Not taken: the page faults of the title's writes into write-watched buffers (up to 0.7 ms) and the
asking for the written pages (0.23 ms). Sending those buffers whole would need neither, but shaders
write most of them too, and a whole send would put the title's older bytes over what they wrote.

Source: observed. The kernel's share by ETW samples with stacks, 1 ms apart, 16 s, 2026-12-24; the
driver verifier was on for every driver, which adds to every kernel call. The making's times by a clock
around it, the same day.
Used by: `tempo_gpu::texheap`, `tempo_gpu::texevents` (`fills_at_making`), `tempo_gpu::front`
(`levels_rest`), `tempo_hle::modules::gameinput` (`learn_keyboard`).
