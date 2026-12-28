# The frame's audio commands: two slots, each held for three mixes

How the title hands a frame's audio commands to its mixer, why that holds a fast frame, and what the
layer does about it. Offsets are bytes from the title's image base.

## A client has two slots, and the mixer takes one three mixes after it was filled

The table at +0x9ae9950 names the clients (their count at +0x9ae9958). A client starts with two slots
of 40 bytes: the address of its header, the address, size and bytes in use of its commands. After
them are the slot being filled (+0xc8) and the number of the last slot taken (+0xd0). A header holds a
semaphore, a lock, a byte that is 1 while the slot is full (+0x28), the mixes that had ended when it was
filled (+0x2c) and the slot's number (+0x30).

- **Filling** ends at +0x3e1500: it writes the two numbers and the byte, and turns to the other slot.
- **Taking** is +0x43a6b40, once a mix, on the mixer's thread. For each client it looks at both slots, the
  lower number first. A full one is taken where the mixer's count of mixes ended (+0x1548) is at least
  the slot's own plus three: its commands are run in order (+0x55cbe40 gives the next, +0x4eed290
  runs it), its bytes in use set to 0, the byte cleared and the semaphore released.
- **Waiting** is +0x3a80b0, for the slot filled next: it waits for the semaphore with no limit of time. Its
  one caller names the client of the frame's commands.

Source: observed — the title disassembled at those places, and every call to them found in its code.
Used by: `tempo::audio_slots`, `tempo_game::hooks::AudioSlots`.

## So the title waits where two frames take less than those three mixes

A mix is 256 samples at 48 kHz, 5.33 ms: a slot stays full for 16 to 21 ms, 18.7 on average, and two
frames in that time are 107 a second. At the console's 30 or 60 the wait is never met.

The wait timed at 1280x720 and 1920x1080: at 70 frames a second it is 1 us in every one of some 1,700
frames; at 100, 12 to 20 % of the frames wait over 1 ms, the longest 5 to 12 ms.

Source: measured 2026-12-28 — RTX 4090, Ryzen 7 9800X3D, the title's own upscaler, three of the
benchmark's scenes, the wait timed by a hook in front of it.

## Kept commands run in the same order and at the same mix

Where the slot about to be waited for is still full, the layer copies its commands, clears it and
releases its semaphore as the mixer would, and the wait that follows ends at once. The mixer runs what
was kept before it looks at the slots, each once its own three mixes have ended. What is kept is always
older than what the slots hold, so the order is the title's. A frame that would not have waited is not
touched. At most six are kept: past that the title waits, as it always did.

At 100 frames a second (the benchmark's lightest scene, 1280x720), without and with it:

| | Without | With |
|---|---|---|
| Longest wait | 5 to 12 ms | 3 us |
| Frames a second | 100.4 | 103.0 |
| Slowest 1 % of the frames | 16.5 ms | 11.8 ms |
| From one frame to the next, on average | 1.71 ms | 0.82 ms |

2,000 slots taken were checked by their numbers: none out of order, none missing.

Source: measured 2026-12-28, as above, one run a side.
Used by: `tempo::audio_slots`.
