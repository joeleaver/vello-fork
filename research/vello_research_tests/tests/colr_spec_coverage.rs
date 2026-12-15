// Copyright 2026 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! More of `DrawColorGlyphs` against Chrome's pixels (rinch #3592).
//!
//! `colr_composite_sweep.rs` pins what rinch #3153 fixed with one glyph of
//! each kind: one sweep (0 to 360 degrees, pad, reached through
//! `fill_glyph` under no brush transform), two blend modes, and one bare
//! `fill` under a clip box. These cover the rest of what that fix touched:
//!
//! - **sweeps** reached through a bare `fill` (inside a composite), under a
//!   brush transform, from a start angle other than 0, and with `repeat` and
//!   `reflect`;
//! - **every blend mode** skrifa names besides `multiply` and `screen`: the
//!   other separable ones and the four HSL ones;
//! - **clip boxes** of a glyph drawn rotated and scaled, of a glyph reached
//!   through `PaintColrGlyph` under a transform (with and without a clip box
//!   of the outer glyph's own), and a composite glyph with no clip box at
//!   all.
//!
//! The glyphs are listed in the fixture's `README.md`. Each is drawn on the
//! GPU and through the CPU shaders (`colr_support`), and every pixel checked
//! is one Chrome 159 draws, read from a headless screenshot.

mod colr_support;

use colr_support::{Placement, assert_pixels, assert_pixels_placed};
use vello::kurbo::Affine;

/// Points of the box at 30 to 35px from its centre (50, 60): above, below,
/// left and right of it, and the four diagonals. None is on a sweep's seam.
const AROUND: [(usize, usize); 8] = [
    (50, 25),
    (50, 95),
    (15, 60),
    (85, 60),
    (30, 40),
    (70, 40),
    (30, 80),
    (70, 80),
];

/// `rgb` at each of [`AROUND`], in order.
fn around(rgb: [[u8; 3]; 8]) -> Vec<(usize, usize, [u8; 3])> {
    AROUND
        .iter()
        .zip(rgb)
        .map(|(&(x, y), rgb)| (x, y, rgb))
        .collect()
}

/// Levels a channel of a sweep may differ from Chrome's: Vello reads the
/// colour from a 512-texel ramp, rounded to the nearest texel, and works the
/// angle out with a polynomial.
const SWEEP_TOLERANCE: u8 = 2;

/// The 0 to 360 degree sweep as the source of a composite, which skrifa
/// sends as a bare `fill` of the clip glyph: the same colours as through
/// `fill_glyph` (`colr_sweep_turns_counter_clockwise`), a quarter of the way
/// to blue at the top and three quarters at the bottom.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_sweep_through_a_bare_fill() {
    let chrome = around([
        [192, 0, 63],
        [63, 0, 192],
        [127, 0, 128],
        [1, 0, 254],
        [159, 0, 96],
        [224, 0, 31],
        [95, 0, 160],
        [32, 0, 223],
    ]);
    assert_pixels("colr_sweep_fill", '\u{E11A}', &chrome, SWEEP_TOLERANCE);
}

/// The sweep under a `PaintTransform` (x halved, then a quarter turn
/// counter-clockwise, about the centre), which skrifa sends as a brush
/// transform: the seam, at 0 degrees untransformed, points up.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_sweep_under_a_brush_transform() {
    let chrome = around([
        [0, 0, 255],
        [127, 0, 128],
        [190, 0, 65],
        [65, 0, 190],
        [236, 0, 19],
        [20, 0, 235],
        [146, 0, 109],
        [109, 0, 146],
    ]);
    assert_pixels("colr_sweep_transform", '\u{E11B}', &chrome, SWEEP_TOLERANCE);
}

/// 90 to 270 degrees, pad: red right of the centre above it, blue right of
/// it below, the ramp on the left.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_sweep_from_a_start_angle() {
    let chrome = around([
        [255, 0, 0],
        [0, 0, 255],
        [126, 0, 129],
        [0, 0, 255],
        [191, 0, 64],
        [255, 0, 0],
        [62, 0, 193],
        [0, 0, 255],
    ]);
    assert_pixels("colr_sweep_start", '\u{E11C}', &chrome, SWEEP_TOLERANCE);
}

/// 0 to 90 degrees, `repeat` and `reflect`: four quarter turns, each red to
/// blue (`repeat`), or alternately red to blue and blue to red (`reflect`).
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_sweep_repeat_and_reflect() {
    let repeat = around([
        [2, 0, 253],
        [253, 0, 2],
        [253, 0, 2],
        [2, 0, 253],
        [127, 0, 128],
        [132, 0, 123],
        [123, 0, 132],
        [127, 0, 128],
    ]);
    assert_pixels("colr_sweep_repeat", '\u{E11D}', &repeat, SWEEP_TOLERANCE);
    let reflect = around([
        [2, 0, 253],
        [2, 0, 253],
        [253, 0, 2],
        [253, 0, 2],
        [128, 0, 127],
        [132, 0, 123],
        [123, 0, 132],
        [128, 0, 127],
    ]);
    assert_pixels("colr_sweep_reflect", '\u{E11E}', &reflect, SWEEP_TOLERANCE);
}

/// A steel source (51, 128, 204) over a rose backdrop (153, 102, 102) in
/// every blend mode but `multiply` and `screen`, as Chrome blends them. The
/// colours keep `color_dodge` and `color_burn` off the rails in at least one
/// channel each. Source-over would draw steel in all of them.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_every_blend_mode_blends() {
    let modes: [(&str, char, [u8; 3]); 13] = [
        ("overlay", '\u{E120}', [92, 102, 163]),
        ("darken", '\u{E121}', [51, 102, 102]),
        ("lighten", '\u{E122}', [153, 128, 204]),
        ("color_dodge", '\u{E123}', [191, 205, 255]),
        ("color_burn", '\u{E124}', [0, 0, 64]),
        ("hard_light", '\u{E125}', [61, 103, 194]),
        ("soft_light", '\u{E126}', [116, 102, 138]),
        ("difference", '\u{E127}', [102, 26, 102]),
        ("exclusion", '\u{E128}', [142, 128, 142]),
        ("hue", '\u{E129}', [97, 122, 148]),
        ("saturation", '\u{E12A}', [224, 71, 71]),
        ("color", '\u{E12B}', [55, 132, 208]),
        ("luminosity", '\u{E12C}', [149, 98, 98]),
    ];
    for (mode, ch, rgb) in modes {
        let at = [(50, 60), (20, 30), (80, 90)].map(|(x, y)| (x, y, rgb));
        assert_pixels(&format!("colr_{mode}"), ch, &at, 1);
    }
}

/// `clip_fill` (red over its box, under a clip box) reached through
/// `PaintColrGlyph` under a scale by 0.5 about the centre: its clip box is
/// pushed under the scale, so the red covers (30, 40)-(70, 80) and the rest
/// of the box is white. The outer glyph has no clip box of its own
/// (`clip_nested`), or one over the whole box (`clip_nested_boxed`), where
/// the inner clip box is pushed inside the outer one.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_clip_box_under_a_transform() {
    const RED: [u8; 3] = [255, 0, 0];
    const WHITE: [u8; 3] = [255, 255, 255];
    let chrome = [
        (50, 60, RED),
        (35, 45, RED),
        (65, 75, RED),
        (25, 30, WHITE),
        (75, 90, WHITE),
    ];
    assert_pixels("colr_clip_nested", '\u{E11F}', &chrome, 0);
    assert_pixels("colr_clip_nested_boxed", '\u{E12D}', &chrome, 0);
}

/// A composite of bare fills with no clip box covers its clip glyph
/// wherever the glyph is drawn, as `clip_fill` does with one: red over the
/// box, drawn with its origin at x = 1000 (the box at x 1010..1090), white
/// outside it.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_composite_without_a_clip_box_follows_the_glyph() {
    const RED: [u8; 3] = [255, 0, 0];
    let place = Placement::at(1000.0, 1100);
    let expected = [
        (1050, 60, RED),
        (1015, 25, RED),
        (1085, 95, RED),
        (1005, 60, [255, 255, 255]),
    ];
    assert_pixels_placed("colr_clip_unboxed", '\u{E12E}', place, &expected, 0);
}

/// The run's transform of the glyphs drawn rotated and scaled: about the
/// box's centre (50, 60), x scaled by 0.75 and y by 0.5, then turned 30
/// degrees clockwise on screen. Chrome's is the same, a CSS `transform:
/// rotate(30deg) scale(0.75, 0.5)` with its origin on the centre.
fn rotated_and_scaled() -> Affine {
    Affine::translate((50.0, 60.0))
        * Affine::rotate(30_f64.to_radians())
        * Affine::scale_non_uniform(0.75, 0.5)
        * Affine::translate((-50.0, -60.0))
}

/// A glyph drawn rotated and scaled keeps its clip box on the glyph: the
/// box shrinks to 60 by 40px about the centre and turns, red inside and
/// white where the untransformed box was. Both the glyph with a clip box
/// (`clip_fill`) and the one without (`clip_unboxed`), and a sweep, whose
/// colours turn with the glyph.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_glyph_drawn_rotated_and_scaled() {
    const RED: [u8; 3] = [255, 0, 0];
    const WHITE: [u8; 3] = [255, 255, 255];
    let place = Placement::transformed(rotated_and_scaled());
    let boxed = [
        (50, 60, RED),
        (35, 55, RED),
        (65, 65, RED),
        (50, 30, WHITE),
        (50, 90, WHITE),
    ];
    assert_pixels_placed("colr_clip_fill_turned", '\u{E119}', place, &boxed, 0);
    assert_pixels_placed("colr_clip_unboxed_turned", '\u{E12E}', place, &boxed, 0);
    let sweep = [
        (35, 55, [113, 0, 142]),
        (40, 50, [143, 0, 112]),
        (50, 30, WHITE),
    ];
    assert_pixels_placed(
        "colr_sweep_turned",
        '\u{E107}',
        place,
        &sweep,
        SWEEP_TOLERANCE,
    );
}
