// Copyright 2026 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Bump sizes learned from what a renderer's own frames needed (rinch #3300):
//! [`BumpPolicy`].

use super::{BumpAllocators, BumpSizes, ConfigUniform};
use crate::Layout;

/// How many times its high-water need per rule unit a learned size is.
const MARGIN: u64 = 2;

/// Frames that must fit before learned sizes are used, and again after a
/// frame overflowed.
const WARMUP: u32 = 120;

/// The longest the warm-up grows to after learned sizes overflowed:
/// [`WARMUP`] doubled eight times.
const MAX_WARMUP: u32 = WARMUP << 8;

/// Frames whose learned sizes are gathered before the buffers already made
/// shrink to the most any of them was given.
const WINDOW: u32 = 120;

/// The least a learned size is, in elements.
const LEARNED_FLOOR: u32 = 1 << 10;

/// A need per rule unit, or over a rule, is kept in units of
/// `1 / RATIO_ONE`.
const RATIO_ONE: u128 = 1 << 16;

/// How much past its need over the rule a size past the rule is, as a
/// fraction: a quarter more, as [`BumpSizes::grown_for`] grows an overflow.
const PAST_RULE_SPARE: (u128, u128) = (5, 4);

/// The fields of [`BumpSizes`] in order: `lines`, `binning`, `tiles`,
/// `seg_counts`, `segments`, `blend`, `ptcl`.
const FIELDS: usize = 7;

/// The fields sizes are learned for: all but blend.
const LEARNED: [usize; 6] = [0, 1, 2, 3, 4, 6];

impl BumpSizes {
    fn to_array(self) -> [u32; FIELDS] {
        [
            self.lines,
            self.binning,
            self.tiles,
            self.seg_counts,
            self.segments,
            self.blend,
            self.ptcl,
        ]
    }

    fn from_array(a: [u32; FIELDS]) -> Self {
        Self {
            lines: a[0],
            binning: a[1],
            tiles: a[2],
            seg_counts: a[3],
            segments: a[4],
            blend: a[5],
            ptcl: a[6],
        }
    }
}

/// What became of a frame [`BumpPolicy::observe`] was told of.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Observed {
    /// The frame fitted in what it was given.
    Fitted,
    /// The frame overflowed and needs drawing again; every later frame gets
    /// at least these sizes, the rules' and what it asked included.
    Grown(BumpSizes),
    /// The frame overflowed and needs more than the device's largest buffer:
    /// drawing it again would fail again.
    TooLarge,
}

/// How large one renderer's bump-allocated buffers are, learned from what its
/// frames needed.
///
/// [`BumpSizes::initial`]'s rules are calibrated to hold the worst of the
/// scenes they were measured on, with margins of 2 to 4.6 over it. An
/// ordinary UI frame then gets 3 to 14 times what it uses: on rinch's system
/// monitor scene, 10 to 14 MiB of VRAM it never touches. A renderer that
/// reads every frame's counters back knows what its frames need, so
/// [`BumpPolicy`] sizes its frames from that:
///
/// - The rules stay the first size, and the ceiling of what is learned,
///   unless a frame needed more than its rule: then the ceiling of that
///   field is the rule times the most any frame needed over its own rule,
///   and a quarter more. Like the high-water mark the policy replaced, that
///   never comes down, so a scene that outgrew its rule once is not lost
///   again at that size however long it stays away. It is a ratio to the
///   rule rather than a size, so a sparse scene the rules' floors gave room
///   (its need is under its rule) raises no ceiling, and a smaller scene is
///   not given a larger one's size. The cost: a scene further over its own
///   rule than any before it loses its first frame even where a larger
///   scene's overflow left that mark big enough; each such loss raises the
///   ratio by a quarter at least, so they cannot recur.
/// - Each frame that fits raises a high-water mark of its need **per unit of
///   each rule** ([`BumpSizes::by_rule`]: lines and segments per path tag,
///   tiles per path and target tile, command words per target tile, binning
///   per draw object and bin). A learned size is that mark times the frame's
///   units times `MARGIN` (2), so it follows the scene and the target as the
///   rules do: a larger window or a pasted page gets more at once, from its
///   first frame.
/// - Learned sizes are used once `WARMUP` (120) frames have fitted, and the
///   buffers already made shrink only when a whole window of frames
///   (`WINDOW`, 120) asked a size class less, so slices and full frames of one
///   window do not make the pool trade buffers back and forth.
/// - A frame that overflows anyway is drawn again
///   (`Renderer::check_frames`), and the renderer goes back to the rules (and
///   past them, as before, to what the frame asked). If a learned size was
///   what overflowed (a frame lost where the rules and the high-water mark of
///   what overflows grew to would have held it), learning waits twice as long
///   before it starts again, so the frames learning can cost are few however
///   a scene behaves.
///
/// The blend spill buffer is not learned: its rule follows the scene's
/// nesting depth, and below the depth that spills at all it is 16 KiB.
#[derive(Copy, Clone, Debug)]
pub struct BumpPolicy {
    /// The most any fitted frame needed per unit of each rule, in units of
    /// `1 / RATIO_ONE`.
    peaks: [u64; FIELDS],
    /// The most any fitted frame needed over its rule, in units of
    /// `1 / RATIO_ONE`; above `RATIO_ONE` only where a frame needed more.
    past_rule: [u64; FIELDS],
    /// The most any fitted frame needed, whatever its scene: the part of a
    /// ceiling past its rule is never more than this and a quarter, so a
    /// sparse scene past a floor-sized rule cannot lift a denser scene's
    /// ceiling past what any frame needed.
    past_most: [u32; FIELDS],
    /// What every overflow so far grew the buffers to, never lowered: the
    /// sizes the policy replaced gave, past the rules. An overflow that these
    /// would have held was learning's.
    high_water: BumpSizes,
    /// Frames that fitted since the first, or since the last overflow.
    fitted: u32,
    /// How many must have fitted before learned sizes are used.
    warmup: u32,
    /// Frames counted in the current shrink window, and the most any of them
    /// would be given now.
    window_frames: u32,
    window_most: BumpSizes,
    /// The least every frame is given: the most any frame was given since the
    /// buffers last shrank, and what an overflow grew them to.
    floor: BumpSizes,
}

impl Default for BumpPolicy {
    fn default() -> Self {
        Self {
            peaks: [0; FIELDS],
            past_rule: [0; FIELDS],
            past_most: [0; FIELDS],
            high_water: BumpSizes::default(),
            fitted: 0,
            warmup: WARMUP,
            window_frames: 0,
            window_most: BumpSizes::default(),
            floor: BumpSizes::default(),
        }
    }
}

impl BumpPolicy {
    /// Whether frames are given learned sizes rather than the rules'.
    pub fn learning(&self) -> bool {
        self.fitted >= self.warmup
    }

    /// The least every frame is given (see [`Self::given`]).
    pub fn floor(&self) -> BumpSizes {
        self.floor
    }

    /// The sizes a frame of a `width`x`height` target drawing the resolved
    /// scene `layout`, nested `clip_depth` deep, is given: what it would be
    /// given by the rules (past them, where a frame needed more than its rule)
    /// or the learned needs, at least [`Self::floor`].
    pub fn frame_sizes(
        &self,
        layout: &Layout,
        clip_depth: u32,
        width: u32,
        height: u32,
        max_bytes: u64,
    ) -> BumpSizes {
        self.target(layout, clip_depth, width, height, max_bytes)
            .at_least(self.floor)
    }

    /// A frame was given `sizes`: every later one gets at least as much until
    /// the buffers shrink, so a partial frame, a slice and a full frame of one
    /// window share their buffers.
    pub fn given(&mut self, sizes: BumpSizes) {
        self.floor = self.floor.at_least(sizes);
    }

    /// Takes in the counters `bump` of a frame recorded with config `g`, whose
    /// scene nested `clip_depth` deep, capped at `max_bytes`.
    pub fn observe(
        &mut self,
        g: &ConfigUniform,
        bump: &BumpAllocators,
        clip_depth: u32,
        max_bytes: u64,
    ) -> Observed {
        let (width, height) = (g.target_width, g.target_height);
        if bump.failed != 0 {
            let had = BumpSizes::of(g);
            let rule = BumpSizes::initial(&g.layout, clip_depth, width, height, max_bytes);
            let grown = BumpSizes::grown_for(g, bump, max_bytes)
                .at_least(self.floor)
                .at_least(rule);
            if grown == had {
                return Observed::TooLarge;
            }
            // What the stages counted, not what `grown_for` guesses for the
            // stages after a failed one: only a buffer the frame itself ran
            // out of is blamed.
            let asked = BumpSizes::needed(g, bump).to_array();
            let before = rule.at_least(self.high_water).to_array();
            let had = had.to_array();
            if LEARNED
                .iter()
                .any(|&i| asked[i] > had[i] && asked[i] <= before[i])
            {
                // Lost to a size learning lowered: the sizing it replaced
                // would have held this buffer.
                self.warmup = self.warmup.saturating_mul(2).min(MAX_WARMUP);
            }
            self.high_water = self.high_water.at_least(grown);
            self.floor = grown;
            self.fitted = 0;
            self.window_frames = 0;
            self.window_most = BumpSizes::default();
            return Observed::Grown(grown);
        }
        let needed = BumpSizes::needed(g, bump).to_array();
        let units = BumpSizes::by_rule(&g.layout, clip_depth, width, height).to_array();
        let rule = BumpSizes::initial(&g.layout, clip_depth, width, height, max_bytes).to_array();
        let ratio = |need: u32, unit: u32| {
            let r = (u128::from(need) * RATIO_ONE).div_ceil(u128::from(unit.max(1)));
            r.min(u64::MAX.into()) as u64
        };
        for i in LEARNED {
            self.peaks[i] = self.peaks[i].max(ratio(needed[i], units[i]));
            self.past_rule[i] = self.past_rule[i].max(ratio(needed[i], rule[i]));
            self.past_most[i] = self.past_most[i].max(needed[i]);
        }
        self.fitted = self.fitted.saturating_add(1);
        if self.learning() {
            // At least this frame's need: the high-water mark per unit holds
            // it under the rule, and the ceiling past the rule over it.
            let target = self.target(&g.layout, clip_depth, width, height, max_bytes);
            self.window_most = self.window_most.at_least(target);
            self.window_frames += 1;
            if self.window_frames >= WINDOW {
                self.shrink_to_window();
            }
        }
        Observed::Fitted
    }

    /// Lowers each floor the window's frames all asked at least a size class
    /// less of (the pool's classes are a quarter to a half apart) to the most
    /// any of them asked, and starts a new window.
    fn shrink_to_window(&mut self) {
        let most = self.window_most.to_array();
        let mut floor = self.floor.to_array();
        for (f, m) in floor.iter_mut().zip(most) {
            if m < *f - *f / 4 {
                *f = m;
            }
        }
        self.floor = BumpSizes::from_array(floor);
        self.window_frames = 0;
        self.window_most = BumpSizes::default();
    }

    /// The ceiling of each field, or once learning, the learned sizes under
    /// it: [`MARGIN`] times the high-water need per rule unit, at least the
    /// most any recorded frame needed ([`BumpSizes::most_recorded`]).
    ///
    /// The ceiling is the rule, or where a frame needed more than its rule,
    /// the rule times the most any did over it, and a quarter more, but never
    /// past the most any frame needed and a quarter (a ratio from a sparse
    /// scene past a floor-sized rule would otherwise lift a dense one's). A peak per
    /// unit can come from a sparse scene the rules' floors gave room, so past
    /// the ceiling it says nothing of a denser one; a need over the rule is a
    /// ratio to the rule, which the floors' room leaves under 1.
    fn target(
        &self,
        layout: &Layout,
        clip_depth: u32,
        width: u32,
        height: u32,
        max_bytes: u64,
    ) -> BumpSizes {
        let rule = BumpSizes::initial(layout, clip_depth, width, height, max_bytes);
        let mut sizes = rule.to_array();
        for i in LEARNED {
            if u128::from(self.past_rule[i]) > RATIO_ONE {
                let (num, den) = PAST_RULE_SPARE;
                let past = (u128::from(sizes[i]) * u128::from(self.past_rule[i]) * num)
                    .div_ceil(RATIO_ONE * den);
                let most = (u128::from(self.past_most[i]) * num).div_ceil(den);
                let past = past.min(most).max(sizes[i].into());
                sizes[i] = past.min(u32::MAX.into()) as u32;
            }
        }
        if self.learning() {
            let by_rule = BumpSizes::by_rule(layout, clip_depth, width, height);
            let most = BumpSizes::most_recorded(by_rule).to_array();
            let units = by_rule.to_array();
            for i in LEARNED {
                let ceiling = u128::from(sizes[i]);
                let need =
                    (u128::from(units[i].max(1)) * u128::from(self.peaks[i])).div_ceil(RATIO_ONE);
                let fit = need * u128::from(MARGIN);
                let size = fit
                    .max(most[i].into())
                    .max(LEARNED_FLOOR.into())
                    .min(ceiling);
                sizes[i] = size as u32;
            }
        }
        BumpSizes::from_array(sizes).capped(layout, max_bytes)
    }
}

#[cfg(test)]
pub(super) mod tests;
