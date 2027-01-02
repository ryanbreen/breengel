//! Events and window properties past those of Breenix's kernel interface. Every system names them
//! alike. Breenix's compositor does not send these events yet (`docs/backends.md`).

/// Kinds of events, from 64 on, where the kernel's own kinds do not reach.
pub mod kind {
    /// Scrolling as a touchpad gives it: `scroll_x` and `scroll_y` in 64ths of a device pixel, and the
    /// `phase` in `button`. It comes in place of `SCROLL` for a window that asked for it.
    pub const SCROLL_FINE: u16 = 64;
    /// Two fingers apart or together at `x`, `y`: `scroll_y` is the change of size in millionths, and
    /// the `phase` is in `button`.
    pub const MAGNIFY: u16 = 65;
    /// Two fingers turning at `x`, `y`: `scroll_y` is the turn in thousandths of a degree, left positive.
    pub const ROTATE: u16 = 66;
    /// Text that an input method has not settled: `text`, with the selected part from byte `x` to byte
    /// `y`. Empty text says that there is none any more. What is longer than an event holds begins in
    /// `MARKED_PART`s before this one, and the two places count from that beginning.
    pub const MARKED: u16 = 67;
    /// The window is on a screen with `width` device pixels to the logical unit. A `RESIZE_REQUESTED`
    /// with its size in the new pixels follows.
    pub const SCALE: u16 = 68;
    /// The system's appearance: `pressed` is 1 when it is dark.
    pub const APPEARANCE: u16 = 69;
    /// `pressed` is 1 when the window fills its screen now.
    pub const FULL_SCREEN: u16 = 70;
    /// The user opens a file with this program: its path in `text`. `flags` bit 0 says that the path
    /// goes on in the next event.
    pub const OPEN: u16 = 71;
    /// The user chose an item of the window's menus in the system's menu bar: its number in `button`.
    pub const MENU: u16 = 72;
    /// The system hands over an address that the program said it opens, such as a page's: in `text`, in
    /// parts as a path in `OPEN`.
    pub const OPEN_ADDRESS: u16 = 73;
    /// The beginning of a text that `MARKED` ends, or the next piece of it.
    pub const MARKED_PART: u16 = 74;
    /// From now on a program reads what the window shows (`window::show_tree`).
    pub const READ: u16 = 75;
    /// Somebody asks an element of `window::show_tree` for something, one of `act` in `button`: its key in `text`.
    pub const ACT: u16 = 76;
}

/// What an element can be asked for.
pub mod act {
    pub const PRESS: u32 = 1;
    pub const INCREMENT: u32 = 2;
    pub const DECREMENT: u32 = 3;
    /// To take the keyboard.
    pub const FOCUS: u32 = 4;
}

/// Something that a window shows, for a program that reads the screen, such as VoiceOver. The places are in
/// device pixels of the window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Element {
    /// Its own in the window, and the same in every frame. One of more than 240 bytes takes no `kind::ACT`.
    pub key: String,
    /// Where its parent is in the list, before it. `None` is the window.
    pub parent: Option<usize>,
    /// What it is, by `libbui`'s names.
    pub role: &'static str,
    pub name: String,
    pub value: Said,
    /// The least and the most that a number can be.
    pub range: Option<(f64, f64)>,
    pub bounds: crate::window::abi::Rect,
    /// The part of it that can be seen.
    pub shown: crate::window::abi::Rect,
    pub enabled: bool,
    pub focused: bool,
    pub selected: bool,
    pub expanded: Option<bool>,
    /// What is selected in a text, in bytes, or where the caret is.
    pub selection: Option<(usize, usize)>,
}

/// An element's value.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Said {
    #[default]
    Nothing,
    Text(String),
    /// Of a control that is on or off: 1 or 0, and 2 for neither. Of a heading: its level.
    Number(f64),
    /// A secret of so many characters.
    Secret(usize),
}

/// One of a window's menus, for a system that shows them in a bar of its own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuList {
    pub title: String,
    pub entries: Vec<MenuEntry>,
}

/// An item of a menu.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuEntry {
    /// What `kind::MENU` says when it is chosen. 0 is a line between two groups of items.
    pub id: u16,
    pub title: String,
    /// The key that does the same, as it is without Shift, with the keys that are held with it in
    /// `abi::modifier`'s bits.
    pub key: Option<char>,
    pub held: u32,
    pub enabled: bool,
    pub checked: bool,
}

/// Where a movement on a touchpad stands.
pub mod phase {
    /// A wheel, which has no beginning and no end.
    pub const NONE: u32 = 0;
    pub const BEGAN: u32 = 1;
    pub const CHANGED: u32 = 2;
    pub const ENDED: u32 = 3;
    /// The fingers are up, and the movement runs out.
    pub const MOMENTUM: u32 = 4;
    pub const MOMENTUM_ENDED: u32 = 5;
}
