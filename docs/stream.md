# The stream of commands

BreenGL tells a device what to draw in one language: a stream of 32-bit words. `breengel-stream` defines it, checks it, and
reads it for a device's translator. Breenix's kernel takes the same stream, but for [what not every device has](#what-not-every-device-takes). It is small on purpose: a fixed
catalog of 18 pipelines and one paint, and no shader that a program brings. That is what makes the same pixels possible everywhere.

## Resources

A **target** is drawn into and can be read from. A **texture** is uploaded and read from. A **buffer** holds rows of bytes.
Handles are 64-bit numbers, and 0 names nothing. Targets and textures are at most 16,384 pixels on a side.

| Format | Bytes of a pixel |
| --- | --- |
| 0, `B8G8R8A8` | blue, green, red, alpha |
| 1, `R8G8B8A8` | red, green, blue, alpha |
| 2, `R8` | one: coverage, or the bits of a bitmap font |

A color is `0xAARRGGBB`. Colors are premultiplied, except in the texture of `OVER_STRAIGHT`. They are the bytes of sRGB as they
are, with no conversion before or after blending. Coordinates start at the top left, and a rectangle is half-open.

## Commands

Each begins with its code and its length in words, both counted.

| Code | Words after those two | What it does |
| --- | --- | --- |
| 1 `BEGIN` | target (2) | what follows is drawn there; the scissor becomes the whole target |
| 2 `CLEAR` | color | sets every pixel inside the scissor |
| 3 `DRAW` | pipeline, color, n, n × (x0, y0, x1, y1) | `SOLID` rectangles |
| 4 `DRAW_BUFFER` | pipeline, color, buffer (2), offset, n | the same, with the rectangles in a buffer |
| 5 `COPY` | source (2), sx, sy, w, h, destination (2), dx, dy | copies pixels between two resources of one format |
| 6 `DRAW_SAMPLED` | pipeline, texture (2), n, n × (x0, y0, x1, y1, sx, sy) | `COPY` rectangles: a pixel for a pixel |
| 8 `SCISSOR` | x0, y0, x1, y1 | limits what is drawn until the next `BEGIN` |
| 9 | pipeline, color, texture (2), buffer (2), bytes, n, n × (rectangle (4), parameters (16)) | any pipeline |
| 10 `PAINT` | source, flags, texture (2), n, b, n × (x0, y0, x1, y1), b words of a block | [one shape](#paint-and-clip) with a color, a gradient, a picture, a shadow, or a blur |
| 11 `CLIP` | n, n × shape (20) | until the next `CLIP` or `BEGIN`, what is drawn is mixed with what was there by the coverage of all n shapes |

A parameter that a pipeline does not use is 0, or the stream is refused. In `COPY_SCALED`, `OVER`, and `OVER_STRAIGHT` the color is a set of flags instead:
1 takes the source as opaque, and 2, for the last two, leaves the target opaque.

## Pipelines

`s` is the source's pixel, `d` the target's, and `c` the command's color. All are bytes. `div255(x)` is
`(x + 128 + ((x + 128) >> 8)) >> 8`, which is `x / 255` rounded to the nearest. `(ox, oy)` is the origin in the parameters, and
`(tx, ty)` the texel that is shown there.

| Pipeline | Parameters | A pixel `(x, y)` of the rectangle becomes |
| --- | --- | --- |
| 0 `SOLID` | | `c` |
| 1 `COPY` | dx, dy, opaque | the texel `(x + dx, y + dy)`, with alpha 255 if `opaque` |
| 2 `COPY_SCALED` | ox, oy, tx, ty, n | the texel `(tx + ⌊(x − ox) / n⌋, ty + ⌊(y − oy) / n⌋)` |
| 3 `NEAREST_SCALED` | ox, oy, w, h, tx, ty, sw, sh | the texel `(tx + ⌊(x − ox) × sw / w⌋, ty + ⌊(y − oy) × sh / h⌋)` |
| 4 `BOX_FILTER` | the same | the mean of the texels that the pixel covers, rounded to the nearest, with alpha 255 |
| 5 `OVER` | ox, oy, tx, ty | `s + div255(d × (255 − s.a))` in each channel, and 255 where that is more |
| 6 `OVER_STRAIGHT` | the same | as `OVER`, after `s.rgb = div255(s.rgb × s.a)` |
| 7 `COVERAGE` | ox, oy, tx, ty, lcd | `div255(f × c + (255 − f) × d)`, with alpha 255. `f` is the texel, or with `lcd` one for each channel |
| 8 `COVERAGE_SPANS` | ox, oy, w, h, at | the same, with `f` from a glyph's crossings (below) |
| 9 `BITMAP_TEXT` | ox, oy, tx, ty, w, h, n, bytes | the same, with `f` 0 or 255 from a bit of a row, or a texel, each `n` pixels large |
| 10 `LINE` | x0, y0, x1, y1 | `c` on the line, by section 5.3 of the contract |
| 11 `CIRCLE_FILL` | cx, cy, r | `c` where `dx² + dy² ≤ r²` |
| 12 `CIRCLE_OUTLINE` | cx, cy, r | `c` on the midpoint circle, by section 5.5 |
| 13 `ROUNDED_RECT` | x, y, w, h, r | `c` inside, by section 5.6 |
| 14 `GRADIENT_V` | y, h, last color | the mix of both colors at the row, rounded to the nearest |
| 15 `TRIANGLE` | three points | `c` where no edge has the pixel outside |
| 16 `COVERAGE_OVER` | ox, oy, tx, ty | `s = div255(c × f)`, and then as `OVER`. `f` is the texel's first channel |
| 17 `SOLID_OVER` | | as `OVER`, with `s = c` |

`COVERAGE_SPANS` rasterizes a glyph at 8 sub-rows a pixel with the nonzero rule. Its buffer has, from byte `at` on, `8h + 1`
indexes and then the crossings of each sub-row from left to right, each a 32-bit float `x` and a signed winding. A pixel's
coverage is the sum of what the spans cover of it, divided by 8, times 255, and rounded down. The sums are in single precision
and in this order, with no fused multiplications, because the last bit counts.

## Paint and clip

A `PAINT` draws one shape, and its rectangles are only where it is drawn. Its block has at least 46 words. Those marked *f* are
32-bit floats within ±2²⁴. A word that its source does not use is 0.

| Words | What they are |
| --- | --- |
| 0 to 19 | the shape: a matrix `xx, xy, x0, yx, yy, y0` *f* from the middle of a pixel to the shape's own space, a box there (left, top, right, bottom) *f*, the radii of its corners (across and down, clockwise from the left top one) *f*, and the pixels in one unit across and down *f* |
| 20 to 31 | with `HOLE`, a second box and its radii, in the same space |
| 32 to 37 | a matrix *f* from the middle of a pixel to the source's space |
| 38, 39 | opacity, 0 to 255, and the color, premultiplied |
| 40 to 43 | a picture's or a blur's texels (left, top, right, bottom), or for a shadow half the width, half the height, the radius, and `1 / (σ√2)` *f* |
| 44, 45 | samples of a picture each way, 1 to 8, and the count of stops (1 to 64) or weights (1 to 33) |
| 46 on | stops: place *f*, `1 / (place − the last place)` or 0 *f*, and color. Or weights |

| Source | The color `s` of a pixel |
| --- | --- |
| 0 color | the block's color |
| 1 linear, 2 radial, 3 conic | `t` is `u`, `√(u² + v²)`, or the angle of `(u, v)` in turns, clockwise from the right. The two stops around `t` are mixed, premultiplied. Before the first and after the last their own color holds |
| 4 picture | the mean of its samples, each of which mixes four texels in 256ths, or with `NEAREST` takes one |
| 5 shadow | the color, by how much of a Gaussian around the pixel falls on the box. With round corners it is summed in 16 strips |
| 6 blur | the sum of `2n − 1` texels across, or down with `DOWN`, by their weights in 65,536ths |

No sample of a picture reads outside of the rectangle of words 40 to 43. Beyond its sides the texels of its edge go on. With `REPEAT` it begins
again: a place is brought into the rectangle by taking whole sizes away, and what rounding leaves before the first texel is in the last one.

The flags are the blend mode (bits 0 to 4), `HOLE` (5), `OPAQUE` (6: alpha becomes 255), `REPEAT` (7), `NEAREST` (8), `SOLID` (9: a
picture's alpha is taken as 255), `RED` (10) and `ALPHA` (11: a picture's channel says how much there is of the color), `INSIDE` (12: a shadow is
where its box is not), and `DOWN` (13). Blend modes 0 to 15 are those of W3C's
[Compositing and Blending](https://www.w3.org/TR/compositing-1/), in its order. 16 adds, 17 keeps what is there as far as the
source has alpha, and 18 takes it away.

A box's **coverage** is the product of what its four edges leave of the pixel, each a ramp one pixel wide, and at a round corner not
more than a ramp across the ellipse. `k` is the coverage from 0 to 255 and `o` the opacity. Then `s` becomes `div255(s × div255(k × o))`, and is
blended. Where clips hold, a pixel then becomes `div255(c × new + (255 − c) × old)`, with `c` the product of their coverages. That is so for
`CLEAR` and for every pipeline too, but not for `COPY` (5).

All floats are single. Only sums, products, quotients, and square roots are taken, each rounded by itself in the order of
`crates/libgfx-ref/src/paint.rs`, so that two devices come to the same bytes.

## Checks and limits

A stream may come from a stranger: a program can draw what another process sent it. `stream::walk` reads a stream once, before
any of it is drawn. It finds each resource through the caller, clips each rectangle, adds up the work, and tells a translator
what is left. The first thing wrong refuses the whole stream, with the command's index and a number from `stream::error`. The
words, and the tables in buffers, must not change meanwhile: what another process can still write to is copied first.

**Every source rectangle lies inside its texture**, or the stream is refused (`SOURCE_RECT`, 23). That holds for the texels that
a rectangle names before it is cut to the target and the scissor, so a stream is good or not wherever it is drawn. For
`NEAREST_SCALED`, `BOX_FILTER`, and `BITMAP_TEXT` it holds for the source rectangle in the parameters, where a row of bits is one
texel. A rectangle of no pixels names no texels.

| Limit | At most |
| --- | --- |
| a stream | 80 MiB |
| commands that draw, clear, or copy | 65,536 |
| instances | 1,048,576 |
| buffers | 64, and 64 MiB in all |
| work in all | 2³¹ steps |
| work in one pixel of one instance | 2²² steps |

Work is what a stream costs a device. Each command counts 2¹² steps and each instance 2⁸, drawn or not. To begin on a target
counts 2¹⁹: for a `CLEAR` of all of it, for each `COPY`, and for the first draw after either or after a `BEGIN` of another target.
That is one price for every size, because a device was measured to take as long for a small target as for a large one.

A blended command, which each `PAINT` is, may count 2¹⁹ too. A device that blends with a copy of the target leaves the target to make it, and comes
back. Blended commands that keep apart share a copy, so a line of text needs one. A command that lies on what was drawn since
then needs another, and so does one that comes after 64 boxes or that is the fifth place far from the others.
`breengel_stream::blend` has the rule, and a translator makes its copies by it.

Then each pixel counts, by its pipeline:

| Steps of a pixel | Pipelines |
| --- | --- |
| 1 | `SOLID`, `COPY`, and the commands `CLEAR` and `COPY` |
| 2 | `OVER`, `OVER_STRAIGHT`, `COVERAGE`, `BITMAP_TEXT`, `LINE`, `CIRCLE_FILL`, `CIRCLE_OUTLINE`, `COVERAGE_OVER`, `SOLID_OVER` |
| 4 | `COPY_SCALED`, `NEAREST_SCALED`, `ROUNDED_RECT`, `GRADIENT_V`, `TRIANGLE` |
| 64, and as many for each crossing of its row | `COVERAGE_SPANS` |
| 128, and 4 for each texel that it may cover | `BOX_FILTER` |
| 4, and for a gradient `2 + stops / 2`, a picture `2 + 2 × samples²`, a shadow 4, or 32 with round corners, and a blur `2 + weights` | `PAINT`, with 4 more for a blend mode |
| 4 more for each shape | anything under a `CLIP` |

These are what a pixel was measured to take beside one of `SOLID`, over 16.8 million pixels, rounded up. A whole screen of a gradient is
one rectangle. A system whose device takes longer for a pipeline counts more for it, and may have a smaller limit for one pixel
(`stream::Rules`). It may also count the texels or the crossings of a rectangle's deepest pixel once more, which a device comes to one after
another (`Rules::depth`). Breenix's kernel does all three. `gpu::steps` is what a system counts, and the library divides its work by that.

A blended command also counts the pixels that are copied for it: those of the box around its rectangles, and, where that joins
the copy of an earlier one, the pixels between the two, which are at most 2¹⁶ for a command and 2²⁴ for a stream.

The one pixel's limit is there because a device gives up on a pixel that takes too long, and everything it holds is then lost. A
picture that shrinks by more than that allows is shrunk in two steps, as `libgfx` does.

On an M-series Mac, the slowest streams that these limits let through took about half a second, and two readings 1.2 and 1.35 seconds.
They are those of some 4,000 changes of target or copies. All others that were tried took less than 0.2 seconds.
`crates/system/tests/costs.rs` measures it. A stream that is refused draws nothing, and the program goes on. So it does when the
device is lost ([below](#losing-the-device)).

## Order

Commands take effect in their order, and so do the rectangles of one command. Blending reads what is already there. A device that
can do that within one draw says so with `gpu::BLENDS_IN_ORDER = true`. One that reads a copy of the target does not: `walk`
then refuses a blended command whose rectangles overlap (`Blending::Apart`), and the library begins another command there.

## Losing the device

A device can fail, and then every context, target, texture, and buffer of it is gone. Calls that name one return `ESTALE`. The
next context is on a new device. BreenGL makes its own targets, glyphs, and tables again and draws the whole window.
A program's own textures are the program's: `libgfx::surface::losses()` counts the losses, and a program that finds a new number
there uploads its pictures again.

## What not every device takes

`PAINT`, `CLIP`, `COVERAGE_OVER`, and `SOLID_OVER`: Breenix's kernel has them on VirGL alone. A system says with `gpu::paints()` whether it takes all four.
Where it does not, `libgfx::paint` draws [the nearest picture](breengel.md#26-paints-glyphs-and-paths) that the older pipelines have.
