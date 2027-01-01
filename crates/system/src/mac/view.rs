//! AppKit's side of a window: the view that its picture is in, which is also the window's delegate, and
//! what it is told. Everything becomes an event in the window's queue.
//!
//! Most calls only note the event. Where AppKit waits for an answer, or keeps the thread until the user
//! lets go, the program gets a turn at once: to draw a new size, and to say what a drop would do.

use core::cell::{Cell, RefCell};
use core::ffi::c_void;
use std::sync::OnceLock;

use super::objc::{pool, string, text, to_array, ClassBuilder, Id, NsRange, Own, Point, Rect, Sel, Size, NIL};
use super::window::{event, seen, with_app, with_view};
use super::{desktop, drag, keys, menu, turns};
use crate::shared::more;
use crate::window_abi::{button, cursor_shape, event_kind as kind, modifier, WindowEvent, EVENT_NUM_LOCK, EVENT_REPEAT};

#[link(name = "AppKit", kind = "framework")]
#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: *const c_void;
    fn CGColorSpaceCreateWithName(name: *const c_void) -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
}

/// What a key made the input context say, while it is asked.
#[derive(Default)]
struct Keying {
    inserted: Option<String>,
    marked: bool,
}
thread_local! {
    static KEYING: RefCell<Option<Keying>> = const { RefCell::new(None) };
    /// The last press or drag of the pointer, which a drag begins with.
    static POINTING: RefCell<Option<Own>> = const { RefCell::new(None) };
    static POINTER_HIDDEN: Cell<bool> = const { Cell::new(false) };
}
pub(super) fn pointing() -> Option<Own> {
    POINTING.with_borrow(Clone::clone)
}

// ── Layer, size, and screen ──────────────────────────────────────────────────────────────────────

pub(super) fn prepare_layer(layer: Id, width: u32, height: u32, scale: u32) {
    const BGRA8_UNORM: usize = 80;
    msg![layer, "setPixelFormat:", BGRA8_UNORM];
    // The frames are copied into its pictures, not drawn.
    msg![layer, "setFramebufferOnly:", false];
    msg![layer, "setOpaque:", true];
    msg![layer, "setContentsScale:", f64::from(scale)];
    // A frame of another size than the window's stays at the top left, and is not stretched.
    msg![layer, "setContentsGravity:", string("topLeft")];
    // SAFETY: a new color space, which the layer keeps for itself.
    unsafe {
        let space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        msg![layer, "setColorspace:", space];
        CGColorSpaceRelease(space);
    }
    size_layer(layer, width, height);
}

pub(super) fn size_layer(layer: Id, width: u32, height: u32) {
    let size = Size { width: width.into(), height: height.into() };
    if msg![layer, "drawableSize"; Size] != size {
        msg![layer, "setDrawableSize:", size];
    }
}

/// The view's size in device pixels.
pub(super) fn pixels(view: Id, scale: u32) -> (u32, u32) {
    let size = msg![view, "bounds"; Rect].size;
    let whole = |v: f64| (v * f64::from(scale)).round().max(1.0) as u32;
    (whole(size.width), whole(size.height))
}

/// The scale and the size of the screen that the view's window is on.
fn screen(view: Id) -> Option<(u32, u32, u32)> {
    let window = msg![view, "window"; Id];
    let screen = msg![window, "screen"; Id];
    if screen.is_null() {
        return None;
    }
    let scale = msg![window, "backingScaleFactor"; f64].round().clamp(1.0, 2.0);
    let size = msg![screen, "frame"; Rect].size;
    Some(((size.width * scale) as u32, (size.height * scale) as u32, scale as u32))
}

/// Surfaces that are made from now on are for this view's screen.
pub(super) fn use_screen(view: Id) {
    pool(|| {
        if let Some((width, height, scale)) = screen(view) {
            desktop::now_on(width, height, scale);
        }
    });
}

/// Compare the view with its window's state, and tell the program what changed.
pub(super) fn settle(view: Id) {
    let Some((_, _, scale)) = pool(|| screen(view)) else { return };
    let size = pixels(view, scale);
    let changed = with_view(view, |w| {
        let rescaled = core::mem::replace(&mut w.scale, scale) != scale;
        let changed = rescaled || (w.width, w.height) != size;
        if rescaled {
            w.push(WindowEvent { width: scale, ..event(more::kind::SCALE) });
        }
        if changed {
            w.push(WindowEvent { width: size.0, height: size.1, ..event(kind::RESIZE_REQUESTED) });
        }
        changed.then(|| w.layer.clone())
    }).flatten();
    let Some(layer) = changed else { return };
    msg![layer.id(), "setContentsScale:", f64::from(scale)];
    if !turns::on_appkit() {
        return;
    }
    // The new frame appears with the new size, in the same turn of AppKit.
    msg![layer.id(), "setPresentsWithTransaction:", true];
    with_view(view, |w| w.together = true);
    for _ in 0..4 {
        turns::to_program();
        if with_view(view, |w| w.shown == size).unwrap_or(true) {
            break;
        }
    }
    with_view(view, |w| w.together = false);
    msg![layer.id(), "setPresentsWithTransaction:", false];
}

/// A display link that calls the view's `tick:`.
pub(super) fn link(view: Id) -> Id {
    let link = msg![view, "displayLinkWithTarget:selector:", view, sel!("tick:"); Id];
    let main = msg![class!("NSRunLoop"), "mainRunLoop"; Id];
    msg![link, "addToRunLoop:forMode:", main, string("kCFRunLoopCommonModes")];
    link
}

extern "C" fn tick(view: Id, _: Sel, link: Id) {
    let nanos = |seconds: f64| (seconds * 1e9) as u64;
    let (next, period) = (nanos(msg![link, "targetTimestamp"; f64]), nanos(msg![link, "duration"; f64]));
    let now = super::ui_clock::real_now_ns();
    let idle = with_view(view, |w| {
        (w.tick, w.period) = (next, period);
        now.saturating_sub(w.frame_asked) > 250_000_000
    });
    if idle != Some(false) {
        msg![link, "setPaused:", true];
    }
}

// ── Events ───────────────────────────────────────────────────────────────────────────────────────

/// Hand an event of AppKit's on. A key that comes up while Command is down goes to the window too,
/// which AppKit leaves out.
pub(super) fn send(app: Id, event: Id) {
    const KEY_UP: usize = 11;
    const COMMAND: usize = 1 << 20;
    let key = msg![event, "type"; usize] == KEY_UP && msg![event, "modifierFlags"; usize] & COMMAND != 0;
    let to = if key { msg![app, "keyWindow"; Id] } else { NIL };
    msg![if to.is_null() { app } else { to }, "sendEvent:", event];
}

fn nanos(event: Id) -> u64 {
    (msg![event, "timestamp"; f64] * 1e9) as u64
}
fn flags(event: Id) -> usize {
    msg![event, "modifierFlags"; usize]
}

/// Where the pointer is in the view, in device pixels.
fn place(view: Id, at: Point) -> (i32, i32) {
    let at = msg![view, "convertPoint:fromView:", at, NIL; Point];
    let scale = with_view(view, |w| w.scale).unwrap_or(1);
    ((at.x * f64::from(scale)).floor() as i32, (at.y * f64::from(scale)).floor() as i32)
}

fn pointer(view: Id, from: Id, kind: u16) -> WindowEvent {
    let (x, y) = place(view, msg![from, "locationInWindow"; Point]);
    WindowEvent { x, y, time_ns: nanos(from), modifiers: keys::modifiers(flags(from)), ..event(kind) }
}
fn push(view: Id, event: WindowEvent) {
    with_view(view, |w| w.push(event));
}

extern "C" fn mouse_moved(view: Id, _: Sel, from: Id) {
    push(view, pointer(view, from, kind::POINTER_MOVE));
}
extern "C" fn mouse_dragged(view: Id, _: Sel, from: Id) {
    POINTING.set(Own::share(from));
    push(view, pointer(view, from, kind::POINTER_MOVE));
}
extern "C" fn mouse_entered(view: Id, _: Sel, from: Id) {
    push(view, pointer(view, from, kind::POINTER_ENTER));
}
extern "C" fn mouse_exited(view: Id, _: Sel, from: Id) {
    hide_pointer(false);
    push(view, pointer(view, from, kind::POINTER_LEAVE));
}
fn press(view: Id, from: Id, button: u32, pressed: bool) {
    if pressed {
        POINTING.set(Own::share(from));
    }
    let clicks = if pressed { msg![from, "clickCount"; isize].max(1) as u32 } else { 0 };
    push(view, WindowEvent { button, pressed: pressed.into(), clicks, ..pointer(view, from, kind::POINTER_BUTTON) });
}
extern "C" fn mouse_down(view: Id, _: Sel, from: Id) {
    press(view, from, button::LEFT, true);
}
extern "C" fn mouse_up(view: Id, _: Sel, from: Id) {
    press(view, from, button::LEFT, false);
}
extern "C" fn right_down(view: Id, _: Sel, from: Id) {
    press(view, from, button::RIGHT, true);
}
extern "C" fn right_up(view: Id, _: Sel, from: Id) {
    press(view, from, button::RIGHT, false);
}
extern "C" fn other_down(view: Id, _: Sel, from: Id) {
    other(view, from, true);
}
extern "C" fn other_up(view: Id, _: Sel, from: Id) {
    other(view, from, false);
}
fn other(view: Id, from: Id, pressed: bool) {
    // The third button is the middle one, and the next are Linux's side buttons.
    let number = msg![from, "buttonNumber"; isize].clamp(2, 7) as u32;
    press(view, from, button::LEFT + number, pressed);
}

/// Device pixels of a touchpad's movement that are one step of a wheel, per unit of scale: what the
/// widgets scroll by for a step.
const STEP: f64 = 40.0;

extern "C" fn scroll(view: Id, _: Sel, from: Id) {
    let (dx, dy) = (msg![from, "scrollingDeltaX"; f64], msg![from, "scrollingDeltaY"; f64]);
    let scrolled = pointer(view, from, kind::SCROLL);
    let precise = msg![from, "hasPreciseScrollingDeltas"; bool];
    let (phase, momentum) = (msg![from, "phase"; usize], msg![from, "momentumPhase"; usize]);
    with_view(view, |w| {
        if precise && w.fine {
            let part = |d: f64| (d * 64.0 * f64::from(w.scale)).round() as i32;
            let (scroll_x, scroll_y) = (-part(dx), part(dy));
            let button = phase_of(phase, momentum);
            if (scroll_x, scroll_y) != (0, 0) || matches!(button, more::phase::ENDED | more::phase::MOMENTUM_ENDED) {
                w.push(WindowEvent { kind: more::kind::SCROLL_FINE, scroll_x, scroll_y, button, ..scrolled });
            }
            return;
        }
        let steps = if precise {
            if phase & PHASE_BEGAN != 0 {
                w.owed = (0.0, 0.0);
            }
            w.owed = (w.owed.0 + dx, w.owed.1 + dy);
            let whole = ((w.owed.0 / STEP).trunc(), (w.owed.1 / STEP).trunc());
            w.owed = (w.owed.0 - whole.0 * STEP, w.owed.1 - whole.1 * STEP);
            whole
        } else {
            // A wheel that turns slowly tells parts of a line, and a step is at least one.
            let step = |d: f64| if d == 0.0 { 0.0 } else { d.signum() * d.abs().round().max(1.0) };
            (step(dx), step(dy))
        };
        let (scroll_x, scroll_y) = (-steps.0 as i32, steps.1 as i32);
        if (scroll_x, scroll_y) != (0, 0) {
            w.push(WindowEvent { scroll_x, scroll_y, ..scrolled });
        }
    });
}

const PHASE_BEGAN: usize = 1;
fn phase_of(phase: usize, momentum: usize) -> u32 {
    const ENDED: usize = 8 | 16;
    match (phase, momentum) {
        (0, 0) => more::phase::NONE,
        (0, m) if m & ENDED != 0 => more::phase::MOMENTUM_ENDED,
        (0, _) => more::phase::MOMENTUM,
        (p, _) if p & PHASE_BEGAN != 0 => more::phase::BEGAN,
        (p, _) if p & ENDED != 0 => more::phase::ENDED,
        _ => more::phase::CHANGED,
    }
}

extern "C" fn magnify(view: Id, _: Sel, from: Id) {
    let by = (msg![from, "magnification"; f64] * 1e6) as i32;
    push(view, WindowEvent { scroll_y: by, button: phase_of(msg![from, "phase"; usize], 0), ..pointer(view, from, more::kind::MAGNIFY) });
}
extern "C" fn rotate(view: Id, _: Sel, from: Id) {
    let by = (msg![from, "rotation"; f32] * 1e3) as i32;
    push(view, WindowEvent { scroll_y: by, button: phase_of(msg![from, "phase"; usize], 0), ..pointer(view, from, more::kind::ROTATE) });
}

// ── Keys and text ────────────────────────────────────────────────────────────────────────────────

fn key(from: Id, kind: u16) -> WindowEvent {
    const PAD: usize = 1 << 21;
    let flags = flags(from);
    let num_lock = if flags & PAD != 0 { EVENT_NUM_LOCK } else { 0 };
    WindowEvent { time_ns: nanos(from), modifiers: keys::modifiers(flags), keycode: keys::code(msg![from, "keyCode"; u16]), flags: num_lock, ..event(kind) }
}

/// A key went down, and typed `text`. The text comes again in an event of its own, with the number of
/// the key's, as Breenix's compositor sends it.
fn pressed(view: Id, from: Id, text: &str) {
    let mut press = key(from, kind::KEY_PRESS);
    if msg![from, "isARepeat"; bool] {
        press.flags |= EVENT_REPEAT;
    }
    press.set_text(text);
    push(view, press);
    let types = press.modifiers & (modifier::CTRL | modifier::SUPER) == 0 && !text.is_empty() && !text.starts_with(char::is_control);
    if types && press.flags & EVENT_REPEAT == 0 {
        let mut again = event(kind::TEXT);
        again.serial = crate::input::abi::derived_serial(press.serial, 1).unwrap_or(again.serial);
        again.set_text(text);
        push(view, again);
    }
}

/// Text that no key typed: an input method's, or one from the system's list of characters.
fn inserted(view: Id, text: &str) {
    let mut rest = text;
    while !rest.is_empty() {
        let mut part = event(kind::TEXT);
        part.set_text(rest);
        rest = &rest[part.text_len as usize..];
        push(view, part);
    }
}

extern "C" fn key_down(view: Id, _: Sel, from: Id) {
    let characters = text(msg![from, "characters"; Id]);
    let chord = flags(from) & (1 << 18 | 1 << 20) != 0;
    if chord {
        return pressed(view, from, &characters);
    }
    let code = keys::code(msg![from, "keyCode"; u16]);
    let composing = with_view(view, |w| !w.marked.is_empty()).unwrap_or(false);
    KEYING.set(Some(Keying::default()));
    msg![view, "interpretKeyEvents:", to_array(&[from])];
    let said = KEYING.take().unwrap_or_default();
    match said.inserted {
        // What a composition ends in is no key's own text.
        Some(text) if composing || text.len() > crate::window_abi::limits::EVENT_TEXT => inserted(view, &text),
        Some(text) => pressed(view, from, &text),
        None if said.marked || composing => {}
        None => pressed(view, from, &keys::typed(code, &characters)),
    }
}
extern "C" fn key_up(view: Id, _: Sel, from: Id) {
    push(view, key(from, kind::KEY_RELEASE));
}
extern "C" fn flags_changed(view: Id, _: Sel, from: Id) {
    let change = key(from, kind::KEY_PRESS);
    if let Some(bit) = keys::modifier(change.keycode) {
        push(view, if flags(from) & bit != 0 { change } else { WindowEvent { kind: kind::KEY_RELEASE, ..change } });
    }
}

/// A chord with Command: the program's own first, except what every Mac program leaves to the menus.
extern "C" fn key_equivalent(view: Id, _: Sel, from: Id) -> bool {
    const KEY_DOWN: usize = 10;
    let (control, option, command) = (1 << 18, 1 << 19, 1 << 20);
    let held = flags(from) & (control | option | command);
    let key = text(msg![from, "charactersIgnoringModifiers"; Id]);
    let system = match key.to_lowercase().as_str() {
        "h" => held == command || held == command | option,
        "m" | "`" | "~" => held & command != 0,
        "f" => held == command | control,
        _ => false,
    };
    if msg![from, "type"; usize] != KEY_DOWN || held & command == 0 || system || !focused(view) {
        return false;
    }
    pressed(view, from, &key);
    true
}
fn focused(view: Id) -> bool {
    msg![msg![view, "window"; Id], "firstResponder"; Id] == view
}

/// Press a key for the user, who chose it in a menu.
pub(super) fn strike(view: Id, letter: char, code: u32, modifiers: u32) {
    let mut press = WindowEvent { modifiers, keycode: code, ..event(kind::KEY_PRESS) };
    press.set_text(letter.encode_utf8(&mut [0; 4]));
    push(view, press);
    push(view, WindowEvent { modifiers, keycode: code, ..event(kind::KEY_RELEASE) });
}

/// The text of an `NSString` or an `NSAttributedString`.
fn plain(object: Id) -> String {
    let attributed = msg![object, "isKindOfClass:", class!("NSAttributedString"); bool];
    text(if attributed { msg![object, "string"; Id] } else { object })
}

extern "C" fn insert_text(view: Id, _: Sel, what: Id, _: NsRange) {
    let text = plain(what);
    settle_marked(view, String::new(), (0, 0));
    let keyed = KEYING.with_borrow_mut(|keying| keying.as_mut().map(|k| k.inserted.get_or_insert_default().push_str(&text)));
    if keyed.is_none() {
        inserted(view, &text);
    }
}
extern "C" fn set_marked(view: Id, _: Sel, what: Id, selected: NsRange, _: NsRange) {
    let text = plain(what);
    // AppKit counts in UTF-16, and the event in bytes.
    let byte = |unit: usize| {
        let mut units = 0;
        text.char_indices().find(|(_, c)| { let here = units >= unit; units += c.len_utf16(); here }).map_or(text.len(), |(i, _)| i)
    };
    let range = (byte(selected.location), byte(selected.location.saturating_add(selected.length)));
    KEYING.with_borrow_mut(|keying| if let Some(k) = keying { k.marked = true });
    settle_marked(view, text, range);
}
fn settle_marked(view: Id, text: String, (from, to): (usize, usize)) {
    with_view(view, |w| {
        if w.marked != text {
            let mut marked = WindowEvent { x: from as i32, y: to as i32, ..event(more::kind::MARKED) };
            marked.set_text(&text);
            w.push(marked);
            w.marked = text;
        }
    });
}
extern "C" fn unmark(view: Id, _: Sel) {
    settle_marked(view, String::new(), (0, 0));
}
const NOWHERE: NsRange = NsRange { location: isize::MAX as usize, length: 0 };
extern "C" fn selected_range(_: Id, _: Sel) -> NsRange {
    NsRange::default()
}
extern "C" fn marked_range(view: Id, _: Sel) -> NsRange {
    let length = with_view(view, |w| w.marked.encode_utf16().count()).unwrap_or(0);
    if length == 0 { NOWHERE } else { NsRange { location: 0, length } }
}
extern "C" fn has_marked(view: Id, _: Sel) -> bool {
    with_view(view, |w| !w.marked.is_empty()).unwrap_or(false)
}
extern "C" fn attributed_substring(_: Id, _: Sel, _: NsRange, _: *mut NsRange) -> Id {
    NIL
}
extern "C" fn attributes(_: Id, _: Sel) -> Id {
    msg![class!("NSArray"), "array"; Id]
}
/// Where an input method opens its list: at the caret, or at the window's lower left.
extern "C" fn first_rect(view: Id, _: Sel, _: NsRange, _: *mut NsRange) -> Rect {
    let bounds = msg![view, "bounds"; Rect];
    let at = with_view(view, |w| {
        let (c, s) = (w.caret, f64::from(w.scale));
        (!c.is_empty()).then(|| Rect::new(f64::from(c.x) / s, f64::from(c.y) / s, f64::from(c.w) / s, f64::from(c.h) / s))
    }).flatten();
    let at = at.unwrap_or(Rect::new(8.0, bounds.size.height - 24.0, 1.0, 16.0));
    let at = msg![view, "convertRect:toView:", at, NIL; Rect];
    msg![msg![view, "window"; Id], "convertRectToScreen:", at; Rect]
}
extern "C" fn character_index(_: Id, _: Sel, _: Point) -> usize {
    NOWHERE.location
}
extern "C" fn do_command(_: Id, _: Sel, _: Sel) {}

// ── The pointer's shape ──────────────────────────────────────────────────────────────────────────

pub(super) fn set_cursor(view: Id, shape: u32) {
    if with_view(view, |w| core::mem::replace(&mut w.cursor, shape) != shape) == Some(true) {
        msg![msg![view, "window"; Id], "invalidateCursorRectsForView:", view];
        hide_pointer(shape == cursor_shape::HIDDEN);
    }
}
fn hide_pointer(hidden: bool) {
    // AppKit counts these calls, so that each needs its other.
    if POINTER_HIDDEN.replace(hidden) != hidden {
        if hidden { msg![class!("NSCursor"), "hide"] } else { msg![class!("NSCursor"), "unhide"] }
    }
}
extern "C" fn cursor_rects(view: Id, _: Sel) {
    let cursors = class!("NSCursor");
    let diagonal = |position: usize| {
        // macOS 15 and later have the ones for a window's corners.
        const ALL_DIRECTIONS: usize = 3;
        let known = msg![cursors, "respondsToSelector:", sel!("frameResizeCursorFromPosition:inDirections:"); bool];
        if known { msg![cursors, "frameResizeCursorFromPosition:inDirections:", position, ALL_DIRECTIONS; Id] } else { msg![cursors, "arrowCursor"; Id] }
    };
    const TOP_LEFT: usize = 1 | 2;
    const TOP_RIGHT: usize = 1 | 8;
    let cursor = match with_view(view, |w| w.cursor).unwrap_or(0) {
        cursor_shape::TEXT => msg![cursors, "IBeamCursor"; Id],
        cursor_shape::HAND => msg![cursors, "pointingHandCursor"; Id],
        cursor_shape::RESIZE_EW => msg![cursors, "resizeLeftRightCursor"; Id],
        cursor_shape::RESIZE_NS => msg![cursors, "resizeUpDownCursor"; Id],
        cursor_shape::RESIZE_NWSE => diagonal(TOP_LEFT),
        cursor_shape::RESIZE_NESW => diagonal(TOP_RIGHT),
        _ => msg![cursors, "arrowCursor"; Id],
    };
    msg![view, "addCursorRect:cursor:", msg![view, "bounds"; Rect], cursor];
}

// ── The window's delegate ────────────────────────────────────────────────────────────────────────

extern "C" fn should_close(view: Id, _: Sel, _: Id) -> bool {
    // The program closes it, when it has asked the user what it must.
    push(view, event(kind::CLOSE_REQUESTED));
    false
}
extern "C" fn did_resize(view: Id, _: Sel, _: Id) {
    settle(view);
}
extern "C" fn did_change_screen(view: Id, _: Sel, _: Id) {
    use_screen(view);
    settle(view);
}
extern "C" fn backing_changed(view: Id, _: Sel) {
    settle(view);
}
extern "C" fn became_key(view: Id, _: Sel, _: Id) {
    use_screen(view);
    with_view(view, |w| {
        w.focused = true;
        w.push(event(kind::FOCUS_GAINED));
    });
}
extern "C" fn resigned_key(view: Id, _: Sel, _: Id) {
    with_view(view, |w| {
        w.focused = false;
        w.push(event(kind::FOCUS_LOST));
    });
}
extern "C" fn minimized(view: Id, _: Sel, _: Id) {
    with_view(view, |w| w.minimized = true);
}
extern "C" fn deminimized(view: Id, _: Sel, _: Id) {
    with_view(view, |w| w.minimized = false);
    seen(view);
}
extern "C" fn occlusion(view: Id, _: Sel, _: Id) {
    const VISIBLE: usize = 1 << 1;
    let shows = msg![msg![view, "window"; Id], "occlusionState"; usize] & VISIBLE != 0;
    with_view(view, |w| w.covered = !shows);
    if shows {
        seen(view);
    }
}
extern "C" fn entered_full(view: Id, _: Sel, _: Id) {
    push(view, WindowEvent { pressed: 1, ..event(more::kind::FULL_SCREEN) });
}
extern "C" fn left_full(view: Id, _: Sel, _: Id) {
    push(view, event(more::kind::FULL_SCREEN));
}
extern "C" fn appearance(view: Id, _: Sel) {
    push(view, WindowEvent { pressed: desktop::dark().into(), ..event(more::kind::APPEARANCE) });
}

// ── Drags ────────────────────────────────────────────────────────────────────────────────────────

/// What AppKit asks about a drag over the view: which operation a drop here would be.
extern "C" fn drag_over(view: Id, _: Sel, info: Id) -> usize {
    let board = msg![info, "draggingPasteboard"; Id];
    let Some(kind_name) = drag::kind(board) else { return 0 };
    let (x, y) = place(view, msg![info, "draggingLocation"; Point]);
    let held = keys::modifiers(msg![class!("NSEvent"), "modifierFlags"; usize]);
    let mut over = WindowEvent { x, y, modifiers: held, ..event(kind::DRAG_OVER) };
    over.set_text(&kind_name);
    drag::hover(view, board);
    push(view, over);
    if turns::on_appkit() {
        turns::to_program();
    }
    drag::answered()
}
extern "C" fn drag_left(view: Id, _: Sel, _: Id) {
    drag::leave();
    push(view, event(kind::DRAG_LEAVE));
}
extern "C" fn drag_drop(view: Id, _: Sel, info: Id) -> bool {
    if drag::answered() == 0 {
        return false;
    }
    let (x, y) = place(view, msg![info, "draggingLocation"; Point]);
    let held = keys::modifiers(msg![class!("NSEvent"), "modifierFlags"; usize]);
    push(view, WindowEvent { x, y, modifiers: held, ..event(kind::DRAG_DROP) });
    // The program reads the data now, while the other program still offers it.
    if turns::on_appkit() {
        turns::to_program();
    }
    true
}
extern "C" fn drag_operations(_: Id, _: Sel, _: Id, _: isize) -> usize {
    const COPY_OR_MOVE: usize = 1 | 16;
    COPY_OR_MOVE
}
extern "C" fn drag_ended(view: Id, _: Sel, _: Id, _: Point, _: usize) {
    drag::leave();
    push(view, event(kind::DRAG_ENDED));
}

// ── The classes ──────────────────────────────────────────────────────────────────────────────────

extern "C" fn yes(_: Id, _: Sel) -> bool {
    true
}
extern "C" fn no(_: Id, _: Sel) -> bool {
    false
}

/// Add methods to a class: each a selector, its types as the runtime writes them, and a function that
/// takes those types after the object and the selector.
macro_rules! methods {
    ($class:expr; $($name:literal $types:literal $function:expr;)*) => {{
        let mut class = $class;
        $(
            // SAFETY: the function has the types named beside it, which are the ones of Apple's header.
            class = unsafe {
                class.method(sel!($name), core::mem::transmute::<*const (), unsafe extern "C" fn()>($function as *const ()), $types)
            };
        )*
        class
    }};
}
pub(super) use methods;

/// The view's class.
pub(super) fn class() -> Id {
    static CLASS: OnceLock<usize> = OnceLock::new();
    *CLASS.get_or_init(|| {
        let class = ClassBuilder::new(c"BreenGLView", class!("NSView"))
            .protocol(c"NSTextInputClient").protocol(c"NSWindowDelegate").protocol(c"NSDraggingSource").protocol(c"NSDraggingDestination");
        let class = methods![class;
            "isFlipped" c"B@:" yes;
            "isOpaque" c"B@:" yes;
            "acceptsFirstResponder" c"B@:" yes;
            "wantsUpdateLayer" c"B@:" yes;
            "mouseDownCanMoveWindow" c"B@:" no;
            "tick:" c"v@:@" tick;
            "mouseMoved:" c"v@:@" mouse_moved;
            "mouseDragged:" c"v@:@" mouse_dragged;
            "rightMouseDragged:" c"v@:@" mouse_moved;
            "otherMouseDragged:" c"v@:@" mouse_moved;
            "mouseEntered:" c"v@:@" mouse_entered;
            "mouseExited:" c"v@:@" mouse_exited;
            "mouseDown:" c"v@:@" mouse_down;
            "mouseUp:" c"v@:@" mouse_up;
            "rightMouseDown:" c"v@:@" right_down;
            "rightMouseUp:" c"v@:@" right_up;
            "otherMouseDown:" c"v@:@" other_down;
            "otherMouseUp:" c"v@:@" other_up;
            "scrollWheel:" c"v@:@" scroll;
            "magnifyWithEvent:" c"v@:@" magnify;
            "rotateWithEvent:" c"v@:@" rotate;
            "keyDown:" c"v@:@" key_down;
            "keyUp:" c"v@:@" key_up;
            "flagsChanged:" c"v@:@" flags_changed;
            "performKeyEquivalent:" c"B@:@" key_equivalent;
            "insertText:replacementRange:" c"v@:@{_NSRange=QQ}" insert_text;
            "setMarkedText:selectedRange:replacementRange:" c"v@:@{_NSRange=QQ}{_NSRange=QQ}" set_marked;
            "unmarkText" c"v@:" unmark;
            "selectedRange" c"{_NSRange=QQ}@:" selected_range;
            "markedRange" c"{_NSRange=QQ}@:" marked_range;
            "hasMarkedText" c"B@:" has_marked;
            "attributedSubstringForProposedRange:actualRange:" c"@@:{_NSRange=QQ}^{_NSRange=QQ}" attributed_substring;
            "validAttributesForMarkedText" c"@@:" attributes;
            "firstRectForCharacterRange:actualRange:" c"{CGRect={CGPoint=dd}{CGSize=dd}}@:{_NSRange=QQ}^{_NSRange=QQ}" first_rect;
            "characterIndexForPoint:" c"Q@:{CGPoint=dd}" character_index;
            "doCommandBySelector:" c"v@::" do_command;
            "resetCursorRects" c"v@:" cursor_rects;
            "viewDidChangeBackingProperties" c"v@:" backing_changed;
            "viewDidChangeEffectiveAppearance" c"v@:" appearance;
            "windowShouldClose:" c"B@:@" should_close;
            "windowDidResize:" c"v@:@" did_resize;
            "windowDidChangeScreen:" c"v@:@" did_change_screen;
            "windowDidBecomeKey:" c"v@:@" became_key;
            "windowDidResignKey:" c"v@:@" resigned_key;
            "windowDidMiniaturize:" c"v@:@" minimized;
            "windowDidDeminiaturize:" c"v@:@" deminimized;
            "windowDidChangeOcclusionState:" c"v@:@" occlusion;
            "windowDidEnterFullScreen:" c"v@:@" entered_full;
            "windowDidExitFullScreen:" c"v@:@" left_full;
            "draggingEntered:" c"Q@:@" drag_over;
            "draggingUpdated:" c"Q@:@" drag_over;
            "draggingExited:" c"v@:@" drag_left;
            "performDragOperation:" c"B@:@" drag_drop;
            "draggingSession:sourceOperationMaskForDraggingContext:" c"Q@:@q" drag_operations;
            "draggingSession:endedAtPoint:operation:" c"v@:@{CGPoint=dd}Q" drag_ended;
        ];
        menu::actions(class).register() as usize
    }) as Id
}

/// What a new view hears of: the pointer wherever it is in the window, and drags.
pub(super) fn take_input(view: Id) {
    const ENTER_MOVE_ALWAYS_IN_VISIBLE: usize = 0x01 | 0x02 | 0x80 | 0x200;
    let area = msg![class!("NSTrackingArea"), "alloc"; Id];
    let area = msg![area, "initWithRect:options:owner:userInfo:", Rect::default(), ENTER_MOVE_ALWAYS_IN_VISIBLE, view, NIL; Id];
    if let Some(area) = Own::given(area) {
        msg![view, "addTrackingArea:", area.id()];
    }
    msg![view, "registerForDraggedTypes:", drag::types()];
}

// ── The program's delegate ───────────────────────────────────────────────────────────────────────

extern "C" fn should_terminate(_: Id, _: Sel, app: Id) -> usize {
    // Command Q reaches the program as a key, and it ends by itself when it is ready.
    const CANCEL: usize = 0;
    let view = menu::front(app);
    if !view.is_null() {
        menu::quit(view);
    }
    CANCEL
}
extern "C" fn open_urls(_: Id, _: Sel, _: Id, urls: Id) {
    for url in super::objc::array(urls) {
        let path = text(msg![url, "path"; Id]);
        let mut rest = path.as_str();
        while !rest.is_empty() {
            let mut part = event(more::kind::OPEN);
            part.set_text(rest);
            rest = &rest[part.text_len as usize..];
            part.flags = (!rest.is_empty()).into();
            with_app(|app| match app.windows.first_mut() {
                Some(w) => w.push(part),
                None => app.files.push(part),
            });
        }
    }
}
extern "C" fn reopen(_: Id, _: Sel, _: Id, _: bool) -> bool {
    true
}

pub(super) fn delegate() -> Id {
    static DELEGATE: OnceLock<usize> = OnceLock::new();
    *DELEGATE.get_or_init(|| {
        let class = ClassBuilder::new(c"BreenGLDelegate", class!("NSObject")).protocol(c"NSApplicationDelegate");
        let class = methods![class;
            "applicationShouldTerminate:" c"Q@:@" should_terminate;
            "application:openURLs:" c"v@:@@" open_urls;
            "applicationShouldHandleReopen:hasVisibleWindows:" c"B@:@B" reopen;
            "applicationSupportsSecureRestorableState:" c"B@:@" reopen;
        ].register();
        msg![class, "new"; Id] as usize
    }) as Id
}
