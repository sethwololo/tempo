# Presets

What the launcher's presets stand on: what each console renders the title with, as far as it is
known, and what in them is our own choice.

## The Series S and the Series X presets are the title's own values as each console

Source: observed — docs/notes/title-settings.md: the settings block as the title brings it to its
first apply, run as each of the two.
Used by: `tempo_game::settings::presets::Preset::{SeriesS, SeriesX}`, which change the console
simulated and take the layer's corrections of the light, the reflections and the shadows off (the
`clean_reflections`, `rt_light_history`, `rt_hit_light`, `rt_cache_cells` and `rt_reflection_rays`
options at the game's own): the picture is the title's.

The Series X+ (`Preset::SeriesXPlus`) is no console: it is what tempo starts with, the Series X's
values with those corrections and one ray to every four pixels of a reflection
(docs/notes/rt-quality-tiers.md).

## On a PS5 Pro the title renders at 1440p, rebuilds the picture with PSSR and traces its shadows

Source: public — press accounts of Digital Foundry's comparison of the PS5 and the PS5 Pro, not the
original: TweakTown's (its news item 114763: 1440p inside and 30 frames a second on both, PSSR on
the Pro) and GameGPU's (ray-traced global illumination and reflections on both; ray-traced shadows
in place of the shadow maps on the Pro alone).
Used by: `tempo_game::settings::presets::PS5_PRO`.

1440p to 3840x2160 is two thirds, the card upscalers' `quality`. The accounts do not say which
lights the shadows are traced of, so the preset traces the sun's and the others' both.

## What is not a console's

No source says it; these are choices of this project, taken where the console's own value is not
known or there is no console:

- PS5 Pro: global illumination at `high`, anisotropic filtering at 16x, the sharpening (0.2 of the
  upscaler's maker's own filter: NVIDIA Image Scaling after DLSS, RCAS after FSR, none after XeSS),
  and DLSS Ray Reconstruction on a card that has it.
- Performance and Beyond consoles, whole. Performance takes the Series S's own values for the
  lights' shadows, the trees, the fog and the hair (docs/notes/title-settings.md).
