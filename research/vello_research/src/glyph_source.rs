// Copyright 2022 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! What [`DrawGlyphs::draw`](crate::DrawGlyphs::draw) draws each glyph from:
//! its COLR paint, an embedded bitmap, or its outline.
//!
//! The choice and the decoding of a bitmap are public so that a caller can
//! ask what a glyph will look like without drawing it (rinch's
//! `inkless_chars`, which reports characters a face draws with no ink, asks
//! exactly this). `draw` itself goes through [`GlyphSources::get`] and
//! [`bitmap_image`], so the answer is the drawing's own.

use std::io::Cursor;
use std::sync::Arc;

use peniko::{Blob, ImageData};
use png::{BitDepth, ColorType, Transformations};
use skrifa::bitmap::{self, BitmapGlyph, BitmapStrikes};
use skrifa::color::{
    Brush, ColorGlyph, ColorGlyphCollection, ColorPainter, CompositeMode, Transform,
};
use skrifa::instance::LocationRef;
use skrifa::prelude::Size;
use skrifa::raw::TableProvider;
use skrifa::raw::types::BoundingBox;
use skrifa::{FontRef, GlyphId, MetadataProvider};

/// The source one glyph is drawn from.
pub enum GlyphSource<'a> {
    /// The glyph's outline, filled with the run's brush and style.
    Outline,
    /// A COLR glyph (v1 if the face has a v1 record for it, else v0),
    /// painted through skrifa's `ColorPainter` with the run's brush as the
    /// foreground colour. Only a glyph whose paint graph skrifa traverses
    /// without an error: see [`GlyphSources::get`].
    Colr(ColorGlyph<'a>),
    /// An embedded bitmap (`sbix`, `CBDT` or `EBDT`), drawn as the image
    /// [`bitmap_image`] makes of it.
    Bitmap(BitmapGlyph<'a>),
}

/// The glyph sources of one face, as [`DrawGlyphs::draw`](crate::DrawGlyphs::draw)
/// chooses among them.
#[derive(Clone)]
pub struct GlyphSources<'a> {
    colors: ColorGlyphCollection<'a>,
    bitmaps: BitmapStrikes<'a>,
    /// The face has `COLR` and the `CPAL` its glyphs are painted from.
    colr: bool,
    per_glyph: bool,
}

impl<'a> GlyphSources<'a> {
    /// The sources of `font`'s glyphs.
    pub fn new(font: &FontRef<'a>) -> Self {
        let bitmaps = font.bitmap_strikes();
        let colr = font.colr().is_ok() && font.cpal().is_ok();
        Self {
            // COLR and bitmap glyphs are placed in font units: without a
            // `head` (no units per em) every glyph is drawn as its outline.
            per_glyph: font.head().is_ok() && (colr || !bitmaps.is_empty()),
            colr,
            colors: font.color_glyphs(),
            bitmaps,
        }
    }

    /// Whether any glyph of the face can be drawn from something other than
    /// its outline: the face has `COLR` and `CPAL`, or bitmap strikes. A run
    /// in a face without either is drawn as outlines without asking
    /// [`Self::get`] per glyph.
    pub fn has_color(&self) -> bool {
        self.per_glyph
    }

    /// What `glyph` is drawn from in a run of `font_size` (the run's own
    /// font size, before its transform): its COLR glyph, else the bitmap of
    /// the strike `BitmapStrikes::glyph_for_size` picks for that size, else
    /// its outline.
    ///
    /// A COLR glyph counts only in a face with `CPAL`, and only if skrifa
    /// paints it without an error. A paint graph with a cycle, nested past
    /// skrifa's depth limit, or with an offset or format that does not read
    /// is not a colour glyph: it falls through to the bitmap, then the
    /// outline. In a face without bitmaps that is Chrome's fallback, the
    /// outline glyph (which draws nothing where the glyph has none). Those errors come from the
    /// table's structure, never from the variation location (skrifa applies
    /// a delta it cannot read as zero), so the check paints at the default
    /// location and holds for every instance.
    pub fn get(&self, glyph: GlyphId, font_size: f32) -> GlyphSource<'a> {
        if !self.per_glyph {
            return GlyphSource::Outline;
        }
        if self.colr
            && let Some(color) = self.colors.get(glyph)
            && paints(&color)
        {
            return GlyphSource::Colr(color);
        }
        match self.bitmaps.glyph_for_size(Size::new(font_size), glyph) {
            Some(bitmap) => GlyphSource::Bitmap(bitmap),
            None => GlyphSource::Outline,
        }
    }
}

/// Whether skrifa paints `color` to the end without an error. The
/// traversal calls a painter that records nothing.
fn paints(color: &ColorGlyph<'_>) -> bool {
    color.paint(LocationRef::default(), &mut NoPainter).is_ok()
}

/// A `ColorPainter` that draws nothing, for [`paints`].
struct NoPainter;

impl ColorPainter for NoPainter {
    fn push_transform(&mut self, _: Transform) {}
    fn pop_transform(&mut self) {}
    fn push_clip_glyph(&mut self, _: GlyphId) {}
    fn push_clip_box(&mut self, _: BoundingBox<f32>) {}
    fn pop_clip(&mut self) {}
    fn fill(&mut self, _: Brush<'_>) {}
    fn push_layer(&mut self, _: CompositeMode) {}
}

/// The image a bitmap glyph is drawn as: straight-alpha RGBA8 at the
/// bitmap's own size. `None` (logged) where the glyph is not drawn at all: a
/// BGRA bitmap of the wrong length, a PNG that does not decode to 8-bit RGBA
/// at the bitmap's size, a mask of an unsupported depth or not bit-aligned.
pub fn bitmap_image(bitmap: &BitmapGlyph<'_>) -> Option<ImageData> {
    match &bitmap.data {
        bitmap::BitmapData::Bgra(data) => {
            if bitmap.width * bitmap.height * 4 != u32::try_from(data.len()).unwrap() {
                // TODO: Error once?
                log::error!("Invalid font");
                return None;
            }
            let data: Box<[u8]> = data
                .chunks_exact(4)
                .flat_map(|bytes| {
                    let [b, g, r, a] = bytes.try_into().unwrap();
                    [r, g, b, a]
                })
                .collect();
            Some(ImageData {
                // TODO: The design of the Blob type forces the double boxing
                data: Blob::new(Arc::new(data)),
                // TODO: Use bgra8 to not transpose once it's supported.
                format: peniko::ImageFormat::Rgba8,
                // TODO: Use AlphaPremultiplied once it's supported
                alpha_type: peniko::ImageAlphaType::Alpha,
                width: bitmap.width,
                height: bitmap.height,
            })
        }
        bitmap::BitmapData::Png(data) => {
            let mut decoder = png::Decoder::new(Cursor::new(data));
            decoder.set_transformations(Transformations::ALPHA | Transformations::STRIP_16);
            let Ok(mut reader) = decoder.read_info() else {
                log::error!("Invalid PNG in font");
                return None;
            };

            if reader.output_color_type() != (ColorType::Rgba, BitDepth::Eight) {
                log::error!("Unsupported `output_color_type`");
                return None;
            }
            let mut buf =
                vec![0; reader.output_buffer_size().unwrap_or_default()].into_boxed_slice();

            // A frame that does not decode is a glyph not drawn, as a header
            // that does not decode is (it used to panic).
            let Ok(info) = reader.next_frame(&mut buf) else {
                log::error!("Invalid PNG in font");
                return None;
            };
            if info.width != bitmap.width || info.height != bitmap.height {
                log::error!("Unexpected width and height");
                return None;
            }
            Some(ImageData {
                // TODO: The design of the Blob type forces the double boxing
                data: Blob::new(Arc::new(buf)),
                format: peniko::ImageFormat::Rgba8,
                alpha_type: peniko::ImageAlphaType::Alpha,
                width: bitmap.width,
                height: bitmap.height,
            })
        }
        bitmap::BitmapData::Mask(mask) => {
            // TODO: Is this code worth having?
            let Some(masks) = bitmap_masks(mask.bpp) else {
                // TODO: Error once?
                log::warn!("Invalid bpp in bitmap glyph");
                return None;
            };

            if !mask.is_packed {
                // TODO: Error once?
                log::warn!("Unpacked mask data in font not yet supported");
                // TODO: How do we get the font name here?
                return None;
            }
            let alphas = mask.data.iter().flat_map(|it| {
                masks
                    .iter()
                    .map(move |mask| (it & mask.mask) >> mask.right_shift)
            });
            let data: Box<[u8]> = alphas
                .flat_map(|alpha| [u8::MAX, u8::MAX, u8::MAX, alpha])
                .collect();

            Some(ImageData {
                // TODO: The design of the Blob type forces the double boxing
                data: Blob::new(Arc::new(data)),
                format: peniko::ImageFormat::Rgba8,
                alpha_type: peniko::ImageAlphaType::Alpha,
                width: bitmap.width,
                height: bitmap.height,
            })
        }
    }
}

struct BitmapMask {
    mask: u8,
    right_shift: u8,
}

fn bitmap_masks(bpp: u8) -> Option<&'static [BitmapMask]> {
    const fn m(mask: u8, right_shift: u8) -> BitmapMask {
        BitmapMask { mask, right_shift }
    }
    const fn byte(value: u8) -> BitmapMask {
        BitmapMask {
            mask: 1 << value,
            right_shift: value,
        }
    }
    match bpp {
        1 => {
            const BPP_1_MASK: &[BitmapMask] = &[
                byte(0),
                byte(1),
                byte(2),
                byte(3),
                byte(4),
                byte(5),
                byte(6),
                byte(7),
            ];
            Some(BPP_1_MASK)
        }

        2 => {
            const BPP_2_MASK: &[BitmapMask] = {
                &[
                    m(0b0000_0011, 0),
                    m(0b0000_1100, 2),
                    m(0b0011_0000, 4),
                    m(0b1100_0000, 6),
                ]
            };
            Some(BPP_2_MASK)
        }
        4 => {
            const BPP_4_MASK: &[BitmapMask] = &[m(0b0000_1111, 0), m(0b1111_0000, 4)];
            Some(BPP_4_MASK)
        }
        8 => {
            const BPP_8_MASK: &[BitmapMask] = &[m(u8::MAX, 0)];
            Some(BPP_8_MASK)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{GlyphSource, GlyphSources};
    use crate::Scene;
    use peniko::{Blob, Fill, FontData, color::palette};
    use skrifa::raw::TableProvider;
    use skrifa::{FontRef, GlyphId};

    const FONTS: [&[u8]; 4] = [
        include_bytes!("../../../assets/roboto/Roboto-Regular.ttf"),
        include_bytes!("../../../assets/noto_color_emoji/NotoColorEmoji-Subset.ttf"),
        include_bytes!("../../../assets/noto_color_emoji/NotoColorEmoji-CBTF-Subset.ttf"),
        include_bytes!("../../../assets/sbix/sbix.ttf"),
    ];

    /// `DrawGlyphs::draw` draws each glyph from the source `GlyphSources::get`
    /// names: an outline glyph as a glyph run, a COLR or bitmap glyph as fills
    /// or an image, never as a glyph run. If `draw` stopped asking
    /// `GlyphSources`, a caller that predicts a glyph's look through it would
    /// be told something `draw` does not do.
    #[test]
    fn draw_takes_each_glyph_from_the_source_get_names() {
        let mut kinds = [0_usize; 3];
        for bytes in FONTS {
            let font = FontRef::new(bytes).unwrap();
            let sources = GlyphSources::new(&font);
            let data = FontData::new(Blob::new(std::sync::Arc::new(bytes)), 0);
            let count = font.maxp().unwrap().num_glyphs().min(300);
            for size in [12.0_f32, 64.0, 200.0] {
                for id in 0..u32::from(count) {
                    let source = sources.get(GlyphId::new(id), size);
                    let mut scene = Scene::new();
                    scene
                        .draw_glyphs(&data)
                        .font_size(size)
                        .brush(palette::css::BLACK)
                        .draw(
                            Fill::NonZero,
                            [crate::Glyph { id, x: 0.0, y: 0.0 }].into_iter(),
                        );
                    let runs = scene.encoding().resources.glyph_runs.len();
                    let outline = matches!(source, GlyphSource::Outline);
                    assert_eq!(runs, usize::from(outline), "glyph {id} at {size}px");
                    kinds[match source {
                        GlyphSource::Outline => 0,
                        GlyphSource::Colr(_) => 1,
                        GlyphSource::Bitmap(_) => 2,
                    }] += 1;
                }
            }
        }
        assert!(
            kinds.iter().all(|n| *n > 0),
            "every source drawn: {kinds:?}"
        );
    }
}
