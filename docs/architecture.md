# Architecture

## The tree

Since 2026-12-08 the code is CNF's larp, renamed (CLAUDE.md, Code base). Its crates, from the
title's side down:

| Crate | What it is | Lines |
|---|---|---|
| `apps/tempo` | The command line: `run` (the title), `benchmark` (its scenes flown through and measured, `scenes.txt`), `check` (this computer), `precompile` (pipelines of earlier runs), `translate` and `shader-info` (shaders offline; `translate --record/--against` compares a census with an earlier one), `pairs` (the stages of whole pipelines, for the native renderer), `inspect`, `census`, `lib-exports`, `config`. The title-specific hooks it places at a run's start, and the Agility runtime's choice. | 16k |
| `apps/tempo-launcher` | The window over `tempo`: game, profile, options, settings, the mods folder, the benchmark and its results, caches, the vendors' runtimes, the run's log, and tempo's own update from its releases. | 7k |
| `tempo-loader` | Maps the title's image as a module of our process, binds its imports, runs its entry point and threads; traps an unimplemented import by name. | 7k |
| `tempo-hle` | The console's system APIs the title imports (memory, files, threads, input, audio, storage, the store, users, the graphics runtime's entry points), with the profile picker and the settings menu. | 45k |
| `tempo-gpu` | D3D12.X on host D3D12: the title's command lists, resources, descriptors and pipelines as host objects; title memory's host copies; upscaling, frame generation, Reflex; the overlay. | 162k |
| `tempo-render` | The native renderer: the engine's own graphics functions recorded straight on host D3D12, without the console's commands in between. In the game so far: the arguments of draws and dispatches, on by default on NVIDIA's cards ([notes/native-renderer.md](notes/native-renderer.md)). | 8k |
| `tempo-shader` | The console's shaders (DXBC containers with GFX10 code) translated to DXIL. | 81k |
| `tempo-formats` | Pure data formats: tiled texture layouts, BCPack, XMA2. | 6k |
| `tempo-game` | What is specific to the title: its builds, hooks by offset or signature, its settings' fields. | 11k |
| `tempo-pe` | Read-only PE32+ and COFF analysis. | 0.5k |
| `tempo-pipeline` | Offline conversion of user data with a content-addressed cache. | 0.1k |
| `tempo-core` | Paths, the guard that keeps title data out of the tree, logging, profiles, the title's manifest, the vendors' folders and signatures, the mods folder. | 1k |
| `tempo-switch` | The `TEMPO_*` switches: on/off, word, number and text values, each declared where it is read and read once; a test checks `switches.md` lists every one. | 0.6k |
| `tempo-opus`, `tempo-deflate` | libopus and libdeflate, built from their source folders, for the audio decoder and the storage emulation. | 0.3k |
| `tempo-tracy` | Tracy instrumentation, empty without the `tracy` feature. | 2.6k |
| `tempo-theme` | The look and the words the launcher and the overlay share: colours, fonts (Work Sans, Nordwand Mono, and Windows' own for the scripts they lack), egui's style, the mark, and the texts a player reads in each language (`text`: a text is named by an id, and each language, English too, is a JSON file of `locales/` built into the programs). | 0.9k, and nine files of texts |

A run (`tempo run <exe> --execute`): `tempo` picks the Direct3D 12 runtime, reads the title's
manifest and settings, and has `tempo-loader` map the image; each import binds to `tempo-hle`, to
the host where the console's API is the PC's, or to a trap. The title then runs natively on its own
threads. Its graphics calls reach `tempo-gpu` as method calls (its command lists' inline limits
are kept at zero), which records them on host D3D12, translating each shader through
`tempo-shader` and caching translations and pipelines in the cache directory.
[switches.md](switches.md) lists the environment switches.

The two largest types keep their methods by family in child modules, each an `impl` block of its
own: the emitter (`tempo-shader/src/emit/lower.rs`, `Lower`) in `emit/lower/` (inputs, memory,
operands, waves, LDS, scalar and vector ALU, descriptors, interpolation, images, exports, control
flow), and the host device and its lists (`tempo-gpu/src/host.rs`, `Host`, `HostList`) in `host/`
(the layer's own sends, the card's work, the submission, the device's removal, a list's uses and
its deferred work).

A translation is judged against a reference interpreter of GFX10 on the processor
(`tempo-shader/src/gfx10/exec/`, from PengVIn): programs of a few instructions, made by
`tempo-shader/src/harness/`, are run by it and by whatever else runs them (`harness::instructions::Runs`),
and the two ends must agree. `tempo-shader/src/emit/reference_tests.rs` runs them through this
tree's DXIL on the card, a lane a dispatch, and holds the list of the instructions that leave
their models there ([notes/reference-cases-on-the-card.md](notes/reference-cases-on-the-card.md)).

The layer's own passes around the title's programs (the planes' composition, the card's checks,
the ray-tracing buffers' decoding, frame generation's inputs, the sharpening, the overlay's glass)
are HLSL files of `tempo-gpu/src/hlsl/` (and `mvfg.hlsl`, `nis/`). `tempo-gpu/build.rs` has a row
a program and compiles each with `dxc` into the build's output, and `crate::hlsl::program!` gives
a pass its DXIL: the game compiles none of them (13 compilations and 296 ms of a start before,
measured in a street scene), and they are the same instruction set as the translations.
`TEMPO_LAYER_FXC=1` compiles the same text in the game with the older compiler, as before; the
driver cache's probe, whose text changes each start, always does.

A dispatch of the title's may run a second host pipeline that costs the card less and gives the same
(`tempo_gpu::pipeline::lighter`): a program of our own (`tempo-gpu/src/hlsl/own/`, written without sight
of the title's, [notes/own-shaders.md](notes/own-shaders.md)), or the title's with several of its thread
groups in one ([notes/thread-group-launch.md](notes/thread-group-launch.md)). The translation is as it
was and runs until the other is made.

A mesh program and its pixel program are translated again for one another where the usual pair is past
D3D12's limit or costs the card more than it needs to (`tempo_gpu::pipeline::fitted`,
`tempo_shader::emit::handed`): without what the pixel program does not read
([notes/mesh-output-limit.md](notes/mesh-output-limit.md)), or with 16-bit values two to a component
([notes/mesh-output-halves.md](notes/mesh-output-halves.md)).

A frame is kept to look at again by PIX's capture library (`TEMPO_PIX`, `tempo-gpu/src/pix.rs`):
the layer asks it for the frame after a present, and the file replays outside the game, event by
event, to the same picture ([notes/frame-replay.md](notes/frame-replay.md)). It replays the host's
calls, not the title's: it shows what a frame did, and does not run a changed layer over it.

## Principles

1. **One way to do each thing.** A feature a player chooses is a row of `tempo_game::settings`,
   shown by the in-game menu and the launcher. A `TEMPO_*` switch exists only for an experiment,
   is declared where it is read (`tempo-switch`) and is listed in [switches.md](switches.md); the
   inherited ones are folded into defaults or settings over time.
2. **Fail loudly on the CPU side.** An unimplemented import traps with its name (`dll!function`);
   an unexpected state panics with the values that made it unexpected. A stub that invents a
   value is a bug waiting months to surface. The GPU side is tolerant: work it cannot make is
   skipped and counted, and the frame goes on.
3. **Correct first, then fast.** Performance is measured by the batch of changes, with the
   built-in benchmark, set as the Series X at 3840x2160 with no limit of frames. A picture steadier or truer than the console's is the default, and the
   title's own stays a choice.
4. **Concrete types.** One function per console API method; a trait, a generic or a new crate
   needs a second real user first.
5. **Facts have sources.** What a value means, what the title does and what the hardware does is
   written in a note in [notes/](notes/) with its source (public, observed or measured), and the
   code cites the note.
6. **No network.** Nothing reaches an external server on the title's behalf: its network imports
   (sockets, HTTP) are implemented as offline and never passed through to the host. `tempo`
   itself makes no request. The launcher's downloads (the vendors' runtimes, tempo's releases)
   start on the player's click; the one request it makes unasked, which release is the latest,
   is a choice of its Updates tab.
7. **Known crates over our own code** where a maintained, fast one fits: `object` reads PE files,
   `windows-sys` calls Win32, `windows` calls COM (host D3D12), `log` writes the log, `anyhow`
   carries errors.
8. **Adapted code is credited.** Code from another project whose licence GPL-3.0 can take names
   its origin at the item and in [CREDITS.md](../CREDITS.md). Nothing of the title's (its code,
   its programs, its file names) and no table of unknown origin is in the tree.
9. **State has an owner.** What a subsystem keeps between calls is a structure with its
   operations as methods; the process has one, behind the subsystem's functions, and a test makes
   its own, so tests run side by side and reach what a process-wide `static` kept out of them. The
   inherited `static`s become such structures a subsystem at a time, first where a test needs a
   lock or cannot be written: the allocator of streamed memory (`tempo_gpu::pager`), the turns of
   the fed heap's direct path (`tempo_gpu::heapfeed`), the mouse on the menus and the carries of
   the XMA voices (`tempo_hle`). A `static` stays for the process's one, a switch read once, and a
   count that only a log line reads.

## Decisions the notes cite

The notes in [notes/](notes/) were written for an earlier, from-scratch base, whose history is
not in this repository. Their facts still hold; the decisions they cite were these:

1. **The title runs natively** in our process: no x86 interpretation.
2. **Memory.** The title's memory is host memory at the same addresses; the GPU sees a copy in
   video memory, kept up to date by the layer.
3. **Descriptors.** The title writes descriptors as bytes in its own memory; they are decoded when
   bound, into the host's heap.
4. **Shaders.** Every program is translated to DXIL with wave64 semantics kept without depending
   on the host's wave size, cached by hash, and compiled before the title starts where a run has
   listed it.
5. **Queues.** One host queue per title queue, with mirrored fences.
6. **Ray tracing.** The title's own builder and traversal run translated, the ray intersection
   instruction emulated on the GPU's node format. (This tree does not: it makes the title's
   structures as the host's, `tempo_gpu::rt`, and its programs trace them with the host's inline ray
   queries, `tempo_shader::emit::sites`.)
7. **Audio and video** are implemented as far as the title needs them; the network is always
   offline (principle 6).
8. **Imports** resolve, in order, to the layer's table, a DLL the title ships, an API set the host
   serves (the title's window is a host window), or a trap that names the import when called.
