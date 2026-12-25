# The native renderer

A second way to draw the title, beside the layer: the engine's own functions that write the
console's commands are replaced by ours, which record host D3D12 at once. Its code is
`crates/tempo-render`. Nothing of it runs in the game yet.

## Decision

Status: decided 2026-12-25; the design below is built and tested without the game first, and the
game's hooks come after.

**Context.** The layer (`tempo-gpu`) sees the title from the console's API down: the engine
records the console's commands, and the layer reads them back and records them again for the host,
in every frame. That second step is 26 to 28 ms of processor time a frame, spread over the threads
that do it (Ryzen 7 9800X3D, measured 2026-12-25). CoinTosser's renderer has no second step: the
engine's functions themselves are its own. Measured side by side on the same PC, on a quiet view
(a balcony, some 2,260 draws a frame, the Series X's settings), a renderer of that kind gave 8 %
more frames a second at 1080p with 12 logical processors, and 2 to 6 % more at 4K, where the card
is the limit; with 6 logical processors the two were even (2026-12-25). The street, crowds and driving were not measured.

**Decision.** We write a renderer of our own of that kind, in this tree's style, and keep the layer
beside it. A run takes one of the two at its start and never mixes them in a frame. The target is
the Series X's picture and settings; the reference for the picture is the layer.

**Alternatives.**

| | Why not |
|---|---|
| Keep only the layer and cut its cost | Each cut there gave 1 to 2 % of a frame, and the step itself stays. |
| Record single draws directly inside the layer | Tried on 2026-12-24: few bindings repeat (none of 22,889 equal to the one before, 14 % of the tables already made), and the layer's own state has to be kept beside it. |
| Take CoinTosser's renderer whole | 42,000 lines with its own system layer, settings and panels under them. Ours has the picture's fixes in its shader translator, which carry over. |
| A changed copy of the title's executable | Nothing of ours goes into the title's folder, and no changed copy of its program is made. |

**Consequences.**

- Two renderers to keep until one of them goes, against "one way per thing": accepted for the time
  both are needed.
- The native one is for one build of the title: a new build turns it off, and the layer runs, until
  its table is made again.
- Work in `tempo-gpu` on the card's side does not reach it. Work in the shader translator does.
- The gain is not proven. It is measured with our own code before anything is built on top of it.

## The parts

A core that decides and a shell that carries out, with an adapter to the engine at the edge.

```
tempo (takes the layer or the native renderer, at a run's start)
  └─ engine      the adapter: hooks, addresses and layouts of the title's structures
       └─ record     a recorder a context of the engine's: joins the two below
            ├─ core      decides: state, handles, allocators, barriers
            └─ d3d12     executes: device, queues, lists, heaps, pipelines
```

| Module | Knows | Must not know |
|---|---|---|
| `core` | plain rules over plain data; it may use the API's formats and states | COM objects, addresses of the title's, threads, a clock |
| `d3d12` | how the host does it | that there is a game |
| `record` | what is recorded, and in which order | where the engine keeps anything |
| `engine` | addresses, layouts and the order of the engine's calls | how the host does it |

The compiler does not hold modules of one crate apart; a test reads their sources and fails when
one names another above it, or when `core` names an object of the API.

**One crate.** Principle 4 of the architecture asks for a second user before a new crate. This one
is the exception: it builds and is tested without the 162,000 lines of `tempo-gpu`, and the two
must not lean on each other. What both will use (upscalers, HDR, frame generation, the overlay, the
present) leaves `tempo-gpu` a piece at a time, when the native renderer needs it.

**No trait for the backend.** There is one, D3D12.

**State has an owner** (principle 9). The renderer is a structure made at a run's start. The hooks
are plain functions and need one place to find it: that is the only `static`, and it is in `engine`.

**On the recording path:** no lock, no allocation, no question to Windows about memory, no count
that threads share, no text made. Each context of the engine's has a recorder with its own
allocators and counts, handed in when its list ends
([locks-on-the-recording-path.md](locks-on-the-recording-path.md)).

**Errors.** On the processor's side they are loud: an address or a byte that is not as expected
stops the native renderer from starting, with the values in the log, and the layer runs. On the
card's side work that cannot be made is left out with a reason (`core::SkipReason`) and counted, and
the frame goes on.

## The shaders' form

The programs come from the same translator as the layer's (`tempo-shader`), so the picture's fixes
(`emit/by_hash`, `hit_cells`, `young_light`) and the host's own ray queries hold in both: they act on
the console's program before it is lowered. A translation for this renderer is a variant of the usual
one, asked for by a scope (`tempo_shader::emit::renderer::as_renderer_form`) and kept in the shader
cache under a key of its own.

Most of what a renderer of this kind needs was there. The layer's programs already take lists of
heap slots where the console's take descriptors, constants already come as root constants and root
constant buffers, and images and buffers a stage always binds already have registers of their own.
Five things differ:

| | The layer's | The renderer's |
|---|---|---|
| A buffer that begins between two multiples of 16 bytes, read through a list | the bytes between are in a table by heap slot: one more read | the bytes are in bits 28 and 29 of the list's word |
| Constants | begin on 16 bytes, with a dword of shifts beside them | begin on 256 bytes, no shift |
| A buffer view read as constants, at offsets fixed in the code | through a list | a root view by its address (`t160` and up), its reach known |
| What a stage hands on | what the console's program declares | what the next one reads, where that matters: a pixel program declares the inputs it reads, and a mesh program past D3D12's limit is translated for its pixel program ([mesh-output-limit.md](mesh-output-limit.md)) |
| Where the engine's own views end in the heap | a number the layer picks for the card | 606,782 of 1,000,000 on every card, the layer's own number on a card with the largest heap |

A view that a program picks from the heap by an index it computes has no list word, so its bytes
still come from the table by slot.

Source: observed — over the 19,050 programs saved from play (9,683 vertex and pixel, 2,682 compute,
6,685 mesh), 2026-12-25: every one is emitted in this form, and the validator takes all but the 50
mesh programs past the limit, which fit once translated for their pixel program. The same 64 programs
trace their rays with the host's in both forms. None of the layer's own translations changed.
Used by: `tempo_shader::emit::renderer`, `tempo_gpu::shader_cache::{renderer_shader, renderer_mesh}`.

Checked by `tempo translate --renderer --validate` (a program at a time) and `tempo pairs` (the stages
of a pipeline together).

## The functions

Source: CoinTosser (GPL-3.0-or-later, `crates/hustler-pc/src/render/hooks.rs`, `hooks_rays.rs`),
for the places and what they do; observed: the first bytes of all 84 compared with the title's
executable, 2026-12-25, none differs.
Used by: `tempo_render::engine::functions`.

| Group | Functions | Ours in its place | Ours first, then the engine's | Only heard |
|---|---|---|---|---|
| Draws | 10 | 10 | | |
| Dispatches | 6 | 6 | | |
| Copies and clears | 3 | 3 | | |
| Queries | 5 | 5 | | |
| Barriers | 10 | 9 | | 1 |
| Order of lists and queues | 14 | 1 | 11 | 2 |
| Views, samplers, ready tables | 6 | 1 | | 5 |
| The frames' memory | 10 | 5 | | 5 |
| Buffers | 7 | 1 | | 6 |
| The frame's end | 1 | | | 1 |
| Ray tracing | 12 | 7 | | 5 |
| **All** | **84** | **48** | **11** | **25** |

Beside the functions, four calls are led elsewhere (the turn of the frames' memory, twice; the
description of a draw; the copy of a file's ray-tracing structure), one imported function is
replaced (the size of a structure), and some twenty numbers in the engine's code change (constants
on multiples of 256 bytes, where the console takes 16).

The layer has a hook of its own at 13 of the 84: the two ends of a segment (`0x5_7300`,
`0x9_4460`), the making, unlocking and release of buffers (`0x6_DC20`, `0x4E8_ABE0`, `0x4FA_FDB0`),
the three fills of a mesh's vertices (`0x9B_1CC0`, `0xF8_33E0`, `0x336_1680`), the write-back of the
caches (`0x4E4_B670`), the film player's picture (`0x532_F140`), a copy the processor reads
(`0x97_9650`), a view's place given back (`0x4FB_0580`) and a structure's memory (`0xBF_AFB0`). At
two more it hooks the function where CoinTosser leads its call elsewhere (`0x267_84B0`,
`0x35A_3B80`). So the hooks need one table a mode, and a hook of the layer's for its own drawing is
not placed when the native renderer runs.

## What must hold

Eight rules. Each is an error CoinTosser's renderer had, or guards against
(`docs/PC_RENDER.md` there), and each has a test in the crate before the game's hooks are written.

| | Rule | What went wrong without it |
|---|---|---|
| 1 | View `n` of the engine's is in slot `n`, whatever the order of making and destroying | Programs index the heap by numbers out of the title's data. |
| 2 | An old record is never found at the address of a new object | A stencil's record came upon a buffer, and the device was lost. |
| 3 | Nothing is let go before the card is through with the last frame that could use it | Six frames of a loading screen pass in 25 ms, while a list of one thread takes 58. |
| 4 | Textures begin and end every list in the common layout; inside it, every read is behind the barrier it needs | Lists of many threads run in an order none of them knows. |
| 5 | Constants lie on 256 bytes, and a ring never hands out memory in use | |
| 6 | Of overlapping copies the newest bytes win | Two processors that write back a cache line cannot put old bytes over new; two that copy can. |
| 7 | The frames' memory does not turn over a copy that is still going on | Single frames drew with data two or three frames old, and a wrong view number lost the device. |
| 8 | Recording `n` contexts at once gives what recording them one after the other gives | |

## What it needs of a card

Shader model 6.6, resource binding tier 3, tiled resources tier 2, mesh shaders, DXR 1.1, enhanced
barriers, and memory of the card's that the processor writes in place (Resizable BAR). A card
without one of them, or another build of the title, runs the layer (`core::Features::lacks`).
