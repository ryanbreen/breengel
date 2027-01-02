//! The app runner: a desktop app's window, event loop, and frames. An app says what an event
//! changed, how it draws, and what it reports; everything here is in logical units.
//!
//! ```rust,no_run
//! use breengel::app::{self, App, Ui, UiEvent};
//! use breengel::tree::{Flag, Node, Role, Tree};
//! use breengel::{Handled, Surface, Theme};
//!
//! #[derive(Default)]
//! struct Hello { size: (i32, i32) }
//!
//! impl App for Hello {
//!     fn event(&mut self, event: &UiEvent<'_>, ui: &mut Ui) -> Handled {
//!         match event {
//!             UiEvent::Layout => self.size = ui.size(),
//!             _ => return Handled::NoChange,
//!         }
//!         Handled::Redraw
//!     }
//!     fn draw(&mut self, fb: &mut Surface, theme: &Theme) { fb.clear(theme.panel_bg); }
//!     fn tree(&self) -> Tree {
//!         let bounds = [0, 0, self.size.0.into(), self.size.1.into()];
//!         Tree {
//!             root: Node {
//!                 key: "hello".into(), parent: Default::default(), role: Role::Window, name: "Hello".into(),
//!                 value: "".into(), bounds, clip: bounds, flags: vec![Flag::Enabled, Flag::Visible],
//!             },
//!             children: Vec::new(),
//!         }
//!     }
//! }
//!
//! fn main() -> Result<(), app::AppError> { app::run("Hello", (320, 200), &mut Hello::default()) }
//! ```

use core::fmt;
use std::os::unix::ffi::OsStrExt;
use std::time::{Duration, Instant};

use breengel_system::io::{poll_events::POLLIN, PollFd};
use breengel_system::{errno::Errno, error::Error, input::abi::{derived_source, source_order}};
use libbui::focus::FocusChain;
use libbui::input::PointerCapture;
use libbui::layout::logical;
use libbui::pointer::{Followed, Shape};
use libbui::shortcut::types_text;
use libbui::tree::Tree;
use libbui::widget::menu_bar::{Menu, MenuAction};
use libbui::{InputState, Key, KeyInput, Theme};
use libgfx::surface::Surface;
use libgfx::ttf_font::CachedFont;

use crate::event::{buttons, Act, Delivered, Event, Modifiers, Phase};
use crate::window::{Handled, Window};

/// What the runner tells an app. Positions are logical and window-local.
#[derive(Clone, Copy, Debug)]
pub enum UiEvent<'a> {
    /// Lay out at `ui.size()`: before the first frame, after a resize, after the user chose
    /// another font or size, and after a frame was lost.
    Layout,
    /// The pointer moved, or its left button changed. Outside the window it is at (-1, -1),
    /// where a press the desktop took away also ends, so no control acts on it.
    Pointer(InputState),
    /// The right button went down here.
    SecondaryPress { x: i32, y: i32 },
    /// The right button came up here, or the middle one changed, for an app that hands the whole
    /// mouse on. A press the desktop took away ends at (-1, -1), as the left button's does.
    OtherButton { button: u32, pressed: bool, x: i32, y: i32 },
    /// Wheel steps at `ui.pointer()`: `dy` > 0 scrolls up, `dx` > 0 right.
    Wheel { dx: i32, dy: i32 },
    /// A key, with the text it types. Typed text arrives here, once.
    Key(KeyInput<'a>),
    /// Tab or a press moved `ui.focus` to this stop.
    Focus(Option<usize>),
    /// The window got the keyboard, or lost it.
    WindowFocus(bool),
    /// A timer from `Ui::timer`; `missed` counts the further periods that passed.
    Timer { id: u64, missed: u64 },
    /// Time for the animation `Ui::set_animating` started, once per frame.
    Frame { elapsed_ms: u64 },
    /// `Ui::poll_every`'s interval passed, or a descriptor of `Ui::poll_on` is ready.
    Poll,
    /// Scrolling at `ui.pointer()` in logical units, for an app whose `fine_scroll` is true: `dy` > 0
    /// shows what is above, `dx` > 0 what is to the right. A wheel's step is `WHEEL_STEP` units.
    ScrollBy { dx: f32, dy: f32, phase: Phase },
    /// Two fingers on a touchpad: the size changes by the part `change`.
    Magnify { change: f32, phase: Phase },
    /// Two fingers on a touchpad: a turn in degrees, left positive.
    Rotate { degrees: f32, phase: Phase },
    /// What an input method shows at the caret (`Ui::set_caret`) and has not settled, with the part
    /// that it changes now, in bytes. Empty text says that there is none any more. Settled text comes
    /// as a key.
    Marked { text: &'a str, selected: (usize, usize) },
    /// The window fills its screen now, or does no longer.
    FullScreen(bool),
    /// The user opens this file with the app.
    Open(&'a std::path::Path),
    /// The user opens this address with the app, which its bundle names the beginning of (`--schemes`).
    OpenAddress(&'a str),
    /// The user chose the item with this action from the menus of `Ui::set_menus`, or pressed its keys.
    Menu(MenuAction),
}

/// What one step of a wheel scrolls by where an app scrolls by units.
pub const WHEEL_STEP: f32 = 40.0;

/// A desktop app, for `run`.
pub trait App {
    /// Take an event, and say whether the window looks different after it.
    fn event(&mut self, event: &UiEvent<'_>, ui: &mut Ui) -> Handled;
    /// Draw the whole window. The surface still shows the frame before, for an app that draws
    /// only what changed; it draws everything after a `UiEvent::Layout`.
    fn draw(&mut self, fb: &mut Surface, theme: &Theme);
    /// What the window shows now, in logical units.
    fn tree(&self) -> Tree;
    /// The user asked to close the window, or the whole desktop ends: false keeps it open, for an app
    /// that asks first or has work to finish. It calls `Ui::quit` when it is ready, or `Ui::stay` when
    /// the user decided to go on.
    fn close(&mut self) -> bool {
        true
    }
    /// Whether Command (or Control) W and Q close the window. An app that gives them a meaning
    /// of its own says false, and gets them as keys.
    fn close_keys(&self) -> bool {
        true
    }
    /// Whether scrolling comes as `UiEvent::ScrollBy`, as fine as the touchpad gives it, rather than
    /// as `UiEvent::Wheel`.
    fn fine_scroll(&self) -> bool {
        false
    }
    /// A program that reads the screen, such as VoiceOver, asks the node with this key of `tree` for something.
    /// An app that does it says what came of it. With `None`, which is the answer of an app that leaves this out, the
    /// runner does what a user would: it presses the middle of what shows of the node, and for a step it gives the keyboard
    /// to the stop there and presses an arrow.
    fn act(&mut self, _key: &str, _act: Act, _ui: &mut Ui) -> Option<Handled> {
        None
    }
}

/// What an app can ask of its window while it handles an event.
pub struct Ui {
    /// The stops Tab visits. The runner moves it on Tab and on a press, and sends
    /// `UiEvent::Focus`. An app that adds no stops gets Tab as a key.
    pub focus: FocusChain,
    /// Which control holds a press. The runner cancels it when the desktop takes the press.
    pub capture: PointerCapture,
    size: (i32, i32),
    scale: u32,
    window: u64,
    pointer: (i32, i32),
    modifiers: Modifiers,
    held: bool,
    raised: bool,
    now_ms: u64,
    quit: bool,
    stay: bool,
    timers: Vec<(u64, u64, u64)>,
    animating: Option<bool>,
    title: Option<String>,
    caret: Option<[i32; 4]>,
    full_screen: Option<bool>,
    menus: Option<Vec<Menu>>,
    poll: Option<Duration>,
    poll_on: Vec<PollFd>,
    mono: Mono,
    /// The user's display font, which libbui draws text in: its file, and its configured size.
    display: (String, f32),
}

/// The user's fixed-width font, for an app whose content needs one.
#[derive(Default)]
struct Mono {
    font: Option<CachedFont>,
    size: f32,
    path: String,
}

impl Ui {
    /// The runner makes one for its window. A test or a measurement makes its own, for window 0.
    pub fn new((width, height): (u32, u32), scale: u32, window: u64) -> Self {
        let mut ui = Self {
            focus: FocusChain::new(),
            capture: PointerCapture::default(),
            size: (0, 0),
            scale: scale.max(1),
            window,
            pointer: (-1, -1),
            modifiers: Default::default(),
            held: false,
            raised: false,
            now_ms: 0,
            quit: false,
            stay: false,
            timers: Vec::new(),
            animating: None,
            title: None,
            caret: None,
            full_screen: None,
            menus: None,
            poll: None,
            poll_on: Vec::new(),
            mono: Mono::default(),
            display: (String::new(), 0.0),
        };
        ui.resized(width, height);
        ui
    }

    fn resized(&mut self, width: u32, height: u32) {
        self.size = (logical(width as usize, self.scale), logical(height as usize, self.scale));
    }

    /// The window's size.
    pub fn size(&self) -> (i32, i32) {
        self.size
    }
    /// Device pixels to the logical unit.
    pub fn scale(&self) -> u32 {
        self.scale
    }
    /// Where the pointer is, or (-1, -1) outside the window.
    pub fn pointer(&self) -> (i32, i32) {
        self.pointer
    }
    /// The keys held at the pointer or wheel event being handled.
    pub fn modifiers(&self) -> Modifiers {
        self.modifiers
    }
    /// The event's time in UI milliseconds.
    pub fn now_ms(&self) -> u64 {
        self.now_ms
    }
    /// Whether the press being handled also gave this window the keyboard: an app may take it
    /// as only that.
    pub fn raised_window(&self) -> bool {
        self.raised
    }
    /// The kernel's id for the window, which the clipboard and drags name it by.
    pub fn window(&self) -> u64 {
        self.window
    }
    /// Close the window, without asking `App::close`.
    pub fn quit(&mut self) {
        self.quit = true;
    }
    /// Go on after `App::close` said false: the user decided so. Where the system waits to hear that, as
    /// when the user shuts a Mac down, it hears it now.
    pub fn stay(&mut self) {
        self.stay = true;
    }
    pub fn set_title(&mut self, title: impl Into<String>) {
        self.title = Some(title.into());
    }
    /// Say where text goes in, for the windows that an input method opens beside it.
    pub fn set_caret(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.caret = Some([x, y, w, h]);
    }
    /// Fill the screen with the window, or end that. `UiEvent::FullScreen` says when it is so.
    pub fn set_full_screen(&mut self, full: bool) {
        self.full_screen = Some(full);
    }
    /// Whether the system has a bar for the app's menus. Where it has none, an app draws them in its window,
    /// with `libbui`'s `MenuBar`.
    pub fn has_menu_bar() -> bool {
        breengel_system::window::HAS_MENUS
    }
    /// The app's menus, in place of those before. What the user chooses comes as `UiEvent::Menu`, and so do the
    /// keys beside an item, on every system: no control gets them first. Where `has_menu_bar` is true, the bar shows them
    /// among what each program has there: Close, Undo and the rest of Edit, and Full Screen.
    pub fn set_menus(&mut self, menus: Vec<Menu>) {
        self.menus = Some(menus);
    }
    /// Send `UiEvent::Timer` after `delay_ms`, then each `period_ms` unless it is 0.
    pub fn timer(&mut self, id: u64, delay_ms: u64, period_ms: u64) {
        self.timers.push((id, delay_ms, period_ms));
    }
    /// Send `UiEvent::Frame`, and draw, for as long as something moves by itself.
    pub fn set_animating(&mut self, animating: bool) {
        self.animating = Some(animating);
    }
    /// Send `UiEvent::Poll` at this interval of real time, for something that cannot send an
    /// event of its own (a file, a child process). An empty interval stops it.
    pub fn poll_every(&mut self, interval: Option<Duration>) {
        self.poll = interval;
    }
    /// Send `UiEvent::Poll` also as soon as one of `fds` is ready, from now until another list
    /// takes this one's place. Its interval then begins anew. A descriptor that stays ready goes
    /// on sending it: read it, or leave it out.
    pub fn poll_on(&mut self, fds: Vec<PollFd>) {
        self.poll_on = fds;
    }
    /// Take the user's fixed-width font to draw with. On each `UiEvent::Layout`, put the old
    /// one back and take it again: it may have changed.
    pub fn take_mono_font(&mut self) -> Option<CachedFont> {
        self.mono.font.take()
    }
    /// Return a font from `take_mono_font`; one the user has replaced since is dropped.
    pub fn put_mono_font(&mut self, font: Option<CachedFont>) {
        if self.mono.font.is_none() {
            self.mono.font = font;
        }
    }
    pub fn mono_size(&self) -> f32 {
        self.mono.size
    }
    pub fn mono_path(&self) -> &str {
        &self.mono.path
    }
    /// The user's display font, for an app that reports it. libbui's text is already in it.
    pub fn display_path(&self) -> &str {
        &self.display.0
    }
    pub fn display_size(&self) -> f32 {
        self.display.1
    }

    fn input(&self, held: bool) -> InputState {
        let (x, y) = self.pointer;
        InputState::from_raw(x, y, held.into(), self.held.into(), self.now_ms)
    }
}

/// What the loop owes the desktop after a round of events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// The window looks different: draw and publish it.
    Frame,
    /// Events came, and the window looks the same: say they were handled, with no frame.
    Acknowledge,
    /// No event came: do not commit.
    Nothing,
}

/// The most time one frame advances an animation by, so one that was held up does not race to
/// catch up. A test that steps the UI clock gets the whole step.
const MAX_CATCH_UP_MS: u64 = 64;

/// The loop without its window: it turns window events into the app's, and decides whether a
/// frame follows. `run` drives it, and so can a test.
pub struct Runner<'a, A: App> {
    app: &'a mut A,
    ui: Ui,
    changed: bool,
    unanswered: bool,
    /// Animation time that came in this round and the app has not had yet.
    ticks: u64,
    max_ticks: u64,
    /// The last key press that typed: its input event and text, which the compositor sends
    /// again as a text event. A repeat's text comes only with the key.
    typed: Option<(u64, String)>,
    /// The input event that gave the window the keyboard.
    focused_by: Option<u64>,
    /// The buttons other than the left one that are down.
    others: Vec<u32>,
    resize: Option<(u32, u32)>,
    fonts_changed: bool,
    /// The look changed, or the scale did: everything is laid out and drawn again.
    anew: bool,
    /// The path of a file to open, or an address, as far as it has come.
    opening: Vec<u8>,
    menus: Vec<Menu>,
    /// The beginning of a text that an input method shows.
    marked: String,
    /// Whether the tree had a reader at the last frame.
    read: bool,
    shape: Followed,
}

impl<'a, A: App> Runner<'a, A> {
    /// A runner for a window of `size` device pixels. The app's first event is `layout`'s.
    pub fn new(app: &'a mut A, size: (u32, u32), scale: u32, window: u64) -> Self {
        Self {
            app,
            ui: Ui::new(size, scale, window),
            changed: true,
            unanswered: false,
            ticks: 0,
            max_ticks: if crate::clock::configured() { u64::MAX } else { MAX_CATCH_UP_MS },
            typed: None,
            focused_by: None,
            others: Vec::new(),
            resize: None,
            fonts_changed: false,
            anew: false,
            opening: Vec::new(),
            menus: Vec::new(),
            marked: String::new(),
            read: false,
            shape: Followed::default(),
        }
    }

    /// Have the app lay out, and draw what it laid out.
    pub fn layout(&mut self) {
        self.send(&UiEvent::Layout);
        self.changed = true;
    }

    /// Whether the app is done.
    pub fn quit(&self) -> bool {
        self.ui.quit
    }

    fn send(&mut self, event: &UiEvent<'_>) -> Handled {
        let handled = self.app.event(event, &mut self.ui);
        self.changed |= handled == Handled::Redraw;
        handled
    }

    /// Hand the app the animation time that came before the next event, in one piece.
    fn animate(&mut self) {
        let elapsed_ms = core::mem::take(&mut self.ticks).min(self.max_ticks);
        if elapsed_ms != 0 {
            self.send(&UiEvent::Frame { elapsed_ms });
        }
    }

    fn pointer(&mut self, x: i32, y: i32, held: bool) -> Handled {
        let scale = self.ui.scale as i32;
        self.ui.pointer = (x.div_euclid(scale), y.div_euclid(scale));
        let input = self.ui.input(held);
        self.ui.held = held;
        let before = self.ui.focus.focused();
        let now = self.ui.focus.update(&input);
        let focus = if now == before { Handled::NoChange } else { self.send(&UiEvent::Focus(now)) };
        libbui::pointer::take();
        let pointer = self.send(&UiEvent::Pointer(input));
        self.follow(true);
        if focus == Handled::Redraw { focus } else { pointer }
    }

    /// The right or the middle button changed, at a place in device pixels.
    fn other_button(&mut self, button: u32, pressed: bool, x: i32, y: i32) -> Handled {
        let held = self.others.iter().position(|&other| other == button);
        match (pressed, held) {
            (true, None) => self.others.push(button),
            (false, Some(at)) => drop(self.others.remove(at)),
            // It came up for the app when the desktop took the press away.
            (false, None) => return Handled::NoChange,
            (true, Some(_)) => {}
        }
        let scale = self.ui.scale as i32;
        let (x, y) = (x.div_euclid(scale), y.div_euclid(scale));
        self.send(&match (button, pressed) {
            (buttons::RIGHT, true) => UiEvent::SecondaryPress { x, y },
            _ => UiEvent::OtherButton { button, pressed, x, y },
        })
    }

    /// Settle the pointer's shape after an event.
    fn follow(&mut self, pointer: bool) {
        let mut shape = core::mem::take(&mut self.shape);
        shape.after(pointer, || {
            let still = self.ui.input(self.ui.held);
            self.send(&UiEvent::Pointer(still));
        });
        self.shape = shape;
    }

    fn key(&mut self, key: &KeyInput<'_>) -> Handled {
        let menus = self.ui.menus.as_ref().unwrap_or(&self.menus);
        if let Some(item) = menus.iter().flat_map(|menu| &menu.items).find(|item| !item.separator && item.shortcut.matches(key)) {
            let (action, enabled) = (item.action, item.enabled);
            return if enabled { self.send(&UiEvent::Menu(action)) } else { Handled::NoChange };
        }
        if self.app.close_keys() && libbui::shortcut::window_action(key).is_some() {
            return self.close();
        }
        if key.key == Key::Tab && types_text(key) && !key.alt {
            let before = self.ui.focus.focused();
            let now = self.ui.focus.key(key);
            if now != before {
                return self.send(&UiEvent::Focus(now));
            }
            if now.is_some() {
                return Handled::NoChange;
            }
        }
        self.send(&UiEvent::Key(*key))
    }

    /// What somebody asks of a node, done by the app, or as the user would do it.
    fn act(&mut self, key: &str, act: Act) -> Handled {
        if let Some(handled) = self.app.act(key, act, &mut self.ui) {
            self.changed |= handled == Handled::Redraw;
            return handled;
        }
        let tree = self.app.tree();
        let Some([x, y, w, h]) = tree.children.iter().find(|node| node.key == key).and_then(crate::spoken::visible) else { return Handled::NoChange };
        let scale = self.ui.scale as i32;
        let (x, y) = ((x + w / 2) as i32, (y + h / 2) as i32);
        if act == Act::Press {
            let there = self.ui.pointer;
            for held in [false, true, false] {
                self.pointer(x * scale, y * scale, held);
            }
            // The user's own pointer is where it was.
            return self.pointer(there.0 * scale, there.1 * scale, false);
        }
        let stop = self.ui.focus.at(x, y);
        if let Some(stop) = stop.filter(|&stop| self.ui.focus.focused() != Some(stop) && self.ui.focus.focus(stop)) {
            self.send(&UiEvent::Focus(Some(stop)));
        }
        match act {
            Act::Increment => self.send(&UiEvent::Key(KeyInput::new(Key::Right))),
            Act::Decrement => self.send(&UiEvent::Key(KeyInput::new(Key::Left))),
            _ => Handled::NoChange,
        }
    }

    fn close(&mut self) -> Handled {
        if self.app.close() {
            self.ui.quit = true;
        }
        self.changed = true;
        Handled::Redraw
    }

    /// Take one window event.
    pub fn deliver(&mut self, delivered: &Delivered) -> Handled {
        let handled = self.take(delivered);
        self.follow(false);
        handled
    }

    fn take(&mut self, delivered: &Delivered) -> Handled {
        let Delivered { serial, time_ns, .. } = *delivered;
        if let Event::AnimationTick { time_ms } = delivered.event {
            self.ui.now_ms = time_ms;
            self.ticks += 1;
            // The window counts the tick as drawn only if it is told so now.
            self.changed = true;
            return Handled::Redraw;
        }
        self.animate();
        self.unanswered |= serial != 0;
        if time_ns != 0 {
            self.ui.now_ms = time_ns / 1_000_000;
        }
        let outside = -(self.ui.scale as i32);
        self.ui.raised = false;
        self.ui.modifiers = delivered.modifiers;
        match &delivered.event {
            Event::MouseMove { x, y } | Event::PointerEnter { x, y } => self.pointer(*x, *y, self.ui.held),
            Event::PointerLeave { .. } => self.pointer(outside, outside, self.ui.held),
            Event::MouseButton { button: buttons::LEFT, pressed, x, y } => {
                self.ui.raised = *pressed && self.focused_by.take() == Some(serial);
                self.pointer(*x, *y, *pressed)
            }
            Event::MouseButton { button, pressed, x, y } => self.other_button(*button, *pressed, *x, *y),
            Event::FocusGained => {
                self.focused_by = derived_source(serial).map(|(source, _)| source);
                self.send(&UiEvent::WindowFocus(true))
            }
            Event::PointerCancel | Event::FocusLost => {
                self.focused_by = None;
                self.ui.capture.cancel();
                let mut handled = vec![if self.ui.held { self.pointer(outside, outside, false) } else { Handled::NoChange }];
                for button in self.others.clone() {
                    handled.push(self.other_button(button, false, outside, outside));
                }
                if matches!(delivered.event, Event::FocusLost) {
                    handled.push(self.send(&UiEvent::WindowFocus(false)));
                }
                if handled.contains(&Handled::Redraw) { Handled::Redraw } else { Handled::NoChange }
            }
            Event::Scroll { delta_x, delta_y } if (*delta_x, *delta_y) != (0, 0) => {
                if self.app.fine_scroll() {
                    let by = |steps: i32| steps as f32 * WHEEL_STEP;
                    return self.send(&UiEvent::ScrollBy { dx: by(*delta_x), dy: by(*delta_y), phase: Phase::Step });
                }
                self.send(&UiEvent::Wheel { dx: *delta_x, dy: *delta_y })
            }
            Event::ScrollFine { dx, dy, phase } => {
                let by = |parts: i32| parts as f32 / (64.0 * self.ui.scale as f32);
                let (dx, dy) = (by(*dx), by(*dy));
                self.send(&UiEvent::ScrollBy { dx, dy, phase: *phase })
            }
            Event::Magnify { change, phase, .. } => self.send(&UiEvent::Magnify { change: *change, phase: *phase }),
            Event::Rotate { degrees, phase, .. } => self.send(&UiEvent::Rotate { degrees: *degrees, phase: *phase }),
            Event::MarkedPart { text } => {
                self.marked.push_str(text);
                Handled::NoChange
            }
            Event::Marked { text, selected } => {
                let text = core::mem::take(&mut self.marked) + text;
                // A part may have been lost.
                let place = |at: usize| (0..=at.min(text.len())).rev().find(|&at| text.is_char_boundary(at)).unwrap_or(0);
                self.send(&UiEvent::Marked { text: &text, selected: (place(selected.0), place(selected.1)) })
            }
            Event::FullScreen { full } => self.send(&UiEvent::FullScreen(*full)),
            Event::ScaleChanged { scale } => {
                self.ui.scale = (*scale).clamp(1, 2);
                self.anew = true;
                Handled::Redraw
            }
            Event::AppearanceChanged { dark } => {
                crate::look::appearance(*dark);
                self.anew = true;
                Handled::Redraw
            }
            Event::Open { path, whole } => {
                self.opening.extend(path);
                if !whole { return Handled::NoChange; }
                let path = core::mem::take(&mut self.opening);
                self.send(&UiEvent::Open(std::ffi::OsStr::from_bytes(&path).as_ref()))
            }
            Event::OpenAddress { address, whole } => {
                self.opening.extend(address.as_bytes());
                if !whole { return Handled::NoChange; }
                let address = core::mem::take(&mut self.opening);
                self.send(&UiEvent::OpenAddress(&String::from_utf8_lossy(&address)))
            }
            Event::Act { key, act } => self.act(key, *act),
            Event::Menu { action } => self.send(&UiEvent::Menu(*action)),
            Event::KeyPress { text, repeat, .. } => {
                if !repeat {
                    self.typed = source_order(serial).map(|(source, _)| (source, text.clone()));
                }
                delivered.key_input().map_or(Handled::NoChange, |key| self.key(&key))
            }
            // Breenix's compositor sends a key's text with the key and again on its own; text no
            // key press brought (an input method's, say) comes only on its own.
            Event::Text { text } => {
                let again = self.typed.take().is_some_and(|(source, typed)| {
                    typed == *text && source_order(serial).is_some_and(|(of, _)| of == source)
                });
                if again || text.is_empty() { return Handled::NoChange; }
                self.send(&UiEvent::Key(KeyInput::text(text)))
            }
            // The rest of a path may be among them.
            Event::Overflow { .. } => {
                self.opening.clear();
                self.marked.clear();
                Handled::NoChange
            }
            Event::CloseRequested => self.close(),
            Event::ResizeRequested { width, height } => {
                self.resize = Some((*width, *height));
                self.changed = true;
                Handled::Redraw
            }
            Event::FontChanged => {
                self.fonts_changed = true;
                Handled::Redraw
            }
            Event::Timer { id, missed } => self.send(&UiEvent::Timer { id: *id, missed: *missed }),
            _ => Handled::NoChange,
        }
    }

    /// The interval `Ui::poll_every` set has passed, or a descriptor of `Ui::poll_on` is ready.
    pub fn poll(&mut self) {
        self.send(&UiEvent::Poll);
        self.follow(false);
    }

    /// The pointer's shape, if the desktop has not heard it yet.
    pub fn pointer_news(&mut self) -> Option<Shape> {
        self.shape.news()
    }

    /// End a round of events: what to do now. `reader` is whether something reads the window's
    /// tree, which goes out only with a frame: a new reader has to wait for the next one.
    pub fn next(&mut self, reader: bool) -> Next {
        self.animate();
        let came = !core::mem::replace(&mut self.read, reader) && reader;
        let unanswered = core::mem::take(&mut self.unanswered);
        match core::mem::take(&mut self.changed) || came {
            true => Next::Frame,
            false if unanswered => Next::Acknowledge,
            false => Next::Nothing,
        }
    }

    /// Carry out on the window what the app and the desktop asked for.
    fn settle(&mut self, win: &mut Window) {
        let resized = self.resize.take().is_some_and(|(width, height)| match win.apply_resize(width, height) {
            Ok(()) => true,
            // The window has said that it lost a frame, and asks again.
            Err(_) if win.pausing() => false,
            Err(e) => {
                eprintln!("{}: resize to {width}x{height}: {e}", program());
                false
            }
        });
        let fonts = core::mem::take(&mut self.fonts_changed);
        if fonts {
            self.load_fonts(win);
        }
        if core::mem::take(&mut self.anew) || resized || fonts {
            self.ui.resized(win.width(), win.height());
            self.layout();
        }
        for (id, delay, period) in self.ui.timers.drain(..) {
            win.timer(id, delay, period);
        }
        if let Some(animating) = self.ui.animating.take() {
            win.set_animating(animating);
        }
        if core::mem::take(&mut self.ui.stay) {
            win.stay();
        }
        if let Some(title) = self.ui.title.take() {
            if let Err(e) = win.set_title(&title) {
                eprintln!("{}: title: {e}", program());
            }
        }
        if let Some(caret) = self.ui.caret.take() {
            let [x, y, w, h] = caret.map(|v| v * self.ui.scale as i32);
            win.set_caret(x, y, w, h);
        }
        if let Some(menus) = self.ui.menus.take() {
            if let Err(e) = win.set_menus(&menus) {
                eprintln!("{}: menus: {e}", program());
            }
            self.menus = menus;
        }
        if let Some(full) = self.ui.full_screen.take() {
            if let Err(e) = win.set_full_screen(full) {
                eprintln!("{}: full screen: {e}", program());
            }
        }
        if let Some(shape) = self.pointer_news() {
            // On the login screen bwm does not listen, and the pointer stays the arrow.
            let _ = crate::drag::pointer(win.id(), shape);
        }
    }

    fn load_fonts(&mut self, win: &mut Window) {
        if let Some(font) = win.take_mono_font() {
            self.ui.mono.font = Some(font);
        }
        self.ui.mono.size = win.mono_size();
        self.ui.mono.path = win.mono_path().into();
        self.ui.display = (win.display_path().into(), win.display_size());
    }

    fn draw(&mut self, win: &mut Window) -> Result<(), Error> {
        let app = &mut *self.app;
        win.surface()?.batch(|fb| app.draw(fb, Theme::active()));
        win.set_tree(scaled(self.app.tree(), i64::from(self.ui.scale), [win.width().into(), win.height().into()]));
        win.present()
    }
}

/// `tree` in device pixels, as a window of `size` publishes it. The last logical unit may lie
/// partly outside the window, where it is not shown.
fn scaled(mut tree: Tree, scale: i64, size: [i64; 2]) -> Tree {
    for node in core::iter::once(&mut tree.root).chain(&mut tree.children) {
        node.bounds = node.bounds.map(|v| v * scale);
        node.clip = node.clip.map(|v| v * scale);
        for axis in [0, 1] {
            node.clip[axis + 2] = node.clip[axis + 2].min(size[axis] - node.clip[axis]).max(0);
        }
    }
    for axis in [0, 1] {
        tree.root.bounds[axis + 2] = tree.root.bounds[axis + 2].min(size[axis]);
    }
    tree
}

fn program() -> String {
    std::env::args().next().map_or_else(|| "app".into(), |path| path.rsplit('/').next().unwrap_or("app").into())
}

/// Why `run` stopped before the app was done.
pub enum AppError {
    /// No window: there may be no desktop.
    Open(Error),
    /// The window failed at this step.
    Window(&'static str, Error),
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open(e) => write!(f, "open window: {e}"),
            Self::Window(step, e) => write!(f, "{step}: {e}"),
        }
    }
}
/// The same words, which `main` prints when it returns the error.
impl fmt::Debug for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for AppError {}

/// How long an idle app sleeps before it looks whether the user changed the font or a test
/// began to read its tree, neither of which wakes it.
const IDLE: Duration = Duration::from_secs(1);
/// How often a frame is tried that the window refuses without having lost it.
const TRIES: u32 = 3;

/// Open a window titled `title` with a `size` in logical units, at the display's scale, and
/// run `app` in it until the app is closed.
pub fn run<A: App>(title: &str, size: (i32, i32), app: &mut A) -> Result<(), AppError> {
    let scale = breengel_system::gpu::current_mode().map_or(1, |m| m.scale).clamp(1, 2);
    let device = |v: i32| v.max(1) as u32 * scale;
    let mut win = Window::new(title.as_bytes(), device(size.0), device(size.1)).map_err(AppError::Open)?;
    let mut runner = Runner::new(app, (win.width(), win.height()), scale, win.id());
    win.set_fine_scroll(runner.app.fine_scroll());
    runner.load_fonts(&mut win);
    runner.layout();
    let mut polled = Instant::now();
    let mut events = None;
    loop {
        runner.settle(&mut win);
        if runner.quit() {
            return Ok(());
        }
        match runner.next(win.tree_reader_count() != 0) {
            Next::Frame => frame(&mut runner, &mut win)?,
            Next::Acknowledge => {
                if let Err(e) = win.commit_no_change() {
                    eprintln!("{}: acknowledge: {e}", program());
                }
            }
            Next::Nothing => {}
        }
        let poll = runner.ui.poll;
        let wait = poll.map_or(IDLE, |every| every.saturating_sub(polled.elapsed()).min(IDLE));
        let wait_ns = wait.as_nanos() as u64;
        let mut fds = runner.ui.poll_on.clone();
        let mut deliver = |delivered: &Delivered| runner.deliver(delivered);
        if fds.is_empty() {
            match win.wait_dispatch(wait_ns, &mut deliver) {
                // No event came. The font is looked at only on a dispatch that ends well.
                Err(Error::Os(Errno::ETIMEDOUT)) => win.dispatch(&mut deliver),
                result => result,
            }
        } else {
            let events = match &events {
                Some(fd) => fd,
                None => events.insert(win.event_fd().map_err(|e| AppError::Window("events", e))?),
            };
            fds.push(PollFd::new(events.fd(), POLLIN));
            let result = win.wait_dispatch_or(wait_ns, &mut fds, &mut deliver);
            fds.pop();
            result
        }
        .map_err(|e| AppError::Window("events", e))?;
        let ready = fds.iter().any(|fd| fd.revents != 0);
        if ready || poll.is_some_and(|every| polled.elapsed() >= every) {
            polled = Instant::now();
            runner.poll();
        }
    }
}

fn frame<A: App>(runner: &mut Runner<'_, A>, win: &mut Window) -> Result<(), AppError> {
    for tried in 1.. {
        // A frame lost with its graphics context: the window asks for the next one, all of it,
        // when the pause is over. The app has its events until then.
        if win.pausing() { break; }
        match runner.draw(win) {
            Ok(()) => break,
            Err(_) if win.pausing() => break,
            Err(e) if tried == TRIES || matches!(e, Error::Os(Errno::ENOENT)) => {
                return Err(AppError::Window("frame", e));
            }
            Err(e) => {
                eprintln!("{}: frame, trying again: {e}", program());
                std::thread::sleep(Duration::from_millis(20));
                // What the lost frame drew is not in the surface the next one starts from.
                runner.layout();
            }
        }
    }
    Ok(())
}
