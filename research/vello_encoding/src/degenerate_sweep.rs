// Copyright 2026 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! A sweep gradient whose start and end angles coincide, drawn as Skia
//! draws it (a fork addition, rinch #3593).
//!
//! Such a sweep has no span for its colour line to run over. Vello drew it
//! as nothing. Skia's `SkGradientShader::MakeSweep`, which Chrome draws COLR
//! sweeps with, gives it a picture instead, and so does rinch's software
//! painter:
//!
//! - **`pad`, the end angle past 0:** the first colour from 0 up to the
//!   angle, the last from it on. Skia rewrites it as the stops (0, first),
//!   (1, first), (1, last) over 0 to the end angle, and so does this.
//! - **`pad` otherwise:** the last colour everywhere.
//! - **`repeat` and `reflect`:** the colour line repeats with no length, so
//!   every point sees all of it: the line's average colour, everywhere.
//!
//! skrifa hands a COLR painter a sweep like this for `pad` only; the others
//! come from a scene that builds the gradient itself.

use peniko::color::{AlphaColor, DynamicColor, PremulColor, Srgb, palette};
use peniko::{ColorStop, Extend, InterpolationAlphaSpace};

use crate::{DrawSweepGradient, Encoding};

/// Start and end angles closer than this, in turns, coincide: Skia's
/// threshold for a degenerate sweep, 1/32768 of a degree (`MakeSweep`
/// compares the angles in degrees). Vello applied 1/32768 as turns, 360
/// times wider, so angles up to about 0.011 degrees apart took this path
/// where Skia, and rinch's software painter, draw them as a sweep.
pub(crate) const DEGENERATE_THRESHOLD: f32 = 1.0 / (360 * (1 << 15)) as f32;

impl Encoding {
    /// Encodes `gradient`, whose angles coincide, as the module docs say.
    pub(crate) fn encode_degenerate_sweep(
        &mut self,
        gradient: DrawSweepGradient,
        color_stops: impl Iterator<Item = ColorStop>,
        alpha: f32,
        extend: Extend,
        interpolation_alpha_space: InterpolationAlphaSpace,
    ) {
        let stops: Vec<ColorStop> = color_stops.collect();
        let (Some(&first), Some(&last)) = (stops.first(), stops.last()) else {
            self.encode_color(palette::css::TRANSPARENT);
            return;
        };
        match extend {
            Extend::Pad if gradient.t1 > DEGENERATE_THRESHOLD => {
                let hard_stop = [
                    ColorStop {
                        offset: 0.0,
                        ..first
                    },
                    ColorStop {
                        offset: 1.0,
                        ..first
                    },
                    ColorStop {
                        offset: 1.0,
                        ..last
                    },
                ];
                self.encode_sweep_gradient(
                    DrawSweepGradient {
                        t0: 0.0,
                        ..gradient
                    },
                    hard_stop.into_iter(),
                    alpha,
                    extend,
                    interpolation_alpha_space,
                );
            }
            Extend::Pad => self.encode_color(last.color.multiply_alpha(alpha)),
            Extend::Repeat | Extend::Reflect => {
                let average = average_color(&stops, interpolation_alpha_space);
                self.encode_color(average.multiply_alpha(alpha));
            }
        }
    }
}

/// The average colour of the colour line `stops` over 0 to 1, interpolated
/// as the ramp interpolates it (in sRGB, premultiplied or not), as Skia's
/// `average_gradient_color` works it out: each interval between two stops
/// weighs in by its length, and the first and last colours fill the line
/// before the first stop and after the last. Offsets are clamped to 0..=1
/// and made non-decreasing, as the ramp reads them.
pub(crate) fn average_color(
    stops: &[ColorStop],
    interpolation_alpha_space: InterpolationAlphaSpace,
) -> DynamicColor {
    let premultiplied = matches!(
        interpolation_alpha_space,
        InterpolationAlphaSpace::Premultiplied
    );
    let components = |stop: &ColorStop| {
        let color = stop.color.to_alpha_color::<Srgb>();
        if premultiplied {
            color.premultiply().components
        } else {
            color.components
        }
    };
    let mut sum = [0.0_f32; 4];
    let mut add = |weight: f32, c: [f32; 4]| {
        for (s, c) in sum.iter_mut().zip(c) {
            *s += weight * c;
        }
    };
    match stops {
        [] => return DynamicColor::from_alpha_color(palette::css::TRANSPARENT),
        [only] => return only.color,
        [first, .., last] => {
            let first_offset = first.offset.clamp(0.0, 1.0);
            add(first_offset, components(first));
            let mut p0 = first_offset;
            for pair in stops.windows(2) {
                let p1 = pair[1].offset.clamp(p0, 1.0);
                let (c0, c1) = (components(&pair[0]), components(&pair[1]));
                add(0.5 * (p1 - p0), c0);
                add(0.5 * (p1 - p0), c1);
                p0 = p1;
            }
            add(1.0 - p0, components(last));
        }
    }
    let color = if premultiplied {
        PremulColor::<Srgb>::new(sum).un_premultiply()
    } else {
        AlphaColor::<Srgb>::new(sum)
    };
    DynamicColor::from_alpha_color(color)
}

#[cfg(test)]
mod tests {
    use super::average_color;
    use peniko::color::{AlphaColor, DynamicColor, Srgb, palette};
    use peniko::{ColorStop, InterpolationAlphaSpace};

    fn stop(offset: f32, color: AlphaColor<Srgb>) -> ColorStop {
        ColorStop {
            offset,
            color: DynamicColor::from_alpha_color(color),
        }
    }

    fn rgba(color: DynamicColor) -> [f32; 4] {
        color.to_alpha_color::<Srgb>().components
    }

    fn close(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
    }

    /// Red to blue evenly is purple; with the first stop at 0.5, red fills
    /// the first half and the ramp the second, three quarters red.
    #[test]
    fn the_average_weighs_each_interval_by_its_length() {
        let (red, blue) = (palette::css::RED, palette::css::BLUE);
        let space = InterpolationAlphaSpace::Premultiplied;
        let even = average_color(&[stop(0.0, red), stop(1.0, blue)], space);
        assert!(close(rgba(even), [0.5, 0.0, 0.5, 1.0]), "{:?}", rgba(even));
        let late = average_color(&[stop(0.5, red), stop(1.0, blue)], space);
        assert!(
            close(rgba(late), [0.75, 0.0, 0.25, 1.0]),
            "{:?}",
            rgba(late)
        );
        let early = average_color(&[stop(0.0, red), stop(0.25, blue)], space);
        assert!(
            close(rgba(early), [0.125, 0.0, 0.875, 1.0]),
            "{:?}",
            rgba(early)
        );
    }

    /// Premultiplied, a transparent stop adds no colour, only coverage;
    /// unpremultiplied, its colour channels count as they are.
    #[test]
    fn the_average_follows_the_interpolation_alpha_space() {
        let red = palette::css::RED;
        let clear_blue = palette::css::BLUE.with_alpha(0.0);
        let stops = [stop(0.0, red), stop(1.0, clear_blue)];
        let premul = average_color(&stops, InterpolationAlphaSpace::Premultiplied);
        assert!(
            close(rgba(premul), [1.0, 0.0, 0.0, 0.5]),
            "{:?}",
            rgba(premul)
        );
        let unpremul = average_color(&stops, InterpolationAlphaSpace::Unpremultiplied);
        assert!(
            close(rgba(unpremul), [0.5, 0.0, 0.5, 0.5]),
            "{:?}",
            rgba(unpremul)
        );
    }
}
