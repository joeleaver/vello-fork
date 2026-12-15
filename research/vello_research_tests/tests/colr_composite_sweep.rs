// Copyright 2026 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! COLR composite modes, sweep gradients and fills under a clip box, against
//! Chrome's pixels (rinch #3153).
//!
//! `DrawColorGlyphs` drew every W3C blend mode of a `PaintComposite`
//! (`multiply`, `screen` and the rest) as plain source-over; drew sweep
//! gradients mirrored about their centre's horizontal, clockwise in the
//! font's y-up space, where COLR measures them counter-clockwise; and filled
//! a bare `fill` over the clip box's font-unit rectangle untransformed, so
//! away from the origin it missed the glyph. These draw glyphs
//! of rinch's COLR fixture face (`assets/rinch_colr_test`) at 100px over
//! white, on the GPU and through the CPU shaders, and check pixels that
//! Chrome 159 draws for the same glyphs at the same size: the values below
//! are Chrome's, read from a headless screenshot of the face in an
//! `@font-face`.
//!
//! At 100px a font unit is a tenth of a pixel, and the glyphs' box
//! (100, 0)-(900, 800) lands at x 10..90, y 20..100 with the baseline at
//! y = 100: its centre, the sweep's, is (50, 60).

use std::sync::Arc;

use skrifa::{FontRef, MetadataProvider};
use vello::peniko::{Blob, Fill, FontData, color::palette};
use vello::{Glyph, Scene};
use vello_research_tests::{TestParams, render_then_debug_sync};

const FACE: &[u8] = include_bytes!("../../../assets/rinch_colr_test/RinchColrTest.ttf");

const SIZE: u32 = 110;

/// `ch` of the fixture face drawn at 100px, origin (0, 100), over white, on
/// the GPU or through the CPU shaders; RGBA rows `SIZE` wide.
fn render(name: &str, ch: char, use_cpu: bool) -> Vec<[u8; 4]> {
    render_at(name, ch, 0.0, SIZE, use_cpu)
}

/// `ch` drawn at 100px with its origin at (`x`, 100), into an image `width`
/// wide and `SIZE` high.
fn render_at(name: &str, ch: char, x: f32, width: u32, use_cpu: bool) -> Vec<[u8; 4]> {
    let glyph = FontRef::new(FACE)
        .unwrap()
        .charmap()
        .map(ch)
        .unwrap_or_else(|| panic!("the fixture face maps U+{:04X}", u32::from(ch)));
    let data = FontData::new(Blob::new(Arc::new(FACE)), 0);
    let mut scene = Scene::new();
    scene
        .draw_glyphs(&data)
        .font_size(100.0)
        .brush(palette::css::BLACK)
        .draw(
            Fill::NonZero,
            [Glyph {
                id: glyph.to_u32(),
                x,
                y: 100.0,
            }]
            .into_iter(),
        );
    let mut params = TestParams::new(name, width, SIZE);
    params.base_color = Some(palette::css::WHITE);
    params.use_cpu = use_cpu;
    let image = render_then_debug_sync(&scene, &params).unwrap();
    image.data.data().as_chunks::<4>().0.to_vec()
}

/// Each `(x, y, rgb)` pixel of `ch`, on the GPU and the CPU shaders, within
/// `tolerance` levels a channel.
fn assert_pixels(name: &str, ch: char, expected: &[(usize, usize, [u8; 3])], tolerance: u8) {
    for use_cpu in [false, true] {
        let pixels = render(name, ch, use_cpu);
        let path = if use_cpu { "CPU shaders" } else { "GPU" };
        for &(x, y, rgb) in expected {
            let got = pixels[y * SIZE as usize + x];
            let off = (0..3).map(|c| got[c].abs_diff(rgb[c])).max().unwrap();
            assert!(
                off <= tolerance,
                "{name} ({path}): pixel ({x}, {y}) is {got:?}, Chrome draws {rgb:?}"
            );
        }
    }
}

/// The box's middle row and column, clear of its edges and of the sweep's
/// seam at 0 degrees (the centre's row, right of it).
const MIDDLE: [(usize, usize); 3] = [(50, 25), (50, 95), (15, 60)];

/// `multiply` and `screen` of a grey source over a red backdrop are W3C
/// blends: red times grey is dark red, and red screened with grey is pink.
/// Drawn source-over, both came out grey (128, 128, 128).
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_blend_modes_blend() {
    let at = |rgb| MIDDLE.map(|(x, y)| (x, y, rgb));
    assert_pixels("colr_multiply", '\u{E10D}', &at([128, 0, 0]), 1);
    assert_pixels("colr_screen", '\u{E10E}', &at([255, 128, 128]), 1);
}

/// The Porter-Duff operators were already Vello's compose modes: `clear`, and
/// `dest_out` of a box with itself, leave nothing of the glyph. Kept beside the
/// blends so the mapping of both kinds is pinned.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_compose_modes_compose() {
    let white = MIDDLE.map(|(x, y)| (x, y, [255, 255, 255]));
    assert_pixels("colr_clear", '\u{E101}', &white, 0);
    assert_pixels("colr_destout", '\u{E102}', &white, 0);
}

/// A 0 to 360 degree sweep, red to blue, turns counter-clockwise in y-up
/// font space: a quarter turn puts the top of the box at a quarter of the
/// way to blue, the bottom at three quarters, the left at half. Mirrored,
/// the top and the bottom traded places.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_sweep_turns_counter_clockwise() {
    assert_pixels(
        "colr_sweep",
        '\u{E107}',
        &[
            (50, 25, [191, 0, 64]),
            (50, 95, [64, 0, 191]),
            (15, 60, [128, 0, 127]),
        ],
        2,
    );
}

/// A bare `fill` (skrifa's call for a solid inside a composite under a clip
/// glyph) covers the clip wherever the glyph is drawn. `clip_fill` is a red
/// source over a blue backdrop, both filling `box`, under a clip box over
/// `box`. Drawn with its origin at x = 1000, the box is x 1010..1090. The
/// untransformed font-unit rectangle, x 100..900 in device pixels, missed it,
/// and the glyph drew blank.
#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn colr_fill_under_a_clip_box_follows_the_glyph() {
    const WIDTH: u32 = 1100;
    for use_cpu in [false, true] {
        let pixels = render_at("colr_clip_fill", '\u{E119}', 1000.0, WIDTH, use_cpu);
        let path = if use_cpu { "CPU shaders" } else { "GPU" };
        for (x, y) in [(1050, 60), (1015, 25), (1085, 95)] {
            let got = pixels[y * WIDTH as usize + x];
            assert_eq!(
                got,
                [255, 0, 0, 255],
                "clip_fill ({path}): pixel ({x}, {y}) is {got:?}, Chrome draws red"
            );
        }
        let outside = pixels[60 * WIDTH as usize + 1005];
        assert_eq!(
            outside,
            [255, 255, 255, 255],
            "{path}: left of the box, white"
        );
    }
}
