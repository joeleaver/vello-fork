// Copyright 2022 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! [`DrawColorGlyphs`], which paints a COLR glyph's paint graph into a
//! [`Scene`] for [`DrawGlyphs`](super::DrawGlyphs).

use super::Scene;
use peniko::{
    BlendMode, Brush, BrushRef, ColorStop, ColorStops, ColorStopsSource, Compose, Extend, Fill,
    Gradient, Mix,
    color::{AlphaColor, DynamicColor, Srgb, palette},
    kurbo::{Affine, BezPath, Point, Rect},
};
use skrifa::{
    GlyphId, OutlineGlyphCollection,
    color::{ColorPainter, CompositeMode},
    instance::LocationRef,
    outline::{DrawSettings, OutlinePen},
    prelude::Size,
    raw::tables::cpal::Cpal,
};
use vello_encoding::Transform;

const BOUND: f64 = 100_000.;
// Hack: If we don't have a clip box, we guess a rectangle (in font units,
// past any coordinate a glyph can have) we hope is big enough
const DEFAULT_CLIP_RECT: Rect = Rect::new(-BOUND, -BOUND, BOUND, BOUND);

/// An adapter from [`Scene`] to [`ColorPainter`].
pub(crate) struct DrawColorGlyphs<'a> {
    scene: &'a mut Scene,
    transform_stack: Vec<Transform>,
    cpal: &'a Cpal<'a>,
    outlines: &'a OutlineGlyphCollection<'a>,
    /// The area a `fill` covers and a blend layer bounds, in device space:
    /// the bounding box of the outermost clip box under the transform it was
    /// pushed with, else [`default_clip_box`](Self::default_clip_box). The
    /// clip layers pushed around a fill do the clipping; this only has to
    /// cover them. It was kept in font units and filled untransformed (rinch
    /// #3153), so a fill under a clip box landed on the rectangle's font-unit
    /// numbers in device pixels, and away from the origin missed the glyph.
    clip_box: Rect,
    /// [`DEFAULT_CLIP_RECT`] under the glyph's own transform, in device
    /// space: the area of a glyph with no clip box, wherever it is drawn.
    default_clip_box: Rect,
    clip_depth: u32,
    /// The clip and blend layers pushed and not yet popped.
    pub(crate) open_layers: u32,
    location: LocationRef<'a>,
    foreground_brush: BrushRef<'a>,
}

impl<'a> DrawColorGlyphs<'a> {
    /// A painter into `scene`, under `transform`, with `cpal`'s colours,
    /// the face's `outlines` for clip and fill glyphs, at `location`, and
    /// `foreground_brush` for the text colour.
    pub(crate) fn new(
        scene: &'a mut Scene,
        cpal: &'a Cpal<'a>,
        outlines: &'a OutlineGlyphCollection<'a>,
        transform: Affine,
        location: LocationRef<'a>,
        foreground_brush: BrushRef<'a>,
    ) -> Self {
        let default_clip_box = transform.transform_rect_bbox(DEFAULT_CLIP_RECT);
        Self {
            scene,
            transform_stack: vec![Transform::from_kurbo(&transform)],
            cpal,
            outlines,
            clip_box: default_clip_box,
            default_clip_box,
            clip_depth: 0,
            open_layers: 0,
            location,
            foreground_brush,
        }
    }

    /// Paint `colr` into the scene. `GlyphSources::get` names COLR only for
    /// a glyph skrifa paints without an error, so an error here is not
    /// expected; if one comes, the traversal stopped part way, and the
    /// layers it left open are popped so that what follows in the scene is
    /// not drawn inside them. What it drew before the error stays (#3155:
    /// this used to unwrap, and a broken font panicked the renderer).
    pub(crate) fn paint(&mut self, colr: &skrifa::color::ColorGlyph<'_>) {
        let location = self.location;
        if let Err(error) = colr.paint(location, self) {
            log::warn!("Color Glyph (emoji) rendering: paint failed: {error}");
            for _ in 0..self.open_layers {
                self.scene.pop_layer();
            }
            self.open_layers = 0;
        }
    }
}

impl ColorPainter for DrawColorGlyphs<'_> {
    fn push_transform(&mut self, transform: skrifa::color::Transform) {
        let transform = conv_skrifa_transform(transform);
        let prior_transform = self.last_transform();
        self.transform_stack.push(prior_transform * transform);
    }

    fn pop_transform(&mut self) {
        self.transform_stack.pop();
    }

    fn push_clip_glyph(&mut self, glyph_id: GlyphId) {
        // A clip glyph with no outline, or one that does not draw, clips to
        // nothing, as Chrome clips to an empty path: the paint under it
        // draws nothing, and the `pop_clip` skrifa sends for it pops this
        // layer. (It used to push no layer, so its fill covered the whole
        // clip box and its `pop_clip` popped the clip around it.)
        let mut path = BezPathOutline(BezPath::new());
        match self.outlines.get(glyph_id) {
            Some(outline) => {
                let draw_settings = DrawSettings::unhinted(Size::unscaled(), self.location);
                if outline.draw(draw_settings, &mut path).is_err() {
                    path.0 = BezPath::new();
                }
            }
            None => {
                log::warn!("Color Glyph (emoji) rendering: Color Glyph references missing outline");
            }
        }
        self.clip_depth += 1;
        self.open_layers += 1;
        self.scene
            .push_clip_layer(Fill::NonZero, self.last_transform().to_kurbo(), &path.0);
    }

    fn push_clip_box(&mut self, clip_box: skrifa::raw::types::BoundingBox<f32>) {
        let clip_box = Rect::new(
            clip_box.x_min.into(),
            clip_box.y_min.into(),
            clip_box.x_max.into(),
            clip_box.y_max.into(),
        );
        if self.clip_depth == 0 {
            self.clip_box = self
                .last_transform()
                .to_kurbo()
                .transform_rect_bbox(clip_box);
        }
        self.clip_depth += 1;
        self.open_layers += 1;
        self.scene
            .push_clip_layer(Fill::NonZero, self.last_transform().to_kurbo(), &clip_box);
    }

    fn pop_clip(&mut self) {
        self.scene.pop_layer();
        self.open_layers = self.open_layers.saturating_sub(1);
        self.clip_depth -= 1;
        if self.clip_depth == 0 {
            self.clip_box = self.default_clip_box;
        }
    }

    fn fill(&mut self, brush: skrifa::color::Brush<'_>) {
        let brush = conv_brush(brush, self.cpal, self.foreground_brush);
        self.scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            &brush.brush,
            Some(self.last_transform().to_kurbo() * brush.transform),
            &self.clip_box,
        );
    }

    fn push_layer(&mut self, composite: CompositeMode) {
        let blend = blend_mode(composite);
        self.open_layers += 1;
        self.scene
            .push_layer(Fill::NonZero, blend, 1.0, Affine::IDENTITY, &self.clip_box);
    }

    fn pop_layer(&mut self) {
        self.scene.pop_layer();
        self.open_layers = self.open_layers.saturating_sub(1);
    }

    fn fill_glyph(
        &mut self,
        glyph_id: GlyphId,
        brush_transform: Option<skrifa::color::Transform>,
        brush: skrifa::color::Brush<'_>,
    ) {
        let Some(outline) = self.outlines.get(glyph_id) else {
            log::warn!("Color Glyph (emoji) rendering: Color Glyph references missing outline");
            return;
        };

        let mut path = BezPathOutline(BezPath::new());
        let draw_settings = DrawSettings::unhinted(Size::unscaled(), self.location);

        let Ok(_) = outline.draw(draw_settings, &mut path) else {
            return;
        };

        let transform = self.last_transform();
        let brush = conv_brush(brush, self.cpal, self.foreground_brush);
        let brush_transform = brush_transform
            .map(|it| conv_skrifa_transform(it).to_kurbo())
            .unwrap_or(Affine::IDENTITY)
            * brush.transform;
        self.scene.fill(
            Fill::NonZero,
            transform.to_kurbo(),
            &brush.brush,
            Some(brush_transform),
            &path.0,
        );
    }
}

struct BezPathOutline(BezPath);

impl OutlinePen for BezPathOutline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(Point::new(x.into(), y.into()));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(Point::new(x.into(), y.into()));
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.0.quad_to(
            Point::new(cx0.into(), cy0.into()),
            Point::new(x.into(), y.into()),
        );
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.0.curve_to(
            Point::new(cx0.into(), cy0.into()),
            Point::new(cx1.into(), cy1.into()),
            Point::new(x.into(), y.into()),
        );
    }

    fn close(&mut self) {
        self.0.close_path();
    }
}

impl DrawColorGlyphs<'_> {
    fn last_transform(&self) -> Transform {
        self.transform_stack
            .last()
            .copied()
            .unwrap_or(Transform::IDENTITY)
    }
}

fn conv_skrifa_transform(transform: skrifa::color::Transform) -> Transform {
    Transform {
        matrix: [transform.xx, transform.yx, transform.xy, transform.yy],
        translation: [transform.dx, transform.dy],
    }
}

/// The Vello blend mode of a COLR composite mode. The Porter-Duff operators
/// are Vello's [`Compose`] modes and the W3C separable and non-separable
/// blends its [`Mix`] modes (composited source-over, as the COLR spec
/// defines them), one for one. Until rinch #3153 every blend fell through to
/// plain source-over, so `multiply` or `screen` drew the source over the
/// backdrop. A mode this skrifa does not know is source-over, as the
/// software painter reads it.
fn blend_mode(composite: CompositeMode) -> BlendMode {
    let compose = |compose| BlendMode::new(Mix::Normal, compose);
    let mix = |mix| BlendMode::new(mix, Compose::SrcOver);
    match composite {
        CompositeMode::Clear => compose(Compose::Clear),
        CompositeMode::Src => compose(Compose::Copy),
        CompositeMode::Dest => compose(Compose::Dest),
        CompositeMode::SrcOver => compose(Compose::SrcOver),
        CompositeMode::DestOver => compose(Compose::DestOver),
        CompositeMode::SrcIn => compose(Compose::SrcIn),
        CompositeMode::DestIn => compose(Compose::DestIn),
        CompositeMode::SrcOut => compose(Compose::SrcOut),
        CompositeMode::DestOut => compose(Compose::DestOut),
        CompositeMode::SrcAtop => compose(Compose::SrcAtop),
        CompositeMode::DestAtop => compose(Compose::DestAtop),
        CompositeMode::Xor => compose(Compose::Xor),
        CompositeMode::Plus => compose(Compose::Plus),
        CompositeMode::Screen => mix(Mix::Screen),
        CompositeMode::Overlay => mix(Mix::Overlay),
        CompositeMode::Darken => mix(Mix::Darken),
        CompositeMode::Lighten => mix(Mix::Lighten),
        CompositeMode::ColorDodge => mix(Mix::ColorDodge),
        CompositeMode::ColorBurn => mix(Mix::ColorBurn),
        CompositeMode::HardLight => mix(Mix::HardLight),
        CompositeMode::SoftLight => mix(Mix::SoftLight),
        CompositeMode::Difference => mix(Mix::Difference),
        CompositeMode::Exclusion => mix(Mix::Exclusion),
        CompositeMode::Multiply => mix(Mix::Multiply),
        CompositeMode::HslHue => mix(Mix::Hue),
        CompositeMode::HslSaturation => mix(Mix::Saturation),
        CompositeMode::HslColor => mix(Mix::Color),
        CompositeMode::HslLuminosity => mix(Mix::Luminosity),
        CompositeMode::Unknown => compose(Compose::SrcOver),
    }
}

/// A COLR brush as Vello draws it: the brush, and the transform from the
/// space it is defined in to the paint's (font units, y up).
struct ColrBrush {
    brush: Brush,
    transform: Affine,
}

impl From<Brush> for ColrBrush {
    fn from(brush: Brush) -> Self {
        Self {
            brush,
            transform: Affine::IDENTITY,
        }
    }
}

fn conv_brush(
    brush: skrifa::color::Brush<'_>,
    cpal: &Cpal<'_>,
    foreground_brush: BrushRef<'_>,
) -> ColrBrush {
    match brush {
        skrifa::color::Brush::Solid {
            palette_index,
            alpha,
        } => color_index(cpal, palette_index)
            .map(|it| Brush::Solid(it.multiply_alpha(alpha)))
            .unwrap_or(foreground_brush.to_owned().multiply_alpha(alpha))
            .into(),

        skrifa::color::Brush::LinearGradient {
            p0,
            p1,
            color_stops,
            extend,
        } => Brush::Gradient(
            Gradient::new_linear(conv_point(p0), conv_point(p1))
                .with_extend(conv_extend(extend))
                .with_stops(ColorStopsConverter(color_stops, cpal, foreground_brush)),
        )
        .into(),
        skrifa::color::Brush::RadialGradient {
            c0,
            r0,
            c1,
            r1,
            color_stops,
            extend,
        } => Brush::Gradient(
            Gradient::new_two_point_radial(conv_point(c0), r0, conv_point(c1), r1)
                .with_extend(conv_extend(extend))
                .with_stops(ColorStopsConverter(color_stops, cpal, foreground_brush)),
        )
        .into(),
        skrifa::color::Brush::SweepGradient {
            c0,
            start_angle,
            end_angle,
            color_stops,
            extend,
        } => ColrBrush {
            // COLR measures a sweep's angles counter-clockwise in its y-up
            // space, and skrifa hands them over turned clockwise (it reverses
            // angles and stops for Skia's shader, which draws in the y-down
            // space a glyph's y flip gives). Vello's sweep turns from +x
            // towards +y of the space it is given, counter-clockwise in font
            // units, so drawn there it came out mirrored about the centre's
            // horizontal (rinch #3153). The gradient is defined in font units
            // mirrored in y, and its transform mirrors it back.
            brush: Brush::Gradient(
                Gradient::new_sweep(
                    Point::new(c0.x.into(), -f64::from(c0.y)),
                    start_angle.to_radians(),
                    end_angle.to_radians(),
                )
                .with_extend(conv_extend(extend))
                .with_stops(ColorStopsConverter(
                    color_stops,
                    cpal,
                    foreground_brush,
                )),
            ),
            transform: Affine::FLIP_Y,
        },
    }
}

// The OpenType color palette is defined to be using the sRGB color space.
// <https://learn.microsoft.com/en-us/typography/opentype/spec/cpal#palette-entries-and-color-records>
fn color_index(cpal: &'_ Cpal<'_>, palette_index: u16) -> Option<AlphaColor<Srgb>> {
    // The "application determined" foreground color should be used
    // This will be handled by the caller
    if palette_index == 0xFFFF {
        return None;
    }
    let actual_colors = cpal.color_records_array().unwrap().unwrap();
    // TODO: Error reporting in the `None` case
    let color = actual_colors.get(usize::from(palette_index))?;
    Some(AlphaColor::<Srgb>::from_rgba8(
        color.red,
        color.green,
        color.blue,
        color.alpha,
    ))
}

fn conv_point(point: skrifa::raw::types::Point<f32>) -> Point {
    Point::new(point.x.into(), point.y.into())
}

fn conv_extend(extend: skrifa::color::Extend) -> Extend {
    match extend {
        skrifa::color::Extend::Pad => Extend::Pad,
        skrifa::color::Extend::Repeat => Extend::Repeat,
        skrifa::color::Extend::Reflect => Extend::Reflect,
        // TODO: Error reporting on unknown variant?
        _ => Extend::Pad,
    }
}

struct ColorStopsConverter<'a>(&'a [skrifa::color::ColorStop], &'a Cpal<'a>, BrushRef<'a>);

impl ColorStopsSource for ColorStopsConverter<'_> {
    fn collect_stops(self, stops: &mut ColorStops) {
        for item in self.0 {
            let color = color_index(self.1, item.palette_index);
            let color = match color {
                Some(color) => color,
                // If we should use the "application defined fallback color",
                // then *try* and determine that from the existing brush
                None => match self.2 {
                    BrushRef::Solid(c) => c,
                    // TODO: Report a warning? if either of these cases are reached
                    // In theory, it's possible to have a gradient containing images and other gradients
                    // but implementing that just for this case isn't worthwhile
                    BrushRef::Gradient(grad) => grad
                        .stops
                        .first()
                        .map(|it| it.color.to_alpha_color::<Srgb>())
                        .unwrap_or(palette::css::TRANSPARENT),
                    BrushRef::Image(_) => palette::css::BLACK,
                },
            };
            let color = color.multiply_alpha(item.alpha);
            stops.push(ColorStop {
                color: DynamicColor::from_alpha_color(color),
                offset: item.offset,
            });
        }
    }
}
