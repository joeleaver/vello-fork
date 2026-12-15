# Rinch COLR test face

`RinchColrTest.ttf` is the fixture face of rinch's COLR tests, copied
byte for byte from rinch's `crates/rinch-dom/assets/fonts/colr-test/`, where
its generator `make_colr_font.py` (fontTools 4.67.0, deterministic) lists every
glyph. It is generated, not subset from a real font, so each glyph's pixels are
known by construction. No outside font data is in it; it is under this
repository's licence.

Units: 1000 per em. The glyphs `vello_research_tests/tests/colr_composite_sweep.rs`
draws (palette 0: red, blue, green, grey 128):

- U+E101 `clear`: red box backdrop, blue box source, `clear` (blank).
- U+E102 `destout`: red box as backdrop and source, `dest_out` (blank).
- U+E107 `sweep`: the box (100, 0)-(900, 800) filled by a sweep gradient about
  (500, 400), 0 to 360 degrees counter-clockwise, red to blue, pad.
- U+E10D `multiply`: red box backdrop, grey box source, `multiply`.
- U+E10E `screen`: the same, `screen`.
- U+E119 `clip_fill`: a ClipBox over the box, and the box clipping a
  `src_over` composite of a red source over a blue backdrop, each a solid
  filling the clip (skrifa sends them as bare `fill`s): red.
