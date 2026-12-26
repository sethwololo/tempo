# NVIDIA Streamline: how DLSS and Reflex are asked for, and what the guides say of it

Streamline is the only way DLSS Super Resolution, Ray Reconstruction and frame generation reach the
card, and Reflex's way where it is there. The guides named here are the ones in the repository
[NVIDIA-RTX/Streamline](https://github.com/NVIDIA-RTX/Streamline/tree/main/docs), read as they come
with SDK 2.14.16 (folder `docs`), whose headers (`include`) and sources (`source`) are meant by the
file names below. "Observed" is on a GeForce RTX 4090, Windows 11 build 26300, on 2026-12-26.

## What each guide asks for and what the layer does

| Asked for | Guide, section | Here |
|---|---|---|
| The interposer's signature is checked before it is loaded | ProgrammingGuide 2.1.1 | done (`tempo_core::signature`) |
| `slInit` before any D3D12 or DXGI call that is to be seen, the native device given to `slSetD3DDevice` | ProgrammingGuide 2.2, 2.5 | done |
| Manual hooking: the queue and the swap chain made through proxies, all other work on the native objects | ProgrammingGuideManualHooking 4.1 | done; other vendors' swap chains are given to it after (below) |
| A command list's state set again after an evaluation | ProgrammingGuideManualHooking 7.1 | done (`State::after_foreign`), so Streamline's own tracking is off |
| Support, requirements and version asked of each feature | ProgrammingGuide 2.3, 2.4, 2.6 | done; the log and the launcher say why one is missing |
| Tags for a frame, each with its extent and its life | ProgrammingGuide 2.9 | done; Super Resolution's and Ray Reconstruction's are local to the evaluation |
| Constants once for a frame and a viewport; matrices by rows and without jitter; jitter in pixels; motion vectors scaled to -1..1 | ProgrammingGuide 2.11.1, ProgrammingGuideDLSS 6.0 | done; an evaluation has a number of its own |
| The render size asked of `slDLSSGetOptimalSettings` | ProgrammingGuideDLSS 3.0 | the size is the title's own, on a grid of 16 pixels; the mode is the one that takes it (below) |
| The exposure texture where there is one, else auto-exposure | ProgrammingGuideDLSS 4.0, 5.0 | done: the title asks for auto-exposure |
| Presets left at the default or chosen for each mode; A to D gone, E, F deprecated, G to I reserved | ProgrammingGuideDLSS 5.0 | default; `TEMPO_DLSS_PRESET` takes J to O |
| Ray Reconstruction: a linear HDR colour, linear albedos, normals of 16 bits or more with linear roughness in their alpha, hit distance with both camera matrices | ProgrammingGuideDLSS_RR 4.1, 5.0 | done ([rt-signals.md](rt-signals.md)); no transparency, subsurface or depth of field guide, all three optional |
| Reflex: options at least once, sleep and markers always, on or off | ProgrammingGuideReflex 4.0, 5.0; ProgrammingGuidePCL 3.0 | done; the optional marker of the flash indicator is not sent |
| Frame generation: depth and vectors, the picture without the interface, the interface's opacity | ProgrammingGuideDLSS_G 5.1 | done; the opacity as one channel, the form the guide prefers |
| The back buffer's part that has the picture, where it has black sides | ProgrammingGuideDLSS_G 5.1, 5.2 ("subrect") | done, with the same part of the two pictures above (`tempo_gpu::planes::picture_part`): a window of another shape than the title's picture |
| The interface moved apart from the scene | ProgrammingGuideDLSS_G 6.6 | on |
| Off, with the tags emptied, in menus, loading and pauses; what it holds kept for a short stop, freed for a long one | ProgrammingGuideDLSS_G 5.2, 6.4 | done: the title's pause menu and map, the layer's menu, a frame without a camera; freed when the player turns it off |
| The swap chain made again when it is turned on or off, the plugin unloaded while off | ProgrammingGuideDLSS_G 18.0 | done |
| Off before a resize | ProgrammingGuideDLSS_G 17.0 | done |
| Off while its status is not in order, and below its least size | ProgrammingGuideDLSS_G 14.3, 17.0 | done: after 30 such presents in a row, for 10 s |
| Vertical sync only where the state says it can | ProgrammingGuideDLSS_G 22.1 | done |
| Half the motion blur | ProgrammingGuideDLSS_G 0.0 | not done: the title's motion blur is a setting of the player's |
| `sl::Constants::renderingGameFrames` | ProgrammingGuideDLSS_G 17.0 | gone from `sl_consts.h`; the mode is turned off instead |
| `slShutdown` | ProgrammingGuide 2.15 | not called: the process ends with the run |

Source: public — the guides at the sections named; observed for the right column, with
`TEMPO_STREAMLINE_LOG` set: no error, and only the warnings that the copies of the plugins in the
driver's store are duplicates, that the back buffer has no extent given and that a present had an empty
flip queue.
Used by: `tempo_gpu::streamline`, `tempo_gpu::dlss`, `tempo_gpu::framegen`, `tempo_gpu::reflex`.

## What Streamline does not hand on to the models

Two things a program can tell NGX itself have no place in Streamline's interface: the time since the
frame before (`sl::Constants` and `sl::DLSSOptions` have none), and the size a feature is made for,
which is the mode's own optimal one, not the picture's. The title renders 960x544 for 1920x1080 in
Performance and Streamline makes the feature for 960x540; the picture's own size goes with the extent
of each tag, as with dynamic resolution. Ray Reconstruction always finds its exposure itself and has no
switch for it.

Source: public — `include/sl_consts.h`, `include/sl_dlss.h`, `source/plugins/sl.dlss/dlssEntry.cpp`.
Used by: `tempo_gpu::streamline::upscaling`.

## Ultra Performance takes a third of the output, to 1.7 %

For Ultra Performance `slDLSSGetOptimalSettings` gives the same render size as the least, the optimal
and the most: a third of the output. A picture 1.7 % larger than that is taken (366 lines for 1080) and
one 2 % larger is refused (544 for 1600, `NVSDK_NGX_Result_FAIL_InvalidParameter`), by both models. The
title's grid of 16 pixels gives 352 or 368 lines for 1080, so there Ultra Performance renders at a half,
as Performance does.

Source: measured — `dlss/on_the_card.rs`, every output and scale the settings offer, both models.
Used by: `tempo_gpu::dlss::Dlss::scale_instead`.

## What a feature frees comes back only at a present Streamline sees

`slFreeResources` puts the model's memory on a list that is emptied at the present of a swap chain that
is Streamline's proxy (`source/plugins/sl.common/commonInterface.cpp`, `presentCommon`). With another
vendor's swap chain, whose presents it does not see, each change of DLSS's size or mode at 4K kept
0.5 GB of the card's memory, and 0.8 GB with Ray Reconstruction. Such a swap chain is therefore handed to
`slUpgradeInterface` once made, and the title's presents go to the proxy; the same amount is then held
after each of four changes.

Source: measured — `dlss/on_the_card.rs`, `a_viewports_memory_comes_back_at_the_presents` and
`a_viewports_memory_comes_back_at_another_swap_chains_presents`.
Used by: `tempo_gpu::streamline::swap_chain_of_another`.

## The queue's proxy points at the device's without holding it

`D3D12CommandQueue` keeps its device's proxy as a plain pointer (`m_device`,
`source/core/sl.interposer/d3d12/d3d12CommandQueue.cpp`) and uses it when a swap chain is made on the
queue. With the device's proxy let go after the queue is made, `CreateSwapChainForHwnd` reads freed
memory and the process ends. The proxy is kept for the run.

Source: public — the file named; observed — the crash, gone with the proxy kept.
Used by: `tempo_gpu::streamline::DEVICE`.

## Frame generation shows nothing generated while the window is not in front

The plugin has the text "DLSS-G disabled: window not focused" (`sl.dlss_g.dll`), and so it goes: with the
status in order all along, `numFramesActuallyPresented` is 2 a present at 2x with the title's window in
front, and 1 with another window there. That is not a fault of the integration, and what the
performance overlay counts as shown follows it.

Source: observed — a run at 2x with the window put behind another and back: 1.96 and 1.00 a present.
Used by: `tempo_gpu::streamline::generation::presented`.

## The interface reaches frame generation apart from the picture, whichever way the title lays it

At a 1080p output the title hands its interface over as a plane of the present; at 4K it lays it over
the picture itself with one last triangle (`tempo_gpu::hudless::INTERFACE_COMPOSITE`), and the layer
copies the picture and the interface in front of that. Both ways the picture given has no interface and
the opacity holds it alone: the bars, the map with its rounded corners, the money's digits, a fade of the
whole screen as one grey, and the layer's own panels as full rectangles.

Turning generation on takes two presents of 0.12 and 0.25 s, once; off, one of 0.14 s. A
resolution changed while the title runs takes 1.4 s with it off and 1.7 to 2.0 s with it on.

At 4K the picture given is the presented frame's to the bit wherever the opacity is 0.

Source: observed — 2026-12-26, a save on a balcony, the two textures read back every 200 presents at
1920x1080 and 3840x2160 (12 pairs each); a run of 17 changes at 4K (generation, the upscaler and its
mode, Ray Reconstruction, the generator, vertical sync) and one of the resolution between 2560x1440 and
1920x1080: 1.97 to 2.00 shown a present after each, the card's memory between 8.7 and 9.1 GB from the
sixth change on.
Used by: `tempo_gpu::framegen::streamlined::apart`.

## In a window of another shape the generated frames need the picture's part of the back buffer

The title's picture is 16:9, and in a window that is not, two sides of the back buffer are black. Depth and
vectors are of the picture alone: given for the whole back buffer they are read up to a fifth of the height
away from their place in a window of 1400x1300. The generated frames then had lettering and lane markings
twice; with the part given they have them once. Intel's guide asks for the same
([XeSS-FG, "Letterboxing"](https://github.com/intel/xess/blob/main/doc/xess_fg_developer_guide_english.md#letterboxing)),
and for a picture without the interface of that size.

Source: public — the two guides; observed — 2026-12-26, a drive at 1920x1080, the window made 1400x1300 while
it ran, recorded as the display had it, before and after.
Used by: `tempo_gpu::planes::picture_part`, `tempo_gpu::framegen::streamlined`, `tempo_gpu::xefg`.

## On an HDR10 output at 4K the interface is laid over the scene before the display's coding

There the title's last triangle is another program's (vertex `88f437208de70cbf`, pixel
`6cf64d35bc433830`): it takes the interface, coded as SDR, to nits and blends it over the scene in an
`R11G11B10_FLOAT` texture, and only the blit after it (`PS_BlitHDRACES`, [hdr.md](hdr.md)) codes both for
the display. So a picture without the interface never exists in the back buffer's coding, which is what
the guide asks for (ProgrammingGuideDLSS_G 5.1), and frame generation was given none.

The layer copies the scene in front of that triangle, and at the blit makes the title's own draw twice:
of the scene alone, into a texture of the layer's, then of the scene as the title left it, into the back
buffer. The title's gain, shoulder and dither are in both: where the interface hides nothing, 90 to
98 % of the pixels are the same to the code and the others within 3 of 1023, the camera turning. The two draws of the title are in lists recorded side by side: they are matched in the order
of submission, and a frame whose blit follows no such triangle is given no picture without the interface.

At 1080p the interface is a plane of the present, coded as SDR, under HDR too.

Source: observed — 2026-12-26, Windows' HDR on, the display's peak 1400 nits: the draws without depth into
textures of the output's size, logged; the picture and the opacity read back every 200 presents in a save
on a balcony with the camera turning (no interface in the one, the bars, the money, the map and the
layer's panel in the other); the two programs read as translated.
Used by: `tempo_gpu::hudless::Coded`.

## The interposer starts the driver's updater and may run the driver's copies

NVIDIA's release build of `sl.interposer.dll` starts `nvngx_update.exe` of the driver's folder at every
`slInit` (`-api update`), whatever the preferences say: `eAllowOTA` only adds the optional updates to
what it asks for (`source/core/sl.plugin-manager/pluginManager.cpp`, under `SL_PRODUCTION`;
`source/core/sl.ota/ota.cpp`). The updater is a program of the driver's and may reach NVIDIA's servers.
The layer itself makes no request and leaves `eAllowOTA` out. An `nvngx_update.exe` beside the
interposer is started in place of the driver's (`OTA::findNGXUpdater`).

Where NVIDIA's app has its DLSS override on for the program, the interposer also takes the plugins and
models the driver keeps under `%ProgramData%\NVIDIA\NGX\models` in place of the folder's. The versions
the log and the launcher show are those of what is loaded.

Source: public — the files named; observed — the process started and the paths of the modules loaded.
Used by: `tempo_gpu::streamline::initialise`.
