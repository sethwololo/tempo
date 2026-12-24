# The title's own graphics settings

What the title sets each field of its graphics settings to while nobody chooses, in the build this
tree runs (1.0.2.1 for the Series X). The settings' `Default` stands for these, and a page says them.

## The title picks its settings by the console it finds, and two consoles differ in 22 of 72 options

The layer reads the settings block as the title brings it to its first apply, before it puts any
row of the settings file over it, and says it in the log ("the title's own values").
Two runs from a settings file with no row chosen, one with `--console series-x` and one with
`--console series-s`, gave the values below. They are written as the settings file writes them; a
number that is an enumeration's is given as the choice of the option that stands for it.

Where the two differ:

| Option | Series X | Series S |
|---|---|---|
| `resolution` | 3840x2160 | 1920x1080 |
| `directional_shadow_quality` | high | medium |
| `local_shadow_quality` | high | low |
| `tessellation` | high | low |
| `bvh_quality` | high | low |
| `decoration_resolution_shift` | full | 1/2 |
| `grass_lod` | 1 | 0.8 |
| `hair_gpu_memory_budget` | high | low |
| `hair_simulation_quality` | high | low |
| `texture_streaming_quality` | medium | low |
| `shadow_alpha_shadow_quality` | medium | low |
| `shadow_alpha_tinted_shadows` | on | off |
| `shadow_grass_shadows` | medium | low |
| `tree_quality` | medium | low |
| `imposter_quality` | medium | low |
| `vehicle_max_texture_quality` | ultra | medium |
| `vehicle_hd_count` | 2 | 0 |
| `volumetrics_lighting_quality` | medium | low |
| `water_simulation_quality` | high | medium |
| `water_surface_wave_sim_quality` | high | medium |
| `weapon_max_texture_quality` | medium | low |
| `timecycle_quality` | medium | low |
| `manual_mip_bias` | 0 | -1.5 |

The same on both:

| Option | Value |
|---|---|
| `frame_rate` | 30 |
| `scaling_mode` | 2/3 |
| `taa` | on |
| `motion_blur` | on |
| `motion_blur_limit` | 16 |
| `motion_blur_scale` | 1 |
| `gamma` | 15 |
| `global_illumination_quality` | medium |
| `lighting_quality` | medium |
| `mirror_quality` | high |
| `particle_quality` | medium |
| `reflection_quality` | low |
| `subsurface_scatter_quality` | medium |
| `volumetrics_quality` | the game's |
| `water_quality` | the game's |
| `async_compute_enabled` | on |
| `alpha_transmission` | high |
| `damage_models_enabled` | on |
| `decal_quality` | high |
| `deepsurface_quality` | high |
| `directional_screen_space_shadow_quality` | 0 |
| `fur_display_quality` | medium |
| `lod_scale` | 1 |
| `tex_lod_scale_global` | 1 |
| `small_cull_threshold` | 1 |
| `max_tex_upgrades_per_frame` | 5 |
| `lens_flares_screen_res_div_exponent` | 1/4 |
| `ped_max_texture_quality` | ultra |
| `ped_prop_max_texture_quality` | ultra |
| `pom_quality` | medium |
| `rt_directional_shadows` | low |
| `rt_local_shadows` | off |
| `rt_lod_light_shadows` | off |
| `rt_dynamic_shadows` | on |
| `shadow_long_shadows` | off |
| `shadow_particle_shadows` | on |
| `shadow_soft_shadows` | high |
| `ssro_sample_count` | 2 |
| `transfer_queues_enabled` | on |
| `tree_tessellation_enabled` | off |
| `vehicle_lod_bias` | 0 |
| `volumetrics_raymarch_resolution_unclamped` | off |
| `water_lighting_quality` | high |
| `water_reflection_res_x` | 512 |
| `water_reflection_res_y` | 256 |
| `water_reflection_ssr` | on |
| `water_tessellation_quality` | low |
| `world_height_shadow_quality` | 0 |
| `map_msaa` | off |
| `vrs_enabled` | off |

Three of them are not what the field alone says:

- `scaling_mode` is 0 in the block, which is 1/1, and the title renders at two thirds of the output
  whatever it is ([title-render-size.md](title-render-size.md)): the option's default says 2/3.
- `volumetrics_quality` and `water_quality` hold 4, the title's Custom: each part of the fog or of
  the water then goes by a field of its own, so the option says "the game's".
- `hdr_brightness`, `hdr_peak` and `hdr_black_level` are left out: the title takes them from the
  display it is told of.

Source: observed — 2026-12-21, on an RTX 4090 with a 3840x2160 display, one run as each console,
ended 45 s after the first apply.
Used by: `tempo_game::settings::Setting::default_value` (`settings/own.rs`).

## Twenty-six of the title's options change nothing under the layer

Each option of the title's was taken to both ends of its choices and back with the game running,
the way the menu changes it, in scenes held still by a script (the clock paused, clear weather, no
wind, the time scale at 0): a street by day (15:30) and by night (0:05), a road by woods with grass
and palms seen from a fixed script camera, and a coast seen from 12 m. A state's picture is the
median of five window captures; it is compared, by 32×32 blocks, with the default states before and
after it, whose own differences are the noise (in the street a median of 0.3 % of the blocks). The
frame time is the layer's own. The options that might act only when the world is loaded were set in
the settings file before a start instead, all at one end, and that start was compared with two
default starts of the same scene by the regions that do not move between starts (the road, the
grass, the trees, the player's clothes).

These changed nothing in the picture or the frame time, with the game running nor from the start:

| Option | Where it was looked for |
|---|---|
| `tex_lod_scale_global`, `texture_streaming_quality`, `max_tex_upgrades_per_frame`, `vehicle_max_texture_quality`, `weapon_max_texture_quality`, `ped_max_texture_quality`, `ped_prop_max_texture_quality` | street by day; all at their lowest from the start, by the woods |
| `pom_quality`, `decal_quality` | street by day, the woods; from the start |
| `tessellation`, `tree_tessellation_enabled`, `grass_lod`, `small_cull_threshold` | street by day, the woods; from the start (the start with this list at one end drew about 70 of 5,350 draws fewer, and looked the same) |
| `world_height_shadow_quality`, `shadow_grass_shadows`, `shadow_alpha_shadow_quality` | street by day, the woods; from the start |
| `alpha_transmission` | street by day and by night, the woods; from the start |
| `rt_dynamic_shadows`, `bvh_quality`, `reflection_quality`, `volumetrics_raymarch_resolution_unclamped` | street by day; from the start |
| `ssro_sample_count` | street by day and by night; from the start |
| `rt_lod_light_shadows` | street by night |
| `vrs_enabled` | street by day; from the start |
| `async_compute_enabled`, `transfer_queues_enabled` | street by day (the frame time) |

They are on no page: the settings file still reads them. Their values are in the first section.

What did change, for the record: `exposure`, `texture_detail`, `directional_shadow_quality`,
`shadow_soft_shadows`, `global_illumination_quality`, `lod_scale`, `draw_scale`, `vehicle_lod_bias`,
`taa`, `lighting_quality`, `volumetrics_lighting_quality` and, less, `decoration_resolution_shift`,
`manual_mip_bias`, `rt_directional_shadows`, `directional_screen_space_shadow_quality`,
`vehicle_hd_count` by day; `local_shadow_quality`, `rt_local_shadows` and `shadow_long_shadows` by
night; `tree_quality` by the woods (ultra, +0.5 ms).

Showed nothing here, and stay, because none of the scenes could show them: `volumetrics_quality`
(no fog in clear weather), `lens_flares_screen_res_div_exponent` (no sun in view),
`particle_quality` and `shadow_particle_shadows` (no smoke or sparks), `shadow_alpha_tinted_shadows`
(no coloured glass), `mirror_quality` (no mirror), `damage_models_enabled`,
`hair_simulation_quality`, `hair_gpu_memory_budget` and `fur_display_quality` (nothing damaged, no
crowd, no animal), `deepsurface_quality` (no tracks in sand or mud), `map_msaa` (the map), and the
eight water options: at the coast the sea and the boats go on moving with the time scale at 0, so
the waves are elsewhere in every state, and none of them changed the sea's colour, detail, foam or
reflections there. `imposter_quality` (ultra, by the woods), `timecycle_quality` (by night) and
`subsurface_scatter_quality` (by day) were at the edge of the noise.

Source: observed — 2026-12-21, on an RTX 4090, at 2560x1440 rendered at 1/1 with the title's own
upscaler, the scenes held by a VISE script.
Used by: `tempo_game::settings::layout` (the options on no page).

## The lights' ray-traced shadows turned on in a run that began without them close the title

`rt_local_shadows` goes to the title's settings manager at once like its neighbours, and nothing
happens until the title's next frame reset (any option with `When::Reset`, `local_shadow_quality`
for one). Then the title reads address 0x34 at `<exe>+0x4EAB9B4` and ends. The title makes the pool
of these shadows once, as it starts: one place where the row is off, 33 where it is on. A run that
began with the row on takes every change of it, off and on again, through any number of resets.

So in a run that began with it off, turning it on is kept for the next start.

Source: observed — 2026-12-24, a hotel room by night with ten lamps, the row at its default at the
start: `medium`, `high`, `ultra` from the F10 menu, then `local_shadow_quality` to `ultra`: the
title closed at the reset (0xC0000005). The same without that last change ran on for a minute; runs
that began at `medium` and `high` went through one to eight resets. The pool and its sizes:
larp-frontier, as funk-larp's f4785db carries it (GPL-3.0-or-later), after sov87's larp-rt-ultra.
Used by: `tempo_hle::settings` (`Opt::when`).

## The language is the player's, from the first start

The title asks the system for the language of its texts, and keeps the one it had when the player's
profile first played: with `TEMPO_GAME_LANGUAGE=fr-FR`, a profile made for the run saw its first
screens in French ("Sous-titres", "Continuer"), and one that had played in English stayed in English.
So the `game_language` option is a new profile's.

Source: observed — 2026-12-21, one run each.
Used by: the description of the `game_language` option.
