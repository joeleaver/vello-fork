// Copyright 2022 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashMap;
use std::hash::Hash;
use std::hash::Hasher;

use peniko::color::cache_key::{BitEq, BitHash, CacheKey};
use peniko::color::{HueDirection, Srgb};
use peniko::{ColorStop, ColorStops, InterpolationAlphaSpace};

const N_SAMPLES: usize = 512;
const RETAINED_COUNT: usize = 64;

/// Data and dimensions for a set of resolved gradient ramps.
#[derive(Copy, Clone, Debug, Default)]
pub struct Ramps<'a> {
    pub data: &'a [u32],
    pub width: u32,
    pub height: u32,
}

/// Cache key for gradient color ramps based on color-affecting properties.
#[derive(Debug, Clone)]
struct GradientCacheKey {
    /// The color stops (offsets + colors).
    pub stops: ColorStops,
    /// Interpolation alpha space.
    pub interpolation_alpha_space: InterpolationAlphaSpace,
}

impl BitHash for GradientCacheKey {
    fn bit_hash<H: Hasher>(&self, state: &mut H) {
        self.stops.bit_hash(state);
        core::mem::discriminant(&self.interpolation_alpha_space).hash(state);
    }
}

impl BitEq for GradientCacheKey {
    fn bit_eq(&self, other: &Self) -> bool {
        self.stops.bit_eq(&other.stops)
            && self.interpolation_alpha_space == other.interpolation_alpha_space
    }
}

#[derive(Default)]
pub(crate) struct RampCache {
    epoch: u64,
    map: HashMap<CacheKey<GradientCacheKey>, (u32, u64)>,
    data: Vec<u32>,
}

impl RampCache {
    pub(crate) fn maintain(&mut self) {
        self.epoch += 1;
        if self.map.len() > RETAINED_COUNT {
            self.map
                .retain(|_key, value| value.0 < RETAINED_COUNT as u32);
            self.data.truncate(RETAINED_COUNT * N_SAMPLES);
        }
    }

    pub(crate) fn add(
        &mut self,
        interpolation_alpha_space: InterpolationAlphaSpace,
        stops: &[ColorStop],
    ) -> u32 {
        let key = CacheKey(GradientCacheKey {
            stops: stops.into(),
            interpolation_alpha_space,
        });
        if let Some(entry) = self.map.get_mut(&key) {
            entry.1 = self.epoch;
            entry.0
        } else if self.map.len() < RETAINED_COUNT {
            let id = (self.data.len() / N_SAMPLES) as u32;
            self.data
                .extend(make_ramp(stops, interpolation_alpha_space));
            self.map.insert(key, (id, self.epoch));
            id
        } else {
            let mut reuse = None;
            for (stops, (id, epoch)) in &self.map {
                if *epoch + 2 < self.epoch {
                    reuse = Some((stops.to_owned(), *id));
                    break;
                }
            }
            if let Some((old_stops, id)) = reuse {
                self.map.remove(&old_stops);
                let start = id as usize * N_SAMPLES;
                for (dst, src) in self.data[start..start + N_SAMPLES]
                    .iter_mut()
                    .zip(make_ramp(stops, interpolation_alpha_space))
                {
                    *dst = src;
                }
                self.map.insert(key, (id, self.epoch));
                id
            } else {
                let id = (self.data.len() / N_SAMPLES) as u32;
                self.data
                    .extend(make_ramp(stops, interpolation_alpha_space));
                self.map.insert(key, (id, self.epoch));
                id
            }
        }
    }

    pub(crate) fn ramps(&self) -> Ramps<'_> {
        Ramps {
            data: &self.data,
            width: N_SAMPLES as u32,
            height: (self.data.len() / N_SAMPLES) as u32,
        }
    }
}

fn make_ramp(
    stops: &[ColorStop],
    interpolation_alpha_space: InterpolationAlphaSpace,
) -> impl Iterator<Item = u32> + '_ {
    let mut last_u = 0.0;
    let mut last_c = stops[0].color.to_alpha_color::<Srgb>();
    let mut this_u = last_u;
    let mut this_c = last_c;
    let mut j = 0;
    (0..N_SAMPLES).map(move |i| {
        let u = (i as f32) / (N_SAMPLES - 1) as f32;
        // The last sample is the colour at the end of the line and past it,
        // where `pad` reads: the colour of the last stop, as in Skia and
        // CSS, also where several stops end the line together (a hard stop
        // at 1, which the degenerate sweep in `encoding.rs` draws with). So
        // there it moves on through every stop at its offset, not only past
        // the stops before it.
        let last_sample = i == N_SAMPLES - 1;
        while u > this_u || (last_sample && stops.get(j + 1).is_some_and(|s| s.offset <= u)) {
            last_u = this_u;
            last_c = this_c;
            if let Some(s) = stops.get(j + 1) {
                this_u = s.offset;
                this_c = s.color.to_alpha_color::<Srgb>();
                j += 1;
            } else {
                break;
            }
        }
        let du = this_u - last_u;
        let c = if du < 1e-9 {
            this_c
        } else {
            let t = (u - last_u) / du;
            match interpolation_alpha_space {
                InterpolationAlphaSpace::Premultiplied => {
                    last_c.lerp(this_c, t, HueDirection::default())
                }
                InterpolationAlphaSpace::Unpremultiplied => last_c + (this_c - last_c) * t,
            }
        };
        c.premultiply().to_rgba8().to_u32()
    })
}

#[cfg(test)]
mod tests {
    use super::{N_SAMPLES, make_ramp};
    use peniko::color::{AlphaColor, DynamicColor, Srgb, palette};
    use peniko::{ColorStop, InterpolationAlphaSpace};

    fn stop(offset: f32, color: AlphaColor<Srgb>) -> ColorStop {
        ColorStop {
            offset,
            color: DynamicColor::from_alpha_color(color),
        }
    }

    fn texel(color: AlphaColor<Srgb>) -> u32 {
        color.premultiply().to_rgba8().to_u32()
    }

    /// Stops that end the line together, a hard stop at 1: the last
    /// sample, which `pad` reads at the end of the line and past it, is the
    /// last stop's colour, and the one before it still the stop before. It
    /// was the first of the stops at 1 (red), so a padded line ending in a
    /// hard stop never drew its last colour.
    #[test]
    fn a_hard_stop_at_the_end_pads_with_the_last_colour() {
        let (red, blue) = (palette::css::RED, palette::css::BLUE);
        for space in [
            InterpolationAlphaSpace::Premultiplied,
            InterpolationAlphaSpace::Unpremultiplied,
        ] {
            let stops = [stop(0.0, red), stop(1.0, red), stop(1.0, blue)];
            let ramp: Vec<u32> = make_ramp(&stops, space).collect();
            assert_eq!(ramp.len(), N_SAMPLES);
            assert_eq!(
                ramp[N_SAMPLES - 1],
                texel(blue),
                "{space:?}: the last sample"
            );
            assert_eq!(ramp[N_SAMPLES - 2], texel(red), "{space:?}: the one before");
            assert_eq!(ramp[0], texel(red), "{space:?}: the first");
        }
    }

    /// A line whose last stop is alone at 1 ends on that stop's colour, as
    /// before; and one whose last stop is short of 1 pads with it.
    #[test]
    fn a_single_last_stop_still_ends_the_line() {
        let (red, blue) = (palette::css::RED, palette::css::BLUE);
        let space = InterpolationAlphaSpace::Premultiplied;
        let ramp: Vec<u32> = make_ramp(&[stop(0.0, red), stop(1.0, blue)], space).collect();
        assert_eq!(ramp[N_SAMPLES - 1], texel(blue));
        let ramp: Vec<u32> = make_ramp(&[stop(0.0, red), stop(0.5, blue)], space).collect();
        assert_eq!(ramp[N_SAMPLES - 1], texel(blue));
        assert_eq!(ramp[N_SAMPLES / 2 + 1], texel(blue));
    }
}
