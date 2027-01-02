//! The app runner's loop, driven with window events and no window.
use breengel::app::{App, Next, Runner, Ui, UiEvent};
use breengel::tree::{Node, Role, Tree};
use breengel::{buttons, Act, keys, Delivered, Event, Handled, Modifiers, Surface, Theme};
use breengel_system::input::abi::derived_serial;
use libbui::shortcut::Shortcut;
use libbui::widget::menu_bar::{Menu, MenuItem};
use libbui::Rect;

/// An app that keeps what it is told, and has an unsaved document until told otherwise.
#[derive(Default)]
struct Notes {
    typed: String,
    log: Vec<String>,
    saved: bool,
    /// Command and Control W and Q are its own keys.
    own_keys: bool,
    stops: Vec<Rect>,
    menus: bool,
    nodes: Vec<Node>,
}

impl App for Notes {
    fn event(&mut self, event: &UiEvent<'_>, ui: &mut Ui) -> Handled {
        match event {
            UiEvent::Layout => {
                for &stop in &self.stops {
                    ui.focus.add(stop);
                }
                self.log.push(format!("layout {:?}", ui.size()));
                if self.menus {
                    let item = |action, shortcut| MenuItem::new(&b"Item"[..], action, shortcut);
                    ui.set_menus(vec![Menu { label: b"File", items: vec![
                        item(1, Shortcut::cmd(b't')), MenuItem::separator(), item(2, Shortcut::cmd(b'w')),
                        MenuItem::disabled(&b"Back"[..], 3, Shortcut::cmd(b'[')), item(4, Shortcut::cmd(b'+')),
                    ] }]);
                }
            }
            UiEvent::Key(key) if !key.text.is_empty() => self.typed.push_str(key.text),
            UiEvent::Pointer(p) if p.mouse_pressed || p.mouse_released => {
                self.log.push(format!("{} {},{}", if p.mouse_pressed { "press" } else { "release" }, p.mouse_x, p.mouse_y));
            }
            UiEvent::SecondaryPress { x, y } => self.log.push(format!("right press {x},{y}")),
            UiEvent::OtherButton { button, pressed, x, y } => self.log.push(format!("{button:#x} {pressed} {x},{y}")),
            UiEvent::Focus(stop) => self.log.push(format!("focus {stop:?}")),
            UiEvent::Open(path) => self.log.push(format!("open {}", path.display())),
            UiEvent::OpenAddress(address) => self.log.push(format!("address {address}")),
            UiEvent::Marked { text, selected } => self.log.push(format!("marked {} {}", text.len(), &text[selected.0..selected.1])),
            UiEvent::Menu(action) => self.log.push(format!("menu {action}")),
            UiEvent::Frame { elapsed_ms } => self.log.push(format!("frame {elapsed_ms}")),
            _ => return Handled::NoChange,
        }
        Handled::Redraw
    }
    fn draw(&mut self, _: &mut Surface, _: &Theme) {}
    fn tree(&self) -> Tree {
        let root = Node {
            key: "notes".into(), parent: None, role: Role::Window, name: "Notes".into(), value: "".into(),
            bounds: [0; 4], clip: [0; 4], flags: Vec::new(),
        };
        Tree { root, children: self.nodes.clone() }
    }
    fn act(&mut self, key: &str, act: Act, _: &mut Ui) -> Option<Handled> {
        (key == "notes/own").then(|| { self.log.push(format!("{act:?} {key}")); Handled::NoChange })
    }
    fn close(&mut self) -> bool {
        self.saved
    }
    fn close_keys(&self) -> bool {
        !self.own_keys
    }
}

fn event(serial: u64, event: Event) -> Delivered {
    Delivered { serial, time_ns: 1_000_000, clicks: 0, modifiers: Modifiers::default(), num_lock: false, event }
}
fn key(serial: u64, keycode: u32, text: &str, modifiers: Modifiers) -> Delivered {
    event(serial, Event::KeyPress { ascii: 0, keycode, modifiers, text: text.into(), repeat: false })
}
fn text(serial: u64, text: &str) -> Delivered {
    event(serial, Event::Text { text: text.into() })
}
/// A runner after its first frame, in a window of 640 by 480 device pixels at scale 2.
fn started(app: &mut Notes) -> Runner<'_, Notes> {
    let mut runner = Runner::new(app, (640, 480), 2, 1);
    runner.layout();
    assert_eq!(runner.next(false), Next::Frame);
    runner
}

#[test]
fn a_path_that_lost_a_part_is_not_joined_to_the_next() {
    let mut app = Notes::default();
    let mut runner = started(&mut app);
    let part = |path: &str, whole| event(0, Event::Open { path: path.into(), whole });
    for delivered in [
        part("/a/long", false), part("/picture", true),
        part("/another/long", false), event(0, Event::Overflow { lost: 1 }), part("/b", true),
    ] {
        runner.deliver(&delivered);
    }
    drop(runner);
    assert_eq!(app.log[1..], ["open /a/long/picture", "open /b"]);
}

#[test]
fn an_address_comes_whole() {
    let mut app = Notes::default();
    let mut runner = started(&mut app);
    for (serial, address, whole) in [(1, "https://example.com/", false), (2, "a", true), (3, "http://b/", true)] {
        runner.deliver(&event(serial, Event::OpenAddress { address: address.into(), whole }));
    }
    assert_eq!(app.log[1..], ["address https://example.com/a", "address http://b/"]);
}

#[test]
fn what_a_screen_reader_asks_is_done_as_the_user_would() {
    let node = |key: &str, bounds: [i64; 4]| Node {
        key: key.into(), parent: None, role: Role::Button, name: "".into(), value: "".into(),
        bounds, clip: [0, 0, 100, 100], flags: Vec::new(),
    };
    let nodes = vec![node("notes/a", [10, 10, 20, 10]), node("notes/own", [0; 4]), node("notes/half", [80, 50, 40, 10]), node("notes/out", [200, 0, 10, 10])];
    let mut app = Notes { nodes, stops: vec![Rect::new(10, 10, 20, 10)], ..Notes::default() };
    let mut runner = started(&mut app);
    for (serial, key, act) in [(1, "notes/a", Act::Focus), (2, "notes/a", Act::Press), (3, "notes/own", Act::Press), (4, "notes/half", Act::Press),
        (5, "notes/out", Act::Press), (6, "notes/gone", Act::Press)] {
        runner.deliver(&event(serial, Event::Act { key: key.into(), act }));
    }
    assert_eq!(app.log[1..], ["focus Some(0)", "press 20,15", "release 20,15", "Press notes/own", "press 90,55", "release 90,55"]);
}

#[test]
fn a_long_text_of_an_input_method_comes_whole() {
    let mut app = Notes::default();
    let mut runner = started(&mut app);
    let part = |text: &str| Event::MarkedPart { text: text.repeat(80) };
    for (serial, event) in [(1, part("\u{3042}")), (2, part("\u{3044}")), (3, Event::Marked { text: "\u{3046}".into(), selected: (477, 483) }),
        (4, Event::Marked { text: "x".into(), selected: (0, 1) })] {
        runner.deliver(&self::event(serial, event));
    }
    assert_eq!(app.log[1..], ["marked 483 \u{3044}\u{3046}", "marked 1 x"]);
}

#[test]
fn the_keys_of_the_menus_choose_before_all_else() {
    let mut app = Notes { menus: true, ..Notes::default() };
    let mut runner = started(&mut app);
    let command = Modifiers { logo: true, ..Modifiers::default() };
    let with_shift = Modifiers { shift: true, ..command };
    // W would close the window, `[` is dimmed, and Command Shift T is nobody's.
    for (serial, code, text, held) in [(1, 20, "t", command), (2, 17, "w", command), (3, 26, "[", command), (4, 13, "=", command), (5, 13, "+", with_shift)] {
        runner.deliver(&key(serial, code, text, held));
    }
    runner.deliver(&event(6, Event::Menu { action: 9 }));
    assert!(!runner.quit());
    assert_eq!(app.log[1..], ["menu 1", "menu 2", "menu 4", "menu 4", "menu 9"]);
    assert_eq!(app.typed, "");
}

#[test]
fn typed_text_arrives_once() {
    let mut app = Notes::default();
    let mut runner = started(&mut app);
    // The compositor sends a key's text with the key and again by itself, a held key's text
    // only with each repeat; the last three come with no key press.
    let plain = Modifiers::default();
    let from = |source, index| derived_serial(source, index).unwrap();
    let repeat = |serial| event(serial, Event::KeyPress { ascii: 0, keycode: 30, modifiers: plain, text: "a".into(), repeat: true });
    for e in [key(1, 30, "a", plain), text(from(1, 1), "a"), key(2, 48, "b", plain), text(from(2, 1), "b"), text(from(3, 1), "b"),
        key(4, 30, "a", plain), text(from(4, 1), "a"), repeat(from(4, 2)), repeat(from(4, 3)), text(from(5, 1), "a"), text(from(6, 1), "\u{e9}")] {
        runner.deliver(&e);
    }
    assert_eq!(app.typed, "abbaaaa\u{e9}");
}

/// The last row of a window 481 pixels high belonged to no logical unit, so it was not drawn.
#[test]
fn a_window_of_an_odd_size_is_laid_out_to_its_last_pixel() {
    let mut app = Notes::default();
    Runner::new(&mut app, (641, 481), 2, 1).layout();
    Runner::new(&mut app, (640, 480), 2, 1).layout();
    assert_eq!(app.log, ["layout (321, 241)", "layout (320, 240)"]);
}

#[test]
fn an_idle_app_commits_nothing() {
    let mut app = Notes::default();
    let mut runner = started(&mut app);
    // A round that brought no event, as when the wait ran out.
    assert_eq!(runner.next(false), Next::Nothing);
    runner.poll();
    assert_eq!(runner.next(false), Next::Nothing);
    // An event the app ignores is acknowledged once, without a frame.
    assert_eq!(runner.deliver(&event(9, Event::MouseMove { x: 5, y: 5 })), Handled::NoChange);
    assert_eq!(runner.next(false), Next::Acknowledge);
    assert_eq!(runner.next(false), Next::Nothing);
}

#[test]
fn a_new_reader_of_the_tree_gets_a_frame() {
    let mut app = Notes::default();
    let mut runner = started(&mut app);
    // A test attaches, and moves the pointer over an app that does not care.
    assert_eq!(runner.deliver(&event(9, Event::MouseMove { x: 264, y: 294 })), Handled::NoChange);
    assert_eq!(runner.next(true), Next::Frame);
    assert_eq!(runner.next(true), Next::Nothing);
    // One that left and came back is new again.
    assert_eq!(runner.next(false), Next::Nothing);
    assert_eq!(runner.next(true), Next::Frame);
}

#[test]
fn close_can_be_refused() {
    let logo = Modifiers { logo: true, ..Modifiers::default() };
    let requests = [event(3, Event::CloseRequested), key(4, keys::W, "w", logo), key(5, 16, "q", logo)];
    let mut app = Notes::default();
    let mut runner = started(&mut app);
    for request in &requests {
        runner.deliver(request);
        assert!(!runner.quit(), "{request:?}");
        // The app may have put up a question.
        assert_eq!(runner.next(false), Next::Frame);
    }
    for request in &requests {
        let mut app = Notes { saved: true, ..Notes::default() };
        let mut runner = started(&mut app);
        runner.deliver(request);
        assert!(runner.quit(), "{request:?}");
    }
    // A terminal's program gets them.
    let mut app = Notes { saved: true, own_keys: true, ..Notes::default() };
    let mut runner = started(&mut app);
    for request in &requests[1..] {
        runner.deliver(request);
        assert!(!runner.quit(), "{request:?}");
    }
    assert_eq!(app.typed, "wq");
}

#[test]
fn a_press_the_desktop_takes_ends_off_every_control() {
    let mut app = Notes { stops: vec![Rect::new(0, 0, 50, 50), Rect::new(100, 0, 50, 50)], ..Notes::default() };
    let mut runner = started(&mut app);
    let left = |pressed, x, y| Event::MouseButton { button: buttons::LEFT, pressed, x, y };
    // Device pixels in, logical units out, and a press moves the keyboard before it acts.
    runner.deliver(&event(3, left(true, 221, 21)));
    runner.deliver(&event(4, Event::PointerCancel));
    runner.deliver(&key(5, keys::TAB, "\t", Modifiers::default()));
    // One press, one release: a second cancel does not add another.
    runner.deliver(&event(6, Event::FocusLost));
    assert_eq!(app.log[1..], ["focus Some(1)", "press 110,10", "release -1,-1", "focus Some(0)"]);
}

/// A window that was minimized while the right or the middle button was down.
#[test]
fn the_other_buttons_end_too_when_the_desktop_takes_them() {
    let button = |button, pressed| event(3, Event::MouseButton { button, pressed, x: 20, y: 40 });
    for taken in [Event::PointerCancel, Event::FocusLost] {
        let mut app = Notes::default();
        let mut runner = started(&mut app);
        for e in [button(buttons::RIGHT, true), button(buttons::MIDDLE, true), button(buttons::MIDDLE, false), button(buttons::MIDDLE, true),
            event(4, taken), event(5, Event::PointerCancel), button(buttons::RIGHT, false), button(buttons::MIDDLE, false)] {
            runner.deliver(&e);
        }
        assert_eq!(app.log[1..], ["right press 10,20", "0x112 true 10,20", "0x112 false 10,20", "0x112 true 10,20",
            "0x111 false -1,-1", "0x112 false -1,-1"]);
    }
}

#[test]
fn animation_time_comes_in_one_piece_and_is_bounded() {
    let mut app = Notes::default();
    let mut runner = started(&mut app);
    for time_ms in 1..=16 {
        assert_eq!(runner.deliver(&event(0, Event::AnimationTick { time_ms })), Handled::Redraw);
    }
    assert_eq!(runner.next(false), Next::Frame);
    // A window held up for half a second moves on by a few frames, not by the half second.
    for time_ms in 17..=516 {
        runner.deliver(&event(0, Event::AnimationTick { time_ms }));
    }
    assert_eq!(runner.next(false), Next::Frame);
    assert_eq!(app.log[1..], ["frame 16", "frame 64"]);
}
