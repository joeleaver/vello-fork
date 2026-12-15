// Copyright 2026 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! A sweep gradient whose start and end angles coincide is drawn as Skia
//! draws it (rinch #3593), not as nothing.
//!
//! Each test fills a square with a red to blue sweep about its centre whose
//! angles coincide, over black, and checks its pixels away from the seams.
//! Before the fix every pixel was black: the sweep encoded as transparent.
//! The COLR glyph with such a sweep, held to Chrome's pixels, is in
//! `colr_spec_coverage.rs`; the rules are in `vello_encoding`'s
//! `degenerate_sweep`, after Skia's `SkGradientShader::MakeSweep`.

use std::f32::consts::FRAC_PI_2;

use vello::Scene;
use vello::kurbo::{Affine, Point, Rect};
use vello::peniko::{Color, Extend, Fill, Gradient, color::palette};
use vello_research_tests::{TestParams, render_then_debug_sync};

/// The square's side, in pixels, and its centre, the sweep's.
const SIDE: u32 = 24;
const CENTRE: f64 = 12.0;

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// A sweep from `angle` to `angle` radians (from +x towards +y, clockwise
/// on screen), red to blue, filling the square over black, on the GPU or
/// through the CPU shaders; RGBA rows `SIDE` wide.
fn render(name: &str, angle: f32, extend: Extend, use_cpu: bool) -> Vec<[u8; 4]> {
    let gradient = Gradient::new_sweep(Point::new(CENTRE, CENTRE), angle, angle)
        .with_extend(extend)
        .with_stops([palette::css::RED, palette::css::BLUE]);
    let mut scene = Scene::new();
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        &gradient,
        None,
        &Rect::new(0.0, 0.0, f64::from(SIDE), f64::from(SIDE)),
    );
    let mut params = TestParams::new(name, SIDE, SIDE);
    params.base_color = Some(Color::BLACK);
    params.use_cpu = use_cpu;
    let image = render_then_debug_sync(&scene, &params).unwrap();
    image.data.data().as_chunks::<4>().0.to_vec()
}

/// Holds every pixel to `want(x, y)`, the colour at the pixel's centre
/// (`None` where it is not checked), within `tolerance` levels a channel.
fn assert_sweep(
    name: &str,
    angle: f32,
    extend: Extend,
    tolerance: u8,
    want: impl Fn(f64, f64) -> Option<[u8; 3]>,
) {
    for use_cpu in [false, true] {
        let pixels = render(name, angle, extend, use_cpu);
        let path = if use_cpu { "CPU shaders" } else { "GPU" };
        for y in 0..SIDE {
            for x in 0..SIDE {
                let Some(want) = want(f64::from(x) + 0.5, f64::from(y) + 0.5) else {
                    continue;
                };
                let got = pixels[(y * SIDE + x) as usize];
                let off = (0..3).map(|c| got[c].abs_diff(want[c])).max().unwrap();
                assert!(
                    off <= tolerance,
                    "{name} ({path}): pixel ({x}, {y}) is {got:?}, want {want:?}"
                );
            }
        }
    }
}

/// `pad` with the angles at a quarter turn: the first colour from 0 up to
/// it, the last from it on. On screen that is red over the bottom-right
/// quarter, from +x clockwise to +y, and blue over the rest. Pixels whose
/// centre is within a pixel of a seam are not checked.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn a_padded_sweep_with_coinciding_angles_switches_colour_at_them() {
    assert_sweep("degenerate_sweep_pad", FRAC_PI_2, Extend::Pad, 0, |x, y| {
        let (dx, dy) = (x - CENTRE, y - CENTRE);
        if dx.abs() < 1.0 || dy.abs() < 1.0 {
            return None;
        }
        Some(if dx > 0.0 && dy > 0.0 { RED } else { BLUE })
    });
}

/// `pad` with both angles at 0: there is no angle before the end, so the
/// last colour everywhere, as Skia draws it.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn a_padded_sweep_with_both_angles_at_zero_is_its_last_colour() {
    assert_sweep("degenerate_sweep_pad_zero", 0.0, Extend::Pad, 0, |_, _| {
        Some(BLUE)
    });
}

/// `repeat` and `reflect`: a line of no length repeated, so every point
/// sees all of it, its average colour. Red to blue evenly averages half of
/// each, premultiplied: (127.5, 0, 127.5), so a level either way.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn a_repeated_or_reflected_sweep_with_coinciding_angles_is_its_average_colour() {
    for (name, extend) in [
        ("degenerate_sweep_repeat", Extend::Repeat),
        ("degenerate_sweep_reflect", Extend::Reflect),
    ] {
        assert_sweep(name, 1.0, extend, 1, |_, _| Some([128, 0, 128]));
    }
}
