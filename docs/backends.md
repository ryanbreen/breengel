# Another system behind BreenGL

Everything above the crate `breengel_system` is the same on every system: shapes, text, pictures, widgets, and how a window
redraws. That crate is the seam. The workspace names one of two:

- `crates/system` is macOS: Metal, AppKit, Core Text, and Foundation, through bindings of BreenGL's own. It is the only crate
  here with unsafe code ([unsafe.md](unsafe.md)).
- `breenix/system` is [Breenix](https://github.com/ryanbreen/breenix). Its names are the kernel's own calls, passed on with
  `pub use`, so nothing is allocated or copied between a program and the kernel ([breenix.md](breenix.md)).

A new system is a third crate with the same names. `crates/suite` then says whether its pictures are right.

## What a system must have

| Part | What it says | Breenix | macOS | Vulkan on Wayland, for Linux and FreeBSD |
| --- | --- | --- | --- | --- |
| `gpu::context_create_for`, `context_destroy` | a context, which submissions are made in | a kernel context | a command queue that all contexts share | one `VkDevice` and queue, a command pool for each context |
| `gpu::target_create`, `texture_create`, `buffer_create`, `resource_destroy` | [resources](stream.md#resources) | kernel objects | `MTLTexture`, `MTLBuffer` | `VkImage`, `VkBuffer`, and memory. Destroying waits for the last fence that uses it |
| `gpu::upload` | pixels or bytes into a resource, in order with submissions | `IMAGE_UPLOAD` | shared memory and a blit | a staging buffer and `vkCmdCopyBufferToImage` |
| `gpu::submit` | checks and draws [a stream](stream.md) | the kernel checks it and writes the device's commands | `stream::walk` checks it and fills instances, then one render encoder for each run of targets | the same walk, `vkCmdBeginRendering`, one pipeline for each of the 18 and one for each source of `PAINT`, and instances in a storage buffer |
| `gpu::wait` | until a fence is done, or a time | a kernel fence | `waitUntilCompleted`, or a handler | a timeline semaphore and `vkWaitSemaphores` |
| `gpu::readback` | pixels of a target as `B, G, R, A` | a copy by the device | a blit into shared memory | `vkCmdCopyImageToBuffer` into host memory |
| `gpu::paints()` | whether it takes [`PAINT`, `CLIP`, and the two pipelines that go with them](stream.md#paint-and-clip) | as the kernel says of the device | `true` | `true` |
| `gpu::BLENDS_IN_ORDER` | whether [one draw may overlap itself](stream.md#order) | `false` | `true`: a tile's pixels are read in the order of the draws | `false` at first: the target is read as an input attachment, with a barrier between draws. `VK_EXT_rasterization_order_attachment_access` makes it `true`, where a driver has it |
| `gpu::current_mode`, `modes`, `set_mode` | the screen's size and scale | the kernel's modes | the screen's. `set_mode` changes only what the program lays out for | `wl_output` |
| `window::create`, `destroy`, `set_title`, `register`, `resize` | a window and its target | system call 414 | `NSWindow`, and a target of its own | `wl_surface` with `xdg_toplevel`. The title bar is the compositor's by `xdg-decoration`, or BreenGL's own where that is missing |
| `window::acquire`, `commit`, `commit_no_change` | take a target, show it with what changed in it | three buffers that the compositor takes turns with | one target, copied to the layer's next drawable | `vkAcquireNextImageKHR` and `vkQueuePresentKHR`, with the same copy |
| `window::next_frame_ns` | when the next frame should be drawn | 16 ms after the last | the screen's own ticks, up to 120 Hz | `wl_surface.frame` |
| `window::stay` | the program was asked to close, and the user decided against it | nothing: nobody waits for that | AppKit's answer that the program does not end | nothing |
| `window::scale` | device pixels to the unit, 1 to 4 | one for the desktop | the screen's backing scale | `fractional-scale-v1`, rounded up, with a `wp_viewport` |
| `window::read_events`, `with_id(EVENT_FD)`, `io::poll_ns` | wait for events, and for a program's own descriptors | the window's ring | AppKit's loop on a second stack | the connection's descriptor, in one `poll` with the program's. No second stack |
| `window::list` | which windows are in front, covered, or minimized | the kernel's | `NSWindow`'s | `xdg_toplevel`'s states |
| `window::set_caret`, and the events `MARKED` and `TEXT` | text that is being composed | none yet | `NSTextInputClient` | `text-input-v3` |
| `window::set_fine_scroll`, and `SCROLL_FINE`, `MAGNIFY`, `ROTATE` | a touchpad | none yet | `scrollWheel`, `magnifyWithEvent`, `rotateWithEvent` | `wl_pointer.axis_source`, and `pointer-gestures-v1` |
| `window::set_menus`, `HAS_MENUS`, and the event `MENU` | [a window's menus](breengel.md#291-menus) | none: a program draws its own | `NSMenu`, joined with the menus that each program has | none: a program draws its own |
| the events `OPEN` and `OPEN_ADDRESS` | files and addresses that the system hands over | none | `application:openURLs:`, and the bundle says which | the arguments, by the `Exec` and `MimeType` of a `.desktop` file |
| `window::set_full_screen` | | none | the green button's own | `xdg_toplevel.set_fullscreen` |
| `window::Trees` | the tree that a test reads a window by | shared pages | none | none |
| `window::show_tree`, and the events `READ` and `ACT` | [the same tree for programs that read the screen](breengel.md#294-for-programs-that-read-the-screen) | none | objects of `NSAccessibilityElement` | AT-SPI, over D-Bus |
| keys | Linux's key codes, with the text that each makes ([below](#keys-and-text)) | the compositor's layout, which sends the text again on its own | `NSEvent`, through a table of key codes, and the input context | `wl_keyboard`'s codes are these. The text comes from its XKB keymap, which BreenGL would have to read |
| `window::leave` | a key with Command that the program did not take | nothing: the compositor has its own before the program | the menu bar gets it | nothing |
| `clipboard::set`, `get` | text | the compositor's socket | `NSPasteboard` | `wl_data_device` and a pipe |
| `drag::request` | drags, by the requests of [section 19.5](breengel.md#195-drags-between-windows-and-the-pointers-shape) | the compositor's socket | `NSDraggingSession` and `NSDraggingDestination` | `wl_data_device.start_drag`, with files as `text/uri-list` |
| `fonts::display`, `mono`, `named`, `config_file` | files of fonts | `/usr/share/fonts` | the bundle's, and Core Text for a name | the program's own, and a walk of the system's folders for a name |
| `fonts::holding`, `open` | the fonts that may show a letter, and the bytes of one | every font of `/usr/share/fonts`, those for many scripts, mathematics, and pictures first | Core Text's choice, and a mapped file | a walk of the system's folders, looking into each font |
| `folders::places` | what a file picker offers | home folders | home folders and volumes | `user-dirs.dirs` and mounts |
| `desktop::dark`, `keep_dark` | the user's light or dark | `appearance=` in `/etc/bwm.conf`, which Preferences writes | the effective appearance | the desktop portal's `color-scheme` |
| `local_time` | the zone, and 12 or 24 hours | the session's zone | `localtime_r` and the user's settings | `localtime_r` |
| `ui_clock` | one clock for frames, timers, and events | the kernel's, which a test may step | `CLOCK_UPTIME_RAW` | `CLOCK_MONOTONIC`, which the compositor's times use too |
| `image::read_only` | whether a table is a constant of the program | the program's own ELF header | `mach_vm_region` | `/proc/self/maps`, or `kinfo_getvmmap` on FreeBSD |
| `process::shut_off` | [no file, network, or service](breengel.md#28-a-helper-that-is-shut-off-breengelhelper) from here on, for good, and what stays open | `no_new_privs`, and a filter of system calls that lists what is allowed | the App Sandbox, which the signature asks for, `setrlimit`, and no Mach port but its own. Drivers stay open | `no_new_privs`, and a filter of system calls or Landlock on Linux. `cap_enter` on FreeBSD |
| `process::start` | a program that gets one line and nothing else | Rust's `Command`, so also what was opened without `O_CLOEXEC` | `posix_spawn` with `POSIX_SPAWN_CLOEXEC_DEFAULT` | `posix_spawn`, or `fork`, `close_range`, and `execve` |
| `errno`, `error`, `types`, `io`, `process`, `time`, `memory`, `counting`, `slot`, `tree_page` | small things | libbreenix's | over Rust's standard library | as macOS's. They move up to be shared when there is a second user |

The program's own loop stays in charge on every system: it calls `read_events` when it has nothing to do. macOS wants the
opposite, so `crates/system` runs AppKit on a second stack of the main thread and changes over when the program waits. That is how
a window goes on drawing while it is being resized.

## Keys and text

A key press gives the program one of two things: a command, which is the key with its modifiers, or text. On macOS that is one
event, `KEY_PRESS`, which has its text in it. `TEXT` is for text that is no key's own: what an input method composed, a letter with
its dead key, and what a panel of the system gives. Breenix's compositor sends a key's text twice, in `KEY_PRESS` and in a `TEXT`
with a number derived from the key's, and the app runner takes it once. An app of the runner gets every key and every text as a
`UiEvent::Key` on both systems.

- Whatever AppKit gives by `insertText` is text, also where Option made it. It comes with no modifier but Shift.
- Marked text that ends by `unmarkText`, by a press of the pointer, or by a key with Command stays as text.
- A key that an input method passes on after its text, as Return, comes after that text. A key that the method kept for itself does
  not come.
- An input method, or the list of accents, may replace what was typed since the last command. The program hears Backspace, and then
  the text.
- A key with Command goes by the Latin letter that it has while Command is held: on a Russian or a Greek keyboard too, and on one
  that changes to QWERTY for Command. One with Control goes by the control character that the layout gives it.
- A key with Command for which the event's handler returns `NoChange` goes on to the menu bar, where a service or the user's own
  shortcut may have it. The items of the Edit menu stay still then, because the program has heard the key.
- While a request to end waits for its answer, keys with Command go to the program as at any time, so that the Edit menu's keys work in
  its dialog. What it returns `NoChange` for meanwhile does not go on to the menus once the request is settled: a second Command Q
  does not ask again after the user chose to stay.
- A held key repeats. Where a user would rather have the list of accents, `defaults write ID ApplePressAndHoldEnabled -bool true` with
  the program's identifier gives that.

`crates/system/src/mac/keying.rs` decides all this, and its test replays what macOS calls for the keys of six layouts and input
methods.

## Windows, and the end of a program

- What a window shows is always a frame that the program committed. On macOS the program draws into one target, and a frame that
  could not be shown yet waits there. When the next is begun meanwhile, the waiting one is kept in a target of its own, until it is
  shown or a newer one is committed. `crates/system/src/mac/frames.rs` decides this.
- When the screen has no room for a frame, it is tried again with each of the screen's pictures until it is shown. The program hears
  nothing of it, and an idle program sleeps again afterwards. A frame that is lost with the device is drawn again, as after a change
  of size.
- On macOS a program is asked to end by its menu, by the Dock, and when the user logs out or shuts down. Each of its windows then
  hears `CloseRequested`, also when none of them is in front or all are in the Dock. AppKit waits for the answer, and the windows
  hear everything meanwhile, so that the program can ask the user about work that is not saved. The program answers by ending, by
  closing its last window, or by `Ui::stay` (`Window::stay`) when the user decided to go on, which also ends a shutdown. Without an
  answer the system waits as long as it waits for every program. A program with no window ends at once.
- What belongs to a window that the program closes lives until AppKit is back in its own loop, because the program may have had its
  turn from inside one of the window's calls.
- A drop is taken only if the window said so of the very place where it happens. The window has a second for that.

## What differs from system to system

- **A command that cannot be given equally.** There is none. All 18 pipelines and `PAINT` give the same bytes on Metal as on the CPU reference,
  and the first 16 on Breenix's drivers. Two of them need more than most graphics libraries promise: `COVERAGE_SPANS` needs single
  precision without fused multiplications, and blending needs to read the target in the shader, because the blending that devices
  have built in rounds as it likes.
- **Blending in order** is the one difference that the library sees. Where it is `false`, a blended command whose rectangles
  overlap is split. Nothing else changes.
- **No X11.** Wayland is enough for both systems.

## How to add one

1. Write the crate, with `gpu` first. `cargo run --release -p breengel-suite` needs no window, and its table of kinds shows how far
   the pictures are.
2. Then `window`, `io`, and `ui_clock`: `crates/example` shows a frame, takes the pointer and keys, and scrolls.
3. Then the clipboard, drags, and input methods.
