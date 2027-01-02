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

`COVERAGE_SPANS` rasterizes a glyph at 8 sub-rows a pixel with the nonzero rule. Its buffer has, from byte `at` on, `8h + 1`
indexes and then the crossings of each sub-row from left to right, each a 32-bit float `x` and a signed winding. A pixel's
coverage is the sum of what the spans cover of it, divided by 8, times 255, and rounded down. The sums are in single precision
and in this order, with no fused multiplications, because the last bit counts.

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
| work in one pixel of one instance | 2²⁹ steps |

Work is what a stream costs a device. Each command counts 2¹² steps and each instance 2⁸, drawn or not. To begin on a target
counts 2¹⁹: for a `CLEAR` of all of it, for each `COPY`, and for the first draw after either or after a `BEGIN` of another target.
That is one price for every size, because a device was measured to take as long for a small target as for a large one.

A blended command may count 2¹⁹ too. A device that blends with a copy of the target leaves the target to make it, and comes
back. Blended commands that keep apart share a copy, so a line of text needs one. A command that lies on what was drawn since
then needs another, and so does one that comes after 64 boxes or that is the fifth place far from the others.
`breengel_stream::blend` has the rule, and a translator makes its copies by it.

Then each pixel counts, by its pipeline:

| Steps of a pixel | Pipelines |
| --- | --- |
| 1 | `SOLID`, `COPY`, and the commands `CLEAR` and `COPY` |
| 128 | `OVER`, `OVER_STRAIGHT` |
| 256 | `COVERAGE`, `BITMAP_TEXT` |
| 2,048 | `CIRCLE_FILL`, `CIRCLE_OUTLINE` |
| 4,096 | `ROUNDED_RECT`, `TRIANGLE` |
| 8,192 | `COPY_SCALED`, `NEAREST_SCALED`, `LINE` |
| 32,768 | `GRADIENT_V` |
| 8,192, and as many for each crossing of its row | `COVERAGE_SPANS` |
| 16,384, and 512 for each texel that it may cover | `BOX_FILTER` |

A blended command also counts the pixels that are copied for it: those of the box around its rectangles, and, where that joins
the copy of an earlier one, the pixels between the two, which are at most 2¹⁶ for a command and 2²⁴ for a stream.

The one pixel's limit is there because a device gives up on a pixel that takes too long, and everything it holds is then lost. A
picture that shrinks by more than that allows is shrunk in two steps, as `libgfx` does.

On an M-series Mac, the slowest streams that these limits let through took about half a second, and one reading 1.35 seconds.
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
