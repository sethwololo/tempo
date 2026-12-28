# The native renderer

A second way to draw the title, beside the layer: the engine's own functions that write the
console's commands are replaced by ours, which record host D3D12 at once. Its code is
`crates/tempo-render`. In the game the arguments of draws and dispatches are ours so far (below, "In the
game, a function at a time"); the rest of a frame is the layer's.

It is on by default on NVIDIA's cards since 2026-12-27, after it was played there; on another maker's it is
an option (`native_renderer`, `TEMPO_NATIVE=1`) until it is played on one.

## Decision

Status: decided 2026-12-25. The programs' form, the core and the D3D12 side are built and tested
without the game; the game's hooks come after.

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
Three things differ:

| | The layer's | The renderer's |
|---|---|---|
| A buffer that begins between two multiples of 16 bytes, read through a list | the bytes between are in a table by heap slot: one more read | the bytes are in bits 28 and 29 of the list's word |
| What a pixel program takes | the inputs the console's program declares | the inputs it reads |
| Where the engine's own views end in the heap | a number the layer picks for the card | 606,782 of 1,000,000 on every card, the layer's own number on a card with the largest heap |

In both, a mesh program past D3D12's limit is translated for the pixel program it draws with, which then
declares only the inputs it reads ([mesh-output-limit.md](mesh-output-limit.md)).

A view that a program picks from the heap by an index it computes has no list word, so its bytes
still come from the table by slot.

What a table's views read as constants are bound as is the same in both: a root constant buffer that may
begin up to 240 bytes early, with the rows between in a dword. The renderer's constants begin on 256
bytes and its buffers have an address, so for a while its programs read the first at fixed rows and the
second through root SRVs. Measured, the first is the slowest way there is for many small draws on NVIDIA,
and the second gains nothing in programs of the usual kind ([constants-bindings.md](constants-bindings.md)).

Source: observed — over the 19,050 programs saved from play (9,683 vertex and pixel, 2,682 compute,
6,685 mesh), 2026-12-25: every one is emitted in this form, and the validator takes all but the 50
mesh programs past the limit, which fit once translated for their pixel program. The same 64 programs
trace their rays with the host's in both forms. None of the layer's own translations changed.
Used by: `tempo_shader::emit::{renderer, handed}`, `tempo_gpu::shader_cache::{renderer_shader, renderer_mesh}`.

Checked by `tempo translate --renderer --validate` (a program at a time) and `tempo pairs --renderer`
(the stages of a pipeline together; without `--renderer`, the layer's form).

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

## In the game, a function at a time

The hooks go in one after another, and until the last is there a frame is made by both: ours write
into the same notes of a list that the layer translates (`tempo_gpu::defer`), at the place where the
engine's function would have recorded. So each function can be compared with the layer in the game, on
the same frame if need be (`TEMPO_AB=TEMPO_NATIVE`), and what one of ours does not know yet goes to the
engine's.

| | Ours | What it saves |
|---|---|---|
| A draw's arguments (`0x3_2130`) | `apps/tempo/src/native.rs`, `tempo_gpu::native` | no table of views is written, read back and looked up: the words a pipeline's programs read are found from what the engine has bound |
| A dispatch's arguments, of a graphics context (`0x248_C2A0`) and of an asynchronous one (`0x248_C6B0`) | the same | the same |

What the engine does there: a table is filled again when one of its bits is raised or a pipeline with
another layout is set, 32 bytes an entry, whether the programs read the entry or not. All ten draws go
through it. A dispatch's works alike, with bits of its own: where one of them is raised, or the four
addresses at `0x4_79E0` of the context (`0x3_1D00` of an asynchronous one) are not nought, the tables
are bound again. Nothing else reads these addresses but the beginning of a list, which clears them; ours
clears them too, so that the engine binds what a later dispatch of its own needs. Source: observed, the title's
code read, 2026-12-25.

What has to be remembered between two draws, and what may not be:

- The record of a view the engine makes for one draw lies where the last one of its slot lay. So a word is
  known by the entry of a table, for as long as the table shows the same, and never by the address of its
  record.
- A third of the tables of dispatches are read again because the pipeline changed and not the table:
  only the entries that the last ones did not read are looked for.

Measured 2026-12-25 on a street in the rain, 9,300 to 9,500 draws a frame, 1920x1080, 12 logical
processors of a Ryzen 7 9800X3D with an RTX 4090, runs in turn: 64.5 and 65.1 fps with it, 62.8 and 62.5
without; the threads that record the host's lists 184 and 185 million cycles a frame against 203 and 203.
Of 9,500 draws some 200 are left to the engine's function: half by a quad mask, half recorded into lists
whose calls are not written down.

With the dispatches, the same night, on the same street at 16:00 for 66 seconds, the switch turned on and off
every second (`TEMPO_AB=TEMPO_NATIVE:0.8:0.2`, 17 quartets, 9,680 draws and some 2,700 dispatches a frame): a
frame takes 16.68 ms without and 0.82 ms less with it (0.75 to 0.91, less in all 17), and 11.0 ms less of
193 ms of processor time.

Against version 0.7.0, which has neither this nor what the layer itself gained on the way there (lists of
tables by words, a plan for each pipeline, pieces of 512 draws, buffers and signatures lent), 1920x1080, 12
logical processors, four runs of each in turn, 2026-12-26:

| | 0.7.0 | With `TEMPO_NATIVE=1` | |
|---|---|---|---|
| A street in the rain | 59.95 fps | 63.98 fps | +6.7 % |
| A street at night with a crowd | 46.6 fps | 50.5 fps | +8 % |
| A drive | 49.3 fps | 52.75 fps | +7 % |
| The balcony, six runs of each | 75.3 fps | 78.0 fps | +3.6 % |

The draws a frame are the same within 4 % (on the streets 9,550 and 9,520, 8,730 and 8,940, 7,880 and 8,160),
and the native runs have the more where they differ by over 1 %.

On the streets the threads that record the host's lists take 37 % fewer cycles. The balcony is the
view on which a renderer of this kind gave 8 %: ours is short of that there. One program alone gives 67 to 86
fps on it from run to run, by whether a thread of Windows' own `System` process is busy beside the game, so
its number is the weakest of the four. For five minutes each at 3840x2160 the balcony (69.0 fps) and the three
streets (67.3, 53.7 and 58.1) ran without an error, the card's memory steady.

Set as the Series X (3840x2160 with the title's own upscaler, its own picture, no limit of frames, HDR off), 16
logical processors, all that came after 0.7.0 against it, two runs of each in turn, the built-in benchmark's
eight scenes, 2026-12-27:

| | 0.7.0 | The native renderer on | |
|---|---|---|---|
| Hotel pool | 52.7, 51.9 fps | 56.1, 54.0 fps | +5.3 % |
| Avenue at night with a crowd | 50.7, 51.2 | 52.3, 52.3 | +2.7 % |
| Street in the rain | 65.5, 64.4 | 65.9, 65.6 | +1.2 % |
| Street at noon | 61.2, 60.2 | 63.9, 63.6 | +5.1 % |
| Beach | 71.3, 73.0 | 72.6, 74.8 | +2.2 % |
| Inside a house | 66.8, 66.9 | 67.7, 68.3 | +1.8 % |
| Wild country | 70.0, 69.5 | 70.6, 70.0 | +0.8 % |
| A drive | 54.8, 55.8 | 57.7, 57.7 | +4.4 % |
| All, by the time of a frame | 60.6 | 62.5 | +3.0 % |

The picture, 2026-12-26: sixteen views standing still (day, night, rain, glass, rooms, water, neon), the switch
turned every second while each is shown, the median of each side's photos. In all of them the two sides differ
by about as much as two halves of the same side do, and no side's pixels change more in time than the other's. The
same drive photographed at the same fifteen instants is as sharp with it as without. Against 0.7.0, one run
against another, the median difference of blocks of 8x8 pixels is 0 to 2 of 255 in fifteen views; what
differs is traffic, people, leaves and clouds. In the sixteenth, a hall whose stage lights turn and change colour,
it is 3 to 4, between runs with as many people in it: the title fills it or not from run to run.

What holds it there is `TEMPO_NATIVE_CHECK=1`: the engine's function runs behind ours, and every word, record,
root and bound view of the two is compared. It found what the photos had not shown, some 350 entries a
frame at a pool: a buffer that one pipeline reads by its bytes and the next by its view was an empty view
to the second. Since that is mended nothing differs in the sixteen views, at up to 280,000 words a frame.

Tried and left out, 2026-12-26: the small lists that follow each other in one submission joined into one of the
host's (some 107 a frame): no gain by pairs, +0.05 ms at 1920x1080 and -0.006 and +0.12 ms at 3840x2160.

## What must hold

Eight rules. Each is an error CoinTosser's renderer had, or guards against
(`docs/PC_RENDER.md` there), and each has a test in the crate, written before the game's hooks.

| | Rule | What went wrong without it | Kept by | Tested by |
|---|---|---|---|---|
| 1 | View `n` of the engine's is in slot `n`, whatever the order of making and destroying | Programs index the heap by numbers out of the title's data. | `core::Views` | `view_n_is_in_slot_n_whatever_the_order` |
| 2 | An old record is never found at the address of a new object | A stencil's record came upon a buffer, and the device was lost. | `core::Handle`, `core::Objects` | `an_old_record_never_finds_a_new_object` |
| 3 | Nothing is let go before the card is through with the last frame that could use it; a list that is left behind never runs | Six frames of a loading screen pass in 25 ms, while a list of one thread takes 58. | `core::Frames`, `core::Leaving` | `nothing_goes_before_the_card_is_through_with_the_last_list_that_could_use_it`, `a_list_that_does_not_end_is_given_up_and_never_runs`, and with a card `what_is_given_up_under_an_open_list_stays_until_the_list_is_through`, `a_list_that_does_not_end_is_left_behind`, `what_the_card_is_not_through_with_is_not_written_again` |
| 4 | Textures begin and end every list in the common layout; inside it, every read is behind the barrier it needs | Lists of many threads run in an order none of them knows. | `core::Uses` | `lists_in_any_order_find_every_texture_as_they_need_it`, and every scene, with the debug layer |
| 5 | Constants lie on 256 bytes, and memory in use is never handed out | | `core::Pages`, `core::ListMemory` | `the_frames_memory_hands_out_nothing_that_is_in_use`, `a_new_list_has_memory_of_its_own`, `what_is_put_in_a_frame_stays_for_all_its_lists` |
| 6 | Of overlapping copies the newest bytes win | Two processors that write back a cache line cannot put old bytes over new; two that copy can. | `core::Copies` | `of_copies_over_each_other_the_newest_bytes_win` |
| 7 | The frames' memory does not turn over a copy that is still going on | Single frames drew with data two or three frames old, and a wrong view number lost the device. | `core::FrameCopies` | `a_heap_does_not_turn_over_a_copy_that_goes_on` |
| 8 | Recording `n` contexts at once gives what recording them one after the other gives | | `record::Recorder` | `a_scene_recorded_by_many_threads_is_the_one_a_loop_over_the_pixels_gives` |

The rules' own tests run random sequences against a plain model of what should be; the seeds are the
same in every run, and one that fails is printed. The scenes run on Windows' software adapter and on
the PC's card, and are compared pixel by pixel with a loop that draws the same by hand; whatever the
debug layer says fails them. Each rule was also broken on purpose, in 36 ways, to see that a test
notices (2026-12-25).

Rules 6 and 7 are decided and tested, but nothing copies by them yet: what is to be copied, and
when, comes with the engine's hooks.

## How a frame goes

- **A recorder asks others only when it has to**: to begin a list, for an object it has not met
  (it keeps those it has), and for 64 KiB of the frames' memory at a time. Between those a draw takes
  no lock.
- **A list is known from its beginning.** What is given up stays until every list begun by then was
  submitted and is through. A frame count alone does not say that: a list may be open through many
  frames.
- **A list that does not end is left behind.** After ten seconds and a hundred frames (`core::PATIENCE`) it
  keeps nothing any more, or memory would run out; and should it end after all, it is not run, for what it
  names may be gone (`Renderer::waiting` counts both). CoinTosser lets go after ten seconds, too. Where the
  frames' memory has run out already, and draws are left out for it, one second and thirty frames are
  enough (`core::HURRY`).
- **The frames' memory comes back by the frame.** A page is written for one list alone, but what is in it may
  be read by the other lists of its frame, so it waits as an object does that was given up. The host's
  list itself is used again as soon as the card is through with it.
- **An object goes in two steps.** When the lists that knew it are through, its slots in the heap are
  made null, for the engine's data may name them still; its memory goes when the lists recorded
  until then are through as well.
- **Nobody hands a slot what it is to show.** A slot is told to look again, and looks while nobody
  else can (CoinTosser's idea).
- **Pipelines are made by threads of their own**, each once. A draw whose pipeline is not there is
  left out and counted, or waits: the engine draws many things once and keeps the result, and only
  its hooks can tell which (`record::Unready`).
- **A draw that lacks something is left out before it reaches the list**, with its reason: no
  program, no argument at a place its programs read, no memory, an object that is gone.
- **Constants behind a view's end read as noughts**, as on the console. A root view has no end, so a view of
  nothing is bound to noughts, and one shorter than what is read of it, or not on a row of 16 bytes, is
  copied on the card with noughts behind it (`Recorder::whole`), once until memory is written again. The
  copy costs a wait; `Renderer::copied` counts them. The layer binds 5 to 52 views of nothing a frame
  (logs of 2026-12-22 and 23); how many are short is not known yet.
- **A lost card is noticed by its fences**, which pass everything at once: the queues go on taking
  lists and report nothing. It is said once, and no list is begun any more.

Not there yet: rays, samplers from a heap, queries, indirect draws, copies from texture to texture,
strides and shifts by slot, title memory read by address. A program that asks for one of the last
three is refused by name when its pipeline is planned (`record::StagePlan`).

## What it needs of a card

Shader model 6.6, resource binding tier 3, tiled resources tier 2, mesh shaders, DXR 1.1, enhanced
barriers, and memory of the card's that the processor writes in place (Resizable BAR). A card
without one of them, or another build of the title, runs the layer (`core::Features::lacks`).
