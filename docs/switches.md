# Switches

Every `TEMPO_*` environment variable the tree reads, by what it is for. They came with CNF's larp
(as `LARP_*`, see CLAUDE.md, Code base); the refactor folds each into a default or a setting, or
deletes it, along with its row here. A new switch exists only for an experiment (CLAUDE.md, Rules
of the code) and gets a row when it is added.

"Diagnostics" marks a switch read only by a build with the `diagnostics` feature.

This document and [bandaid.md](bandaid.md) are the list of the switches: `tempo` warns at its start
of a `TEMPO_*` variable set in the environment that neither lists, with the nearest name where it
looks like a slip, and with what became of it where it was a switch once (`tempo_switch::strangers`).

## Where things are

| Switch | What it is |
|---|---|
| `TEMPO_DATA_DIR` | What the title writes and keeps: saves, settings, profiles, the launcher's choices and logs. Default: the folder chosen in the launcher (*System > Folders*, kept in `%LOCALAPPDATA%\tempo\folders.ini`), else `%LOCALAPPDATA%\tempo\data`. |
| `TEMPO_CACHE_DIR` | What the layer derives and can make again: shader translations, pipelines, prepared programs, decoded DirectStorage data. Default: as above, else `%LOCALAPPDATA%\tempo\cache`. |
| `TEMPO_GAME_DIR` | The title's folder, for the commands that take none on the command line. |
| `TEMPO_STREAMLINE_DIR` | NVIDIA Streamline's files, with the DLSS models, in place of `streamline\` beside `tempo.exe` (`tempo_core::vendor`). |
| `TEMPO_FSR_PATH` | AMD FidelityFX's folder, in place of `fsr\` beside `tempo.exe`. |
| `TEMPO_XESS_PATH` | Intel XeSS's folder (`libxess.dll`; for its frame generation `libxess_fg.dll` and `libxell.dll`), in place of `xess\` beside `tempo.exe`. |
| `TEMPO_SDL_PATH` | The folder of `SDL3.dll` for host pads, in place of `sdl\` beside `tempo.exe`. |
| `TEMPO_DIRECTSTORAGE_DIR` | Microsoft DirectStorage's folder (`dstorage.dll`, `dstoragecore.dll`), in place of `directstorage\` beside `tempo.exe`. |
| `TEMPO_SHADER_REPLACE` | Our compiled replacement shaders, in place of `shader-replace` beside the executable or in the build tree (`shaders/replace/README.md`). Off unless the folder holds an `.enable` file (the launcher's System page writes and removes it, under Developer). |
| `TEMPO_SHADERS_DIR` | At build time: the local folder holding `replace\` (replacement shader sources, kept out of the repository), compiled into `target\shader-replace`. |
| `TEMPO_AFTERMATH_PATH` | NVIDIA Aftermath's library, in place of the executable's folder (builds with the `aftermath` feature). |
| `TEMPO_DXIL` | The `dxil.dll` that validates emitted shaders, in place of the newest Windows SDK's. |
| `TEMPO_MFG_UNLOCKER_DLL` | The frame generation unlocker `TEMPO_MFG_UNLOCKER=1` loads, in place of the folders it looks in (`apps/tempo/src/mfg.rs`). |
| `TEMPO_PANEL_SHADER_NAMES` | The file of program names the panels show (default `shader-names.tsv` beside the executable). |
| `TEMPO_PANEL_SHADER_SOURCES` | The folder of `.hlsl` files whose names the panels show for programs (default `shaders\replace` of the build tree). |
| `TEMPO_DEFLATE_SRC` | At build time: libdeflate's sources, in place of `third-party/libdeflate-1.27`. |
| `TEMPO_DEFLATE_CC` | At build time: the C compiler libdeflate is built with. Unset, a `clang-cl` in the path, else the build's own. |
| `TEMPO_OPUS_SRC` | At build time: Opus's sources, in place of `third-party/opus-1.5.2`. |
| `TEMPO_XMA_STREAMS`, `TEMPO_XMA_REFERENCE` | For `tempo-formats`' XMA tests: saved input buffers with their context words, and reference decodes, made outside the repository. |

## Settings

Each is also an option of the title's settings file and the layer's menu (`tempo_game::settings`);
the variable, when set, wins over both. The launcher passes the ones the title takes only at its
start.

| Switch | Setting |
|---|---|
| `TEMPO_RESOLUTION` | Output size, at the title's start (`2560x1440`, `1920x1080`, ...). |
| `TEMPO_FRAME_RATE` | Frame-rate cap: 30, 40 or 60. Another number is written to the title as it is: 240 lifts the cap for a measurement ([notes/paired-measurement.md](notes/paired-measurement.md)); not tried for play. |
| `TEMPO_UPSCALER` | `dlss`, `fsr`, or `off` (the title's own upscaler, its imports left unhooked). |
| `TEMPO_UPSCALER_SCALE` | Render size while DLSS or FSR upscales, a part of each side of the output. |
| `TEMPO_FRAME_GENERATION` | Pictures generated to each of the title's frames: 0 to 3. |
| `TEMPO_FRAME_GENERATOR` | `dlss` (through Streamline) or `fsr`. |
| `TEMPO_REFLEX` | NVIDIA Reflex: `off`, `on` or `boost`. |
| `TEMPO_TEXTURE_DETAIL` | Streamed textures 0, 1 or 2 levels coarser. |
| `TEMPO_TEXTURE_PACKS` | `1`: the card reads and unpacks streamed textures itself, from the packs `tempo textures` made ([notes/texture-packs.md](notes/texture-packs.md)); off by default. `check`: the title's way, each read compared with what its pack has. |
| `TEMPO_ANISOTROPY` | The least anisotropy of the samplers the title filters anisotropically, 2 to 16 (the `anisotropy` option's 16x); unset, the title's own. |
| `TEMPO_LANGUAGE` | The language of tempo's own texts (`tempo_theme::text`): `auto` (the language Windows is shown in), `en`, `pt-br`, `es`, `fr`, `de`, `it`, `ru`, `zh-cn` or `ja`. Set for the launcher, it wins over the settings file there too. |
| `TEMPO_CONSOLE` | The console the title sees where `tempo run --console` does not say: `series-x`, `series-s`, `pc` or `devkit`. |
| `TEMPO_SAFE_MODE` | `1`: the upscaler, frame generation and Reflex off for the run, and no mod loaded (`TEMPO_UPSCALER=off`, `TEMPO_FRAME_GENERATION=0`, `TEMPO_REFLEX=off`, `TEMPO_MODS=0` are set over what they held). |
| `TEMPO_MODS=1` | The mods that are on are loaded: the `.dll` and `.asi` files of the mods folder (`mods` in the data directory), which stay out of the run by default (the settings' `mods` row; `apps/tempo/src/mods.rs`). |
| `TEMPO_STREAM_BUDGET`, `TEMPO_CARD_BUDGET` | The title's budget for streamed memory and the budget of the card's memory the layer goes by, in MB, where `tempo run --stream-budget` and `--card-budget` do not say. |
| `TEMPO_ULTIMATE` | On by default: the player owns the Ultimate Edition, whose add-on's licence the store then finds valid (`tempo_hle` `xstore`). `0`: the base game. |
| `TEMPO_NATIVE_OUTPUT`, `TEMPO_NATIVE_SIZE` | Older names of `TEMPO_RESOLUTION`, read where it is unset. |
| `TEMPO_DISPLAY_MODE` | `borderless`: the window starts borderless over its monitor; else a window with a frame (Alt+Enter switches). |
| `TEMPO_MONITOR` | The display the window opens on, by its Windows number (`main`, `2`, `3`, `4`). |
| `TEMPO_HDR=1` | HDR10 output where Windows has the display in HDR, at the title's start: the title asks about the display once, as it starts (`docs/notes/hdr.md`). |
| `TEMPO_HDR_PAPER_WHITE` | On an HDR10 output, the brightness in nits of white in the layer's panels and in the interface where the title hands it over as a plane of its own: 80 to 500 (203 by default). The scene's brightness, peak and black level are the title's own settings (the `hdr_brightness`, `hdr_peak` and `hdr_black_level` rows; `docs/notes/hdr.md`). |
| `TEMPO_DLSS_RR_PRESET` | Ray Reconstruction's model: `d`, `e` or `f` (the driver's by default). |
| `TEMPO_RT_REFLECTION_RAYS` | The rate of the ray-traced reflections. `quarter`, the default, traces one ray to four pixels of the render size everywhere below the ultra tier; `title` is the title's own, at most that and one to sixteen on glass; `full` one a pixel at every tier of global illumination (as `quarter` past 5.6 million pixels, which the title's programs cannot count). The `rt_reflection_rays` row (`docs/notes/rt-quality-tiers.md`). |
| `TEMPO_RT_LIGHT_HISTORY` | How long the screen probes of the title's global illumination average their light. By default, 16 frames as the title has it, and in corners too, where the title cuts the history to a few frames by a measure that is noise there (balconies far away then flicker); and the probes take their places in the order of an even sequence, not by chance, which halves the wave their noise makes in the light. `long`: 32 frames, what their noise takes to repeat, which DLSS and DLAA show as walls that pulse; a light turned on or off takes twice the frames to settle. `title`: the title's own. The `rt_light_history` row (`docs/notes/screen-probe-history.md`). |
| `TEMPO_RT_HIT_LIGHT` | The indirect light of what the title's rays hit. By default (`exact`) it is the mean of the eight irradiance cache cells round the hit, and what a glass reflects is always lit. `title`: the title's own, one cell drawn among them (which a still view draws again and shows as grain) and a glass's hits copied from the screen where they are on it (which leaves a white shape beside a character before a metal wall). The `rt_hit_light` row (`docs/notes/glass-reflections.md`). |
| `TEMPO_PICTURE_FIXES` | `title`: the four corrections below that have no row of their own (`TEMPO_RT_REFLECTION_HISTORY`, `TEMPO_RT_REFLECTION_LEAVES`, `TEMPO_RT_YOUNG_LIGHT`, `TEMPO_CONTACT_SHADOWS`) are all at the title's own. The `clean_reflections` row, which the consoles' presets take (`docs/notes/presets.md`). |
| `TEMPO_RT_REFLECTION_HISTORY` | How the opaque reflections' denoiser takes its history where few of the frame's rays are around a pixel. By default the spread it holds the history to is wider the fewer they are. `title`: the title's own, which takes a lone ray for certain and shows it as a dark stain that comes in one frame and fades in a dozen (`docs/notes/rt-reflection-denoiser.md`). |
| `TEMPO_RT_REFLECTION_LEAVES` | Which leaves the ray-traced reflections cut out by their texture. By default all of them. `title`: the title's own, only near instances and only the first few on a ray's way; past either the whole triangle counts, and trees stand in water as solid cards (`docs/notes/reflected-leaves.md`). |
| `TEMPO_RT_YOUNG_LIGHT` | What the title's denoisers of its global illumination and of its opaque reflections take for a pixel that came into view a few frames ago. By default the mean of 16 more pixels or rays around it on the same plane, until its history is full (for its first 3 frames where the reflections have a ray a pixel). `title`: the title's own, which shows the few rays it has as grain after a cut and as smoke on a polished floor behind someone who walks (`docs/notes/rt-reflection-denoiser.md`, `docs/notes/screen-probe-history.md`). |
| `TEMPO_CONTACT_SHADOWS` | Where the march of the lamps' contact shadows starts. By default two pixels off the surface where that is more than the title's distance. `title`: the title's own, 2 to 4 mm, which is less than a pixel on far walls and at low render resolutions: the wall shadows itself in dark dashes that jump every frame (`docs/notes/contact-shadow-start.md`). |
| `TEMPO_RT_CACHE_CELLS` | The life of the cells of the title's irradiance cache that only the cache's own rays mark: by default 255 frames, so what a reflection shows far away keeps its sun where the view is wide. `title`: the title's own 64. The `rt_cache_cells` row (`docs/notes/irradiance-cache-cells.md`). |
| `TEMPO_NO_VIGNETTE=1` | The title's darkening toward the corners left out. |
| `TEMPO_NO_SCREEN_GRADIENT=1` | The title's dark top and bottom edges left out. |
| `TEMPO_NO_SCREEN_OVERLAY=1` | The title's whole-screen overlay left out. |
| `TEMPO_NO_LENS_FLARE=1` | The title's lens flares (ghosts, halos, star streaks) left out. |
| `TEMPO_NO_DOF=1` | Depth of field left out: the circle of confusion each depth of field program works out is made 0. |
| `TEMPO_NO_HEAT_HAZE=1` | The air that shimmers over hot ground left out: the programs that move the picture by it take their own way for no haze. |
| `TEMPO_NO_AIM_VIGNETTE=1` | The darker corners while aiming or moving fast left out, and with them the spot the exposure is then metered on (1.0.2.1; `tempo_game::hooks::AimVignette`). |
| `TEMPO_GAME_LANGUAGE` | The language of the title's texts, as a locale's name (`pt-BR`, `fr-FR`); Windows' own by default. The `game_language` row. |
| `TEMPO_MOUSE_MODE` | Mouse look: `direct` (the default: the camera turns one to one) or `stick` (as the right stick). `controls.ini` wins. |
| `TEMPO_MOUSE_SENS` | Look sensitivity, 1.0 the layer's own. `controls.ini` wins. |
| `TEMPO_MOUSE_INVERT_Y=1` | Moving the mouse up looks down. `controls.ini` wins. |
| `TEMPO_DS_LIGHTBAR` | A DualSense or DualShock 4 light bar: `dynamic` (the title's effects, the default), a colour, or `off`. |

## What the layer does

| Switch | What it changes |
|---|---|
| `TEMPO_RESIDENCY_PRIORITY=0` | No WDDM residency priorities: every heap and committed resource stays at the default, for an A/B against the tiers (`crate::residency`, on by default). |
| `TEMPO_RESIDENCY_ALIAS_POOL=0` | The shared alias pool's heaps stay at the default residency priority instead of the render targets' (`crate::residency::alias_pool`, on by default; needs the tiers on). |
| `TEMPO_ALIAS_OVERLAP_LIMIT=0` | Two members of the alias pool that share a console page may overlap on the host by any amount, as before, instead of by their common console bytes (`crate::poolheap`, on by default). |
| `TEMPO_TURN_LIMIT=1` | The title's limit on the camera's turn between two frames stays in place (`tempo_game::hooks::Hooks::turn_limit`); without it the limit is taken out, so the motion vectors of a fast turn are whole. For an A/B. |
| `TEMPO_XESS_JITTER=negate` | XeSS is given the title's jitter with its sign turned, to look for a sign slip (`crate::xess`). |
| `TEMPO_PERF_OVERLAY` | The performance overlay's level at the start, over the settings' row: `off`, `compact`, `standard` or `detailed` (`0` and `1`, the earlier values, are off and standard). `off` keeps the benchmark's own figures off its picture too. F9 goes through the levels. |
| `TEMPO_D3D12_ADAPTER` | The host card: its index, or a part of its name in any case, in place of the default adapter. |
| `TEMPO_CORES` | Thread placement: `smt` (the default: `fast`, with the frame-critical threads on the first hardware thread of the fast cores and the threads the title runs low free of the binding, `docs/bandaid.md`; the same as `fast` where the cores are all alike, `docs/notes/thread-placement.md`), `fast` (the title's threads on the host's better cores), `title` (the title's masks passed on), `free` (nothing bound). |
| `TEMPO_SUBRENDER_WORKERS` | Recording threads, 6 to 8 (5 leaves the title's count). |
| `TEMPO_ALIAS_SHARE=1` or `0` | The title's alias pool shares host memory between its resources, or not, whatever the card's budget. |
| `TEMPO_RT_POSITIONS_MB` | The ray-tracing positions pool, in MiB (1 to 4095). |
| `TEMPO_RT_WHOLE` | Ray-tracing buffers made whole, not reserved, for a frame capture to replay. |
| `TEMPO_RT_OWN_COMPACTION=0` or `1` | The layer's compaction of prebuilt ray-tracing structures off, or on (on by default but on AMD's cards): 91 MB less on the card at the balcony view, the same speed ([note](notes/host-prebuilt-compaction.md)). |
| `TEMPO_RT_STRUCTURE_POSITIONS=0` | On NVIDIA's cards, keeps the pool's copy of each bottom level's positions for the programs that read a hit triangle. By default they read them from the ray-tracing structure itself (the driver's shader extension), where a check at start finds that it gives a known triangle: 145 MB less on the card at the balcony view, the same speed ([note](notes/host-structure-positions.md)). |
| `TEMPO_OWN_SHADERS=0` | The title's own programs run where the layer has one of ours that does the same faster (`crate::own_shaders`, on by default on every card; [note](notes/own-shaders.md)). For an A/B. |
| `TEMPO_PACK_HALVES=0` or `1` | The 16-bit values a mesh program hands to a pixel program that reads many go two to a component, as on the console, or each in a component of its own. By default they go so on NVIDIA's cards, where the draws were measured to cost less, and do not on the others': `1` asks for it there ([note](notes/mesh-output-halves.md)). For an A/B. |
| `TEMPO_JOIN_GROUPS=0` or `1` | Five light programs that the title runs as many small thread groups run with four of the groups in one, or not. By default they do on NVIDIA's cards, where the launch of the groups was measured to be most of their cost, and do not on the others', where it was not: `1` asks for it there, on a card with waves of 32 (one of the five takes any) ([note](notes/thread-group-launch.md)). For an A/B. |
| `TEMPO_MESH_EDGE_FLAGS=1` | A mesh primitive's corner index is read as 9 bits with an edge flag above, not as 10 bits. |
| `TEMPO_SKIP_PIPELINES` | Pipelines with a shader of these hashes (16 hex digits, comma-separated) are not made; their draws are skipped. |
| `TEMPO_DLSS_PRESET` | The DLSS model, by its preset: a letter from `j` to `o` or its number (by default NVIDIA's choice for each mode). The Display page's "DLSS model" row sets it. |
| `TEMPO_DLSS_JITTER=negate` | DLSS is given the title's jitter with its sign turned. |
| `TEMPO_DLSS_REACTIVE_MASK=0` | DLSS is not given the title's reactive mask (the mask FSR is given: where the picture follows the current frame). |
| `TEMPO_DSTORAGE_CACHE_GB` | The most decoded DirectStorage data kept across runs (default 256). |
| `TEMPO_STALL_S` | Seconds without a frame before a stall is reported (default 20; 0: never). |
| `TEMPO_COMPUTE_QUEUE=1` | The title's compute submissions run on a compute queue of the host's, beside the graphics queue, instead of on a second graphics queue. The title sends any only with its own five recording threads (`TEMPO_SUBRENDER_WORKERS=5`). Slower here than without it, with five threads as with eight, whatever kinds of work go there ([docs/notes/d3d12-queues.md](notes/d3d12-queues.md)). |
| `TEMPO_QUEUE_ORDER=title` | A texture both of the title's queues use, one of them writing it, puts no wait of the layer's between them: the title's fences order those, as on the console. |
| `TEMPO_RT_QUEUE` | `1`: the ray-tracing structures the title builds on its graphics queue are built on a compute queue of the host's, beside the graphics work that follows them, up to the first list that reads one ([docs/notes/rt-structures-queue.md](notes/rt-structures-queue.md)). `0`: with the rest of the list they are in. Without it, on on NVIDIA cards (the only ones it was run on), off on others. With it the title's compute submissions, if it makes any, go to that queue too (`TEMPO_COMPUTE_QUEUE`). |
| `TEMPO_ONE_QUEUE=1` | The title's compute submissions run on the graphics queue, in order, to tell whether a fault needs two queues. |
| `TEMPO_MNK_BINDINGS` | A `bindings.ini` that maps mouse and keyboard to the pad. |
| `TEMPO_INPUT_SCRIPT` | A script of timed pad input played on slot 0, for runs nobody plays. |
| `TEMPO_REFLEX_CPU_SLEEP` | Reflex while the processor limits the frame rate. `auto` (the default): the game tick goes without the driver's sleep and the driver's low latency mode is paused while the card is idle part of each frame by the driver's own reports (`crate::reflex::cpu_bound`), and both are back at the frame that finds the card busy, a wait for it, a blocked present or the frame cap; frame generation, asked for or running, keeps the sleep. `always`: the sleep before every tick, as before. `never`: no sleep, and the mode paused from the first tick. With Streamline the sleep is called every frame all the same, as NVIDIA asks, and does not wait while the mode is paused. |

## Diagnostics

| Switch | What it adds |
|---|---|
| `TEMPO_LOG` | The log filter (falls back to `RUST_LOG`), e.g. `tempo_loader=trace,info`. |
| `TEMPO_D3D12_DEBUG` | D3D12's debug layer; its messages go to the log and into a refused pipeline's error. |
| `TEMPO_D3D12_GBV` | GPU-based validation, with the debug layer. |
| `TEMPO_D3D12_DRED` | Device-removed data: the faulting address and the command each list stopped at. |
| `TEMPO_NAME_OBJECTS` | Host objects named, for a fault report taken outside the program. |
| `TEMPO_AFTERMATH=<folder>` | NVIDIA Aftermath crash dumps into the folder (builds with the `aftermath` feature). |
| `TEMPO_PIX=1` | PIX's capture libraries loaded before the device is made. With `TEMPO_CAPTURE=<folder>` too, a file named `pix` put in the folder has the frame after the next present written whole to `frame-<n>.wpix` there, for PIX or `pixtool` to replay ([note](notes/frame-replay.md)). Ray-tracing buffers are then whole and every ray-tracing structure has a buffer of its own. |
| `TEMPO_LAYER_FXC=1` | Experiment: the layer's own passes (`tempo-gpu/src/hlsl/`) are compiled in the game by the older compiler (`D3DCompile`, DXBC), as they were, in place of the DXIL the build made of the same text with `dxc`. For telling a difference of the two compilers from one of the layer. |
| `TEMPO_GPU_TIMING` | Each list timed on its own, slow ones logged with their commands (diagnostics). |
| `TEMPO_CARD_TIMES` | The card's time summed by what ran, printed with the frame line; a card frame (present's copy to present's copy) of 65 ms or more has a line with its heaviest kinds. |
| `TEMPO_CARD_FIND` | With `TEMPO_CARD_TIMES`: parts of names (a program's hash), by commas, whose kinds are printed whatever their rank. A program's own time needs a mark at each dispatch or draw: `TEMPO_CARD_MARKS=off` (on by default, `lists`, takes the lists' own stamps alone). |
| `TEMPO_SHADER_NAMES` | A file of `hash<TAB>name` lines naming programs in those sums and in the profiler. |
| `TEMPO_TRACY_WAIT=<seconds>` | Waits that long for the Tracy profiler to connect. |
| `TEMPO_TRACY_FINE=1` | Tracy zones in the hottest paths too. |
| `TEMPO_AB=<switch>[:seconds[:settle]]` | A paired measurement inside one run (`tempo_gpu::paired`, [notes/paired-measurement.md](notes/paired-measurement.md)): the named on/off switch is held off and on by turns, window by window (5 seconds unless said; off, on, on, off, then on, off, off, on), from the first frame, and each window ends with a line of what its frames cost after its first second, or `settle` seconds (time between presents, processor time, draws). `tempo paired <log>` says the effect and the interval the run gives it. Only a switch read at each use follows (the line counts its reads), and only one whose two paths may change places while the layer runs should be named; a name no switch has makes a control run. |
| `TEMPO_NOTE_BUFFERS=1` | A log line for each host object of 1 MiB or more as it is made and destroyed. |
| `TEMPO_STACKS=<seconds>,...` | Every thread's stack at those times (diagnostics). |
| `TEMPO_CAPTURE=<folder>` | Presented frames as PNG (each power of two, and on demand with F5 in a build with diagnostics). |
| `TEMPO_CAPTURE_FRAMES` | Frames to capture too (a list), or the run of frames after an on-demand one (a count). |
| `TEMPO_CAPTURE_FULL=1` | The pictures are saved whole, not at half size (every other pixel): for a pattern a pixel wide. |
| `TEMPO_KEYS_POSTED=1` | Keys posted to the game's window count while another window has the focus (a test script's presses). |
| `TEMPO_CAPTURE_WORLD` | Captures at set frames after the first 3D frame, and every 16th before it. |
| `TEMPO_CAPTURE_WORLD_EVERY` | In the world, every nth frame (default 8). |
| `TEMPO_DUMP_TARGETS` | The render targets, changed cells and bytes of every captured frame (diagnostics). |
| `TEMPO_DUMP_DRAW_BYTES` | What a program's view-heap slots read, `<hash>[:<follow>...][,...]` (diagnostics). |
| `TEMPO_WATCH_PICKS` | The slots a program picks by index, as they change (diagnostics). |
| `TEMPO_RECORD` | The pass recorder: programs by hash (`<hash>[:c]`, comma-separated) whose executions' inputs and outputs are copied. |
| `TEMPO_RECORD_FLASH=1` | The recorder's ring is saved when a flash shows in the presented picture. |
| `TEMPO_RECORD_CROP` | `x,y,w,h` (fractions) of each texture copied, not all of it. |
| `TEMPO_RECORD_DEPTH=0` | Depth textures left out of the copies. |
| `TEMPO_RECORD_FIRST`, `TEMPO_RECORD_COPIES`, `TEMPO_RECORD_CONSTANTS` | Executions recorded in full a frame (4), texture copies (64) and constant ranges (512) a frame. |
| `TEMPO_RECORD_RING_MB`, `TEMPO_RECORD_POOL_MB`, `TEMPO_RECORD_CHUNK_MB`, `TEMPO_RECORD_BACKLOG_MB`, `TEMPO_RECORD_TOGGLE_GB` | The recorder's ring (2048), the F8 toggle's read-back pool (1024), chunk (128) and unsaved backlog (1536), and the most a toggle session saves (40 GB). |
| `TEMPO_SHADER_SAVE=<folder>` | Each shader as the title gave it and as translated, by hash. |
| `TEMPO_SHADER_OPT` | Which clean-up passes run on a translation (unset: all, and on an AMD host all but the plain legacy product and fast float math, which are not exact; `0`: none; a bit set). The settings' *Shader arithmetic* row gives it: `4194303` without the fast float math, `2097151` without the plain product too. |
| `TEMPO_SHADER_PROFILES` | Clean-up profiles by program, over the table's (`by_hash/profiles.rs`): `hash=profile` entries split by commas, semicolons or lines, `*=profile` for every program, `@path` to read them from a file (`auto`, `standard`, `balanced`, `aggressive`, `wideloads`, `nohoist`, `nofixed`, ...; `OptProfile::parse`). For measuring a profile on a program. |
| `TEMPO_SHADER_LOOP_LIMIT` | Iterations after which a translated loop is left (diagnostics). |
| `TEMPO_LOOP_REPORT=1` | Which translated loops end at that limit (diagnostics). |
| `TEMPO_ASK_WHY=1` | Why refreshes of host copies ask what was written (diagnostics). |
| `TEMPO_WRITERS=1` | The writers of write-watched title memory and the binders of root views, named. |
| `TEMPO_HEAP_CHECK=1` | The fed graphics heap checked against title memory at each flip (diagnostics). |
| `TEMPO_KEPT_CHECK=1` | Textures answered from the store are still detiled and compared (diagnostics). |
| `TEMPO_STREAMED_FINAL_CHECK=1`, `TEMPO_WCHEAP_FINAL_CHECK=1` | Whether ranges the title calls final keep their bytes. |
| `TEMPO_DSTORAGE_CACHE_CHECK=1` | A cached DirectStorage result is decoded again and compared (diagnostics). |
| `TEMPO_ALIAS_POOL_DUMP=1` | The alias pool's resources and the pages under each, for offline study. |

## Carried from the forks: experiments and tuning

Switches that came with bandaid and the forks it carries (`docs/bandaid.md`) and that no row above
lists. Most are off by default and are there for an A/B or a measurement; the comment where each is
read says more. A value in a row is the one that changes something; a number in parentheses is the
default.

### Translation

Every one of these is part of the shader cache's key.

| Switch | What it changes |
|---|---|
| `TEMPO_MINMAX_NONZERO=1` | Float `max`/`min` without the two-zeros test where one operand is a constant that is no zero. Exact. |
| `TEMPO_BFE_NATIVE=1` | `v_bfe_*`/`s_bfe_*` as DXIL `Ibfe`/`Ubfe`. Exact. |
| `TEMPO_COLOUR_GUARD` | `1` or `0`; unset, on where the host is NVIDIA's. A pixel program's float colour export, and a 16-bit float an image store writes, with NaN made 0 and a magnitude past 64512 held to it (wrong for a 32-bit float target that holds such values); a float stored whole into an image with an infinity made the largest finite float and NaN made 0. |
| `TEMPO_BARRIER_UAV=1` | A group barrier fences UAVs only where a device memory access reaches it. |
| `TEMPO_LDS_WAVE_FENCE=1` | An experiment: a group-memory fence before each LDS access of a compute program whose console wave runs as one host wave, so that what one lane writes is seen by another lane's later read as on the console. |
| `TEMPO_LEGACY_NEUTRAL=1` | A legacy multiply by a finite constant other than 0 is a plain product (a zero may be -0 where the console gives +0). |
| `TEMPO_LEGACY_FINITE=1` | Constant buffer, texture and buffer reads, and float sums, products and selects of them, taken as finite in legacy multiplies. Changes the picture where such a value is not finite. |
| `TEMPO_PROMOTE_CBVS=0` | Tables' constant views, and buffer views read only by scalar loads, read through the stage's lists and a raw view, as before, instead of through root CBVs of their own where the code reads them at offsets it fixes (`emit/lower/promoted.rs`; vodka's promoted bindings). For an A/B. |
| `TEMPO_PROMOTE_IMAGES=0` | Tables' images read through the heap slot in the stage's list, as before, instead of through one-view tables of their own where the code reads them from a fixed place (`emit/lower/promoted.rs`; vodka's promoted table SRVs). `TEMPO_PROMOTE_CBVS=0` turns these off too. For an A/B. |
| `TEMPO_PROMOTE_UAVS=0` | Tables' texture UAVs read and written through the heap slot in the stage's list, as before, instead of through one-view tables of their own where every use loads, stores or sizes them from a fixed place, in compute and pixel stages (`emit/lower/promoted.rs`; vodka's promoted table UAVs). `TEMPO_PROMOTE_CBVS=0` turns these off too. For an A/B. |
| `TEMPO_PROMOTE_SLOTS=0` | The heap slots of the images and texture UAVs a stage promotes (`TEMPO_PROMOTE_IMAGES`, `TEMPO_PROMOTE_UAVS`) given to it by a one-view table for each, as before, instead of as dwords of its user data sent in one call (`emit/lower/promoted.rs` `slots_as_words`). For an A/B; every shader is translated again. |
| `TEMPO_PROMOTE_LOOPS=0` | The views and images to promote (`TEMPO_PROMOTE_CBVS`, `TEMPO_PROMOTE_IMAGES`) chosen by their uses alone, as before, instead of a use counting 8 times more for each loop around it (up to 3) and a mesh stage's buffer view read as constants 6 instead of 4 (`use_weight`, `loop_depths` in `emit/lower/promoted.rs`; vodka's planner weights). For an A/B. |
| `TEMPO_EARLY_DEPTH=0` | A pixel program the console tests for depth after it runs is declared so to the host too, instead of early depth and stencil where it has no effect the test could come after (no discard, no UAV store or atomic, no depth, stencil or coverage export: `Shader::can_recover_early_depth` in `emit/shader.rs`; vodka's early-depth recovery). For an A/B. |
| `TEMPO_SMEM_CHUNKS=0` | Scalar buffer loads from raw views (`s_buffer_load_dword*` of buffer views) read one dword at a time, as before, instead of 4 or 2 at once where the dwords cannot pass 2^32 (`Lower::raw_dwords` in `emit/lower/descriptors.rs`; vodka's chunked loads, after Arkenoz #1088). For an A/B. |
| `TEMPO_MOVREL_WATERFALL=1` | Waterfall loops over an M0 register index (`v_movrels`/`v_movreld`) proven like a descriptor's and run once for every lane (`resource.rs`). |
| `TEMPO_TILE_BALANCE_CAP=1`, or a count | `CS_ShadowTileBalanceRTCost`'s loops stop after 1,024 rounds (or the count) instead of 4,096. Off: on, the sun shadow showed tile staircases. |
| `TEMPO_MAD64_CARRY_DWORDS`, `TEMPO_I64_COMPARE_DWORDS` | 64-bit carries and compares made dword by dword, which AMD's compiler gets right. Exact; `1` or `0` decides, else on for AMD cards only. |
| `TEMPO_BVH_FENCES` | A device memory fence before each atomic of the console's ray-tracing structure builder. `1` or `0` decides, else on for AMD cards only. |
| `TEMPO_JOIN_EDGES` | Empty blocks on the edges into a join left out of the emitted code. `1` or `0` decides, else on for AMD cards only. |
| `TEMPO_F16_MATH=1\|all\|bold\|all-bold` | Colour and light math done in the host's 16-bit floats where the translator can show that the values fit and go into no place, direction or distance (`emit/bitcode/opt/half_math.rs`): `1` in the programs that trace rays, `all` in every one; `bold` and `all-bold` take values no bound is known of as well, which may give an infinity. An experiment: it loses 13 bits of each result it takes. |
| `TEMPO_F16_NATIVE=1` | The console's 16-bit float results narrowed by a shorter sequence that gives the same bits as the emulation. |
| `TEMPO_INTERP_HIGH_HALF` | 16-bit pixel interpolation into the half of the register its instruction names: `report` only counts the programs it would change, `1` translates so. |

### Recording, translating and sending lists

| Switch | What it changes |
|---|---|
| `TEMPO_DEFER_CORES` | Where the translating threads run: `free` (the default), `fast` (where the title's threads run) or `mask:<hex>`. |
| `TEMPO_DEFER_EAGER=1` | A list's own thread runs its notes at its close (to tell faults of the notes from faults of their lateness). |
| `TEMPO_DEFER_PIECE=<draws>` | A long list translated in stretches of that many draws side by side, each into a host list of its own (512 by default, `crate::defer::PIECE_DRAWS`; 0: never). |
| `TEMPO_DEFER_STICKY=1` | A line per translating thread in place of the one they share (a test switch). |
| `TEMPO_DEFER_TABLES=off` | The table writes that would wait (`wait`, the default) are only counted. |
| `TEMPO_EXEC_AGE=<ms>` | A translating thread first takes the list that has waited in the line longest, once it has waited more than this since its close. |
| `TEMPO_EXEC_ORDER=1` | At the title's execute, its lists still waiting for translation go to the front of the line, in the execute's order. |
| `TEMPO_PLACE=demand` | The layer's worker pools (translators, storage, the audio decoder) live on the slow cores; a worker a critical thread waits for is raised to the title's level and the fast cores until its item is done. |
| `TEMPO_XLATE_CLASS=fast` | Translating threads on the fast cores at normal priority, always. |
| `TEMPO_XLATE_LEVEL=0` | On by default: the translating threads run at the title's top worker level from the first list on. `0`: at normal priority, raised while an execute waits, for an A/B (`docs/notes/thread-placement.md`). |
| `TEMPO_BEHIND=1` | On by default (`off` turns it off). Submissions sent ahead go through a line of their own thread: the title runs at most `TEMPO_BEHIND_FRAMES` (1) presents ahead of what is sent, and a submission returns once at most `TEMPO_BEHIND_DEPTH` (64) are in the line; `TEMPO_BEHIND_PRIORITY=1` raises the line's thread. |
| `TEMPO_BEHIND_LATE=0` | On by default; needs `TEMPO_BEHIND` and `TEMPO_DEFER_PIECE` above 0 (and not in a diagnostics build). `0` turns it off. The title's ExecuteCommandLists does not wait for its lists' translation: a list's close makes the rest of its notes its last piece, the pieces not yet run go to the line with the submission, and the line's thread runs or waits for them. The title's next frame begins once they have all run. |
| `TEMPO_LATE_MOST` | The most host lists in the air before the submitting thread waits for fewer. |
| `TEMPO_LIST_KEEP_KB` | The largest a host list's containers may stay, in KiB, when the list is kept for reuse. |
| `TEMPO_PRESEND=<ms>` | A thread makes a submission of no title list once the title's submitting thread has been out of every execute that long (`1`: 2 ms). |
| `TEMPO_MIRROR_AHEAD=1` | The slots a submission's texture drain makes are made on a helper thread, in order, while the submission goes on. |
| `TEMPO_HEAP_PASS_THREADS=<n>` | The heap pass's looks at the slots made by n threads (1 to 8; 1). |
| `TEMPO_MADE_STRIPES=<n>` | A host heap's record of made slots in n parts (2 to 64), each with its own lock (1). |
| `TEMPO_OWNERLESS_VIEWS=<n>` | Views out of use kept: n (0: all); a million with `TEMPO_VIEW_LEAKS=1`. |
| `TEMPO_BARRIER_BATCH=0` | The title's barrier calls recorded one by one, as before, instead of one call for the calls next to each other in a list where no range overlaps and no order must hold, and neighbouring mips or slices of one texture moving between the same states as one barrier (`Batch` and `transition_runs` in `crates/tempo-gpu/src/barriers.rs`; vodka's coalesced list barriers and transition runs, its port of Whiskey v0.1.1). For an A/B. |
| `TEMPO_CARD_COPY_BARRIERS=0` | A list's copies of constants on the card fenced as before (a transition of the list's constants buffer and the barrier between unordered accesses) instead of by buffer barriers that name both buffers, wait for what writes a buffer on the card (shaders through an unordered access view, a clear of one, a copy) and make it visible to the copy (`card_copy_before` and `card_copy_after` in `crates/tempo-gpu/src/barriers.rs`; vodka's fix for constants a compute program has just written, the counters behind falling rain among them). For an A/B. |
| `TEMPO_DRIVER_CACHE_PROBE=0` | The thread that takes the driver's shader cache out of the working set (`TEMPO_DRIVER_CACHE_TRIM`) does not have the driver compile a pipeline of ours first, once the start's pipelines are made: the driver then maps its cache at the first pipeline it compiles in play, as before (docs/notes/host-driver-cache.md). |
| `TEMPO_PIPE_INHERIT=0` | The pipeline workers make every pipeline at their own priority (below normal), as before: one a draw or dispatch asked for in play is not made at normal priority, and a thread that waits for a pipeline does not raise the worker that makes it. For an A/B. |
| `TEMPO_SCOPED_COPY_BARRIER=1` | Buffer-only copy waits narrowed to the buffer, shader, copy and ray-tracing stages, so render target and depth work is not drained. |
| `TEMPO_CULL_FIRST=0` | The title's culling on the card may run before its pipelines are made, as before (on: never without them). |
| `TEMPO_SHADOW_WAIT=0` | A draw of the title's shadows (a program with `Shadow` in its name) is skipped while its pipeline is made, as other draws are, instead of waiting for it. |
| `TEMPO_DYNAMIC_DEPTH_BIAS=0` | A pipeline with a depth bias is made with its own bias, one host pipeline for each, instead of sharing one made for dynamic depth bias whose bias the list sets. |
| `TEMPO_PSO_FIRST_BIND_LOCK=0` | Threads may make a host pipeline's first `SetPipelineState` at the same moment (by default one at a time on NVIDIA's own driver, against a fault of that driver others saw). |

### Memory, uploads and streaming

| Switch | What it changes |
|---|---|
| `TEMPO_FILES_BUFFERED=0` | The title's opens for reading keep `FILE_FLAG_NO_BUFFERING` as the title asks, instead of reading through the system's file cache (DirectStorage's own opens are not touched either way). |
| `TEMPO_ASYNC_SAVES=0` | A game save update the title submits is written in the submit, on the title's thread, instead of on a thread of the layer's (in order; reads and the process's end wait for it). |
| `TEMPO_BUFFER_AHEAD_LEAD_MS`, `TEMPO_BUFFER_AHEAD_FRAME_MB`, `TEMPO_BUFFER_AHEAD_FRAME_N`, `TEMPO_BUFFER_AHEAD_IDLE_MB` | Bounds of `TEMPO_BUFFER_AHEAD`'s copies made ahead: the lead (5 ms), per frame (32 MiB, 32 copies) and undrawn (128 MiB). |
| `TEMPO_BUFOBJ_WRITTEN_PAGES=0` | A write lock's close on a buffer object sends the whole object to its copy on the card. By default it sends only the 4 KiB pages the title wrote since the object's last upload (the host's write watch): on the balcony of one run 20 MB a frame were sent for 78 objects, of which the title had written 19 %. |
| `TEMPO_TAKEN_WRITTEN_PAGES=0` | A write lock's close on a buffer the GPU writes (a taken buffer) sends the whole buffer to its copy on the card, which puts title memory's bytes back over what shaders wrote there. By default (since 2026-12-20) it sends only the 4 KiB pages the title wrote since the copy's last upload, as a buffer object's does, and what shaders wrote in the other pages stays in the copy. On the balcony of one run 8.0 MB a frame became 0.76 MB, and the closes took 0.95 in place of 1.4 ms a frame. |
| `TEMPO_COPY_SLABS_MB`, `TEMPO_COPY_SLABS_CARD_MB` | Bounds of `TEMPO_COPY_SLABS`' heaps: in all (256 MiB) and on the card (1024 MiB). |
| `TEMPO_COPY_SLABS_MEM=card` | The slabs in the card's memory (a GPU upload heap), not the PC's (`pc`, the default). |
| `TEMPO_FEED_DIRECT=0` | The title's graphics heap is fed through the copy queue, as on a card with no memory the CPU maps, instead of written where the card reads it. |
| `TEMPO_FEED_HEAP=system` | Measuring: the fed heap's buffer in the PC's memory, not the card's. |
| `TEMPO_FEED_HOLD=lean` | Announcements to the fed heap do less inside its lock. |
| `TEMPO_FEED_PATH=tickets` | Announcements take a ticket and queue in their thread's lane, with no feed lock. |
| `TEMPO_FEED_PROBE=1` | Measuring: whether title memory still holds at the send the bytes taken at the announcement (a second read of every byte). |
| `TEMPO_HOST_RAM_FLOOR_MB` | The least free physical memory for making new host copies (768; `0` turns the gate off). |
| `TEMPO_LOW4G_CUSHION=1` | Address space reserved below 4 GiB before the host device is made, so a driver that fills it first leaves room for the title's 32-bit heap. |
| `TEMPO_CVV=1` | NVIDIA's CPU-visible video memory heaps (NVAPI) on cards without GPU upload heaps; also the menu's `nvapi_cvv`. |
| `TEMPO_TILE_MERGE=1` | Contiguous tile runs of one buffer and heap mapped as one region. |
| `TEMPO_SKIP_TITLE_CLWB=0` | The title's cache write-back loop runs after its range is heard, also while the graphics heap is fed (on by default: it is not run then; `docs/notes/gpu-memory.md`). |
| `TEMPO_CHANGED_AVX2=0` | Changed bytes found by the plain compare, eight at a time, in place of 32 at a time with AVX2 (on by default where the processor has AVX2). |
| `TEMPO_RT_STRUCT_CACHE=1` | Rehydrated ray-tracing structures kept by their inputs, within `TEMPO_RT_STRUCT_CACHE_MB` (64) and `TEMPO_RT_STRUCT_CACHE_SECS` (30) unused; `report` and `verify` measure. |
| `TEMPO_RT_FAST_TRACE` | Ray-tracing builds asked to prefer fast tracing: `1` top levels and never-refitted bottom levels, `2` every build. |
| `TEMPO_DSTORAGE_HIT_DIRECT=1` | A record bound for a transient buffer is read straight into it. |
| `TEMPO_DSTORAGE_READ_FIRST=1` | A plain file read finishes before the title's guarded pages are opened. |
| `TEMPO_BUDGET_WARN=0` | No warning when the streaming budget asked for refuses the title's loads by the thousands. |

### Threads and priorities

| Switch | What it changes |
|---|---|
| `TEMPO_CPU_CLASS=above` or `high` | The process's priority class. |
| `TEMPO_ECOQOS=1` | Throughput threads nobody waits for also ask Windows for the efficiency quality of service. |
| `TEMPO_GPU_PRIORITY=high` | The layer's three host queues made at high priority. |
| `TEMPO_GPU_CLASS=above` or `high` | The process asks the card's scheduler for that priority class. |
| `TEMPO_PLACE_PRIO=above` or `highest` | The placed threads also get that priority. |
| `TEMPO_REC_PRIO=above` | A title thread that resets lists runs above normal priority. |
| `TEMPO_PIPE_PRIO=normal` | Pipeline workers at normal priority once the menu's hold is over. |
| `TEMPO_PRELOAD_THREADS` (or `TEMPO_PRELOAD_CPU`) | Pipeline workers: a count, or `low`, `medium`, `high` or `max` of the processors. |
| `TEMPO_THREADS_AUTO=1` | The layer's thread pools sized from the processors. |
| `TEMPO_TITLE_PRIORITY_CAP=1` or `0` | The title's thread priorities above "above normal" (time critical kept) are held at it, or passed on as asked; unset, held on 12 logical processors or fewer. |
| `TEMPO_YIELD=1` | Work off the card's path gives way to the title's threads. |
| `TEMPO_YIELD_PIPES=1` | Pipeline workers prefer the slowest cores once the menu's hold is over. |
| `TEMPO_STORAGE_HELP=1` | A throughput thread the title waits for runs as the frame's chain work while it waits. |
| `TEMPO_STORAGE_PLACE=fast` | The storage threads are left where the scheduler puts them. |
| `TEMPO_STORAGE_SPLIT=1` | Storage workers stay on the slow cores for reads nobody waits on. |
| `TEMPO_STORAGE_WAKE=1` | The title's sleep while it polls a pending storage request is taken by the layer and ends when the request does. |
| `TEMPO_SYNC=spin[:<us>]` | A title thread about to block on an event or semaphore the title signals spins first. |
| `TEMPO_FILL_WORDS=0` | The words of a table's list are found by the translating thread from the table's records, not by the title's thread where it fills the table (`crates/tempo-gpu/src/fillwords.rs`). |
| `TEMPO_FILL_WORDS_CHECK=1` | Each word given at a fill, and each a list is built from, is compared with the one the translating thread finds from the record; the counts are in the report of `TEMPO_CARD_TIMES`, the first differences in the log. |
| `TEMPO_NATIVE=0`, `1` | The `native_renderer` row: unset (its `auto`), on where the card is NVIDIA's. The renderer's own functions stand in the engine's place, as far as there are any ([notes/native-renderer.md](notes/native-renderer.md)): so far the tables of views of a draw and of a dispatch are found where the engine would bind them, and never written (`apps/tempo/src/native.rs`, `crates/tempo-gpu/src/native.rs`). For one build of the title; `TEMPO_AB` can alternate it. |
| `TEMPO_NATIVE_CHECK=1` | With the native renderer on: the engine's own function runs behind ours, and every word of a table, every root constant and root view and every bound view that ours found is compared with what the engine and the layer give for the same draw or dispatch (`crates/tempo-gpu/src/native/check.rs`). The counts come with the line of the frames' rate, the first differences are said. Slower; the picture is the native renderer's. |
| `TEMPO_WORD_LISTS=0` | A table's list is built from the table's records and the list before it, not from the words of its slots (`crates/tempo-gpu/src/draw/by_words.rs`). |
| `TEMPO_PIPES_AHEAD=0` | A bind's pipeline data is not asked for ahead (`crates/tempo-gpu/src/ahead.rs`). |
| `TEMPO_OCCLUSION=0` | On by default on a processor with AVX-512: the title's software occlusion runs in 512-bit vectors, with the same results (`apps/tempo/src/occlusion.rs`, `docs/notes/occlusion.md`). `0`: the title's own functions. |
| `TEMPO_JOB_LOOK=0` / `=1` | One of the title's job workers that finds no job sleeps at once, or looks on for `TEMPO_JOB_LOOK_US` (30) microseconds first, `TEMPO_JOB_LOOK_MOST` (all) of them at the same time (`apps/tempo/src/jobs.rs`). Unset, it looks on where the process has 12 logical processors or more: the mean frame is shorter with 12 and 16 of them (0.33 and 0.49 ms) and longer with 8 (0.82 ms). |
| `TEMPO_PATCH_WAITS=1` | A console wait another thread replaced while this one ran it goes on into the replacement. |
| `TEMPO_AUDIO_SLOTS=0` | On by default: a frame whose audio commands the mixer has not taken yet does not wait for it, they are kept and run in their turn (`apps/tempo/src/audio_slots.rs`, `docs/notes/audio-slots.md`). |
| `TEMPO_MIP_FRAME_US=N` | The most microseconds of a frame the title's pending mip jobs take before the next is put off to the next frame, 3000 by default; `0` runs them all at once, as the title does (`run_job` in `apps/tempo/src/mips/streaming.rs`, `docs/notes/mip-jobs.md`). |

### Sound

| Switch | What it changes |
|---|---|
| `TEMPO_AUDIO_BUFFER_MS` | Lead decoded ahead in each voice's ring, in ms (60, at most 500). |
| `TEMPO_AUDIO_DEVICE_MS` | The title's shared-mode audio streams ask the host device for a buffer at least this long, in ms (at most 200). |
| `TEMPO_AUDIO_FTZ=0` | The layer's audio decoder threads compute denormal floats as they are, instead of flushing them to zero. |
| `TEMPO_AUDIO_FIXES=0` | larpcity's XMA fixes left out, for an A/B. |
| `TEMPO_AUDIO_GAIN` | Every decoded voice scaled (0.25 to 4), peaks bent softly toward full scale. |
| `TEMPO_AUDIO_LOCK=1` | The audio memory held in the process's working set (at most 1 GiB). |
| `TEMPO_AUDIO_PRIORITY=0` | The decoding thread at normal priority, out of the Pro Audio class. |
| `TEMPO_AUDIO_REVERB=0` | The title's reverb puts out silence. |
| `TEMPO_SPATIAL_FALLBACK=0` | The title's spatial audio setup left unwrapped (wrapped, a failing setup is tried again in stereo and on the other outputs). |
| `TEMPO_XMA_CARRY=0` | A frame that runs past its input buffer is not read on into the next. |
| `TEMPO_XMA_HOLD_MS` | How long a voice whose inputs ran dry waits for a refill, in ms (50; `0` off). |
| `TEMPO_XMA_KEEP_DRY=1` | A voice dry in the middle of a frame is held until refilled or disabled. |
| `TEMPO_XMA_PAD_END=1` | An ended, drained voice goes on in silence while the title keeps it enabled. |
| `TEMPO_XMA_REFILL=0` | A voice whose input ran out stays silent until enabled again. |
| `TEMPO_XMA_DUMP=<dir>` | The context words and first input of the first 32 voices saved, to test the decoder outside the title. |
| `TEMPO_VOICE_LOG=<ms>` | A log of the voices every that many ms. |

### Pads and input

| Switch | What it changes |
|---|---|
| `TEMPO_DS_HAPTICS=0` | No haptics on a PlayStation pad. |
| `TEMPO_DS_TOUCHPAD` | The touchpad: `on` (the default: map pan and zoom, swipes as the D-pad), `map`, `split`, or `off`. |
| `TEMPO_DS_TRIGGER_RUMBLE=wall` | Trigger rumble as a rigid wall in place of a vibration. |
| `TEMPO_DS_TRIGGER_STRENGTH` | The adaptive triggers' strength: `light`, `medium` or `strong` (the title's own, by default). The `ds_trigger_strength` row. |
| `TEMPO_HAPTICS_GAIN_DB` | The USB haptics gain in dB at the start. |
| `TEMPO_WHEEL_SCROLL_INVERT=1` | The mouse wheel turned the other way (`controls.ini` wins). |
| `TEMPO_PAR_SCRIPT_ONLY=1` | Test runs: no pad or key of the machine is read, only the input script. |
| `TEMPO_PAR_INPUT_UNTIL_DRAWS=<n>` | Test runs: the script's steps timed from the world begin once a frame counts n draws. |

### Picture and frame generation

| Switch | What it changes |
|---|---|
| `TEMPO_HDR_MAX_NITS` | The display's peak brightness in nits, in place of what Windows reports. |
| `TEMPO_FSR_AUTO_EXPOSURE=0` | FSR made without the title's auto exposure. |
| `TEMPO_FSR_PRE_EXPOSURE` | The pre-exposure each FSR dispatch gives, in place of the title's. |
| `TEMPO_FSR_VERSION` | The FSR upscaler whose version starts so (`3`, `3.1`, `4.0.2`), in place of the newest. |
| `TEMPO_RR_RT_BLEND` | For Ray Reconstruction: the most the temporal resolve of the title's opaque ray-traced reflections weighs its history while Ray Reconstruction denoises, `0` to `0.99` (unset: `0.9`, about ten frames in place of the title's thirty-odd). `0` is the frame's own rays, `0.5` about two frames, `0.75` about four; `1` keeps the title's history. With the `rt_reflection_rays = full` row the title resolves them in another program, which counts its history in frames: the cap is the count whose weight is nearest (`0.9` ten frames, `0` one). Below `0.9`, points flicker on rough ground. For an A/B. |
| `TEMPO_RR_RT_OUTLIERS` | For Ray Reconstruction: after the temporal resolve of the opaque reflections, a pass of ours brings a pixel brighter than its 5x5 neighbours down to their mean plus this many deviations of their (compressed) luminance (`crate::rroutliers`; unset: no pass). For the frame's own rays (`TEMPO_RR_RT_BLEND=0`). An experiment. |
| `TEMPO_RR_RT_OUTLIERS_TINT=1` | With `TEMPO_RR_RT_OUTLIERS`: the pixels it brings down are painted magenta, to see where it acts. |
| `TEMPO_RR_RT_BLUR=0` | For Ray Reconstruction: the two neighbour blurs of the title's opaque ray-traced reflections take no samples while Ray Reconstruction denoises (kept by default). For an A/B. |
| `TEMPO_RR_HIT_DISTANCE=0` | Ray Reconstruction is not given the reflections' hit distance (`crate::rrhit`). For an A/B. |
| `TEMPO_RR_GLASS_GUIDES=1` | Ray Reconstruction is given the guides of a pane of glass where one stands in front of the scene (`crate::rrglass`): its normal, roughness, the specular albedo of glass and the distance of the rays it reflects, in place of the surface's behind it. Off unset. For an A/B. |
| `TEMPO_RR_GLASS_ALBEDO=0` | With `TEMPO_RR_GLASS_GUIDES=1`: the albedo behind a pane is handed over as it is (by default it is darkened by the light the pane reflects). For an A/B. |
| `TEMPO_RR_SIGNALS` | For Ray Reconstruction: the ray-traced signals, by commas, whose own denoiser is held back while Ray Reconstruction denoises, besides the opaque reflections': `glass` (the temporal resolve of the reflections in glass with its history capped; the `rr_glass` row asks for the same), `shadows` (the denoiser of the local lights' shadow mask not dispatched: Ray Reconstruction then draws stripes in a lamp's penumbra, `docs/notes/shadow-checkerboard.md`). None unset (`docs/notes/rt-signals.md`). For an A/B. |
| `TEMPO_RR_GLASS_BLEND` | With the `rr_glass` row on (or `TEMPO_RR_SIGNALS=glass`): the cap of the history weight of the glass's reflection resolve, as `TEMPO_RR_RT_BLEND` is the opaque one's (unset: `0.9`). For an A/B. |
| `TEMPO_FG_HUDLESS=0` | Frame generation without the picture captured before the interface. |
| `TEMPO_FG_PACE_MADE=0` | Generated frames paced from the title's present, as before (on: from the first generated one). |
| `TEMPO_STREAMLINE_LOG=<dir>` | Streamline's log, with NGX's lines, written to that folder in full. |
| `TEMPO_MFG_UNLOCKER=1` | A frame generation unlocker loaded for RTX 20 and 30 cards (`mfg_unlocker`). |
| `TEMPO_MVFG_OFF` | Rules of the motion vector fix left out for comparing, by name, comma-separated. |
| `TEMPO_VIBRANCE_BALANCE=r,g,b` | Vibrance's weight per channel, 0 to 4 each. |
| `TEMPO_STRETCH=1` | The picture stretched to a window of another shape, not letterboxed. |
| `TEMPO_NVIDIA_SHADOW_REPLACE` | Which build of the NVIDIA shadow replacement: `o3`, `od`, or `off`. |
| `TEMPO_SECOND_LOD_BIAS=0` | A sampler's secondary level bias (the second bias of the console's description, -2 to 31/16 of a level) is left out, as before, instead of added to the first as the console does (`level_bias` in `crates/tempo-gpu/src/sampler.rs`; Clancy's `CLANCY_SECOND_LOD_BIAS`, from VIctory Bogdy after hodenbaer's pull request #1578 to VODKA). Samplers written into shaders are not changed. For an A/B. |

### Measuring

| Switch | What it adds |
|---|---|
| `TEMPO_BURN=<threads>:<ms>:<cores>:<priority>` | Threads that keep processors busy, to measure the title under load. |
| `TEMPO_BYTES_CHECK=1` | Whether the bytes of a view record as read may name bytes by their place. |
| `TEMPO_CARD_WATCH=<hash>,...` | Card times of the kinds whose name holds one of these, however light. |
| `TEMPO_CHAIN_PANEL=1`, `TEMPO_GPU_PANEL=1` | The frame chain panel or the GPU panel shown from the start (neither has a key: F7 is first person's). |
| `TEMPO_FRAME_CHAIN=1` | The frame chain's wrappers of the title's waits installed without the panel. |
| `TEMPO_PANEL_SCHEDULE=<panel>:<from>-<to>,...` | A panel (`chain` or `gpu`) shown in each stretch of seconds since the start. |
| `TEMPO_HLE_CENSUS=1` | The title's calls into the system layer counted by import. |
| `TEMPO_NOTE_PROBE=1` | A probe for taking list translation off the title's recording threads. |
| `TEMPO_SYNC_COUNT=1` | The title's synchronisation calls counted by function and thread role. |
| `TEMPO_PAR_WAITS=1` | Where the card works and stands in the title's frame, and where the title's threads wait for it in the layer. |
| `TEMPO_PAR_PARTS=1`, `TEMPO_PAR_TAIL=1`, `TEMPO_PAR_SPAN=1` | With `TEMPO_PAR_WAITS=1`: where translation's time goes, the tail forecast, and the threads' states. |
| `TEMPO_PAR_EXTRA=1` | More counts of in-place textures. |
| `TEMPO_PAR_FRAMES=<file>` | Frame times written to that file, for percentiles over minutes. |
| `TEMPO_PAR_VQ=1` | The frame's VirtualQuery calls and their time. |
| `TEMPO_PAR_INSN=1` | What one console instruction exception costs on this host, measured before the title runs. |
| `TEMPO_PAR_APU_DELAY` | Test runs: a delay made in the title's audio command calls. |
| `TEMPO_HAPTICS_LOG=1`, `TEMPO_PAD_EFFECTS_LOG=1` | The haptics' levels, and the pad effects the title builds, logged. |
| `TEMPO_PAD_SECONDS` | The pad test's seconds of state changes (20). |
| `TEMPO_PGO_WRITE_AT` | Profile-guided builds: seconds after the start at which the profile is written (360). |

## The offline translator (`tempo translate`)

Its flags `--record <file>` and `--against <file>` write each program's outcome (the hash of its
DXIL, or why it was not emitted) and compare a run with an earlier record: a change that should
not change the translation, run over a census, lists no program. `--rr-variant` translates the
programs that have a Ray Reconstruction variant (the temporal resolve of the title's ray-traced
reflections) as that variant, and `--joined` those that have a form of joined thread groups
([notes/thread-group-launch.md](notes/thread-group-launch.md)) as that form. `--renderer` translates the form the native renderer binds
([notes/native-renderer.md](notes/native-renderer.md)), and `tempo pairs <list> <folder>` the stages
of whole pipelines in that form, to check that they fit each other.

| Switch | What it changes |
|---|---|
| `TEMPO_EMIT_DUMP=<folder>` | With `--list`: every emitted shader as a file. |
| `TEMPO_HOST_MAX_WAVE=32` | Translates as for a host whose waves have at most 32 lanes. |
| `TEMPO_VIEW_LIMIT` | Translates as on a host whose view heap is capped at that null slot. |
| `TEMPO_WARP=1` | The check that emitted shaders make pipelines runs on WARP, not the default adapter. |
| `TEMPO_BOOK=<file>` | For a test of `tempo-shader` (`emit/levers.rs`): every container in that local shader book translated as on a 32-lane host and checked, counted by outcome. |
| `TEMPO_BOOK_DIGESTS=<file>` | With `TEMPO_BOOK`: each translation's offset in the book and digest written to that file, to compare two runs. |

## Set by the layer itself

| Switch | What it is |
|---|---|
| `TEMPO_RELAUNCHED_FROM` | In a relaunched `tempo`: an inherited handle of the process it replaces. |
| `TEMPO_BY_LAUNCHER=1` | Set by the launcher: it starts the game again when the F10 menu asks for it (`tempo_core::restart`). Without it the run starts itself again. |
