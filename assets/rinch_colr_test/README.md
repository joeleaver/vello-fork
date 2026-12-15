# Rinch COLR test face

`RinchColrTest.ttf` is the fixture face of rinch's COLR tests, copied
byte for byte from rinch's `crates/rinch-dom/assets/fonts/colr-test/`, where
its generator `make_colr_font.py` (fontTools 4.67.0, deterministic) lists every
glyph. It is generated, not subset from a real font, so each glyph's pixels are
known by construction. No outside font data is in it; it is under this
repository's licence.

Units: 1000 per em. The glyphs the tests draw (`colr_composite_sweep.rs`,
`colr_spec_coverage.rs` and `gradient_pixel_centres.rs` in
`vello_research_tests/tests`; palette 0: red, blue, green, grey 128,
steel (51, 128, 204), rose (153, 102, 102)):

- U+E101 `clear`: red box backdrop, blue box source, `clear` (blank).
- U+E102 `destout`: red box as backdrop and source, `dest_out` (blank).
- U+E106 `radial`: the box filled by a radial gradient, red at the centre
  (500, 400) radius 0, to blue at radius 400, pad.
- U+E107 `sweep`: the box (100, 0)-(900, 800) filled by a sweep gradient about
  (500, 400), 0 to 360 degrees counter-clockwise, red to blue, pad.
- U+E10B `repeat`: the box filled by a linear gradient, red at x = 100 to
  blue at x = 300, `repeat`. U+E10C `reflect`: the same, `reflect`.
- U+E10D `multiply`: red box backdrop, grey box source, `multiply`.
- U+E10E `screen`: the same, `screen`.
- U+E119 `clip_fill`: a ClipBox over the box, and the box clipping a
  `src_over` composite of a red source over a blue backdrop, each a solid
  filling the clip (skrifa sends them as bare `fill`s): red.
- U+E11A `sweep_fill`: the `sweep` as the source of a `src_over` composite
  over a blue backdrop, under the box as a clip glyph (a bare `fill`).
- U+E11B `sweep_transform`: the `sweep` under a `PaintTransform` about the
  centre (xx 0, yx 0.5, xy -1, yy 0): a brush transform.
- U+E11C `sweep_start`: 90 to 270 degrees, pad.
- U+E11D `sweep_repeat`: 0 to 90 degrees, `repeat`. U+E11E
  `sweep_reflect`: the same, `reflect`.
- U+E130 `clip_inner`: as `clip_fill`, but its ClipBox (300, 200)-(800, 500)
  lies inside the box and off its centre: red over the ClipBox only.
- U+E11F `clip_nested`: no ClipBox; a `PaintScaleAroundCenter` by 0.5 about
  the centre of a `PaintColrGlyph` of `clip_inner`, whose ClipBox is pushed
  under the scale: red over (400, 300)-(650, 450). U+E12D
  `clip_nested_boxed`: the same under a ClipBox over (100, 0)-(500, 800),
  which crosses the inner one: red over (400, 300)-(500, 450).
- U+E120 to U+E12C: a steel box source over a rose box backdrop, in
  `overlay`, `darken`, `lighten`, `color_dodge`, `color_burn`, `hard_light`,
  `soft_light`, `difference`, `exclusion`, `hsl_hue`, `hsl_saturation`,
  `hsl_color` and `hsl_luminosity`.
- U+E12E `clip_unboxed`: `clip_fill` with no ClipBox: red over the box.
- U+E12F `sweep_flat`: the box filled by a sweep about (500, 400) from 90
  to 90 degrees, pad, red to blue: start and end coincide (rinch #3593).
- U+E131 to U+E137: a blue source at alpha 0.6 over (400, 0)-(900, 800)
  composited onto a red backdrop at alpha 0.8 over (100, 0)-(600, 800), in
  `src`, `dest`, `src_atop`, `dest_atop`, `plus`, `dest_over` and `clear`
  (rinch #3600).
