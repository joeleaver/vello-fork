// Copyright 2026 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! A gradient's hard stops are drawn where they are (rinch #3613).
//!
//! The fine shader reads a gradient's colour from a ramp of 512 samples of
//! its colour line, the sample nearest the pixel's place on the line. A hard
//! stop, where the colour changes at once, therefore fell halfway between two
//! samples, up to half a sample (1/1022 of the line) from where it is: a hard
//! stop at 1, such as a degenerate sweep's, took the last colour half a
//! sample early, at 89.91 degrees for a 90-degree sweep, where Skia changes
//! colour at 90. The ramp now marks each hard stop's place within its
//! sample, and the shader reads the sample on the pixel's side of it.
//!
//! Each test fills a square with a gradient long enough that a sample spans
//! several pixels, red up to a hard stop and blue from it, and holds every
//! pixel to the colour at its centre, as Skia and rinch's software painter
//! draw it: red if the centre is before the hard stop, blue if at or past
//! it. The hard stop is placed between a chosen pixel's place on the line and
//! the sample nearest it, so that the old reading draws that pixel the wrong
//! colour; each test checks that it would.

use vello::Scene;
use vello::kurbo::{Affine, Point, Rect};
use vello::peniko::{Color, ColorStop, Extend, Fill, Gradient, color::palette};
use vello_research_tests::{TestParams, render_then_debug_sync};

/// The square's side, in pixels.
const SIDE: u32 = 24;

/// The last sample's index: a place on the line is `t * LAST` samples.
const LAST: f64 = 511.0;

/// The gradients' length, in pixels: about four pixels a sample.
const LENGTH: f64 = 2048.0;

/// Pixels whose place is this close to the hard stop, in samples, are not
/// checked: the shader works in `f32`.
const MARGIN: f64 = 0.01;

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// `gradient` filling the square, over black; RGBA rows `SIDE` wide.
fn render(name: &str, gradient: Gradient) -> Vec<[u8; 4]> {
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
    let image = render_then_debug_sync(&scene, &params).unwrap();
    image.data.data().as_chunks::<4>().0.to_vec()
}

/// Whether the shader before rinch #3613 drew the place `v` (in samples)
/// blue, for a hard stop at `p`: it read the sample nearest `v` (halves to
/// even, as WGSL's `round`), and a sample was blue past the hard stop, or
/// at it for the last sample.
fn old_reading_is_blue(v: f64, p: f64) -> bool {
    let sample = v.round_ties_even();
    sample > p || (sample == LAST && p == LAST)
}

/// Red to a hard stop at `offset`, blue from it.
fn hard_stop(gradient: Gradient, offset: f32) -> Gradient {
    let (red, blue) = (palette::css::RED, palette::css::BLUE);
    gradient.with_stops([
        ColorStop::from((0.0, red)),
        ColorStop::from((offset, red)),
        ColorStop::from((offset, blue)),
        ColorStop::from((1.0, blue)),
    ])
}

/// Draws `gradient` with a hard stop at `offset` and holds each pixel to
/// red before it, blue at or past it, `t(x, y)` being the line's position
/// at the point (x, y), asked at each pixel's centre. Checks first that the
/// old reading drew at least one pixel the wrong colour.
fn assert_hard_stop(name: &str, gradient: Gradient, offset: f32, t: impl Fn(f64, f64) -> f64) {
    let p = f64::from(offset) * LAST;
    let centres = || {
        (0..SIDE)
            .flat_map(move |y| (0..SIDE).map(move |x| (x, y)))
            .filter_map(|(x, y)| {
                let v = t(f64::from(x) + 0.5, f64::from(y) + 0.5).clamp(0.0, 1.0) * LAST;
                ((v - p).abs() >= MARGIN).then_some((x, y, v))
            })
    };
    let wrong_before = centres()
        .filter(|&(_, _, v)| old_reading_is_blue(v, p) != (v >= p))
        .count();
    assert!(
        wrong_before > 0,
        "{name}: no pixel tells the old reading from the new"
    );
    let pixels = render(name, hard_stop(gradient, offset));
    for (x, y, v) in centres() {
        let want = if v >= p { BLUE } else { RED };
        let got = pixels[(y * SIDE + x) as usize];
        let off = (0..3).map(|c| got[c].abs_diff(want[c])).max().unwrap();
        assert!(
            off <= 1,
            "{name}: pixel ({x}, {y}) at {v:.4} samples, hard stop at {p:.4}, is {got:?}, want {want:?}"
        );
    }
}

/// A hard stop between the place `v` (in samples) and the sample nearest
/// it, as an offset: the old reading draws `v` the colour of that sample's
/// side, the wrong one.
fn offset_beside(v: f64) -> f32 {
    #[expect(clippy::cast_possible_truncation, reason = "an offset in 0..1")]
    let offset = ((v + v.round_ties_even()) / 2.0 / LAST) as f32;
    offset
}

/// The square's pixel `(x, y)`'s centre.
fn centre(x: u32, y: u32) -> (f64, f64) {
    (f64::from(x) + 0.5, f64::from(y) + 0.5)
}

/// A linear gradient ending at the square's right edge with a hard stop at
/// 1, as a degenerate sweep ends (`degenerate_sweep.rs`): the two pixels
/// within half a sample of the end were blue.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn a_hard_stop_at_the_end_of_a_linear_gradient() {
    let x0 = f64::from(SIDE) - LENGTH;
    let gradient = Gradient::new_linear((x0, 0.0), (f64::from(SIDE), 0.0)).with_extend(Extend::Pad);
    assert_hard_stop("hard_stop_linear_end", gradient, 1.0, |x, _| {
        (x - x0) / LENGTH
    });
}

/// A linear gradient with a hard stop between samples.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn a_hard_stop_inside_a_linear_gradient() {
    let x0 = f64::from(SIDE) - LENGTH;
    let t = move |x: f64, _| (x - x0) / LENGTH;
    let (px, py) = centre(10, 0);
    let gradient = Gradient::new_linear((x0, 0.0), (f64::from(SIDE), 0.0)).with_extend(Extend::Pad);
    assert_hard_stop(
        "hard_stop_linear",
        gradient,
        offset_beside(t(px, py) * LAST),
        t,
    );
}

/// A radial gradient about the square's centre with a hard stop between
/// samples.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn a_hard_stop_inside_a_radial_gradient() {
    let c = f64::from(SIDE) / 2.0;
    let t = move |x: f64, y: f64| (x - c).hypot(y - c) / LENGTH;
    let (px, py) = centre(20, 15);
    let gradient = Gradient::new_radial(Point::new(c, c), 2048.0); // LENGTH
    assert_hard_stop(
        "hard_stop_radial",
        gradient,
        offset_beside(t(px, py) * LAST),
        t,
    );
}

/// A full-turn sweep about the square's centre with a hard stop between
/// samples, which are 0.7 degrees apart.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn a_hard_stop_inside_a_sweep_gradient() {
    let c = f64::from(SIDE) / 2.0;
    let t = move |x: f64, y: f64| {
        (y - c).atan2(x - c).rem_euclid(std::f64::consts::TAU) / std::f64::consts::TAU
    };
    let (px, py) = centre(20, 15);
    let gradient = Gradient::new_sweep(Point::new(c, c), 0.0, std::f32::consts::TAU);
    assert_hard_stop(
        "hard_stop_sweep",
        gradient,
        offset_beside(t(px, py) * LAST),
        t,
    );
}

/// Hard stops at 100.4 and 100.6 samples, red to green to blue, on a line
/// of 16 pixels a sample: the half sample between samples 100 (red) and
/// 101 (blue) lies between them. Each is too close to the other to mark, so
/// the line changes from red to blue at that half sample, as before rinch
/// #3613. Marking both drew blue from 100.4 and red again from 100.5 to
/// 100.6: here every pixel's colour is red, green or blue, in that order
/// along the line, never back.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn close_hard_stops_keep_their_colours_in_order() {
    let length = 16.0 * LAST;
    // Place 100.5 at the square's middle.
    let x0 = f64::from(SIDE) / 2.0 - 100.5 * 16.0;
    let (red, green, blue) = (palette::css::RED, palette::css::LIME, palette::css::BLUE);
    #[expect(clippy::cast_possible_truncation, reason = "offsets in 0..1")]
    let (a, b) = ((100.4 / LAST) as f32, (100.6 / LAST) as f32);
    let gradient = Gradient::new_linear((x0, 0.0), (x0 + length, 0.0)).with_stops([
        ColorStop::from((0.0, red)),
        ColorStop::from((a, red)),
        ColorStop::from((a, green)),
        ColorStop::from((b, green)),
        ColorStop::from((b, blue)),
        ColorStop::from((1.0, blue)),
    ]);
    let pixels = render("hard_stops_close", gradient);
    let band = |c: [u8; 4]| match c[..3] {
        [255, 0, 0] => 0,
        [0, 255, 0] => 1,
        [0, 0, 255] => 2,
        _ => panic!("hard_stops_close: {c:?} is none of the line's colours"),
    };
    let row: Vec<_> = (0..SIDE).map(|x| band(pixels[x as usize])).collect();
    assert!(
        row.is_sorted(),
        "hard_stops_close: bands along the line {row:?}"
    );
    assert_eq!(
        (row[0], row[SIDE as usize - 1]),
        (0, 2),
        "red at the start, blue at the end"
    );
}
