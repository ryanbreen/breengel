# BreenGL: the written contract

This is the contract that the suite (`crates/suite`) cites. It fixes the 2D library, its text, font,
picture, and widget layers, and the window events, to the precision that the cases need: the calls, the formula or
the table that the expected pixels come from, the bounds of the parsers, and the errors. It holds on every system.

It was written for Breenix, where BreenGL began. Breenix's kernel has parts of its own that no other system has: the
window system call, the compositor's side of it, the readback of the screen, and the stage on which its suites run. Those are
sections 17, 18, and 20 to 24 of [Breenix's copy](https://github.com/ryanbreen/breenix/blob/main/docs/gui/breengel.md),
and the numbers are left free here, so that a citation means the same in both. What another system does in their place is in
[backends.md](backends.md), and the stream that carries every drawing is in [stream.md](stream.md).

Each case's failure message names the section it checks. A case whose layer is not present fails with a
message naming the missing piece and its section, never skips, and never passes because a layer is missing.

## 1. Conventions

- **Integers.** Public geometry is `i32`. Every coordinate computation (an end `x + w`, a product
  `stride × y`) is done in `i64` or checked arithmetic, so no input wraps.
- **Rectangles** are `(x, y, w, h)` and half-open: they cover the pixels `x ≤ px < x + w`, `y ≤ py < y + h`.
  A rectangle with `w ≤ 0` or `h ≤ 0` is empty. `A ∩ B` is the usual intersection; an empty intersection is
  empty whatever its corner.
- **Colors.** `Color { r, g, b }` is an opaque straight color. A premultiplied color is `(b, g, r, a)`
  with each color channel ≤ `a`.
- **Rounding.** `div255(x) = (x + 128 + ((x + 128) >> 8)) >> 8`, the exact round-to-nearest of `x / 255` for
  `0 ≤ x ≤ 65025`. `round_half_away(n / d)` rounds a rational to the nearest integer, halves away from zero,
  computed exactly in integers.
- **Errors** of a system are `breengel_system::Errno` (section 25). Library
  errors are the enums named in each section.
- **Expectations** come from this document's literal tables and formulas, from independent fixtures whose
  provenance is recorded here, or from a lower layer whose own cases certify it first. The code
  under test never produces its own expectation.

## 2. Pixels and alpha

- **Formats.** A 4-byte pixel is stored `B, G, R, X` when the surface is BGR (the canonical format,
  BGRX8888) and `R, G, B, X` when it is not. A 3-byte pixel is `B, G, R` or `R, G, B` the same way. The
  BGR flag swaps the order of the three color bytes and changes nothing else. Render targets use the
  GPU profile's B8G8R8A8 or R8G8B8A8 formats; three-byte formats exist only for upload and
  conversion of completed readback into capture/encoding output, never as render targets.
- **X byte.** Every primitive writes the X byte of a 4-byte opaque pixel as `0xFF`. Every capture and
  every comparison normalizes X to `0xFF` first (section 20.1), so a case that compares colors compares the
  three color bytes. `raster/x-byte` checks X itself.
- **Premultiplied surfaces** are BGRA8888; a valid pixel has each color channel ≤ alpha, and fully
  transparent is all zero.
- **Premultiplying** a straight color `c` with alpha `a` gives `div255(c × a)`. It is applied exactly once,
  at the API boundary that accepts straight color (`blit_straight`, section 5.8).
- **Source-over** on premultiplied values: `out_c = s_c + div255(d_c × (255 − s_a))` and
  `out_a = s_a + div255(d_a × (255 − s_a))`. For valid inputs the result never exceeds 255; no saturation
  is applied. Literal results (`raster/alpha-over-examples`):

  | source `(c, a)` | destination `(c, a)` | `out_c` | `out_a` |
  |---|---|---|---|
  | (128, 128) | (0, 255) | 128 | 255 |
  | (128, 128) | (255, 255) | 255 | 255 |
  | (64, 128) | (200, 255) | 164 | 255 |
  | (64, 128) | (100, 100) | 114 | 178 |
  | (0, 0) | (77, 77) | 77 | 77 |
  | (200, 255) | (13, 50) | 200 | 255 |

- **Alpha extremes.** A source with alpha 255 replaces the destination; a source with alpha 0 (and so all
  zero) leaves it unchanged.
- **Coverage blend** of an opaque foreground `f` over a background `b` with 8-bit coverage `a` (anti-aliased
  text): `out = div255(f × a + b × (255 − a))` per channel. `a = 255` gives `f`; `a = 0` leaves `b`. LCD
  text applies the same blend per channel with that channel's coverage.
- **16-bit to 8-bit** (PNG): `(v × 255 + 32767) / 65535`, integer division.
- **API** (`libgfx::alpha`): `div255(x: u32) -> u8`, `premultiply(c: u8, a: u8) -> u8`,
  `over(src: [u8; 4], dst: [u8; 4]) -> [u8; 4]` (BGRA premultiplied), `blend(f: Color, b: Color, a: u8) ->
  Color` (the coverage blend).

## 3. Surfaces

Surfaces own GPU targets, created through BGL on syscall 416, not CPU pixel mappings.
`RESOURCE_CREATE` with kind target creates distinct, zeroed resource handles; the device maximum
reported by `CAPS` (capped at 16,384) bounds each dimension. Empty dimensions, dimensions past
that maximum and unsupported render formats are EINVAL (the library reports Empty, TooLarge
and Format respectively). Null and Misaligned are no longer surface errors: no pixel pointer
is accepted. A handle is never an address. Guest backing is charged to `RLIMIT_AS` and the
process GPU quota; `COUNTERS.resource_bytes` and resource count return exactly to baseline
when destruction and the final device unref complete, within the one-second release window.
A resource can retain its backing after handle destruction while a holder exists (§17.3).

`UPLOAD` accepts padded rows, including three-byte RGB/BGR input; `READBACK` returns canonical
four-byte rows, which may be converted to three-byte capture/encoding output. Conversion
layouts retain StrideTooShort for stride below width × bpp and SizeOverflow for
stride × height above 2³¹ − 1 or overflowing; these are checked before memory access. Neither transfer
reads or writes the caller's row padding. User buffers are guarded on both sides; extreme
rectangles cannot escape those buffers. Device draws preserve a separate canary target and the
caller clip. Clipped row copies upload whole pixels and use a clipped GPU copy; a rectangle
starting at the row end writes nothing and never wraps into another row (§5.9).

## 4. Clipping

The clip stack emits GPU scissors; every pixel-set rule below is unchanged.

- Every primitive draws only inside the surface and inside the current clip.
- `push_clip(rect)` sets the clip to the intersection of `rect` and the current clip; `pop_clip()` restores
  the clip before the matching push. With no clip pushed the clip is the whole surface. An empty clip draws
  nothing and marks no damage (section 6).
- Coordinates anywhere in `i32` are valid input: a primitive clips against the surface and the clip in
  `i64`, and never wraps an end coordinate into the surface (`raster/fill-rect-overflow`).

## 5. Primitives

All coordinates and expected pixel sets below stand. Rectangles use `solid`; lines, filled
and outlined circles, rounded rectangles and gradients use their corresponding profile
predicate pipelines. Blits use `copy`, `copy_scaled`, `over` or `over_straight`; single pixels
are one solid instance and clear is a GPU clear. No primitive produces CPU pixels. The closed
forms are derived below; they implement the tables below without walking an
unclipped path. The midpoint-circle predicate uses the exact integer closed form specified
there and its eightfold symmetry, so the literal octant table remains its independent oracle.

A shape, a picture, or a letter of the 5 × 7 font has any size that fits its surface. One that is more than half of a stream's
work ([stream.md](stream.md)) is cut into bands of rows, or of parts of a row, and a pixel's color depends on the parameters alone, so
the pixels are the same. At 7680 × 4320 a gradient is 1,080 bands, and a fill is one instance. `crates/suite/tests/large.rs` draws
with each call at four sizes of a window.

All primitives write opaque pixels (section 2) unless they say otherwise, and change exactly the pixels given
here, intersected with the surface and the clip.

### 5.1 `fill_rect(fb, x, y, w, h, color)`

The pixels of the half-open rectangle `(x, y, w, h)`. Nothing when `w ≤ 0` or `h ≤ 0`.

`fill_rects(fb, rects, color)` does that for each of `rects`, in one draw. `clear_rects(fb, rects)` makes their
pixels transparent instead, on a surface with premultiplied alpha.

### 5.2 `draw_rect(fb, x, y, w, h, color)`

The one-pixel perimeter: the pixels of `(x, y, w, h)` that are not in `(x + 1, y + 1, w − 2, h − 2)`.
Nothing when `w ≤ 0` or `h ≤ 0`.

### 5.3 `draw_line(fb, x0, y0, x1, y1, color)`

The pixels walked by this integer algorithm, both endpoints included:

```text
dx = |x1 − x0|, dy = −|y1 − y0|, sx = (x0 < x1 ? 1 : −1), sy = (y0 < y1 ? 1 : −1), err = dx + dy
loop: plot (x, y); if (x, y) = (x1, y1) stop
      e2 = 2·err; if e2 ≥ dy { err += dy; x += sx }; if e2 ≤ dx { err += dx; y += sy }
```

A line crossing the edges writes exactly the in-surface, in-clip pixels of its unclipped path
(`raster/line-clip`), with work bounded by section 7, so a line between far-away points is clipped
before it is walked. Literal tables (`raster/line-bresenham`), in walk order:

| Line | Pixels |
|---|---|
| `0,0 → 7,3` | (0,0) (1,0) (2,1) (3,1) (4,2) (5,2) (6,3) (7,3) |
| `7,3 → 0,0` | (7,3) (6,3) (5,2) (4,2) (3,1) (2,1) (1,0) (0,0) |
| `0,0 → 3,7` | (0,0) (0,1) (1,2) (1,3) (2,4) (2,5) (3,6) (3,7) |
| `3,7 → 0,0` | (3,7) (3,6) (2,5) (2,4) (1,3) (1,2) (0,1) (0,0) |
| `0,0 → 5,5` | (0,0) (1,1) (2,2) (3,3) (4,4) (5,5) |
| `0,5 → 5,0` | (0,5) (1,4) (2,3) (3,2) (4,1) (5,0) |
| `0,0 → 9,2` | (0,0) (1,0) (2,0) (3,1) (4,1) (5,1) (6,1) (7,2) (8,2) (9,2) |
| `2,9 → 0,0` | (2,9) (2,8) (2,7) (1,6) (1,5) (1,4) (1,3) (0,2) (0,1) (0,0) |

A horizontal or vertical line covers exactly its span, endpoints included (`raster/line-axes`).

### 5.4 `fill_circle(fb, cx, cy, r, color)`

The pixels `(x, y)` with `(x − cx)² + (y − cy)² ≤ r²`, computed in `i64`. `r = 0` is the center pixel;
`r < 0` draws nothing. A circle partly or wholly off any edge writes nothing outside the surface
(`raster/circle-fill-offscreen-left`).

### 5.5 `draw_circle(fb, cx, cy, r, color)`

The GPU predicate reflects a candidate into `X ≥ Y ≥ 0`. For r ≥ 1 it selects exactly
`X² − X + Y² ≤ r² < (X+1)² − (X+1) + Y²`, using two-word integers after bounding both
absolute offsets by r. At Y=0 the largest satisfying X is r. For X≥1 the expression is
strictly increasing, so that largest X is unique. Advancing Y changes the expression by
`2Y+1`; decrementing X changes it by `−2X+2`. These are precisely the midpoint walk's
error increments, retaining equality on the lower side. Induction therefore yields the
same X for each Y until X<Y. Reflection yields its eight symmetric pixels. Radius zero
selects the center and negative radii select nothing. The literal table below is the independent check.

The midpoint circle. For `r ≥ 1` the first octant is walked from `(r, 0)`:

```text
x = r, y = 0, d = 1 − r
while x ≥ y: record (x, y); y += 1; if d ≤ 0 { d += 2y + 1 } else { x −= 1; d += 2(y − x) + 1 }
```

and the circle is the eight-fold symmetric set of every recorded `(x, y)`: `(cx ± x, cy ± y)` and
`(cx ± y, cy ± x)`. `r = 0` is the center pixel; `r < 0` draws nothing. The recorded `x` for `y = 0, 1, …`,
per radius (`raster/circle-outline`):

| r | first-octant x for y = 0, 1, … |
|---|---|
| 0 | 0 |
| 1 | 1 1 |
| 2 | 2 2 |
| 3 | 3 3 2 |
| 4 | 4 4 4 3 |
| 5 | 5 5 5 4 |
| 6 | 6 6 6 5 5 |
| 7 | 7 7 7 6 6 5 |
| 8 | 8 8 8 7 7 6 |
| 9 | 9 9 9 9 8 8 7 |
| 10 | 10 10 10 10 9 9 8 7 |
| 11 | 11 11 11 11 10 10 9 9 8 |
| 12 | 12 12 12 12 11 11 10 10 9 |
| 13 | 13 13 13 13 12 12 12 11 10 9 |
| 14 | 14 14 14 14 13 13 13 12 12 11 10 |
| 15 | 15 15 15 15 14 14 14 13 13 12 11 |
| 16 | 16 16 16 16 16 15 15 14 14 13 13 12 |
| 17 | 17 17 17 17 17 16 16 16 15 14 14 13 12 |
| 18 | 18 18 18 18 18 17 17 17 16 16 15 14 13 |
| 19 | 19 19 19 19 19 18 18 18 17 17 16 16 15 14 |
| 20 | 20 20 20 20 20 19 19 19 18 18 17 17 16 15 14 |
| 21 | 21 21 21 21 21 20 20 20 19 19 18 18 17 17 16 15 |
| 22 | 22 22 22 22 22 21 21 21 21 20 20 19 18 18 17 16 |
| 23 | 23 23 23 23 23 22 22 22 22 21 21 20 20 19 18 17 17 |
| 24 | 24 24 24 24 24 23 23 23 23 22 22 21 21 20 20 19 18 17 |
| 25 | 25 25 25 25 25 25 24 24 24 23 23 22 22 21 21 20 19 18 |
| 26 | 26 26 26 26 26 26 25 25 25 24 24 24 23 23 22 21 21 20 19 |
| 27 | 27 27 27 27 27 27 26 26 26 25 25 25 24 24 23 22 22 21 20 19 |
| 28 | 28 28 28 28 28 28 27 27 27 27 26 26 25 25 24 24 23 22 21 21 20 |
| 29 | 29 29 29 29 29 29 28 28 28 28 27 27 26 26 25 25 24 24 23 22 21 |
| 30 | 30 30 30 30 30 30 29 29 29 29 28 28 28 27 27 26 25 25 24 23 22 21 |
| 31 | 31 31 31 31 31 31 30 30 30 30 29 29 29 28 28 27 27 26 25 25 24 23 22 |
| 32 | 32 32 32 32 32 32 31 31 31 31 30 30 30 29 29 28 28 27 26 26 25 24 23 |
| 33 | 33 33 33 33 33 33 32 32 32 32 31 31 31 30 30 29 29 28 28 27 26 25 25 24 |
| 34 | 34 34 34 34 34 34 33 33 33 33 33 32 32 31 31 31 30 29 29 28 28 27 26 25 24 |
| 35 | 35 35 35 35 35 35 34 34 34 34 34 33 33 33 32 32 31 31 30 29 29 28 27 26 25 25 |
| 36 | 36 36 36 36 36 36 36 35 35 35 35 34 34 34 33 33 32 32 31 31 30 29 29 28 27 26 |
| 37 | 37 37 37 37 37 37 37 36 36 36 36 35 35 35 34 34 33 33 32 32 31 30 30 29 28 27 26 |
| 38 | 38 38 38 38 38 38 38 37 37 37 37 36 36 36 35 35 34 34 33 33 32 32 31 30 29 29 28 27 |
| 39 | 39 39 39 39 39 39 39 38 38 38 38 37 37 37 36 36 36 35 35 34 33 33 32 32 31 30 29 28 |
| 40 | 40 40 40 40 40 40 40 39 39 39 39 38 38 38 37 37 37 36 36 35 35 34 33 33 32 31 30 30 29 |

### 5.6 `rounded_rect(fb, x, y, w, h, radius, color)`

The pixels of `(x, y, w, h)`, except in the four `r × r` corner squares, where `r = min(radius, w / 2, h / 2)`.
In the top-left square (`x ≤ px < x + r`, `y ≤ py < y + r`) a pixel is drawn when
`(2(x + r − px) − 1)² + (2(y + r − py) − 1)² ≤ (2r)²`, which tests the pixel's center against the quarter
circle of radius `r` centered on the square's inner corner; the other three corners mirror it. `r ≤ 0` is a
plain `fill_rect`.

### 5.7 `gradient_v(fb, x, y, w, h, top, bottom)`

Row `i` of `(x, y, w, h)` (`0 ≤ i < h`) is one color; each channel is
`(top × (h − 1 − i) + bottom × i + (h − 1) / 2) / (h − 1)` in integer division, and `top` when `h = 1`.

### 5.8 Blits

- `blit(dst, src, x, y)`: destination pixel `(x + i, y + j)` becomes source pixel `(i, j)`, converted between
  formats by channel, for every source pixel whose destination is inside the surface and clip.
- `blit_over(dst, src, x, y)`: `src` is premultiplied BGRA; each destination pixel becomes `over(src, dst)`.
- `blit_straight(dst, src, x, y)`: `src` is straight-alpha RGBA; each source pixel is premultiplied once
  (section 2) and then blended with `over`.
- `blit_scaled(dst, src, x, y, n)`, `n ≥ 1`: source pixel `(i, j)` fills the `n × n` square at
  `(x + i·n, y + j·n)`.
- `blit_parts(dst, src, parts, n)`: each of `parts`, a rectangle of `dst` and a pixel of `src`, shows `src` from
  that pixel on, `n × n` pixels for each, in one draw. What lies outside `src` is left as it is.

### 5.9 Uploaded rows and single pixels

`copy_row_from` and byte-granular partial pixels leave the drawing API. A whole-pixel upload
followed by a GPU region copy clips to the destination row and clip. Uploading eight pixels
and copying them at (5,1) into an 8×4 destination changes exactly pixels (5..8,1); the same
copy at x=8 changes nothing. No row wrap or padding access is permitted.
`put_pixel` emits a single solid instance; pixels can be read only from completed device
readback. `clear` fills the current clip on the GPU.

## 6. Damage

Damage means *written*, not *changed*: a primitive marks the rectangle of the pixels it may write after
clipping, even when it writes the color already there. A draw clipped to nothing marks nothing. A surface
accumulates one bounding rectangle, the union of every mark since it was last taken;
`take_dirty() -> Option<DirtyRect>` returns it and resets it to nothing.

| Primitive | Rectangle marked (then intersected with the surface and clip) |
|---|---|
| `put_pixel(x, y)` | `(x, y, 1, 1)` |
| `fill_rect`, `draw_rect`, `rounded_rect`, `gradient_v` `(x, y, w, h)` | `(x, y, w, h)` |
| `draw_line(x0, y0, x1, y1)` | `(min(x0, x1), min(y0, y1), |x1 − x0| + 1, |y1 − y0| + 1)` |
| `fill_circle`, `draw_circle` `(cx, cy, r ≥ 0)` | `(cx − r, cy − r, 2r + 1, 2r + 1)` |
| blits at `(x, y)` of a `w × h` source, scale `n` | `(x, y, w·n, h·n)` |
| `fill_rects`, `clear_rects`, `blit_parts` | the union of the visible rectangles |
| uploaded row copy at `(x, y)` of `k` whole pixels | `(x, y, k, 1)` |
| `clear` | the clip |
| text | the union of every drawn glyph's bitmap rectangle |

`raster/damage-sound` checks soundness: over a seeded random scene, every pixel that changed lies inside
the accumulated rectangle.

## 7. Work counters and raster bounds

`libgfx::work`, `libfont::work` and `libimg::work` each keep an always-on step counter: `reset()` and
`steps() -> u64`. A step is one iteration of any loop, including iterations that reject or skip, and one call
of any recursive function. Allocations are counted by the suite's own global allocator
wrapper, which counts calls and bytes per thread.

| Work | Bound |
|---|---|
| a raster primitive at any coordinates | CPU geometry setup at most 64 steps per primitive (a text run is one primitive per glyph); emitted fragment area at most the clipped bounding rectangle; work estimate at most that area times the pipeline weight plus its required blend-copy area; a wholly clipped primitive emits no draw or work | 
| font load | at most `16 × file bytes + 65,536` steps and `2 × file bytes + 64 KiB` allocated |
| one glyph's outline | compound depth ≤ 8, ≤ 256 components, ≤ 65,535 points and no more than maxp declares (`maxPoints` for a simple glyph, `maxCompositePoints` for a compound after expansion), ≤ `16 × glyph bytes + 8 × P + 4,096` steps for its `P` points after compound expansion, ≤ `64 × points + 64 KiB` allocated |
| one glyph's flattening | quadratic subdivision depth ≤ 9 (≤ 512 segments per curve), ≤ 65,536 segments per glyph (else `GlyphTooComplex`), ≤ `1,028 × P` steps for `P` points after compound expansion |
| one glyph's rasterization at `s` px | target ≤ `4s × 4s`; CPU crossings and sort ≤ `E + H × (8E × (3 + ⌈log₂(E + 1)⌉) + 17) + 64` steps; GPU fragment work is the `coverage_spans` formula of `breengel-stream`, including its blend copy. The existing allocation bound `H × C + 4C + 48E + 4,096` and admission test against the original total bound 2²⁸ remain; GlyphTooExpensive precedes all crossing, raster and device work | 
| inflate | ≤ `4 × output + 16 × input + 1,024 × blocks` steps; 32 KiB window plus ≤ 64 KiB of tables besides the caller's output |
| image dimensions (BMP, PNG decode and encode) | width and height ≤ 16,384 and `width × height` ≤ 16,777,216, checked before any allocation |
| PNG decompressed size | rejected at the first byte beyond `rows × (1 + row bytes)` for the image's own dimensions, per pass for Adam7 |

**The independent square.** Four independently specified edges surround a 1,022 px square
at (1,1) within a 1,024×1,024 target. The CPU crossing bound is **214,084**, with at least
8,192 sub-scanline visits. There are 16 crossings per interior row, on 1,022 rows. The exact
GPU estimate is `p × (1024² + 1024 × 16 × 1022) + 1024²` = `p` × **17,793,024** + 1,048,576, where `p` is a crossing's price in [stream.md](stream.md), including
the blend copy. It is summed over submissions individually below the unchanged 2³¹ cap.
Neither omitting CPU crossing/sort work nor omitting GPU span fill can satisfy both checks.

**GPU-only enforcement.** `COUNTERS` records upload bytes by Image/Fixture and instances,
fragment area and work estimate. Primitive output has zero Image uploads; only
declared static source tables may upload as Fixture, whole and byte-identical by content
comparison, with the content hash recorded. Any other CPU pixel upload, under any purpose,
fails `raster/cpu-pixels-zero`. Clipped or culled runs and once-per-context table uploads
need no per-run byte equality or per-case byte allowance. A draw must
actually reach the GPU and stay within its constant instance budget. The same accounting
guard refuses planted renamed CPU-fill uploads (`cpu-image`), per-pixel solid draws
(`cpu-instances`), and a passing case's uploaded expected image (`passing-oracle`). A host
structure check in Breenix also refuses the raw mutable-pixel library fixture and forbidden
`libgfx-ref` consumers. Expected/diff image uploads are allowed
only as labeled failure artifacts, never as the passing actual image.

## 8. Text

### 8.1 The 5×7 bitmap font (`libgfx::font`)

These tables and checks stand, drawn by GPU `bitmap_text`.

`draw_char(fb, byte, x, y, color, scale)`, `draw_text(fb, bytes, x, y, color, scale)`,
`text_width(bytes, scale)`. A glyph is seven row bytes; pixel `(col, row)`, `0 ≤ col < 5`, is set when bit
`0x10 >> col` of row byte `row` is set, and is drawn as the `scale × scale` square at
`(x + col·scale, y + row·scale)`. Glyphs advance `6 × scale`. `text_width` of `n ≥ 1` bytes is
`(n − 1) × 6 × scale + 5 × scale`, and 0 for none. A byte without a glyph draws the **replacement box**: all
seven rows `0x1F`. Literal glyphs the cases use:

| Byte | Rows |
|---|---|
| `A` | 0E 11 11 1F 11 11 11 |
| `0` | 0E 11 13 15 19 11 0E |
| `1` | 04 0C 04 04 04 04 0E |
| `/` | 01 02 02 04 08 08 10 |
| replacement | 1F 1F 1F 1F 1F 1F 1F |

### 8.2 The 16 px anti-aliased bitmap font (`libgfx::bitmap_font`)

These cells and checks stand, drawn by GPU `bitmap_text`.

`draw_char(fb, ch, x, y, fg)` draws the cell (`Regular`, `Size16`) that `crates/console-font` has for `ch`
with its top-left at `(x, y)`, each pixel by the coverage blend (section 2) of `fg` over the pixel already
there. The font's own cell is the reference (`text/noto-ascii`, named for the font used until December 2026): the
suite links the same crate and reads the cell directly. The font has printable ASCII, U+00A1 to U+017F, and
U+FFFD. A character that it lacks draws the cell of `?`. Text is UTF-8: each character takes one cell, and what
is not UTF-8 draws U+FFFD.

### 8.3 TrueType text (`libgfx::ttf_font`, `libfont`)

- **Sizes** are pixels per em. A size below 1 or above 1,024 is rejected: `rasterize_glyph` returns
  `FontError::BadSize` and draws nothing. `size26 = round_half_away(size × 64)`.
- **Advances and kerning** are 26.6 fixed point: `advance26(g) = round_half_away(advance_units(g) × size26 /
  unitsPerEm)` and `kern26(l, r) = round_half_away(kern_units(l, r) × size26 / unitsPerEm)`, using the legacy
  `kern` table's format 0 pairs. `kern_units` sums the pair's values over every horizontal, non-minimum,
  non-cross-stream format 0 subtable in table order; a subtable with the override bit (coverage bit 3)
  replaces the sum so far. Layout is one codepoint at a time: the pen starts at 0, glyph `i` is drawn
  with its origin at `x + floor((pen_i + 32) / 64)`, and `pen_{i+1} = pen_i + advance26(g_i) + kern26(g_i,
  g_{i+1})`. Advances are accumulated in 26.6 and rounded once per glyph position, never truncated per glyph.
- **Width.** `draw_text` returns, and `text_width` equals, `floor((pen_end + 32) / 64)`: the distance from
  the pen start to the end of the last advance, rounded once (`text/ttf-advance`, `ttf-width`,
  `ttf-kerning`).
- **Translation.** A glyph's pixels depend on its pen position only by translation: drawing at
  `(x + dx, y + dy)` moves every pixel by `(dx, dy)`, and text starting off the left or top edge draws exactly
  its visible part (`text/ttf-clip-left`, `ttf-clip-top`). A glyph whose bitmap rectangle, from its record
  header, lies wholly outside the surface or clip is laid out (it still advances the pen) but is not
  rasterized, so text wholly outside rasterizes no glyph.
- **Missing glyphs.** A codepoint the font does not map draws glyph 0 (`.notdef`), never a substitute
  character.
- **UTF-8.** `draw_text_bytes(fb, font, bytes, x, y, size, fg)` decodes UTF-8 and draws one U+FFFD for each
  maximal invalid subpart (Unicode §3.9, "U+FFFD substitution of maximal subparts"), and never panics.
  `draw_text` takes `&str`.
- **Line metrics.** `Font::metrics(size)` returns the hhea ascender, descender and line gap scaled by
  `size / unitsPerEm`; each value rounded to 26.6 (`round_half_away(value × 64)`) equals
  `round_half_away(hhea_value × size26 / unitsPerEm)`.
- **Glyph metrics.** `Font::glyph_metrics(glyph) -> GlyphMetrics { advance, lsb, x_min, y_min, x_max, y_max }`
  in font units, from hmtx and the glyph's bounding box.
- **LCD subpixel** text (`draw_text_subpixel`) samples three columns per pixel and blends per channel.
- **Calls with many arguments.** Text entry points that take ten or more arguments, including trailing `f32`
  or 26.6 values, give the same pixels as the same text drawn through a short call (`text/many-args-abi`;
  the aarch64 code generation defect behind it is recorded in the project's memory as the f32 ABI bug).
- **Non-goals:** shaping (GSUB, GPOS), hinting, bidirectional text, combining-mark positioning, CFF outlines,
  color and bitmap glyphs.

**Normative binary32 coverage order.** CPU crossing preparation visits rows, then sub-scans
0..7 at `row + (sub + 0.5) × (1/8)`, then segments in outline order. It rejects an edge
whose endpoints are both below that y or both at/above it, skips zero dy, and computes
`dy = y1-y0`, `t = (y-y0)/dy`, `x = x0 + t×(x1-x0)` in that order, in binary32. Direction
is +1 for increasing y, otherwise −1. Stable bottom-up merge sort orders equal-x crossings
without changing their source order. No reassociation or fused multiply-add is allowed.
The sorted crossings and directions are uploaded as geometry, not coverage pixels.

GPU `coverage_spans` starts each pixel's accumulator at binary32 zero, visits sub-scans in
that same order and walks their sorted crossings in order with winding initially zero and
fill_start zero. A zero-to-nonzero transition saves x; a nonzero-to-zero transition adds
the span from max(fill_start,0) to min(x,width). A nonzero final winding adds through width.
For each span, right≤left adds nothing; a one-pixel span adds right−left; otherwise the first
pixel adds `(start+1)−left`, interior pixels add 1, and the last adds `right−(end−1)`, with
start=floor(left) and end=min(ceil(right),width). Additions occur in sub-scan and span order.
Conversion is `(coverage × (1/8)) × 255`, binary32 at each operation, clamped at 0/255 and
otherwise truncated to u8. LCD scales segment x by 3 first and applies the identical order.
The frozen CPU reference and four reviewed references remain unchanged; different device
pixels are defects. At display scale 2, text rasterizes at twice its logical size, equals
that size's certified reference and differs from 2× replication. `text/hidpi-sizes`
exercises the production UI text entry point with logical position (16,8) and the theme's
logical 16 px size, and compares with the certified 32 px H at physical (32,16).
The fixture never multiplies the size or position passed to the text stack.

### 8.4 The glyph cache

`CachedFont::new(font, capacity)` caches GPU-atlas glyphs keyed by `(glyph, size26)` and evicts the least
recently used entry when full. `CachedFont::with_default_cache(font)` uses the contract's capacity: at most
256 entries and at most 4 MiB of atlas storage, evicting until both hold. `cache_stats() -> CacheStats { entries,
bytes, hits, misses }` reports the cache. The atlas uses
B8G8R8A8 render targets: GPU draws write coverage into one channel, and no CPU-rasterized
coverage is uploaded. R8 remains sample-only. `bytes` counts actual atlas storage,
four bytes per atlas texel, with rows padded to 256 bytes and the allocation
rounded up to 4 KiB pages. Thus `text/cache-hit` expects the real charge, and `text/cache-bound` requires actual storage above 3 MiB and at most
4 MiB. Both the entry and actual-storage budgets hold after every insertion; unused
atlas space is not hidden from accounting. A glyph served from the cache, or evicted
and rasterized again, is identical to a fresh rasterization.

### 8.5 Reference fonts and their independent tables

The suite reads the fonts in `fonts/`. Their SHA-256 pins (`text/fonts-pinned`):

| File | SHA-256 | unitsPerEm | hhea ascender, descender, lineGap | numberOfHMetrics | numGlyphs |
|---|---|---|---|---|---|
| `DejaVuSansMono.ttf` | `b4a6c3e4faab8773f4ff761d56451646409f29abedd68f05d38c2df667d3c582` | 2048 | 1901, −483, 0 | 4 | 3377 |
| `DejaVuSans.ttf` | `7da195a74c55bef988d0d48f9508bd5d849425c1770dba5d7bfc6ce9ed848954` | 2048 | 1901, −483, 0 | 6238 | 6253 |

The tables below were extracted at authoring time with fontTools 4.62.1, a parser independent of libfont
(provenance: 2026-10-15, from the pinned files above).

- **Metrics** (`text/metrics-independent`): DejaVu Sans Mono, codepoints U+0021 to U+0052. Every glyph has
  advance 1233; glyph ids are `codepoint − 0x1D`. Columns: codepoint, lsb, xMin, yMin, xMax, yMax.

  | cp | lsb | bbox | cp | lsb | bbox | cp | lsb | bbox |
  |---|---|---|---|---|---|---|---|---|
  | 21 | 516 | 516 0 719 1493 | 22 | 338 | 338 938 895 1493 | 23 | 2 | 2 0 1229 1470 |
  | 24 | 190 | 190 −301 1114 1556 | 25 | 33 | 33 0 1200 1432 | 26 | 57 | 57 −29 1221 1520 |
  | 27 | 528 | 528 938 702 1493 | 28 | 426 | 426 −270 885 1554 | 29 | 348 | 348 −270 807 1554 |
  | 2A | 166 | 166 586 1067 1520 | 2B | 88 | 88 113 1145 1171 | 2C | 403 | 403 −287 754 303 |
  | 2D | 356 | 356 479 877 643 | 2E | 489 | 489 0 741 305 | 2F | 102 | 102 −190 1079 1493 |
  | 30 | 133 | 133 −29 1100 1520 | 31 | 246 | 246 0 1094 1493 | 32 | 152 | 152 0 1059 1520 |
  | 33 | 137 | 137 −29 1079 1520 | 34 | 102 | 102 0 1135 1493 | 35 | 143 | 143 −29 1069 1493 |
  | 36 | 133 | 133 −29 1100 1520 | 37 | 139 | 139 0 1079 1493 | 38 | 131 | 131 −29 1102 1520 |
  | 39 | 127 | 127 −29 1094 1520 | 3A | 489 | 489 0 741 1063 | 3B | 403 | 403 −287 754 1063 |
  | 3C | 88 | 88 141 1145 1143 | 3D | 88 | 88 352 1145 930 | 3E | 88 | 88 141 1145 1143 |
  | 3F | 244 | 244 0 1040 1520 | 40 | 27 | 27 −319 1178 1395 | 41 | 37 | 37 0 1196 1493 |
  | 42 | 166 | 166 0 1137 1493 | 43 | 139 | 139 −29 1073 1520 | 44 | 137 | 137 0 1106 1493 |
  | 45 | 197 | 197 0 1102 1493 | 46 | 233 | 233 0 1112 1493 | 47 | 102 | 102 −29 1104 1520 |
  | 48 | 137 | 137 0 1096 1493 | 49 | 201 | 201 0 1030 1493 | 4A | 109 | 109 −29 956 1493 |
  | 4B | 137 | 137 0 1225 1493 | 4C | 215 | 215 0 1139 1493 | 4D | 86 | 86 0 1145 1493 |
  | 4E | 139 | 139 0 1094 1493 | 4F | 117 | 117 −29 1116 1520 | 50 | 197 | 197 0 1141 1493 |
  | 51 | 117 | 117 −270 1116 1520 | 52 | 143 | 143 0 1233 1493 | | | |

- **cmap** (`text/cmap-independent`): DejaVu Sans Mono, 200 codepoints. U+0020 to U+007E map to glyphs 3
  to 97 (`codepoint − 0x1D`); U+00A0 to U+00FF to glyphs 98 to 193 (`codepoint − 0x42`); U+0100 → 194,
  U+2013 → 1822, U+2014 → 1823, U+2018 → 1827, U+2019 → 1828, U+201C → 1831, U+201D → 1832; U+E000 and
  U+10FFFF are unmapped (0).
- **hmtx** (`font-parser/hmtx-compressed`): DejaVu Sans Mono has 4 long metrics for 3,377 glyphs, so every
  glyph from 4 on takes the last long advance (1233) and its own left side bearing from the trailing array.
- **Kerning** (`text/ttf-kerning`): DejaVu Sans maps `A` to glyph 36 and `V` to glyph 57, each advancing
  1401; its `kern` table's pair (36, 57) is −131. At 32 px `size26 = 2048`, so `advance26` = 1401 and
  `kern26` = −131: "AV" is 42 px wide and "A" and "V" are 22 px each.
- **Advances** (`text/ttf-advance`): DejaVu Sans Mono at 16 px has `advance26` = 617 (1233 × 1024 / 2048 =
  616.5, rounded away), so a 200-character line ends at pen 123,400 = 1,928 px. The font has no `kern`
  table.
- **Compound glyphs** (`text/compound-glyph`): `é` (U+00E9) is glyph 171 in both fonts, built from glyph 72
  (`e`) at (0, 0) and glyph 118 (`acute`) at (14, 0) in DejaVu Sans Mono and at (139, 0) in DejaVu Sans.
- **Line metrics** (`text/line-metrics`), 26.6, both fonts: ascent, descent, line gap at 8 px = 475, −121, 0;
  12 px = 713, −181, 0; 16 px = 951, −242, 0; 24 px = 1426, −362, 0; 48 px = 2852, −725, 0.

### 8.6 Reviewed references

Cases whose expectation is a whole rendered scene with no practical formula (`text/raster-identical`,
`ttf-glyph`, `ttf-sizes`, `ttf-subpixel`, `compound-transform`, `icons/assets`) compare against a reviewed PNG
in `crates/suite/frames/`, rendered by `libgfx-ref`, which draws on the CPU. Breenix keeps the record of each review.
Frames saved from runs never become references.

## 9. The UI clock and the font watcher

### 9.1 `breengel::clock`

`breengel::clock::now_ns()` reads the clock page named by `BREENIX_UI_CLOCK` (a file path, mapped shared)
and falls back to `CLOCK_MONOTONIC` without the variable. The page's first 64 bytes:

| Offset | Field |
|---|---|
| 0 | magic `b"BGCLK001"` |
| 8 | `epoch: u64` |
| 16 | `now_ns: u64` |
| 24 | `wall_base_ns: u64` (2026-01-01 00:00:00 UTC) |
| 32 | `futex: u32` |
| 36 | `participants: u32` |
| 40 | reserved, zero |

The participant table that follows is for tests. The provider counts every real
clock read it makes while a page is set and reports the count as `real_clock_reads` in commit metadata
(`Meta`, section 17.1).

### 9.2 Font configuration

`fonts.conf` is `$BREENIX_CONFIG_ROOT/etc/fonts.conf`, or `/etc/fonts.conf` without the variable. It holds
lines `key=value`; blank lines and lines starting with `#` are ignored. A valid file has each of
`mono.font`, `mono.size`, `display.font` and `display.size` exactly once, sizes from 6 to 72, and ends with a
newline. Anything else is malformed, including a file cut short.

### 9.3 `breengel::font::FontWatcher`

- `FontWatcher::new()` loads the configuration and both fonts. `poll() -> Result<Option<FontChange>,
  FontWatchError>` checks, on the UI clock, at most once per 250 ms: `fonts.conf` and each configured font
  file are compared by inode number, size and modification time, so a replacement by rename (a new inode) is
  always seen.
- A changed, valid configuration or a changed font file is loaded whole; later text uses newly rasterized
  glyphs of the new font or size (the cache is cleared for that font). Mono and display fonts change
  independently.
- A malformed configuration, or a configured font file that is missing or does not parse, keeps every
  previous font in use and returns `FontWatchError::Config` or `FontWatchError::Font(path)`.
- A change made at UI time *t* is in use in a window's first commit for an epoch at or after the first check
  after *t*, whether or not the window receives events (`text/fontwatch-idle`). Breengel delivers
  `Event::FontChanged` to the window when a change is applied.

### 9.4 `breengel::local_time`

The clock in bwm's bar and on the login screen, the dates in Files and Get Info, and the file picker's dates
are local time from one place, `breengel::local_time`. The zone is the system's: `/etc/localtime`, read
with `bu-time`, as `date` and `ls` read it, and again after 10 seconds, so a zone set in Preferences shows
without a restart. The image ships US Eastern time, and an upgrade keeps a machine's own zone. On a system without
that file it is the zone in `/etc/desktop-zone`, one `TZ` value, which has US Eastern time too: an upgrade adds the
file where it is missing and keeps a changed one, and
choosing UTC or US Eastern time (`America/New_York`) in Preferences writes that zone's value to it. Without either file the zone is UTC. When the zone comes from
`/etc/desktop-zone` and is not UTC, bdm, login, su, and sshd give the session a `TZ` with it, so `date` and `ls` agree. A
command in a session that started with that `TZ` keeps it until the next login. The desktop itself does not
read `TZ`.

A time of day has 12 hours, with AM and PM and no leading zero (`4:20:05 PM`), everywhere on the desktop.
`clock.24-hour=true` in `/etc/bwm.conf`, the switch on Preferences' Date & Time page, gives it 24 (`16:20:05`).
`local_time` reads that line again after half a second, so the bar's next tick shows a change. The text itself
comes from one function, `libbui::clock::time_of_day`, which the toolkit's file browser can reach too: an app
gives it `local_time::hours_24()`. File names, logs, and formats that programs read do not use it.

An app that opens the picker or a browser does no work for this: they take the time and the zone from
`breengel::folders::Reader`, and draw again when the local day, the zone, or the 24-hour setting changes. A window that draws dates
itself, as Get Info does, draws again when `local_time::zone()` changes, as it does for either. The offset now does not tell two zones
apart: New York and Lima have the same one in December, and not in July.

## 10. Font parsing

`libfont::Font::parse(bytes) -> Result<Font, FontError>` accepts TrueType outlines (`glyf`) with `head`,
`hhea`, `maxp`, `cmap`, `hmtx`, `loca` and an optional legacy `kern`. A rejection never panics, never reads
outside the input and stays within section 7's bounds. A defect confined to one glyph rejects that glyph
only: `rasterize_glyph` returns the error for it, and every other glyph still works. Rules, with the error
each one gives (`font-parser/*`):

| Input | Scope | Error |
|---|---|---|
| any read past the end of the file or of a table | font | `Truncated` |
| a table record whose offset or length runs past the file | font | `BadTable(tag)` |
| a missing required table | font | `MissingTable(tag)` |
| `unitsPerEm` of 0 or above 16,384 | font | `BadUnitsPerEm` |
| a `loca` entry beyond the `glyf` table | glyph | `GlyphOutOfRange` |
| `loca` entries that decrease | font | `BadLoca` |
| a `loca` length other than `(numGlyphs + 1)` entries | font | `GlyphCountMismatch` |
| cmap format 4: odd `segCountX2`, end codes not increasing, or a last end code other than 0xFFFF | font | `BadCmap` |
| cmap format 4: an `idRangeOffset` that points outside the subtable | font | `BadCmap` |
| cmap format 12: groups unsorted, overlapping, or with start above end | font | `BadCmap` |
| contour end points that do not increase | glyph | `BadGlyph` |
| more points than `maxp.maxPoints` in a simple glyph or `maxp.maxCompositePoints` in a compound after expansion, or above 65,535 | glyph | `TooManyPoints` |
| a flag repeat or coordinate run past the glyph's data or point count, or a compound's instructions (`WE_HAVE_INSTRUCTIONS`) running past its record | glyph | `BadGlyph` |
| compound nesting deeper than 8, or more than 256 components | glyph | `CompoundTooDeep` |
| a compound that refers to itself, directly or through another | glyph | `CompoundCycle` |
| a component index at or above `numGlyphs` | glyph | `BadComponent` |
| `hmtx` shorter than `4 × numberOfHMetrics + 2 × (numGlyphs − numberOfHMetrics)` bytes, or `numberOfHMetrics` of 0 or above `numGlyphs` | font | `BadHmtx` |
| a glyph past the flattening or rasterization bounds of section 7 | glyph | `GlyphTooComplex`, `GlyphTooExpensive` |

A component's offset (`ARGS_ARE_XY_VALUES`) is in the compound's units; with `SCALED_COMPONENT_OFFSET` set and
`UNSCALED_COMPONENT_OFFSET` clear, it is in the component's units and the component's scale or 2×2 transform
applies to it as well (OpenType `glyf`). The cmap subtables read are the first Unicode subtable of each of
formats 4 and 12; a kern subtable's pairs lie within its length (a format 0 subtable of more than 10,920 pairs
cannot state its size in 16 bits, so a length equal to its size modulo 65,536 stands for that size), and a
read past it is `Truncated`.

A valid format 4 cmap with any number of segments, odd counts included (the OpenType specification's
example has 39), maps exactly as the specification describes. A compressed `hmtx` gives glyphs past the
last long metric the last advance and their own left side bearings. The individual `font-parser` cases
build their fonts in the suite from literal tables and require rejection (any `FontError`) of each defect
and correct parsing of each valid variant; `corpus` requires each of its 64 files to give its documented
error. The corpus lives at `testdata/breengel/fonts-corpus/`, with `index.txt` naming each
file's error.

## 11. Inflate and zlib (`libimg::inflate`)

- `inflate(input, limit) -> Result<Vec<u8>, InflateError>` decodes a raw DEFLATE stream (RFC 1951);
  `zlib_decompress(input, limit)` a zlib stream (RFC 1950). `Inflater::new(limit)` with
  `feed(&[u8]) -> Result<(), InflateError>` and `finish() -> Result<Vec<u8>, InflateError>` decodes the same
  stream fed in any pieces, with identical results (`inflate/byte-split`).
- **Blocks**: stored (LEN must equal the one's complement of NLEN, else `BadStoredLength`), fixed Huffman,
  dynamic Huffman; type 3 is `BadBlockType`. Decoding ends after the block with BFINAL set.
- **Codes**: an over-subscribed code-length set is `CodeOversubscribed`. An incomplete code is
  `CodeIncomplete`, except a literal/length or distance code of exactly one one-bit code, which is
  accepted (a block holding only end-of-block decodes to nothing). A block whose distance code lengths are
  all zero (RFC 1951 §3.2.7) decodes its literals, and a length symbol in it is `BadSymbol`. A repeat code
  with no previous length is `RepeatWithoutPrevious`. Literal/length symbols 286 and 287 and distance symbols
  30 and 31 are `BadSymbol`.
- **Matches**: a distance before the start of the output is `DistanceTooFar`; distances up to 32,768 and
  lengths up to 258 decode.
- Allocation failure is `OutOfMemory`; output growth is fallible and does not reserve past `limit`.
- **Ends**: a stream cut off at any byte is `Truncated`. Output past `limit` is `OutputLimit`, and nothing is
  written past the limit.
- **zlib**: a bad header check value, a preset dictionary, a method other than 8 and a window above 32 KiB
  (CINFO > 7) are `BadZlibHeader`, `PresetDictionary`, `BadMethod` and `WindowTooLarge`; a wrong Adler-32 is
  `Adler32Mismatch`.
- **Fixtures** (`inflate/independent-fixtures`): twelve streams made at authoring time by an independent
  encoder, with the bytes it recorded, under `testdata/breengel/inflate/`.

## 12. BMP (`libimg::bmp`)

- `encode_bmp_24(width, height, rgb) -> Vec<u8>` writes a 14-byte `BITMAPFILEHEADER` (`BM`, file size, 0,
  data offset 54), a 40-byte `BITMAPINFOHEADER` (size 40, width, height positive (bottom-up), planes 1,
  24 bits, compression 0, image size, then 16 zero bytes), then the rows bottom-up as `B, G, R`, each padded
  with zero bytes to a multiple of 4. For a 2 × 2 image `[(1,2,3), (4,5,6); (7,8,9), (10,11,12)]` (RGB, top row
  first) the 70 bytes are:

  ```text
  42 4D 46 00 00 00 00 00 00 00 36 00 00 00 28 00 00 00 02 00 00 00 02 00 00 00 01 00 18 00
  00 00 00 00 10 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00
  09 08 07 0C 0B 0A 00 00 03 02 01 06 05 04 00 00
  ```

- `decode_bmp_24(bytes) -> Option<(width, height, rgb)>` decodes 24-bit uncompressed files, bottom-up
  (positive height) and top-down (negative height) alike, into top-down RGB rows. `decode_bmp(bytes) ->
  Result<Bmp, BmpError>` is the same with the reason for a rejection: `Truncated` (a file shorter than its
  headers or pixel data claim), `BadSignature`, `Unsupported { bpp, compression }`, `TooLarge` (section 7's
  dimension limits) and `SizeOverflow` (a row or image size that overflows). `TooLarge` and `SizeOverflow`
  are found before any allocation; a rejection never panics.
  `BadHeader` denotes zero dimensions, a DIB size below the supported header sizes, or a pixel
  offset inside the headers. The 12-byte `BITMAPCOREHEADER` is supported alongside
  `BITMAPINFOHEADER` and its extensions; its dimensions are unsigned 16-bit and its rows bottom-up.

## 13. PNG (`libimg::png`)

- `decode(bytes) -> Result<Image, PngError>`; `Image { width, height, pixels }` holds premultiplied BGRA
  (opaque images have alpha 255). Grayscale `g` becomes `(g, g, g)`; sub-8-bit samples scale by
  `v × 255 / (2^depth − 1)`; 16-bit samples convert by section 2's formula; a tRNS key color (grayscale or
  RGB, compared at the image's own depth) becomes transparent; palette tRNS entries apply per index, and
  entries past the tRNS length are opaque. Every legal color type and depth decodes: grayscale 1, 2, 4, 8,
  16; RGB 8, 16; palette 1, 2, 4, 8; grayscale-alpha 8, 16; RGBA 8, 16. Every other pair is
  `BadColorType`.
- **Filters** 0 to 4 at every bytes-per-pixel width; above 4 is `BadFilter`. **Adam7** decodes to the same
  pixels as the non-interlaced image, including sizes where passes are empty.
- **Chunks**: IHDR first; PLTE before IDAT and required for palette images (`MissingPlte`); PLTE length a
  multiple of 3 and at most 2^depth entries (`BadPlte`); IDAT may be split across chunks, empty ones
  included; IEND required. Out of order is `ChunkOrder`; a bad CRC is `BadCrc`; a chunk length above
  2³¹ − 1 is `BadChunkLength`; an unknown critical chunk is `UnknownCritical`; gAMA, iCCP, sRGB, tEXt and
  other ancillary chunks are ignored (no color management). Valid tRNS is processed as above;
  invalid tRNS lengths and tRNS on color types 4/6 are ignored. A palette tRNS before PLTE,
  a repeated tRNS, or tRNS after IDAT is `ChunkOrder`. A palette index past the palette is
  `BadPaletteIndex`. Zero width or height and unknown compression, filter or interlace methods are
  `BadHeader`; a bad signature is `BadSignature`; a cut-off stream is `Truncated`, including
  EOF exactly at a chunk boundary before IEND and a truncated zlib stream in a complete IDAT.
  IEND terminates the PNG datastream; bytes following it are ignored.
- **Limits**: section 7's dimension limits (`TooLarge`, before inflating) and decompressed size (`Bomb`).
  Allocation failure is `OutOfMemory`; decoder allocations are fallible.
- `encode(image) -> Result<Vec<u8>, PngError>` writes RGB (opaque images) or RGBA at depth 8, filter 0 on every row, one
  IDAT of stored or fixed-Huffman deflate blocks in a zlib stream with a correct Adler-32, and correct
  CRCs. Encoding the same image twice gives identical bytes. Images past the dimension limits are refused
  with `TooLarge`.
- **Fixtures**: the public PngSuite images, with the pixels an independent decoder recorded at authoring
  time, in `testdata/breengel/png/`; `png-decode/from-disk` reads `pinned.png` from a file.

Why some errors are as they are:
`Vec<u8>` cannot express the required `TooLarge`, hence the `Result` encoding signature;
PNG §11.3.1.1 specifies sample-depth tRNS masking, §§11.2.4 and 13.1 distinguish the
end of the datastream and unexpected EOF, and §13.1 permits ignoring invalid ancillary
payloads. These clarify error reporting and preserve the pixel formulas and dimension limits.
BMP's published BITMAPCOREHEADER layout specifies the 12-byte header's 16-bit fields.

## 14. Widgets (`libbui`)

Widgets are driven in-process with explicit `InputState` values (pointer position, button level and its press
and release edges) and drawn into GPU surfaces. R3 uses pinned DejaVu Sans at the theme's 16 px logical size
with a 16 px line box and §8.3 advances; R4 multiplies geometry and font size by display
scale. Expected text uses that certified lower layer; widget rendering never supplies its
own expectation. Editing and event rules in §15 remain unchanged, and cursor scrolling
uses those TrueType advances. Bitmap-font APIs and their independent text cases remain.

### 14.1 The theme

The colors of the toolkit and the apps, and the sizes a look may change, are fields of `Theme`
(`crates/libbui/src/theme.rs`). It has four looks: `Theme::current()`, the product's; `Theme::light()`, the same for a light desktop; `Theme::fixture()`, for tests of
drawing primitives; and `Theme::alt()`, a light look unlike the product's. `look=` in `bwm.conf` names the one bwm and
Breengel's windows use, and without it they use `current` or `light`, by the system's appearance. `Theme::active()`
returns the one in use. When the appearance changes, a window has the other look and then gets
`Event::AppearanceChanged { dark }`, and an app of `breengel::app` is laid out and drawn again. `breengel::look::dark()` says
which appearance it is, also where the settings name a look.

The widget and text-entry cases, and the ui-testing widget scene with its stored pictures, draw with
`Theme::fixture()`, not with the product's look:

| Field | Value | Field | Value |
|---|---|---|---|
| `widget_bg` | (0, 96, 32) | `text_primary` | (255, 255, 0) |
| `widget_bg_hover` | (0, 160, 255) | `text_secondary` | (0, 255, 160) |
| `widget_bg_active` | (255, 0, 128) | `border` | (160, 0, 255) |
| `accent` | (255, 128, 0) | `panel_bg` | (0, 0, 96) |
| `text_active` | (0, 32, 64) | `separator` | (255, 64, 64) |
| `scroll_track` | (64, 0, 32) | `scroll_thumb` | (128, 255, 0) |
| `padding`, `spacing`, `border_width` | 6, 3, 2 | `focus_ring` | (0, 255, 255) |
| `content_inset` | 5 | | |

`content_inset` is the space an app that draws to its window's edges keeps between an edge and its content.
`layout::content_rect(area, scale)` applies it, and the app's background still reaches the edge. The terminal insets its
cell grid this way on the left, right, and bottom, and below its tab strip.

### 14.2 Events and redraw

`update(&InputState)` returns the widget's event (`WidgetEvent::Clicked`, `Toggled(bool)`,
`ValueChanged(f32)`, or `None`). Each update also reports whether the widget's drawing changed:
`last_update_redraw() -> bool` is false after an input that changed no widget state (`widgets/no-change-ack`),
the library half of section 19.4's processed watermark. Keyboard input reaches a focused widget through
`key(&KeyInput)`, where `KeyInput { key: Key, shift, ctrl, alt, text }` and `Key` names Left, Right, Up, Down,
Home, End, Enter, Escape, Tab, Space, Backspace, Delete and Char. A widget built with `set_enabled(false)` draws
its label in `text_secondary`, its background unchanged, and reports no events.

### 14.3 Widget geometry and behavior

- **Button** `(x, y, w, h)`: background `fill_rect` of the rectangle in `widget_bg` (idle), `widget_bg_hover`
  (pointer inside) or `widget_bg_active` (pressed); a one-pixel `draw_rect` border in `border`; the label in
  `text_primary` at `(x + (w − tw) / 2, y + (h − 16) / 2)`, `tw` its `text_width`, in Rust integer division.
  A press inside followed by a release inside reports exactly one `Clicked`, on the release; a press inside
  released outside reports none.
- **Checkbox** `(x, y, w, h)`: a 14 × 14 box at `(x, y + (h − 14) / 2)`. A press inside the rectangle followed
  by a release inside toggles it and reports `Toggled(new state)`, on the release. Checked,
  the box is filled with `accent` and the mark is the two lines
  `(bx + 3, by + 7) → (bx + 5, by + 10)` and `(bx + 5, by + 10) → (bx + 11, by + 3)` in `text_primary`
  (section 5.3); then the box border in `border`; the label follows at `bx + 14 + spacing`. Space toggles a
  focused checkbox.
- **Slider** `(x, y, w, h)`, range `[min, max]`: the track starts at `tx = x + 6` and is `tw = w − 12` wide.
  A press inside starts a drag; while dragging, `value = clamp((pointer_x − d − tx) / tw, 0, 1)` in `f32`, where
  `d` is how far from the thumb's middle a press on the thumb was and 0 for a press elsewhere, stopped at
  the nearest step when a step is set, and
  `ValueChanged(min + value × (max − min))` is reported whenever `value` changes. Left and Right (and
  Down and Up) step a focused slider by its step size, clamped; Page Down and Page Up move it by about a tenth
  of the range, and Home and End to its ends. Its tree value is `{value, min, max}`.
- **Label**: text wider than its bounds is drawn cut at the last whole glyph that fits with `...` (three 
  dots, width from §8.3 advances), and nothing outside the bounds.
- **Tab bar** `(x, y, w, h)` of `n` tabs: tabs are at least `text_width(label) + 16` wide; when they fit,
  tab `i` is `(x + i·⌊w / n⌋, y, ⌊w / n⌋, h)`. A press and release on tab `j` other than the selected one
  selects it and reports `Selected(j)`. When they do not fit, the bar scrolls (`scroll_by(tabs)`) to bring the
  others into view. With `movable()` the press alone selects, and a drag carries the tab along the strip: each time
  its edge passes a neighbor's middle the two change places, and the bar reports `Moved { from, to }`. `set_mark(j, true)`
  shows a dot where the cross of a closable tab is, which takes its place under the pointer, and its tree value is
  `unsaved`.
- **Scroll bar** `(x, y, w, h)` over content `C` with view `V`: `max_scroll = max(C − V, 0)`; the thumb is
  `max(⌊V / C × h⌋, 20)` pixels long, capped at `h`, at `y + ⌊offset / max_scroll × (h − thumb)⌋`. It is
  drawn as the track `(x, y, w, h)` in `scroll_track` and the thumb `(x + 2, thumb_y + 1, w − 4, thumb − 2)` in
  `scroll_thumb`, or `scroll_thumb_active` while dragged. `scroll(d)` moves the offset by `−40 × d`, clamped to
  `[0, max_scroll]`. Dragging the thumb by `dy` pixels sets `offset = ⌊(thumb_top) / (h − thumb) × max_scroll⌋`
  for the thumb's new top, clamped. Offsets are `i32`, ratios `f32`.
- **Menu bar** at `(x, y, w, 22)`: menu `i`'s title is `(x_i, y, text_width(label) + 20, 22)`, titles laid left 
  to right from `x`. A press on a title opens its menu: the dropdown is `(x_i, y + 22, W, H)`, filled with
  `widget_bg` and bordered in `border`, `W = max(140, widest row)`, `H` the sum of its rows (22 per item, 9
  per separator). An item's row is `18 + 24 + text_width(label)` wide, plus `24 + text_width(shortcut) + 8`
  when it has a shortcut and `24` when it has none; a shortcut is written `Ctrl+`, `Shift+`, `Alt+` (those it
  has, in that order) and its key in upper case. Item `k`'s label is drawn at `(x_i + 18, row_y + (22 − 16) / 2)` in `text_primary`, or `text_secondary`
  when disabled. A release over an enabled item activates it and closes the menu; a disabled item cannot be
  chosen; a press outside the bar and dropdown closes the menu without choosing.
  `match_shortcut(ascii, ctrl, shift, alt)` returns the enabled item bound to that shortcut, accepting the
  control byte (Ctrl+S is 0x13) and either letter case. With a menu open, Up and Down move the highlight,
  Enter chooses and Escape closes.
- **Layout**: `h_stack(container, item_w, n, spacing)` places item `i` at `(cx + i·(item_w + spacing), cy,
  item_w, ch)`; `v_stack` does the same vertically.
- **Focus ring**: a focused button, checkbox, slider, tab bar or text field draws a one-pixel `focus_ring`
  rectangle around its bounds, `(x − 2, y − 2, w + 4, h + 4)`, and none when not focused.

## 15. Text entry, focus and the file picker

- **TextField** (`libbui::widget::text_field`): `TextField::new(rect, max_chars)`; `key(&KeyInput)` edits;
  `text()`, `cursor()` (a character index), `selection() -> Option<(start, end)>`, `selected_text()`,
  `insert_str(&str)` (paste). Typed text is inserted at the cursor; Backspace and Delete remove the character
  before and after it; Left, Right, Home and End move it by one character or to either end; Shift with an
  arrow extends a selection, and typing or pasting replaces it and leaves the cursor after the inserted
  text. Characters are Unicode scalar values: a multi-byte character inserts and deletes as one. Input past
  `max_chars` is refused whole. Text wider than the field scrolls so the cursor stays visible. A press
  puts the cursor under the pointer, a drag selects, and a second and a third press select a word and
  the whole text. `key` returns a `TextEvent`: `Changed`, or `Submitted` for Return. Command or Control with X, C, and V goes
  through `libbui::clipboard`, which Breengel connects to bwm's; pasted newlines are dropped, and a tab
  becomes a space. Command Z takes back up to 100 edits, a run of typing as one. `secret()` keeps the text in
  one 1,024-byte buffer that is wiped (`libbui::secret_field`), draws dots, keeps no undo, refuses Copy and Cut,
  and gives the tree `{"secret": true, "length": n}`. In the tree the field's value is its text; while it is
  focused, its `<key>/caret` child has the value `{"at": n, "selection": [start, end] or null}`.
- **Focus traversal** (`libbui::focus::FocusChain`): Tab moves focus to the next focusable widget in
  insertion order, Shift+Tab to the previous, both wrapping and skipping disabled widgets; a press on a
  focusable widget focuses it.
- **File picker** (`libbui::widget::file_picker`): Open and Save over the shared file browser
  (`libbui::widget::file_browser`), which lists, moves through, and reads folders; the picker adds the name
  field, the kind filter, New Folder, and the question before replacing. Open chooses only files of its kinds
  (others are dimmed), and Return on a folder goes into it. Save selects the name without its ending, so
  typing keeps it; a name without an ending takes the chosen kind's, one ending in another offered kind's
  takes that kind, and any other ending is refused. A name with a slash is a path from the folder shown. A
  name already in the folder asks before replacing, with Cancel as the default answer. The app's
  `PickerSource` reads and makes folders off the drawing thread. Its host tests are
  `crates/libbui/tests/picker.rs`; section 14.2's redraw check presses its Cancel button.

## 16. Icons (`libicon`)

- **Time.** Icons take explicit time: `Icon::update(dt_us, mouse)`. Animation state integrates in fixed
  quanta of 1 ms up to the time given, carrying the remainder, so the state after `update(1_000_000)` equals
  the state after a thousand `update(1_000)` and after any split of the same total (`icons/step-invariance`).
- **Springs.** `Spring { value, velocity, target, stiffness, damping }` advances one 1 ms quantum by
  semi-implicit Euler in `f32`: `velocity += (−stiffness × (value − target) − damping × velocity) × 0.001`,
  then `value += velocity × 0.001`; `update(0.001)` is one quantum. A spring is settled when
  `|value − target| < 0.1` and `|velocity| < 0.1`. The reference spring (stiffness 300, damping 20, from 0
  toward 1), within 1e-4 (`icons/spring-steps`):

  | ms | value | velocity |
  |---|---|---|
  | 1 | 0.000300 | 0.300000 |
  | 10 | 0.015507 | 2.730217 |
  | 20 | 0.055123 | 4.886276 |
  | 50 | 0.266207 | 8.397326 |
  | 100 | 0.691898 | 7.693301 |
  | 200 | 1.098417 | 0.854046 |
  | 500 | 0.992322 | 0.098756 |
  | 1000 | 0.999973 | 0.000876 |

- **States** (`IconBase`, `icons/states`, `interrupt`): Idle → HoverIn when the pointer enters; HoverIn →
  Hovering after 250 ms, → Pressed on a press, → HoverOut when the pointer leaves; Hovering → Pressed on a
  press, → HoverOut when it leaves; HoverOut → Idle after 200 ms, → HoverIn when it enters again; Pressed →
  Clicked on the release, → HoverOut when the pointer is outside with no button held; Clicked → Hovering
  (pointer inside) or Idle after 500 ms. Each transition resets the time in state.
- **Continuity** (`icons/reversal`): `Icon::hover_amount() -> f32` in `[0, 1]` is continuous in time: leaving
  mid-hover starts the return from the current amount, never from 0 or 1.
- **Reset**: after `reset()` an icon draws exactly as a newly built icon of the same kind at the same size and
  position.
- **Bounds**: an icon drawn centered at `(cx, cy)` with size `s` writes only inside the square of side
  `s + 2 × bounds_overflow()` centered there, in every state, particles included (`icons/bounded`, `settles`,
  `particles-bounded`). `Icon::settled() -> bool` is true once every animation has settled, which happens
  within 2,000 ms of UI time after the last input. A `ParticlePool` never holds more live particles than its
  capacity, and keeps them inside the box given to `ParticlePool::with_bounds`.
- **Easing**: `linear(t) = t`; `ease_out_cubic(t) = 1 − (1 − t)³`; `ease_in_cubic(t) = t³`;
  `ease_in_out_cubic(t) = 4t³` for `t < 0.5`, else `1 − (−2t + 2)³ / 2`; `ease_out_elastic(t) = 0` at 0, 1 at
  1, else `2^(−10t) × sin((10t − 0.75) × 2π / 3) + 1`; `ease_out_bounce` with `n₁ = 7.5625`, `d₁ = 2.75` (the
  usual four parabolas); `ease_out_back(t) = 1 + c₃(t − 1)³ + c₁(t − 1)²`, `c₁ = 1.70158`, `c₃ = c₁ + 1`. The
  table at `t = 0, 0.1, …, 1` (`icons/easing`); the library's values must be within 1e-5, except
  `ease_out_elastic`, which uses `sin_approx` and must be within 0.002:

  | function | 0 | 0.1 | 0.2 | 0.3 | 0.4 | 0.5 | 0.6 | 0.7 | 0.8 | 0.9 | 1 |
  |---|---|---|---|---|---|---|---|---|---|---|---|
  | `linear` | 0 | 0.1 | 0.2 | 0.3 | 0.4 | 0.5 | 0.6 | 0.7 | 0.8 | 0.9 | 1 |
  | `ease_out_cubic` | 0 | 0.271 | 0.488 | 0.657 | 0.784 | 0.875 | 0.936 | 0.973 | 0.992 | 0.999 | 1 |
  | `ease_in_cubic` | 0 | 0.001 | 0.008 | 0.027 | 0.064 | 0.125 | 0.216 | 0.343 | 0.512 | 0.729 | 1 |
  | `ease_in_out_cubic` | 0 | 0.004 | 0.032 | 0.108 | 0.256 | 0.5 | 0.744 | 0.892 | 0.968 | 0.996 | 1 |
  | `ease_out_elastic` | 0 | 1.25 | 1.125 | 0.875 | 1.03125 | 1.015625 | 0.984375 | 1.003906 | 1.001953 | 0.998047 | 1 |
  | `ease_out_bounce` | 0 | 0.075625 | 0.3025 | 0.680625 | 0.91 | 0.765625 | 0.7725 | 0.930625 | 0.94 | 0.988125 | 1 |
  | `ease_out_back` | 0 | 0.408828 | 0.705802 | 0.907132 | 1.029028 | 1.087697 | 1.099352 | 1.0802 | 1.046451 | 1.014314 | 1 |

- **`sin_approx`** stays within 0.0012 of sin at 4,096 evenly spaced points of [−π, π] (`icons/sin-approx`).
  The reference is computed in the suite by a Taylor series in `f64`, independent of the library and of the
  C library's `sin`.

### 16.1 Reviewed icon catalog

`icons/assets` compares a 640 × 512 scene, background (12, 19, 31), against
`frames/icons/assets.png`. Rows are Home, Search, Save and Arrow Forward; columns are Idle,
HoverIn, Hovering, Pressed and Clicked. Each icon is size 48, centered at
`(64 + 128 × column, 64 + 128 × row)`. Each cell starts with a fresh icon. Hover input has
`hovering = true`, `rel_x = rel_y = 0`; all other fields are initially false.

- Idle: no update.
- HoverIn: 101,000 µs of hover.
- Hovering: 251,000 µs of hover.
- Pressed: 251,000 µs of hover, a 1,000 µs press edge with the button held, then 50,000 µs held.
- Clicked: the Pressed schedule, a 1,000 µs release edge, then 120,000 µs of hover.

Breenix's `tools/gfx-refgen` renders this literal scene for review; the suite drives its own copy of these input
schedules and compares every pixel of its own rendering against the reviewed file. Icons are procedural drawings; no external
icon asset is used.

## 17 and 18. Breenix's window system call and compositor

In Breenix's copy. `breengel_system::window` is what a program sees of them on every system.

## 19. Window events, version 2

### 19.1 Layout

`WindowEvent` is 320 bytes:

| Offset | Field | Meaning |
|---|---|---|
| 0 | `serial: u64` | the input serial (section 19.3) |
| 8 | `time_ns: u64` | timestamp |
| 16 | `epoch: u64` | the new epoch, `CompositorChanged` only |
| 24 | `kind: u16` | the type below |
| 26 | `flags: u16` | bit 0: a repeat; bit 1, for a key: Num Lock was on |
| 28 | `modifiers: u32` | bit 0 Shift, 1 Ctrl, 2 Alt, 3 Super |
| 32 | `keycode: u32` | Linux key code |
| 36 | `button: u32` | Linux button code: 0x110 left, 0x111 right, 0x112 middle |
| 40 | `x: i32` | window-local pointer x |
| 44 | `y: i32` | window-local pointer y |
| 48 | `scroll_x: i32` | signed horizontal steps |
| 52 | `scroll_y: i32` | signed vertical steps, positive up |
| 56 | `width: u32` | new width, `Resized` and `ResizeFailed`; the width asked for, `ResizeRequested` |
| 60 | `height: u32` | new height, as `width` |
| 64 | `pressed: u32` | 1 press, 0 release, `PointerButton` only |
| 68 | `text_len: u32` | bytes of `text`, at most 240 |
| 72 | `lost: u32` | events lost before this one, `Overflow` only |
| 76 | `clicks: u32` | pointer-button click count; other kinds require 0 |
| 80 | `text: [u8; 240]` | UTF-8, `KeyPress` (the text the compositor attached), `Text`, and `DragOver` (what kind of data) |

Kinds: 1 `KeyPress`, 2 `KeyRelease`, 3 `Text`, 4 `PointerMove`, 5 `PointerButton`, 6 `Scroll`,
7 `FocusGained`, 8 `FocusLost`, 9 `CloseRequested`, 10 `Resized`, 11 `ResizeFailed`, 12 `FontChanged`
(made by Breengel, section 9.3), 13 `CompositorChanged`, 14 `Overflow`, 15 `ResizeRequested`, 16 `PointerEnter`, 17 `PointerLeave`, 18 `PointerCancel`,
19 `DragOver`, 20 `DragLeave`, 21 `DragDrop`, 22 `DragEnded` (section 19.5). No field carries another field's
meaning. Breengel maps an unknown kind to `Event::Unknown { kind }`, never to a key press.
The ABI's `event_kind::LAST` names the highest assigned kind. The unknown-kind
example is `LAST + 1` (23 after DragEnded).

### 19.2 Delivery

This is how Breenix delivers them. On another system the events are made in the process, with the same meaning and order.

- `WRITE_EVENTS` (compositor only) queues events on one window's ring of 64. A kind outside 1 to 22, the kind
  Breengel makes (`FontChanged`), a kind the kernel makes (`Resized`, `ResizeFailed`, `CompositorChanged`), a `ResizeRequested` whose width or height is outside 1 to 8,192 (section 17.2) or a
  `text_len` above 240 is EINVAL, and nothing in that call is delivered.
  Writing to a destroyed window is ENOENT.
  The unassigned-kind refusal example is `event_kind::LAST + 1`;
  the refusal and atomic delivery rule apply as the assigned catalog grows.
- Events arrive in the order written. `WRITE_EVENTS` returns the queued prefix's count. A full ring returns
  zero without changing its contents or counting the refused events as lost. The compositor retains the
  unqueued remainder, including keys, pastes and Close requests, in a bounded per-client backlog and retries
  as the client drains. Only exceeding that bound drops the oldest events; the compositor then writes
  `Overflow { lost: N }` to tell the client how many it dropped. A compositor-written Overflow is writable
  and reaches the client like other events.
- The kernel also generates `Overflow { lost: N }` when its own `Resized`, `ResizeFailed` or
  `CompositorChanged` events cannot enter the ring. It retains the queued events and counts the lost
  kernel events, delivering that count after the retained events and before later input. Pending kernel
  loss also makes `WRITE_EVENTS` return zero until its Overflow has been queued or read; compositor
  events refused by `WRITE_EVENTS` do not add to that count. Failure to allocate while restoring events
  after an unsuccessful read can also count already-queued input as lost. Both sources use kind 14 and
  the same `lost` field: clients cannot distinguish them. On any Overflow, clients re-read their window
  size and compositor state and recover from potentially missing input.
- An event for one window wakes only that window's readers. `EVENT_FD` is pollable and reports POLLIN when an
  event is queued.
- `EVENT_FD` of window 0 gives the compositor its scene descriptor (ENOENT to any other caller, as for an id
  that names no window). It is pollable and reports POLLIN while the scene has changed since the descriptor
  was made or last read: a window op that can change what the next composite shows (the ops other than `LIST`, `ACQUIRE`,
  `READ_EVENTS`, `WRITE_EVENTS`, `EVENT_FD`, `CAPTURE`, `MAP_TREE`, `MAP_TREE_READERS`, `COMPOSITE_SNAPSHOT`, `COMPOSITE_RECORD`,
  `SCANOUT_READBACK`, `READ_META`, `READ_REMNANT` and the retired ops), a commit's publication or rejection,
  and an owner's exit. A read of at least 8 bytes returns the running total of changes as a `u64` and marks that total read;
  a shorter read is EINVAL. A compositor sleeps on it and uses `COMPOSITE_SNAPSHOT`'s sizing query to learn
  whether there is damage, rather than polling.
- `Resized` arrives only after the buffers have the new size and carries it; a refused resize delivers
  `ResizeFailed` with the old size and never `Resized`.
- `ResizeRequested` is how the compositor resizes a window, for example when the user drags its
  frame's edge: it asks the owner for content of `width` by `height`. Delivering it changes nothing in the
  kernel. The owner answers by resizing its own buffers with `RESIZE` and redrawing; the size it gives
  reaches the compositor as the window's size in `LIST`, and `RESIZE` marks the scene changed. An owner that
  does not answer keeps its buffers and its size. The compositor frames every window at the size `LIST`
  reports, so a client that does not answer is shown whole at its own size, never cropped to the size asked
  for. Breengel delivers the request as `Event::ResizeRequested { width, height }` and never resizes on its
  own; a later request replaces an earlier one, so an owner may answer only the newest it has read.

### 19.3 Serials

The compositor assigns each event a serial that increases strictly per compositor and is never reused.

### 19.4 Dispatch and the processed watermark

Breengel apps take events with `window.dispatch(handler)`; the handler returns 
`Redraw` or `NoChange`, and a serial counts as handled once its handler has returned. For `commit(buffer)`,
`processed_serial` is the highest serial whose handler had returned when that buffer was acquired: an event
whose handler returns after frame N was acquired is acknowledged by frame N + 1, never by N, and an event
polled but not yet handled is never acknowledged. For `commit_no_change`, it is the highest serial *s* such
that every serial up to *s* handled since the last pixel commit returned `NoChange`: a `Redraw` stops it until
a frame acquired after its handler returned is committed. Serials Breengel refused at dispatch are listed in
`Meta.rejected` and count as finished. Raw clients set the watermark themselves. `READ_META` reads back the
metadata the newest successfully published commit owns, with that commit's id. Pending acceptance
does not advance this watermark; a rejected accepted id can be skipped. There is no asynchronous
render-failure event: late EIO is delivered once by ACQUIRE, with WindowEvent still exactly 320 bytes.

### 19.5 Drags between windows, and the pointer's shape

An app starts a drag by itself: `libbui::drag::Drag` finds that a press has moved 4 units. It then calls
`breengel::drag::start(window, offer)` with what it drags, and from there the compositor owns the pointer.
The app hears no release of that press. bwm draws the label, over everything but the pointer, and keeps
its words, count, and plus as a `status` node named `drag-label` in the desktop's tree.

| Event | To | Fields |
| --- | --- | --- |
| `DragOver` | the window whose content is under the pointer, the source too | `x`, `y`, `modifiers`, and the offer's kind in `text` |
| `DragLeave` | the window it was over, when it leaves or is canceled | |
| `DragDrop` | the window it was released over | `x`, `y`, `modifiers`, and in `time_ns` the time of the input event in which the button came up |
| `DragEnded` | the source, once the drag was canceled or its drop is finished | |

`DragOver` comes again when the pointer or the modifiers change. A window that knows the kind reads the data
with `drag::read`, marks its target, and answers with `drag::answer`: `No`, `Move`, or `Copy`, which puts the plus on
the label. It answers each `DragOver`, with the point that event gave, and again if what is at that point changes.
A release where the last answer is `Move` or `Copy` is a `DragDrop`, and the window comes to the front. It finds
the target that was at the point at the event's time, by `ui_clock`, since its content may have scrolled between the
release and the event. The content can also move under a still pointer before the release, by a key for example. bwm
sends no `DragOver` for that, so the window looks for its target again itself. It does the work and calls `drag::finish`,
even if it found no work to do. Files also holds its rows still for a quarter of a second before
a drag near their top or bottom scrolls them. Where the answer for the point is `No`, or no window is under the pointer, the release cancels. A window that has not answered yet, or whose
`No` was for an earlier point, has one second to answer from when bwm handles the release.
Escape, the source or the target closing, and the target being minimized cancel too. A canceled
drag moves and copies no files.

On Breenix the requests travel over `/run/bwm/drag`, a socket that a process keeps open. Each is a 24-byte header, with
little-endian numbers: `BDRAG001`, the request (`u32`), the body's length (`u32`), and the window (`u64`). The window must
belong to the process at the other end.

| Request | Body | Reply |
| --- | --- | --- |
| 1 start | count, icon, and the lengths of the kind and the name (each `u32`), then the kind (1 to 240 bytes), the name (at most 1,024), and the data (at most 1 MiB) | a status |
| 2 read | | a status and the data |
| 3 answer | `u32`: 0 no, 1 move, 2 copy; then the point's `x` and `y` (each `i32`) | |
| 4 finish | | |
| 5 pointer | `u32`: a `cursor_shape` | |

A reply is a `u32` status (0, or 1 for refused), the data's length (`u32`), and the data. `start` is refused unless
the window holds the left button, so a release that is already on its way ends the app's own drag as before.
An app whose `start` fails keeps the drag inside its window. That is so on the login screen, where
bwm does not open the socket.

Request 5 is the pointer's shape over a window's content, until the window sends another. bwm draws it while
the pointer is over that window, or while the window holds a press. During a drag and over a window's frame the
shape is bwm's. Apps do not call it: a libbui control asks for its shape with `libbui::pointer::want` as it handles the
pointer, and `app::run` sends the last one asked for when it changes. A context menu that opens has the arrow, and
after it closes the app gets the pointer once more where it is, so the shape is right before the next move. An app
with its own loop, as a file browser may have, does the same with `libbui::pointer::Followed`.

A window that draws what the hand holds at the pointer's place itself, as an image editor draws a brush, sends `HIDDEN`: bwm
then draws no pointer over that window's content. Its frame, the rest of the desktop, and a drag still have theirs, and
the shape goes with the window. The desktop's own tree calls it `hidden`.

## 20 to 24. The screen's readback, test controls, and the run stage

In Breenix's copy.

## 25. Error numbers

The numbers are Linux's, on every system: EPERM 1, ENOENT 2, ESRCH 3, EINTR 4, EIO 5,
EAGAIN 11, ENOMEM 12, EACCES 13, EFAULT 14, EBUSY 16, ENODEV 19, EINVAL 22, EMFILE 24, ENOSYS 38, ETIMEDOUT 110, EDQUOT 122.

## 26. Paints, glyphs, and paths

`libgfx::paint` and `libgfx::glyphs` draw what a page of text and pictures needs beside the shapes of section 5. Each call costs what
its pixels cost, and a shape over a whole window is one draw. Not every device of
Breenix takes `PAINT`, which `gpu::paints()` says. Where it does not, each call draws the nearest picture that the older pipelines have: edges lie on
whole pixels, a color with alpha is there from a half on, gradients along or across have up to 64 steps and others one color, a round clip is its box, a
group is drawn without its opacity, blend mode, and filters, or not at all below a half, and shadows, blurs, and turned pictures are left out.

### 26.1 Places, the matrix, and the clip

Places are floats, in the units of the matrix that `push_matrix` set, and pixels without one. A matrix `[a, b, c, d, e, f]` is
CSS's: `x' = a x + c y + e` and `y' = b x + d y + f`. It holds for `paint`, for `glyphs`, and for the place of a round clip. The calls of
sections 5 and 8 and `push_clip` go on in pixels.

`push_round_clip` sets a clip with round corners and smooth edges. It holds for everything that is drawn, by the older calls too, and at most
eight hold at a time. A clip with square corners on whole pixels is an ordinary one and does not count.

An edge covers a pixel by its distance from the pixel's center. The coverage of a straight edge is exact, and that of a corner is within 9 of 255 of
the area, or 13 where a matrix turns and stretches it. Where two radii are longer than the side between them, all are made smaller by the same factor.

### 26.2 Fills

| Fill | |
| --- | --- |
| `Color` | one color with alpha |
| `Linear` | along the line between two points |
| `Radial` | from a point out to an ellipse |
| `Conic` | clockwise round a point, in turns, where 0 is upward |
| `Picture` | a part of a picture, stretched over a box |

A gradient has 1 to 64 stops, in the order of their places. Between two stops colors are mixed premultiplied, each channel within 2 of 255 of the formula. Beyond the ends
it has the color of the end, or begins again with `repeat`. Two stops at one place make a hard edge.

A picture that is drawn larger mixes the four nearest pixels, and one that is drawn smaller has the mean of what falls on a pixel, from up to 8 x 8
samples. With `smooth` off every pixel has the nearest one. One of which a pixel has more than 16 texels is made smaller first, by five to sixteen times in
a step, so four steps are the most that any picture takes, and one of a single texel is drawn at once, however small its box is.

`Texture::from_pixels` makes a picture from rows of BGRA or RGBA, premultiplied or not, and `Texture::replace` writes new pixels over a part
of it. What was drawn before has what the picture held then.

### 26.3 Style, groups, and filters

`Style` has an opacity and one of the 16 blend modes of W3C's Compositing and Blending Level 1. `Surface::group` draws several things as one picture and then
puts that down with a style. In a group, `push_clip`, round clips, and the matrix hold as outside. `Filter::Blur` blurs the group, and `Filter::Shadow` puts
a blurred copy in one color under it. `Surface::blur_behind` blurs what is already drawn inside a box.

Each group has a layer of its own, as large as what is seen of the group and of what its filters reach, in steps of 64 pixels, wherever that is on the surface.
Places in a group are still those of the surface, and so are `width` and `height`. Groups may be 64 deep in each other, and the layers that are open at a time
have 96 Mi pixels together (384 MiB), or three times those of the surface where that is more.

A group beyond either limit has no layer. What is in it is then drawn as it is, without mode and filters, where its opacity is at least a half, and not at all
where it is less. With an opacity of o a pixel is wrong by 1 - o of what the group changes in the first case and by o in the second, so this is always the smaller
of the two. The opacities of such groups that are in each other count together. One that only takes away, as a mask does, is not drawn. What no one sees,
because its box is outside of the clip or its opacity is 0, is not drawn either. A layer never shows what an earlier one left in it, and a blur in a group
reads nothing beyond the group.

A blur is a Gaussian within 3 of 255, and beyond a deviation of 4 it is made from a smaller picture, so that its cost does not grow with it.
`shadow` and `inner_shadow` compute the shadow of one box with no picture between. For unequal corners they take the largest radius for all four, and a sigma over 46,340 pixels counts as that.

Inside a group the 5 x 7 letters and the console's letters (sections 8.1 and 8.2) leave their whole cells opaque, and letters with an edge for each of a
pixel's three parts have one edge for all three.

### 26.4 Glyphs

`draw_glyphs` takes a font, a size, and a list of glyphs, each by its number with its own place, and draws them in one color. A font is whatever implements
`libfont::path::Outlines`. Level text begins at a quarter of a pixel across, and its baseline is on a whole pixel. Turned text has quarters both ways.

The glyphs of all fonts are kept in pages of 1024 x 1024 pixels, 16 at most, which is 64 MiB. When all are full, the page that was not used for the longest time
is emptied. A glyph larger than 256 pixels is not kept. It is drawn as a path.

Where a font has colors, as one of emoji does, a glyph is drawn in them, and the color of the text is only what the font leaves to it. Such a glyph is drawn
once for its size and kept as a picture, up to 32 MiB of them. What it takes is added up before: each fill by the pixels of its box, each group, and each draw. Above
256 Mi pixels it is drawn at a half of its size, or a half of that, and enlarged. One with a side of more than 512 pixels is drawn anew each time, as far as it
is seen, where that takes up to 32 Mi pixels, and otherwise kept with a side of 1,024.

A glyph that cannot be made, because it is broken or wants too much, is left out. That is remembered, and the frame has no error of it. In colors that are
broken or want too much it is drawn by its outline. What the device refuses, for want of memory or for another reason of its own, is not remembered: the glyph
is left out of that frame or drawn by its outline, and the next frame draws it as it is. A font is known by its number, from the one counter
`libfont::path::next_id`, so two fonts never have one glyph in common.

### 26.5 Paths

`fill_path` fills contours of lines and curves, by the nonzero or the even-odd rule, with any fill and any style. A curve is cut into lines that are no farther than 0.04 of
a pixel from it, and the coverage is the area. A large path is made in tiles of 32 x 32 pixels along its edges, and what is inside is drawn without coverage.

It gives an error for a path of which it drew nothing: `GlyphTooComplex` for more than 65,536 lines or a number that is not finite, `GlyphTooExpensive` where the lines
want more work than a device takes or groups have no more room, and `Device` for what the device refused, which the surface's `error` says too. A path of which nothing is to be
seen, since it is empty, outside of the clip, or without opacity, is no error.

## 27. Shaping text (`libshape`)

`libshape` says which glyphs a text becomes and where they go. It has no window, no device, and no unsafe code, so a layout asks it for widths where it
likes. `libgfx::glyphs` draws what it gives (section 26.4).

```rust
let face = Face::parse(bytes, 0)?;                                  // or Face::over, for bytes that are mapped
let levels = Levels::new(text, None);                               // which way each part runs
for run in levels.runs(text) {                                      // one direction and one script
    let plan = Plan::new(&face, run.script, language("ar"), run.is_backward(), &[]);
    plan.shape(&text[run.range], &mut glyphs);                      // id, cluster, advance, x, and y
}
let order = levels.line(text, line);                                // the parts of a line from left to right
```

### 27.1 Fonts

A `Face` is one font of a file: TrueType outlines (`glyf`) or PostScript's (`CFF ` and `CFF2`), alone or in a collection, and varied along its axes
(`fvar`, `avar`, `gvar`, `HVAR`, and `MVAR`). Its colors are those of `COLR` of both versions with `CPAL`, or pictures in `sbix` or `CBDT`. Everything that
it gives is in the font's own units, where y goes up.

A font may be damaged or made to do harm. What is wrong in one glyph or one rule leaves out that glyph or rule. Nothing in a font can be read without a budget, and
each read and each turn of a loop takes a step from it: 4 million to read a font, and as many for a plan, 1 million for an outline, 4 million for a glyph in
colors, and for text 2 million and 5,000 more for each byte of what is shaped at a time. That is at most 1,024 bytes. The system font that wants most
takes 4.6 million steps for the 1,024 bytes that are worst for it, where it may take 7.1 million, and a step takes one to five nanoseconds. Past its budget a text
stays as it is so far, and a glyph is left out.

A longer text is shaped in pieces, which changes none of its glyphs and places. A piece ends after a space, or else where two letters neither join nor belong to one
syllable, and it is shaped with 48 to 192 bytes of the text on each side, whose glyphs are then left out. So a letter has the form that its neighbors give it, and a
pair its distance, across the end of a piece too. Where hundreds of letters are joined without an end, they keep their forms, and only a font whose words
slope begins at the baseline again with each piece.

Numbers of a font are of a type whose sums and products stop at its largest. Should a panic come from a font all the same, the feature `std`, which is on by
itself, catches it: a piece of text is then a box for each of its characters.

### 27.2 Scripts

| Scripts | How |
| --- | --- |
| Latin, Greek, Cyrillic, and all that are not below | ligatures, kerning, and marks, from `GSUB`, `GPOS`, and `kern`. Marks without a rule are put over and under their letters |
| Arabic, Syriac, and the others whose letters join | the forms of each letter by what is beside it, from Unicode's joining types |
| Hebrew | points in the order that fonts expect, and letters with points where a font has them whole |
| Devanagari, Bengali, Gurmukhi, Gujarati, Odia, Tamil, Telugu, Kannada, and Malayalam | syllables, with the half forms, the forms below and after, the reph, and the vowel signs moved to where they are read |
| Khmer, Burmese, Tibetan, Sinhala, and the scripts of the Universal Shaping Engine | syllables of their own |
| Thai and Lao | the vowel sign that is written in two parts, and the order of tone marks |
| Korean | syllables from their letters, and back where a font has only these |

A font with Apple's tables is shaped by `morx`, and its glyphs are placed by `kerx` and `trak`, since such a font was made for them.

`Levels` is the Unicode Bidirectional Algorithm (UAX #9), and it passes both of Unicode's test files. `scripts` is UAX #24, and `emoji` finds
the parts of a text that are pictures (UTS #51). Breaking lines is the caller's, as is the choice of a font.

### 27.3 Beside Core Text

`crates/system/tests/core_text.rs` shapes the names of languages, countries, scripts, and currencies in each language that macOS knows with the fonts of a Mac,
and compares glyphs, places, widths, and outlines with Core Text's from the same font. Of about 120 fonts, with 822 to 6,022 words each, most have every word
alike. The least alike are 97.5% for some Latin fonts that have no rules for marks, 97.6% for Kharoshthi, and 98.3% to 99.8% for about a dozen others. Made words of
any letters in any order, which no language has, are alike in 97% and more for Devanagari, Khmer, Burmese, and Thai. What is known to differ: the width of Tibetan
stacks for which a font has no ligature, in one font, and the places of some points over Hebrew letters that Unicode has for compatibility.

### 27.4 In the widgets

The text of `libbui` comes here by itself where its own fonts do not show it: for letters that they lack, for scripts that have to be shaped, and for emoji of several
characters. `fonts::holding` names the system's font for a letter. Such a stretch has whole pixels for its width and stands on the baseline of the text beside it. A line with words
from right to left has them in the order in which they are read, and a field puts its caret, its selection, and a press there. Everything else is drawn as section
8.3 says. A device without `PAINT` shows a box for a letter that it lacks, as before.

## 28. A helper that is shut off (`breengel::helper`)

A file that came from somebody else can be read in a second program that can do little harm with it. `breengel::helper::start` starts
one, and the two talk over one line, a `UnixStream`. The helper gets its end from `line()`, opens what it needs, such as fonts, and calls
`shut_off()` before it reads the first byte. It inherits that line and nothing else: no other descriptor, no variable, and no argument. What it prints is thrown away.

`shut_off()` says what it did:

| Answer | What it means | What the helper does |
| --- | --- | --- |
| `Ok(())` | everything below is shut, and nothing else of the system is open | goes on |
| `Err(Open::Drivers)` | the same, but for drivers in the system's kernel, which macOS lets no process give back. macOS never gives a better answer | goes on, if its user accepts that |
| `Err(Open::Some)` | something was not given back that should have been | ends |
| `Err(Open::All(e))` | nothing has changed: `EPERM` for a program that is not signed as macOS wants it, and on Breenix `EINVAL` from a kernel that cannot give the filter to threads that run, or `ESRCH` if a thread has a filter of its own. There the process gets no more privileges from a program that it starts | ends |

After `Ok` or `Open::Drivers`, and for as long as the process lives:

- It opens no file, no folder, and no socket. Each try ends with error 24, too many open files, or on Breenix with error 1, not permitted.
- It starts no other process. On macOS the sandbox lets it become one of the system's programs, and that one ends before its first line.
- It finds no service of the system, and the rights to those that it had found are given back. So it opens no address, reads and writes no
  clipboard, posts no notification, asks no keychain, reads and writes no preferences, sends no Apple event, and does not reach the window server.
- What was open stays open: the line, a file, and memory, mapped files and shared memory among it. What it had read stays in its memory. It computes, and allocates.
- Its threads go on, those that it starts and those that it had: they wait, wake each other, and end, whether they waited before the call or not.

A framework that used a service before the call may go on saying that all went well, and nothing comes of it: what it writes to the clipboard
or in its preferences then reaches nobody.

What a process can still do on macOS after that, if a bad file takes it over:

- **Open drivers of the kernel that the sandbox allows**, which are found without any service: those of keyboards and mice, of surfaces that programs share,
  of the graphics device, and of power. Some of these act for the whole Mac, such as the state of Caps Lock. This is the way to other programs that stays open.
- **Ask about the Mac and its user's programs:** the serial number, and where a running program's file is.
- **Keep the port of the system's guard of tasks**, which is asked who may take hold of another process. Taking hold of one is refused.
- **Wake another program by a semaphore that the two share**, if it got one from it before the call. Whose a semaphore is cannot be told, and a
  process needs its own ones for its threads, so all of them stay. None comes over the line, and `start` gives none.
- **Ask for the size of a file**, and make or remove empty folders in its own container, `~/Library/Containers/ID`, with attributes that hold a few words.

So a helper is a good place to read a file, and its answer is still a stranger's: the program checks what comes back over the line.

Three parts of macOS do this together. The App Sandbox comes with the signature, and holds from the first instruction: no network, and none
of the user's files. `setrlimit` then sets the largest number of open files and of processes to zero, which only the superuser raises again. Last,
`shut_off()` gives back the process's bootstrap port, by which services are found, and every other right to send to a Mach port behind which there may be a program. It judges a right by what it leads to, and keeps those to the
process itself, to its threads, and to semaphores, clocks, and vouchers, which are objects of the kernel's.
Two of its ports cannot be given back, neither by the process nor when it is started, and they are what `Open::Drivers` stands for.

Before it changes anything, `shut_off()` asks the kernel whether the process runs in the sandbox, and reads in its signature that it has no other right. A helper that was signed
without the sandbox, with the value false or a word in its place, or with any right beside it gets `EPERM`. The program itself does not have
to be in the sandbox, and it sees every file as before. AppKit, Metal, and other frameworks that need a service may end the process after the call, so a helper does without them.

`sandbox_init` once did this in one call. It is deprecated, and its manual page says that a program which is built with the macOS 27 SDK or a later one is
ended when it makes that call, so BreenGL does not use it.

`breengel-bundle PACKAGE --helper HELPER` builds the package `HELPER`, puts it into `Contents/Helpers/HELPER.app` with the identifier
`ID.HELPER`, and signs it with the App Sandbox and no other right. `crates/example-helper` is one: it tries thirteen things before and
after `shut_off()`, and `breengel-example --helper` prints what came of them. `crates/system/tests/shut_off.rs` tries more than thirty from inside, each service that the
sandbox's profile for applications names among them, looks from outside at what came of it, and keeps thirty threads busy with each other from before the call until long after it. The first start of a helper on a Mac takes 0.2 to 0.4 seconds, in which the system makes its container, and a later one 40 to 60 ms.

On Breenix `shut_off()` gives the process `PR_SET_NO_NEW_PRIVS` and a seccomp filter, and the threads that run already get both with the one
that calls. The filter is a list of what is allowed, in `breenix/system/src/confine.rs`, and every other call ends with `EPERM`: reading, writing, and
polling what is open, with descriptors that come over a line among it, memory and shared memory that is mapped from such a descriptor and never to be executed, threads, locks, clocks, and
the end of the process. It sends signals only to itself, and no call tells it whether another process or thread is there: of the clocks
it has those that are everybody's or its own, and of the locks those without priority inheritance. What comes over the line is the process's to use, a descriptor
too, so whoever holds the other end must send only what the process may have. Nothing has to be signed, so a helper beside the program is shut off too.
It also inherits what the program opened without `O_CLOEXEC`, which Rust's library never does.
`breenix/system/examples/shut_off.rs` tries each call by its number, the allowed ones with what they may not have, and all of them with the
number of another process, while it lives and once it is gone.

## 29. What the system shows for a window, and hands to it

### 29.1 Menus

`Ui::set_menus` takes the menus of `libbui::widget::menu_bar`, the same that the widget `MenuBar` draws. What the user chooses comes as
`UiEvent::Menu(action)`. The keys beside an item do the same on every system, and come before every control, before Command W
and Q, and before `UiEvent::Key`. The keys of a dimmed item do nothing. A program sets the menus again whenever an item's state changes.

`Ui::has_menu_bar()` is true on macOS, where the bar at the top of the screen shows them. It is false on Breenix, where a program draws a
`MenuBar` in its window.

Each Mac program has some menus anyway: its own with About, Services, Hide, and Quit, then File with Close, Edit, View with Full Screen, Window, and Help. A program's menu with
one of these titles is joined with it: above what is there in File and View, and below it in Edit, Window, and Help. Any other stands before Window.
An item of Edit gives way to one of the program that has the same key, and Close takes Shift Command W when the program uses Command W.
The bar shows the menus of the window that has the keyboard. It changes between two events, and never while a menu is open.

### 29.2 Files and addresses

`UiEvent::Open` is a file, and `UiEvent::OpenAddress` an address, such as one that begins with `https:`. Both come to a program that runs, and to one that
the system starts for them, after its first `UiEvent::Layout`. `breengel-bundle` writes what a program may be given: `--opens`, `--html`, and `--schemes http,https`.
The user chooses in the system's settings which program gets the addresses of the web.

### 29.3 Text that is not settled

While an input method composes, `UiEvent::Marked` has the text that it shows, with the part that it changes now, and a program draws it at the
caret. The text that comes of it is a `UiEvent::Key`. `Ui::set_caret` says where in the window text goes in, and the input method's list opens beside that
place. `TextField` has `set_marked` and `caret` for both. A program that shows text of its own draws the marked text there, and sets the caret after
each event that moves it: also when the page scrolls under it.

### 29.4 For programs that read the screen

`App::tree` says what the window shows: each part with its role, its name, its value, its place, and its state. On macOS that is
also what VoiceOver gets, and every other program that the user lets read the screen. A program has nothing more to do for it.

Nothing is made of a tree before somebody asks. The first question gives the program a turn at once (`Event::TreeRead`), so that the
answer is whole. From then on each frame brings its tree, and what changed is announced: a name, a value, the keyboard's place, a selection, and
what came or went. A node keeps its object for as long as its key stays, so a key has to stay with what it names.

| Role | What macOS is told | What can be asked of it |
| --- | --- | --- |
| `Button`, `Link`, `Menuitem`, `Listitem` | `AXButton`, `AXLink` with its address from the value, `AXMenuItem`, `AXStaticText` | to be pressed |
| `Checkbox`, `Switch`, `Radio`, `Tab` | `AXCheckBox`, and with `AXSwitch`; `AXRadioButton`, and with `AXTabButton`: 0, 1, or 2 for neither | to be pressed |
| `Slider` | `AXSlider` with its value, its least, and its most | a step up or down |
| `Textfield`, `Terminal` | `AXTextField`, `AXTextArea`, with the text and the selection. Of a secret only its length | the keyboard |
| `Label`, `Text`, `Status` | `AXStaticText`, which says the value, or the name where there is none | |
| `Page`, `Heading`, `Group` | `AXWebArea`, `AXHeading` with its level from the value, `AXGroup` | |
| `List`, `Tablist`, `Menu`, `Menubar` | `AXList`, `AXTabGroup`, `AXMenu`, `AXToolbar` | |
| `Image`, `Progressbar`, `Scrollbar`, `ScrollThumb`, `Splitter`, `Tooltip` | `AXImage`, `AXProgressIndicator` from 0 to 1, `AXScrollBar`, `AXValueIndicator`, `AXSplitter`, `AXHelpTag` | |
| `Window`, `Canvas`, `Dialog` | the window itself, and `AXGroup` for the other two | |

What is asked for comes to `App::act` with the node's key. An app that leaves that out gets what a user's hand would do: a press in the middle of
what shows of the node, or the keyboard for the stop that is there, and an arrow for a step. A dimmed node takes nothing.

A page of text gives a `Page` with a `Heading`, `Text`, or `Link` for each part that it lays out, in reading order. Two things are not there yet: the
place of each letter, which VoiceOver's own cursor in a text would show, and the search for the next heading or link that it
offers in a page of the web.
