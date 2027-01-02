# What the unsafe code relies on

All of it is in the crate of the system: `crates/system` for macOS, and one file of `breenix/system`. Every other crate, and each
program here, says `#![forbid(unsafe_code)]`. Two test programs have an allocator of their own that fails or counts.

A `SAFETY` comment at each use says why that use is sound. This page has what those comments take for granted. It does not say that the
code is safe, and nothing here has been proved or checked by a tool.

| Where | What is unsafe | What it takes for granted |
| --- | --- | --- |
| `mac/objc.rs`, `msg!` | sending a message with the types written at the call | Apple's headers have the method with these types. A wrong type would be undefined behavior, and the compiler cannot see it |
| `mac/objc.rs`, `super_method` | calling AppKit's own method from the one class here that has another in its place | the method takes one object and returns nothing |
| `mac/objc.rs`, `Own` | keeping and letting go of an object | a method whose name begins with `new`, `alloc`, or `copy` gives a reference away, and no other method does |
| `mac/objc.rs`, `pool` | a pool of objects on the current stack | no pool stays open while the thread changes stacks. `turns` says so at its top |
| `mac/gpu.rs` | memory that the device shares | it is written only under the device's lock, and never while a submission that reads it is under way. `upload` takes new memory where that could be |
| `mac/turns.rs` | a second stack for the main thread, and 24 lines of assembly that change over | the calling convention of ARM64 on Apple's systems: x19 to x30, d8 to d15, and the stack pointer are what a call must keep. AppKit asks which thread it is on, and never which stack |
| `mac/tree.rs` | classes of our own with methods that AppKit calls, and one call that tells it of a change | the methods have the types of `NSAccessibility`'s properties in Apple's header. An object lives until AppKit is back in its own loop after it was taken away |
| `mac/runloop.rs`, `mac/view.rs`, `mac/desktop.rs`, `mac/fonts.rs`, `mac/local_time.rs`, `mac/ui_clock.rs`, `mac/image.rs`, `mac/folders.rs` | functions of Apple's frameworks and of the C library | their types and who owns what they return, by Apple's reference pages |
| `mac/confine.rs` | reading the process's own signature, its limits, and its Mach ports, and giving the ports back | the types in Apple's headers, the numbers of the limits in `sys/resource.h`, and those of the ports in `mach/port.h` and `mach/task_special_ports.h`. A framework that goes on using a port that is gone gets an error from the kernel, or ends the process |
| `mac/spawn.rs` | `posix_spawn`, `waitpid`, and `kill` | the types in Apple's headers. A process's number stays its own until it is waited for, and nothing else here waits for it |
| `mac/fonts.rs`, `open` | a font's file that is mapped and lent as bytes | files in `/System/Library/Fonts` do not change while a program runs, since their volume is sealed. Any other file is read into memory |
| `basic.rs` | descriptors, and `poll` | the caller gives up a descriptor that it turns into an `OwnedFd` |
| `shared/slot.rs` | one value for each process, which a fork replaces | one holder at a time, and only one thread comes through a fork |
| `shared/tree_page.rs` | a page that another process reads while it is written | the two sides use atomics, and a reader tries again when the sequence changed |
| `shared/counting.rs`, `shared/memory.rs` | an allocator that counts, and a write that the compiler keeps | nothing more |
| `breenix/system/src/window.rs` | the pages that a window's trees go to | nobody reads or writes the page of a buffer from `ACQUIRE` to `COMMIT`, and the kernel keeps the pages until the window is destroyed |

A program built on BreenGL needs no unsafe code. `crates/example` and `crates/example-page` have none.
