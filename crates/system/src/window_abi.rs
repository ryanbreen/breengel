//! The words in which windows are spoken of: sizes in device pixels, rectangles, and events. Breenix's
//! kernel has the same names and fields (`docs/breengel.md`, sections 17 and 19).

/// A value that begins with zeros.
pub trait Plain: Copy + 'static {
    const ZERO: Self;
}

pub mod op {
    pub const EVENT_FD: u32 = 12;
}

pub mod limits {
    pub const MAX_DIMENSION: u32 = 8192;
    /// A title's bytes.
    pub const MAX_TITLE: usize = 64;
    pub const MAX_DAMAGE: usize = 16;
    /// An event's text, in bytes. Longer text comes in several events.
    pub const EVENT_TEXT: usize = 240;
}

/// A half-open rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
    pub const fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
}

/// A new window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Create {
    pub id: u64,
    /// The targets its frames are drawn into.
    pub buffer: [u64; 3],
    pub tree: u64,
    pub tree_kib: u32,
}

pub mod win_flags {
    pub const REGISTERED: u32 = 1 << 0;
    pub const VISIBLE: u32 = 1 << 1;
    pub const MINIMIZED: u32 = 1 << 2;
    pub const FOCUSED: u32 = 1 << 3;
    /// No pixel of it shows.
    pub const COVERED: u32 = 1 << 4;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WinInfo {
    pub id: u64,
    pub flags: u32,
    pub width: u32,
    pub height: u32,
}

/// The target for the next frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Acquire {
    pub buffer: u32,
    pub replay_full: u32,
    /// The commit whose picture it holds.
    pub base: u64,
    pub replay_count: u32,
    pub replay: [Rect; 16],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Commit {
    pub commit_id: u64,
    pub pixel_gen: u64,
}

/// What a frame was made from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    pub processed_serial: u64,
    pub epoch: u64,
    pub ui_time_ms: u64,
    pub layout_version: u64,
    pub real_clock_reads: u64,
    pub tree_serializations: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resize {
    pub buffer: [u64; 3],
}

pub mod event_kind {
    pub const KEY_PRESS: u16 = 1;
    pub const KEY_RELEASE: u16 = 2;
    pub const TEXT: u16 = 3;
    pub const POINTER_MOVE: u16 = 4;
    pub const POINTER_BUTTON: u16 = 5;
    pub const SCROLL: u16 = 6;
    pub const FOCUS_GAINED: u16 = 7;
    pub const FOCUS_LOST: u16 = 8;
    pub const CLOSE_REQUESTED: u16 = 9;
    pub const RESIZED: u16 = 10;
    pub const RESIZE_FAILED: u16 = 11;
    pub const FONT_CHANGED: u16 = 12;
    pub const COMPOSITOR_CHANGED: u16 = 13;
    pub const OVERFLOW: u16 = 14;
    pub const RESIZE_REQUESTED: u16 = 15;
    pub const POINTER_ENTER: u16 = 16;
    pub const POINTER_LEAVE: u16 = 17;
    pub const POINTER_CANCEL: u16 = 18;
    pub const DRAG_OVER: u16 = 19;
    pub const DRAG_LEAVE: u16 = 20;
    pub const DRAG_DROP: u16 = 21;
    pub const DRAG_ENDED: u16 = 22;
    pub const LAST: u16 = DRAG_ENDED;
}

pub const EVENT_REPEAT: u16 = 1 << 0;
pub const EVENT_NUM_LOCK: u16 = 1 << 1;

pub mod modifier {
    pub const SHIFT: u32 = 1 << 0;
    pub const CTRL: u32 = 1 << 1;
    pub const ALT: u32 = 1 << 2;
    /// Command.
    pub const SUPER: u32 = 1 << 3;
}

pub mod button {
    pub const LEFT: u32 = 0x110;
    pub const RIGHT: u32 = 0x111;
    pub const MIDDLE: u32 = 0x112;
}

pub mod cursor_shape {
    pub const ARROW: u32 = 0;
    pub const RESIZE_NS: u32 = 1;
    pub const RESIZE_EW: u32 = 2;
    pub const RESIZE_NWSE: u32 = 3;
    pub const RESIZE_NESW: u32 = 4;
    pub const HIDDEN: u32 = 5;
    pub const TEXT: u32 = 6;
    pub const HAND: u32 = 7;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowEvent {
    pub serial: u64,
    pub time_ns: u64,
    pub epoch: u64,
    pub kind: u16,
    pub flags: u16,
    pub modifiers: u32,
    pub keycode: u32,
    pub button: u32,
    pub x: i32,
    pub y: i32,
    pub scroll_x: i32,
    /// Positive up.
    pub scroll_y: i32,
    pub width: u32,
    pub height: u32,
    /// 1 when a button went down.
    pub pressed: u32,
    pub text_len: u32,
    pub lost: u32,
    /// A press's count: 2 for the second of a double click.
    pub clicks: u32,
    /// `limits::EVENT_TEXT` bytes. The number stands here itself: with the name, a compiler of 2025 stops
    /// at a closure that holds an event.
    pub text: [u8; 240],
}
impl Plain for WindowEvent {
    const ZERO: Self = Self {
        serial: 0,
        time_ns: 0,
        epoch: 0,
        kind: 0,
        flags: 0,
        modifiers: 0,
        keycode: 0,
        button: 0,
        x: 0,
        y: 0,
        scroll_x: 0,
        scroll_y: 0,
        width: 0,
        height: 0,
        pressed: 0,
        text_len: 0,
        lost: 0,
        clicks: 0,
        text: [0; limits::EVENT_TEXT],
    };
}
impl WindowEvent {
    pub const fn new(kind: u16) -> Self {
        let mut event = Self::ZERO;
        event.kind = kind;
        event
    }
    pub fn text(&self) -> &[u8] {
        &self.text[..(self.text_len as usize).min(self.text.len())]
    }
    /// As much of `text` as fits, cut between characters.
    pub fn set_text(&mut self, text: &str) {
        let end = (0..=text.len().min(self.text.len())).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0);
        self.text[..end].copy_from_slice(&text.as_bytes()[..end]);
        self.text_len = end as u32;
    }
}
impl Plain for Meta {
    const ZERO: Self = Self { processed_serial: 0, epoch: 0, ui_time_ms: 0, layout_version: 0, real_clock_reads: 0, tree_serializations: 0 };
}
impl Plain for WinInfo {
    const ZERO: Self = Self { id: 0, flags: 0, width: 0, height: 0 };
}
