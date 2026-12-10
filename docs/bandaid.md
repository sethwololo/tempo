> bandaid's README at its efa018b, kept for its notes on what each switch does and how it was
> measured (renamed to tempo, as the code). In this tree: bandaid's Dear ImGui menu and its font,
> its launcher, `configure.cmd`, `series-*.cmd`, `options.ini` and `scripts/` are not taken (the F10
> menu and the launcher are tempo's), nor its AVX2 BCPack decoder, which needs a table file whose
> origin is not clean (CLAUDE.md, Provenance). Its default switches are `apps/tempo/src/main.rs`'s
> `DEFAULT_SWITCHES`, with its launch script's additions.

# bandaid

A compatibility layer that runs an Xbox Series title natively on Windows from
files the user supplies. This is a modified version of an existing
GPL-3.0-or-later project (see Credits); the changes are listed below.

**This repository contains no game files, code or assets.** You need your own
copy of the game. It is not affiliated with or endorsed by the game's
developer or publisher.

## Running

This repository is source only. Build it as described under "Building", then:

1. `configure.cmd`: once, names the game: its folder, or its program (the
   `.exe`) when the folder has more than one. It also puts Microsoft's
   D3D12 Agility SDK runtime 1.620.2 (`D3D12Core.dll`, `d3d12SDKLayers.dll`) in
   `target\release\D3D12\`, beside `bandaid.exe`: it downloads the package
   `Microsoft.Direct3D.D3D12` from nuget.org and checks both files' SHA-256
   and Microsoft signature (`scripts\agility.ps1`). Run it again to change
   the game.
2. `series-x.cmd` starts the game; it sees an Xbox Series X.
   `series-s.cmd` the same, as an Xbox Series S.
   Either keeps the intro video with `-Intro`: `series-x.cmd -Intro`.

Or use the launcher, `target\release\bandaid-launcher.exe` (built with
`cargo build --release -p bandaid-launcher`): a window drawn like the in-game
settings menu. Its pages choose the game's program (written to `game-dir.txt`
as `configure.cmd` writes it) and fetch the D3D12 runtime (`scripts\agility.ps1`),
set every line of `options.ini` (only the values change; the comments stay), and
start the game as Series X or Series S, with or without the intro, through
`scripts\launch.ps1` as the `.cmd` files do. It minimises while the game runs.
Arrows, Enter, Escape and Q/E (or the mouse, or a pad) work it.

`options.ini` holds the frame-rate cap, the output size, the game's budget for
streamed textures, where the cache and the saves are kept, and the DLSS and
FSR folders; it is read at each launch and explains each line. By default the
cache and the saves are tempo's own folders (`%LOCALAPPDATA%\tempo\cache` and
`\data`), so shaders and pipelines tempo already compiled are used. The log is
`logs\play.log`.

Both launchers clear any `TEMPO_` switch already set and start the game with
bandaid's settings only (the switches under "Default switches"). Settings are
changed in game with **F10**; **F9** shows the performance panel. Both are drawn
with Dear ImGui (`TEMPO_MENU=imgui`), sharp at the screen's own scale, in Segoe UI
and Bahnschrift (Windows' own fonts; Inter, included, where they are missing).

## Controls

Keyboard and mouse are on by default (`TEMPO_CONTROLS=mnk`), read with a mouse
thread of their own (`TEMPO_MOUSE_THREAD=1`) for an even look. Shift sprints,
Ctrl crouches. A `controls.ini` next to the program (or `TEMPO_CONTROLS_INI`)
changes the bindings. Change `TEMPO_CONTROLS` to `pad` in `scripts\launch.ps1` to use a controller only.

`controls.ini` lines are `action = keys | how` (two keys or more an action, `none`
for none); the file may be UTF-8, UTF-16 or a code page. Besides the bindings
(all are listed in `crates/larp-hle/src/modules/gameinput/binds.rs`), these
lines and switches (a line of the file wins over its switch):

| Line | Switch | Default | What it does |
|---|---|---|---|
| `profile = classic` | | the owner's keymap | larpcity's Classic PC layout: Space jumps, B melees (X), Shift runs, Ctrl crouches (B), F / E enter, G walks (the horn at the wheel), H headlights, Q radio at the wheel, I J K L look, the numpad and W A S D fly; the file's own lines still win |
| `keyboard_driving` | `TEMPO_KEYBOARD_DRIVING` | `1` | at the wheel W / S are gas / brake (RT / LT) and Shift / Ctrl lean; a passenger's W / S move the stick. `car_mode` (CapsLock) still switches them by hand |
| `vehicle_auto_center` | `TEMPO_VEHICLE_AUTO_CENTER` | `auto` | the vehicle camera's auto-centre against the mouse: `auto`, `off`, `on` (the launcher's `vehicle_camera` row) |
| `headlights` | | `L` | X at the wheel only (was D-pad Right) |
| `vehicle_horn`, `radio_wheel` | | none | L3, D-pad Left at the wheel only; there the key presses nothing else |
| `walk` | `TEMPO_WALK_KEY` | none | held on foot: the left stick shortened to `walk_scale` |
| `walk_scale` | `TEMPO_WALK_SCALE` | `0.4` | 0.1 to 0.95 |
| `flight_throttle_up`, `flight_throttle_down`, `flight_yaw_left`, `flight_yaw_right`, `flight_pitch_down`, `flight_pitch_up`, `flight_roll_left`, `flight_roll_right`, `flight_fire`, `flight_gear` | | none (`classic`: W / Num+, S / Num-, A / Num7, D / Num9, Num8 / I, Num5 / K, Num4 / J, Num6 / L, Space / Num0, G) | an aircraft's pilot seat only (RT, LT, X, B, the left stick, RB, L3); there their keys press nothing else, a claimed mouse button no trigger. Without any, W / S are the throttle there |
| `flight_mouse` | `TEMPO_FLIGHT_MOUSE` | `0` | with flight keys, the mouse flies (pitch and roll) in the pilot's seat instead of turning the camera |
| `ads_sensitivity` | `TEMPO_ADS_SENS` | `1.0` | the mouse's sensitivity times this while a weapon is aimed on foot (0.1 to 2), the 1:1 look and `mouse_mode = stick` alike |
| `lmb_melee` | `TEMPO_LMB_MELEE` | `0` | on foot and unarmed, the left button also melees (X) |

While captured the cursor is held at the window's centre; F10 lets it go and the
first mouse move after the menu shuts takes it back. What closed the F10 menu is
kept from the game until let go (at most 2 s), no longer everything held.
An input script (`TEMPO_INPUT_SCRIPT`) may start with a byte order mark.

PlayStation pads (DualShock 4, DualSense, USB or Bluetooth) are found on their
own; `TEMPO_DUALSENSE=0` turns that off. A DualSense gets the title's
adaptive-trigger effects (`TEMPO_DS_TRIGGERS=0` turns them off).

The game's button prompts are redrawn at the start (`prompts` in `options.ini`,
`TEMPO_PROMPTS`; also in the launcher): `keys` shows each button as a key cap of
the key `controls.ini` (or `bindings.ini`) binds to it, `playstation` as a
PlayStation pad's symbols, `xbox` leaves the game's own. `auto`, the default,
shows key caps with the keyboard and mouse (`TEMPO_CONTROLS=mnk`) or no pad,
PlayStation symbols with a DualSense or DualShock 4, else the Xbox buttons.
The prompts are read once: a rebinding shows at the next start. They need the
game build tempo's prompts know (`build  Xbox Series master` at the top of
`logs\play.log`); another keeps the game's own.

## Optional features (off; add a line to the switches in `scripts\launch.ps1` to turn one on)

| Switch | What it does |
| --- | --- |
| `TEMPO_SKIP_INTRO=1` | Skips the intro movies, straight to the menu (`TEMPO_SKIP_BINK=1` skips every movie). |
| `TEMPO_FIRST_PERSON=1` | First-person view on foot and driving. **F7** toggles it in game (`TEMPO_FIRST_PERSON_KEY` names another key, `none` for none). |
| `TEMPO_RESOLUTION=WxH` | Output size; a size wider than 16:9 (2560x1080, 3440x1440, 5120x1440 ...) runs natively ultrawide. `TEMPO_HUD_PLACEMENT=edges` moves the HUD to the screen's edges, `TEMPO_HUD_SCALE` sizes it. |
| `TEMPO_HDR=1` | HDR10 output on an HDR display (Windows HDR on). |
| `TEMPO_LUMASHARPEN=<0..3>` | Sharpening of the final picture. |
| `TEMPO_VIBRANCE=<-1..1>` | Colour vibrance of the final picture. |
| `TEMPO_UPSCALER=dlss` / `fsr` / `dlss-rr` / `dittosr` | NVIDIA DLSS, AMD FSR, DLSS Ray Reconstruction (NVIDIA RTX), or DittoSR (its files in a `dittosr` folder beside the program, or `TEMPO_DITTOSR_PATH`; not included) in place of the title's own upscaler. Also in the F10 menu. |
| `TEMPO_FRAME_GENERATION=1` / `2` / `3` | Frame generation, 2x / 3x / 4x (needs an upscaler above). `TEMPO_FRAME_GENERATOR` picks what makes the frames: `dlss` (RTX 40 and 50), `fsr` (any card), `mvfg` (the layer's own from the title's motion vectors, any card), `ditto` (DittoSR's runtime) or `skodar` (DLSS frame generation shown and paced by NVIDIA Streamline's swap chain; RTX 40 and 50, Streamline's files in a `streamline` folder beside the program, not included; taken at the next start). Also in the F10 menu. |
| `TEMPO_EXPOSURE=<-2..2>` | Exposure of the final picture in EV steps. Also in the F10 menu. |
| `TEMPO_PANEL_FONT=pixel` / `ui` | The performance panel's text in the overlay's own pixel font (drawn at a whole-pixel scale of the display's DPI) or in the menu's font, in place of the default Cascadia Mono (Consolas where it is missing). |
| `TEMPO_PANEL_COLOURS=blue` / `series` | The performance panel with blue values too, or in the menu's white, blue and pink, in place of the default: white text, grey labels, the frame bars and the card's and processor's bars in tempo's blue. |

## Performance changes

Every change is behind a switch. The ones a plain start turns on are listed
under "Default switches".

**Recording and translation on worker threads**

- A title list's calls are only written down on the title's thread and
  translated by a pool of threads of ours (`TEMPO_DEFER`,
  `TEMPO_DEFER_WORKERS`), replayed with the state's lock held over runs of
  notes (`TEMPO_REPLAY=lean`).
- The submitting thread translates later lists of its submission while it
  waits for an earlier one (`TEMPO_EXEC_HELP`).
- The once-a-frame pass over the view heap's buffer views is made ahead of
  the frame on a thread of its own (`TEMPO_HEAP_AHEAD`), and a slot the pass
  itself makes is not looked at again (`TEMPO_HEAP_LOOKS=lean`).
- State a host list already has is not sent again (`TEMPO_HOST_DEDUPE`).
- The heap pass and a submission stand aside for a thread asleep on a host
  heap's lock (`TEMPO_MADE_YIELD`).

**Fed heap and copy queue**

- The title's bytes are copied into upload memory with the feed's lock let
  go (`TEMPO_FEED_COPY=unlocked`).
- A thread of the feed's own records its copies ahead of the submissions
  (`TEMPO_FEED_SEND=prepared`).
- The copy queue's runs are sorted and clustered, and copies that follow on
  from one another are recorded as one (`TEMPO_COPY_FAST`).
- Executes that follow one another on a queue are sent as one host
  submission (`TEMPO_EXEC_BATCH`).
- Costs that feed nothing the card or the title needs are left out
  (`TEMPO_TRIM`).
- The fed heap's copies of cache write-backs and transient releases read the
  title's memory where it lies, with no processor copy and no upload memory
  (`TEMPO_INPLACE`).

**Pieces, textures and pipelines**

- Pieces are made and released at a cost that does not grow with the number
  live (`TEMPO_PIECES=fast`), and a submission takes their copies without
  waiting for a making (`TEMPO_PIECES_TAKE=apart`).
- A mip handle's texture is made where its reads land, ahead of the
  submission (`TEMPO_TEX_AHEAD`).
- Mesh pipelines made in play are drawn with once on the worker that made
  them, so the driver's compile does not land in a frame (`TEMPO_MESH_WARM`).
- A draw whose pipeline is not made yet is skipped while it is made (one that
  writes depth too, unless it is a pass over the screen or an occlusion query),
  and that pipeline goes to the front of the queue (`TEMPO_PIPE_SKIP=wide`).
- The pipelines asked for in play are written down and made at the next
  start's menu (`TEMPO_PIPE_PRELOAD`).
- The view table's growth in long play is held back (`TEMPO_VIEW_LEAKS`), and
  the title's finish job is spared objects its map does not hold
  (`TEMPO_VIEW_FINISH_GUARD`).

**Audio**

- Opus packets are decoded with libopus (`TEMPO_OPUS=lib`).
- The audio commands and the convolution reverb run off the title's thread
  (`TEMPO_APU_AHEAD`, `TEMPO_DSP_AHEAD`), and the mix gives the stream lock back
  when it has no output stream (`TEMPO_AUDIO_MIX_UNLOCK`).

**Storage**

- zlib streams are inflated whole with libdeflate (`TEMPO_INFLATE=libdeflate`).
- Up to a set number of MB of the arena's given-back pages stay committed
  (`TEMPO_ARENA_KEEP`).

**Thread placement from the host's topology**

- Counts and placement come from the host's description (CPU sets, cores,
  efficiency classes), and fall back to no placement where it says nothing.
- On a host with two hardware threads a core, the title's frame-critical
  threads get the first thread of the fast cores (`TEMPO_CORES=smt`).
- Work nobody waits for prefers the slowest class (`TEMPO_XLATE_PLACE=slow-first`).
- The chain threads run at the title's top worker level
  (`TEMPO_CHAIN_PRIO=title`), the locks they share with title threads lend
  their priority (`TEMPO_LOCK_BOOST`), and the system's dynamic boosts are off
  for the process (`TEMPO_NO_BOOST`).
- The process tags itself High quality of service (`TEMPO_QOS=high`).

**Other**

- On a host without `clzero`, the title's zeroing loops are replaced in its
  code at their first fault (`TEMPO_PATCH_CLZERO`), with a record of writable
  title memory (`TEMPO_INSN_RECORD`).
- The runtime's background shader work is off (`TEMPO_D3D12_BACKGROUND=0`).
- The card's time is measured by the lists' own stamps alone
  (`TEMPO_CARD_MARKS=lists`).
- The performance overlay is shown from the start (`TEMPO_PERF_OVERLAY`) and
  drawn on a thread of its own (`TEMPO_OVERLAY_THREAD`).

## What bounds the frame

These findings come from traces of real play (thread context switches and
stack samples, recorded while driving and standing in the busiest parts of
the city), with each change compared on the same save in the same place.

### Critical threads

The frame is made by a short chain of threads: the title's render thread and
the job threads it waits for, then the layer's translators and its submitting
thread, which hands the card its lists. Any of them running late makes the
frame late; these are the critical threads.

- **The frame is bound by processor capacity at its start.** At the start of
  a heavy frame the title's own frame threads were ready to run with no core
  free for them 34-44 % of the time. The cores were busy with the title's
  other jobs and with the layer's work, not idle.
- **Moving work does not shorten the frame.** Moving the layer's work from
  one thread to another, or raising and lowering priorities, did not make
  frames shorter. The clearest test: running the translators at the title's
  own job priority cut the submitting thread's wait for translations from
  12-16 ms to 2-3 ms, and frames were no faster, because the cores it gained
  came out of the title's threads.
- **While streaming, total work decides.** Driving through the city, the
  frame is bound by all the processor work that has to happen in it, not by
  any one wait. Ordering and priority work is finished; what is left is doing
  less work.

So the changes do two things. They keep the critical threads on the cores
that run them fastest, unwaited for: on a host with two hardware threads a
core, the frame threads get the first hardware thread of the fast cores
(`TEMPO_CORES=smt`), work nobody waits for goes to the slowest class
(`TEMPO_XLATE_PLACE=slow-first`), locks shared with title threads lend their
priority (`TEMPO_LOCK_BOOST`), and placement always comes from the host's own
topology, with no placement where it says nothing. And they cut the total
processor work of a frame (the table below).

### Overall processor use and card idle

**Card idle** (the panel's row) is the time in each frame the card had
nothing queued: it waited for the processor side to hand it a list. It is
processor time showing up on the card.

- The translators work in bursts and each burst waits for free cores, so
  **any other work on the machine adds straight to card idle**, even work
  that looks small in Task Manager.
- In one recorded drive, programs outside the game took about 230 ms of core
  time a frame (summed over all cores) in slow frames, against about 30 ms in
  typical ones: a development tool, version control, the antivirus scanning
  the files those touched, Task Manager, shells and system queries. That is as
  large as the growth of the title's own job threads in those frames.
- Recording a trace with stack sampling raised card idle from 4-8 ms to
  15-25 ms from the second the recording started.
- Driving with nothing else running, card idle is about 2-3.5 ms in quiet
  seconds and 6-20 ms in seconds of heavy streaming.

What to do with it: close what runs in the background while playing
(downloads, launchers, browsers with video, anything scanning or indexing).
The panel shows which side bounds a frame: **CPU time** is the frame less the
time the submitting thread stood waiting on the card, **GPU time** the frame
less the card's idle time. When card idle rises together with CPU time, the
frame is processor-bound and a faster card will not help it.

### Processor work cut

Every change is behind its switch; "on" means `series-x.cmd` and
`series-s.cmd` turn it on, "always" that it has no switch.

| Area | Change | Switch | |
| --- | --- | --- | --- |
| Recording | A title list's calls are only written down on the title's thread; the translation runs on a pool of the layer's threads | `TEMPO_DEFER`, `TEMPO_DEFER_WORKERS` | on |
| Recording | Notes are replayed with the state's lock held over runs of them, not taken per note | `TEMPO_REPLAY=lean` | on |
| Recording | The submitting thread translates later lists of its submission while it waits for an earlier one | `TEMPO_EXEC_HELP` | on |
| Recording | State a host list already has is not sent again | `TEMPO_HOST_DEDUPE` | on |
| View heap | The once-a-frame pass over the heap's buffer views is made ahead of the frame, on a thread of its own | `TEMPO_HEAP_AHEAD` | on |
| View heap | A slot the pass itself made is not looked at again | `TEMPO_HEAP_LOOKS=lean` | on |
| View heap | The heap pass and a submission stand aside for a thread asleep on a host heap's lock | `TEMPO_MADE_YIELD` | on |
| View heap | The view table's growth in long play is held back; the title's finish job is spared objects its map does not hold | `TEMPO_VIEW_LEAKS`, `TEMPO_VIEW_FINISH_GUARD` | on |
| Copies | The title's bytes are copied into upload memory with the feed's lock let go | `TEMPO_FEED_COPY=unlocked` | on |
| Copies | The feed's own thread records its copies ahead of the submissions | `TEMPO_FEED_SEND=prepared` | on |
| Copies | Copy runs are sorted and clustered; copies that follow on are recorded as one | `TEMPO_COPY_FAST` | on |
| Copies | Write-backs and transient releases are copied from the title's memory where it lies: no processor copy, no upload memory | `TEMPO_INPLACE` | on |
| Submission | Executes that follow one another on a queue go as one host submission | `TEMPO_EXEC_BATCH` | on |
| Submission | Bookkeeping that feeds nothing the card or the title needs is left out | `TEMPO_TRIM` | on |
| Submission | The card's time is measured by the lists' own stamps alone, no extra queries | `TEMPO_CARD_MARKS=lists` | on |
| Pieces | Pieces are made and released at a cost that does not grow with the number live | `TEMPO_PIECES=fast` | on |
| Pieces | A submission takes pieces' copies without waiting for a making | `TEMPO_PIECES_TAKE=apart` | on |
| Textures | A mip handle's texture is made where its reads land, ahead of the submission | `TEMPO_TEX_AHEAD` | on |
| Pipelines | Pipelines made in play are drawn with once on the worker that made them, so the driver's compile does not land in a frame | `TEMPO_MESH_WARM` | on |
| Pipelines | A draw is skipped while its pipeline is made, and that pipeline jumps the queue: one that writes colour, or depth or stencil too (not a pass over the screen, an occlusion query, compute, or a draw that stores through memory, which still wait); `colour` skips colour-only draws alone | `TEMPO_PIPE_SKIP=wide` | on |
| Pipelines | Any draw whose pipeline is not made yet is skipped while it is made, whatever it writes (the culling chain, compute, bakes and passes over the screen still wait); wider than `TEMPO_PIPE_SKIP=wide` | `TEMPO_COMPILE_ASYNC=1` | on |
| Pipelines | Pipelines asked for in play are written down and made at the next start's menu | `TEMPO_PIPE_PRELOAD` | on |
| Pipelines | A pipeline the title creates in play is made at once, ahead of the queue, and kept, so its first draw does not wait for it | `TEMPO_FIRST_DRAW=1` | off |
| Pipelines | The runtime's background shader work is off | `TEMPO_D3D12_BACKGROUND=0` | on |
| Audio | Opus is decoded with libopus, and decoders are kept and reused, not made per stream | `TEMPO_OPUS=lib` | on |
| Audio | XMA decoding uses tables made once per frame length: bit-identical output, about 14 % less decoder time | | always |
| Audio | Audio commands and the convolution reverb run off the title's thread | `TEMPO_APU_AHEAD`, `TEMPO_DSP_AHEAD` | on |
| Audio | The mix gives the stream lock back when it has no output stream | `TEMPO_AUDIO_MIX_UNLOCK` | on |
| Storage | zlib streams are inflated whole with libdeflate | `TEMPO_INFLATE=libdeflate` | on |
| Memory | Up to a set number of MB of the arena's given-back pages stay committed, not given back and asked for again | `TEMPO_ARENA_KEEP` | on |
| Title code | On a host without `clzero`, the title's zeroing loops are replaced in its code at their first fault, not trapped each time | `TEMPO_PATCH_CLZERO`, `TEMPO_INSN_RECORD` | on |
| Threads | Thread counts and placement come from the host's topology (CPU sets, cores, efficiency classes) | | always |
| Threads | Frame-critical threads get the first hardware thread of the fast cores | `TEMPO_CORES=smt` | on |
| Threads | Work nobody waits for prefers the slowest core class | `TEMPO_XLATE_PLACE=slow-first` | on |
| Threads | The chain threads run at the title's top worker level | `TEMPO_CHAIN_PRIO=title` | on |
| Threads | Locks shared with title threads lend their priority | `TEMPO_LOCK_BOOST` | on |
| Threads | The system's dynamic priority boosts are off for the process | `TEMPO_NO_BOOST` | on |
| Threads | The process tags itself High quality of service, so it is not parked on slow cores | `TEMPO_QOS=high` | on |
| Overlay | The performance panel is drawn on a thread of its own | `TEMPO_OVERLAY_THREAD` | on |
| Input | The mouse is read on a thread of its own | `TEMPO_MOUSE_THREAD` | on |
| Copies | The fed heap's queue is split by 64 KiB stripes into shards with a lock each, so announcing threads stop waiting on one lock | `TEMPO_HEAPFEED_SHARDS=<2..16>` | off: measured, the waiting moves to other locks and processor time rises; no faster frames |
| Recording | A host list remembers the last 32 copies it holds, not 8, so more repeat holds take no lock | `TEMPO_HELD_LATELY=32` | off: measured only together with the shards, no gain shown |
| Recording | Owned-memory and heap-range checks answer the common cases with no lock | `TEMPO_REGIONS_FAST=1` | off: measured only together with the shards, no gain shown |
| Recording | A reader of a descriptor record being written yields its core after 32 spins, not spinning on | `TEMPO_SPIN_YIELD=1` | off: measured only together with the shards, no gain shown |
| Recording | Counters bumped at every view are kept per thread and summed at the report | `TEMPO_HOT_COUNTERS=split` | off: measured only together with the shards, no gain shown |
| Storage | Requests read beside their destination reuse each storage thread's buffers instead of fresh zeroed ones | `TEMPO_DSTORAGE_SCRATCH=1` | off: measured only together with the shards, no gain shown |
| Storage | BCPack is decoded with AVX2 lanes where the processor has them (byte-identical output, scalar elsewhere) | `TEMPO_BCPACK_AVX2=1` | off: measured only together with the shards, no gain shown |

## Default switches

`series-x.cmd` and `series-s.cmd` set these (in `scripts\launch.ps1`); to change or remove one, edit it there.

`TEMPO_PERF_OVERLAY=1`, `TEMPO_DEFER=1`, `TEMPO_DEFER_WORKERS=8`,
`TEMPO_INSN_RECORD=1`, `TEMPO_D3D12_BACKGROUND=0`, `TEMPO_PATCH_CLZERO=1`,
`TEMPO_FEED_COPY=unlocked`, `TEMPO_HEAP_LOOKS=lean`, `TEMPO_HEAP_AHEAD=1`,
`TEMPO_FEED_SEND=prepared`, `TEMPO_TRIM=1`, `TEMPO_QOS=high`,
`TEMPO_REPLAY=lean`, `TEMPO_EXEC_BATCH=1`, `TEMPO_OPUS=lib`,
`TEMPO_INFLATE=libdeflate`, `TEMPO_PIECES=fast`, `TEMPO_PIECES_TAKE=apart`,
`TEMPO_TEX_AHEAD=1`, `TEMPO_OVERLAY_THREAD=1`, `TEMPO_CHAIN_PRIO=title`,
`TEMPO_LOCK_BOOST=1`, `TEMPO_CORES=smt`, `TEMPO_XLATE_PLACE=slow-first`,
`TEMPO_NO_BOOST=1`, `TEMPO_ARENA_KEEP=256`, `TEMPO_HOST_DEDUPE=1`,
`TEMPO_EXEC_HELP=1`, `TEMPO_COPY_FAST=1`, `TEMPO_VIEW_LEAKS=1`,
`TEMPO_VIEW_FINISH_GUARD=1`, `TEMPO_AUDIO_MIX_UNLOCK=1`, `TEMPO_APU_AHEAD=1`,
`TEMPO_DSP_AHEAD=1`, `TEMPO_MADE_YIELD=1`, `TEMPO_CARD_MARKS=lists`,
`TEMPO_MESH_WARM=1`, `TEMPO_PIPE_SKIP=wide`, `TEMPO_COMPILE_ASYNC=1`, `TEMPO_INPLACE=1`,
`TEMPO_CONTROLS=mnk`, `TEMPO_MOUSE_THREAD=1`, `TEMPO_MENU=imgui`, and `TEMPO_PIPE_PRELOAD`, the list of pipelines
made in play, kept with the other caches (`%LOCALAPPDATA%\tempo\cache\pipelines`, or
`TEMPO_CACHE_DIR`) and made at the next start's menu.

Also on by default, each with a way to turn it off:

- `TEMPO_AUDIO_HELPER=fast`, `TEMPO_WARM=used` (`warm_up = all` in options.ini, or the launcher's Pipeline
  warm-up row, makes every known pipeline at the start instead), `TEMPO_BACKBUFFER_BUDGET=fit`,
  `TEMPO_DRIVER_CACHE_TRIM=1`.
- Dynamic weather and season fixes (from larp-dilih, by sov87): `TEMPO_WEATHER_FIX=0` turns them off.
- GPU breadcrumbs for one start after a device-removed crash (from larp-dilih), so a repeat names the
  command that failed: `TEMPO_D3D12_DRED=0` keeps them off, `TEMPO_D3D12_DRED=1` always on.

## Credits

- **Marvisak and the contributors of the upstream project** this is a
  modified version of (GPL-3.0-or-later; so is this version).
- **Darner** by TrustNo1 and its contributors (GPL-3.0): the mouse and
  keyboard support (bindings, the 1:1 look hook, the map and menu hooks) and
  the idea of replacing the title's zeroing loops in place.
- **The larp-dilih fork (1.2.3) and the contributors it carries**
  (GPL-3.0 and GPL-3.0-or-later): intro skipping (C-GDev), first-person view,
  ultrawide output and HUD placement, HDR10, LumaSharpen and vibrance, DLSS
  Ray Reconstruction (DropItLikeItsHot), the slot-free queue's cursor (eyyun),
  the stripped tiled shadow programs (Bruno Magalhães), spare Opus decoders
  (GIMZZY), quad mask pipelines kept once made (hederbrian), the host topology
  rule for thread counts, and the view-table fixes of larp-homie's
  contributors and vMohammad24. Each is credited again in the comments where
  it is used.
- **Frame generation, from the larp-dilih fork (1.2.3)** (GPL-3.0 and
  GPL-3.0-or-later): MVFG, its own generator from the title's motion vectors
  (ported there from a PS5 fork of the same title); Skodar, DLSS frame
  generation through Streamline after the way Darner drives it (its
  Streamline ABI from Darner); the DittoSR runtime beside FidelityFX; the
  interface-free colour capture; the card's maker check. The NGX and
  Streamline frame-generation paths are CNF's, Streamline as an opt-in
  r32601366's, the pacer fixes yyc160's and Oliwier Kulczycki's, the extra
  swap chain buffers for 3x and 4x dheerajc8073's, and live exposure
  gamingwithhomie's.
- **FrancescoGelosoEterea's fork** (marquezini, GPL-3.0): the DualShock 4 and
  DualSense reading and rumble.
- **[larpcity/larp](https://github.com/larpcity/larp)** (v1.3.0, GPL-3.0-or-later):
  the key-cap and PlayStation button prompts (`TEMPO_PROMPTS`: `tempo-game`'s
  `prompts`, the UI movie reader `tempo-formats`' `gfx`, `tempo-core`'s `pad`,
  the loader's pointer slots and the hook's offsets for the master build);
  and its keyboard and mouse work: keyboard driving (66269a7), the in-vehicle,
  walk, aim-sensitivity and unarmed-melee keys (ab2b8f9), the pilot seat's
  flight keys and mouse (83cf82f, 4cca837, 43620b3), headlights on X (5d6dee0),
  the Classic PC profile (b2891e7), the cursor held at the centre (b4a934f),
  raw input moved to the capturing window (0aa3fc8), the F10 close swallow
  (2cf1ff7), a `controls.ini` that is not UTF-8 (db2e75e), and the seat and
  weapon reads behind them.
- **larpcity/larp's DualSense work** (Mert Bak and contributors, after lobomfz/VIctory-xmem#273; GPL-3.0-or-later): PS5 adaptive triggers and strength, the R2 vehicle notch, the PS5 rumble curve, the title's light bar (also on a DualShock 4), USB haptics, the touchpad and the release on connect, disconnect and exit.
- **jaxe** (GPL-3.0): the in-place copy method (`TEMPO_INPLACE`).
- **[Opus](https://opus-codec.org/)** by Xiph.Org and its contributors
  (BSD-3-Clause): libopus 1.5.2, in `third-party/opus-1.5.2`.
- **[libdeflate](https://github.com/ebiggers/libdeflate)** by Eric Biggers
  (MIT): libdeflate 1.27, in `third-party/libdeflate-1.27`.
- **[Dear ImGui](https://github.com/ocornut/imgui)** by Omar Cornut and its
  contributors (MIT): Dear ImGui 1.93.1 and its D3D12 backend, in
  `third-party/imgui-1.93.1`; the F10 menu and the F9 panel.
- **[Inter](https://github.com/rsms/inter)** by Rasmus Andersson and The Inter
  Project Authors (SIL Open Font License 1.1): Inter 4.1, in
  `third-party/inter-4.1`; the menu's font where Segoe UI is missing.
- D3D12 Memory Allocator (AMD, MIT), NVIDIA Image Scaling (NVIDIA, MIT) and
  the AMD texture and Valve shader tables, with their licence notices in the
  files that carry them.

## Building

Requirements: Windows 10/11 x64, Rust (pinned in `rust-toolchain.toml`), a
C/C++17 compiler (MSVC), and `dxc` (the one `DXC` names, else the newest of
the Windows Kits, else `dxc` on the path).

```powershell
cargo build --release -p tempo
```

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

GPL-3.0-or-later. See [LICENSE](LICENSE). This version was modified from its
upstream in December 2026.

clank
