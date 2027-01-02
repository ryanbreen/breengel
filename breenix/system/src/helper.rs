//! Start a program that gets one line, through Rust's library: what it opens, it closes at `exec`.

use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::process::{Command, Stdio};

/// A program that `start` started. It goes on when this value goes.
#[derive(Debug)]
pub struct Child(std::process::Child);

/// Start `program` with `line` as its descriptor 0. What it writes to 1 and 2 is thrown away, it has no variables and
/// no arguments, and it runs in `/`. A descriptor that this process opened without `O_CLOEXEC` goes to it as well.
pub fn start(program: &Path, line: OwnedFd) -> io::Result<Child> {
    let null = Stdio::null;
    Command::new(program).stdin(line).stdout(null()).stderr(null()).env_clear().current_dir("/").spawn().map(Child)
}

impl Child {
    /// Whether it has ended, and with success. This does not wait.
    pub fn ended(&mut self) -> io::Result<Option<bool>> {
        Ok(self.0.try_wait()?.map(|status| status.success()))
    }

    /// End it, if it has not ended, and wait for that.
    pub fn end(&mut self) -> io::Result<()> {
        if self.0.try_wait()?.is_none() {
            self.0.kill()?;
            self.0.wait()?;
        }
        Ok(())
    }
}
