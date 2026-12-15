// Copyright 2026 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Drawing glyphs of rinch's COLR fixture face (`assets/rinch_colr_test`)
//! for the tests that hold them to Chrome's pixels.
//!
//! A glyph is drawn at 100px, its origin at (`x`, 100), over white, into an
//! image [`SIZE`] high. At 100px a font unit is a tenth of a pixel, and the
//! glyphs' box (100, 0)-(900, 800) lands at x `x + 10 .. x + 90`, y 20..100,
//! with the baseline at y = 100: its centre, the gradients', is
//! (`x + 50`, 60). Chrome's values in the tests come from a headless
//! screenshot of the face in an `@font-face`, each glyph in a `div` with
//! `font: 100px/100px`, placed so its origin is where these draw it.

#![allow(dead_code, reason = "each test file uses a part")]

use std::sync::Arc;

use skrifa::{FontRef, MetadataProvider};
use vello::kurbo::Affine;
use vello::peniko::{Blob, Fill, FontData, color::palette};
use vello::{Glyph, Scene};
use vello_research_tests::{TestParams, render_then_debug_sync};

pub(crate) const FACE: &[u8] =
    include_bytes!("../../../../assets/rinch_colr_test/RinchColrTest.ttf");

/// The height of every image, and the width of one glyph's.
pub(crate) const SIZE: u32 = 110;

/// How a glyph is drawn: its origin's x, the transform the run is drawn
/// under, and the image's width.
#[derive(Clone, Copy)]
pub(crate) struct Placement {
    pub(crate) x: f32,
    pub(crate) transform: Affine,
    pub(crate) width: u32,
}

impl Placement {
    /// The origin at (0, 100), untransformed, in a `SIZE`-wide image.
    pub(crate) const AT_ORIGIN: Self = Self {
        x: 0.0,
        transform: Affine::IDENTITY,
        width: SIZE,
    };

    /// The origin at (`x`, 100), untransformed, in an image `width` wide.
    pub(crate) fn at(x: f32, width: u32) -> Self {
        Self {
            x,
            transform: Affine::IDENTITY,
            width,
        }
    }

    /// At the origin, under `transform`.
    pub(crate) fn transformed(transform: Affine) -> Self {
        Self {
            transform,
            ..Self::AT_ORIGIN
        }
    }
}

/// `ch` of the fixture face drawn as `place` says, on the GPU or through
/// the CPU shaders; RGBA rows `place.width` wide.
pub(crate) fn render(name: &str, ch: char, place: Placement, use_cpu: bool) -> Vec<[u8; 4]> {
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
        .transform(place.transform)
        .brush(palette::css::BLACK)
        .draw(
            Fill::NonZero,
            [Glyph {
                id: glyph.to_u32(),
                x: place.x,
                y: 100.0,
            }]
            .into_iter(),
        );
    let mut params = TestParams::new(name, place.width, SIZE);
    params.base_color = Some(palette::css::WHITE);
    params.use_cpu = use_cpu;
    let image = render_then_debug_sync(&scene, &params).unwrap();
    image.data.data().as_chunks::<4>().0.to_vec()
}

/// Each `(x, y, rgb)` pixel of `ch` drawn as `place` says, on the GPU and
/// the CPU shaders, within `tolerance` levels a channel of Chrome's.
pub(crate) fn assert_pixels_placed(
    name: &str,
    ch: char,
    place: Placement,
    expected: &[(usize, usize, [u8; 3])],
    tolerance: u8,
) {
    for use_cpu in [false, true] {
        let pixels = render(name, ch, place, use_cpu);
        let path = if use_cpu { "CPU shaders" } else { "GPU" };
        for &(x, y, rgb) in expected {
            let got = pixels[y * place.width as usize + x];
            let off = (0..3).map(|c| got[c].abs_diff(rgb[c])).max().unwrap();
            assert!(
                off <= tolerance,
                "{name} ({path}): pixel ({x}, {y}) is {got:?}, Chrome draws {rgb:?}"
            );
        }
    }
}

/// [`assert_pixels_placed`] with the origin at (0, 100), untransformed.
pub(crate) fn assert_pixels(
    name: &str,
    ch: char,
    expected: &[(usize, usize, [u8; 3])],
    tolerance: u8,
) {
    assert_pixels_placed(name, ch, Placement::AT_ORIGIN, expected, tolerance);
}
