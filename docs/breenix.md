# How Breenix takes this repository

[Breenix](https://github.com/ryanbreen/breenix) has no copy of these libraries. Its `breengel.toml` names a commit of this repository, its
`scripts/lanes.py breengel` puts that commit into `build/breengel`, and links lead there, as they do to Wonderland and Gus Kit.

## What is where

`breenix/system` is Breenix's side of the seam. It is a workspace of its own, because it uses libraries that only Breenix has. Breenix reaches
it through a link, so that its paths lead into Breenix's `libs/`:

```
breengel                     -> build/breengel                       the checkout
libs/NAME                    -> ../breengel/crates/NAME              14 libraries
libs/system                  -> ../breengel/breenix/system           the seam
libs/gpu-abi/src/breengel    -> ../../../breengel/crates/stream/src  the stream and its check, as a module
```

Every other crate says `breengel-system = { path = "../system" }`. Here that is macOS's, and there, through the links, Breenix's. Cargo takes
`..` off a path without looking at links, which is what makes this work. It does look at them when it is started inside one, so start it from
Breenix's top folder with `--manifest-path`.

## One check of the stream

The kernel checks a program's drawing commands with the files of `crates/stream`. They are a module of its crate `gpu-abi`, and not a crate
that it depends on, so the kernel gets no new dependency. For that reason a file in `crates/stream/src` names the others with `super::`, and never
with `crate::`, and it uses nothing outside `core` and `alloc`. What only Breenix has stays in `gpu-abi`: its system calls, the command with which its
tests time the device, and its smaller limits, which it says through `stream::Rules`. The kernel's translator for VirGL takes the copies of a blended draw from
`blend::Group`, as the check counts them, so what is counted is what is done.

## A change here that Breenix needs

1. Make it here, with this repository's tests.
2. In Breenix, write its commit into `breengel.toml`, and change what the programs or the kernel need with it, in one commit.
3. Breenix's suites `breengel`, `gui-apps`, `window-manager`, and `gpu` say whether the desktop still draws as it did.

To try one before it is a commit of this repository's main branch, name a branch or a folder: `scripts/lanes.py breengel PATH` for a build in the
checkout, `scripts/lanes.py run --breengel PATH` in a lane, and `bdev sync-userland --commit REF --breengel PATH` for a computer that runs Breenix.
Breenix's `docs/lanes.md` has more of this, and its `tools/bdev/README.md` says when a program or the kernel is built again.

The tests that need Breenix's files are in its `tools/ui-host-tests`: those of its windows' tree, its launcher, its window titles, its boot pictures, and
its clipboard. The libraries' own tests run here.

## What it costs there

Nothing for each command: `breenix/system` passes the kernel's calls on with `pub use`, so a command stream goes from the library to the kernel
with no allocation and no copy between. `breenix/system/tests/agreement.rs` holds the numbers of events and of a window's state to the kernel's.

## What only some of its devices have

`PAINT`, `CLIP`, and the pipelines `COVERAGE_OVER` and `SOLID_OVER` of [stream.md](stream.md): the kernel draws them on VirGL, where the host lets a program
hand out a second color. It says so with `profile::PAINTS`, which `gpu::paints()` reads, and picks its `stream::Rules` by it: the shared check refuses the two
commands, and a pipeline from `Rules::PIPELINES` on, where `Rules::PAINTS` is `false`. What [section 26](breengel.md#26-paints-glyphs-and-paths) draws on the other
devices is said there.

`Rules::steps` counts more than `draw::steps` for the pipelines that VirGL takes longer for, and `Rules::depth` for a pixel of many texels or crossings.
The devices that take no paints were not measured, so the kernel counts much more there.
`gpu::steps` and `gpu::depth` say the same numbers to `libgfx`.
`Rules::PIXEL` counts in the steps of `draw::steps`. It cannot be more than `limits::PIXEL`: a kernel whose limit is does not build.

## Gus Kit

[Gus Kit](https://github.com/ryanbreen/guskit) names the libraries as `../../libs/NAME`. In a Breenix checkout these are the links above, so it draws
with the same commit as the rest of the desktop. Its source is the same for macOS, where the links have to lead to `crates`, with `libs/system`
to macOS's. There it also needs a stand-in for what it takes of libbreenix itself: sound, sockets, and files. That is in no repository yet.
