//! Drags: between the windows of a program, and with every other program of the Mac.
//!
//! A program speaks of a drag in the requests of `docs/breengel.md`, section 19.5, which Breenix's
//! compositor answers, and AppKit does here. Files go under the Mac's own type, so that the Finder
//! takes them and gives them; text goes as text; and data of another kind has a type of BreenGL's.

use core::cell::{Cell, RefCell};
use std::io;

use super::objc::{array, data, pool, string, text, to_array, to_data, Id, Own, Point, Rect, NIL};
use super::view;
use super::window::with_app;

const FILE: &str = "public.file-url";
const TEXT: &str = "public.utf8-plain-text";
/// An item's kind, and its data, where neither of the two types above fits.
const KIND: &str = "dev.breengel.kind";
const DATA: &str = "dev.breengel.data";

thread_local! {
    /// What is over a window of ours.
    static BOARD: RefCell<Option<Own>> = const { RefCell::new(None) };
    static ANSWER: Cell<u32> = const { Cell::new(0) };
}

/// The types that a window takes.
pub(super) fn types() -> Id {
    to_array(&[FILE, TEXT, KIND].map(string))
}

/// What a pasteboard holds, by the name that the program knows it by.
pub(super) fn kind(board: Id) -> Option<String> {
    let has = |kind: &str| !msg![board, "availableTypeFromArray:", to_array(&[string(kind)]); Id].is_null();
    if has(KIND) {
        return Some(text(msg![board, "stringForType:", string(KIND); Id]));
    }
    if has(FILE) { Some("files".into()) } else { has(TEXT).then(|| "text".into()) }
}

pub(super) fn hover(_view: Id, board: Id) {
    BOARD.set(Own::share(board));
}
pub(super) fn leave() {
    BOARD.set(None);
    ANSWER.set(0);
}
/// The program's last answer, as AppKit's `NSDragOperation`.
pub(super) fn answered() -> usize {
    const MOVE: usize = 16;
    const COPY: usize = 1;
    match ANSWER.get() {
        1 => MOVE,
        2 => COPY,
        _ => 0,
    }
}

/// One request: `BDRAG001`, its number, the length of its body, the window, and the body, as
/// `breengel::drag` writes it. The answer of those that have one is data.
pub fn request(request: &[u8], _replies: bool) -> io::Result<Vec<u8>> {
    let word = |at: usize| request.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (Some(number), Some(low), Some(body)) = (word(8), word(16), request.get(24..)) else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let id = u64::from(low);
    let view = with_app(|app| app.windows.iter().find(|w| w.id == id).map(|w| w.view.clone())).flatten();
    let view = view.ok_or(io::ErrorKind::NotFound)?;
    match number {
        1 => pool(|| start(view.id(), body)).map(|()| Vec::new()),
        2 => read(),
        3 => {
            ANSWER.set(word(24).unwrap_or(0));
            Ok(Vec::new())
        }
        4 => {
            leave();
            Ok(Vec::new())
        }
        5 => {
            view::set_cursor(view.id(), word(24).unwrap_or(0));
            Ok(Vec::new())
        }
        _ => Err(io::ErrorKind::InvalidInput.into()),
    }
}

fn read() -> io::Result<Vec<u8>> {
    let board = BOARD.with_borrow(Clone::clone).ok_or(io::ErrorKind::PermissionDenied)?;
    let board = board.id();
    pool(|| match kind(board).as_deref() {
        Some("files") => {
            let classes = to_array(&[class!("NSURL")]);
            let mut out = Vec::new();
            for url in array(msg![board, "readObjectsForClasses:options:", classes, NIL; Id]) {
                if msg![url, "isFileURL"; bool] {
                    out.extend(text(msg![url, "path"; Id]).as_bytes());
                    out.push(0);
                }
            }
            Ok(out)
        }
        Some("text") => Ok(data(msg![board, "dataForType:", string(TEXT); Id])),
        Some(_) => Ok(data(msg![board, "dataForType:", string(DATA); Id])),
        None => Err(io::ErrorKind::PermissionDenied.into()),
    })
}

/// Begin a drag out of `view` with the last movement of the pointer.
fn start(view: Id, body: &[u8]) -> io::Result<()> {
    let bad = || io::Error::from(io::ErrorKind::InvalidInput);
    let length = |at: usize| body.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or_else(bad);
    let (kind, name) = (length(8)?, length(12)?);
    let kind_name = String::from_utf8_lossy(body.get(16..16 + kind).ok_or_else(bad)?).into_owned();
    let bytes = body.get(16 + kind + name..).ok_or_else(bad)?;
    // AppKit begins a drag only while the button is down.
    let pressed = msg![class!("NSEvent"), "pressedMouseButtons"; usize] & 1 == 1;
    let from = view::pointing().filter(|_| pressed).ok_or(io::ErrorKind::PermissionDenied)?;
    let at = msg![view, "convertPoint:fromView:", msg![from.id(), "locationInWindow"; Point], NIL; Point];
    let item = |writer: Id, image: Id, step: usize| {
        let item = msg![msg![class!("NSDraggingItem"), "alloc"; Id], "initWithPasteboardWriter:", writer; Id];
        let step = 4.0 * step.min(8) as f64;
        msg![item, "setDraggingFrame:contents:", Rect::new(at.x - 16.0 + step, at.y - 16.0 + step, 32.0, 32.0), image];
        msg![item, "autorelease"; Id]
    };
    let mut items = Vec::new();
    if kind_name == "files" {
        let workspace = msg![class!("NSWorkspace"), "sharedWorkspace"; Id];
        for path in bytes.split(|b| *b == 0).filter(|p| !p.is_empty()) {
            let path = string(&String::from_utf8_lossy(path));
            items.push(item(msg![class!("NSURL"), "fileURLWithPath:", path; Id], msg![workspace, "iconForFile:", path; Id], items.len()));
        }
    } else {
        let writer = msg![msg![class!("NSPasteboardItem"), "new"; Id], "autorelease"; Id];
        if kind_name == "text" {
            msg![writer, "setData:forType:", to_data(bytes), string(TEXT); bool];
        } else {
            msg![writer, "setString:forType:", string(&kind_name), string(KIND); bool];
            msg![writer, "setData:forType:", to_data(bytes), string(DATA); bool];
        }
        let image = msg![class!("NSImage"), "imageNamed:", string("NSMultipleDocuments"); Id];
        items.push(item(writer, image, 0));
    }
    if items.is_empty() {
        return Err(bad());
    }
    let session = msg![view, "beginDraggingSessionWithItems:event:source:", to_array(&items), from.id(), view; Id];
    if session.is_null() { Err(io::ErrorKind::PermissionDenied.into()) } else { Ok(()) }
}
