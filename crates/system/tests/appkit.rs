//! What AppKit is given, looked at through the Objective-C runtime on the main thread: this file has no test
//! harness, which would run on other threads. It needs a Mac on which somebody is logged in, and shows a window.

use std::ffi::{c_char, c_void, CStr, CString};

use breengel_system::window::{self, abi::WindowEvent, abi::Plain, more};

type Id = *mut c_void;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_msgSend();
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> *const c_void;
}
fn sel(name: &str) -> *const c_void {
    let name = CString::new(name).unwrap();
    // SAFETY: a C string.
    unsafe { sel_registerName(name.as_ptr()) }
}
fn class(name: &str) -> Id {
    let name = CString::new(name).unwrap();
    // SAFETY: a C string.
    unsafe { objc_getClass(name.as_ptr()) }
}
macro_rules! send {
    ($object:expr, $name:expr $(, $a:expr => $t:ty)*; $r:ty) => {{
        let (object, name) = ($object, sel($name));
        // SAFETY: each use has the types of Apple's headers.
        unsafe {
            let call: unsafe extern "C" fn(Id, *const c_void $(, $t)*) -> $r = core::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            call(object, name $(, $a)*)
        }
    }};
}
fn text(string: Id) -> String {
    let chars = send!(string, "UTF8String"; *const c_char);
    if chars.is_null() {
        return String::new();
    }
    // SAFETY: a C string that lives as long as the pool, which ends with the test.
    unsafe { CStr::from_ptr(chars) }.to_string_lossy().into_owned()
}
fn string(text: &str) -> Id {
    let text = CString::new(text).unwrap();
    send!(class("NSString"), "stringWithUTF8String:", text.as_ptr() => *const c_char; Id)
}
fn app() -> Id {
    send!(class("NSApplication"), "sharedApplication"; Id)
}

/// Every event that comes within that time.
fn events(id: u64, ms: u64) -> Vec<WindowEvent> {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    let mut all = Vec::new();
    while std::time::Instant::now() < end {
        let mut some = [WindowEvent::ZERO; 32];
        if let Ok(n) = window::read_events(id, &mut some, true, 20_000_000) {
            all.extend(&some[..n]);
        }
    }
    all
}

/// A menu as lines, without what shows only while Option is held: a dash for a line between items, and for an
/// item its keys, title, and mark.
fn menu(menu: Id) -> Vec<String> {
    let count = send!(menu, "numberOfItems"; isize);
    (0..count).map(|i| send!(menu, "itemAtIndex:", i => isize; Id)).filter(|&item| !send!(item, "isHidden"; bool) && !send!(item, "isAlternate"; bool)).map(|item| {
        if send!(item, "isSeparatorItem"; bool) {
            return "-".into();
        }
        let held = send!(item, "keyEquivalentModifierMask"; usize);
        let key = text(send!(item, "keyEquivalent"; Id));
        let held: String = [(1 << 18, '^'), (1 << 19, '~'), (1 << 17, '$'), (1 << 20, '@')].into_iter().filter(|(bit, _)| !key.is_empty() && held & bit != 0).map(|(_, c)| c).collect();
        let on = if send!(item, "state"; isize) == 1 { " on" } else { "" };
        let dim = if send!(item, "action"; *const c_void).is_null() { " dim" } else { "" };
        let keys = if key.is_empty() { key } else { format!(" {held}{key}") };
        format!("{}{keys}{on}{dim}", text(send!(item, "title"; Id)))
    }).collect()
}
fn bar() -> Id {
    send!(app(), "mainMenu"; Id)
}
fn of(title: &str) -> Id {
    let item = send!(bar(), "itemWithTitle:", string(title) => Id; Id);
    send!(item, "submenu"; Id)
}
fn titles() -> Vec<String> {
    let count = send!(bar(), "numberOfItems"; isize);
    (1..count).map(|i| text(send!(send!(bar(), "itemAtIndex:", i => isize; Id), "title"; Id))).collect()
}

fn entry(id: u16, title: &str, key: Option<char>, held: u32) -> more::MenuEntry {
    more::MenuEntry { id, title: title.into(), key, held, enabled: true, checked: false }
}

fn menus(id: u64) {
    use breengel_system::window::abi::modifier::{SHIFT, SUPER};
    let plain = [menu(of("File")), menu(of("Edit")), menu(of("View")), menu(of("Window"))];
    let list = |title: &str, entries: Vec<more::MenuEntry>| more::MenuList { title: title.into(), entries };
    let off = |entry: more::MenuEntry| more::MenuEntry { enabled: false, ..entry };
    window::set_menus(id, vec![
        list("File", vec![entry(1, "New Tab", Some('t'), SUPER), entry(2, "Close Tab", Some('w'), SUPER)]),
        list("Edit", vec![entry(3, "Find", Some('f'), SUPER), entry(4, "Undo Typing", Some('z'), SUPER)]),
        list("View", vec![entry(5, "Zoom In", Some('+'), SUPER), entry(0, "", None, 0), more::MenuEntry { checked: true, ..entry(6, "Sidebar", None, 0) }]),
        list("History", vec![off(entry(7, "Back", Some('['), SUPER)), entry(8, "Show All", Some('y'), SUPER | SHIFT)]),
    ]).unwrap();
    events(id, 100);
    assert_eq!(titles(), ["File", "Edit", "View", "History", "Window", "Help"]);
    assert_eq!(menu(of("File")), ["New Tab @t", "Close Tab @w", "-", "Close $@w"]);
    assert_eq!(menu(of("Edit"))[..9], ["Redo $@z", "-", "Cut @x", "Copy @c", "Paste @v", "Select All @a", "-", "Find @f", "Undo Typing @z"]);
    assert_eq!(menu(of("View"))[..4], ["Zoom In @+", "-", "Sidebar on", "-"]);
    assert_eq!(menu(of("History")), ["Back @[ dim", "Show All $@y"]);

    // A choice comes back with its number. The view is asked as AppKit asks it.
    let view = send!(send!(send!(app(), "windows"; Id), "firstObject"; Id), "contentView"; Id);
    let item = send!(of("History"), "itemWithTitle:", string("Show All") => Id; Id);
    assert!(send!(view, "respondsToSelector:", send!(item, "action"; *const c_void) => *const c_void; bool));
    send!(view, "chosen:", item => Id; ());
    let chosen: Vec<u32> = events(id, 50).iter().filter(|e| e.kind == more::kind::MENU).map(|e| e.button).collect();
    assert_eq!(chosen, [8]);

    // Without menus the bar is as it was.
    window::set_menus(id, Vec::new()).unwrap();
    events(id, 100);
    assert_eq!([menu(of("File")), menu(of("Edit")), menu(of("View")), menu(of("Window"))], plain);
    assert_eq!(titles(), ["File", "Edit", "View", "Window", "Help"]);
    println!("menus: ok");
}

/// A file goes to the program as its path, and an address whole, however long it is.
fn opened(id: u64) {
    let long = format!("https://example.com/{}?q=%C3%BC#end", "a/".repeat(300));
    let all = ["file:///tmp/a%20b.html", "http://example.com/", &long].map(|url| send!(class("NSURL"), "URLWithString:", string(url) => Id; Id));
    let urls = send!(class("NSArray"), "arrayWithObjects:count:", all.as_ptr() => *const Id, all.len() => usize; Id);
    send!(send!(app(), "delegate"; Id), "application:openURLs:", app() => Id, urls => Id; ());
    let (mut came, mut part) = (Vec::new(), Vec::new());
    for event in events(id, 50).iter().filter(|e| matches!(e.kind, more::kind::OPEN | more::kind::OPEN_ADDRESS)) {
        part.extend_from_slice(event.text());
        if event.flags & 1 == 0 {
            came.push((event.kind, String::from_utf8(core::mem::take(&mut part)).unwrap()));
        }
    }
    let address = more::kind::OPEN_ADDRESS;
    assert_eq!(came, [(more::kind::OPEN, "/tmp/a b.html".into()), (address, "http://example.com/".into()), (address, long)]);
    println!("opened: ok");
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Rect([f64; 4]);

/// What an input method shows before it is settled, and where its list goes on the screen.
fn marked(id: u64) {
    let window = send!(send!(app(), "windows"; Id), "firstObject"; Id);
    let view = send!(window, "contentView"; Id);
    let none = Range(usize::MAX >> 1, 0);
    let text: String = "\u{3042}".repeat(100);
    send!(view, "setMarkedText:selectedRange:replacementRange:", string(&text) => Id, Range(98, 2) => Range, none => Range; ());
    let came: Vec<_> = events(id, 50).into_iter().filter(|e| matches!(e.kind, more::kind::MARKED | more::kind::MARKED_PART)).collect();
    assert_eq!(came.iter().map(|e| (e.kind, e.text_len, e.x, e.y)).collect::<Vec<_>>(),
        [(more::kind::MARKED_PART, 240, 0, 0), (more::kind::MARKED, 60, 294, 300)]);
    let scale = window::scale(id) as i32;
    window::set_caret(id, window::abi::Rect::new(100 * scale, 50 * scale, 2 * scale, 20 * scale)).unwrap();
    let place = send!(view, "firstRectForCharacterRange:actualRange:", Range(0, 1) => Range, core::ptr::null_mut() => *mut Range; Rect).0;
    let (frame, content) = (send!(window, "frame"; Rect).0, send!(view, "bounds"; Rect).0);
    // A screen's places count from its lower left.
    assert_eq!(place, [frame[0] + 100.0, frame[1] + content[3] - 70.0, 2.0, 20.0]);
    send!(view, "insertText:replacementRange:", string("a") => Id, none => Range; ());
    let kinds: Vec<u16> = events(id, 50).iter().map(|e| e.kind).filter(|kind| *kind != more::kind::APPEARANCE).collect();
    assert_eq!(kinds, [more::kind::MARKED, window::abi::event_kind::TEXT]);
    println!("marked: ok");
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Range(usize, usize);

fn main() {
    let made = window::create(800, 600, 1, 0).expect("a window");
    window::set_title(made.id, b"Test").unwrap();
    window::acquire(made.id, 0).unwrap();
    window::commit(made.id, 0, &[], None).unwrap();
    events(made.id, 300);
    menus(made.id);
    opened(made.id);
    marked(made.id);
}
