//! Start a program that gets one line and nothing else of this process.

use std::ffi::{c_char, c_void, CString};
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

// From `spawn.h`, where both kinds of value are one pointer wide, `signal.h`, and `sys/wait.h`.
unsafe extern "C" {
    fn posix_spawn(pid: *mut i32, path: *const c_char, actions: *const *mut c_void, attributes: *const *mut c_void, arguments: *const *const c_char, environment: *const *const c_char) -> i32;
    fn posix_spawn_file_actions_init(actions: *mut *mut c_void) -> i32;
    fn posix_spawn_file_actions_destroy(actions: *mut *mut c_void) -> i32;
    fn posix_spawn_file_actions_adddup2(actions: *mut *mut c_void, from: i32, to: i32) -> i32;
    fn posix_spawn_file_actions_addopen(actions: *mut *mut c_void, to: i32, path: *const c_char, flags: i32, mode: u16) -> i32;
    fn posix_spawn_file_actions_addchdir_np(actions: *mut *mut c_void, path: *const c_char) -> i32;
    fn posix_spawnattr_init(attributes: *mut *mut c_void) -> i32;
    fn posix_spawnattr_destroy(attributes: *mut *mut c_void) -> i32;
    fn posix_spawnattr_setflags(attributes: *mut *mut c_void, flags: i16) -> i32;
    fn posix_spawnattr_setsigdefault(attributes: *mut *mut c_void, signals: *const u32) -> i32;
    fn posix_spawnattr_setsigmask(attributes: *mut *mut c_void, signals: *const u32) -> i32;
    fn kill(pid: i32, signal: i32) -> i32;
    fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
}
/// From `sys/spawn.h`: signals as they are at first, none of them held back, and no descriptor but those of the actions.
const FLAGS: i16 = 0x4 | 0x8 | 0x4000;
const WNOHANG: i32 = 1;
const SIGKILL: i32 = 9;
const O_RDWR: i32 = 2;

/// A program that `start` started. It goes on when this value goes.
#[derive(Debug)]
pub struct Child {
    pid: i32,
    /// What `waitpid` said of its end. After that the number may be another program's.
    ended: Option<i32>,
}

/// Start `program` with `line` as its descriptor 0. Nothing else of this process goes to it: what it writes to 1 and 2
/// is thrown away, no other descriptor is open there, it has no variables and no arguments, and it runs in `/`.
pub fn start(program: &Path, line: OwnedFd) -> io::Result<Child> {
    let path = CString::new(program.as_os_str().as_bytes())?;
    let (arguments, environment) = ([path.as_ptr(), std::ptr::null()], [std::ptr::null()]);
    let (mut actions, mut attributes, mut pid) = (std::ptr::null_mut(), std::ptr::null_mut(), 0);
    let is = |code: i32| if code == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(code)) };
    // SAFETY: every pointer is to a value of this function's, or to a C string that lives through the calls, which
    // keep copies. Both lists are made before they are used, and are given up once.
    unsafe {
        is(posix_spawn_file_actions_init(&mut actions))?;
        if let Err(e) = is(posix_spawnattr_init(&mut attributes)) {
            posix_spawn_file_actions_destroy(&mut actions);
            return Err(e);
        }
        let done = (|| {
            is(posix_spawn_file_actions_adddup2(&mut actions, line.as_raw_fd(), 0))?;
            for to in [1, 2] {
                is(posix_spawn_file_actions_addopen(&mut actions, to, c"/dev/null".as_ptr(), O_RDWR, 0))?;
            }
            is(posix_spawn_file_actions_addchdir_np(&mut actions, c"/".as_ptr()))?;
            is(posix_spawnattr_setsigdefault(&mut attributes, &!0))?;
            is(posix_spawnattr_setsigmask(&mut attributes, &0))?;
            is(posix_spawnattr_setflags(&mut attributes, FLAGS))?;
            is(posix_spawn(&mut pid, path.as_ptr(), &actions, &attributes, arguments.as_ptr(), environment.as_ptr()))
        })();
        posix_spawn_file_actions_destroy(&mut actions);
        posix_spawnattr_destroy(&mut attributes);
        done?;
    }
    Ok(Child { pid, ended: None })
}

impl Child {
    /// Whether it has ended, and with success. This does not wait.
    pub fn ended(&mut self) -> io::Result<Option<bool>> {
        self.wait(WNOHANG)?;
        Ok(self.ended.map(|status| status == 0))
    }

    /// End it, if it has not ended, and wait for that.
    pub fn end(&mut self) -> io::Result<()> {
        self.wait(WNOHANG)?;
        if self.ended.is_none() {
            // SAFETY: a number for a number. It is still this child's, which nobody has waited for.
            unsafe { kill(self.pid, SIGKILL) };
            self.wait(0)?;
        }
        Ok(())
    }

    fn wait(&mut self, options: i32) -> io::Result<()> {
        while self.ended.is_none() {
            let mut status = 0;
            // SAFETY: the status lives through the call.
            match unsafe { waitpid(self.pid, &mut status, options) } {
                0 => break,
                -1 => {
                    let e = io::Error::last_os_error();
                    if e.kind() != io::ErrorKind::Interrupted {
                        return Err(e);
                    }
                }
                _ => self.ended = Some(status),
            }
        }
        Ok(())
    }
}
