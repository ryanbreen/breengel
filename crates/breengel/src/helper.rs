//! A second program inside an application, for work that should not have the run of the computer: reading a file
//! that came from somebody else, for example. The two talk over one line, and the helper shuts itself off from files,
//! the network, and other programs before it reads the first byte.
//!
//! ```no_run
//! use std::io::{Read, Write};
//!
//! // In the helper, whose package is `my-helper`:
//! fn main() -> std::io::Result<()> {
//!     let mut line = breengel::helper::line()?;
//!     // Fonts, and whatever else it needs, are opened here.
//!     breengel::helper::shut_off().expect("on macOS, signed by breengel-bundle --helper");
//!     let mut file = Vec::new();
//!     line.read_to_end(&mut file)?;
//!     line.write_all(b"what it found")
//! }
//!
//! // In the program:
//! fn ask(file: &[u8]) -> std::io::Result<Vec<u8>> {
//!     let mut helper = breengel::helper::start("my-helper")?;
//!     helper.line.write_all(file)?;
//!     helper.line.shutdown(std::net::Shutdown::Write)?;
//!     let mut answer = Vec::new();
//!     helper.line.read_to_end(&mut answer)?;
//!     Ok(answer)
//! }
//! ```
//!
//! `breengel-bundle PACKAGE --helper my-helper` builds the helper, puts it into the application, and signs it with the
//! App Sandbox. On Breenix the helper stands beside the program, and needs no signature.

use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub use breengel_system::process::shut_off;

/// A helper that runs. It is ended, if it has not ended by itself, when this value goes.
pub struct Helper {
    /// What goes in here comes out of the helper's `line`, and the other way around.
    pub line: UnixStream,
    child: Child,
}

impl Helper {
    /// Whether it has ended, and with success: a helper that a bad file brings down has not.
    pub fn ended(&mut self) -> io::Result<Option<bool>> {
        Ok(self.child.try_wait()?.map(|status| status.success()))
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Start the helper of that name: the one in this application, or else the one that stands beside the program. On
/// macOS that is for a program that `cargo run` started. It is not signed there, and cannot shut itself off.
pub fn start(name: &str) -> io::Result<Helper> {
    let own = std::env::current_exe()?;
    let (ours, theirs) = UnixStream::pair()?;
    let child = Command::new(place(&own, name)).stdin(Stdio::from(OwnedFd::from(theirs))).stdout(Stdio::null()).spawn()?;
    Ok(Helper { line: ours, child })
}

/// Where the helper of `own` is.
fn place(own: &Path, name: &str) -> PathBuf {
    let folder = own.parent().unwrap_or(Path::new("/"));
    match folder.parent() {
        Some(contents) if folder.ends_with("Contents/MacOS") => contents.join(format!("Helpers/{name}.app/Contents/MacOS/{name}")),
        _ => folder.join(name),
    }
}

/// In a helper: the line to the program that started it.
pub fn line() -> io::Result<UnixStream> {
    Ok(io::stdin().as_fd().try_clone_to_owned()?.into())
}

#[test]
fn a_helper_is_in_the_application_or_beside_the_program() {
    let of = |own: &str| place(Path::new(own), "h").display().to_string();
    assert_eq!(of("/A/B.app/Contents/MacOS/b"), "/A/B.app/Contents/Helpers/h.app/Contents/MacOS/h");
    assert_eq!(of("/work/target/release/b"), "/work/target/release/h");
}
