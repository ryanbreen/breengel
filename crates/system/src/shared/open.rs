//! What `process::shut_off` leaves open, in every system's words.

use crate::errno::Errno;

/// Why `process::shut_off` did not say `Ok`: what is still open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    /// Everything. Nothing has changed.
    All(Errno),
    /// Something that should have been given back was not. The process is shut off in part, and nothing undoes that:
    /// it must end, and not go on to what it was to be shut off for.
    Some,
    /// Files, sockets, other processes, and the services of the system are shut. What is left is what this system
    /// lets no process give back: some drivers in its kernel, by which a process that somebody else has taken over
    /// learns of the machine, and may reach what other programs use too. A program that goes on accepts that.
    Drivers,
}

impl core::fmt::Display for Open {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::All(e) => write!(f, "not shut off ({e:?})"),
            Self::Some => f.write_str("shut off in part only"),
            Self::Drivers => f.write_str("shut off, but for drivers in the system's kernel"),
        }
    }
}

impl std::error::Error for Open {}
