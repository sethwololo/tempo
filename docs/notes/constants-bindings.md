# What a table's view read as constants is best bound as

## The programs read these views at fixed places, and little of each

Of 1,270 programs taken evenly from those saved from play, 991 read some buffer view of a table by
scalar loads alone: 20,884 loads, every one at an offset fixed in the code and the same for every
lane. (The views are chosen by that; loads at computed offsets are not among them.) The program in the middle of each stage:

| Stage | Such views | Loads of them | Rows of 16 bytes | Texture reads | DXIL instructions |
|---|---|---|---|---|---|
| Pixel | 3 | 13 | 9 | 21 | 1,973 |
| Compute | 6 | 70 | 21 | 90 | 11,502 |
| Mesh | 1 | 4 | 4 | 0 | 1,605 |
| Vertex | 1 | 4 | 4 | 0 | 112 |

In the city the layer binds 8 to 28 thousand of them a frame, and 7 to 14 thousand constant views.

Source: observed, 2026-12-25 — the renderer form's translations, and the layer's counts in the logs
of 2026-12-22 and 23.

## On NVIDIA a root CBV read at a row the program adds to loses least

The same work was drawn with its constants bound in three ways. *Fixed*: a root CBV on 256 bytes, its rows
named in the code. *Shifted*: a root CBV that begins up to 240 bytes before the view, the rows between
added to each row from a root constant (the layer's `USER_PROMOTED_SHIFTS`). *Root SRV*: a raw buffer by its
address, on any dword. Card time against *shifted*, on an RTX 4090 (driver 32.0.16.2147), medians of five runs:

| Work | Fixed | Root SRV |
|---|---|---|
| Full screen, pixel program of the middle kind | −0.2 to −0.1 % | +1.5 to +2.1 % |
| 4,000 draws, the same program | 0 to +0.1 % | +0.6 to +0.7 % |
| Compute program of the middle kind | −1.8 to −1.4 % | −3.7 to 0 % |
| Full screen, a program that does nothing but read constants | 0 | +39 % |
| Compute, likewise | +1.3 % | +33 % |
| 4,000 draws of 512 triangles, a pixel program that only reads constants | **+158 %** | −15 % |
| 4,000 draws of 32 triangles, likewise | **+111 %** | −56 % |
| 4,000 draws of 32 triangles, constants in the vertex program only | 0 | 0 |

So where draws are many and small, each view of a pixel program that is bound anew costs 7 to 24 ns
more *fixed* than *shifted*, and 2 to 3 ns less as a *root SRV*. A row the driver knows when it compiles
seems to make it bind the buffer itself instead of passing its address (inferred, not known).

On an AMD RDNA 2 (the graphics of a Ryzen 7 9800X3D, two runs) the three are within 0.1 % for programs of the
middle kind. *Shifted* loses only in programs that do little but read constants: 9 % in the pixel one, and
twice the time in the compute one.

Both forms of the translation therefore bind *shifted*. Constants that begin on 256 bytes are read the same
way, with no rows between.

Source: measured, 2026-12-25 — programs of our own made to that measure, the ways taken in turn in every
frame, the pictures compared (the same within 1 %). Vertex programs stand for the title's mesh programs.
Not measured in the title. Earlier, in the title at 4K: these views through root CBVs instead of
through the stage's list, +6.6 % frames a second for constant views and +9.2 % with buffer views (73ac1fa).
Used by: `tempo_shader::emit::lower` (`promoted`), `tempo_render::record` (`StagePlan`, `Recorder::whole`).
