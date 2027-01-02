//! High-level input events for Breengel applications, decoded from the window interface's
//! 320-byte `WindowEvent` (`docs/breengel.md` section 19.1). Each field is read from its
//! own named field, never from another's, and a kind Breengel does not know arrives as
//! `Event::Unknown`.

use breengel_system::window::abi::{self, event_kind, modifier, WindowEvent};
use breengel_system::window::more::{act, kind as more, phase};

/// Linux key codes (`KeyPress`/`KeyRelease` `keycode`) the apps match on.
pub mod keys {
    pub const ESC: u32 = 1;
    pub const MINUS: u32 = 12;
    pub const EQUAL: u32 = 13;
    pub const BACKSPACE: u32 = 14;
    pub const TAB: u32 = 15;
    pub const W: u32 = 17;
    pub const T: u32 = 20;
    pub const ENTER: u32 = 28;
    pub const HOME: u32 = 102;
    pub const UP: u32 = 103;
    pub const PAGE_UP: u32 = 104;
    pub const LEFT: u32 = 105;
    pub const RIGHT: u32 = 106;
    pub const END: u32 = 107;
    pub const DOWN: u32 = 108;
    pub const PAGE_DOWN: u32 = 109;
    pub const INSERT: u32 = 110;
    pub const DELETE: u32 = 111;
}

/// Linux button codes (`MouseButton` `button`) the apps match on.
pub mod buttons {
    pub use breengel_system::window::abi::button::{LEFT, MIDDLE, RIGHT};
}

/// Modifier keys held when an event was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// Super (the logo key).
    pub logo: bool,
}

impl Modifiers {
    pub fn from_bits(bits: u32) -> Self {
        Self {
            shift: bits & modifier::SHIFT != 0,
            ctrl: bits & modifier::CTRL != 0,
            alt: bits & modifier::ALT != 0,
            logo: bits & modifier::SUPER != 0,
        }
    }
}

/// High-level input event.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A UI timer delivered once per dispatch, after integration. `missed` is
    /// the number of additional elapsed periods; one-shots report zero.
    Timer { id: u64, missed: u64 },
    /// One 1 ms simulation quantum, before the coalesced timer callbacks.
    /// Render after dispatch, once for the whole epoch, rather than per tick.
    AnimationTick { time_ms: u64 },
    /// A key was pressed. `keycode` is the Linux key code, `text` the UTF-8 text the compositor
    /// attached, `ascii` its first byte when that is printable ASCII and Command is up (else
    /// 0), and `repeat` marks an auto-repeat. On macOS the text of a key comes only here.
    KeyPress { ascii: u8, keycode: u32, modifiers: Modifiers, text: String, repeat: bool },
    /// A key was released.
    KeyRelease { keycode: u32, modifiers: Modifiers },
    /// Text that no key made by itself, as an input method's. Breenix's compositor also sends the
    /// text of a key press again here, and `app::Runner` leaves that out.
    Text { text: String },
    /// The pointer moved to window-local coordinates.
    MouseMove { x: i32, y: i32 },
    /// A pointer button (Linux button code: 0x110 left, 0x111 right, 0x112 middle) was pressed
    /// or released.
    MouseButton { button: u32, pressed: bool, x: i32, y: i32 },
    PointerEnter { x: i32, y: i32 },
    PointerLeave { x: i32, y: i32 },
    PointerCancel,
    /// Something is being dragged over this window, from this one or another: `kind` names what
    /// it is. Read it with `drag::read`, and say with `drag::answer` whether a release here
    /// would take it. It comes again as the pointer moves and as the modifiers change.
    DragOver { x: i32, y: i32, modifiers: Modifiers, kind: String },
    /// The drag that was over this window left it, or was canceled.
    DragLeave,
    /// The drag this window accepted was released here. `Delivered::time_ns` is when, on
    /// `ui_clock`: a window that scrolls under a drag drops into what was here then. Call
    /// `drag::finish` once the drop has done its work.
    DragDrop { x: i32, y: i32, modifiers: Modifiers },
    /// The drag this window started is over, and so is whatever its drop did: what it dragged
    /// may have moved.
    DragEnded,
    /// Scroll steps: `delta_y` > 0 scrolls up, `delta_x` > 0 right.
    Scroll { delta_x: i32, delta_y: i32 },
    /// This window gained keyboard focus.
    FocusGained,
    /// This window lost keyboard focus.
    FocusLost,
    /// The compositor asked this window to close.
    CloseRequested,
    /// The compositor asks the owner to resize its buffers and redraw.
    ResizeRequested { width: u32, height: u32 },
    /// The window's buffers now have this size.
    Resized { width: u32, height: u32 },
    /// A resize was refused; the window keeps this (old) size.
    ResizeFailed { width: u32, height: u32 },
    /// The system font configuration changed (made by Breengel's font watcher).
    FontChanged,
    /// A compositor claimed the display, with this epoch.
    CompositorChanged { epoch: u64 },
    /// The ring was full: this many events were lost before the next one.
    Overflow { lost: u32 },
    /// Scrolling as a touchpad gives it, in 64ths of a device pixel, for a window that asked for it
    /// with `Window::set_fine_scroll`. `dy` > 0 scrolls up, `dx` > 0 right.
    ScrollFine { dx: i32, dy: i32, phase: Phase },
    /// Two fingers apart or together: `change` is the part that the size changes by.
    Magnify { x: i32, y: i32, change: f32, phase: Phase },
    /// Two fingers turning, in degrees, left positive.
    Rotate { x: i32, y: i32, degrees: f32, phase: Phase },
    /// What an input method shows and has not settled yet, with the part that it changes now, in bytes
    /// of `text`. Empty text says that there is none any more. Settled text comes as `Text`. Where
    /// `MarkedPart`s came before it, they are the beginning of the text, and `selected` counts from there.
    Marked { text: String, selected: (usize, usize) },
    /// The beginning of a long text that `Marked` ends, or the next piece of it.
    MarkedPart { text: String },
    /// The window is on a screen with this many device pixels to the logical unit now. A
    /// `ResizeRequested` with its size there follows.
    ScaleChanged { scale: u32 },
    /// The system's appearance is dark now, or light.
    AppearanceChanged { dark: bool },
    /// The window fills its screen now, or does no longer.
    FullScreen { full: bool },
    /// The user opens a file with this program. `whole` is false when the path goes on in the next one.
    Open { path: Vec<u8>, whole: bool },
    /// The system hands over an address that the program said it opens. `whole` is as in `Open`.
    OpenAddress { address: String, whole: bool },
    /// Another program reads what the window shows from now on. It has the tree of each frame.
    TreeRead,
    /// Such a program, as VoiceOver, asks the element with this key for something.
    Act { key: String, act: Act },
    /// The user chose the item with this action from the menus of `Window::set_menus`.
    Menu { action: u16 },
    /// A kind Breengel does not know.
    Unknown { kind: u16 },
}

/// What a program that reads the screen can ask an element for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Press,
    /// A step up, for a slider.
    Increment,
    Decrement,
    /// To take the keyboard.
    Focus,
}

/// Where a movement on a touchpad stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// A wheel, whose steps have no beginning and no end.
    Step,
    Began,
    Changed,
    Ended,
    /// The fingers are up, and the movement runs out.
    Momentum,
    MomentumEnded,
}
impl Phase {
    fn of(raw: u32) -> Self {
        match raw {
            phase::BEGAN => Self::Began,
            phase::CHANGED => Self::Changed,
            phase::ENDED => Self::Ended,
            phase::MOMENTUM => Self::Momentum,
            phase::MOMENTUM_ENDED => Self::MomentumEnded,
            _ => Self::Step,
        }
    }
}

/// An event as `Window::dispatch` delivers it: the compositor's input serial (0 for events
/// the kernel or Breengel made), its timestamp and the decoded event.
#[derive(Clone, Debug, PartialEq)]
pub struct Delivered {
    pub serial: u64,
    pub time_ns: u64,
    /// Pointer-button click count.
    pub clicks: u32,
    /// The keys held with a key, a pointer, or a scroll event.
    pub modifiers: Modifiers,
    /// Whether Num Lock was on at a key's event.
    pub num_lock: bool,
    pub event: Event,
}

impl Event {
    /// Decode a window event. A kind outside the contract's table is `Unknown`, never a key.
    pub fn from_raw(raw: &WindowEvent) -> Self {
        let modifiers = Modifiers::from_bits(raw.modifiers);
        let text = String::from_utf8_lossy(raw.text()).into_owned();
        match raw.kind {
            event_kind::KEY_PRESS => Event::KeyPress {
                // A Command chord is a shortcut, not typing: its letter stays in `text` for
                // `key_input`, as a Control chord's control byte does, and `ascii` is 0.
                ascii: match raw.text().first() {
                    _ if modifiers.logo => 0,
                    Some(&b) if (0x20..0x7f).contains(&b) || b == b'\n' || b == b'\t' || b == 0x08 => b,
                    _ => 0,
                },
                keycode: raw.keycode,
                modifiers,
                text,
                repeat: raw.flags & abi::EVENT_REPEAT != 0,
            },
            event_kind::KEY_RELEASE => Event::KeyRelease { keycode: raw.keycode, modifiers },
            event_kind::TEXT => Event::Text { text },
            event_kind::POINTER_MOVE => Event::MouseMove { x: raw.x, y: raw.y },
            event_kind::POINTER_BUTTON => Event::MouseButton {
                button: raw.button,
                pressed: raw.pressed != 0,
                x: raw.x,
                y: raw.y,
            },
            event_kind::POINTER_ENTER => Event::PointerEnter { x: raw.x, y: raw.y },
            event_kind::POINTER_LEAVE => Event::PointerLeave { x: raw.x, y: raw.y },
            event_kind::POINTER_CANCEL => Event::PointerCancel,
            event_kind::DRAG_OVER => Event::DragOver { x: raw.x, y: raw.y, modifiers, kind: text },
            event_kind::DRAG_LEAVE => Event::DragLeave,
            event_kind::DRAG_DROP => Event::DragDrop { x: raw.x, y: raw.y, modifiers },
            event_kind::DRAG_ENDED => Event::DragEnded,
            event_kind::SCROLL => Event::Scroll { delta_x: raw.scroll_x, delta_y: raw.scroll_y },
            event_kind::FOCUS_GAINED => Event::FocusGained,
            event_kind::FOCUS_LOST => Event::FocusLost,
            event_kind::CLOSE_REQUESTED => Event::CloseRequested,
            event_kind::RESIZE_REQUESTED => Event::ResizeRequested { width: raw.width, height: raw.height },
            event_kind::RESIZED => Event::Resized { width: raw.width, height: raw.height },
            event_kind::RESIZE_FAILED => Event::ResizeFailed { width: raw.width, height: raw.height },
            event_kind::FONT_CHANGED => Event::FontChanged,
            event_kind::COMPOSITOR_CHANGED => Event::CompositorChanged { epoch: raw.epoch },
            event_kind::OVERFLOW => Event::Overflow { lost: raw.lost },
            more::SCROLL_FINE => Event::ScrollFine { dx: raw.scroll_x, dy: raw.scroll_y, phase: Phase::of(raw.button) },
            more::MAGNIFY => Event::Magnify { x: raw.x, y: raw.y, change: raw.scroll_y as f32 / 1e6, phase: Phase::of(raw.button) },
            more::ROTATE => Event::Rotate { x: raw.x, y: raw.y, degrees: raw.scroll_y as f32 / 1e3, phase: Phase::of(raw.button) },
            more::MARKED => Event::Marked { selected: (raw.x.max(0) as usize, raw.y.max(0) as usize), text },
            more::MARKED_PART => Event::MarkedPart { text },
            more::SCALE => Event::ScaleChanged { scale: raw.width },
            more::APPEARANCE => Event::AppearanceChanged { dark: raw.pressed != 0 },
            more::FULL_SCREEN => Event::FullScreen { full: raw.pressed != 0 },
            more::OPEN => Event::Open { path: raw.text().to_vec(), whole: raw.flags & 1 == 0 },
            more::OPEN_ADDRESS => Event::OpenAddress { address: text, whole: raw.flags & 1 == 0 },
            more::READ => Event::TreeRead,
            more::ACT => Event::Act { key: text, act: match raw.button {
                act::INCREMENT => Act::Increment,
                act::DECREMENT => Act::Decrement,
                act::FOCUS => Act::Focus,
                _ => Act::Press,
            } },
            more::MENU => Event::Menu { action: raw.button as u16 },
            kind => Event::Unknown { kind },
        }
    }
}

impl Event {
    /// A key press as libbui's widgets and shortcut matching take it: the logical key from
    /// the Linux key code, the modifiers, and the text the compositor attached; absent for
    /// other events and for a bare modifier key. Match shortcuts on the result with
    /// `libbui::shortcut::Shortcut::matches` rather than on key codes.
    pub fn key_input(&self) -> Option<libbui::KeyInput<'_>> {
        use libbui::Key;
        let Event::KeyPress { keycode, modifiers, text, .. } = self else { return None };
        let pad = pad_types(*keycode).map(|types| libbui::Pad { types, num_lock: !text.is_empty() });
        // A key whose text is some other text than its own types that: with Option, the space bar has
        // the space that does not break.
        let typed = !text.is_empty() && text != " " && !text.starts_with(char::is_control);
        let key = match *keycode {
            _ if typed => Key::Char,
            keys::ESC => Key::Escape,
            keys::BACKSPACE => Key::Backspace,
            keys::TAB => Key::Tab,
            keys::ENTER | 96 => Key::Enter,
            57 => Key::Space,
            keys::HOME => Key::Home,
            keys::UP => Key::Up,
            keys::PAGE_UP => Key::PageUp,
            keys::LEFT => Key::Left,
            keys::RIGHT => Key::Right,
            keys::END => Key::End,
            keys::DOWN => Key::Down,
            keys::PAGE_DOWN => Key::PageDown,
            keys::INSERT => Key::Insert,
            keys::DELETE => Key::Delete,
            code @ 59..=68 => Key::F((code - 58) as u8),
            code @ 87..=88 => Key::F((code - 76) as u8),
            // The number pad, where the compositor gave its key no text: the arrows, and what is with them.
            code @ (71..=83) if text.is_empty() => match code {
                71 => Key::Home,
                72 => Key::Up,
                73 => Key::PageUp,
                75 => Key::Left,
                77 => Key::Right,
                79 => Key::End,
                80 => Key::Down,
                81 => Key::PageDown,
                82 => Key::Insert,
                83 => Key::Delete,
                _ => Key::Char,
            },
            // Shift, Control, Option and Command themselves.
            29 | 42 | 54 | 56 | 97 | 100 | 125 | 126 => return None,
            _ => Key::Char,
        };
        let text = match key {
            Key::Char | Key::Space => text.as_str(),
            _ => "",
        };
        Some(libbui::KeyInput { key, text, pad, ..libbui::KeyInput::new(key) }.with_modifiers(
            modifiers.shift,
            modifiers.ctrl,
            modifiers.alt,
            modifiers.logo,
        ))
    }
}

impl Event {
    /// Command (or Control) W, close the window, or Q, quit the app: what an app without
    /// menus of its own does with them is close.
    pub fn window_action(&self) -> Option<libbui::shortcut::WindowAction> {
        self.key_input().as_ref().and_then(libbui::shortcut::window_action)
    }

    /// This event, with Command W or Q turned into a close request: for an app whose one
    /// window closing ends it.
    pub fn shortcuts_as_close(self) -> Event {
        if self.window_action().is_some() { Event::CloseRequested } else { self }
    }
}

/// What a key of the number pad has on it, `\r` for Enter.
fn pad_types(keycode: u32) -> Option<char> {
    Some(match keycode {
        55 => '*',
        71..=83 => char::from(b"789-456+1230."[keycode as usize - 71]),
        96 => '\r',
        98 => '/',
        117 => '=',
        121 => ',',
        _ => return None,
    })
}

impl Delivered {
    /// `Event::key_input`, and whether Num Lock was on for a key of the number pad.
    pub fn key_input(&self) -> Option<libbui::KeyInput<'_>> {
        let mut input = self.event.key_input()?;
        if let Some(pad) = &mut input.pad { pad.num_lock = self.num_lock; }
        Some(input)
    }

    pub fn from_raw(raw: &WindowEvent) -> Self {
        Delivered { serial: raw.serial, time_ns: raw.time_ns, clicks: raw.clicks,
            modifiers: Modifiers::from_bits(raw.modifiers),
            num_lock: raw.flags & abi::EVENT_NUM_LOCK != 0, event: Event::from_raw(raw) }
    }
}
