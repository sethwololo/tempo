# The driver's latency reports, and which frame a submission counts in (NVIDIA)

With Reflex on through NVAPI the layer marks each frame's simulation, submission and present
(`crates/tempo-gpu/src/reflex.rs`). The driver gives back what it saw of the last frames, by the
numbers the markers carried. The layer reads them to tell the stretches in which the processor
limits the frame rate (`crates/tempo-gpu/src/reflex/cpu_bound.rs`, ported from VODKA).

## What the driver offers

- NVIDIA's public NVAPI headers (github.com/NVIDIA/nvapi, MIT), `nvapi_interface.h`: the IDs
  `nvapi_QueryInterface` takes for `NvAPI_D3D_GetLatency` (0x1a587f9c), `NvAPI_D3D_SetSleepMode`
  (0xac1ca9e0), `NvAPI_D3D_Sleep` (0x852cd1d2) and `NvAPI_D3D_SetLatencyMarker` (0xd9984c05). Read
  there on 2026-12-20.
- The structure `NvAPI_D3D_GetLatency` fills is as VODKA's port has it, which asserts its size and
  offsets against `nvapi.h`: a version word, 64 reports of 240 bytes (the newest finished frame
  last) and 32 reserved bytes, 15,400 bytes in all. A report holds the frame's number, then times
  in microseconds: the input sample, start and end of the simulation, the submission, the present,
  the driver and the system's queue, the card's start and end, and two 32-bit lengths, the card's
  active time in the frame and the time from the frame before's end on the card to this one's.

## Observed (2026-12-20, RTX 4090, one save, the game standing on a balcony)

Runs `rs58` to `rs63` of `local/`, at 1920x1080 and 3840x2160, with the game on all processors
and held to four cores (eight logical).

- The reports carry the numbers the layer's markers gave, in order, and all are zero until 64
  frames have finished (the first 80 or so frames of a run read as too few).
- The lengths are plausible: at a menu of 11 draws the card's active time was 140 microseconds of
  a 16.7 ms frame, in play at 1920x1080 about 10 ms of 20 ms, and the busy share they give (active
  time over frame time, the last four frames) went with the scene: 3 % at the menu, 44 to 50 % in
  play held to four cores, 61 to 62 % in play at the frame cap on all processors.
- At a menu the card's start and end are often the same microsecond. Such a report counts as one
  without the card's times, so the sleep stays there.
- **A submission counts in the frame whose submission began last.** With the title's queue calls
  behind a line (`crates/tempo-gpu/src/behind.rs`), the line's thread makes a frame's submissions
  after the title's submit thread has called them, and below the frame cap after that thread has
  begun the next frame. While the marker for a submission's start was made by the title's thread
  at its origin event, one report in four to eight of a run at 48 fps had the frame's present
  start and no time of the driver's or the card's, and the report after it began on the card
  before that present and held a frame time of about two frames: the frame's work had counted in
  the next. About half the readings were unusable (22 to 32 of 62 usable in five seconds, 120 to
  160 frames without a reading). At the frame cap,
  where the title's thread waits for its clock and the line catches up, every reading was usable.
  With the marker made by the line's thread, in the line's order (`submit_begun`), every reading
  in play was usable held to four cores too (62 of 62).
- The driver goes on filling the reports while its low latency mode is paused (the sleep mode
  given with low latency off and the markers on).

## What the pause does to the frame rate here

Held to four cores at 1920x1080, where the card was half idle and the game ran below its 60 fps
cap, the frame rate was the same with the sleep before every tick (`TEMPO_REFLEX_CPU_SLEEP=always`,
`rs60`), with the automatic policy (`rs62`) and with no sleep and the mode paused (`never`,
`rs63`): 49 to 51 fps in the light view and 36 to 37 in the heavy one. The driver's sleep cost no
frames in that scene. The stretches the automatic policy began there were short (2 to 48 ticks):
frames that end early wait for the title's clock, which ends a stretch as the frame cap does. The
display was asleep in these runs, so the card ran at a lower clock than with it on.
