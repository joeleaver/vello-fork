// Copyright 2026 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Blurred rounded rectangles are evaluated at pixel centres (rinch #3594).
//!
//! The fine shader's `CMD_BLUR_RECT` worked out each pixel's coverage at
//! the pixel's top-left corner, the half-pixel offset rinch #3564 removed
//! from the gradients: a blurred rectangle sat half a pixel up and to the
//! left of where Chrome (and every other path in Vello) draws it.
//!
//! A rectangle centred on a pixel corner is symmetric about that corner, so
//! its pixels must mirror each other across it: pixel `x` and pixel
//! `SIDE - 1 - x` have centres the same distance from the middle. Sampled
//! at corners, pixel `x` sat at `x` and its mirror at `SIDE - 1 - x`, a
//! pixel apart, and on the blurred edges the two differed by tens of
//! levels.

use vello::Scene;
use vello::kurbo::{Affine, Rect};
use vello::peniko::{Color, color::palette};
use vello_research_tests::{TestParams, render_then_debug_sync};

/// The image's side, in pixels; the rectangle is centred on its middle.
const SIDE: u32 = 64;

/// Levels a channel of a pixel and its mirror may differ: the shader's
/// float arithmetic is not exactly symmetric.
const TOLERANCE: u8 = 1;

/// A white blurred rounded rectangle, `inset` from each side of the image,
/// over black, on the GPU or through the CPU shaders; RGBA rows `SIDE`
/// wide.
fn render(name: &str, inset: f64, radius: f64, std_dev: f64, use_cpu: bool) -> Vec<[u8; 4]> {
    let mut scene = Scene::new();
    let far = f64::from(SIDE) - inset;
    scene.draw_blurred_rounded_rect(
        Affine::IDENTITY,
        Rect::new(inset, inset, far, far),
        palette::css::WHITE,
        radius,
        std_dev,
    );
    let mut params = TestParams::new(name, SIDE, SIDE);
    params.base_color = Some(Color::BLACK);
    params.use_cpu = use_cpu;
    let image = render_then_debug_sync(&scene, &params).unwrap();
    image.data.data().as_chunks::<4>().0.to_vec()
}

/// Holds every pixel to its mirror across the middle, left to right and
/// top to bottom, and checks that the edges were blurred at all: some
/// pixel is neither black nor white.
fn assert_symmetric(name: &str, inset: f64, radius: f64, std_dev: f64) {
    for use_cpu in [false, true] {
        let pixels = render(name, inset, radius, std_dev, use_cpu);
        let path = if use_cpu { "CPU shaders" } else { "GPU" };
        let at = |x: u32, y: u32| pixels[(y * SIDE + x) as usize];
        let mut partial = 0;
        for y in 0..SIDE {
            for x in 0..SIDE {
                let p = at(x, y);
                if (1..255).contains(&p[0]) {
                    partial += 1;
                }
                for (mx, my, axis) in [
                    (SIDE - 1 - x, y, "left to right"),
                    (x, SIDE - 1 - y, "top to bottom"),
                ] {
                    let m = at(mx, my);
                    assert!(
                        p[0].abs_diff(m[0]) <= TOLERANCE,
                        "{name} ({path}): pixel ({x}, {y}) is {p:?}, its mirror {axis} ({mx}, {my}) {m:?}"
                    );
                }
            }
        }
        assert!(partial > 0, "{name} ({path}): no edge was blurred");
    }
}

/// A sharp blur, whose edges change fastest from pixel to pixel.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn a_blurred_rect_is_evaluated_at_pixel_centres() {
    assert_symmetric("blur_centres_sharp", 16.0, 0.0, 1.5);
}

/// Rounded corners and a wider blur.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn a_blurred_rounded_rect_is_evaluated_at_pixel_centres() {
    assert_symmetric("blur_centres_rounded", 12.0, 8.0, 4.0);
}
