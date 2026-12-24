# Long frames while driving

Flights of a fixed route over the city at driving speed (172 s, 3840x2160, the title's own upscaler,
RTX 4090, Ryzen 7 9800X3D, Windows 11 26300), measured on 2026-12-24 with the layer's frame lines
and with recordings of Windows' event tracing (samples of the processor every millisecond, every
context switch with its stack). A long frame is one over 1.5 times the median of the 41 frames around
it.

## What a long frame is made of

- The card is not the cause: in frames of 30 ms and more it works its usual 16 ms or so and stands
  about 19 ms with nothing sent to it.
- No pipeline is made or waited for in them, and hardly any memory of the card's is made.
- The processor is full: the storage reads of the streaming, their placement and the title's jobs come
  together, and 8 to 12 ready threads stand without a processor. The threads that translate the
  title's lists are among those put off. No single thread or wait holds most of these frames.
- Identical runs differ by up to 1.7 times in their count of long frames (1.1 to 1.9 a second), so
  two runs do not compare a change. The two sides below alternate inside one flight; the mean is that
  of the pairs, with minus without.

## What was tried

| change | long frames a second, without / with | mean frame |
|---|---|---|
| the storage's workers below normal priority | 1.41 / 1.47 | +0.20 ms (±0.13) |
| the driver's Reflex sleep left out | 2.95 / 6.70 | +0.20 ms (±0.23) |

Neither is in the code. The sleep keeps the pace even here, though the processor is what limits.

## A read back from the card

The title reads the start of some textures itself, as a table of rows of dwords (`apps/tempo`
`mips.rs`, `rows_from_memory`). Its memory of a loaded texture is gone by then and the texture is the
card's, so the layer read it back: the title's thread stood 6 to 10 ms behind the graphics queue,
about five times in a flight.

All textures read so were one row high, one level, 256 or 1024 texels of four bytes, asked for 59 ms
to 2.0 s after their load, with 34 to 1214 other loads between. The layer keeps the bytes of a loaded
texture one row high when it is placed (at most the table's size, a few KiB). Every table of a flight
compared with the one read back from the card was the same, and none was read back any more.
