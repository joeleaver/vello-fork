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
//! - **clip boxes** that lie inside their clip glyph (so that only the clip
//!   box decides what is drawn), drawn far from the origin, rotated and
//!   scaled, and reached through `PaintColrGlyph` under a transform (with
//!   and without a crossing clip box of the outer glyph's own); and a
//!   composite glyph with no clip box at all;
//! - a **sweep whose start and end angles coincide** (rinch #3593), which
//!   Vello drew as nothing;
//! - the **Porter-Duff composites** rinch's ink model vouches for, which had
//!   no fixture glyph: `src`, `dest`, `src_atop`, `dest_atop`, `plus`,
//!   `dest_over` and `clear`, over a partly overlapping backdrop (rinch
//!   #3600).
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

const RED: [u8; 3] = [255, 0, 0];
const WHITE: [u8; 3] = [255, 255, 255];

/// `clip_inner`'s clip box, (300, 200)-(800, 500) in font units, lies
/// inside its clip glyph (the box) and off its centre, so only the clip box
/// decides where the red ends: x 30..80 and y 50..80 at the origin. Drawn
/// with its origin at x = 1000, the red follows it to x 1030..1080; a clip
/// box pushed without the glyph's transform would land on x 300..800.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_clip_box_inside_its_clip_glyph() {
    let at_origin = [
        (55, 65, RED),
        (32, 52, RED),
        (78, 78, RED),
        (25, 65, WHITE),
        (55, 45, WHITE),
        (85, 65, WHITE),
    ];
    assert_pixels("colr_clip_inner", '\u{E130}', &at_origin, 0);
    let far = at_origin.map(|(x, y, rgb)| (x + 1000, y, rgb));
    assert_pixels_placed(
        "colr_clip_inner_far",
        '\u{E130}',
        Placement::at(1000.0, 1100),
        &far,
        0,
    );
}

/// `clip_inner` reached through `PaintColrGlyph` under a scale by 0.5 about
/// the centre: its clip box is pushed under the scale, so the red covers
/// (400, 300)-(650, 450) in font units, x 40..65 and y 55..70, and the rest
/// of the scaled box (x 30..70, y 40..80) is white. The outer glyph has no
/// clip box of its own (`clip_nested`), or one over (100, 0)-(500, 800)
/// (`clip_nested_boxed`), which crosses the inner one and leaves x 40..50.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_clip_box_under_a_transform() {
    let nested = [
        (52, 62, RED),
        (45, 57, RED),
        (62, 68, RED),
        (35, 62, WHITE),
        (52, 50, WHITE),
        (68, 62, WHITE),
    ];
    assert_pixels("colr_clip_nested", '\u{E11F}', &nested, 0);
    let boxed = [
        (45, 62, RED),
        (55, 62, WHITE),
        (35, 62, WHITE),
        (52, 50, WHITE),
    ];
    assert_pixels("colr_clip_nested_boxed", '\u{E12D}', &boxed, 0);
}

/// A composite of bare fills with no clip box covers its clip glyph
/// wherever the glyph is drawn, as `clip_fill` does with one: red over the
/// box, drawn with its origin at x = 1000 (the box at x 1010..1090), white
/// outside it.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_composite_without_a_clip_box_follows_the_glyph() {
    let place = Placement::at(1000.0, 1100);
    let expected = [
        (1050, 60, RED),
        (1015, 25, RED),
        (1085, 95, RED),
        (1005, 60, WHITE),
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

/// A glyph drawn rotated and scaled keeps its clip box on the glyph.
/// `clip_inner`'s red, off the box's centre, shrinks and turns with it: a
/// turn the other way, or a clip box left untransformed, puts red where
/// these points are white and white where they are red. `clip_unboxed`,
/// with no clip box, fills the transformed box (60 by 40px about the
/// centre), and a sweep's colours turn with the glyph.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_glyph_drawn_rotated_and_scaled() {
    let place = Placement::transformed(rotated_and_scaled());
    let inner = [
        (52, 64, RED),
        (60, 71, RED),
        (28, 48, WHITE),
        (40, 70, WHITE),
        (70, 55, WHITE),
    ];
    assert_pixels_placed("colr_clip_inner_turned", '\u{E130}', place, &inner, 0);
    let unboxed = [
        (50, 60, RED),
        (35, 55, RED),
        (65, 65, RED),
        (50, 30, WHITE),
        (50, 90, WHITE),
    ];
    assert_pixels_placed("colr_clip_unboxed_turned", '\u{E12E}', place, &unboxed, 0);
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

/// `sweep_flat`: 90 to 90 degrees, `pad`, start and end coinciding. Chrome
/// (Skia's `MakeSweep`) draws the first colour from 0 up to the angle and
/// the last from it on: red over the top-right quarter, blue elsewhere.
/// Vello drew nothing, white, until it encoded the sweep as Skia does
/// (rinch #3593). The points stay clear of the two seams, which run right
/// of the centre and straight up from it.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_sweep_with_coinciding_angles() {
    const BLUE: [u8; 3] = [0, 0, 255];
    let chrome = [
        (70, 40, RED),
        (55, 55, RED),
        (80, 50, RED),
        (60, 30, RED),
        (30, 40, BLUE),
        (70, 80, BLUE),
        (30, 80, BLUE),
        (45, 65, BLUE),
        (50, 95, BLUE),
        (15, 60, BLUE),
    ];
    assert_pixels("colr_sweep_flat", '\u{E12F}', &chrome, 0);
}

/// The Porter-Duff composites rinch's ink model vouches for (rinch #3565,
/// #3600): a blue source at alpha 0.6 over the box's right part (x 40..90)
/// composited onto a red backdrop at alpha 0.8 over its left part
/// (x 10..60), so the backdrop alone (x 10..40), the two together (40..60)
/// and the source alone (60..90) each show, over white. Chrome's pixels at
/// x 25, 50 and 75, each at three heights.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_porter_duff_composites() {
    const SOURCE: [u8; 3] = [102, 102, 255];
    const BACKDROP: [u8; 3] = [255, 51, 51];
    let modes: [(&str, char, [[u8; 3]; 3]); 7] = [
        ("src", '\u{E131}', [WHITE, SOURCE, SOURCE]),
        ("dest", '\u{E132}', [BACKDROP, BACKDROP, WHITE]),
        ("src_atop", '\u{E133}', [BACKDROP, [133, 51, 173], WHITE]),
        ("dest_atop", '\u{E134}', [WHITE, [224, 102, 133], SOURCE]),
        ("plus", '\u{E135}', [BACKDROP, [204, 0, 153], SOURCE]),
        ("dest_over", '\u{E136}', [BACKDROP, [224, 20, 51], SOURCE]),
        ("clear", '\u{E137}', [WHITE, WHITE, WHITE]),
    ];
    for (mode, ch, [left, middle, right]) in modes {
        let at: Vec<_> = [30, 60, 90]
            .into_iter()
            .flat_map(|y| [(25, y, left), (50, y, middle), (75, y, right)])
            .collect();
        assert_pixels(&format!("colr_pd_{mode}"), ch, &at, 1);
    }
}
