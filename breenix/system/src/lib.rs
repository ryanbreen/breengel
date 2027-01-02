//! What BreenGL asks of a system, and Breenix's answer: its own calls, as libbreenix makes them. The
//! names are those of `crates/system`, which is macOS's answer, and `docs/backends.md` describes them.
//!
//! Nothing stands between the libraries and the kernel here. Most of the crate is names of libbreenix's
//! own functions, so that a command stream, a commit, and an event take the path that they always took.

pub mod clipboard;
pub mod desktop;
pub mod drag;
pub mod folders;
pub mod fonts;
mod helper;
pub mod local_time;
pub mod window;
mod shared {
    pub mod counting;
    pub mod font_file;
    pub mod memory;
    pub mod more;
    pub mod open;
    pub mod slot;
    pub mod tree_page;
}

pub use libbreenix::{errno, error, image, input, io, time, types, ui_clock};
pub use shared::{counting, memory, slot, tree_page};

/// The running process.
pub mod process {
    pub use crate::helper::{start, Child};
    pub use crate::shared::open::Open;
    pub use libbreenix::process::*;

    /// On another system, where tests of Breenix's run, a call of its kernel would end the test.
    #[cfg(not(target_os = "breenix"))]
    pub fn getpid() -> Result<libbreenix::types::Pid, libbreenix::error::Error> {
        Ok(libbreenix::types::Pid::from_raw(std::process::id().into()))
    }

    /// Breenix has no such call yet.
    pub fn shut_off() -> Result<(), Open> {
        Err(Open::All(libbreenix::errno::Errno::ENOSYS))
    }
}

/// The device: system call 416, with the kernel's own command stream.
pub mod gpu {
    pub use libbreenix::gpu::*;

    /// The words of a stream: those of Breenix's kernel, and the names of what it does not take yet.
    pub mod abi {
        pub use breengel_stream::paint;
        pub use libbreenix::gpu::abi::*;

        pub mod pipeline {
            pub use breengel_stream::pipeline::{COVERAGE_OVER, SOLID_OVER};
            pub use libbreenix::gpu::abi::pipeline::*;
        }
    }

    /// Whether the system takes `PAINT`, `CLIP`, and the pipelines that put premultiplied colors over others.
    pub const PAINTS: bool = false;

    /// A device of Breenix's may blend the instances of one draw in any order.
    pub const BLENDS_IN_ORDER: bool = false;

    /// The work that this process has given the device since it began, and what it holds of it now.
    pub fn counters() -> abi::Counters {
        libbreenix::gpu::counters(0).1
    }

    /// The names of the GPU, and how much memory its textures and buffers have.
    pub fn about() -> (String, u64) {
        (format!("device {} of Breenix", caps().1.backend), counters().resource_bytes)
    }
}
