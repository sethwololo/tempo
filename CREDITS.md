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
