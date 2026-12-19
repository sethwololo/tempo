//! Samplers as the host describes them, from the console's sampler
//! description (`CreateSamplerX`), which names the hardware's sampler
//! fields. (Immediate samplers in shader code come decoded with the
//! translation.)

use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::*;

/// The fields both forms share.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fields {
    /// Point 0, bilinear 1, anisotropic point 2, anisotropic bilinear 3.
    mag: u32,
    min: u32,
    /// None 0, point 1, linear 2.
    mip: u32,
    /// Plain 0, minimum 1, maximum 2.
    mode: u32,
    /// Host address modes.
    address: [u32; 3],
    anisotropy: u32,
    /// Host comparison function.
    compare: u32,
    min_lod: f32,
    max_lod: f32,
    bias: f32,
    border: [f32; 4],
}

impl Fields {
    /// The host's description, every field within what the host takes (a
    /// value out of its range is undefined to the driver, or a refused
    /// sampler, and the console's words may hold any bits): an address mode
    /// the host does not have is clamp, the comparison function is the
    /// title's for a comparison sampler and never for the rest, an LOD bound
    /// that is no number gives 0 (the least for the most) and an infinite
    /// one the largest finite value, the most LOD is never below the least,
    /// the bias and the border's components are clamped to the host's
    /// ranges. `aniso_point_mip`: the host filters anisotropically with
    /// point mips ([`aniso_point_mip`]); an anisotropic sampler the console
    /// gave point mips keeps them there, and gets linear ones elsewhere.
    ///
    /// From Clancy, `crates/clancy-gpu/src/sampler.rs` (`Fields::host`,
    /// `address`, `lod`, `aniso_point_mip` and their tests, its commit
    /// d6e5fa8).
    fn host(&self, aniso_point_mip: bool) -> D3D12_SAMPLER_DESC {
        let linear = |f: u32| u32::from(f == 1 || f == 3);
        let aniso = self.mag >= 2 || self.min >= 2;
        // The console compares when the instruction says so, with the
        // sampler's function; the host needs a comparison sampler for that.
        // A sampler given a real test (less ... greater-or-equal) is one;
        // never, always and none are plain samplers.
        const LESS: u32 = 2;
        const GREATER_EQUAL: u32 = 7;
        let compares = (LESS..=GREATER_EQUAL).contains(&self.compare);
        let reduction = match self.mode {
            1 => 2,
            2 => 3,
            _ => u32::from(compares),
        };
        let filter = if aniso {
            // Anisotropic with the console's point mips (0x54) where the
            // host has that filter; else, and for linear mips, with linear
            // mips (0x55), the one every host has.
            0x54 | u32::from(self.mip == 2 || !aniso_point_mip)
        } else {
            linear(self.min) << 4 | linear(self.mag) << 2 | u32::from(self.mip == 2)
        };
        let min_lod = lod(self.min_lod, 0.0);
        // Without a mip filter the console samples the level at the least
        // LOD only; else the most is never below the least.
        let max_lod = if self.mip == 0 {
            min_lod
        } else {
            lod(self.max_lod, min_lod).max(min_lod)
        };
        D3D12_SAMPLER_DESC {
            Filter: D3D12_FILTER((reduction << 7 | filter) as i32),
            AddressU: address(self.address[0]),
            AddressV: address(self.address[1]),
            AddressW: address(self.address[2]),
            MipLODBias: if self.bias.is_nan() {
                0.0
            } else {
                self.bias
                    .clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX)
            },
            MaxAnisotropy: if aniso {
                raised(reduction << 7 | filter, self.anisotropy, anisotropy_floor()).clamp(1, 16)
            } else {
                1
            },
            // (Read by comparison samplers only.)
            ComparisonFunc: if reduction == 1 {
                D3D12_COMPARISON_FUNC(self.compare as i32)
            } else {
                D3D12_COMPARISON_FUNC_NEVER
            },
            // The host takes border components from 0 to 1.
            BorderColor: self.border.map(|c| {
                if c.is_nan() {
                    0.0
                } else {
                    c.clamp(
                        D3D12_MIN_BORDER_COLOR_COMPONENT,
                        D3D12_MAX_BORDER_COLOR_COMPONENT,
                    )
                }
            }),
            MinLOD: min_lod,
            MaxLOD: max_lod,
        }
    }
}

/// A host address mode for the console's (the host's numbers, wrap 1 to
/// mirror once 5); clamp for any other value.
fn address(mode: u32) -> D3D12_TEXTURE_ADDRESS_MODE {
    match mode {
        1..=5 => D3D12_TEXTURE_ADDRESS_MODE(mode as i32),
        _ => D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
    }
}

/// An LOD bound the host takes: one that is no number gives `fallback`, the
/// infinities the largest finite values.
fn lod(value: f32, fallback: f32) -> f32 {
    if value.is_nan() {
        fallback
    } else {
        value.clamp(-D3D12_FLOAT32_MAX, D3D12_FLOAT32_MAX)
    }
}

/// Whether the host device filters anisotropically with point mips
/// (`D3D12_OPTIONS19`), asked once. A runtime that does not know the query
/// answers no.
pub(crate) fn aniso_point_mip(device: &ID3D12Device) -> bool {
    static HAS: OnceLock<bool> = OnceLock::new();
    *HAS.get_or_init(|| {
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS19::default();
        // SAFETY: a live device; the structure is the one the query fills,
        // given with its size.
        let asked = unsafe {
            device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS19,
                (&raw mut options).cast(),
                size_of_val(&options) as u32,
            )
        };
        let has = asked.is_ok() && options.AnisoFilterWithPointMipSupported.as_bool();
        tracing::info!(
            has,
            "samplers: anisotropic filtering with point mips on the host (D3D12_OPTIONS19)"
        );
        has
    })
}

/// The least anisotropy of a sampler the title made anisotropic with a plain filter: 0, the
/// title's own, unless the `anisotropy` option (`TEMPO_ANISOTROPY`, 2 to 16) asks for more.
/// Read once, at the first sampler made.
// After funk-larp 81e07f1 (`LARP_ANISO_16`), which names Victory Bogdy V2.5.0's anisotropy
// floor (GPL-3.0) as where it comes from; there it is on by default, here the title's stands.
fn anisotropy_floor() -> u32 {
    static AT_LEAST: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *AT_LEAST.get_or_init(|| {
        let at_least = floor_asked(std::env::var("TEMPO_ANISOTROPY").ok().as_deref());
        if at_least != 0 {
            tracing::info!(
                at_least,
                "samplers: the title's plain anisotropic samplers filter with at least this (the anisotropy option)"
            );
        }
        at_least
    })
}

/// [`anisotropy_floor`] as `text` asks: a number from 2 to 16, else 0 (the title's own).
fn floor_asked(text: Option<&str>) -> u32 {
    text.and_then(|t| t.trim().parse::<u32>().ok())
        .filter(|n| (2..=16).contains(n))
        .unwrap_or(0)
}

/// `anisotropy` raised to `at_least` (0: left) for the host filters D3D12_FILTER_ANISOTROPIC
/// and D3D12_FILTER_MIN_MAG_ANISOTROPIC_MIP_POINT with no comparison, minimum or maximum.
fn raised(filter: u32, anisotropy: u32, at_least: u32) -> u32 {
    const PLAIN_ANISOTROPIC: [u32; 2] = [0x55, 0x54];
    if at_least == 0 || !PLAIN_ANISOTROPIC.contains(&filter) {
        return anisotropy;
    }
    anisotropy.max(at_least).min(16)
}

/// The level bias the host gets: the console adds the description's
/// secondary bias (word 12, at most -2 to 31/16 of a level) to its first;
/// the host has one bias, so it gets their sum. Left out, a sampler the
/// title sharpens with the secondary bias alone (the far trees' leaves)
/// reads a coarser level than on the console. A lone first bias passes as it
/// is, to the bit; a value that is no number counts as none
/// (`TEMPO_SECOND_LOD_BIAS=0` leaves the secondary out, as before).
///
/// From Clancy (ka1qux, clancy-larp 87084ed,
/// `crates/clancy-gpu/src/sampler.rs`; GPL-3.0-or-later), which carries it
/// from VIctory Bogdy v2.4.0 (ByBogdy), after hodenbaer's pull request #1578
/// to VODKA.
fn level_bias(first: f32, second: f32) -> f32 {
    let number = |v: f32| if v.is_finite() { v } else { 0.0 };
    let second = if tempo_switch::flag!("TEMPO_SECOND_LOD_BIAS", on) {
        number(second).clamp(-2.0, 31.0 / 16.0)
    } else {
        0.0
    };
    if second == 0.0 {
        return first;
    }
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        tracing::info!(
            first,
            second,
            "samplers: the console's secondary level bias is added to the first (TEMPO_SECOND_LOD_BIAS=0 leaves it out)"
        );
    });
    (number(first) + second).clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX)
}

/// The console's sampler description (27 words): flags, magnification,
/// minification, mip and depth filters, filter mode, three address modes,
/// minimum and maximum LOD, LOD bias, secondary bias, anisotropy, its bias
/// and threshold, comparison, border color, then tuning words.
/// `aniso_point_mip`: as [`aniso_point_mip`] answers for the host.
pub(crate) fn console(words: &[u32; 27], aniso_point_mip: bool) -> D3D12_SAMPLER_DESC {
    let f = |i: usize| f32::from_bits(words[i]);
    Fields {
        mag: words[1],
        min: words[2],
        mip: words[3],
        mode: words[5],
        address: [words[6], words[7], words[8]],
        min_lod: f(9),
        max_lod: f(10),
        bias: level_bias(f(11), f(12)),
        anisotropy: words[13],
        compare: words[16],
        border: [f(17), f(18), f(19), f(20)],
    }
    .host(aniso_point_mip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_secondary_level_bias_is_added_to_the_first() {
        assert_eq!(level_bias(0.5, 0.0).to_bits(), 0.5f32.to_bits());
        assert_eq!(level_bias(-0.25, -1.0), -1.25);
        // The secondary's own range, then the host's.
        assert_eq!(level_bias(0.0, -5.0), -2.0);
        assert_eq!(level_bias(15.0, 1.9375), D3D12_MIP_LOD_BIAS_MAX);
        assert_eq!(level_bias(1.0, f32::NAN), 1.0);
        let mut w = [0u32; 27];
        w[10] = 1000.0f32.to_bits();
        w[12] = (-1.0f32).to_bits();
        assert_eq!(console(&w, true).MipLODBias, -1.0);
    }

    #[test]
    fn plain_and_comparison_samplers() {
        let mut w = [0u32; 27];
        (w[1], w[2], w[3]) = (1, 0, 2); // bilinear magnification, point minification, linear mips
        w[6..9].copy_from_slice(&[3, 3, 3]);
        w[10] = 1000.0f32.to_bits();
        let d = console(&w, true);
        assert_eq!(d.Filter.0, 0x5);
        assert_eq!(d.AddressW, D3D12_TEXTURE_ADDRESS_MODE_CLAMP);
        assert_eq!((d.MinLOD, d.MaxLOD), (0.0, 1000.0));
        assert_eq!(d.ComparisonFunc, D3D12_COMPARISON_FUNC_NEVER);
        // A real test (less or equal) makes a comparison sampler with it;
        // never and always do not, and leave the function at never.
        w[16] = 4;
        let d = console(&w, true);
        assert_eq!(
            (d.Filter.0, d.ComparisonFunc),
            (0x85, D3D12_COMPARISON_FUNC_LESS_EQUAL)
        );
        for plain in [1, 8] {
            w[16] = plain;
            let d = console(&w, true);
            assert_eq!(
                (d.Filter.0, d.ComparisonFunc),
                (0x5, D3D12_COMPARISON_FUNC_NEVER)
            );
        }
    }

    #[test]
    fn the_anisotropy_floor_raises_only_plain_anisotropic_filters() {
        assert_eq!(floor_asked(None), 0);
        assert_eq!(floor_asked(Some("")), 0);
        assert_eq!(floor_asked(Some("1")), 0);
        assert_eq!(floor_asked(Some("off")), 0);
        assert_eq!(floor_asked(Some(" 16 ")), 16);
        assert_eq!(floor_asked(Some("8")), 8);
        assert_eq!(floor_asked(Some("32")), 0);
        // Plain anisotropic (0x55, and with point mips 0x54): raised.
        assert_eq!(raised(0x55, 4, 16), 16);
        assert_eq!(raised(0x54, 1, 16), 16);
        assert_eq!(raised(0x55, 16, 8), 16);
        // Comparison, minimum and maximum reductions: left.
        for filter in [0x80 | 0x55, 0x100 | 0x55, 0x180 | 0x55, 0x80 | 0x54] {
            assert_eq!(raised(filter, 4, 16), 4, "{filter:#x}");
        }
        // Other filters, and no floor: left.
        assert_eq!(raised(0x15, 4, 16), 4);
        assert_eq!(raised(0x55, 4, 0), 4);
    }

    #[test]
    fn anisotropy_is_between_1_and_16_and_1_without_an_anisotropic_filter() {
        let mut w = [0u32; 27];
        w[1] = 2;
        for (asked, given) in [(0, 1), (1, 1), (16, 16), (17, 16), (u32::MAX, 16)] {
            w[13] = asked;
            assert_eq!(console(&w, true).MaxAnisotropy, given);
        }
        w[1] = 1;
        assert_eq!(console(&w, true).MaxAnisotropy, 1);
    }

    #[test]
    fn anisotropic_point_mips_where_the_host_has_them() {
        let mut w = [0u32; 27];
        (w[1], w[2], w[13]) = (3, 3, 8);
        for (mip, has, filter) in [
            (1, true, 0x54),
            (1, false, 0x55),
            (2, true, 0x55),
            (2, false, 0x55),
            (0, true, 0x54),
            (0, false, 0x55),
        ] {
            w[3] = mip;
            assert_eq!(
                console(&w, has).Filter.0,
                filter,
                "mip filter {mip}, point mips on the host {has}"
            );
        }
        w[3] = 1;
        w[16] = 4; // comparison
        assert_eq!(
            (console(&w, true).Filter.0, console(&w, false).Filter.0),
            (0xd4, 0xd5)
        );
        (w[16], w[5]) = (0, 2); // maximum
        assert_eq!(
            (console(&w, true).Filter.0, console(&w, false).Filter.0),
            (0x1d4, 0x1d5)
        );
        w[5] = 1; // minimum
        assert_eq!(
            (console(&w, true).Filter.0, console(&w, false).Filter.0),
            (0x154, 0x155)
        );
    }

    #[test]
    fn values_out_of_the_hosts_ranges_are_brought_into_them() {
        let mut w = [0u32; 27];
        w[3] = 2;
        w[6..9].copy_from_slice(&[0, 6, 99]);
        w[9] = f32::NAN.to_bits();
        w[10] = f32::INFINITY.to_bits();
        w[11] = f32::NAN.to_bits();
        w[16] = u32::MAX;
        for (i, c) in [2.5f32, -1.0, f32::NAN, 0.25].into_iter().enumerate() {
            w[17 + i] = c.to_bits();
        }
        let d = console(&w, false);
        assert_eq!(
            (d.AddressU, d.AddressV, d.AddressW),
            (
                D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                D3D12_TEXTURE_ADDRESS_MODE_CLAMP
            )
        );
        assert_eq!(
            (d.MinLOD, d.MaxLOD, d.MipLODBias),
            (0.0, D3D12_FLOAT32_MAX, 0.0)
        );
        assert_eq!(d.ComparisonFunc, D3D12_COMPARISON_FUNC_NEVER);
        assert_eq!(d.BorderColor, [1.0, 0.0, 0.0, 0.25]);
        // A most below the least is raised to it; the bias is clamped.
        (w[9], w[10], w[11]) = (4.0f32.to_bits(), 2.0f32.to_bits(), 100.0f32.to_bits());
        let d = console(&w, false);
        assert_eq!(
            (d.MinLOD, d.MaxLOD, d.MipLODBias),
            (4.0, 4.0, D3D12_MIP_LOD_BIAS_MAX)
        );
        w[11] = (-100.0f32).to_bits();
        assert_eq!(console(&w, false).MipLODBias, D3D12_MIP_LOD_BIAS_MIN);
        // A legal mode is kept.
        w[6] = 5;
        assert_eq!(
            console(&w, false).AddressU,
            D3D12_TEXTURE_ADDRESS_MODE_MIRROR_ONCE
        );
    }
}
