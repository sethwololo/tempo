<p align="center">
  <img src="docs/banner.webp" alt="tempo" width="720">
</p>

**tempo lets you play your own copy of a console game on a Windows PC**, at PC frame rates and
with PC features (DLSS, frame generation, HDR), from one launcher where every option is a click
away.

**You need your own copy of the game.** Nothing from any game is in this repository or in its
releases, and nothing reaches a network server on the game's behalf. This project is not
affiliated with or endorsed by the game's developer or publisher, or by the console's maker.

<p align="center">
  <img src="docs/screenshots/launcher-play.webp" alt="The launcher's Play page: the player, a large Play button and the settings changed most often" width="49%">
  <img src="docs/screenshots/launcher-settings.webp" alt="The launcher's Settings page, open at the upscaler" width="49%">
</p>

## What you get

- **One launcher**: choose the game, the player and the settings, and click Play. The same settings
  open over the game with F10.
- **DLSS, FSR and XeSS**, frame generation, NVIDIA Reflex and Ray Reconstruction.
- **HDR** made by the game itself, with no add-on.
- **Steadier ray-traced light and reflections** than the game's own, by default
  ([Light and reflections](#light-and-reflections)).
- **Advice for your PC**: *For this PC* lists the settings your card, processor and monitor ask
  for, with the reason for each.
- **Profiles**, each with its own saves, and **mods**, each with a switch.
- In nine languages.

## What you need

- Windows 11, 64-bit.
- An NVIDIA graphics card with a recent driver. Other cards are not tested yet.
- The game's files, from your own copy, in a folder on this PC.

## Getting started

1. **Download** the latest release: open [the latest release](../../releases/latest) and, under
   *Assets*, download `tempo-<version>.zip`.
2. **Extract** the zip into a folder you can write to, for example `C:\Games\tempo`. Avoid
   `Program Files`: the launcher saves its optional downloads next to itself.
3. **Open `tempo-launcher.exe`.** If Windows says *"Windows protected your PC"*, click *More info*,
   then *Run anyway* (the program is not signed).
4. **Get the components** (recommended): under *System > Components*, install the DirectX 12 Agility
   SDK, and the upscaler of your card: NVIDIA Streamline (DLSS, frame generation and Reflex),
   AMD FidelityFX, or Intel XeSS (which works on any card). With a PlayStation controller, install
   SDL3 too. Each comes straight from its maker and is checked before it is used.
5. **Choose the game**: on the *Play* page, click *Browse…* and pick the game's program in the
   folder of your copy. The launcher checks the game's version and your PC, and tells you if
   anything is missing.
6. **Click Play.** The first start prepares the shaders while tempo's start screen shows how far it
   is; this takes a few minutes, once. The controls wait until it is done. Later starts are quick.
7. **In the game**, press **F10** (or *View* and *Menu* together on a controller) to open tempo's
   settings: graphics, upscaling, frame generation, controls and more. Most changes apply at once.

<p align="center">
  <img src="docs/screenshots/start-screen.webp" alt="tempo's start screen: the metronome, the name and the shaders' progress" width="70%">
</p>

Later versions come through the launcher: it says when one is out, and *System > Updates* puts it
in ([Updates](#updates)).

### Controllers

Keyboard and mouse, and Xbox controllers, work as they are. The button prompts follow what you
last touched. For a PlayStation controller (DualShock 4 or DualSense), install SDL3 on the
launcher's *System* page, under *Components*.

### Updating

Download the new release and extract it over the old folder (or into a new one). Your saves,
profiles and settings are kept: they live in `%LOCALAPPDATA%\tempo`, or where you moved them
([The launcher](#the-launcher)), not in tempo's folder.

### If something goes wrong

- **The first start is slow**: that is the shaders being prepared; wait for the bar on the start screen
  to fill.
- **After a graphics driver update**, starts are slow again: under *System > Shaders*, prepare
  the shaders ahead before playing.
- **The game crashes or shows errors**: try again with *Safe mode* on (on the *Play* page), which
  turns off the upscaler, frame generation and Reflex for that run, and loads no mod.
- **To report a problem**, open an issue here with what you did, your graphics card and driver,
  and the log of that run: the *Logs* page shows it, and the files are in
  `%LOCALAPPDATA%\tempo\data\logs`.

---

The rest of this page is for those who want the details.

## The launcher

- **Play**: the game's program (its build is checked against the ones the layer knows), the
  player, a preset for the whole picture and the settings changed most often, anything this
  computer lacks of what the layer needs, how the shaders stand, then Play. The presets are
  *Series S* and *Series X* (the game's own picture), *Series X+* (where tempo
  starts: steadier light, reflections and shadows), *PS5 Pro*, *Performance* and *Beyond consoles*;
  taking one keeps your own choices under *Custom*, a press away.
- **Settings**: nine pages by subject (display with the upscaler and the sharpener, picture,
  textures, shadows, light and reflections, world, controls, the game, tempo itself), with a search; each option says what it
  does and its default, and can be reset, and one that only matters with another's choice shows
  under it once that is chosen. *For this PC* sets beside each choice what this computer asks for,
  and why; *Changed* lists every option away from its default.
- **Profiles**: the players, each with its own gamertag and saves: the one the game opens with,
  made, renamed (the first, `Player`, too) and removed, its saves kept so it can come back or
  deleted with it. With more than one, a switch has the launcher ask who plays at each Play.
- **Mods**: the mods folder and the native mods in it, each with its switch (below).
- **Benchmark**: about five minutes in which a camera flies through a few scenes of the game with
  your settings, no key pressed and no save touched, its figures over the picture as it goes, and
  what came of it: the average, the lows and the longest frame, the frame rate along the scenes,
  what each scene took of the card and of the processor, the clock the card ran at, and the run
  before it to compare with.
- **System**: *Shaders* (the caches and the precompile: the pipelines earlier runs used, made
  ahead after a driver update or a cleared cache), *Components* (the vendors' runtimes the layer
  loads but does not ship, below), *This computer* (against what the layer needs), *Folders*
  (where the cache and your saves are, below), *Updates* and *About* (the version and the desktop
  shortcut).
- **Logs**: the run's output.

<p align="center">
  <img src="docs/screenshots/launcher-profiles.webp" alt="The launcher's Profiles page" width="32%">
  <img src="docs/screenshots/launcher-mods.webp" alt="The launcher's Mods page" width="32%">
  <img src="docs/screenshots/launcher-system.webp" alt="The launcher's System page" width="32%">
</p>

In the game, **F10** (or View and Menu together on a pad) opens the settings menu. The game's
account picker opens tempo's own: pick a profile (the game opens with it next time too), or name
a new one. A name or a text the game asks for is typed in the same box, on the keyboard or, with
a pad, on the keyboard drawn in it.

The launcher and the menu are in the language Windows is shown in, where tempo has it: English,
Brazilian Portuguese, Spanish, French, German, Italian, Russian, Simplified Chinese and Japanese
(*Settings > tempo > Language* chooses another). Most were written without a native speaker's
review, and corrections are welcome. The logs and errors are in English.

<p align="center">
  <img src="docs/screenshots/menu.webp" alt="The settings menu over the game, blurred (the background here is simulated)" width="98%">
</p>

Everything the layer writes is under `%LOCALAPPDATA%\tempo`: `data` (saves, settings, profiles,
logs, mods) and `cache` (translated shaders, pipelines and decoded game data, which can always be
made again). *System > Folders* puts either in another folder or on another drive and moves what is
there. The graphics driver's own shader cache stays where the driver keeps it.

### Light and reflections

The game traces few rays and spreads them over many frames. At the console's settings its own
upscaler hides much of the noise that leaves; DLSS and DLAA show it. tempo changes the game's own
denoisers so that they hold steadier at few rays, with any upscaler, and all of it is on by
default:

- Walls and far facades in indirect light flicker far less in their corners.
- Glass shows all it reflects in its own light: no white, grainy double beside a character, and no
  black patches at a window's edge.
- The dark stains a lone ray left on polished floors are all but gone.
- The ground behind someone who walks by, and what a cut brings into view, starts with
  much less smoke and grain.

Four options in *Settings > Light and reflections* go further, or back to the game's own:

| Row | What it does |
| --- | --- |
| Reflection rays | *1 in 4 pixels*, the default, takes the grain out of glass at no cost we could measure; *1 a pixel* costs about 1.8 ms a frame on an RTX 4090 ([Performance](#performance)). |
| Steady indirect light | *Long* averages the light over twice the frames: walls pulse less with DLSS and DLAA, and a light turned on or off takes longer to settle. |
| Light in reflections | *Exact*, the default, or the game's own. |
| Light cache | *Long*, the default, keeps the sun on far things seen in a reflection from a wide view. |

What was measured, and how, is in [docs/notes/screen-probe-history.md](docs/notes/screen-probe-history.md),
[docs/notes/glass-reflections.md](docs/notes/glass-reflections.md) and
[docs/notes/rt-reflection-denoiser.md](docs/notes/rt-reflection-denoiser.md).

### HDR

With Windows' HDR on for the display, *Settings > Display > HDR* set to **on** makes the game
render HDR10 itself: no ReShade or add-on is needed. The row is read when the game starts (the game
asks about the display once), and with Windows' HDR off the run stays SDR and says so. The rest
changes while the game runs, from the launcher or the F10 menu:

| Row | What it does |
| --- | --- |
| HDR brightness, HDR peak brightness, HDR black level | The game's own three HDR settings, as its console menu has them. Peak is the display's unless chosen; black level 0 leaves black as black (an OLED), higher values lift the darkest tones. |
| HDR paper white | The brightness of white in tempo's panels and in the game's interface: 203 nits unless chosen. |
| HDR tone mapper | *The game's*, or *RenoDRT*: shadows and mid tones stay the game's and highlights go up to the HDR peak brightness. With the game's own, a brightness under 50 also dims the highlights (at 25 they end under half the peak). |
| *More options* under HDR | Contrast, highlights, shadows, black floor, saturation and highlight saturation under either tone mapper; blowout, hue correction and white clip under RenoDRT. Each does nothing at its default. |

Every upscaler (DLSS with and without Ray Reconstruction, FSR, XeSS, the game's), every sharpener,
Vibrance and every frame generator were measured in HDR and work as in SDR. What the game does in
HDR, and the numbers measured, are in [docs/notes/hdr.md](docs/notes/hdr.md).

### Components

Each is downloaded from its maker when asked, checked against the SHA-256 the launcher pins and its
Authenticode signature (where its maker signs it), and put in a folder beside `tempo.exe`:

| Folder | What | Without it |
| --- | --- | --- |
| `D3D12\` | Microsoft's Agility SDK 1.620.2 (`D3D12Core.dll`, `d3d12SDKLayers.dll`, from nuget.org) | Windows' own Direct3D 12 runtime |
| `streamline\` | NVIDIA Streamline 2.14.16 (`sl.*.dll`) and its DLSS 310.9.16 models (`nvngx_*.dll`) | no DLSS, Ray Reconstruction or DLSS frame generation; Reflex is the driver's own |
| `fsr\` | AMD FidelityFX 2.4.0 (loader, upscaler, frame generation) | no FSR |
| `xess\` | Intel XeSS 3.0.2 (`libxess.dll`, `libxess_fg.dll`, `libxell.dll`) | no XeSS |
| `sdl\` | SDL 3.4.22 (`SDL3.dll`, not signed: checked by its SHA-256 alone) | PlayStation controllers are not read |

### Updates

When it opens, the launcher asks `api.github.com` which is tempo's latest release; the switch on
*System > Updates* turns that off, and a button there asks. A newer release is shown with its
notes, and nothing is downloaded until you click *Update*: its package is then downloaded from
this project's releases, checked against the SHA-256 GitHub publishes for it, opened in the cache
folder, and put in the place of the programs. The launcher starts again, and the version replaced
is kept for *Roll back*. Settings, saves, caches and components are left as they are (the shaders
are made again where the update changes how they are translated).

The programs are not signed: the hash shows that the download arrived whole, not who made it.
`tempo.exe` itself never uses the network.

### Mods

tempo loads the native mods of one folder, `%LOCALAPPDATA%\tempo\data\mods`, into its process
before the game starts, once *Load mods* is on in the launcher's *Mods* page (off by default).
A mod is a folder of its own there, as its download unpacks: tempo loads the `.dll` and `.asi`
files of that folder and of the `mods` folder inside it (where a download made for a layer
keeps them), so a mod's files stay together and nothing has to be moved. Loose `.dll` and
`.asi` files in the mods folder itself load too: it is the layout other layers have, and an
installer that asks for a layer's mods folder takes that path. The `.asi` plugins beside a
plugin host (ViceHook) are left to the host, which loads them itself; a file name loads once,
from the mod lowest in the list that has it, so two mods that each bring the host share the lower
one's.

The launcher's *Mods* page lists them, a row for each mod and one for the loose files. A mod's
switch turns all of it off by renaming its folder to `name.off` (the ending other layers'
launchers use); a mod of more than one file opens to show them, each with a switch of its own
that renames that file alone, so a mod turned back on finds its files as they were. With *Load
mods* (the `mods` row of the settings) off, or in safe mode, none of them loads. The loose
files load first, then the mods in folders from the top of the list down, each with its number in
that order; of a file two of them bring, the lower one's is the one loaded, and any mod's wins over
a loose one. The arrows beside a mod move it in the order, which is kept in `tempo-order.txt` in the
mods folder (a name a line; a mod it does not name loads after the rest, by name). The run's log
names each mod file loaded, and so does every report in `crashes.log`.

A mod is someone else's program running inside the game, with everything your account can reach:
use only mods from people you trust. tempo does not download or check them, and nothing of theirs
is part of tempo. With mods on, try without them before reporting a problem. Seen to load and
run here, each from its own folder and both at once: ViceHook 0.10.1 with the Kerosene menu on
it, and the VISE runner bundle 0.7.0 (a mod that picks its keys by layer may take one of tempo's:
its own settings change them). Reports of what works are welcome.

### Command line

The launcher runs `tempo.exe` from its own folder, which can also be run by hand:

```
tempo.exe run <the game's folder>\<its program> --execute [--profile <name>]
tempo.exe check
```

`tempo check` reports what this computer has of what the layer needs.
[docs/switches.md](docs/switches.md) lists the `TEMPO_*` environment variables, for
experiments and diagnosis.

## How it works

tempo is a compatibility layer: it runs the console game's x86-64 code natively on Windows,
implements the console's system APIs, and translates the console's Direct3D 12 variant and its
shader programs to the PC's Direct3D 12. Its code base is CNF's larp (a modified version of
[VIctory](https://github.com/Marvisak/VIctory)) with [bandaid](https://github.com/dasidk/bandaid)
merged in, and the work of the forks [CREDITS.md](CREDITS.md) names.

Our focus is to bring together the fastest and most stable of that work, behind a better
experience for the player: one launcher and one in-game menu for every option, each with its
default and a reset, prompts that follow the device in use, and nothing to edit by hand.

### What tempo adds

Over the code base and the forks it carries, for the player:

- **One launcher** for everything: choosing the game and the console, profiles, every setting,
  the shader caches and precompile, the vendors' runtimes, the run's log, a desktop shortcut.
  It checks the computer and the game's build before Play, and Play brings the game's window
  forward.
- **Settings as controls, not files**: each option grouped by what it changes, shown with the
  control its values call for (choices, sliders, lists), the default it falls back to named
  under it, and a reset for the option, the page or everything. The video memory limits say
  what they do in plain words.
- **Advice from this PC**: *For this PC* names the options the card, the processor, the monitor or
  the last minute played speak for another choice of, with why, and takes one or all when asked.
- **A benchmark built in**, with a report to read, compare and copy.
- **A start screen of its own**: the metronome beats while the shaders are prepared, with the
  count under it, over the game's plain account screen.
- **Ray-traced light that holds steady** at the console's few rays, by changes to the game's own
  denoisers ([Light and reflections](#light-and-reflections)).
- **The same options in the game**: the settings menu (F10, or View and Menu together) in the
  launcher's look, over the game's picture blurred and paused, driven by pad, keyboard or mouse;
  LB and RB turn its pages. Most changes take effect at once, and the resolution changes while
  the game runs; for the rest, *Restart the game*, under its pages, starts it again, and
  *Close the game* ends it.
- **Prompts of the device in use**: the menu's and the game's own button prompts follow what was
  last touched: an Xbox pad, a PlayStation pad or the keyboard's keys.
- **Profiles in the game**: the game's account picker opens tempo's own, in the same look; a new
  profile is named, and a text the game asks for typed, with the pad or the keyboard.
- **Components fetched safely**: the vendors' runtimes are downloaded on request from their
  vendors, checked against pinned SHA-256 sums and their signatures; nothing of theirs is shipped.
- **Updates from the launcher**: it says when a newer tempo is out and, on a click, downloads it,
  checks it, takes the place of the old one and starts again; *Roll back* returns to the version
  before.

And in the code:

- Shader resources the game reads at fixed places are bound straight through the root signature
  (after vodka's port of Whiskey's promoted bindings), and long command lists are translated in
  pieces while the game still records them.
- A lean release: the two programs in a small package, built with whole-program optimization;
  the translator identifies itself by a hash made at build time rather than by its sources
  carried in the program.
- Every build (release, diagnostics, profiling, Aftermath) compiles and passes clippy with
  warnings as errors, and the tests pass.
- Facts the layer relies on are written down with their sources ([docs/notes/](docs/notes/)).

## Performance

We measure with [VIrage](https://github.com/VIrage-bench/VIrage), an open benchmark that starts a
new game and flies the camera along the same route, by day and by night, in the same weather, in
every run. These are the results of its reference track at 3840x2160 with the graphics settings
the game has on the console: the game's own upscaler, from a 2560x1440 picture.

| Part of the track | Average fps, the game's own rays | 99 % of the frames take at most | *Reflection rays* at quarter | at full |
| --- | --- | --- | --- | --- |
| **Whole track** | **60.0** | **29.1 ms** | **60.2** | **54.3** |
| From the shore out over the water | 75.2 | 16.6 ms | 75.3 | 57.3 |
| Over downtown streets | 58.3 | 25.9 ms | 58.4 | 54.5 |
| Along the coast | 60.7 | 22.6 ms | 61.1 | 56.7 |
| Down a town road | 62.2 | 22.1 ms | 62.7 | 58.7 |
| A walk through a house | 60.6 | 21.9 ms | 60.4 | 52.8 |
| A fast drive, 180 km/h | 54.4 | 33.4 ms | 54.5 | 51.3 |

*Reflection rays* (*Settings > Light and reflections*) is how many rays trace the reflections.
The game's own is one to four pixels at most, and one to sixteen on glass. **Quarter**, now the
default, is one to four everywhere: reflections in glass are steadier and thin things in them come
out whole, at no cost we could measure. **Full** is one a pixel and takes 1.8 ms more a frame; on
glass the picture is not better than quarter's.

Measured on 2026-12-21 on a Ryzen 7 9800X3D, a GeForce RTX 4090 (driver 621.47), 32 GB of memory
and Windows 11, with the code of `develop` after 0.5.0, VIrage 0.7.3 and no mods. The frame-rate
cap was lifted to see past it: in play it is 30, 40 or 60. Each number is the median of the runs
in which VIrage saw no other program load the computer in that part: four to six runs at the
game's own rays, two or three at the other two. Runs of the same settings differ by up to 5 %.

To repeat it, in a Command Prompt opened in the folder VIrage is unpacked in:

```
set TEMPO_RESOLUTION=3840x2160
set TEMPO_DISPLAY_MODE=window
set TEMPO_FRAME_RATE=240
set TEMPO_MODS=0
virage.exe --track virage-reference --env-prefix TEMPO_ --executable <tempo.exe> --game <the game's program>
```

`TEMPO_RT_REFLECTION_RAYS=title`, `quarter` or `full` gives each of the columns.

## Building and contributing

Contributions are welcome: read [CONTRIBUTING.md](CONTRIBUTING.md) first, for the rules on what
may enter the repository and how a change is checked. Work happens on the `develop` branch; `main`
holds the released versions, which follow semantic versioning.

Requirements: Rust (pinned in `rust-toolchain.toml`), the MSVC toolchain with a C++17 compiler, and
`dxc` (the one `DXC` names, else the newest of the Windows Kits, else `dxc` on the path), which
compiles the layer's own shaders (`crates/tempo-gpu/src/hlsl/`) as part of the build.

```
cargo build --release -p tempo -p tempo-launcher
cargo test --workspace
```

`scripts\dist.ps1` builds the release package (`target\dist\tempo-<version>.zip`) with the `dist`
profile; a release's is built with the counts of a played session and published by hand
(CONTRIBUTING.md, "Versions and releases"). The build also compiles replacement shaders, from a local copy
that `TEMPO_SHADERS_DIR` names (they are made from the game's own programs, so none is in the
repository), into `target\shader-replace\`; without them the layer translates every program
itself, as the releases do.

The sources of libopus 1.5.2 and libdeflate 1.27 are included, unmodified, under `third-party/`
and built by `crates/tempo-opus` and `crates/tempo-deflate`; `TEMPO_OPUS_SRC` and
`TEMPO_DEFLATE_SRC` name other copies. After cloning, enable the repository's hooks once:
`git config core.hooksPath .githooks`.

## History

- **From scratch** (early December 2026): a layer written anew reached the game's first screen,
  its intro and its loading screen. The facts it established are kept, with their sources, in
  [docs/notes/](docs/notes/).
- **CNF's larp as the base** (2026-12-08): rather than redo what the VIctory forks had reached,
  the code base became CNF's larp, renamed tempo, to be refactored with what the first attempt
  taught.
- **bandaid merged in** (2026-12-10): bandaid's processor and card work, HDR10, Ray
  Reconstruction, the frame generators and the forks it carries, with tempo's launcher, settings
  menu and profile picker over them.
- **Promoted bindings** (2026-12-15): from vodka 0.7.2, the shader resources read at fixed places
  bound through the root signature (in our measurements at 4K, about +9 % frames per second for
  the constant and buffer views, and 2 % more for the images).

## Documents

- [docs/architecture.md](docs/architecture.md): the crates, a run, the principles.
- [docs/notes/](docs/notes/): facts the code relies on, each with its source.
- [docs/switches.md](docs/switches.md) and [docs/bandaid.md](docs/bandaid.md): the switches, and
  how bandaid's performance work was measured.
- [CREDITS.md](CREDITS.md): the projects this one builds on, and their authors.
- [CONTRIBUTING.md](CONTRIBUTING.md): how to contribute.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE).
