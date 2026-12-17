use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{E_ABORT, E_INVALIDARG};

use super::{Fallback, with_rect_fallback};

/// What a creation does: made, refused by the host, or passed over
/// because its blob is on disk (`super::super::blobs::unless_on_disk`).
#[derive(Clone, Copy)]
enum Outcome {
    Made,
    Refused,
    PassedOver,
}

/// Runs [`with_rect_fallback`] with creations that end as `outcomes`, in
/// order; returns how it ended, the stages asked for, and the retries.
fn run(gs: bool, outcomes: &[Outcome]) -> (Fallback<u32>, Vec<bool>, u32) {
    // Like `super::super::blobs::passed_over`: about the last creation.
    let passed = Cell::new(false);
    let asked = RefCell::new(Vec::new());
    let retries = Cell::new(0);
    let made = with_rect_fallback(
        gs,
        |with_gs| {
            let mut asked = asked.borrow_mut();
            let outcome = outcomes[asked.len()];
            asked.push(with_gs);
            passed.set(matches!(outcome, Outcome::PassedOver));
            match outcome {
                Outcome::Made => Ok(7),
                Outcome::Refused => Err(E_INVALIDARG.into()),
                Outcome::PassedOver => Err(E_ABORT.into()),
            }
        },
        || passed.get(),
        || retries.set(retries.get() + 1),
    );
    (made, asked.into_inner(), retries.get())
}

#[test]
fn the_fallback_without_the_geometry_stage_passed_over_is_not_refused() {
    // The geometry stage refused, the pipeline without it on disk: a warm
    // start, nothing for the host to refuse.
    let (made, asked, retries) = run(true, &[Outcome::Refused, Outcome::PassedOver]);
    assert!(matches!(made, Fallback::PassedOver), "{made:?}");
    assert_eq!(asked, [true, false]);
    assert_eq!(retries, 1);
}

#[test]
fn a_pipeline_passed_over_with_the_geometry_stage_is_not_tried_without_it() {
    let (made, asked, retries) = run(true, &[Outcome::PassedOver]);
    assert!(matches!(made, Fallback::PassedOver), "{made:?}");
    assert_eq!(asked, [true]);
    assert_eq!(retries, 0);
}

#[test]
fn a_geometry_stage_the_host_refuses_falls_back_without_it() {
    let (made, asked, retries) = run(true, &[Outcome::Refused, Outcome::Made]);
    assert!(matches!(made, Fallback::Made(7, false)), "{made:?}");
    assert_eq!(asked, [true, false]);
    assert_eq!(retries, 1);
}

#[test]
fn refused_with_and_without_the_geometry_stage_is_refused() {
    let (made, asked, _) = run(true, &[Outcome::Refused, Outcome::Refused]);
    assert!(
        matches!(made, Fallback::Refused(ref e) if e.code() == E_INVALIDARG),
        "{made:?}"
    );
    assert_eq!(asked, [true, false]);
}

#[test]
fn a_pipeline_made_with_the_geometry_stage_keeps_it() {
    let (made, asked, retries) = run(true, &[Outcome::Made]);
    assert!(matches!(made, Fallback::Made(7, true)), "{made:?}");
    assert_eq!(asked, [true]);
    assert_eq!(retries, 0);
}

#[test]
fn without_a_geometry_stage_a_refusal_is_not_retried() {
    let (made, asked, retries) = run(false, &[Outcome::Refused]);
    assert!(matches!(made, Fallback::Refused(_)), "{made:?}");
    assert_eq!(asked, [false]);
    assert_eq!(retries, 0);
    let (made, ..) = run(false, &[Outcome::PassedOver]);
    assert!(matches!(made, Fallback::PassedOver), "{made:?}");
}

#[test]
fn a_biased_pipeline_of_a_checked_depth_format_is_made_without_its_bias() {
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_D16_UNORM, DXGI_FORMAT_D24_UNORM_S8_UINT, DXGI_FORMAT_D32_FLOAT,
    };
    let state = |format, bias: i32, clamp: f32, slope: f32| {
        let mut g = super::GraphicsState {
            depth_format: format,
            ..Default::default()
        };
        g.rasterizer.DepthBias = bias;
        g.rasterizer.DepthBiasClamp = clamp;
        g.rasterizer.SlopeScaledDepthBias = slope;
        g
    };
    // Biased, a checked format: the bias goes to the list, and the name on
    // disk is the one of every other bias.
    let g = state(DXGI_FORMAT_D16_UNORM, 5, 0.0, 1.5);
    let (raster, bias) = g.host_raster(true);
    assert_eq!(bias, Some([5.0, 0.0, 1.5]));
    assert_eq!(
        (
            raster.DepthBias,
            raster.DepthBiasClamp,
            raster.SlopeScaledDepthBias
        ),
        (0, 0.0, 0.0)
    );
    let other = state(DXGI_FORMAT_D16_UNORM, -3, 0.25, 2.0);
    assert_eq!(
        g.describe_raster(raster),
        other.describe_raster(other.host_raster(true).0)
    );
    assert_ne!(g.describe(), other.describe());
    // Not asked for, no bias, another format, a bias a float does not hold
    // or no number: as the title gave it.
    for (g, dynamic) in [
        (state(DXGI_FORMAT_D16_UNORM, 5, 0.0, 1.5), false),
        (state(DXGI_FORMAT_D32_FLOAT, 0, 0.0, 0.0), true),
        (state(DXGI_FORMAT_D24_UNORM_S8_UINT, 5, 0.0, 1.5), true),
        (state(DXGI_FORMAT_D32_FLOAT, (1 << 24) + 1, 0.0, 0.0), true),
        (state(DXGI_FORMAT_D32_FLOAT, 1, f32::NAN, 0.0), true),
    ] {
        let (raster, bias) = g.host_raster(dynamic);
        assert_eq!(bias, None);
        assert_eq!(raster.DepthBias, g.rasterizer.DepthBias);
        assert_eq!(g.describe_raster(raster), g.describe());
    }
}
