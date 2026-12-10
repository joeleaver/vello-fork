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

/// A need per rule unit is kept in units of `1 / RATIO_ONE`.
const RATIO_ONE: u128 = 1 << 16;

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
/// - The rules stay the first size, and the ceiling of what is learned.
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
///   what overflowed, learning waits twice as long before it starts again, so
///   the frames learning can cost are few however a scene behaves.
///
/// The blend spill buffer is not learned: its rule follows the scene's
/// nesting depth, and below the depth that spills at all it is 16 KiB.
#[derive(Copy, Clone, Debug)]
pub struct BumpPolicy {
    /// The most any fitted frame needed per unit of each rule, in units of
    /// `1 / RATIO_ONE`.
    peaks: [u64; FIELDS],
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
    /// given by the rules or the learned needs, at least [`Self::floor`].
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
            let asked = BumpSizes::grown_for(g, bump, max_bytes).to_array();
            let (had, rule) = (had.to_array(), rule.to_array());
            if self.learning()
                && LEARNED
                    .iter()
                    .any(|&i| had[i] < rule[i] && asked[i] > had[i])
            {
                // A learned size below its rule overflowed.
                self.warmup = self.warmup.saturating_mul(2).min(MAX_WARMUP);
            }
            self.floor = grown;
            self.fitted = 0;
            self.window_frames = 0;
            self.window_most = BumpSizes::default();
            return Observed::Grown(grown);
        }
        let needed = BumpSizes::needed(g, bump).to_array();
        let units = BumpSizes::by_rule(&g.layout, clip_depth, width, height).to_array();
        for i in LEARNED {
            let per_unit =
                (u128::from(needed[i]) * RATIO_ONE).div_ceil(u128::from(units[i].max(1)));
            self.peaks[i] = self.peaks[i].max(per_unit.min(u64::MAX.into()) as u64);
        }
        self.fitted = self.fitted.saturating_add(1);
        if self.learning() {
            let target = self.target(&g.layout, clip_depth, width, height, max_bytes);
            // A scene past the rules keeps its own need, with a quarter to
            // spare as an overflow grows it, when the window shrinks.
            let mut kept = target.to_array();
            for i in LEARNED {
                let need = u64::from(needed[i]) + u64::from(needed[i]) / 4;
                kept[i] = kept[i].max(need.min(u32::MAX.into()) as u32);
            }
            let kept = BumpSizes::from_array(kept).capped(&g.layout, max_bytes);
            self.window_most = self.window_most.at_least(kept);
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

    /// The rules' sizes, or once learning, the learned ones: [`MARGIN`] times
    /// the high-water need per rule unit, at least the most any recorded
    /// frame needed ([`BumpSizes::most_recorded`]), never more than the rule.
    /// A peak per unit can come from a sparse scene the rules' floors gave
    /// room, so past the rule it says nothing of a denser one: only a frame's
    /// own need keeps a size past the rule (the floor, and its window).
    fn target(
        &self,
        layout: &Layout,
        clip_depth: u32,
        width: u32,
        height: u32,
        max_bytes: u64,
    ) -> BumpSizes {
        let rule = BumpSizes::initial(layout, clip_depth, width, height, max_bytes);
        if !self.learning() {
            return rule;
        }
        let by_rule = BumpSizes::by_rule(layout, clip_depth, width, height);
        let most = BumpSizes::most_recorded(by_rule).to_array();
        let units = by_rule.to_array();
        let mut sizes = rule.to_array();
        for i in LEARNED {
            let rule = u128::from(sizes[i]);
            let need =
                (u128::from(units[i].max(1)) * u128::from(self.peaks[i])).div_ceil(RATIO_ONE);
            let fit = need * u128::from(MARGIN);
            let size = fit.max(most[i].into()).max(LEARNED_FLOOR.into()).min(rule);
            sizes[i] = size as u32;
        }
        BumpSizes::from_array(sizes).capped(layout, max_bytes)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::RenderConfig;

    /// The config of a frame of `layout` on a `width`x`height` target given
    /// `sizes`.
    pub(in crate::config) fn frame(
        layout: &Layout,
        width: u32,
        height: u32,
        sizes: &BumpSizes,
    ) -> ConfigUniform {
        RenderConfig::new(layout, width, height, &peniko::Color::WHITE)
            .with_exact_bump_sizes(sizes)
            .gpu
    }

    /// The counters of a frame of config `g` that needed `need`, the command
    /// list's static part included: failed where it needed more than it had.
    pub(in crate::config) fn counters(g: &ConfigUniform, need: &BumpSizes) -> BumpAllocators {
        let had = BumpSizes::of(g);
        let stat = g.width_in_tiles * g.height_in_tiles * 64;
        let stage = |need: u32, had: u32, bit: u32| if need > had { bit } else { 0 };
        BumpAllocators {
            failed: stage(need.binning, had.binning, 0x1)
                | stage(need.tiles, had.tiles, 0x2)
                | stage(need.lines, had.lines, 0x4)
                | stage(need.seg_counts, had.seg_counts, 0x8)
                | stage(need.ptcl, had.ptcl, 0x10)
                | stage(need.segments, had.segments, 0x10)
                | stage(need.blend, had.blend, 0x10),
            binning: need.binning,
            ptcl: need.ptcl.saturating_sub(stat),
            tile: need.tiles,
            blend: need.blend,
            lines: need.lines,
            seg_counts: need.seg_counts,
            segments: need.segments,
        }
    }

    /// A resolved scene of `tags` path tags and `paths` paths and draw
    /// objects.
    pub(in crate::config) fn layout(tags: u32, paths: u32) -> Layout {
        Layout {
            n_paths: paths,
            n_draw_objects: paths,
            path_tag_base: 0,
            path_data_base: tags.div_ceil(4),
            ..Layout::default()
        }
    }

    /// One frame through `policy`: given what the policy gives it, needing
    /// `need`. Returns what it was given and what became of it.
    fn draw(
        policy: &mut BumpPolicy,
        layout: &Layout,
        (w, h): (u32, u32),
        need: &BumpSizes,
    ) -> (BumpSizes, Observed) {
        let given = policy.frame_sizes(layout, 0, w, h, u64::MAX);
        policy.given(given);
        let g = frame(layout, w, h, &given);
        (given, policy.observe(&g, &counters(&g, need), 0, u64::MAX))
    }

    /// What the system monitor scene needs at 1280x800 with `tags` path
    /// tags (rinch #3300's measurements, per path tag and target tile).
    fn monitor_need(tags: u32) -> BumpSizes {
        let tiles = 80 * 50;
        BumpSizes {
            lines: tags * 5 / 2,
            binning: 664,
            tiles: 17_700,
            seg_counts: tags * 6,
            segments: tags * 6,
            blend: 0,
            ptcl: 64 * tiles,
        }
    }

    fn fits(given: &BumpSizes, need: &BumpSizes) -> bool {
        let (g, n) = (given.to_array(), need.to_array());
        g.iter().zip(n).all(|(&g, n)| g >= n)
    }

    #[test]
    fn frames_get_the_rules_until_the_warm_up_has_fitted() {
        let mut p = BumpPolicy::default();
        let l = layout(8000, 800);
        let rule = BumpSizes::initial(&l, 0, 1280, 800, u64::MAX);
        for _ in 0..WARMUP {
            let (given, seen) = draw(&mut p, &l, (1280, 800), &monitor_need(8000));
            assert_eq!((given, seen), (rule, Observed::Fitted));
        }
        assert!(p.learning());
        let learned = p.target(&l, 0, 1280, 800, u64::MAX);
        assert!(learned.ptcl * 3 < rule.ptcl && learned.tiles * 2 <= rule.tiles);
        // The buffers made so far stay until a window has asked less.
        assert_eq!(p.frame_sizes(&l, 0, 1280, 800, u64::MAX), rule);
        for _ in 0..WINDOW {
            draw(&mut p, &l, (1280, 800), &monitor_need(8000));
        }
        assert_eq!(p.frame_sizes(&l, 0, 1280, 800, u64::MAX), learned);
    }

    /// The learned size must never drop below what a fitted frame needed: a
    /// scene the renderer has seen is given at least its need (the margin
    /// over it, or the rule), whatever came before or after, and however the
    /// buffers shrank; a frame that overflows fits when drawn again; and once
    /// the densities have all been seen, nothing overflows. Scenes and
    /// targets vary at random about a busy application's.
    #[test]
    fn a_learned_size_never_drops_below_a_need_it_has_seen() {
        let mut p = BumpPolicy::default();
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % u64::from(n)) as u32
        };
        let mut seen: Vec<(Layout, (u32, u32), BumpSizes)> = Vec::new();
        for frame in 0..4000 {
            let tags = 200 + next(20_000);
            let paths = 10 + next(2000);
            let size = [(1280, 800), (1920, 1080), (640, 40), (3840, 2160)][next(4) as usize];
            let tiles = u32::div_ceil(size.0, 16) * u32::div_ceil(size.1, 16);
            let need = BumpSizes {
                lines: tags * (1 + next(7)),
                binning: paths * (1 + next(3)),
                tiles: tiles * (1 + next(9)),
                seg_counts: tags * (1 + next(12)),
                segments: tags * (1 + next(12)),
                blend: 0,
                ptcl: tiles * (64 + next(400)),
            };
            let l = layout(tags, paths);
            let (_, mut seen_now) = draw(&mut p, &l, size, &need);
            if let Observed::Grown(_) = seen_now {
                // Every density here is at most a fixed most, which the
                // high-water mark holds once it has met it: an overflow after
                // that is a learned size that forgot a need it had seen.
                assert!(frame < 1000, "frame {frame} overflowed: {need:?}");
                // Drawn again, it fits at once.
                let (given, again) = draw(&mut p, &l, size, &need);
                assert!(fits(&given, &need), "frame {frame}: {given:?} < {need:?}");
                seen_now = again;
            }
            assert_eq!(seen_now, Observed::Fitted, "frame {frame}");
            seen.push((l, size, need));
            if frame % 97 == 0 {
                for (l, (w, h), need) in &seen {
                    let given = p.frame_sizes(l, 0, *w, *h, u64::MAX);
                    assert!(fits(&given, need), "frame {frame}: {given:?} < {need:?}");
                }
            }
        }
        assert!(p.learning(), "learning never started");
    }

    #[test]
    fn an_overflow_goes_back_to_the_rules_and_its_redraw_fits() {
        let mut p = BumpPolicy::default();
        let l = layout(8000, 800);
        let rule = BumpSizes::initial(&l, 0, 1280, 800, u64::MAX);
        for _ in 0..WARMUP + WINDOW {
            draw(&mut p, &l, (1280, 800), &monitor_need(8000));
        }
        let learned = p.frame_sizes(&l, 0, 1280, 800, u64::MAX);
        assert!(learned.lines < rule.lines);
        // A page of large curves: more than twice the lines per path tag,
        // which the rules hold.
        let burst = BumpSizes {
            lines: 8000 * 6,
            ..monitor_need(8000)
        };
        let (given, seen) = draw(&mut p, &l, (1280, 800), &burst);
        assert_eq!(given, learned);
        let Observed::Grown(grown) = seen else {
            panic!("{seen:?}")
        };
        assert!(fits(&grown, &rule.at_least(burst)), "{grown:?}");
        // The redraw, and every frame of the next warm-up, has the rules.
        let (redraw, seen) = draw(&mut p, &l, (1280, 800), &burst);
        assert_eq!((redraw, seen), (grown, Observed::Fitted));
        assert!(!p.learning());
        for _ in 1..WARMUP * 2 {
            let (given, seen) = draw(&mut p, &l, (1280, 800), &monitor_need(8000));
            assert_eq!((given, seen), (grown, Observed::Fitted));
        }
        // Learning again, from a mark that holds the burst.
        assert!(p.learning());
        assert!(p.target(&l, 0, 1280, 800, u64::MAX).lines >= burst.lines);
    }

    #[test]
    fn a_frame_past_the_rules_keeps_what_it_grew_to() {
        let mut p = BumpPolicy::default();
        let l = layout(400, 40);
        let rule = BumpSizes::initial(&l, 0, 1280, 800, u64::MAX);
        // Three times the rule's lines (a frame of vast curves).
        let need = BumpSizes {
            lines: rule.lines * 3,
            ..monitor_need(400)
        };
        let (_, seen) = draw(&mut p, &l, (1280, 800), &need);
        assert!(matches!(seen, Observed::Grown(_)));
        for _ in 0..(WARMUP + WINDOW) * 2 {
            let (given, seen) = draw(&mut p, &l, (1280, 800), &need);
            assert_eq!(seen, Observed::Fitted, "{given:?}");
        }
        assert!(p.learning());
    }

    /// A sparse scene the rules' floors give room (large stroked circles:
    /// 3000 lines from a few path tags) learns a high peak per tag. A dense scene
    /// after it is given no more than its rule: the peak says nothing past it.
    #[test]
    fn a_learned_size_never_passes_the_rule() {
        let mut p = BumpPolicy::default();
        let sparse = layout(10, 2);
        let need = BumpSizes {
            lines: 3000,
            binning: 2,
            tiles: 600,
            seg_counts: 3000,
            segments: 3000,
            blend: 0,
            ptcl: 64 * 80 * 50,
        };
        for _ in 0..WARMUP * 2 {
            assert_eq!(
                draw(&mut p, &sparse, (1280, 800), &need).1,
                Observed::Fitted
            );
        }
        assert!(p.learning());
        let dense = layout(20_000, 40);
        let rule = BumpSizes::initial(&dense, 0, 1280, 800, u64::MAX);
        let given = p.frame_sizes(&dense, 0, 1280, 800, u64::MAX);
        assert!(
            given.lines <= rule.lines,
            "{} > {}",
            given.lines,
            rule.lines
        );
        assert!(given.segments <= rule.segments && given.ptcl <= rule.ptcl);
    }

    #[test]
    fn a_larger_target_or_scene_is_given_more_from_its_first_frame() {
        let mut p = BumpPolicy::default();
        let l = layout(8000, 800);
        for _ in 0..WARMUP + WINDOW {
            draw(&mut p, &l, (1280, 800), &monitor_need(8000));
        }
        let small = p.frame_sizes(&l, 0, 1280, 800, u64::MAX);
        let wide = p.frame_sizes(&l, 0, 3840, 2160, u64::MAX);
        assert!(wide.ptcl > small.ptcl * 7 && wide.tiles > small.tiles * 7);
        let pasted = p.frame_sizes(&layout(80_000, 800), 0, 1280, 800, u64::MAX);
        assert!(pasted.lines >= 80_000 * 5 && pasted.segments >= 80_000 * 6);
    }
}
