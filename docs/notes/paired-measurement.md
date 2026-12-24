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

- Time between presents, without the cap, quartets of 4 s windows after the first minute and a
  half: the quartets' paired differences of the median lie within about 0.1 ms of their own median
  (`rs75`: from −0.218 to +0.196, eight of ten between −0.105 and +0.007; `rs76`: −0.205 to
  +0.042). An effect of a tenth of a millisecond can clear zero in a run of four minutes.
- The frame's own time (the mean between presents less what was slept for the pace) spreads wider,
  a few tenths of a millisecond from quartet to quartet, and sees what the time between presents
  cannot where the card limits the rate: time taken off the processor's side.
- The process's processor time is no measure: 152 to 181 ms a frame from one window to the next of
  the same side (`rs75`; 142 to 195 in `rs72`), ten of sixteen logical processors' worth, most of it
  the title's own threads; its quartets' differences ran from −27 to +34 ms in these runs.
- A control (`rs72`, `TEMPO_AB` naming a switch nothing reads; the cap of 60 held): the quartets'
  differences of the median between presents, from window 28 on, were −0.014 to +0.042 ms, with
  zero inside their median's interval (−0.008 to +0.022).

## Short windows

With the cap out of the way, a scene that moves by itself (a city street with traffic and people)
drifts by more in a quartet of 5-second windows than a small change is worth. Windows of 1.2 s with
0.2 s not counted (`TEMPO_AB=<switch>:1.2:0.2`) put 22 to 24 quartets into two minutes. Measured
2026-12-24 in a city view at 1920x1080, 70 to 85 frames a second, the process held to 12 logical
processors: in seven runs of eleven the interval of the mean between presents was 0.07 to 0.5 ms
from end to end, and that of the processor time a frame, which says little in long windows, 3 to
7 ms; in the other four they were 1.0 to 1.4 ms and 8 to 21 ms (the scene itself moved more). Two
runs with 3 s windows, 1 s not counted, had 11 quartets in the same time and 0.7 and 1.2 ms.

0.2 s are 15 frames there: enough for a switch that changes what the threads do within a frame,
not for one that changes what a cache or a pool holds.

## The rule

The effect is the median of the quartets' paired differences, and it clears zero when zero is
outside that median's interval by the sign test (19 in 20; six quartets at least). A first rule,
after PengVIn's replay measurements, asked the paired median less three deviations to be beyond
what the differences between the two windows of one side reach. In a replay each side repeats
exactly; in a running game those same-side differences hold the scene's drift, which the paired
difference cancels: in `rs76` they reached 0.52 ms while the switch was faster in 9 quartets of 10,
and the rule called that noise.

## First uses

Both switches are read at each use; without the cap, 10 quartets each, from window 28.

- `TEMPO_BUFOBJ_WRITTEN_PAGES` (`crates/tempo-gpu/src/shadow.rs`; 11,332 reads a window; `rs76`):
  on is −0.107 ms on the median between presents, below zero in 9 quartets of 10, interval −0.141
  to −0.013: clears zero. The frame's own time is −0.480 ms (interval −0.938 to −0.122). The mean
  between presents, −0.102 ms, does not clear (−0.204 to +0.008).
- `TEMPO_TAKEN_WRITTEN_PAGES` (the same file; 1,489 reads a window; `rs75`): on is −0.043 ms on
  the median between presents (below zero in 8 of 10), interval −0.105 to +0.007: does not clear.
  What it saves, 0.3 to 0.5 ms of the title's threads' time a frame by its own counters, is not on
  the path that sets the frame rate in that street, where the card does.
