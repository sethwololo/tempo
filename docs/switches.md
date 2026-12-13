# Switches

Every `TEMPO_*` environment variable the tree reads, by what it is for. They came with CNF's larp
(as `LARP_*`, see CLAUDE.md, Code base); the refactor folds each into a default or a setting, or
deletes it, along with its row here. A new switch exists only for an experiment (CLAUDE.md, Rules
of the code) and gets a row when it is added.

"Diagnostics" marks a switch read only by a build with the `diagnostics` feature.

## Where things are

| Switch | What it is |
|---|---|
| `TEMPO_DATA_DIR` | What the title writes and keeps: saves, settings, profiles, the launcher's choices and logs. Default `%LOCALAPPDATA%\tempo\data`. |
| `TEMPO_CACHE_DIR` | What the layer derives and can make again: shader translations, pipelines, prepared programs, decoded DirectStorage data. Default `%LOCALAPPDATA%\tempo\cache`. |
| `TEMPO_GAME_DIR` | The title's folder, for the commands that take none on the command line. |
| `TEMPO_STREAMLINE_DIR` | NVIDIA Streamline's files, in place of `streamline\` beside `tempo.exe` (`tempo_core::vendor`). |
| `TEMPO_DLSS_PATH` | The DLSS model's folder, in place of `dlss\` beside `tempo.exe`. |
| `TEMPO_FSR_PATH` | AMD FidelityFX's folder, in place of `fsr\` beside `tempo.exe`. |
| `TEMPO_XESS_PATH` | Intel XeSS's folder (`libxess.dll`; for its frame generation `libxess_fg.dll` and `libxell.dll`), in place of `xess\` beside `tempo.exe`. |
| `TEMPO_SDL_PATH` | The folder of `SDL3.dll` for host pads, in place of the executable's. |
| `TEMPO_SHADER_REPLACE` | Our compiled replacement shaders, in place of `shader-replace` beside the executable or in the build tree (`shaders/replace/README.md`). |
| `TEMPO_SHADERS_DIR` | At build time: the local folder holding `replace\` (replacement shader sources, kept out of the repository), compiled into `target\shader-replace`. |
| `TEMPO_AFTERMATH_PATH` | NVIDIA Aftermath's library, in place of the executable's folder (builds with the `aftermath` feature). |
| `TEMPO_DXIL` | The `dxil.dll` that validates emitted shaders, in place of the newest Windows SDK's. |

## Settings

Each is also an option of the title's settings file and the layer's menu (`tempo_game::settings`);
the variable, when set, wins over both. The launcher passes the ones the title takes only at its
start.

| Switch | Setting |
|---|---|
| `TEMPO_RESOLUTION` | Output size, at the title's start (`2560x1440`, `1920x1080`, ...). |
| `TEMPO_FRAME_RATE` | Frame-rate cap: 30, 40 or 60. |
| `TEMPO_UPSCALER` | `dlss`, `fsr`, or `off` (the title's own upscaler, its imports left unhooked). |
| `TEMPO_UPSCALER_SCALE` | Render size while DLSS or FSR upscales, a part of each side of the output. |
| `TEMPO_SHARPENING` | Sharpening of the upscaled picture, 0 to 1. |
| `TEMPO_FRAME_GENERATION` | Pictures generated to each of the title's frames: 0 to 3. |
| `TEMPO_FRAME_GENERATOR` | `dlss` (through Streamline) or `fsr`. |
| `TEMPO_REFLEX` | NVIDIA Reflex: `off`, `on` or `boost`. |
| `TEMPO_TEXTURE_DETAIL` | Streamed textures 0, 1 or 2 levels coarser. |
| `TEMPO_ULTIMATE` | `1`: the player owns the Ultimate Edition, whose add-on's licence the store then finds valid (`tempo_hle` `xstore`). |

## What the layer does

| Switch | What it changes |
|---|---|
| `TEMPO_RESIDENCY_PRIORITY=0` | No WDDM residency priorities: every heap and committed resource stays at the default, for an A/B against the tiers (`crate::residency`, on by default). |
| `TEMPO_RESIDENCY_ALIAS_POOL=0` | The shared alias pool's heaps stay at the default residency priority instead of the render targets' (`crate::residency::alias_pool`, on by default; needs the tiers on). |
| `TEMPO_ALIAS_OVERLAP_LIMIT=0` | Two members of the alias pool that share a console page may overlap on the host by any amount, as before, instead of by their common console bytes (`crate::poolheap`, on by default). |
| `TEMPO_TURN_LIMIT=1` | The title's limit on the camera's turn between two frames stays in place (`tempo_game::hooks::Hooks::turn_limit`); without it the limit is taken out, so the motion vectors of a fast turn are whole. For an A/B. |
| `TEMPO_XESS_JITTER=negate` | XeSS is given the title's jitter with its sign turned, to look for a sign slip (`crate::xess`). |
| `TEMPO_PERF_OVERLAY=1` | The performance panel shows from the start (F9 toggles it). |
| `TEMPO_CORES` | Thread placement: `fast` (default; the title's threads on the host's better cores), `title` (the title's masks passed on), `free` (nothing bound). |
| `TEMPO_SUBRENDER_WORKERS` | Recording threads, 6 to 8 (5 leaves the title's count). |
| `TEMPO_ALIAS_SHARE=1` or `0` | The title's alias pool shares host memory between its resources, or not, whatever the card's budget. |
| `TEMPO_RT_POSITIONS_MB` | The ray-tracing positions pool, in MiB (1 to 4095). |
| `TEMPO_RT_WHOLE` | Ray-tracing buffers made whole, not reserved, for a frame capture to replay. |
| `TEMPO_MESH_EDGE_FLAGS=1` | A mesh primitive's corner index is read as 9 bits with an edge flag above, not as 10 bits. |
| `TEMPO_SKIP_PIPELINES` | Pipelines with a shader of these hashes (16 hex digits, comma-separated) are not made; their draws are skipped. |
| `TEMPO_DLSS_PRESET` | The DLSS preset: a letter or its number (default M, K for DLAA). The Upscaling page's "DLSS model" row sets it. |
| `TEMPO_DLSS_JITTER=negate` | DLSS is given the title's jitter with its sign turned. |
| `TEMPO_DSTORAGE_CACHE_GB` | The most decoded DirectStorage data kept across runs (default 256). |
| `TEMPO_STALL_S` | Seconds without a frame before a stall is reported (default 20; 0: never). |
| `TEMPO_ONE_QUEUE=1` | The title's compute submissions run on the graphics queue, in order, to tell whether a fault needs two queues. |
| `TEMPO_MNK_BINDINGS` | A `bindings.ini` that maps mouse and keyboard to the pad. |
| `TEMPO_INPUT_SCRIPT` | A script of timed pad input played on slot 0, for runs nobody plays. |

## Diagnostics

| Switch | What it adds |
|---|---|
| `TEMPO_LOG` | The log filter (falls back to `RUST_LOG`), e.g. `tempo_loader=trace,info`. |
| `TEMPO_D3D12_DEBUG` | D3D12's debug layer; its messages go to the log and into a refused pipeline's error. |
| `TEMPO_D3D12_GBV` | GPU-based validation, with the debug layer. |
| `TEMPO_D3D12_DRED` | Device-removed data: the faulting address and the command each list stopped at. |
| `TEMPO_NAME_OBJECTS` | Host objects named, for a fault report taken outside the program. |
| `TEMPO_AFTERMATH=<folder>` | NVIDIA Aftermath crash dumps into the folder (builds with the `aftermath` feature). |
| `TEMPO_DLSS_LOG=1` | NGX's own log lines. |
| `TEMPO_PIX=1` | PIX's capture libraries loaded before the device is made. |
| `TEMPO_GPU_TIMING` | Each list timed on its own, slow ones logged with their commands (diagnostics). |
| `TEMPO_CARD_TIMES` | The card's time summed by what ran, printed with the frame line. |
| `TEMPO_CARD_FIND` | With `TEMPO_CARD_TIMES`: parts of names (a program's hash), by commas, whose kinds are printed whatever their rank. A program's own time needs a mark at each dispatch or draw: `TEMPO_CARD_MARKS=off` (on by default, `lists`, takes the lists' own stamps alone). |
| `TEMPO_SHADER_NAMES` | A file of `hash<TAB>name` lines naming programs in those sums and in the profiler. |
| `TEMPO_TRACY_WAIT=<seconds>` | Waits that long for the Tracy profiler to connect. |
| `TEMPO_TRACY_FINE=1` | Tracy zones in the hottest paths too. |
| `TEMPO_NOTE_BUFFERS=1` | A log line for each host object of 1 MiB or more as it is made and destroyed. |
| `TEMPO_STACKS=<seconds>,...` | Every thread's stack at those times (diagnostics). |
| `TEMPO_CAPTURE=<folder>` | Presented frames as PNG (each power of two, and on demand with F7). |
| `TEMPO_CAPTURE_FRAMES` | Frames to capture too (a list), or the run of frames after an on-demand one (a count). |
| `TEMPO_CAPTURE_WORLD` | Captures at set frames after the first 3D frame, and every 16th before it. |
| `TEMPO_CAPTURE_WORLD_EVERY` | In the world, every nth frame (default 8). |
| `TEMPO_DUMP_TARGETS` | The render targets, changed cells and bytes of every captured frame (diagnostics). |
| `TEMPO_DUMP_DRAW_BYTES` | What a program's view-heap slots read, `<hash>[:<follow>...][,...]` (diagnostics). |
| `TEMPO_WATCH_PICKS` | The slots a program picks by index, as they change (diagnostics). |
| `TEMPO_RECORD` | The pass recorder: programs by hash (`<hash>[:c]`, comma-separated) whose executions' inputs and outputs are copied. |
| `TEMPO_RECORD_FLASH=1` | The recorder's ring is saved when a flash shows in the presented picture. |
| `TEMPO_RECORD_CROP` | `x,y,w,h` (fractions) of each texture copied, not all of it. |
| `TEMPO_RECORD_DEPTH=0` | Depth textures left out of the copies. |
| `TEMPO_RECORD_FIRST`, `_COPIES`, `_CONSTANTS` | Executions recorded in full a frame (4), texture copies (64) and constant ranges (512) a frame. |
| `TEMPO_RECORD_RING_MB`, `_POOL_MB`, `_CHUNK_MB`, `_BACKLOG_MB`, `_TOGGLE_GB` | The recorder's ring (2048), the F8 toggle's read-back pool (1024), chunk (128) and unsaved backlog (1536), and the most a toggle session saves (40 GB). |
| `TEMPO_SHADER_SAVE=<folder>` | Each shader as the title gave it and as translated, by hash. |
| `TEMPO_SHADER_OPT` | Which clean-up passes run on a translation (unset: all; `0`: none; a bit set). |
| `TEMPO_SHADER_LOOP_LIMIT` | Iterations after which a translated loop is left (diagnostics). |
| `TEMPO_LOOP_REPORT=1` | Which translated loops end at that limit (diagnostics). |
| `TEMPO_ASK_WHY=1` | Why refreshes of host copies ask what was written (diagnostics). |
| `TEMPO_WRITERS=1` | The writers of write-watched title memory and the binders of root views, named. |
| `TEMPO_HEAP_CHECK=1` | The fed graphics heap checked against title memory at each flip (diagnostics). |
| `TEMPO_KEPT_CHECK=1` | Textures answered from the store are still detiled and compared (diagnostics). |
| `TEMPO_STREAMED_FINAL_CHECK=1`, `TEMPO_WCHEAP_FINAL_CHECK=1` | Whether ranges the title calls final keep their bytes. |
| `TEMPO_DSTORAGE_CACHE_CHECK=1` | A cached DirectStorage result is decoded again and compared (diagnostics). |
| `TEMPO_ALIAS_POOL_DUMP=1` | The alias pool's resources and the pages under each, for offline study. |

## The offline translator (`tempo translate`)

Its flags `--record <file>` and `--against <file>` write each program's outcome (the hash of its
DXIL, or why it was not emitted) and compare a run with an earlier record: a change that should
not change the translation, run over a census, lists no program.

| Switch | What it changes |
|---|---|
| `TEMPO_EMIT_DUMP=<folder>` | With `--list`: every emitted shader as a file. |
| `TEMPO_HOST_MAX_WAVE=32` | Translates as for a host whose waves have at most 32 lanes. |
| `TEMPO_VIEW_LIMIT` | Translates as on a host whose view heap is capped at that null slot. |
| `TEMPO_WARP=1` | The check that emitted shaders make pipelines runs on WARP, not the default adapter. |

## Set by the layer itself

| Switch | What it is |
|---|---|
| `TEMPO_RELAUNCHED_FROM` | In a relaunched `tempo`: an inherited handle of the process it replaces. |
| `TEMPO_DEFAULTS_OFF` | The default switches turned off at the start (set empty or `off`), by name: a `tempo` the title relaunches leaves them off too. |
| `TEMPO_EASTER_EGG=1` | Set by the launcher when its Easter egg toggle is on: a short loop beside the pipelines' progress over the game (`tempo_theme::easter_egg`). |
