# Credits

tempo-core is GPL-3.0-or-later (see [LICENSE](LICENSE)). Its code base is CNF's larp, itself a
modified version of VIctory, renamed tempo here (its crates, program and `TEMPO_*` switches, which
were `LARP_*`). Code taken from the projects below keeps their copyright, and each item names its
origin in a comment or keeps the licence file it came with.

## Code base

| Project | Licence | Copyright | What |
|---|---|---|---|
| larp, by CNF, a modified version of [VIctory](https://github.com/Marvisak/VIctory) | GPL-3.0-or-later | CNF; VIctory: Marvisak and its contributors | the whole tree (`apps/`, `crates/`, `shaders/`) at its import |
| Darner, by TrustNo1 | GPL-3.0 | TrustNo1 and its contributors | mouse and keyboard support, ported by larp from its v2026.12.04.01 release (`crates/tempo-hle/src/modules/gameinput/`) |
| [larp, LarpCity's](https://github.com/larpcity/larp) | GPL-3.0-or-later | the larp contributors | the Agility SDK fallback (`apps/tempo/src/agility.rs`, the delay-load in `apps/tempo/build.rs`) |
| [bandaid](https://github.com/dasidk/bandaid), by dasidk, a modified version of larp (CNF) | GPL-3.0-or-later | dasidk and the contributors of the forks it carries | merged whole at its efa018b (2026-12-10): its processor and card work (the deferred recording, the heap feed, the batched submissions, the threads it places), HDR10, DLSS Ray Reconstruction, the frame generators, the launch options and the forks below; what its switches do is kept in [docs/bandaid.md](docs/bandaid.md) |
| larp-dilih 1.2.3, a fork of larp, as bandaid carries it | GPL-3.0 and GPL-3.0-or-later | its contributors: C-GDev (intro skipping), DropItLikeItsHot (DLSS Ray Reconstruction, the translation levers of `crates/tempo-shader/src/emit/levers.rs`), eyyun (the slot-free queue's cursor), Bruno Magalhães (the stripped tiled shadow programs), GIMZZY (spare Opus decoders), hederbrian (quad mask pipelines kept), sov87 (the weather and season fixes), vMohammad24, r32601366, yyc160, Oliwier Kulczycki, dheerajc8073, gamingwithhomie | first-person view, ultrawide output and HUD placement, HDR10, LumaSharpen and vibrance, MVFG, Skodar (DLSS frame generation through Streamline), DittoSR beside FidelityFX, and the fixes named; each item names its author in a comment |
| larp-homie, a fork of larp, as larp-dilih carries it | GPL-3.0-or-later | its contributors: unluckiestly, mikakod, ktaylor9200 | the view table's fixes (placed views' padding, views without a resource), the audio mix lock |
| Darner, by TrustNo1, as bandaid carries it | GPL-3.0 | TrustNo1 and its contributors: theforgotten669 (PR #483), cafe, ZiZc3 ("No Dark Edges") | the PostFX switches (`crates/tempo-shader/src/emit/postfx.rs`), the legacy multiply levers, Skodar's Streamline interface |
| FrancescoGelosoEterea's fork | GPL-3.0 | marquezini | the DualShock 4 and DualSense reading and rumble |
| jaxe's fork | GPL-3.0 | jaxe | the in-place copy method (`TEMPO_INPLACE`) |
| [larp, LarpCity's](https://github.com/larpcity/larp) v1.3.0, as bandaid carries it | GPL-3.0-or-later | the larp contributors; its DualSense work Mert Bak and contributors, after lobomfz/VIctory-xmem#273 | the key-cap and PlayStation button prompts (`crates/tempo-game/src/prompts/`), its keyboard and mouse work, the DualSense triggers, rumble, light bar, haptics and touchpad |
| [larp, LarpCity's](https://github.com/larpcity/larp), its main after v1.3.0 | GPL-3.0-or-later | the larp contributors: Ortomanic (#5522), yaro (#5488, #5466, #5473, #5490, #5470, #5461), liam-mcelhaney122 (#5122), gsucristo (#5507, #5464), iPixzl (#3260, #3261) | the fixes each file names by pull request: the typed buffer views' slack and the shift tables' buffer (`crates/tempo-gpu/src/descriptor/host.rs`), the write-combined heap's read locks, the stream's bytecode read, the completion's queue, the buffer copies retired outside their lock and the relay's reference (`crates/tempo-gpu/src/shadow.rs`), the alias pool's residency, the order between queues around ray-tracing writes and the checks of a structure's update (`crates/tempo-gpu/src/rt.rs`), the file reference a queued read holds (`crates/tempo-hle/src/modules/dstorage.rs`), the decoration blur's bounded reads and the colour outputs' mask (`crates/tempo-shader/src/emit/`) |
| [vodka](https://github.com/skuza-oss/vodka), by skuza-oss, a modified version of larp | GPL-3.0-or-later | skuza-oss and the contributors of the forks it carries | the alias pool's overlap limit (`crates/tempo-gpu/src/poolheap.rs`), the bulk compile's wait for memory (`crates/tempo-gpu/src/pipeline/make.rs`), frame generation kept through the out-of-memory warning (`crates/tempo-gpu/src/streamline.rs`), Intel XeSS super resolution as an upscaler (`crates/tempo-gpu/src/xess.rs`, its place in `crates/tempo-gpu/src/dlss.rs`) and XeSS frame generation (`crates/tempo-gpu/src/xefg.rs`, after MrEikka/jaxe's `crates/jaxe-gpu/src/xefg.rs`, GPL-3.0), tables' constant views and buffer views read as constants through root CBVs of their own, with the rows each binding begins early by in a packed user-data dword, and tables' images read, and texture UAVs read and written, at a fixed place through one-view tables of their own, the two sharing a stage's root signature dwords by weight, a use inside loops weighing more (`use_weight`, `loop_depths`) (`crates/tempo-shader/src/emit/lower/promoted.rs`, `promoted_constants`, `promoted_buffer` and `listed_slot` in `crates/tempo-gpu/src/draw.rs`; vodka v0.7.2's promoted bindings, packed shifts and unified planner, its port of Whiskey v0.1.1 by frizzynero), pixel programs without effects tested for depth before they run (`Shader::can_recover_early_depth` in `crates/tempo-shader/src/emit/shader.rs`), scalar buffer loads from raw views read 4 or 2 dwords at once (`Lower::raw_dwords` in `crates/tempo-shader/src/emit/lower/descriptors.rs`, `raw_chunk_cannot_wrap` in `crates/tempo-shader/src/emit/bitcode/opt.rs`; vodka's port of Arkenoz's #1088), the title's barrier calls next to each other recorded as one call, and neighbouring mips or slices of a texture moving alike as one barrier (`Batch`, `transition_runs` and `title_run` in `crates/tempo-gpu/src/barriers.rs`, `barrier_notes` in `crates/tempo-gpu/src/list.rs`; vodka's coalesced list barriers and transition runs, its port of Whiskey v0.1.1), the clean-up's integer bounds and cast chains (`INT_RANGE`, `simplify_integer` and `unsigned_max` in `crates/tempo-shader/src/emit/bitcode/opt.rs`), raw reads next to each other made one wider read, and constant reads of one row one (`WIDE`, `widen_regions`, `coalesce_raw_reads`, `fuse_cbuffer_rows`, `forward_raw_lanes` and `narrow_raw_loads` in `crates/tempo-shader/src/emit/bitcode/opt.rs`, `shifted` in `crates/tempo-shader/src/emit/lower/descriptors.rs`), what a loop computes the same each time round moved out of it, and the draw's heap handles and host table reads made once (`HOIST`, `hoist_loop_invariant`, `hoist_heap_handles`, `place_descriptors` and `Tree::loop_preheaders` in `crates/tempo-shader/src/emit/bitcode/opt.rs`), a program's clean-up run by its profile (by hash, or by how many values its threads hold at once), raw reads of read-only views reused over the blocks above while no path writes, and the passes that shorten the life of a value: pixel inputs read where their uses meet, values sunk and made again, reads started early (`PROFILES`, `DOM_LOADS` and `REGISTERS`; `OptConfig`, `opt_config_for`, `compute_liveness_info`, `sink_and_rematerialize`, `sink_stage_inputs`, `relieve_pressure`, `local_inputs` and `memory_regions` in `crates/tempo-shader/src/emit/bitcode/opt/pressure.rs`, `OptProfile` in `crates/tempo-shader/src/emit/by_hash.rs` and its table `by_hash/profiles.rs`; the profiles vodka's port of Whiskey v0.1.1 by frizzynero), the clean-up's test against an interpreter on random programs (`crates/tempo-shader/src/emit/bitcode/opt/random_tests.rs`), and its ports of LarpCity's pull requests, taken through it |
| SAS CNF LARP LAUNCHER 1.4.2, by SASKOMANDO, as LarpCity's pull request #3362 (moistman7) and vodka carry it | GPL-3.0 | SASKOMANDO; the port: moistman7 | the camera's turn limit taken out (`Hooks::turn_limit` in `crates/tempo-game/src/hooks.rs`, `apps/tempo/src/hooks.rs`) |

larp's own README names [XCL](https://github.com/ivall/xcl) (GPL-2.0-only) as a reference for how
the title behaves under another layer; no code of it is in larp, whose fixes were written anew.

## Bundled third-party code

| Project | Licence | Copyright | Where |
|---|---|---|---|
| [D3D12 Memory Allocator](https://github.com/GPUOpen-LibrariesAndSDKs/D3D12MemoryAllocator) | MIT | Advanced Micro Devices, Inc. | `crates/tempo-gpu/d3d12ma/` (`LICENSE.txt`, `NOTICES.txt`) |
| [NVIDIA Image Scaling](https://github.com/NVIDIAGameWorks/NVIDIAImageScaling) | MIT | NVIDIA CORPORATION & AFFILIATES | `crates/tempo-gpu/src/nis/` (`LICENSE.txt`) |
| AMD's address library (addrlib), as shipped in [Mesa](https://gitlab.freedesktop.org/mesa/mesa) | MIT | Advanced Micro Devices, Inc. | `crates/tempo-formats/src/texture.rs` (notice in its header) |
| Mesa's ACO opcode table (`src/amd/compiler/aco_opcodes.py`) | MIT | Valve Corporation | `crates/tempo-shader/src/gfx10/opcodes.rs` (notice in its header) |
| [FFmpeg](https://ffmpeg.org/)'s `libavcodec/wmaprodata.h` | LGPL-2.1-or-later, used under GPL-3.0-or-later | the FFmpeg developers | `crates/tempo-formats/src/xma/tables.rs` |
| [Opus](https://opus-codec.org/) (libopus 1.5.2, unmodified) | BSD-3-Clause | Xiph.Org, Skype Limited, Octasic, Jean-Marc Valin, Timothy B. Terriberry, CSIRO, Gregory Maxwell, Mark Borgerding, Erik de Castro Lopo, Mozilla, Amazon | `third-party/opus-1.5.2/` (`COPYING`), built by `crates/tempo-opus` |
| [libdeflate](https://github.com/ebiggers/libdeflate) 1.27, unmodified | MIT | Eric Biggers; Google LLC | `third-party/libdeflate-1.27/` (`COPYING`), built by `crates/tempo-deflate` |

## Fonts

Bundled in `crates/tempo-theme/fonts/`, each with its licence beside it; both are under the SIL Open
Font License 1.1, which lets them be bundled with software under any licence.

| Font | Licence | Copyright | Files |
|---|---|---|---|
| [Work Sans](https://github.com/weiweihuanghuang/Work-Sans) (Regular, SemiBold, Bold) | OFL-1.1 | The Work Sans Project Authors | `WorkSans-*.ttf`, `OFL-WorkSans.txt` |
| [Nordwand Mono](https://github.com/tywr/Nordwand-Mono) 1.600 (Regular) | OFL-1.1 | Tanguy VIVIER | `NordwandMono-Regular.ttf`, `OFL-NordwandMono.txt` |

## Dependencies with a note

| Crate | Licence | Note |
|---|---|---|
| [bcpack-rs](https://github.com/Ahmet-Dedeler/bcpack-rs), pinned in `Cargo.toml` | MIT OR Apache-2.0 | Decodes BCPack (`crates/tempo-formats/src/bcpack.rs`). Its rANS layer is a port of Microsoft's public silicon-rans; by its own documentation, part of its BC1 tables and ranks come from the table file VIctory shipped and from a reference decoder. Nothing of it is copied into this repository: it is a Cargo dependency, which is the exception CLAUDE.md (Provenance) records. |

## Art

| What | Where |
|---|---|
| The easter egg's animation (the launcher and the shader progress), a 3D animation made with AI by the port's community | `crates/tempo-theme/assets/easter-egg.gif` |
