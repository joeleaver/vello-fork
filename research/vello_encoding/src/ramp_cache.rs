// Copyright 2022 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashMap;
use std::hash::Hash;
use std::hash::Hasher;

use peniko::color::cache_key::{BitEq, BitHash, CacheKey};
use peniko::color::{HueDirection, Srgb};
use peniko::{ColorStop, ColorStops, InterpolationAlphaSpace};

/// Samples of a gradient's colour line in its ramp, at `i / (N_SAMPLES - 1)`.
const N_SAMPLES: usize = 512;
/// Texels a ramp takes in the gradient texture: its `N_SAMPLES` colours,
/// then a hard-stop texel for each (see [`make_ramp`]).
const ROW_LEN: usize = 2 * N_SAMPLES;
const RETAINED_COUNT: usize = 64;

/// The alpha of a hard-stop texel whose sample is the colour after the hard
/// stop (`fine.wgsl`'s `ramp_texel` reads the one before from the sample
/// before); [`SPLIT_SAMPLE_BEFORE`] for the colour before it, the one after
/// coming from the sample after. A texel with no hard stop is 0.
const SPLIT_SAMPLE_AFTER: u8 = 0xff;
/// See [`SPLIT_SAMPLE_AFTER`].
const SPLIT_SAMPLE_BEFORE: u8 = 0x80;

/// Data and dimensions for a set of resolved gradient ramps.
///
/// Each row is one ramp: `width / 2` premultiplied RGBA8 colours, the
/// colour line sampled evenly from 0 to 1, then as many hard-stop texels
/// (rinch #3613).
#[derive(Copy, Clone, Debug, Default)]
pub struct Ramps<'a> {
    pub data: &'a [u32],
    pub width: u32,
    pub height: u32,
}

/// A ramp in the cache: its row in [`Ramps`], and whether any of its
/// hard-stop texels marks a hard stop, so that the fine shader reads them.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct RampRef {
    pub(crate) id: u32,
    pub(crate) hard_stops: bool,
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
    map: HashMap<CacheKey<GradientCacheKey>, (RampRef, u64)>,
    data: Vec<u32>,
}

impl RampCache {
    pub(crate) fn maintain(&mut self) {
        self.epoch += 1;
        if self.map.len() > RETAINED_COUNT {
            self.map
                .retain(|_key, value| value.0.id < RETAINED_COUNT as u32);
            self.data.truncate(RETAINED_COUNT * ROW_LEN);
        }
    }

    pub(crate) fn add(
        &mut self,
        interpolation_alpha_space: InterpolationAlphaSpace,
        stops: &[ColorStop],
    ) -> RampRef {
        let key = CacheKey(GradientCacheKey {
            stops: stops.into(),
            interpolation_alpha_space,
        });
        if let Some(entry) = self.map.get_mut(&key) {
            entry.1 = self.epoch;
            return entry.0;
        }
        let (row, hard_stops) = make_ramp(stops, interpolation_alpha_space);
        let reuse = if self.map.len() < RETAINED_COUNT {
            None
        } else {
            self.map
                .iter()
                .find(|(_, (_, epoch))| *epoch + 2 < self.epoch)
                .map(|(stops, (ramp, _))| (stops.to_owned(), ramp.id))
        };
        let id = if let Some((old_stops, id)) = reuse {
            self.map.remove(&old_stops);
            let start = id as usize * ROW_LEN;
            self.data[start..start + ROW_LEN].copy_from_slice(&row);
            id
        } else {
            let id = (self.data.len() / ROW_LEN) as u32;
            self.data.extend_from_slice(&row);
            id
        };
        let ramp = RampRef { id, hard_stops };
        self.map.insert(key, (ramp, self.epoch));
        ramp
    }

    pub(crate) fn ramps(&self) -> Ramps<'_> {
        Ramps {
            data: &self.data,
            width: ROW_LEN as u32,
            height: (self.data.len() / ROW_LEN) as u32,
        }
    }
}

/// A stop's place on the ramp, in samples: sample `i` is at `i` here. The
/// fine shader finds a pixel's place the same way, `t * (N_SAMPLES - 1)` in
/// `f32`, so a pixel at a stop's offset is at the same place.
fn place(offset: f32) -> f32 {
    offset * (N_SAMPLES - 1) as f32
}

/// The ramp of `stops`, [`ROW_LEN`] texels, and whether it marks a hard stop.
///
/// The first [`N_SAMPLES`] texels are the colour line at evenly spaced
/// places from 0 to 1, each the colour at that place. Where stops share an
/// offset, a hard stop, the colour at the offset is the last of them, as in
/// Skia and CSS (a line's colour at `t` is that of the stops at or before
/// `t`); so the last sample, which `pad` reads at the end of the line and
/// past it, is the last stop's colour, also where the line ends on a hard
/// stop (the degenerate sweep in `encoding.rs` draws with one).
///
/// The fine shader reads the sample nearest a pixel's place on the line,
/// which on its own moves a hard stop to halfway between two samples: up to
/// half a sample early or late, and for a hard stop at 1 a pixel half a
/// sample short of the end took the last colour (rinch #3613). So the next
/// [`N_SAMPLES`] texels mark, for each sample, a hard stop among the places
/// that read it (within half a sample of it): RGB is where, as a 24-bit
/// fraction of the way from half a sample before it to half a sample after,
/// and alpha says which side of the hard stop the sample's colour is,
/// [`SPLIT_SAMPLE_AFTER`] or [`SPLIT_SAMPLE_BEFORE`]. A pixel on the other
/// side reads the neighbouring sample on that side, the nearest sample of
/// the colour it should have. A hard stop exactly halfway between two
/// samples needs no mark.
///
/// That neighbour has the colour just across the hard stop only if no other
/// hard stop lies between them: with hard stops less than a sample apart,
/// it can be the colour of the band past both, and a mark sending a pixel to
/// it would draw the bands out of order. Such a hard stop is not marked, and
/// changes colour at the half sample as before; so is the second of two
/// hard stops a sample takes, which has one mark. A band between two hard
/// stops less than a sample apart (1/511 of the line) may so be drawn
/// narrower than it is, or not at all where no sample lies in it, as before
/// rinch #3613, but always between the colours either side of it.
fn make_ramp(
    stops: &[ColorStop],
    interpolation_alpha_space: InterpolationAlphaSpace,
) -> (Vec<u32>, bool) {
    let mut row = vec![0_u32; ROW_LEN];
    let colour = |k: usize| stops[k].color.to_alpha_color::<Srgb>();
    // `j` is the last stop at or before the sample, or the first stop while
    // the sample is before it.
    let mut j = 0;
    for (i, texel) in row[..N_SAMPLES].iter_mut().enumerate() {
        while stops
            .get(j + 1)
            .is_some_and(|s| place(s.offset) <= i as f32)
        {
            j += 1;
        }
        let c = match stops.get(j + 1) {
            Some(next) if place(stops[j].offset) < i as f32 => {
                let u = (i as f32) / (N_SAMPLES - 1) as f32;
                let t = (u - stops[j].offset) / (next.offset - stops[j].offset);
                let (a, b) = (colour(j), colour(j + 1));
                match interpolation_alpha_space {
                    InterpolationAlphaSpace::Premultiplied => a.lerp(b, t, HueDirection::default()),
                    InterpolationAlphaSpace::Unpremultiplied => a + (b - a) * t,
                }
            }
            _ => colour(j),
        };
        *texel = c.premultiply().to_rgba8().to_u32();
    }
    // Each hard stop's place, once however many stops share its offset.
    let mut places: Vec<f32> = stops
        .windows(2)
        .filter(|pair| pair[1].offset == pair[0].offset)
        .map(|pair| place(pair[0].offset))
        .collect();
    places.dedup();
    let mut hard_stops = false;
    let last_sample = (N_SAMPLES - 1) as f32;
    for &p in &places {
        // One no pixel reaches: the shader's places run from 0 to the last
        // sample.
        if !(0.0..=last_sample).contains(&p) {
            continue;
        }
        let x = (p + 0.5).floor();
        // From half a sample before `x`, 0, to half a sample after, 1.
        let at = p - x + 0.5;
        let texel = &mut row[N_SAMPLES + x as usize];
        if at == 0.0 || *texel != 0 {
            continue;
        }
        // The same test as the colours' above: is the sample at or past the
        // hard stop? A pixel on the other side reads the sample before, or
        // after, which must not be past another hard stop.
        let sample_after = p <= x;
        let crossed = |q: f32| {
            if sample_after {
                x - 1.0 < q && q < p
            } else {
                p < q && q <= x + 1.0
            }
        };
        if places.iter().any(|&q| crossed(q)) {
            continue;
        }
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "`at` is in 0..1, so this is in 0..2^24"
        )]
        let fraction = (f64::from(at) * f64::from(1_u32 << 24)).floor() as u32;
        let side = if sample_after {
            SPLIT_SAMPLE_AFTER
        } else {
            SPLIT_SAMPLE_BEFORE
        };
        let [r, g, b, _] = fraction.to_le_bytes();
        // In the texture's byte order, as `Rgba8::to_u32` packs a colour.
        *texel = u32::from_ne_bytes([r, g, b, side]);
        hard_stops = true;
    }
    (row, hard_stops)
}

#[cfg(test)]
mod tests {
    use super::{N_SAMPLES, ROW_LEN, SPLIT_SAMPLE_AFTER, SPLIT_SAMPLE_BEFORE, make_ramp};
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
            let (ramp, _) = make_ramp(&stops, space);
            assert_eq!(ramp.len(), ROW_LEN);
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
        let (ramp, hard_stops) = make_ramp(&[stop(0.0, red), stop(1.0, blue)], space);
        assert!(!hard_stops);
        assert!(
            ramp[N_SAMPLES..].iter().all(|&t| t == 0),
            "no hard-stop texel"
        );
        assert_eq!(ramp[N_SAMPLES - 1], texel(blue));
        let (ramp, _) = make_ramp(&[stop(0.0, red), stop(0.5, blue)], space);
        assert_eq!(ramp[N_SAMPLES - 1], texel(blue));
        assert_eq!(ramp[N_SAMPLES / 2 + 1], texel(blue));
    }

    /// The hard-stop texel of sample `i`: where in it, as a fraction, and
    /// its side byte; `None` for a texel with no hard stop.
    fn split(ramp: &[u32], i: usize) -> Option<(f64, u8)> {
        let [r, g, b, side] = ramp[N_SAMPLES + i].to_ne_bytes();
        let fraction = u32::from_le_bytes([r, g, b, 0]);
        (side != 0).then(|| (f64::from(fraction) / f64::from(1_u32 << 24), side))
    }

    /// The red-blue line with a hard stop at `offset`, its ramp.
    fn hard_stop_at(offset: f32) -> (Vec<u32>, bool) {
        let (red, blue) = (palette::css::RED, palette::css::BLUE);
        let stops = [
            stop(0.0, red),
            stop(offset, red),
            stop(offset, blue),
            stop(1.0, blue),
        ];
        make_ramp(&stops, InterpolationAlphaSpace::Premultiplied)
    }

    /// A hard stop at 1, the degenerate sweep's (rinch #3613): sample 511
    /// is the last colour and reads from its middle on, where the line
    /// reaches 1; short of it, the sample before.
    #[test]
    fn a_hard_stop_at_the_end_is_marked_halfway_through_the_last_sample() {
        let (ramp, hard_stops) = hard_stop_at(1.0);
        assert!(hard_stops);
        assert_eq!(split(&ramp, N_SAMPLES - 1), Some((0.5, SPLIT_SAMPLE_AFTER)));
        assert_eq!(ramp[N_SAMPLES - 1], texel(palette::css::BLUE));
        assert_eq!(ramp[N_SAMPLES - 2], texel(palette::css::RED));
        assert!((0..N_SAMPLES - 1).all(|i| split(&ramp, i).is_none()));
    }

    /// A hard stop between samples, at 153.3 samples: sample 153 is red,
    /// before it, and its texel marks the stop 0.8 of the way through it,
    /// so places from 153.3 to 153.5 read blue from sample 154. Before
    /// rinch #3613 they read sample 153's red.
    #[test]
    fn a_hard_stop_between_samples_is_marked_where_it_is() {
        let offset = 153.3 / 511.0;
        let (ramp, hard_stops) = hard_stop_at(offset);
        assert!(hard_stops);
        let (at, side) = split(&ramp, 153).expect("sample 153 marks the hard stop");
        assert_eq!(side, SPLIT_SAMPLE_BEFORE);
        let place = f64::from(offset * 511.0);
        assert!((at - (place - 152.5)).abs() < 1e-6, "{at}");
        assert_eq!(ramp[153], texel(palette::css::RED));
        assert_eq!(ramp[154], texel(palette::css::BLUE));
        assert_eq!(ramp[N_SAMPLES..].iter().filter(|&&t| t != 0).count(), 1);
    }

    /// A hard stop at a sample, 0: the sample is the colour after it, as
    /// Skia's colour at a hard stop is, and the texel marks it halfway.
    #[test]
    fn a_hard_stop_at_a_sample_takes_the_colour_after_it() {
        let (ramp, hard_stops) = hard_stop_at(0.0);
        assert!(hard_stops);
        assert_eq!(ramp[0], texel(palette::css::BLUE));
        assert_eq!(split(&ramp, 0), Some((0.5, SPLIT_SAMPLE_AFTER)));
    }

    /// A hard stop halfway between two samples, at 0.5 (255.5 samples), is
    /// where reading the nearest sample already changes colour: no mark,
    /// and the shader reads no hard-stop texel for the ramp.
    #[test]
    fn a_hard_stop_halfway_between_samples_needs_no_mark() {
        let (ramp, hard_stops) = hard_stop_at(0.5);
        assert!(!hard_stops);
        assert_eq!(ramp[255], texel(palette::css::RED));
        assert_eq!(ramp[256], texel(palette::css::BLUE));
    }

    /// The red, green, blue line with hard stops at `a` and `b`, in samples.
    fn two_hard_stops(a: f32, b: f32) -> (Vec<u32>, bool) {
        let (red, green, blue) = (palette::css::RED, palette::css::LIME, palette::css::BLUE);
        let (a, b) = (a / 511.0, b / 511.0);
        let stops = [
            stop(0.0, red),
            stop(a, red),
            stop(a, green),
            stop(b, green),
            stop(b, blue),
            stop(1.0, blue),
        ];
        make_ramp(&stops, InterpolationAlphaSpace::Premultiplied)
    }

    /// Hard stops at 100.4 and 100.6 samples, either side of the half
    /// sample between 100 (red) and 101 (blue). Marked, each would send
    /// pixels past the other: those from 100.4 to 100.5 to blue, and those
    /// from 100.5 to 100.6 back to red. Neither is marked; the colour
    /// changes from red to blue at 100.5, as before rinch #3613.
    #[test]
    fn a_mark_never_reads_past_another_hard_stop() {
        let (ramp, hard_stops) = two_hard_stops(100.4, 100.6);
        assert!(!hard_stops);
        assert_eq!(ramp[100], texel(palette::css::RED));
        assert_eq!(ramp[101], texel(palette::css::BLUE));
    }

    /// Two hard stops in sample 100's reach, at 100.1 and 100.3: the first
    /// would send pixels past it to sample 101, past the second, and is not
    /// marked; the second is, 0.8 of the way through.
    #[test]
    fn of_two_hard_stops_in_one_sample_the_one_beside_its_neighbour_is_marked() {
        let (ramp, hard_stops) = two_hard_stops(100.1, 100.3);
        assert!(hard_stops);
        let (at, side) = split(&ramp, 100).unwrap();
        assert_eq!(side, SPLIT_SAMPLE_BEFORE);
        assert!((at - 0.8).abs() < 1e-4, "{at}");
        assert_eq!(ramp[N_SAMPLES..].iter().filter(|&&t| t != 0).count(), 1);
    }

    /// A hard stop on the neighbour sample counts as between: at 100.3 and
    /// 101, sample 101 is the colour after the second (blue), so a mark for
    /// the first would send pixels from 100.3 to blue across the green band.
    /// Neither is marked, and red meets blue at 100.5.
    #[test]
    fn a_hard_stop_on_the_neighbour_sample_is_between() {
        let (ramp, hard_stops) = two_hard_stops(100.3, 101.0);
        assert!(!hard_stops);
        assert_eq!(ramp[100], texel(palette::css::RED));
        assert_eq!(ramp[101], texel(palette::css::BLUE));
    }

    /// Hard stops more than a sample apart are both marked.
    #[test]
    fn hard_stops_a_sample_apart_are_both_marked() {
        let (ramp, hard_stops) = two_hard_stops(100.3, 101.7);
        assert!(hard_stops);
        assert_eq!(
            split(&ramp, 100).map(|(_, side)| side),
            Some(SPLIT_SAMPLE_BEFORE)
        );
        assert_eq!(
            split(&ramp, 102).map(|(_, side)| side),
            Some(SPLIT_SAMPLE_AFTER)
        );
        assert_eq!(ramp[101], texel(palette::css::LIME));
    }
}
