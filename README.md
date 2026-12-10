<p align="center">
  <img src="docs/banner.webp" alt="tempo" width="720">
</p>

A compatibility layer that runs a console title's x86-64 code natively on Windows, implementing
the console's system APIs and its D3D12 variant on the host's D3D12. Its code base is CNF's larp (a
modified version of [VIctory](https://github.com/Marvisak/VIctory)) with
[bandaid](https://github.com/dasidk/bandaid) merged in, and the work of the forks
[CREDITS.md](CREDITS.md) names.

Our focus is to bring together the fastest and most stable of that work, behind a better
experience for the player: one launcher and one in-game menu for every option, each with its
default and a reset, prompts that follow the device in use, and nothing to edit by hand.

<p align="center">
  <img src="docs/screenshots/launcher-play.webp" alt="The launcher's Play page" width="49%">
  <img src="docs/screenshots/launcher-settings.webp" alt="The launcher's Settings page" width="49%">
</p>
<p align="center">
  <img src="docs/screenshots/menu.webp" alt="The settings menu over the game, blurred (the background here is simulated)" width="98%">
</p>

**You need your own copy of the title.** Nothing from any title is in this repository or in its
releases, and nothing reaches a network server on the title's behalf. This project is not
affiliated with or endorsed by the title's developer or publisher, or by the console's maker.

## Requirements

- Windows 11, x64.
- An NVIDIA GPU with a recent driver. Other GPUs are not tested; fixes for them are welcome.
- The title, installed from your own copy.

## Use

Unpack a release and start `tempo-launcher.exe`. Its pages:

- **Play**: choose the title's executable (its build is checked against the ones the layer knows,
  and this computer against what the layer needs), then Play.
- **Profiles**: the players, each with its own gamertag and saves.
- **Settings**: graphics, upscaling, frame generation, controls and more; each option names its
  default and can be reset.
- **Shaders**: the caches, and the pipelines earlier runs used made ahead (after a driver update
  or a cleared cache).
- **Components**: the vendors' runtimes the layer loads but does not ship (below).
- **Logs**: the run's output.

In the game, **F10** (or View and Menu together on a pad) opens the settings menu. The title's
account picker opens the layer's own: pick a profile, or name a new one.

Everything the layer writes is under `%LOCALAPPDATA%\tempo`: `data` (saves, settings, profiles,
logs) and `cache` (translated shaders and pipelines, which can always be made again).

### Components

Each is downloaded from its vendor when asked, checked against the SHA-256 the launcher pins and its
Authenticode signature, and put in a folder beside `tempo.exe`:

| Folder | What | Without it |
| --- | --- | --- |
| `D3D12\` | Microsoft's Agility SDK 1.620.2 (`D3D12Core.dll`, `d3d12SDKLayers.dll`, from nuget.org) | Windows' own Direct3D 12 runtime |
| `streamline\` | NVIDIA Streamline 2.14.16 (`sl.*.dll`, `nvngx_dlssg.dll`) | no DLSS frame generation |
| `dlss\` | NVIDIA DLSS 310.9.16 (`nvngx_dlss.dll`) | the model the driver keeps, if any |
| `fsr\` | AMD FidelityFX 2.4.0 (loader, upscaler, frame generation) | no FSR |

### Command line

The launcher runs `tempo.exe` from its own folder, which can also be run by hand:

```
tempo.exe run <the title's folder>\<its executable> --execute [--profile <name>]
tempo.exe check
```

`tempo check` reports what this computer has of what the layer needs.
[docs/switches.md](docs/switches.md) lists the `TEMPO_*` environment variables, for
experiments and diagnosis.

## Build

Requirements: Rust (pinned in `rust-toolchain.toml`), the MSVC toolchain with a C++17 compiler, and
`dxc` (the one `DXC` names, else the newest of the Windows Kits, else `dxc` on the path).

```
cargo build --release -p tempo -p tempo-launcher
cargo test --workspace
```

`scripts\dist.ps1` builds the release package (`target\dist\tempo-<version>.zip`) with the `dist`
profile. The build also compiles the replacement shaders found in `shaders\replace\`, or in the
folder `TEMPO_SHADERS_DIR` names, into `target\shader-replace\`; without them the layer translates
every program itself.

The sources of libopus 1.5.2 and libdeflate 1.27 are included, unmodified, under `third-party/`
and built by `crates/tempo-opus` and `crates/tempo-deflate`; `TEMPO_OPUS_SRC` and
`TEMPO_DEFLATE_SRC` name other copies. After cloning, enable the repository's hooks once:
`git config core.hooksPath .githooks`.

## What tempo adds

Over the code base and the forks it carries, for the player:

- **One launcher** for everything: choosing the game and the console, profiles, every setting,
  the shader caches and precompile, the vendors' runtimes, the run's log, a desktop shortcut.
  It checks the computer and the game's build before Play, and Play brings the game's window
  forward.
- **Settings as controls, not files**: each option grouped by what it changes, shown with the
  control its values call for (choices, sliders, lists), the default it falls back to named
  under it, and a reset for the option, the page or everything. The video memory limits say
  what they do in plain words.
- **The same options in the game**: the settings menu (F10, or View and Menu together) in the
  launcher's look, over the game's picture blurred, driven by pad, keyboard or mouse; LB and RB
  turn its pages, LT and RT Advanced's. Most changes take effect at once.
- **Prompts of the device in use**: the menu's and the game's own button prompts follow what was
  last touched: an Xbox pad, a PlayStation pad or the keyboard's keys.
- **Profiles in the game**: the title's account picker opens tempo's own, in the same look; a new
  profile is named with the pad or the keyboard.
- **Components fetched safely**: the vendors' runtimes are downloaded on request from their
  vendors, checked against pinned SHA-256 sums and their signatures; nothing of theirs is shipped.
- **The game's window** with a dark title bar and tempo's icon.

And in the code:

- A lean release: the two programs in a 12.5 MB package, built with whole-program optimization;
  the translator identifies itself by a hash made at build time rather than by its sources
  carried in the program.
- Every build (release, diagnostics, profiling, Aftermath) compiles and passes clippy with
  warnings as errors, and the tests pass.
- Facts the layer relies on are written down with their sources ([docs/notes/](docs/notes/)).

## History

- **From scratch** (early December 2026): a layer written anew reached the title's first screen,
  its intro and its loading screen. The facts it established are kept, with their sources, in
  [docs/notes/](docs/notes/).
- **CNF's larp as the base** (2026-12-08): rather than redo what the VIctory forks had reached,
  the code base became CNF's larp, renamed tempo, to be refactored with what the first attempt
  taught.
- **bandaid merged in** (2026-12-10): bandaid's processor and card work, HDR10, Ray
  Reconstruction, the frame generators and the forks it carries, with tempo's launcher, settings
  menu and profile picker over them.

## Documents

- [docs/architecture.md](docs/architecture.md): the crates, a run, the principles.
- [docs/notes/](docs/notes/): facts the code relies on, each with its source.
- [docs/switches.md](docs/switches.md) and [docs/bandaid.md](docs/bandaid.md): the switches, and
  how bandaid's performance work was measured.
- [CREDITS.md](CREDITS.md): the projects this one builds on, and their authors.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE).
