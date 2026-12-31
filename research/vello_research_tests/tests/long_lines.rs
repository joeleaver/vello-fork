// Copyright 2026 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! An edge that starts more than 65536 tiles (a million pixels) outside the
//! target is drawn where it is (rinch #4013), as the same edge starting close
//! by is.
//!
//! A line's segments are numbered from its top end, in 16 bits. Before the
//! fix the number of one further along ran into the bits beside it, and the
//! segment was written to another tile's place: the tiles an edge passed
//! through were drawn as if it did not.

use vello::Scene;
use vello::kurbo::{Affine, BezPath, Rect, Shape};
use vello::peniko::{Color, Fill, color::palette};
use vello_research_tests::{TestParams, render_then_debug_sync};

/// The target's side, in pixels: three tiles.
const SIDE: u32 = 48;
/// Far outside the target, and near: both past every pixel of it.
const FAR: f64 = 1.0e7;
const NEAR: f64 = 200.0;

/// White clipped to `shape`, over black.
fn render(name: &str, shape: &BezPath, use_cpu: bool) -> Vec<u8> {
    let everything = Rect::new(0.0, 0.0, f64::from(SIDE), f64::from(SIDE));
    let white = palette::css::WHITE;
    let mut scene = Scene::new();
    // A path before and one after: theirs are the segments overwritten.
    let grey = Color::from_rgb8(90, 90, 90);
    let small = Rect::new(2.0, 2.0, 46.0, 7.5);
    scene.fill(Fill::NonZero, Affine::IDENTITY, grey, None, &small);
    scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, shape);
    scene.fill(Fill::NonZero, Affine::IDENTITY, white, None, &everything);
    scene.pop_layer();
    let small = Rect::new(2.0, 40.5, 46.0, 45.0);
    scene.fill(Fill::NonZero, Affine::IDENTITY, grey, None, &small);
    let mut params = TestParams::new(name, SIDE, SIDE);
    params.base_color = Some(Color::BLACK);
    params.use_cpu = use_cpu;
    let image = render_then_debug_sync(&scene, &params).unwrap();
    image.data.data().to_vec()
}

#[test]
#[cfg_attr(skip_gpu_tests, ignore)]
fn edges_from_far_outside_are_drawn_where_they_are() {
    // Each shape with its open ends `reach` away, and the levels it may be
    // off by. The leaning ones start two million pixels out, where an f32
    // steps by an eighth of a pixel, and are up to 16 levels off.
    let rect = |x0, y0, x1, y1| Rect::new(x0, y0, x1, y1).to_path(0.1);
    let slanted = |r: f64, across: f64| {
        // A band 14 px wide through the middle, leaning `across` a unit down.
        let r = r.min(2.0e6);
        let mut p = BezPath::new();
        p.move_to((17.0 - across * r, 24.0 - r));
        p.line_to((31.0 - across * r, 24.0 - r));
        p.line_to((31.0 + across * r, 24.0 + r));
        p.line_to((17.0 + across * r, 24.0 + r));
        p.close_path();
        p
    };
    type Make<'a> = &'a dyn Fn(f64) -> BezPath;
    let shapes: [(&str, u8, Make<'_>); 7] = [
        ("tall", 0, &|r| rect(9.0, -r, 37.25, r)),
        ("tall_on_tiles", 0, &|r| rect(16.0, -r, 32.0, r)),
        ("wide", 0, &|r| rect(-r, 9.0, r, 37.25)),
        ("both", 0, &|r| rect(9.5, -r, r, 37.0)),
        ("up_and_left", 0, &|r| rect(-r, -r, 37.0, 9.5)),
        ("leaning_right", 24, &|r| slanted(r, 0.125)),
        ("leaning_left", 24, &|r| slanted(r, -0.75)),
    ];
    let mut wrong = Vec::new();
    for (name, tolerance, shape) in shapes {
        for use_cpu in [false, true] {
            let got = render(name, &shape(FAR), use_cpu);
            let want = render(name, &shape(NEAR), use_cpu);
            let off = got.iter().zip(&want).map(|(g, w)| g.abs_diff(*w));
            let (count, most) = off.fold((0, 0), |(n, most), d| {
                (n + u32::from(d > tolerance), most.max(d))
            });
            if count > 0 {
                wrong.push(format!(
                    "{name}, cpu {use_cpu}: {count} channels, by up to {most}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
