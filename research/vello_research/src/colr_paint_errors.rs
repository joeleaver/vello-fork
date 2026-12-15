// Copyright 2026 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! COLR glyphs whose paint graph skrifa cannot paint (rinch #3155).
//!
//! `DrawGlyphs::draw` used to `unwrap` skrifa's `ColorGlyph::paint`, so a
//! font with a cycle, a paint nested past skrifa's depth limit, or a paint
//! that does not read panicked the renderer. Fonts are untrusted input. A
//! glyph skrifa cannot paint is now drawn from its outline, as Chrome draws
//! it, and the painter never leaves a layer open.
//!
//! The fonts here are the Noto colour emoji subset with one paint
//! overwritten in memory: every `COLRv1` paint is at least three bytes long,
//! and `PaintColrGlyph` (format 11, a glyph id) is exactly three, so it fits
//! over any of them.

use peniko::kurbo::Affine;
use peniko::{Blob, Fill, FontData, color::palette};
use skrifa::instance::LocationRef;
use skrifa::raw::TableProvider;
use skrifa::raw::types::Tag;
use skrifa::{FontRef, GlyphId, MetadataProvider};

use crate::glyph_source::{GlyphSource, GlyphSources};
use crate::scene::colr::DrawColorGlyphs;
use crate::{Glyph, Scene};

const NOTO: &[u8] = include_bytes!("../../../assets/noto_color_emoji/NotoColorEmoji-Subset.ttf");

/// How a test font's paint graph is broken.
#[derive(Clone, Copy, Debug)]
enum Break {
    /// The glyph's root paint is `PaintColrGlyph` of the glyph itself.
    SelfReference,
    /// The glyph's root paint has format 0, which is no paint.
    BadFormat,
    /// The child of the glyph's first layer, a `PaintGlyph` (a clip), is
    /// `PaintColrGlyph` of the glyph itself: skrifa finds the cycle with
    /// that clip pushed.
    CycleUnderClip,
}

fn u16_at(bytes: &[u8], at: usize) -> usize {
    usize::from(u16::from_be_bytes([bytes[at], bytes[at + 1]]))
}

fn u24_at(bytes: &[u8], at: usize) -> usize {
    (usize::from(bytes[at]) << 16) | u16_at(bytes, at + 1)
}

fn u32_at(bytes: &[u8], at: usize) -> usize {
    u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

/// The Noto subset with the first `COLRv1` glyph whose root paint is
/// `PaintColrLayers` with a `PaintGlyph` first layer broken as `how`, and
/// that glyph's id.
fn broken(how: Break) -> (Vec<u8>, u32) {
    let font = FontRef::new(NOTO).unwrap();
    let colr = font
        .table_directory()
        .table_records()
        .iter()
        .find(|record| record.tag() == Tag::new(b"COLR"))
        .unwrap()
        .offset() as usize;
    let mut bytes = NOTO.to_vec();
    // COLRv1 header: baseGlyphListOffset at 14, layerListOffset at 18.
    let base_list = colr + u32_at(&bytes, colr + 14);
    let layer_list = colr + u32_at(&bytes, colr + 18);
    for record in 0..u32_at(&bytes, base_list) {
        // BaseGlyphPaintRecord: glyphID (u16), paintOffset (Offset32).
        let at = base_list + 4 + record * 6;
        let glyph = u16_at(&bytes, at);
        let root = base_list + u32_at(&bytes, at + 2);
        // PaintColrLayers: format 1, numLayers (u8), firstLayerIndex (u32).
        if bytes[root] != 1 {
            continue;
        }
        let first = u32_at(&bytes, root + 2);
        let layer = layer_list + u32_at(&bytes, layer_list + 4 + first * 4);
        // PaintGlyph: format 10, paintOffset (Offset24), glyphID (u16).
        if bytes[layer] != 10 {
            continue;
        }
        let colr_glyph = [11, (glyph >> 8) as u8, glyph as u8];
        match how {
            Break::SelfReference => bytes[root..root + 3].copy_from_slice(&colr_glyph),
            Break::BadFormat => bytes[root] = 0,
            Break::CycleUnderClip => {
                let child = layer + u24_at(&bytes, layer + 1);
                bytes[child..child + 3].copy_from_slice(&colr_glyph);
            }
        }
        return (bytes, glyph as u32);
    }
    panic!("the Noto subset has a COLRv1 glyph of layers with a PaintGlyph first layer");
}

/// Draw `glyph` of `bytes` at 64px through `DrawGlyphs::draw`.
fn draw(bytes: &[u8], glyph: u32) -> Scene {
    let data = FontData::new(Blob::new(std::sync::Arc::new(bytes.to_vec())), 0);
    let mut scene = Scene::new();
    scene
        .draw_glyphs(&data)
        .font_size(64.0)
        .brush(palette::css::BLACK)
        .draw(
            Fill::NonZero,
            [Glyph {
                id: glyph,
                x: 0.0,
                y: 0.0,
            }]
            .into_iter(),
        );
    scene
}

/// A glyph skrifa cannot paint is drawn from its outline: `GlyphSources`
/// names the outline (where the unbroken face names COLR), and `draw`
/// draws a glyph run, with no layer left open, where it used to panic.
#[test]
fn a_glyph_skrifa_cannot_paint_is_drawn_from_its_outline() {
    for how in [
        Break::SelfReference,
        Break::BadFormat,
        Break::CycleUnderClip,
    ] {
        let (bytes, glyph) = broken(how);
        let font = FontRef::new(&bytes).unwrap();
        let id = GlyphId::new(glyph);
        // skrifa finds a glyph whose root paint does not read, or reports
        // the error when it paints.
        assert!(
            font.color_glyphs()
                .get(id)
                .is_none_or(|color| color.paint(LocationRef::default(), &mut NoOp).is_err()),
            "{how:?}: skrifa cannot paint it"
        );
        let unbroken = FontRef::new(NOTO).unwrap();
        assert!(
            matches!(
                GlyphSources::new(&unbroken).get(id, 64.0),
                GlyphSource::Colr(_)
            ),
            "{how:?}: unbroken, the glyph is a COLR glyph"
        );
        assert!(
            matches!(GlyphSources::new(&font).get(id, 64.0), GlyphSource::Outline),
            "{how:?}: broken, its outline"
        );
        let scene = draw(&bytes, glyph);
        let encoding = scene.encoding();
        assert_eq!(encoding.resources.glyph_runs.len(), 1, "{how:?}");
        assert_eq!(encoding.n_open_clips, 0, "{how:?}");
    }
}

/// If a paint fails part way, the painter pops the layers it opened, so
/// that nothing drawn after the glyph lands inside its clip. `draw` sends
/// no such glyph to the painter (the test above), so the painter is driven
/// here directly with the cycle found under a clip.
#[test]
fn a_paint_error_part_way_closes_the_layers_it_opened() {
    let (bytes, glyph) = broken(Break::CycleUnderClip);
    let font = FontRef::new(&bytes).unwrap();
    let color = font.color_glyphs().get(GlyphId::new(glyph)).unwrap();
    let cpal = font.cpal().unwrap();
    let outlines = font.outline_glyphs();
    let mut scene = Scene::new();
    DrawColorGlyphs::new(
        &mut scene,
        &cpal,
        &outlines,
        Affine::IDENTITY,
        LocationRef::default(),
        (&peniko::Brush::Solid(palette::css::BLACK)).into(),
    )
    .paint(&color);
    let encoding = scene.encoding();
    // skrifa leaves the glyph's root clip box open when the error comes
    // from inside it; the painter pops it.
    assert!(encoding.max_open_clips >= 1, "a layer was opened");
    assert_eq!(encoding.n_open_clips, 0, "and none is left open");
}

/// A clip glyph with no outline clips to nothing, as Chrome clips to an
/// empty path: it pushes a clip layer, and its `pop_clip` pops that layer.
/// It used to push none, so the paint under it filled the whole clip box,
/// and its `pop_clip` popped the clip around it (or, with none open,
/// underflowed the clip depth: a panic in a debug build). skrifa reaches
/// `push_clip_glyph` only for a `PaintGlyph` whose child is not a plain
/// fill (that pair it sends as `fill_glyph`), so the painter is driven here
/// directly.
#[test]
fn a_clip_glyph_without_an_outline_clips_to_nothing() {
    use skrifa::color::ColorPainter;
    let font = FontRef::new(NOTO).unwrap();
    let cpal = font.cpal().unwrap();
    let outlines = font.outline_glyphs();
    let missing = GlyphId::new(u32::from(font.maxp().unwrap().num_glyphs()) + 1);
    assert!(outlines.get(missing).is_none());
    let mut scene = Scene::new();
    let brush = peniko::Brush::Solid(palette::css::BLACK);
    let mut painter = DrawColorGlyphs::new(
        &mut scene,
        &cpal,
        &outlines,
        Affine::IDENTITY,
        LocationRef::default(),
        (&brush).into(),
    );
    painter.push_clip_box(skrifa::raw::types::BoundingBox {
        x_min: 0.0,
        y_min: 0.0,
        x_max: 10.0,
        y_max: 10.0,
    });
    painter.push_clip_glyph(missing);
    assert_eq!(painter.open_layers, 2, "the missing glyph's clip is pushed");
    painter.pop_clip();
    assert_eq!(painter.open_layers, 1, "its pop leaves the clip box open");
    painter.pop_clip();
    assert_eq!(painter.open_layers, 0);
    let encoding = scene.encoding();
    assert_eq!(encoding.max_open_clips, 2);
    assert_eq!(encoding.n_open_clips, 0);
}

/// A painter that draws nothing, to ask skrifa whether a glyph paints.
struct NoOp;

impl skrifa::color::ColorPainter for NoOp {
    fn push_transform(&mut self, _: skrifa::color::Transform) {}
    fn pop_transform(&mut self) {}
    fn push_clip_glyph(&mut self, _: GlyphId) {}
    fn push_clip_box(&mut self, _: skrifa::raw::types::BoundingBox<f32>) {}
    fn pop_clip(&mut self) {}
    fn fill(&mut self, _: skrifa::color::Brush<'_>) {}
    fn push_layer(&mut self, _: skrifa::color::CompositeMode) {}
}
