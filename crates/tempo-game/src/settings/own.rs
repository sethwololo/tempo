//! What an option is at while nobody chose: the title's own value of each field of its graphics
//! settings, which differs between the two consoles it was made for, and the layer's of its own
//! options.
//!
//! The title's were read from its settings block as it came to its first apply, a run as each
//! console (docs/notes/title-settings.md).

use super::{Choice, Setting, Target, number};

/// The console the title runs as, which its own graphics settings go by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Console {
    #[default]
    SeriesX,
    SeriesS,
}

impl Console {
    /// The console of the `console` option's choice, by its text in the file.
    pub fn of_choice(text: &str) -> Console {
        if text.eq_ignore_ascii_case("series s") {
            Console::SeriesS
        } else {
            Console::SeriesX
        }
    }
}

/// The title's own values, as the settings file writes them: an option's key, as a Series X,
/// as a Series S. Left out: the three HDR numbers, which the title takes from the display.
const OWN: &[(&str, &str, &str)] = &[
    ("frame_rate", "30", "30"),
    // The field says 1/1 on both; the title's own upscaler renders at two thirds whatever it
    // says (docs/notes/title-render-size.md).
    ("scaling_mode", "2/3", "2/3"),
    ("taa", "on", "on"),
    ("motion_blur", "on", "on"),
    ("motion_blur_limit", "16", "16"),
    ("motion_blur_scale", "1", "1"),
    ("gamma", "15", "15"),
    ("directional_shadow_quality", "high", "medium"),
    ("global_illumination_quality", "medium", "medium"),
    ("lighting_quality", "medium", "medium"),
    ("local_shadow_quality", "high", "low"),
    ("mirror_quality", "high", "high"),
    ("particle_quality", "medium", "medium"),
    ("reflection_quality", "low", "low"),
    ("subsurface_scatter_quality", "medium", "medium"),
    ("tessellation", "high", "low"),
    ("volumetrics_quality", "the game's", "the game's"),
    ("water_quality", "the game's", "the game's"),
    ("async_compute_enabled", "on", "on"),
    ("alpha_transmission", "high", "high"),
    ("bvh_quality", "high", "low"),
    ("damage_models_enabled", "on", "on"),
    ("decal_quality", "high", "high"),
    ("decoration_resolution_shift", "full", "1/2"),
    ("deepsurface_quality", "high", "high"),
    ("directional_screen_space_shadow_quality", "0", "0"),
    ("fur_display_quality", "medium", "medium"),
    ("grass_lod", "1", "0.8"),
    ("hair_gpu_memory_budget", "high", "low"),
    ("hair_simulation_quality", "high", "low"),
    ("lod_scale", "1", "1"),
    ("tex_lod_scale_global", "1", "1"),
    ("small_cull_threshold", "1", "1"),
    ("max_tex_upgrades_per_frame", "5", "5"),
    ("texture_streaming_quality", "medium", "low"),
    ("lens_flares_screen_res_div_exponent", "1/4", "1/4"),
    ("ped_max_texture_quality", "ultra", "ultra"),
    ("ped_prop_max_texture_quality", "ultra", "ultra"),
    ("pom_quality", "medium", "medium"),
    ("rt_directional_shadows", "low", "low"),
    ("rt_local_shadows", "off", "off"),
    ("rt_lod_light_shadows", "off", "off"),
    ("rt_dynamic_shadows", "on", "on"),
    ("shadow_alpha_shadow_quality", "medium", "low"),
    ("shadow_alpha_tinted_shadows", "on", "off"),
    ("shadow_grass_shadows", "medium", "low"),
    ("shadow_long_shadows", "off", "off"),
    ("shadow_particle_shadows", "on", "on"),
    ("shadow_soft_shadows", "high", "high"),
    ("ssro_sample_count", "2", "2"),
    ("transfer_queues_enabled", "on", "on"),
    ("tree_quality", "medium", "low"),
    ("tree_tessellation_enabled", "off", "off"),
    ("imposter_quality", "medium", "low"),
    ("vehicle_lod_bias", "0", "0"),
    ("vehicle_max_texture_quality", "ultra", "medium"),
    ("vehicle_hd_count", "2", "0"),
    ("volumetrics_lighting_quality", "medium", "low"),
    ("volumetrics_raymarch_resolution_unclamped", "off", "off"),
    ("water_lighting_quality", "high", "high"),
    ("water_reflection_res_x", "512", "512"),
    ("water_reflection_res_y", "256", "256"),
    ("water_reflection_ssr", "on", "on"),
    ("water_simulation_quality", "high", "medium"),
    ("water_surface_wave_sim_quality", "high", "medium"),
    ("water_tessellation_quality", "low", "low"),
    ("weapon_max_texture_quality", "medium", "low"),
    ("world_height_shadow_quality", "0", "0"),
    ("map_msaa", "off", "off"),
    ("vrs_enabled", "off", "off"),
    ("timecycle_quality", "medium", "low"),
    ("manual_mip_bias", "0", "-1.5"),
];

/// The title's own value of the option of `key` as `console`, as the file writes it; `None` for
/// one of the layer's options and for a field whose value was not read.
pub fn title_own(key: &str, console: Console) -> Option<&'static str> {
    let &(_, x, s) = OWN.iter().find(|(k, ..)| *k == key)?;
    Some(match console {
        Console::SeriesX => x,
        Console::SeriesS => s,
    })
}

impl Setting {
    /// The value `default` stands for as `console`, where it is known: the layer's for one of its
    /// own options, the title's for a field of its own.
    pub fn default_value(&self, console: Console) -> Option<&'static str> {
        self.target
            .layer_default()
            .or_else(|| title_own(self.key, console))
    }

    /// The choice of an option given at the launch that leaves its variable out: its default.
    fn left_out(&self) -> Option<usize> {
        self.choices.iter().position(|c| c.sets == Some(""))
    }

    /// The choice default stands for as `console`, where one does.
    pub fn default_choice(&self, console: Console) -> Option<usize> {
        if let Some(i) = self.left_out() {
            return Some(i);
        }
        let value = self.default_value(console)?;
        self.choices.iter().position(|c| same(c, value))
    }

    /// `to` as it is kept: the choice that is the default as `console` kept as default.
    pub fn kept(&self, to: Option<usize>, console: Console) -> Option<usize> {
        to.filter(|&i| Some(i) != self.default_choice(console))
    }
}

/// Whether the choice `c` is the one written `value`: the same words, or the same number.
fn same(c: &Choice, value: &str) -> bool {
    c.text.eq_ignore_ascii_case(value)
        || number(c.text)
            .zip(number(value))
            .is_some_and(|(a, b)| (a - b).abs() < 1e-6)
}

/// Whether what `s` is at by default comes from the display as the title starts, and so cannot be
/// said before a run: the output's size and the title's HDR numbers.
pub fn from_the_display(s: &Setting) -> bool {
    matches!(s.target, Target::OutputSize { .. })
        || matches!(s.key, "hdr_brightness" | "hdr_peak" | "hdr_black_level")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{SETTINGS, placed};

    fn setting(key: &str) -> &'static Setting {
        SETTINGS.iter().find(|s| s.key == key).unwrap()
    }

    #[test]
    fn every_shown_field_of_the_title_s_has_its_own_value_among_its_choices() {
        for p in placed() {
            let s = p.setting;
            if !matches!(s.target, Target::Field { .. }) || from_the_display(s) {
                continue;
            }
            for console in [Console::SeriesX, Console::SeriesS] {
                assert!(
                    s.default_choice(console).is_some(),
                    "{} as {console:?}: {:?}",
                    s.key,
                    s.default_value(console)
                );
            }
        }
        for (key, ..) in OWN {
            assert!(setting(key).place().is_some(), "{key} is shown nowhere");
        }
    }

    #[test]
    fn the_default_goes_by_the_console_and_is_kept_as_default() {
        let bvh = setting("bvh_quality");
        assert_eq!(bvh.default_choice(Console::SeriesX), Some(2));
        assert_eq!(bvh.default_choice(Console::SeriesS), Some(0));
        assert_eq!(bvh.kept(Some(2), Console::SeriesX), None);
        assert_eq!(bvh.kept(Some(2), Console::SeriesS), Some(2));
        let choice = |key: &str| setting(key).default_choice(Console::SeriesX);
        assert_eq!(choice("scaling_mode"), Some(2));
        assert_eq!(choice("gamma"), Some(15));
        assert_eq!(choice("upscaler_sharpening"), Some(0));
        assert_eq!(choice("upscaler"), Some(0));
        assert_eq!(choice("exposure"), Some(6));
        assert_eq!(choice("mouse_sensitivity"), Some(4));
        assert_eq!(choice("hdr_peak"), None);
        assert_eq!(choice("resolution"), None);
    }

    #[test]
    fn the_console_s_choice_names_it() {
        let console = setting("console");
        let of = |i: usize| Console::of_choice(console.choices[i].text);
        assert_eq!(of(0), Console::SeriesX);
        assert_eq!(of(1), Console::SeriesS);
        assert_eq!(Console::of_choice("default"), Console::SeriesX);
    }
}
