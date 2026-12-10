<p align="center">
  <img src="docs/banner.webp" alt="tempo" width="720">
</p>

A compatibility layer that runs a console title's x86-64 code natively on Windows, implementing
the console's system APIs and its D3D12 variant on the host's D3D12. Its code base is CNF's larp, a
modified version of [VIctory](https://github.com/Marvisak/VIctory), being refactored with what an
earlier, from-scratch attempt learned (its facts are in [docs/notes/](docs/notes/)).

Windows 11 and NVIDIA GPUs only for now.

You need your own copy of a title to run it. Nothing from any title is in this
repository, and nothing reaches a network server on the title's behalf.

- [docs/notes/](docs/notes/): facts the code relies on, each with its source.
- [docs/architecture.md](docs/architecture.md): the earlier base's design and decisions.
- [CREDITS.md](CREDITS.md): the projects this one builds on.

## Build

Requirements: Rust (pinned in `rust-toolchain.toml`), the MSVC toolchain with a C++17 compiler, and
`dxc` (the one `DXC` names, else the newest of the Windows Kits, else `dxc` on the path).

```
cargo build --release -p tempo -p tempo-launcher
cargo test --workspace
```

The build also compiles `shaders/replace/` into `target/shader-replace`, where the program finds them.

## Run

`target\release\tempo-launcher.exe` is the launcher: choose the title's executable (its build is
checked against the ones the layer knows), the profile and the console, and press Play. The same
page checks this computer against what the layer needs (`tempo check`). The run's
output is on its Logs page and in `logs\` in the data folder; its choices are kept in
`launcher.ini` there. Its Shaders page shows the caches and makes the pipelines earlier runs listed
beforehand (`tempo precompile`), after a driver update or a cleared cache; its Components page
installs the vendors' runtimes (below). It runs `tempo.exe` from
its own folder, which can also be run by hand:

```
target\release\tempo.exe run <the title's folder>\<its executable> --execute
```

`--profile <name>` runs as another player: a profile with its own gamertag and saves, made the
first time the name is used (the list is `profiles.txt` in the data folder,
`%LOCALAPPDATA%\tempo\data` unless `TEMPO_DATA_DIR` names another). Without it, the player is
`Player`. In the game, the account picker the title offers opens the layer's own: pick a profile,
or name a new one on the keyboard or with the pad.

The layer loads, but does not ship, runtimes of Microsoft, NVIDIA and AMD, each from a folder beside
`tempo.exe`. The launcher's Components page downloads each from its vendor when asked, checks it
against the SHA-256 it pins and its Authenticode signature, and puts it there:

| Folder | What | Without it |
| --- | --- | --- |
| `D3D12\` | Agility SDK 1.620.2 (`D3D12Core.dll`, `d3d12SDKLayers.dll`, nuget.org) | Windows' own Direct3D 12 runtime |
| `streamline\` | NVIDIA Streamline 2.14.16 (`sl.*.dll`, `nvngx_dlssg.dll`) | no DLSS frame generation |
| `dlss\` | NVIDIA DLSS 310.9.16 (`nvngx_dlss.dll`) | the model the driver keeps, if any |
| `fsr\` | AMD FidelityFX 2.4.0 (loader, upscaler, frame generation) | no FSR |

`TEMPO_STREAMLINE_DIR`, `TEMPO_DLSS_PATH` and `TEMPO_FSR_PATH` name other folders. `tempo check`
says which of them a run finds.

After cloning, enable the repository's hooks once: `git config core.hooksPath .githooks`.

Then run `configure.cmd` and `series-x.cmd` (see "Running").

The build also compiles the replacement shaders in `shaders\replace\` into
`target\shader-replace\`, where bandaid finds them. `TEMPO_SHADERS_DIR` names
another folder holding `replace\` to build from.

The sources of libopus 1.5.2, libdeflate 1.27 and Dear ImGui 1.93.1, and the
Inter 4.1 font, are included, unmodified, under `third-party/`, and built by
`crates/larp-opus`, `crates/larp-deflate` and `crates/larp-imgui`. To build
from another copy, point `TEMPO_OPUS_SRC` or
`TEMPO_DEFLATE_SRC` at its folder.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE).
