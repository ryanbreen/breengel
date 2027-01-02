# BreenGL

BreenGL draws windows: shapes, text, pictures, and a set of widgets, all on the GPU. It began as the library behind the desktop of
[Breenix](https://github.com/ryanbreen/breenix), an operating system of its own, and a program made with it looks the same there and on
macOS, to the pixel. Linux and FreeBSD are next, on Wayland.

It is written in Rust with no third-party crate. It reads fonts, PNG, and BMP itself, shapes text of any script, and draws it from
the outlines.

## What works

| | |
| --- | --- |
| Breenix | everything. Breenix still builds from its own copy, and [docs/breenix.md](docs/breenix.md) has the steps for taking this one |
| macOS on Apple silicon | windows, the menu bar with a program's own menus, full screen, light and dark, Retina, touchpads, input methods, and the clipboard. Programs that read the screen get a tree of what a window shows, which a test reads as they do. VoiceOver itself, and drags to and from other programs, have not been tried yet |
| Linux, FreeBSD | not yet. [docs/backends.md](docs/backends.md) says what each needs |

## Try it on a Mac

You need Rust, and nothing else.

```
cargo run --release -p breengel-bundle -- breengel-example --name "BreenGL Example" --icon crates/example/icon.png --opens
open "target/apps/BreenGL Example.app"
```

`breengel-bundle` makes a Mac application of any program in the workspace, with a signature that only your own Mac trusts. It replaces
an application only if that has its mark and the same identifier, and only once the new one is finished.

## Write a program

`crates/example` is one: a window with text, a button, a picture, a moving shape, a field, and a page to scroll. A program implements
`breengel::app::App`, draws into a `Surface`, and describes what it shows in a tree, which is how tests and programs that read the screen, such as VoiceOver, know it. It has no code for any
one system.

`crates/example-page` is a second one: pages of text in many scripts, with links, tabs, a history, a search, and sizes of text, all in the menu
bar, and it takes addresses from the system.

```
cargo run --release -p breengel-bundle -- breengel-example-page --name Letters --html --schemes http,https
open target/apps/Letters.app
```

- `breengel`: windows, events, the clock, and fonts
- `libbui`: buttons, fields, lists, menus, dialogs, and the look they share
- `libgfx`: shapes, pictures, and text, with gradients, shadows, blurs, round clips, groups, and blend modes in `libgfx::paint`
- `libshape`: [text of any script](docs/breengel.md#27-shaping-text-libshape), laid out without a window, from TrueType, PostScript, variable, and color fonts
- `libimg`, `libfont`, and `libicon`: pictures, fonts, and icons
- `bgl`: the device, as a [stream of commands](docs/stream.md)

A program that has one look of its own, light or dark, says so with `breengel::look::keep`.

A program that opens files from strangers can read them in a [helper that is shut off](docs/breengel.md#28-a-helper-that-is-shut-off-breengelhelper)
from files, the network, and other programs.

In a workspace of your own, set `overflow-checks = true` in the release profile, as this one does. The setting of a library's workspace does
not count there.

## Check that the pixels are right

```
cargo run --release -p breengel-suite
```

This runs 239 cases: the 224 of Breenix's own suite whose answers are pixels, text, pictures, or widgets, and 15 for gradients, shadows, blurs, and the
rest of `libgfx::paint`, which Breenix does not have yet. It draws without a window and ends with a table. `--left-out` names the other 178, which only Breenix's window manager can answer. In the 224 every pixel has to be
equal. In the 15 it has to be within the error that [the contract](docs/breengel.md#26-paints-glyphs-and-paths) states.

`cargo test` runs the tests of each library.

## Read more

- [docs/breengel.md](docs/breengel.md): the contract, which says what each call draws
- [docs/stream.md](docs/stream.md): the commands that every device gets
- [docs/backends.md](docs/backends.md): what a system has to have
- [docs/unsafe.md](docs/unsafe.md): what the unsafe code relies on
- [docs/origin.md](docs/origin.md): where every part comes from

## License

Licensed under either of the MIT License ([LICENSE-MIT](LICENSE-MIT)) or the Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE)), at your option. The fonts and some test data have licenses of their own, which [docs/origin.md](docs/origin.md) lists.
