# Where every part comes from

BreenGL is licensed under the MIT License or the Apache License, Version 2.0, at your option. Every file was looked at before it came
here. This page says what each was made from.

No code here is from another graphics, window, or font library, and nobody read one to write it. It was written by its author with the
help of AI tools, from published specifications, Apple's reference pages, and the names and numbers in Apple's headers. There is no
third-party crate.

## Copied from Breenix

These are copies of [Breenix](https://github.com/ryanbreen/breenix)'s own libraries at commit
`245b8fd4345f1697cc497086749a9d225de82bb3`, where they were written and where their history is.

| Crate | Made from |
| --- | --- |
| `breengel`, `bgl`, `libgfx`, `libgfx-pixel` | [the contract](breengel.md) |
| `libgfx-ref` | the same contract, on the CPU. Its font, rasterizer, and counters are copies of `libfont`'s, kept so that it stays another way to the same pixels |
| `libfont` | the OpenType specification |
| `libimg`, `libimg-encode` | the PNG specification, RFC 1950, RFC 1951, and Microsoft's published layouts of BMP headers |
| `libbui`, `libclipboard` | the contract, and Breenix's design of its desktop |
| `libicon` | drawings in code. The curves of `easing` were written again for this repository, from their formulas |
| `libjson` | RFC 8259 |
| `console-font` | Breenix's own drawings of the characters, as strokes in its `tools/console-font` |
| `libpixcheck` | FIPS 180-4 for SHA-256, and its own comparisons |
| `suite` | the cases of Breenix's suite `breengel` whose answers are pixels, text, pictures, or widgets |

**One thing to know:** the 5 by 7 letters in `libgfx/src/font.rs` and `libgfx-ref/src/font.rs` follow the traditional shapes of dot-matrix
displays. They were typed in as numbers early in Breenix, and the commit does not say after what. Only the suite and Breenix's panels use them.

## New here

| Part | Made from |
| --- | --- |
| `stream` | the contract, and the numbers of Breenix's own command stream |
| `libgfx/src/paint.rs`, `libgfx/src/glyphs.rs`, `libgfx/src/matrix.rs`, `libgfx-ref/src/paint.rs` | W3C's CSS Images, CSS Backgrounds and Borders, CSS Transforms, and Compositing and Blending, and the formulas in [stream.md](stream.md) |
| `libshape` | the OpenType specification with Microsoft's pages on each script, the Unicode Standard's annexes 9 and 24 and its report 51, Adobe's technical notes 5176 and 5177, and Apple's TrueType Reference Manual. Core Text was run beside it, as a program whose answers can be measured |
| `system` | Apple's reference pages and the names and numbers in its headers, for Metal, AppKit, Core Text, Core Graphics, Core Foundation, Security, and the Objective-C runtime |
| `system/src/mac/pipelines.metal` | the formulas in [stream.md](stream.md) |
| `breenix/system` | Breenix's calls. Its clipboard, drags, and local time come from Breenix's `libclipboard` and `breengel` |
| `example`, with its icon and picture | nothing else. Both pictures were drawn by a script |
| `example-page` | nothing else. The lines of its first page are from the United Nations' Universal Declaration of Human Rights |
| `breengel/src/helper.rs`, `system/src/mac/confine.rs`, `system/src/mac/spawn.rs`, `example-helper` | Apple's pages on the App Sandbox, on helper tools, and on code signing, its headers of Mach ports, and macOS's manual pages of `setrlimit`, `posix_spawn`, and `sandbox_init` |
| `bundle` | Apple's pages on bundles, and the layout of an icon file |

What was left behind in Breenix: its drivers, the numbers of its devices, its kernel's interface, and the reviews of its reference pictures.

## Data

| Files | From | License |
| --- | --- | --- |
| `fonts/DejaVuSans.ttf`, `fonts/DejaVuSansMono.ttf` | the DejaVu fonts, unchanged | `fonts/LICENSE-DejaVu`: free to use and to pass on with that text. A bundle carries it |
| `crates/libshape/src/unicode.bin` | made by `crates/libshape/unicode.py` from the Unicode Character Database 17.0 | `crates/libshape/LICENSE-UNICODE`: free to use and to pass on with that text |
| `testdata/breengel/png/*.png` | PngSuite, by Willem van Schaik | free for any purpose, with the notice in `testdata/breengel/png/LICENSE` |
| `testdata/breengel/png/*.bgra` | those pictures, decoded by another decoder | the same |
| `testdata/breengel/inflate/` | made for the suite | CC0 1.0 |
| `testdata/breengel/fonts/`, `testdata/breengel/fonts-corpus/` | made for the suite by scripts | as the code |
| `crates/suite/frames/` | rendered by `libgfx-ref`, or `libgfx` for the icons, and reviewed in Breenix. Three show DejaVu's letters | as the code |
