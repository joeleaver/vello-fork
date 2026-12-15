// Copyright 2026 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Gradients are sampled at pixel centres (rinch #3564).
//!
//! The fine shader worked out a linear, radial or sweep gradient's colour at
//! the top-left corner of each pixel, where its image paths sample the
//! centre, as Chrome and tiny-skia do. Every gradient sat half a pixel up
//! and to the left, which on a steep colour line is several levels: a red to
//! blue ramp 20px long moves 6 levels a channel in half a pixel, and near a
//! sweep's centre the angle of a pixel's corner and of its centre are tens of
//! degrees apart.
//!
//! Each test fills a square with a red to blue gradient whose geometry is
//! given in whole pixels, and holds every pixel to the colour the gradient
//! has at the pixel's centre, worked out here. Vello reads the colour from a
//! 512-texel ramp, rounded to the nearest texel, so a channel may be a level
//! off. Before the fix, every check failed by 6 levels or more.
//!
//! The last test draws the steep gradients of rinch's COLR fixture face,
//! where rinch first saw the offset, against Chrome's pixels.

mod colr_support;

use colr_support::assert_pixels;
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect};
use vello::peniko::{Color, Extend, Fill, Gradient, color::palette};
use vello_research_tests::{TestParams, render_then_debug_sync};

/// The square's side, in pixels.
const SIDE: u32 = 24;

/// The centre of the radial and sweep gradients: a pixel corner, so that a
/// pixel's corner and its centre are a half pixel apart on both axes.
const CENTRE: (f64, f64) = (12.0, 12.0);

/// Levels a channel may differ from the worked-out colour.
const TOLERANCE: u8 = 1;

/// `gradient` filling the square, over black, on the GPU or through the CPU
/// shaders; RGBA rows `SIDE` wide.
fn render(name: &str, gradient: Gradient, use_cpu: bool) -> Vec<[u8; 4]> {
    let mut scene = Scene::new();
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        &gradient.with_stops([palette::css::RED, palette::css::BLUE]),
        None,
        &Rect::new(0.0, 0.0, f64::from(SIDE), f64::from(SIDE)),
    );
    let mut params = TestParams::new(name, SIDE, SIDE);
    params.base_color = Some(Color::BLACK);
    params.use_cpu = use_cpu;
    let image = render_then_debug_sync(&scene, &params).unwrap();
    image.data.data().as_chunks::<4>().0.to_vec()
}

/// Holds each pixel of `gradient` to red-to-blue at `t(x, y)`, the colour
/// line's position at the point (x, y), asked at each pixel's centre. A
/// pixel where `t` is `None` is not checked.
fn assert_centres(name: &str, gradient: Gradient, t: impl Fn(f64, f64) -> Option<f64>) {
    for use_cpu in [false, true] {
        let pixels = render(name, gradient.clone(), use_cpu);
        let path = if use_cpu { "CPU shaders" } else { "GPU" };
        let mut checked = 0;
        for y in 0..SIDE {
            for x in 0..SIDE {
                let Some(t) = t(f64::from(x) + 0.5, f64::from(y) + 0.5) else {
                    continue;
                };
                let t = t.clamp(0.0, 1.0);
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "t is clamped to 0..=1, so each channel is in 0..=255"
                )]
                let want = [255.0 * (1.0 - t), 0.0, 255.0 * t].map(|c: f64| c.round() as u8);
                let got = pixels[(y * SIDE + x) as usize];
                let off = (0..3).map(|c| got[c].abs_diff(want[c])).max().unwrap();
                assert!(
                    off <= TOLERANCE,
                    "{name} ({path}): pixel ({x}, {y}) is {got:?}, its centre's colour is {want:?}"
                );
                checked += 1;
            }
        }
        assert!(
            checked > SIDE * SIDE / 2,
            "{name}: {checked} pixels checked"
        );
    }
}

/// Red at x = 2 to blue at x = 22: pixel x's centre is at `(x + 0.5 - 2) / 20`.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn a_linear_gradient_is_sampled_at_pixel_centres() {
    let gradient = Gradient::new_linear((2.0, 0.0), (22.0, 0.0)).with_extend(Extend::Pad);
    assert_centres("centres_linear_x", gradient, |x, _| Some((x - 2.0) / 20.0));
}

/// The same down the y axis: the shader's `y` term had the offset too.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn a_vertical_linear_gradient_is_sampled_at_pixel_centres() {
    let gradient = Gradient::new_linear((0.0, 2.0), (0.0, 22.0)).with_extend(Extend::Pad);
    assert_centres("centres_linear_y", gradient, |_, y| Some((y - 2.0) / 20.0));
}

/// Red at [`CENTRE`] to blue 10px from it.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn a_radial_gradient_is_sampled_at_pixel_centres() {
    let gradient = Gradient::new_radial(Point::new(CENTRE.0, CENTRE.1), 10.0);
    assert_centres("centres_radial", gradient, |x, y| {
        Some((x - CENTRE.0).hypot(y - CENTRE.1) / 10.0)
    });
}

/// A full turn about [`CENTRE`], red to blue, from +x towards +y. The four
/// pixels around the centre are the ones whose corner (the centre itself)
/// has no angle and whose centre is 45 degrees off each axis. Pixels within
/// a degree of the seam at 0 degrees, where red meets blue, are not checked.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn a_sweep_gradient_is_sampled_at_pixel_centres() {
    let gradient = Gradient::new_sweep(Point::new(CENTRE.0, CENTRE.1), 0.0, std::f32::consts::TAU);
    assert_centres("centres_sweep", gradient, |x, y| {
        let turns = (y - CENTRE.1)
            .atan2(x - CENTRE.0)
            .rem_euclid(std::f64::consts::TAU)
            / std::f64::consts::TAU;
        (1.0 / 360.0..=359.0 / 360.0)
            .contains(&turns)
            .then_some(turns)
    });
}

/// The fixture face's steep gradients against Chrome 159: `repeat` and
/// `reflect` (red to blue over 20px, repeated or reflected) and `radial`
/// (red to blue over 40px from the box's centre). Sampled at pixel corners,
/// `repeat`'s pixel (50, 60) was pure red (255, 0, 0) where Chrome draws
/// (249, 0, 6), and `radial`'s (30, 30) was (25, 0, 230) where Chrome draws
/// (30, 0, 225).
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_steep_gradients_match_chrome() {
    assert_pixels(
        "centres_colr_repeat",
        '\u{E10B}',
        &[
            (50, 60, [249, 0, 6]),
            (30, 60, [249, 0, 6]),
            (20, 60, [121, 0, 134]),
        ],
        1,
    );
    assert_pixels(
        "centres_colr_reflect",
        '\u{E10C}',
        &[
            (50, 60, [249, 0, 6]),
            (30, 60, [6, 0, 249]),
            (20, 60, [121, 0, 134]),
        ],
        1,
    );
    assert_pixels(
        "centres_colr_radial",
        '\u{E106}',
        &[
            (50, 60, [250, 0, 5]),
            (30, 60, [131, 0, 124]),
            (30, 30, [30, 0, 225]),
        ],
        1,
    );
}
