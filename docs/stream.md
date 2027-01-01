# The stream of commands

BreenGL tells a device what to draw in one language: a stream of 32-bit words. `breengel-stream` defines it, checks it, and
reads it for a device's translator. Breenix's kernel takes the same stream. It is small on purpose: whole numbers, a fixed
catalog of 16 pipelines, and no shader that a program brings. That is what makes the same pixels possible everywhere.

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
| 5 `OVER` | ox, oy, tx, ty | `s + div255(d × (255 − s.a))` in each channel |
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

`COVERAGE_SPANS` rasterizes a glyph at 8 sub-rows a pixel with the nonzero rule. Its buffer has, from byte `at` on, `8h + 1`
indexes and then the crossings of each sub-row from left to right, each a 32-bit float `x` and a signed winding. A pixel's
coverage is the sum of what the spans cover of it, divided by 8, times 255, and rounded down. The sums are in single precision
and in this order, with no fused multiplications, because the last bit counts.

## Checks and limits

`stream::walk` reads a stream once, before any of it is drawn. It finds each resource through the caller, clips each rectangle,
adds up the work, and tells a translator what is left. The first thing wrong refuses the whole stream, with the command's index and a
number from `stream::error`. A stream has at most 65,536 draws, 1,048,576 instances, 64 MiB of buffers, and 2³¹ units of work.

## Order

Commands take effect in their order, and so do the rectangles of one command. Blending reads what is already there. A device that
can do that within one draw says so with `gpu::BLENDS_IN_ORDER = true`. One that reads a copy of the target does not: `walk`
then refuses a blended command whose rectangles overlap (`Blending::Apart`), and the library begins another command there.

## Losing the device

A device can fail, and then every context, target, texture, and buffer of it is gone. Calls that name one return `ESTALE`. The
next context is on a new device. BreenGL makes its own targets, glyphs, and tables again and draws the whole window.
A program's own textures are the program's: `libgfx::surface::losses()` counts the losses, and a program that finds a new number
there uploads its pictures again.
