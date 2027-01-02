//! Errors, descriptors, time, and the process: the parts that every Unix has.

pub mod errno {
    /// Why a call was refused. The numbers are the ones that the stream of commands uses, on every
    /// system, and `from_os` translates a system's own.
    #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[repr(i32)]
    pub enum Errno {
        EPERM = 1,
        ENOENT = 2,
        ESRCH = 3,
        EINTR = 4,
        EIO = 5,
        EBADF = 9,
        EAGAIN = 11,
        ENOMEM = 12,
        EACCES = 13,
        EFAULT = 14,
        EBUSY = 16,
        EEXIST = 17,
        ENODEV = 19,
        EINVAL = 22,
        EMFILE = 24,
        EPIPE = 32,
        ENOSYS = 38,
        EADDRINUSE = 98,
        ENETUNREACH = 101,
        ECONNRESET = 104,
        ENOTCONN = 107,
        ETIMEDOUT = 110,
        ECONNREFUSED = 111,
        EHOSTUNREACH = 113,
        EINPROGRESS = 115,
        ESTALE = 116,
        EDQUOT = 122,
    }
    use Errno::*;
    const ALL: [Errno; 27] = [
        EPERM, ENOENT, ESRCH, EINTR, EIO, EBADF, EAGAIN, ENOMEM, EACCES, EFAULT, EBUSY, EEXIST, ENODEV, EINVAL, EMFILE, EPIPE, ENOSYS,
        EADDRINUSE, ENETUNREACH, ECONNRESET, ENOTCONN, ETIMEDOUT, ECONNREFUSED, EHOSTUNREACH, EINPROGRESS, ESTALE, EDQUOT,
    ];

    impl Errno {
        /// A number that is not one of these is `EIO`.
        pub fn from_raw(raw: i64) -> Self {
            ALL.into_iter().find(|e| *e as i64 == raw).unwrap_or(EIO)
        }
        /// An error of the standard library.
        pub fn from_os(error: &std::io::Error) -> Self {
            use std::io::ErrorKind as K;
            match error.kind() {
                K::PermissionDenied => EACCES,
                K::NotFound => ENOENT,
                K::Interrupted => EINTR,
                K::WouldBlock => EAGAIN,
                K::OutOfMemory => ENOMEM,
                K::AlreadyExists => EEXIST,
                K::InvalidInput => EINVAL,
                K::BrokenPipe => EPIPE,
                K::AddrInUse => EADDRINUSE,
                K::ConnectionReset => ECONNRESET,
                K::NotConnected => ENOTCONN,
                K::TimedOut => ETIMEDOUT,
                K::ConnectionRefused => ECONNREFUSED,
                K::HostUnreachable => EHOSTUNREACH,
                K::NetworkUnreachable => ENETUNREACH,
                _ => EIO,
            }
        }
    }
}

pub mod error {
    use super::errno::Errno;

    #[derive(Debug)]
    pub enum Error {
        Os(Errno),
    }
    impl Error {
        /// The result of a call that answers with a number, or with an errno made negative.
        pub fn from_syscall(result: i64) -> Result<u64, Self> {
            u64::try_from(result).map_err(|_| Errno::from_raw(-result).into())
        }
    }
    impl From<Errno> for Error {
        fn from(e: Errno) -> Self {
            Error::Os(e)
        }
    }
    impl From<std::io::Error> for Error {
        fn from(e: std::io::Error) -> Self {
            Error::Os(Errno::from_os(&e))
        }
    }
    impl core::fmt::Display for Error {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            let Error::Os(e) = self;
            write!(f, "{e:?}")
        }
    }
    impl std::error::Error for Error {}
}

pub mod types {
    /// A descriptor that somebody else closes.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Fd(u64);
    impl Fd {
        pub const fn from_raw(raw: u64) -> Self {
            Self(raw)
        }
        pub const fn raw(self) -> u64 {
            self.0
        }
    }

    /// A descriptor that is closed with this value.
    pub struct OwnedFd(std::os::fd::OwnedFd);
    impl Drop for OwnedFd {
        fn drop(&mut self) {
            use std::os::fd::AsRawFd;
            crate::window::forget_descriptor(self.0.as_raw_fd());
        }
    }
    impl OwnedFd {
        /// Take over a descriptor that `window::with_id` made.
        pub fn new(fd: Fd) -> Self {
            use std::os::fd::FromRawFd;
            // SAFETY: an open descriptor that the caller was given, and gives up to this value.
            Self(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd.raw() as i32) })
        }
        pub fn fd(&self) -> Fd {
            use std::os::fd::AsRawFd;
            Fd(self.0.as_raw_fd() as u64)
        }
        /// Give the descriptor up to the caller, still open.
        pub fn into_raw(self) -> Fd {
            use std::os::fd::IntoRawFd;
            let this = core::mem::ManuallyDrop::new(self);
            // SAFETY: the only copy that is used from now on: `this` is never dropped.
            Fd(unsafe { core::ptr::read(&this.0) }.into_raw_fd() as u64)
        }
    }
    impl From<std::os::fd::OwnedFd> for OwnedFd {
        fn from(fd: std::os::fd::OwnedFd) -> Self {
            Self(fd)
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Pid(u64);
    impl Pid {
        pub(crate) fn own() -> Self {
            Self(std::process::id().into())
        }
        pub const fn raw(self) -> u64 {
            self.0
        }
    }
}

pub mod process {
    use super::{error::Error, types::Pid};

    pub use crate::host::{shut_off, start, Child};
    pub use crate::shared::open::Open;

    pub fn getpid() -> Result<Pid, Error> {
        Ok(Pid::own())
    }
}

pub mod time {
    use super::error::Error;
    use std::time::Duration;

    /// The time that events, frames, and timers carry. It stands still while the machine sleeps.
    pub fn now_monotonic() -> Result<Duration, Error> {
        Ok(Duration::from_nanos(crate::ui_clock::real_now_ns()))
    }
}

pub mod io {
    use super::{errno::Errno, error::Error, types::Fd};

    pub mod poll_events {
        pub const POLLIN: i16 = 1;
        pub const POLLOUT: i16 = 4;
        pub const POLLERR: i16 = 8;
        pub const POLLHUP: i16 = 16;
    }

    /// A descriptor, what to wait for, and what came.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct PollFd {
        pub fd: i32,
        pub events: i16,
        pub revents: i16,
    }
    impl PollFd {
        pub fn new(fd: Fd, events: i16) -> Self {
            Self { fd: fd.raw() as i32, events, revents: 0 }
        }
    }

    unsafe extern "C" {
        fn poll(fds: *mut PollFd, count: u32, timeout_ms: i32) -> i32;
    }

    /// `poll` alone, to the millisecond, rounded up.
    pub(crate) fn poll_plain(fds: &mut [PollFd], timeout_ns: Option<u64>) -> Result<usize, Error> {
        let ms = timeout_ns.map_or(-1, |ns| ns.div_ceil(1_000_000).min(i32::MAX as u64) as i32);
        // SAFETY: `fds` is an array of that length of C's `pollfd`, which this type is laid out as.
        match unsafe { poll(fds.as_mut_ptr(), fds.len() as u32, ms) } {
            n if n >= 0 => Ok(n as usize),
            _ => Err(Error::Os(Errno::from_os(&std::io::Error::last_os_error()))),
        }
    }

    /// Wait until one of `fds` is ready, for at most `timeout_ns`, and say how many are. One of them may
    /// be a window's `event_fd`: then the system's events are taken in meanwhile.
    pub fn poll_ns(fds: &mut [PollFd], timeout_ns: Option<u64>) -> Result<usize, Error> {
        crate::window::poll(fds, timeout_ns)
    }
}
