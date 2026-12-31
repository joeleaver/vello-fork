// Copyright 2022 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT OR Unlicense

// Segments laid out for contiguous storage
struct Segment {
    // Points are relative to tile origin
    point0: vec2<f32>,
    point1: vec2<f32>,
    y_edge: f32,
}

// A line segment produced by flattening and ready for rasterization.
//
// The name is perhaps too playful, but reflects the fact that these
// lines are completely unordered. They will flow through coarse path
// rasterization, then the per-tile segments will be scatter-written into
// segment storage so that each (tile, path) tuple gets a contiguous
// slice of segments.
struct LineSoup {
    path_ix: u32,
    // Note: this creates an alignment gap. Don't worry about
    // this now, but maybe move to scalars.
    p0: vec2<f32>,
    p1: vec2<f32>,
}

// An intermediate data structure for sorting tile segments.
struct SegmentCount {
    // Reference to element of LineSoup array
    line_ix: u32,
    // Two count values packed into a single u32
    // Lower 16 bits: index of segment within line, less `line_first_step`
    // Upper 16 bits: index of segment within segment slice
    counts: u32,
}

// How many of a line's steps (tiles, from its top end) come before any that can
// be in `bbox`, its path's tiles. `x0` and `y0` are the line's first tile.
//
// A step's index is packed in 16 bits, and a line that starts far above or
// beside the target reaches it after more steps than that: 65536 tiles are a
// million pixels. Counted from here, an index is less than the bbox's width
// and height together. Two steps short, so rounding cannot make one negative.
fn line_first_step(x0: f32, y0: f32, is_positive_slope: bool, bbox: vec4<i32>) -> u32 {
    let above = f32(bbox.y) - y0;
    let beside = select(x0 - f32(bbox.z), f32(bbox.x) - x0, is_positive_slope);
    return u32(max(above - 1.0, 0.0)) + u32(max(beside - 1.0, 0.0));
}
