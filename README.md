# tempo-core

A compatibility layer that runs a console title's x86-64 code natively on Windows, implementing
the console's system APIs and its D3D12 variant on the host's D3D12. Its code base is CNF's larp, a
modified version of [VIctory](https://github.com/Marvisak/VIctory), being refactored with what an
earlier, from-scratch attempt (in this repository's history) learned.

Windows 11 and NVIDIA GPUs only for now.

You need your own legally obtained copy of a title to run it. Nothing from any title is in this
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
beforehand (`tempo precompile`), after a driver update or a cleared cache. It runs `tempo.exe` from
its own folder, which can also be run by hand:

```
target\release\tempo.exe run <the title's folder>\<its executable> --execute
```

`--profile <name>` runs as another player: a profile with its own gamertag and saves, made the
first time the name is used (the list is `profiles.txt` in the data folder,
`%LOCALAPPDATA%\tempo\data` unless `TEMPO_DATA_DIR` names another). Without it, the player is
`Player`. In the game, the account picker the title offers opens the layer's own: pick a profile,
or name a new one on the keyboard or with the pad.

The layer prefers Microsoft's Agility SDK runtime: put `D3D12Core.dll` and `d3d12SDKLayers.dll`
from the `Microsoft.Direct3D.D3D12` package (1.620.2, on nuget.org, `build/native/bin/x64`) into a
`D3D12\` folder beside `tempo.exe`. Without it, Windows' own runtime is used.

After cloning, enable the repository's hooks once: `git config core.hooksPath .githooks`.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE).
