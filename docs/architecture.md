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

The rest of this page describes the earlier, from-scratch base (`main`): its decisions still guide
the refactor, but the crates, modules and phases it names are not in the tree.

## Goal

Since 2026-12-07 the goal is a **complete layer**: the title runs on Windows as a PC game would,
whole, stable, at a PC game's frame rate, with its pipelines compiled before it starts. The
experiment below (does a clean base get further?) answered yes: from scratch, the title boots
through its first screen, intro and loading screen into its 3D rendering.

- **Development targets NVIDIA.** Other vendors are not tested here; the translation stays
  vendor-neutral (DXIL, no dependence on the host's wave size: decision 4), and once the project
  is public, changes for other GPUs come as contributions.
- **Nothing is published until the project is clean** (CLAUDE.md, Provenance): no commit with
  `Justification: pending`, no tracked fact without a public or observed source, nothing of the
  title's, no table of unknown origin. Phase 9 below is that gate.

### The experiment (2026-12-04 to 2026-12-07)

Does a base written from scratch, using only what is already known (published sources, our own
measurements, observed behaviour), get further and stay cleaner than continuing on an existing
codebase? Since 2026-12-07 the code is GPL-3.0-or-later, and code of other projects whose licence
it can take (larp, the base of comparison among VIctory's forks, and permissively licensed ones)
may be adapted where it saves work (principle 8); the base stays ours: its shape, its notes and its
rules.

**Milestone:** the title presents its **first screen correctly** (an account prompt: text and button
glyphs on a plain background, about 13 draws per frame), through our own loader, HLE, memory, GPU
layer and shader translator. "Correctly" means it matches a reference screenshot of the
same frame taken with an existing implementation, which we run only as an observation oracle.

"Matches" is measured on the presented image read back from the GPU and area-averaged to the
reference's size (the title renders 3840 x 2160, the reference is 2560 x 1440): every pixel outside
the text's box equal to the reference's, the text in the same box, and the box's SSIM (7 x 7
window, luminance) at least 0.97; glyph edges rendered at another resolution differ pixel by pixel.
Met on 2026-12-06 at 30ed093: 3657864 of 3657864 background pixels exact, the same text box, SSIM
0.974, at 30 frames a second with flat memory. The frame's one dispatch, whose output no draw of
the screen reads, runs since; the screen measures the same.

## Principles

1. **One way to do each thing.** A switch exists only for an experiment, is named `TEMPO_*`, and is
   listed in [switches.md](switches.md) with an owner and a date by which it becomes the default or
   is removed.
2. **Fail loudly.** An unimplemented import traps with its name (`dll!function`). An unexpected
   state panics with context. A stub that invents a value is a bug waiting months to surface.
   This is how development works; a build for players may, where it is safe and named in a note,
   log and go on instead (a draw skipped, never a value invented), and still fails loudly
   everywhere else.
3. **Correct first, then fast**, with measurements per category before optimizing.
4. **Concrete types.** No trait hierarchies, plugins, async runtime or generics "for later". One
   function per console API method.
5. **Determinism and capture from day one.** Everything the title sends to the GPU passes through a
   command stream of our own that can be recorded and replayed offline.
6. **No network.** Nothing reaches an external server on the title's behalf: its network imports
   (sockets, HTTP) are implemented as "offline" and never passed through to the host.
7. **Known crates over our own code** where a maintained, fast one fits: `object` reads PE files,
   `windows-sys` calls Win32, `windows` calls COM (host D3D12, decision 11), `log` with
   `env_logger` writes the log, `anyhow` carries errors.
8. **Adapted code is credited and held to our rules.** Code from another project whose licence
   GPL-3.0 can take names its origin at the item and in [CREDITS.md](../CREDITS.md), takes this
   codebase's shape (concrete types, fail loudly, no switches), and carries no fact we could not
   justify ourselves: a table whose origin is unknown stays out.

## Pipeline

```
 title executable and the DLLs it ships with
          │ (runs natively, x86-64)
          ▼
 loader ── maps PE images, resolves imports through the hle table, TLS, enters the title
          │ console imports
          ▼
 hle ───── kernel, memory, threads, files, game runtime, input ── host Windows for the rest
          │ the console's D3D12 (COM)
          ▼
 gpu ───── console D3D12 objects → our command stream → host D3D12 (DXR later)
          │ programs at pipeline creation
          ▼
 shader ── console GPU ISA → small SSA IR → HLSL → DXC → DXIL   (cached by hash)
```

Crates (few; split only when it hurts): `loader`, `hle`, `mem`, `gpu`, `shader`, `formats`, and the
`tempo` command (`run`, `imports`, `replay`, `translate`: a launcher `tempo.exe` and its runtime
`tempo_rt.dll`, see decision 10). Each crate's role is the doc comment at the top of its
`lib.rs`.

## Patterns

| Pattern | Where | Why |
|---|---|---|
| Generational handles + pools (slot map) | every title object ↔ host object | no raw pointer graphs; use-after-free becomes a detectable stale handle |
| Command buffer (command pattern) | title command lists recorded as our own `Vec<Cmd>`, executed on the host at submission | decoding apart from executing; capture/replay for free; testable without a GPU |
| Ring allocator per frame in flight | uploads, dynamic descriptors, constants | transient memory without allocation, released by the frame's fence |
| Content-hash cache (flyweight) | shaders, pipelines, root signatures, samplers | each thing translated or created once, keyed by the hash of its contents |
| Explicit context | one `Runtime` owns everything and is passed along | no scattered singletons; the only global is the pointer the import thunks use |
| Data-driven import table | `hle` | a macro registers `(dll, function)`; the loader only looks it up |
| Frame stats | one struct per frame, one report per second | one log line with everything instead of scattered prints |

## Technical decisions

Each is a recommendation; contest it before the phase it enters.

1. **The title runs natively** in our process. No x86 interpretation.
2. **Memory.** The title's memory is host RAM at the same addresses. The GPU sees a copy in VRAM:
   before each submission `mem` uploads the pages the CPU dirtied (caught by read-only guards, since
   views of sections cannot be write-watched: [notes/gpu-memory.md](notes/gpu-memory.md)), and
   what the GPU wrote that the CPU will read comes back after a fence. Where data lives dominates
   the cost, so the interface is per allocation/view, letting the strategy change without touching
   the rest.
   Heaps created over existing host memory are out: measured much slower on NVIDIA than ordinary
   heaps.
3. **Descriptors.** The title writes descriptors as bytes in its own memory; we decode them at
   bind/submission time into the host heap. The host view heap is capped at 1,000,000 entries on
   NVIDIA, with a null slot at the end, and every index is clamped to it. The bytes are ours: the
   title's views all go through `gpu`, which writes a tag and the index of the view in its table
   of distinct views (docs/notes/d3d12-descriptors.md). If the title turns out to build descriptors
   itself, decoding fails loudly and only the pair that writes and reads them changes, to the
   console's own format.
4. **Shaders.** ISA → small SSA IR → **HLSL text → DXC**. Slower to compile than emitting DXIL
   directly, but far simpler to write, read and debug; the hash cache and a preload hide the cost.
   If DXC is measured to be the bottleneck, the back end changes behind the same IR. Wave64 programs
   get exact semantics from the start, without depending on the host's wave size: one host
   invocation per lane, and an instruction that reads other lanes is translated only where its
   result is provably uniform, else emulated portably (groupshared in compute), never through
   `[WaveSize(64)]`, which NVIDIA lacks.
   **Every pipeline is compiled before the title starts** (a run creates about 84,000): a
   precompilation pass translates and compiles them all into a cache on disk (DXIL by container
   hash, host pipelines through `ID3D12PipelineLibrary`), with progress, and `tempo run` can skip
   it, compiling on demand as now. Where the pass learns the pipelines from (the title's files, or
   a run's record) is decided when it is built.
5. **Queues and synchronization.** One host queue per title queue, mirrored fences; waits on values
   in memory resolved on the host. Submissions run synchronously until phase 8 measures the cost;
   then each title queue runs ahead on its host queue, and a write to memory or a wait becomes a
   host fence between the work around it.
6. **Ray tracing.** The title always traces rays, in compute: the console's builder
   (`XboxBvhBuilder.dll`, which the title ships and our loader maps) builds the structures with
   compute programs, and the title's own programs walk them inline with `image_bvh_intersect_ray`
   on the GPU's node format (public: the RDNA 2 ISA manual, and Mesa's radv, MIT). Two ways, in
   this order:
   1. **Emulation** (phase 7): the builder runs as it is, its programs translated like any other,
      and the instruction is emulated in HLSL on the nodes in memory. No title code is patched,
      no program is replaced by hand, nothing is recognized by its shape; it is faithful, and it
      is the oracle of the second way. It needs the portable emulation of wave64 lane reads
      (decision 4).
   2. **Host DXR** (phase 8, only if the emulation measured does not hold the target: 1440p
      internal at 30 frames a second with ray tracing on): hle takes the builder's imports
      (decision 8), host structures live in buffers of ours named by the title's address (no
      detour of the title's allocator), and the translator lifts the title's traversal loops to
      inline `RayQuery` (DXR 1.1) by their structure, generically. Images are compared with the
      emulation's. DXR 1.2's opacity micromaps (Agility SDK 1.619, Shader Model 6.9) may then
      speed up alpha-tested geometry, from micromaps of ours baked conservatively; its shader
      execution reordering does not apply (it exists only in ray generation shaders, and the
      title's tracing is compute).
7. **Audio, video.** Explicit stubs, logged, until a screen needs more. Network is always offline
   (principle 6).
8. **Imports.** Each import resolves, in order, to: the hle table; a DLL that ships with the
   title, mapped by our loader (its CRT included), unless hle stands in for it (the HTTP
   libraries); one with static TLS takes the slot of the launcher's carrier DLL, `tempo-tls`,
   which the system gives a block in every thread (docs/notes/tls.md); an API set the host
   serves (`api-ms-win-core-*` and `api-ms-win-crt-*`, except the library loader, files and
   memory, which hle implements; and windows and their messages,
   `ext-ms-win-rtcore-ntuser-window-*` and `-message-*`: the title's window is a host window,
   which the GPU layer presents to, and hle takes only its `PeekMessageA`, to see the keys that
   are the gamepad's buttons); otherwise a trap that names it (`dll!function`, caller as
   module+RVA) when called, not at load time, so the title runs up to the first one it uses.
   Network DLLs never come from the host. A DLL that neither the title nor the host provides but
   hle has functions for (a console system DLL such as the game runtime, or the HTTP libraries it
   replaces) is hle's module: `LoadLibrary` gives it a handle and `GetProcAddress` finds the
   table's functions there.
9. **Log.** One line per event on stderr: seconds since start, the crate that logged it, the
   message (`   0.000418 loader: entering ...`).
10. **TLS in slot 0.** The title's code reads its TLS block from slot 0 of the thread's TLS array
    at thousands of sites, and slot 0 is the executable's. So `tempo.exe` is a launcher without
    std or C runtime, whose TLS directory covers an empty template and callback array; the
    runtime is `tempo_rt.dll`. The loader copies the title's relocated template there and
    publishes its callbacks, and the system then sets up every new thread for the title. No
    title code is patched. Facts and measurements in [notes/tls.md](notes/tls.md).
11. **Host D3D12 through the `windows` crate.** `gpu` reaches D3D12 and DXGI with `windows`,
    Microsoft's bindings generated from the Windows metadata: COM interfaces with reference
    counting, `Result` for HRESULTs, kept in step with the SDK. `windows-sys` stays for plain
    Win32 functions, which have no COM. The D3D12-specific crates (`d3d12`, `rusty-d3d12`,
    `dx_core`, `shroud`) were evaluated and left out: abandoned or wider than this need.

## Phases

| Phase | Delivers | Done when |
|---|---|---|
| 0. Skeleton | workspace, logging, a test "title" of our own (a small exe that calls console imports) | `cargo test`/`clippy` green; the test title runs through `tempo run` up to its first import |
| 1. Loader | maps the exe and its DLLs, imports through the table, TLS, enters the title | the title runs until its first unimplemented import, named; we have the list of imports it calls up to the first screen |
| 2. HLE base | memory, threads, files/drives, minimal game runtime, input | the title reaches device creation |
| 3. GPU skeleton | device, queues, fences, heaps, resources, lists recorded into our stream, present clearing to a colour | the title's loop runs stable for 10 minutes presenting frames (not drawing yet) |
| 4. Shaders | a **census** of the programs created up to the first screen; a translator covering only their instructions | every pipeline of the first screen created and accepted by DXC and the validator |
| 5. Drawing | stream execution: draws, dispatches, descriptors, textures (detiling), barriers | the first screen matches the reference screenshot |
| 6. Boot sequence | input (a gamepad), the intro, the studio logo, textures in the console's layouts, streaming | the title reaches its loading screen, which matches a reference screenshot, at 30 frames a second with flat memory |
| 7. The world | mesh programs, the 3D renderer's passes, ray tracing by emulation (decision 6), its streaming and audio as its scenes need them | the title's first 3D scene renders whole and correct (checked against the oracle), with input playable |
| 8. Performance | pipeline precompilation and cache (decision 4), queues running ahead (decision 5), texture detiling on the GPU, memory measured under gameplay, host DXR if ray tracing needs it (decision 6) | gameplay at the title's frame rate on the development machine, no compile stutter, flat memory |
| 9. Clean for publication | every ledger row justified (public link or recorded observation) or its code rewritten; history rewritten without `Justification: pending` (done 2026-12-09: history starts at the larp import); a clean BCPack decoder or none | the repository holds nothing from an unpublished source, of the title, or of unknown origin, and can be published |

### What phase 5 replaces

Phase 3 lets textures through with stand-ins that drawing must replace:

- **Sizes.** `GetResourceAllocationInfo` answers the host's sizes for the console's layouts
  (from 0x100), and for the linear one and the 256 B and 4 KiB swizzle modes (0x100 to 0x107)
  the larger of the host's and our layout's
  ([notes/d3d12-resources.md](notes/d3d12-resources.md)). Where the title places bytes that are
  already in a console layout (textures whose header names a swizzle mode, DirectStorage requests
  that swizzle), the size must be the console's.
- **Our linear layout.** `xg_xs!XGSuggestSwizzleMode` answers linear for every texture, and the
  texture computer writes the host's copyable footprints, not the console's linear layout
  ([notes/xg-texture-layouts.md](notes/xg-texture-layouts.md)). With the console GPU's tiling
  (AMD's swizzle modes, public in its addrlib, MIT), the computer writes what the console would,
  the suggestion becomes the console's, and layout 0x100 means one arrangement wherever its bytes
  came from.
- **Detiling.** A texture's bytes in the title's memory reach a host texture through its layout:
  copied as from an upload buffer for our layout, detiled for the console's swizzle modes. Our
  layout is copied for textures of one subresource that GPU work has not written
  ([notes/gpu-memory.md](notes/gpu-memory.md)); the rest panics.
- The computer lays out the 256 B and 4 KiB swizzle modes (0x101 to 0x107) as our linear layout,
  refuses layouts past the 64 KiB swizzle modes, planes other than 0, and textures of more than
  one sample; its other methods trap until the title calls them. A texture in a 64 KiB swizzle
  mode has the console's layout of its levels (AMD's addrlib, for thin textures), but copying
  texels into one panics: where each goes inside a block is the tiling. Its tiling for a
  reserved texture is the host's, not the console's
  ([notes/xg-texture-layouts.md](notes/xg-texture-layouts.md)).
- **Formats without unordered access on the host.** The title asks unordered access to textures
  whose format the host has none for (`B5G5R5A1_UNORM`); their sizes are asked
  without it ([notes/d3d12-resources.md](notes/d3d12-resources.md)). Drawing must hold them in a
  format of the same bits that the host can access that way, and convert where they are read as
  their own format.

### Phase 6: from the first screen to the loading screen

The boot order observed in the oracle: the first screen (13 draws a frame) waits for **A**, which
picks the local user; then an intro plays by itself (a row of stars, 8 draws a frame, then
full-screen art with blur and moving particles, 6), then the studio logo (6), then the loading
screen (9). The intro's few draws over full-screen images suggest a video (a video library ships
with the title); that is a hypothesis to check, not a fact.

Steps, in order; each ends in a commit with its measurements:

1. **Input.** `GameInput` reports one gamepad and its readings, fed from the host. With **A** the
   title leaves the first screen. The capture tooling presses it from outside the process, so no
   switch is needed for it.
2. **Survey.** What the title does after the first screen, as phase 5's survey did: imports that
   trap, its GPU work per frame up to the loading screen, its textures (layouts, mips, formats,
   who writes them), files and streaming requests. It decides the order of the next steps.
3. **Textures in the console's layouts.** The 256 B and 4 KiB swizzle modes stop being laid out
   as our layout: `XGSuggestSwizzleMode` answers the console's, and the texture computer and the
   fills lay out and detile them (AMD's addrlib, MIT, for the swizzle equations); mips and arrays
   are filled. Then the 64 KiB modes, for the textures streamed already tiled.
4. **The intro and the logo.** Whatever the survey shows they need: a video library's work on
   the CPU and the GPU, more of the translator, more D3D12 methods. Audio stays a stub
   (decision 7) unless a clock the video follows needs it.
5. **The loading screen.** Streaming (DirectStorage requests, decompression) into textures,
   reserved resources if it uses them. The decision to patch no title code is reviewed here.
6. **Capture and metric.** References for the static screens (logo, loading screen) captured
   the way the first screen's was, and the same metric; the intro's screens are checked by eye
   against their screenshots and by their draw counts.

Kept from phase 5: execution stays synchronous per run until a measurement says otherwise; no
host object per frame; textures only GPU work writes live only in video memory; the frame stats
line gains what the new work costs.

## Stop criteria (reviewed at every phase)

- **Translator:** if at the end of phase 4 the first screen needs a large share of the instruction set and
  the pace points to months for that alone, stop and reassess.
- **Memory:** if the simple model of decision 2 cannot hold even the first screen at a reasonable rate, the
  interface is revisited before going on.
- **D3D12 surface:** if the number of methods needed up to the first screen is far above what was expected,
  the phases are re-planned.

## After the milestone (history)

The milestone was met on 2026-12-06, with the frame's dispatch run since (fc165f2). The boot order
observed in an existing implementation gives the next steps, each a screenshot to match: phase 6
above.
