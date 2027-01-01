//! Drags between programs, which the compositor carries. The windows of a process share one connection
//! to it. On the login screen it does not listen, so that a program drags within its own window.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::Mutex;

/// Where the compositor listens.
pub const PATH: &str = "/run/bwm/drag";
/// The most that a drag may carry, as `breengel::drag` has it.
const MAX_DATA: usize = 1024 * 1024;

/// This process's connection, opened by the first request, and again after the compositor restarts.
static LINE: Mutex<Option<UnixStream>> = Mutex::new(None);

/// Send a request of `breengel::drag`'s, and return what the answer carries. Only some have an answer.
pub fn request(request: &[u8], replies: bool) -> io::Result<Vec<u8>> {
    let ask = |line: &mut UnixStream| -> io::Result<Vec<u8>> {
        line.write_all(request)?;
        if !replies {
            return Ok(Vec::new());
        }
        let (mut status, mut len) = ([0; 4], [0; 4]);
        line.read_exact(&mut status)?;
        line.read_exact(&mut len)?;
        if u32::from_le_bytes(status) != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let len = u32::from_le_bytes(len) as usize;
        if len > MAX_DATA {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut data = vec![0; len];
        line.read_exact(&mut data)?;
        Ok(data)
    };
    // A refusal is an answer, and the connection goes on.
    let refused = |e: &io::Error| e.kind() == io::ErrorKind::PermissionDenied;
    let mut line = LINE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(open) = line.as_mut() {
        match ask(open) {
            Err(e) if !refused(&e) => *line = None,
            answered => return answered,
        }
    }
    let answered = ask(line.insert(UnixStream::connect(PATH)?));
    if answered.as_ref().is_err_and(|e| !refused(e)) {
        *line = None;
    }
    answered
}
