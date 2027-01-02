# How Breenix takes this repository

[Breenix](https://github.com/ryanbreen/breenix) still has copies of its own of these libraries, under `libs/`. This page has the steps by
which it takes them from here, as it takes Wonderland and Gus Kit: a checkout that links lead to. Steps 1 to 3, 5 to 8, and 11 were tried once in a build
folder of Breenix, on its commit `a6198373ecbf`, and nothing was merged. After these steps its desktop, its programs, its suite, Gus Kit, and this
repository's example build for ARM64, and so does its kernel. Its tests that read or include the libraries pass, but for three that need a
Linux container and were not run. Built for x86-64, the example drew its first frame on a computer that runs Breenix, and the file is the same, byte for byte, as
the one from macOS (`breengel-example --picture FILE`). Breenix's own suite was not run on the new libraries.

Until then the copies are the ones that count. What changes in them goes here too, or it is lost on the day of the move.

## What is where

`breenix/system` is Breenix's side of the seam. It is a workspace of its own, because it uses libraries that only Breenix has. Breenix reaches
it through a link, so that its paths lead into Breenix's `libs/`:

```
breengel      -> build/breengel                     the checkout, which scripts/lanes.py moves
libs/NAME     -> ../breengel/crates/NAME            14 libraries
libs/system   -> ../breengel/breenix/system         the seam
```

Every other crate says `breengel-system = { path = "../system" }`. Here that is macOS's, and there, through the links, Breenix's. Cargo takes
`..` off a path without looking at links, which is what makes this work. It does look at them when it is started inside one, so start it from
Breenix's top folder with `--manifest-path`.

## The steps

In Breenix:

1. Remove `libs/` `bgl`, `breengel`, `console-font`, `libbui`, `libclipboard`, `libfont`, `libgfx`, `libgfx-pixel`, `libgfx-ref`, `libicon`,
   `libimg`, `libimg-encode`, `libjson`, and `libpixcheck`, and make the links above, with one more for `libshape`, which Breenix does not have yet. Ignore `breengel` as `guskit` is ignored where a
   script lists files.
2. In the `Cargo.toml` at the top, take `libs/libclipboard` out of `members`, and add `breengel`, `libs/system`, `libs/breengel`, `libs/bgl`,
   `libs/libbui`, and `libs/libclipboard` to `exclude`. Add `breengel-system = { path = "libs/system" }` to `dev-dependencies`, and with its own path to
   `tools/ui-host-tests` and `tools/gfx-refgen`: they include files of the libraries, which name that crate.
3. In `scripts/lanes.py`, add `'breengel': 'breengel'` to `LINKS` and `'breengel': 'BreenGL'` to `TITLES`. `BREENGEL` then names the repository, as
   `GUSKIT` does.
4. In `userspace/programs/build.sh`, fetch a checkout that is missing, as the two lines above it do.
5. Change the programs in the places below.
6. Move the tests that need Breenix's files to `tools/ui-host-tests/tests`: `uitest_app`, `uitest_keyboard`, the launcher's part of `rows`, the window
   title's part of `look`, `boot_producers` and `stage` of `libgfx-ref`, and `store` of `libclipboard`.
7. Change the tests that read a library's source: `font_scratch_packing`, `gfx_batch_order`, `gfx_device_contention`, `ui_tree_page`,
   `window_dispatch_diagnostic`, `scaled_blit_admission`, `blauncher_present`, and `input_watermark_order`. The lock is in `libs/system/src/shared/slot.rs` now, a window's
   tree pages and its frame's time are in `libs/system/src/window.rs`, and a stand-in for the system is a stand-in for `breengel-system`.
8. Remove `scripts/host-test-graphics.sh` with its part of `scripts/host-checks.py`, and the entries of `libgfx-ref` in `scripts/frozen-copies.json` and
   `.gitattributes`. The libraries' own tests run here.
9. In `tools/bdev`, know a third checkout beside `WONDERLAND` and `GUSKIT`. A program has to be built again when a library that it uses changed between two
   commits of this repository, and the kernel when `console-font` or `libpixcheck` did, which `IMAGE_INPUTS` lists. This is the largest of the three steps that were not tried.
10. In `scripts/gate-artifacts.py`, list this checkout's files, as it does for Gus Kit.
11. Bring every `Cargo.lock` up to date that names one of the libraries. Only `breengel-system` is new in them.

In Gus Kit nothing changes for Breenix: its paths `../../libs/NAME` go on working. To run on a Mac as well it needs the two changes at the end.

## What changes in Breenix's programs

| Where | Before | After |
| --- | --- | --- |
| `bwm/drag_socket.rs` | `breengel::drag::PATH` | `breengel::system::drag::PATH` |
| `bgallery/pages/progress_bars.rs` | `is_cancelled()` | `is_canceled()` |
| `suite_breengel/stage_painter.rs`, `uitest_suite/proof_wm_checks.rs` | a field `colour` | `color` |
| `suite_breengel/main.rs` | its own surface with guarded edges | the one in `crates/suite/src/guarded.rs`, by `#[path]` |
| `suite_breengel/raster.rs`, `suite_breengel/widgets.rs` | pointers into that surface | `fb().memory_mut()` and `bytes()` |
| `suite_breengel/main.rs` | `FrameBuf::from_raw`, which is unsafe | `FrameBuf::over`, which owns its pixels |

Everything else compiles as it is. `libbreenix` stays what Breenix's programs use for all that is not drawing.

## What it costs there

Nothing for each command: `breenix/system` passes the kernel's calls on with `pub use`, so a command stream goes from the library to the kernel as
before, with no allocation and no copy between. `tests/agreement.rs` there compares this repository's validator of streams with the kernel's on
50,000 streams with something changed in each. This one refuses what the kernel refuses, and two things more: a source rectangle that leaves
its texture, and a stream that costs more than its limit of work. Where both take a stream, they count the same area for it.

## What its kernel does not have yet

`PAINT`, `CLIP`, and the pipelines `COVERAGE_OVER` and `SOLID_OVER` of [stream.md](stream.md). Until it has them `gpu::PAINTS` is `false` there, and
what [section 26](breengel.md#26-paints-glyphs-and-paths) adds is not drawn. Nothing that Breenix's programs draw today needs them. `breenix/system` takes the numbers of these
commands from `crates/stream`, by way of the link `breengel`, so no link is added.

## Two changes for Gus Kit on a Mac

- The folder of fonts is the one that holds `breengel::system::fonts::display()`, and not `/usr/share/fonts`.
- Its own dark look is one that Breenix's desktop settings name. Where there are none it says `breengel::look::keep("current", true)`.
