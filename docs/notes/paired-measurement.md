# Measuring a change inside one run

A change's cost is measured by alternating it while the layer runs (`TEMPO_AB`,
`crates/tempo-gpu/src/paired.rs`; read back by `tempo paired`, `apps/tempo/src/paired.rs`). This
note holds what was measured about the noise, the frame-rate cap and the measures themselves.
Everything here is observed on one machine (Ryzen 7 9800X3D, RTX 4090, Windows 11), 3840x2160, the
title's own upscaler unless said, the game standing still; runs `rs64` to `rs75` of `local/`,
2026-12-20.

## Two runs differ by more than most changes are worth

- Two runs of the same program at one place, DLSS and Ray Reconstruction on (`rs64`, `rs66`): the
  median time between presents was 19.07 and 18.63 ms in one view, 21.4 and 20.9 ms in another: 0.4
  to 0.5 ms apart with nothing changed.
- Inside one such run the 5-second windows of one view stayed within 0.05 ms of one another in the
  lighter view and 0.1 to 0.2 ms in the heavier.
- After a save loads in a street, the frame time falls for one to two minutes before it settles
  (`rs72`: 18.9 ms in windows 12 to 15, 16.7 ms from window 28 on, windows of 4 s; `rs73`, held to
  twelve logical processors: settled from window 40). A measurement starts after that
  (`tempo paired --from`).

## Under the frame-rate cap the time between presents says nothing

- At the cap of 60 the street holds it, on all sixteen logical processors (`rs72`) and on twelve
  (`rs73`): window medians of 16.64 to 16.69 ms, the cap's 16.667, whatever the frame cost.
- What the frame has to spare is not slept in the title's wait for the frame's origin: with Reflex
  on through NVAPI that wait slept 0.000 ms a frame in every window of `rs74`. It is slept in the
  driver's sleep before the game tick (`crates/tempo-gpu/src/reflex.rs`). The window's line sums
  the two.
- The title takes a frame-rate cap that is none of its three: with 240 in its settings' field
  (`TEMPO_FRAME_RATE=240`) it still asks for a 16.667 ms interval, the layer's frame clock ticks
  every 4.167 ms, and frames came 15.55 to 16.25 ms apart (median 15.81 ms, 63 a second) in the
  same street (`rs75`), of which about 6 ms a frame in the driver's sleep: the card is what limits
  the rate there. Not tried in motion or for long; it is a way to measure, not a setting.

## The measures

- Time between presents, without the cap (`rs75`, quartets of 4 s windows after the first minute
  and a half): the same-side differences reach 0.22 ms on the median and 0.30 ms on the mean; the
  paired differences have a deviation of 0.05 and 0.10 ms. A change must be worth about a quarter
  of a millisecond to clear this rule in a run of four minutes.
- The process's processor time is no measure: 152 to 181 ms a frame from one window to the next of
  the same side (`rs75`; 142 to 195 in `rs72`), ten of sixteen logical processors' worth, most of it
  the title's own threads; its same-side differences reach 20 to 44 ms.
- A control (`rs72`, `TEMPO_AB` naming a switch nothing reads, 14 quartets): no measure cleared its
  noise; the median between presents differed by +0.012 ms between the sides.

## A first use

`TEMPO_TAKEN_WRITTEN_PAGES` (`crates/tempo-gpu/src/shadow.rs`; read at each close, 1,489 reads a
window), without the cap (`rs75`, 10 quartets): on is −0.043 ms on the median between presents
(below zero in 8 of 10 quartets) and −0.059 ms on the mean; neither clears the noise. What it
saves, 0.3 to 0.5 ms of the title's threads' time a frame by its own counters, is not on the path
that sets the frame rate in that street, where the card does.
