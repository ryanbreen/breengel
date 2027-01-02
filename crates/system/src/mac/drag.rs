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
    static ASKED: Cell<Option<Asked>> = const { Cell::new(None) };
}

/// A window was asked what a drop at a place, in device pixels, would do, and may have answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Asked {
    window: u64,
    at: (i32, i32),
    answer: Option<u32>,
    /// What it said of the place before this one.
    before: Option<u32>,
}
impl Asked {
    /// Ask about a place. What was said of it before stays; what was said of another does not count.
    fn ask(before: Option<Self>, window: u64, at: (i32, i32)) -> Self {
        match before {
            Some(b) if (b.window, b.at) == (window, at) => b,
            b => Self { window, at, answer: None, before: b.filter(|b| b.window == window).and_then(|b| b.answer.or(b.before)) },
        }
    }
    fn answer(self, window: u64, at: (i32, i32), answer: u32) -> Self {
        let answer = if (self.window, self.at) == (window, at) { Some(answer) } else { self.answer };
        Self { answer, ..self }
    }
    /// The answer, where one came for this place.
    fn of(self, window: u64, at: (i32, i32)) -> Option<u32> {
        self.answer.filter(|_| (self.window, self.at) == (window, at))
    }
}
/// An answer as AppKit's `NSDragOperation`.
fn operation(answer: u32) -> usize {
    const MOVE: usize = 16;
    const COPY: usize = 1;
    match answer {
        1 => MOVE,
        2 => COPY,
        _ => 0,
    }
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

/// A drag is at a place of a window, which is asked about it.
pub(super) fn hover(window: u64, at: (i32, i32), board: Id) {
    BOARD.set(Own::share(board));
    ASKED.set(Some(Asked::ask(ASKED.get(), window, at)));
}
/// The drag is over.
pub(super) fn end() {
    BOARD.set(None);
    ASKED.set(None);
}
/// The drag left a window. It may be over another by now.
pub(super) fn leave(window: u64) {
    if ASKED.get().is_some_and(|asked| asked.window == window) {
        end();
    }
}
/// What the window said of a drop there, as AppKit's `NSDragOperation`; none where it said nothing yet.
pub(super) fn answered(window: u64, at: (i32, i32)) -> Option<usize> {
    ASKED.get().and_then(|asked| asked.of(window, at)).map(operation)
}
/// What it said of the place before, for the label.
pub(super) fn answered_before(window: u64) -> Option<usize> {
    ASKED.get().filter(|asked| asked.window == window).and_then(|asked| asked.before).map(operation)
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
            let (Some(answer), Some(x), Some(y)) = (word(24), word(28), word(32)) else {
                return Err(io::ErrorKind::InvalidInput.into());
            };
            ASKED.set(ASKED.get().map(|asked| asked.answer(id, (x as i32, y as i32), answer)));
            Ok(Vec::new())
        }
        4 => {
            leave(id);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_counts_for_its_window_and_place() {
        let asked = Asked::ask(None, 1, (10, 10));
        assert_eq!(asked.of(1, (10, 10)), None, "nobody has answered");
        let asked = asked.answer(1, (10, 10), 2);
        assert_eq!(asked.of(1, (10, 10)), Some(2));
        assert_eq!(asked.of(1, (11, 10)), None);
        // AppKit asks again about the same place, also when nothing moves.
        assert_eq!(Asked::ask(Some(asked), 1, (10, 10)).of(1, (10, 10)), Some(2));
        // The same place of another window, and another place of the same one, whose label stays.
        for (window, at, label) in [(2, (10, 10), None), (1, (10, 11), Some(2))] {
            let next = Asked::ask(Some(asked), window, at);
            assert_eq!((next.of(window, at), next.before), (None, label));
            // A late answer for the place before is none for this one.
            assert_eq!(next.answer(1, (10, 10), 2).of(window, at), None);
            assert_eq!(next.answer(window, at, 0).of(window, at), Some(0));
        }
    }
}
