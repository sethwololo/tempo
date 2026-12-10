# Architecture

## The tree

Since 2026-12-08 the code is CNF's larp, renamed (CLAUDE.md, Code base). Its crates, from the
title's side down:

| Crate | What it is | Lines |
|---|---|---|
| `apps/tempo` | The command line: `run` (the title), `check` (this computer), `precompile` (pipelines of earlier runs), `translate` and `shader-info` (shaders offline), `inspect`, `census`, `lib-exports`, `config`. The title-specific hooks it places at a run's start, and the Agility runtime's choice. | 12k |
| `apps/tempo-launcher` | The window over `tempo`: game, profile, options, settings, caches, the vendors' runtimes, the run's log. | 3k |
| `tempo-loader` | Maps the title's image as a module of our process, binds its imports, runs its entry point and threads; traps an unimplemented import by name. | 5k |
| `tempo-hle` | The console's system APIs the title imports (memory, files, threads, input, audio, storage, the store, users, the graphics runtime's entry points), with the profile picker and the settings menu. | 22k |
| `tempo-gpu` | D3D12.X on host D3D12: the title's command lists, resources, descriptors and pipelines as host objects; title memory's host copies; upscaling, frame generation, Reflex; the overlay. | 113k |
| `tempo-shader` | The console's shaders (DXBC containers with GFX10 code) translated to DXIL. | 45k |
| `tempo-formats` | Pure data formats: tiled texture layouts, BCPack, XMA2. | 3k |
| `tempo-game` | What is specific to the title: its builds, hooks by offset or signature, its settings' fields. | 5k |
| `tempo-pe` | Read-only PE32+ and COFF analysis. | 0.5k |
| `tempo-pipeline` | Offline conversion of user data with a content-addressed cache. | 0.1k |
| `tempo-core` | Paths, the guard that keeps title data out of the tree, logging, profiles, the title's manifest, the vendors' folders and signatures. | 0.8k |
| `tempo-tracy` | Tracy instrumentation, empty without the `tracy` feature. | 0.5k |
| `tempo-theme` | The look the launcher and the overlay share: colours, fonts (Work Sans, Nordwand Mono), egui's style, the mark. | 0.3k |

A run (`tempo run <exe> --execute`): `tempo` picks the Direct3D 12 runtime, reads the title's
manifest and settings, and has `tempo-loader` map the image; each import binds to `tempo-hle`, to
the host where the console's API is the PC's, or to a trap. The title then runs natively on its own
threads. Its graphics calls reach `tempo-gpu` as method calls (its command lists' inline limits
are kept at zero), which records them on host D3D12, translating each shader through
`tempo-shader` and caching translations and pipelines in the cache directory.
[switches.md](switches.md) lists the environment switches.

## Principles

1. **One way to do each thing.** A feature a player chooses is a row of `tempo_game::settings`,
   shown by the in-game menu and the launcher. A `TEMPO_*` switch exists only for an experiment
   and is listed in [switches.md](switches.md); the inherited ones are folded into defaults or
   settings over time.
2. **Fail loudly on the CPU side.** An unimplemented import traps with its name (`dll!function`);
   an unexpected state panics with the values that made it unexpected. A stub that invents a
   value is a bug waiting months to surface. The GPU side is tolerant: work it cannot make is
   skipped and counted, and the frame goes on.
3. **Correct first, then fast**, with measurements before and after each performance change.
4. **Concrete types.** One function per console API method; a trait, a generic or a new crate
   needs a second real user first.
5. **Facts have sources.** What a value means, what the title does and what the hardware does is
   written in a note in [notes/](notes/) with its source (public, observed or measured), and the
   code cites the note.
6. **No network.** Nothing reaches an external server on the title's behalf: its network imports
   (sockets, HTTP) are implemented as offline and never passed through to the host.
7. **Known crates over our own code** where a maintained, fast one fits: `object` reads PE files,
   `windows-sys` calls Win32, `windows` calls COM (host D3D12), `log` writes the log, `anyhow`
   carries errors.
8. **Adapted code is credited.** Code from another project whose licence GPL-3.0 can take names
   its origin at the item and in [CREDITS.md](../CREDITS.md). Nothing of the title's (its code,
   its programs, its file names) and no table of unknown origin is in the tree.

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
   instruction emulated on the GPU's node format.
7. **Audio and video** are implemented as far as the title needs them; the network is always
   offline (principle 6).
8. **Imports** resolve, in order, to the layer's table, a DLL the title ships, an API set the host
   serves (the title's window is a host window), or a trap that names the import when called.
