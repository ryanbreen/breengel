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
        #[allow(unused_unsafe)]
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

/// What another program sees of the window, through the interface that VoiceOver has too. macOS lets a program ask about
/// itself without the user's leave, and answers on the thread that asks.
mod reader {
    use super::*;

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXUIElementCreateApplication(pid: i32) -> Id;
        fn AXUIElementCopyAttributeValue(element: Id, name: Id, value: *mut Id) -> i32;
        fn AXUIElementCopyActionNames(element: Id, names: *mut Id) -> i32;
        fn AXUIElementPerformAction(element: Id, name: Id) -> i32;
        fn AXUIElementSetAttributeValue(element: Id, name: Id, value: Id) -> i32;
        fn AXUIElementCopyElementAtPosition(app: Id, x: f32, y: f32, element: *mut Id) -> i32;
        fn AXValueGetValue(value: Id, kind: u32, to: *mut c_void) -> bool;
    }
    #[derive(Clone, Copy, Debug)]
    pub struct Node(pub Id);

    fn app() -> Id {
        // SAFETY: the test's own number.
        unsafe { AXUIElementCreateApplication(std::process::id() as i32) }
    }
    impl Node {
        pub fn of(self, name: &str) -> Id {
            let mut value = core::ptr::null_mut();
            // SAFETY: an element, a name, and a place for the value, which is leaked.
            unsafe { AXUIElementCopyAttributeValue(self.0, string(name), &mut value) };
            value
        }
        pub fn text(self, name: &str) -> String {
            let value = self.of(name);
            if value.is_null() { "-".into() } else { text(send!(value, "description"; Id)) }
        }
        pub fn list(self, name: &str) -> Vec<Node> {
            let all = self.of(name);
            let count = send!(all, "count"; usize);
            (0..count).map(|i| Node(send!(all, "objectAtIndex:", i => usize; Id))).collect()
        }
        pub fn actions(self) -> String {
            let mut names = core::ptr::null_mut();
            // SAFETY: as above.
            unsafe { AXUIElementCopyActionNames(self.0, &mut names) };
            if names.is_null() { String::new() } else { text(send!(names, "componentsJoinedByString:", string(" ") => Id; Id)) }
        }
        /// Its place on the screen: left, top, width, and height, from the upper left.
        pub fn place(self) -> [f64; 4] {
            let mut place = [[0.0; 2]; 2];
            for ((name, kind), to) in [("AXPosition", 1), ("AXSize", 2)].into_iter().zip(&mut place) {
                // SAFETY: a point and a size are two numbers each.
                unsafe { AXValueGetValue(self.of(name), kind, to.as_mut_ptr().cast()) };
            }
            [place[0][0], place[0][1], place[1][0], place[1][1]]
        }
        pub fn act(self, name: &str) -> i32 {
            // SAFETY: an element, and the name of an action.
            unsafe { AXUIElementPerformAction(self.0, string(name)) }
        }
        pub fn focus(self) -> i32 {
            let yes = send!(class("NSNumber"), "numberWithBool:", true => bool; Id);
            // SAFETY: an element, a name, and a value.
            unsafe { AXUIElementSetAttributeValue(self.0, string("AXFocused"), yes) }
        }
        /// It and everything below it, a line each.
        pub fn lines(self, depth: usize, out: &mut Vec<(String, Node)>) {
            let parts: Vec<String> = ["AXRole", "AXSubrole", "AXDescription", "AXValue"].iter().map(|name| self.text(name)).collect();
            out.push((format!("{}{} [{}]", " ".repeat(depth), parts.join(" | "), self.actions()), self));
            for child in self.list("AXChildren") {
                child.lines(depth + 1, out);
            }
        }
    }
    pub fn windows() -> Vec<Node> {
        Node(app()).list("AXWindows")
    }
    pub fn focused() -> Node {
        Node(Node(app()).of("AXFocusedUIElement"))
    }
    pub fn at(x: f64, y: f64) -> Node {
        let mut found = core::ptr::null_mut();
        // SAFETY: as above.
        unsafe { AXUIElementCopyElementAtPosition(app(), x as f32, y as f32, &mut found) };
        Node(found)
    }
}

fn element(key: &str, parent: Option<usize>, role: &'static str, name: &str, value: more::Said, bounds: [i32; 4]) -> more::Element {
    let [x, y, w, h] = bounds;
    let bounds = window::abi::Rect::new(x, y, w, h);
    more::Element { key: key.into(), parent, role, name: name.into(), value, bounds, shown: bounds, enabled: true, ..Default::default() }
}

/// The tree, as the interface for other programs has it, and what they ask of it.
fn tree(id: u64) {
    use more::Said::{Nothing, Number, Secret, Text};
    let of_tree = |events: Vec<WindowEvent>| events.into_iter().filter(|e| matches!(e.kind, more::kind::READ | more::kind::ACT)).collect::<Vec<_>>();
    // The first question comes from AppKit's own loop, as another program's does, and the program hears of it.
    let view = send!(send!(send!(app(), "windows"; Id), "firstObject"; Id), "contentView"; Id);
    send!(view, "performSelectorOnMainThread:withObject:waitUntilDone:", sel("accessibilityChildren") => *const c_void,
        core::ptr::null_mut() => Id, false => bool; ());
    assert_eq!(of_tree(events(id, 50)).iter().map(|e| e.kind).collect::<Vec<_>>(), [more::kind::READ]);

    let scale = window::scale(id) as i32;
    let at = |bounds: [i32; 4]| bounds.map(|v| v * scale);
    let focus = more::Element { focused: true, selection: Some((1, 4)), ..element("t/address", None, "textfield", "Address", Text("a\u{fc}bcd".into()), at([100, 0, 300, 40])) };
    let slider = more::Element { range: Some((1.0, 9.0)), ..element("t/size", None, "slider", "Size", Number(4.0), at([0, 300, 200, 20])) };
    let mut elements = vec![
        element("t/back", None, "button", "Go back", Nothing, at([10, 4, 60, 30])),
        focus,
        element("t/page", None, "page", "A page", Nothing, at([0, 50, 800, 200])),
        element("t/page/1", Some(2), "heading", "A heading", Number(2.0), at([10, 60, 300, 30])),
        element("t/page/2", Some(2), "text", "Words", Nothing, at([10, 100, 300, 20])),
        element("t/page/3", Some(2), "link", "A link", Text("https://example.com/".into()), at([10, 130, 100, 20])),
        slider,
        element("t/on", None, "switch", "On", Number(1.0), at([0, 330, 50, 20])),
        element("t/secret", None, "textfield", "Password", Secret(3), at([0, 360, 200, 20])),
        more::Element { enabled: false, ..element("t/off", None, "button", "Go on", Nothing, at([80, 4, 10, 30])) },
    ];
    window::show_tree(id, elements.clone()).unwrap();
    let Some(&seen) = reader::windows().first() else {
        println!("tree: NOT LOOKED AT, as nobody is logged in here");
        return;
    };
    let mut lines = Vec::new();
    seen.lines(0, &mut lines);
    let all: Vec<&str> = lines.iter().map(|(line, _)| line.as_str()).skip_while(|line| !line.contains("AXGroup")).take(elements.len() + 1).collect();
    assert_eq!(all, [
        " AXGroup | - | - | - []",
        "  AXButton | - | Go back | - [AXPress]",
        "  AXTextField | - | Address | a\u{fc}bcd []",
        "  AXWebArea | - | A page | - []",
        "   AXHeading | - | A heading | 2 []",
        "   AXStaticText | - | - | Words []",
        "   AXLink | - | A link | - [AXPress]",
        "  AXSlider | - | Size | 4 [AXIncrement AXDecrement]",
        "  AXCheckBox | AXSwitch | On | 1 [AXPress]",
        "  AXTextField | AXSecureTextField | Password | \u{2022}\u{2022}\u{2022} []",
        "  AXButton | - | Go on | - [AXPress]",
    ]);
    let of = |name: &str| lines.iter().find(|(line, _)| line.contains(name)).expect(name).1;
    let [x, y, w, h] = of("Go back").place();
    let content = send!(view, "bounds"; Rect).0[3];
    let [left, top, _, high] = seen.place();
    assert_eq!([x, y, w, h], [left + 10.0, top + high - content + 4.0, 60.0, 30.0]);
    assert_eq!(reader::at(x + w / 2.0, y + h / 2.0).text("AXDescription"), "Go back");
    assert_eq!(reader::at(x + 30.0, y + 100.0).text("AXValue"), "Words");
    let (field, link) = (of("Address"), of("| A link"));
    assert_eq!(field.text("AXSelectedText"), "\u{fc}b");
    assert!(link.text("AXURL").contains("https://example.com/"));
    assert_eq!([of("Size").text("AXMinValue"), of("Size").text("AXMaxValue"), of("Go on").text("AXEnabled")], ["1", "9", "0"]);
    println!("  focused {:?}", reader::focused().text("AXDescription"));

    // What is asked of an element comes to the program by its key. A dimmed one takes nothing.
    for (node, action) in [(of("Go back"), "AXPress"), (of("Size"), "AXIncrement"), (of("Size"), "AXDecrement"), (of("Go on"), "AXPress")] {
        node.act(action);
    }
    of("Password").focus();
    let asked: Vec<_> = of_tree(events(id, 50)).iter().map(|e| (e.button, String::from_utf8_lossy(e.text()).into_owned())).collect();
    use more::act::{DECREMENT, FOCUS, INCREMENT, PRESS};
    assert_eq!(asked, [(PRESS, "t/back"), (INCREMENT, "t/size"), (DECREMENT, "t/size"), (FOCUS, "t/secret")].map(|(act, key)| (act, key.to_string())));

    // An element keeps its object from frame to frame, also when others come and go before it.
    elements.remove(0);
    elements[1].name = "Another page".into();
    for child in &mut elements[2..5] {
        child.parent = Some(1);
    }
    elements.insert(1, element("t/new", None, "label", "New", Nothing, at([0, 0, 10, 10])));
    for child in &mut elements[3..6] {
        child.parent = Some(2);
    }
    window::show_tree(id, elements).unwrap();
    assert_eq!(field.text("AXDescription"), "Address");
    let group = seen.list("AXChildren").into_iter().find(|n| n.text("AXRole") == "AXGroup").unwrap();
    let names: Vec<String> = group.list("AXChildren").iter().map(|n| n.text("AXDescription")).collect();
    assert_eq!(names, ["Address", "-", "Another page", "Size", "On", "Password", "Go on"]);
    assert_eq!(group.list("AXChildren")[2].list("AXChildren").len(), 3);

    // The names of the two roles that AppKit's headers have only since macOS 26.
    // SAFETY: constants of AppKit.
    unsafe { assert_eq!([text(NSAccessibilityHeadingRole), text(NSAccessibilityWebAreaRole)], ["AXHeading", "AXWebArea"]) };
    println!("tree: ok");
}

/// An app of the runner's with a button and a field, used by a program that reads the screen and no hand: what it
/// asks for is done by the controls themselves.
mod app_of_the_runner {
    use super::*;
    use breengel::app::{App, Ui, UiEvent};
    use breengel::tree::{Flag, Node, Role, Tree};
    use breengel::{Handled, Rect, Surface, Theme};
    use libbui::widget::{button::Button, text_field::TextField, Widget};
    use libbui::WidgetEvent;

    pub struct Form {
        pub go: Button,
        pub name: TextField,
        pub pressed: u32,
        pub step: u32,
    }
    impl App for Form {
        fn event(&mut self, event: &UiEvent<'_>, ui: &mut Ui) -> Handled {
            match event {
                UiEvent::Layout => {
                    if ui.focus.at(20, 60).is_none() {
                        ui.focus.add(self.go.rect());
                        ui.focus.add(self.name.rect());
                        ui.timer(1, 100, 100);
                    }
                }
                UiEvent::Focus(stop) => {
                    self.go.set_focused(*stop == Some(0));
                    self.name.set_focused(*stop == Some(1));
                }
                UiEvent::Pointer(input) => {
                    self.pressed += u32::from(self.go.update(input) == WidgetEvent::Clicked);
                    self.name.update(input);
                }
                UiEvent::Timer { .. } => {
                    self.step += 1;
                    let view = send!(send!(send!(super::app(), "windows"; Id), "lastObject"; Id), "contentView"; Id);
                    let node = |key: &str| {
                        let all = reader::Node(send!(view, "accessibilityChildren"; Id));
                        (0..send!(all.0, "count"; usize)).map(|i| send!(all.0, "objectAtIndex:", i => usize; Id))
                            .find(|&element| text(send!(element, "accessibilityIdentifier"; Id)) == key).unwrap_or_else(|| panic!("{key}"))
                    };
                    match self.step {
                        1 => send!(view, "performSelectorOnMainThread:withObject:waitUntilDone:", sel("accessibilityChildren") => *const c_void,
                            core::ptr::null_mut() => Id, false => bool; ()),
                        2 => assert!(send!(node("form/go"), "accessibilityPerformPress"; bool)),
                        3 => send!(node("form/name"), "setAccessibilityFocused:", true => bool; ()),
                        4 => {
                            assert!(send!(node("form/name"), "isAccessibilityFocused"; bool));
                            assert!(!send!(node("form/go"), "isAccessibilityFocused"; bool));
                            ui.quit();
                        }
                        _ => unreachable!(),
                    }
                    return Handled::NoChange;
                }
                _ => return Handled::NoChange,
            }
            Handled::Redraw
        }
        fn draw(&mut self, fb: &mut Surface, theme: &Theme) {
            fb.clear(theme.panel_bg);
            self.go.draw(fb, theme);
            self.name.draw(fb, theme);
        }
        fn tree(&self) -> Tree {
            let (clip, bounds) = (Rect::new(0, 0, 300, 200), [0, 0, 300, 200]);
            let root = Node {
                key: "form".into(), parent: None, role: Role::Window, name: "Form".into(), value: "".into(),
                bounds, clip: bounds, flags: vec![Flag::Enabled, Flag::Visible],
            };
            let mut children = vec![self.go.tree_node("form/go", Some("form"), clip)];
            children.extend(self.name.tree_nodes("form/name", Some("form"), clip, Theme::active()));
            Tree { root, children }
        }
    }
    pub fn run() {
        let mut form = Form {
            go: Button::new(Rect::new(10, 10, 100, 30), "Go"),
            name: TextField::new(Rect::new(10, 50, 200, 30), 20).name("Name"),
            pressed: 0,
            step: 0,
        };
        breengel::app::run("Form", (300, 200), &mut form).unwrap();
        assert_eq!((form.pressed, form.step), (1, 4));
        println!("app: ok");
    }
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSAccessibilityHeadingRole: Id;
    static NSAccessibilityWebAreaRole: Id;
}

fn main() {
    let made = window::create(800, 600, 1, 0).expect("a window");
    window::set_title(made.id, b"Test").unwrap();
    window::acquire(made.id, 0).unwrap();
    window::commit(made.id, 0, &[], None).unwrap();
    events(made.id, 300);
    menus(made.id);
    opened(made.id);
    marked(made.id);
    tree(made.id);
    window::destroy(made.id).unwrap();
    app_of_the_runner::run();
}
