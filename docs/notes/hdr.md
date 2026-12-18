# The title's HDR output

What the title does with an HDR display, and which of its own settings shape its HDR picture.
The layer's side (the swap chain's colour space, the planes, the panels) is in
`tempo_gpu::hdr`. Addresses are offsets in the title's image; the settings block is the one of
`tempo_game::settings` (0x6F8 bytes, its graphics part at +0x460).

## The title asks whether the display is in HDR once, as it starts, and a frame reset does not ask again

The title calls `XDisplayTryEnableHdrMode` six times, all in the first four seconds of a run.
One call uses the answer: at +0x5a38971, in the set-up of an object that holds what the display
can do, with a pointer to the three luminances. On `Enabled` it sets bit 2 of the flags at
+0x268 of that object, keeps the luminances at +0x274 and lists three formats for the display's
modes in place of one (R8G8B8A8 alone; with HDR also R10G10B10A2 and R16G16B16A16F). The other
five calls (+0x2481d68, before the display's modes are listed) pass no pointer and do not read
the result.

A frame reset raised two minutes into a run made no further call, and the title's back buffer
stayed R10G10B10A2 in the HDR10 colour space. So the answer says what the display can do, for
the whole run: HDR output cannot be turned on or off while the title runs, and the `hdr` row is
taken at the start.

Source: observed — 2026-12-18, a build that logged the return addresses of each call and raised
the title's frame reset 95 s into a run (Windows' HDR on, display peak 1400 nits); the two call
sites disassembled. The function and its result: `docs/notes/game-runtime.md`.
Used by: `tempo_game::settings` (the `hdr` row is given at the launch),
`tempo_hle::modules::display`.

## Three numbers of the graphics settings shape the HDR picture, and a change of one is taken at once

In the settings block, as unsigned 32-bit numbers:

| Offset | What | Title's own value | In a run on a 1400-nit display |
|---|---|---|---|
| +0x474 | brightness, 0 to 100 | 50 | 25 |
| +0x484 | peak, in nits | 1000 | 1400 |
| +0x488 | black level, 0 to 100 | 50 | 15 |

The first two applies of a run carry the title's own values; the third, about two seconds in,
carries the second column's, the peak being the display's maximum as the layer answered it.

Each was changed while the title ran, through the settings manager's set, and the frame the
layer presents was captured (PQ code values, decoded to nits; a night street, 3840x2160, the
other two numbers as in the last column):

| Changed to | Darkest | Median | 99.9th percentile | Brightest |
|---|---|---|---|---|
| (none: 25, 1400, 15) | 0.0012 | 0.22 | 222 | 585 |
| brightness 0 | 0.0015 | 0.08 | 100 | 313 |
| brightness 50 | 0.0008 | 0.60 | 527 | 1311 |
| brightness 100 | 0.0008 | 1.21 | 876 | 1468 |
| peak 400 | 0.0010 | 0.31 | 153 | 247 |
| black level 0 | 0 | 0.19 | 221 | 585 |
| black level 50 | 0.037 | 0.30 | 215 | 586 |
| black level 100 | 0.48 | 0.84 | 213 | 585 |

None of the three raises the manager's restart flag: the change is in the picture within the
next frames, with no frame reset. The block has more numbers beside them (+0x470, 1; +0x478,
600; +0x47c, 1000; +0x480, 0 then 1 at the third apply). Setting +0x470 to 0 raises the restart
flag and a frame reset follows, with no change in the picture; setting +0x480 to 0 changes
nothing seen.

Source: observed — 2026-12-18, a build that changed one field of the manager's current block at
set times and handed the copy to the manager's set; frames captured as 16-bit PNGs of the PQ
codes (`tempo_gpu::capture`) and read with a script (2 % of each border left out; SMPTE ST 2084
decode, BT.2020 luminance). GeForce RTX 4090, Windows' HDR on, display 1400 nits. The lead to
the four offsets: larp-more-better (`crates/larp-hle/src/native_settings/rows.rs`,
GPL-3.0-or-later) takes the title's own HDR rows out of its menu by the fields they are bound
to (+0x470, +0x474, +0x484, +0x488).
Used by: `tempo_game::settings` (`hdr_brightness`, `hdr_peak`, `hdr_black_level`).

## At the start the three numbers do not always reach the picture until one of them changes

In four of six runs the frames of the world, before anything was changed, were not the picture
of the block's values (25, 1400, 15): no black level (darkest 0), the brightest at 630 nits and
the median near 0.37 nit, against 585 and 0.22 in the other two runs and in every run once one
of the three numbers had been set. A run with the rows set to brightness 50, peak 1000 and
black level 0 gave those same figures (darkest 0, median 0.35, brightest 630), so the picture
of the four runs is the title's own brightness and peak with no black level: the values of the
third apply had not reached it. Setting +0x480 or +0x470 did not bring them in; setting the
brightness, the peak or the black level did, all three at once.

So the layer hands the manager the brightness one off and, a frame later, back, once the title
presents in HDR10:

| Runs | Darkest, nits | Brightest, nits | Runs with the block's values in the picture |
|---|---|---|---|
| six, as the title starts | 0 or 0.0012 | 630 or 585 | 2 of 6 |
| three, with the brightness handed over again | 0.0012 | 585 to 586 | 3 of 3 |

Source: observed — the runs of the entry above (their first captured frames of the world), and
2026-12-18, three more runs of the same scene with the hand-over, each logging the three values
it gave (25, 1400, 15), and one with the three rows set.
Used by: `tempo_hle::settings` (`hdr_again`).
