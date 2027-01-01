//! The clipboard: the general pasteboard's text.

use std::io;

use super::objc::{data, pool, string, to_data, Id, NIL};

const TEXT: &str = "public.utf8-plain-text";

fn board() -> Id {
    msg![class!("NSPasteboard"), "generalPasteboard"; Id]
}

/// Put text on the clipboard. The window that asks is for a system that lets only some read it.
pub fn set(_window: u64, text: &[u8]) -> io::Result<()> {
    pool(|| {
        msg![board(), "clearContents"; isize];
        let put = msg![board(), "setData:forType:", to_data(text), string(TEXT); bool];
        if put { Ok(()) } else { Err(io::ErrorKind::PermissionDenied.into()) }
    })
}

/// The text on the clipboard, or `NotFound` when it has none.
pub fn get(_window: u64) -> io::Result<Vec<u8>> {
    pool(|| {
        let found = msg![board(), "dataForType:", string(TEXT); Id];
        if found == NIL { Err(io::ErrorKind::NotFound.into()) } else { Ok(data(found)) }
    })
}
