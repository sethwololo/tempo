# What the page "For this PC" goes by

The launcher and the menu over the game list the options where the computer speaks for another choice
than the one made (`tempo_game::settings::advice`). They change nothing by themselves, and the
defaults stay the title's. Each rule stands on one of the measurements below, or on how the thing
works; what was not measured has no rule.

All of it was measured on one computer (GeForce RTX 4090, Ryzen 7 9800X3D, Windows 11, build
1.0.2.1 for the Series X), on 2026-12-21, standing still in the same street with the title's own
settings but for the one looked at. On another card or processor the figures are a start, and the
page says so.

## The card's memory by the size of the picture

The memory the layer holds on the card, a minute or more after the street came up, with the size
chosen before the start:

| Output | Rendered at | Memory |
|---|---|---|
| 1920x1080 | 1280x720 | 6.0 to 6.5 GB |
| 2560x1440 | 1706x960 | 6.8 to 7.0 GB |
| 2560x1440 | 2560x1440 | 8.1 to 8.3 GB |
| 3840x2160 | 2560x1440 | 8.2 to 8.3 GB |
| 3840x2160 | 3840x2160 | 10.8 GB |

A size changed while the title runs gives back less (7.7 GB at 2560x1440 after 3840x2160): the title
keeps what it made for the larger one. Lower texture detail freed nothing here: the title fills the
memory a large card has.

So a card of 8 GB with an output of 3840x2160 or more is told of 2560x1440. How the title runs on
such a card was not seen.

## The card's time for a frame, by the limit

| Output | Rendered at | At 30 a second | At 40 | Without a limit |
|---|---|---|---|---|
| 1920x1080 | 1280x720 | | | 12.1 to 12.8 ms |
| 2560x1440 | 1706x960 | 13.5 ms | | |
| 2560x1440 | 2560x1440 | 15.4 ms | 12.8 ms (DLSS, performance) | |
| 3840x2160 | 2560x1440 | | | 14.8 ms |

At 60 a second with an output of 3840x2160 the card took 16.1 ms, and 14.8 ms with no limit: a card
left idle part of each frame lets its clock down and takes longer for the same work. The time it takes
under a low limit is more than it would take under a higher one, so a higher limit is spoken for where
that time fits in the shorter frame, with nothing kept back.

The minute the page goes by is the last one played: twelve stretches of five seconds, at least six,
without those the menu was open in, begun anew at each change. The frame rate is its median, the
card's time the one that nine in ten stayed under.

## Six cores

With the program held to 6 cores and 12 threads of the same processor, no limit and an output of
1920x1080, the street ran at 57.5 frames a second; with people and traffic at 50% from the start, at
67 (2.6 ms less a frame). The density goes for the ones yet to come: changed in the menu, it hardly
moved the frame rate, as those already in the street stay until the player moves on. At 0% from the
start the street is empty (3,606 draws a frame, not about 5,450).

At the console's 30 a second the six cores have time to spare, so the page only speaks for it from a
limit of 60, and not where the last minute held the limit.

## Without a measurement

- The card maker's own upscaler (DLSS on an RTX card, FSR on AMD's, XeSS on Intel's), where a run
  finds it: the title's own makes no pixels past two thirds of the output
  ([title-render-size.md](title-render-size.md)).
- HDR, where Windows has it on for a monitor.
