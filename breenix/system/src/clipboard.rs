//! The clipboard, which the compositor keeps: a socket, with one request and one answer to a
//! connection.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;

const PATH: &str = "/run/bwm/clipboard";
const MAX_PAYLOAD: usize = 16 * 1024 * 1024;

fn request<S: Read + Write>(stream: &mut S, window: u64, op: u32, payload: &[u8]) -> io::Result<Vec<u8>> {
    if payload.len() > MAX_PAYLOAD {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "clipboard payload too large"));
    }
    let mut header = [0u8; 24];
    header[..8].copy_from_slice(b"BCLIP001");
    header[8..12].copy_from_slice(&op.to_le_bytes());
    header[12..16].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    header[16..].copy_from_slice(&window.to_le_bytes());
    stream.write_all(&header)?;
    stream.write_all(payload)?;
    let mut reply = [0u8; 16];
    stream.read_exact(&mut reply)?;
    let word = |at: usize| u32::from_le_bytes([reply[at], reply[at + 1], reply[at + 2], reply[at + 3]]);
    let status = word(0) as i32;
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status.saturating_neg()));
    }
    let len = word(4) as usize;
    if len > MAX_PAYLOAD {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "clipboard reply too large"));
    }
    let mut result = vec![0; len];
    stream.read_exact(&mut result)?;
    Ok(result)
}

/// The same over a connection that is open.
pub fn set_on<S: Read + Write>(stream: &mut S, window: u64, text: &[u8]) -> io::Result<()> {
    request(stream, window, 1, text).map(|_| ())
}
pub fn get_on<S: Read + Write>(stream: &mut S, window: u64) -> io::Result<Vec<u8>> {
    request(stream, window, 2, &[])
}

/// Put `text` there, for the window `window`.
pub fn set(window: u64, text: &[u8]) -> io::Result<()> {
    set_on(&mut UnixStream::connect(PATH)?, window, text)
}
/// The text that is there.
pub fn get(window: u64) -> io::Result<Vec<u8>> {
    get_on(&mut UnixStream::connect(PATH)?, window)
}
