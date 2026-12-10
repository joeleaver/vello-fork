// Copyright 2026 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Tests of [`BumpPolicy`].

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

/// The sizing every frame had before [`BumpPolicy`]: the rules, and past
/// them a high-water mark of what overflowed frames grew to, never lowered.
#[derive(Default)]
struct HighWater {
    mark: BumpSizes,
}

impl HighWater {
    /// One frame of `layout` on a `width`x`height` target needing `need`:
    /// whether it was lost.
    fn draw(&mut self, layout: &Layout, (w, h): (u32, u32), need: &BumpSizes) -> bool {
        let rule = BumpSizes::initial(layout, 0, w, h, u64::MAX);
        let g = frame(layout, w, h, &rule.at_least(self.mark));
        let bump = counters(&g, need);
        if bump.failed == 0 {
            return false;
        }
        self.mark = BumpSizes::grown_for(&g, &bump, u64::MAX)
            .at_least(self.mark)
            .at_least(rule);
        true
    }
}

/// The frames lost over `frames` frames of `layout` at 1280x800, the `n`th
/// needing `need(n)`: through a [`BumpPolicy`], and through the
/// [`HighWater`] it replaced. Every lost frame's redraw must fit.
fn lost_frames(layout: &Layout, frames: u32, need: impl Fn(u32) -> BumpSizes) -> (u32, u32) {
    let (mut policy, mut high_water) = (BumpPolicy::default(), HighWater::default());
    let (mut lost, mut lost_before) = (0, 0);
    for n in 0..frames {
        let need = need(n);
        if let (_, Observed::Grown(_)) = draw(&mut policy, layout, (1280, 800), &need) {
            lost += 1;
            let (given, again) = draw(&mut policy, layout, (1280, 800), &need);
            assert_eq!(again, Observed::Fitted, "frame {n}: {given:?} < {need:?}");
        }
        lost_before += u32::from(high_water.draw(layout, (1280, 800), &need));
    }
    (lost, lost_before)
}

/// A scene past its rule most frames (1.5 times it), and further past it
/// every 300th (2.2 times). The high-water mark loses the first frame of
/// each and then holds both for good, so learning must too: a window that
/// saw no peak must not lower the size the peak needs.
fn a_scene_past_its_rule_with_a_recurring_peak(field: fn(&mut BumpSizes) -> &mut u32) {
    let l = layout(4000, 100);
    let rule = *field(&mut BumpSizes::initial(&l, 0, 1280, 800, u64::MAX));
    let (lost, lost_before) = lost_frames(&l, 5000, |n| {
        let mut need = monitor_need(4000);
        let past = if n % 300 == 299 { 22 } else { 15 };
        *field(&mut need) = rule * past / 10;
        need
    });
    assert!(
        lost <= lost_before,
        "lost {lost}, the high-water mark {lost_before}"
    );
}

#[test]
fn a_recurring_peak_past_the_tiles_rule_is_lost_no_more_than_before() {
    a_scene_past_its_rule_with_a_recurring_peak(|s| &mut s.tiles);
}

#[test]
fn a_recurring_peak_past_the_lines_rule_is_lost_no_more_than_before() {
    a_scene_past_its_rule_with_a_recurring_peak(|s| &mut s.lines);
}

/// A scene past its rule that comes back after long stretches of a calm UI,
/// which lower the buffers in between: lost no more often than before, and
/// the calm frames are still given less than their rules.
#[test]
fn a_scene_past_its_rule_that_comes_back_is_lost_no_more_than_before() {
    let l = layout(4000, 100);
    let rule = BumpSizes::initial(&l, 0, 1280, 800, u64::MAX);
    let dense = BumpSizes {
        tiles: rule.tiles * 2,
        lines: rule.lines * 3 / 2,
        ..monitor_need(4000)
    };
    let calm = |n: u32| n % 700 >= 20;
    let (lost, lost_before) =
        lost_frames(
            &l,
            5000,
            |n| {
                if calm(n) { monitor_need(4000) } else { dense }
            },
        );
    assert!(
        lost <= lost_before,
        "lost {lost}, the high-water mark {lost_before}"
    );
    // A calm frame after all that is given its learned sizes, under the rules.
    let mut p = BumpPolicy::default();
    for n in 0..5000 {
        let need = if calm(n) { monitor_need(4000) } else { dense };
        if let (_, Observed::Grown(_)) = draw(&mut p, &l, (1280, 800), &need) {
            draw(&mut p, &l, (1280, 800), &need);
        }
    }
    let calm_given = p.frame_sizes(&l, 0, 1280, 800, u64::MAX);
    assert!(calm_given.ptcl < rule.ptcl, "{calm_given:?}");
}

/// A frame lost to a size a window lowered, past its rule, where the
/// high-water mark the policy replaced would have held it, is learning's
/// loss: the warm-up doubles. A wide scene outgrows its tiles rule; a
/// narrower one (fewer paths, so a smaller rule) is then calm for a window,
/// which lowers the buffers, and then needs more than the wide one's ratio.
#[test]
fn a_loss_the_high_water_mark_would_have_held_doubles_the_warm_up() {
    let mut p = BumpPolicy::default();
    let wide = layout(4000, 100);
    let narrow = layout(4000, 30);
    let wide_rule = BumpSizes::initial(&wide, 0, 1280, 800, u64::MAX);
    let narrow_rule = BumpSizes::initial(&narrow, 0, 1280, 800, u64::MAX);
    assert!(narrow_rule.tiles * 2 < wide_rule.tiles);
    let wide_need = BumpSizes {
        tiles: wide_rule.tiles * 6 / 5,
        ..monitor_need(4000)
    };
    if let (_, Observed::Grown(_)) = draw(&mut p, &wide, (1280, 800), &wide_need) {
        draw(&mut p, &wide, (1280, 800), &wide_need);
    }
    for _ in 0..WARMUP + WINDOW {
        draw(&mut p, &wide, (1280, 800), &wide_need);
    }
    // Two windows: the first can hold a few of the wide frames.
    for _ in 0..WINDOW * 2 {
        draw(&mut p, &narrow, (1280, 800), &monitor_need(4000));
    }
    let lowered = p.frame_sizes(&narrow, 0, 1280, 800, u64::MAX);
    assert!(lowered.tiles > narrow_rule.tiles, "{lowered:?}");
    let need = BumpSizes {
        tiles: lowered.tiles + 1,
        ..monitor_need(4000)
    };
    assert!(need.tiles < p.high_water.tiles);
    let (_, seen) = draw(&mut p, &narrow, (1280, 800), &need);
    assert!(matches!(seen, Observed::Grown(_)), "{seen:?}");
    for _ in 0..WARMUP * 2 {
        assert!(!p.learning());
        assert_eq!(
            draw(&mut p, &narrow, (1280, 800), &need).1,
            Observed::Fitted
        );
    }
    assert!(p.learning());
}

/// A sparse scene past its floor-sized rule (a few large stroked circles,
/// three times the lines floor) sets a ratio over its rule. A dense scene
/// after it is given no more than its own rule: the part past a rule is never
/// more than what a frame needed.
#[test]
fn a_sparse_scene_past_its_floor_does_not_lift_a_dense_scene() {
    let mut p = BumpPolicy::default();
    let sparse = layout(10, 2);
    let rule = BumpSizes::initial(&sparse, 0, 1280, 800, u64::MAX);
    let need = BumpSizes {
        lines: rule.lines * 3,
        binning: 2,
        tiles: 600,
        seg_counts: 3000,
        segments: 3000,
        blend: 0,
        ptcl: 64 * 80 * 50,
    };
    for _ in 0..WARMUP * 4 {
        draw(&mut p, &sparse, (1280, 800), &need);
    }
    assert_eq!(
        draw(&mut p, &sparse, (1280, 800), &need).1,
        Observed::Fitted
    );
    let dense = layout(20_000, 40);
    let rule = BumpSizes::initial(&dense, 0, 1280, 800, u64::MAX);
    let given = p.frame_sizes(&dense, 0, 1280, 800, u64::MAX);
    // Its rule, no more (the sparse ratio) and no less (the part of a
    // ceiling past a rule never takes it under the rule).
    assert_eq!(given.lines, rule.lines);
}
