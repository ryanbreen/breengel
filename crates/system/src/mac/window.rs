//! Windows: AppKit's, each with one target that its frames are drawn into.
//!
//! The program's side of this module makes windows, shows frames, and waits for events; `view` is
//! AppKit's side, which puts events into the windows' queues. Both are on the main thread, in turns
//! (`turns`). No message goes to AppKit while `APP` is borrowed: it may call `view` before it returns.

use core::cell::RefCell;
use core::ffi::c_void;
use std::collections::VecDeque;

use super::objc::{pool, string, Id, Own, Rect, Size, NIL};
use super::runloop::{Alarm, Watched};
use super::ui_clock::real_now_ns as now_ns;
use super::{desktop, gpu, menu, turns, view};
use crate::basic::{errno::Errno, error::Error, io::{self, PollFd}};

/// The words in which windows are spoken of.
pub mod abi {
    pub use crate::window_abi::*;
}
pub use crate::shared::more;
use abi::{event_kind as kind, win_flags, Plain, WindowEvent};

/// The most events that wait in a window's queue. What comes after them is counted.
const QUEUE: usize = 1024;

pub(super) struct Win {
    pub id: u64,
    pub window: Own,
    pub view: Own,
    pub layer: Own,
    pub target: u64,
    pub width: u32,
    pub height: u32,
    /// Device pixels to the point.
    pub scale: u32,
    queue: VecDeque<WindowEvent>,
    lost: u32,
    commit: u64,
    pixels: u64,
    meta: abi::Meta,
    /// Whether it was ordered on the screen, and whether a frame waits until it can be seen.
    ordered: bool,
    unseen: bool,
    pub covered: bool,
    pub minimized: bool,
    pub focused: bool,
    /// The size of the last frame shown.
    pub shown: (u32, u32),
    /// A change of size is under way in AppKit, which the next frame belongs to.
    pub together: bool,
    pub cursor: u32,
    pub fine: bool,
    /// What a touchpad moved and no wheel step has told yet, in points.
    pub owed: (f64, f64),
    /// Where text goes in, in device pixels, for the windows of an input method.
    pub caret: abi::Rect,
    pub typing: super::keying::Typing,
    /// The last tick of the screen and the time between two, in nanoseconds.
    pub tick: u64,
    pub period: u64,
    link: Option<Own>,
    pub frame_asked: u64,
}

pub(super) struct App {
    pub windows: Vec<Win>,
    alarm: Alarm,
    waiting: Waiting,
    /// Descriptors given out by `event_fd`, and their windows.
    descriptors: Vec<(i32, u64)>,
    ids: u64,
    last_turn: u64,
    /// Files to open that came before there was a window.
    pub files: Vec<WindowEvent>,
    /// The last key with Command that the program got, and its number.
    pub chord: Option<(u64, Own)>,
    /// One that the program did not take, for the menus.
    passed_on: Option<Own>,
}

/// What ends the program's wait.
#[derive(Default)]
struct Waiting {
    windows: Vec<u64>,
    until: u64,
    fds: Vec<PollFd>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Use the state, for a moment.
pub(super) fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with_borrow_mut(|app| app.as_mut().map(f))
}
/// Use the window that `view` belongs to.
pub(super) fn with_view<R>(view: Id, f: impl FnOnce(&mut Win) -> R) -> Option<R> {
    with_app(|app| app.windows.iter_mut().find(|w| w.view.id() == view).map(f)).flatten()
}
fn with<R>(id: u64, f: impl FnOnce(&mut Win) -> R) -> Result<R, Error> {
    with_app(|app| app.windows.iter_mut().find(|w| w.id == id).map(f)).flatten().ok_or(Errno::ENOENT.into())
}

impl Win {
    pub fn push(&mut self, event: WindowEvent) {
        // A move that nobody has read yet gives way to the newer one, and so does a size.
        let newest = matches!(event.kind, kind::POINTER_MOVE | kind::RESIZE_REQUESTED | kind::DRAG_OVER);
        let full = self.queue.len() >= QUEUE;
        match self.queue.back_mut() {
            Some(last) if newest && last.kind == event.kind => *last = event,
            _ if full => self.lost += 1,
            _ => self.queue.push_back(event),
        }
    }
    /// Put in the parts of one thing: all of them, or none.
    pub fn push_all(&mut self, parts: Vec<WindowEvent>) {
        if self.queue.len() + parts.len() <= QUEUE {
            self.queue.extend(parts);
        } else {
            self.lost += parts.len() as u32;
        }
    }
    fn read(&mut self, out: &mut [WindowEvent]) -> usize {
        let mut count = 0;
        while count < out.len() {
            let Some(event) = self.queue.pop_front() else { break };
            out[count] = event;
            count += 1;
        }
        if count < out.len() && self.lost > 0 {
            out[count] = WindowEvent { lost: core::mem::take(&mut self.lost), ..WindowEvent::new(kind::OVERFLOW) };
            count += 1;
        }
        count
    }
}

/// An event of now, with the next number.
pub(super) fn event(kind: u16) -> WindowEvent {
    use core::sync::atomic::{AtomicU64, Ordering};
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    WindowEvent { serial: SERIAL.fetch_add(1, Ordering::Relaxed), time_ns: now_ns(), ..WindowEvent::new(kind) }
}

// ── The turns ────────────────────────────────────────────────────────────────────────────────────

/// Whether the program's wait is over.
fn over() -> bool {
    let fds = with_app(|app| {
        let waiting = &app.waiting;
        let came = app.windows.iter().any(|w| !w.queue.is_empty() && waiting.windows.contains(&w.id));
        if came || now_ns() >= waiting.until { Err(()) } else { Ok(waiting.fds.clone()) }
    });
    match fds {
        Some(Ok(mut fds)) => !fds.is_empty() && io::poll_plain(&mut fds, Some(0)).is_ok_and(|n| n > 0),
        _ => true,
    }
}

extern "C" fn before_sleep(_: *mut c_void, _: usize, _: *mut c_void) {
    if turns::on_appkit() && over() {
        turns::to_program();
    }
}

/// AppKit's side of the thread: take its events for good.
extern "C" fn appkit() -> ! {
    let app = msg![class!("NSApplication"), "sharedApplication"; Id];
    loop {
        pool(|| {
            if let Some(event) = with_app(|app| app.passed_on.take()).flatten() {
                view::pass_on(&event);
            }
            let over = over();
            // All that is there already comes in before the program goes on.
            let until = if over { msg![class!("NSDate"), "distantPast"; Id] } else { msg![class!("NSDate"), "distantFuture"; Id] };
            const ANY: u64 = u64::MAX;
            let event = msg![app, "nextEventMatchingMask:untilDate:inMode:dequeue:", ANY, until, string("kCFRunLoopDefaultMode"), true; Id];
            if !event.is_null() {
                view::send(app, event);
            } else if over {
                turns::to_program();
            }
        });
    }
}

/// Let AppKit work until something of `windows` or `fds` comes, or `until`, or until it wants the
/// program to draw.
fn turn(windows: Vec<u64>, fds: Vec<PollFd>, until: u64) {
    let watched: Vec<Watched> = fds.iter()
        .filter_map(|fd| Watched::new(fd.fd, fd.events & io::poll_events::POLLIN != 0, fd.events & io::poll_events::POLLOUT != 0))
        .collect();
    gpu::flush();
    with_app(|app| {
        app.waiting = Waiting { windows, until, fds };
        app.alarm.set((until != u64::MAX).then(|| until.saturating_sub(now_ns())));
    });
    turns::to_appkit();
    with_app(|app| {
        app.alarm.set(None);
        app.last_turn = now_ns();
    });
    drop(watched);
}

/// Start AppKit, once, on the main thread.
fn start() -> Result<(), Error> {
    if !turns::is_main_thread() {
        return Err(Errno::EPERM.into());
    }
    if APP.with_borrow(Option::is_some) {
        return Ok(());
    }
    if !turns::prepare(appkit) {
        return Err(Errno::ENOMEM.into());
    }
    pool(|| {
        let app = msg![class!("NSApplication"), "sharedApplication"; Id];
        const REGULAR: isize = 0;
        msg![app, "setActivationPolicy:", REGULAR; bool];
        // A key that is held repeats, as everywhere in BreenGL; a program may say otherwise.
        let settings = msg![class!("NSUserDefaults"), "standardUserDefaults"; Id];
        let no = msg![class!("NSNumber"), "numberWithBool:", false; Id];
        msg![settings, "registerDefaults:", msg![class!("NSDictionary"), "dictionaryWithObject:forKey:", no, string("ApplePressAndHoldEnabled"); Id]];
        msg![app, "setDelegate:", view::delegate()];
        menu::install(app);
        APP.set(Some(App {
            windows: Vec::new(),
            alarm: Alarm::install(before_sleep),
            waiting: Waiting::default(),
            descriptors: Vec::new(),
            ids: 0,
            last_turn: 0,
            files: Vec::new(),
            chord: None,
            passed_on: None,
        }));
        msg![app, "finishLaunching"];
    });
    Ok(())
}

// ── The program's side ───────────────────────────────────────────────────────────────────────────

/// The pages that a test reads a window's tree from. A Mac has none.
pub struct Trees;
impl Trees {
    pub fn of(_window: &abi::Create) -> Result<Self, Error> {
        Ok(Self)
    }
    /// How many readers the window's tree has.
    pub fn readers(&self) -> u64 {
        0
    }
    /// The bytes of a page.
    pub fn page_len(&self) -> usize {
        0
    }
    /// The page that goes with a target that was acquired.
    pub fn page(&mut self, _buffer: u32) -> &mut [u8] {
        &mut []
    }
}

/// A window whose content has `width` by `height` device pixels. It shows with its first frame.
pub fn create(width: u32, height: u32, _buffers: u32, _tree_kib: u32) -> Result<abi::Create, Error> {
    let side = 1..=abi::limits::MAX_DIMENSION;
    if !side.contains(&width) || !side.contains(&height) {
        return Err(Errno::EINVAL.into());
    }
    start()?;
    let scale = desktop::mode().scale;
    let target = target(width, height)?;
    let made = pool(|| {
        const TITLED_CLOSABLE_MINIATURIZABLE_RESIZABLE: usize = 1 | 2 | 4 | 8;
        const BUFFERED: usize = 2;
        let content = Rect::new(0.0, 0.0, f64::from(width) / f64::from(scale), f64::from(height) / f64::from(scale));
        let window = msg![class!("NSWindow"), "alloc"; Id];
        let window = msg![window, "initWithContentRect:styleMask:backing:defer:", content, TITLED_CLOSABLE_MINIATURIZABLE_RESIZABLE,
            BUFFERED, false; Id];
        let window = Own::given(window)?;
        let layer = Own::given(msg![class!("CAMetalLayer"), "new"; Id])?;
        view::prepare_layer(layer.id(), width, height, scale);
        let view = Own::given(msg![msg![view::class(), "alloc"; Id], "initWithFrame:", content; Id])?;
        Some((window, view, layer))
    });
    let Some((window, view, layer)) = made else {
        gpu::resource_destroy(target);
        return Err(Errno::ENOMEM.into());
    };
    let (window_id, view_id) = (window.id(), view.id());
    let (id, number) = with_app(|app| {
        app.ids += 1;
        app.windows.push(Win {
            id: app.ids, window, view, layer: layer.clone(), target, width, height, scale,
            queue: app.files.drain(..).collect(), lost: 0, commit: 0, pixels: 0, meta: abi::Meta::ZERO,
            ordered: false, unseen: false, covered: false, minimized: false, focused: false, shown: (0, 0), together: false,
            cursor: 0, fine: false, owed: (0.0, 0.0), caret: abi::Rect::default(), typing: Default::default(), tick: 0, period: 0, link: None, frame_asked: 0,
        });
        (app.ids, app.windows.len())
    }).expect("started above");
    pool(|| {
        msg![window_id, "setReleasedWhenClosed:", false];
        const FULL_SCREEN_PRIMARY: usize = 1 << 7;
        msg![window_id, "setCollectionBehavior:", FULL_SCREEN_PRIMARY];
        const NO_TABS: isize = 2;
        msg![window_id, "setTabbingMode:", NO_TABS];
        msg![window_id, "setContentMinSize:", Size { width: 160.0, height: 100.0 }];
        msg![view_id, "setLayer:", layer.id()];
        msg![view_id, "setWantsLayer:", true];
        view::take_input(view_id);
        msg![window_id, "setContentView:", view_id];
        msg![window_id, "makeFirstResponder:", view_id; bool];
        msg![window_id, "setDelegate:", view_id];
        msg![window_id, "center"];
        if number > 1 {
            // Each further window a little lower and to the right.
            let mut frame = msg![window_id, "frame"; Rect];
            let step = 22.0 * ((number - 1) % 10) as f64;
            (frame.origin.x, frame.origin.y) = (frame.origin.x + step, frame.origin.y - step);
            msg![window_id, "setFrameOrigin:", frame.origin];
        }
    });
    // The screen may have another scale, or less room, than the window was made for.
    view::settle(view_id);
    Ok(abi::Create { id, buffer: [target, 0, 0], tree: 0, tree_kib: 0 })
}

fn target(width: u32, height: u32) -> Result<u64, Error> {
    gpu::target_create(gpu::abi::format::B8G8R8A8, width, height).map_err(|e| Errno::from_raw(-e).into())
}

pub fn register(id: u64, title: &[u8]) -> Result<u64, Error> {
    set_title(id, title)
}

pub fn set_title(id: u64, title: &[u8]) -> Result<u64, Error> {
    let window = with(id, |w| w.window.clone())?;
    pool(|| msg![window.id(), "setTitle:", string(&String::from_utf8_lossy(title))]);
    Ok(0)
}

pub fn destroy(id: u64) -> Result<u64, Error> {
    let gone = with_app(|app| app.windows.iter().position(|w| w.id == id).map(|at| app.windows.remove(at))).flatten();
    let gone = gone.ok_or(Error::Os(Errno::ENOENT))?;
    pool(|| {
        if let Some(link) = &gone.link {
            msg![link.id(), "invalidate"];
        }
        msg![gone.window.id(), "setDelegate:", NIL];
        msg![gone.window.id(), "orderOut:", NIL];
        msg![gone.window.id(), "close"];
    });
    gpu::resource_destroy(gone.target);
    Ok(0)
}

/// The program's windows, and how many there are.
pub fn list(out: &mut [abi::WinInfo]) -> Result<usize, Error> {
    with_app(|app| {
        for (to, w) in out.iter_mut().zip(&app.windows) {
            let flag = |on: bool, flag| if on { flag } else { 0 };
            let flags = win_flags::REGISTERED | flag(!w.minimized, win_flags::VISIBLE) | flag(w.minimized, win_flags::MINIMIZED)
                | flag(w.focused, win_flags::FOCUSED) | flag(w.covered && w.ordered, win_flags::COVERED);
            *to = abi::WinInfo { id: w.id, flags, width: w.width, height: w.height };
        }
        app.windows.len()
    }).ok_or(Errno::ENOENT.into())
}

/// The target for the next frame: always the same one, with the last frame in it.
pub fn acquire(id: u64, _timeout_ns: u64) -> Result<abi::Acquire, Error> {
    let (view, commit) = with(id, |w| (w.view.clone(), w.commit))?;
    view::use_screen(view.id());
    Ok(abi::Acquire { base: commit, replay_full: 1, ..abi::Acquire::default() })
}

/// Show what the target holds.
pub fn commit(id: u64, _buffer: u32, _damage: &[abi::Rect], meta: Option<&abi::Meta>) -> Result<abi::Commit, Error> {
    let done = with(id, |w| {
        w.commit += 1;
        w.pixels += 1;
        if let Some(meta) = meta {
            w.meta = *meta;
        }
        w.unseen = true;
        abi::Commit { commit_id: w.commit, pixel_gen: w.pixels }
    })?;
    show(id)?;
    Ok(done)
}

/// Put the last frame on the screen, if it is not there and somebody could see it.
pub(super) fn show(id: u64) -> Result<(), Error> {
    let (layer, window, target, size, first, hidden, together) = with(id, |w| {
        let first = !core::mem::replace(&mut w.ordered, true);
        (w.layer.clone(), w.window.clone(), w.target, (w.width, w.height), first, w.minimized || w.covered, w.together)
    })?;
    if hidden && !first {
        return Ok(());
    }
    view::size_layer(layer.id(), size.0, size.1);
    let shown = gpu::show(target, layer.id(), together).map_err(|e| Error::Os(Errno::from_raw(-e)))?;
    with(id, |w| {
        w.unseen = !shown;
        w.shown = size;
    })?;
    if first {
        pool(|| {
            msg![window.id(), "makeKeyAndOrderFront:", NIL];
            let app = msg![class!("NSApplication"), "sharedApplication"; Id];
            msg![app, "activateIgnoringOtherApps:", true];
        });
    }
    Ok(())
}
/// The window can be seen again.
pub(super) fn seen(view: Id) {
    if let Some((id, true)) = with_view(view, |w| (w.id, w.unseen)) {
        let _ = show(id);
    }
}

pub fn commit_no_change(id: u64, meta: Option<&abi::Meta>) -> Result<u64, Error> {
    with(id, |w| {
        w.commit += 1;
        if let Some(meta) = meta {
            w.meta = *meta;
        }
        w.commit
    })
}

pub fn read_meta(id: u64) -> Result<(u64, abi::Meta), Error> {
    with(id, |w| (w.commit, w.meta))
}

/// Give the window a target of another size, which holds the old frame where both reach. The window
/// itself changes too, unless the user has changed it already.
pub fn resize(id: u64, width: u32, height: u32) -> Result<abi::Resize, Error> {
    let side = 1..=abi::limits::MAX_DIMENSION;
    if !side.contains(&width) || !side.contains(&height) {
        return Err(Errno::EINVAL.into());
    }
    let (old, window, view, scale) = with(id, |w| (w.target, w.window.clone(), w.view.clone(), w.scale))?;
    let new = target(width, height)?;
    let _ = gpu::carry_over(old, new);
    gpu::resource_destroy(old);
    with(id, |w| {
        (w.target, w.width, w.height) = (new, width, height);
        w.push(WindowEvent { width, height, ..event(kind::RESIZED) });
    })?;
    pool(|| {
        if view::pixels(view.id(), scale) != (width, height) {
            msg![window.id(), "setContentSize:", Size { width: f64::from(width) / f64::from(scale), height: f64::from(height) / f64::from(scale) }];
        }
    });
    Ok(abi::Resize { buffer: [new, 0, 0] })
}

/// Take the window's events. With `block` it waits for the first one, for at most `timeout_ns`, and
/// says `ETIMEDOUT` when none came.
pub fn read_events(id: u64, out: &mut [WindowEvent], block: bool, timeout_ns: u64) -> Result<usize, Error> {
    let began = now_ns();
    let until = if !block { 0 } else { began.saturating_add(timeout_ns) };
    // A look without waiting right after another one finds nothing new.
    let fresh = !block && with_app(|app| began.saturating_sub(app.last_turn) < 200_000).unwrap_or(false);
    let mut looked = fresh;
    loop {
        let count = with(id, |w| w.read(out))?;
        if count > 0 || (looked && !block) {
            return Ok(count);
        }
        if looked && now_ns() >= until {
            return Err(Errno::ETIMEDOUT.into());
        }
        turn(vec![id], Vec::new(), until);
        looked = true;
    }
}

/// A call about one window by its number in `abi::op`: a descriptor that stands for the window's
/// events in `io::poll_ns`.
pub fn with_id(op: u32, id: u64) -> Result<u64, Error> {
    use std::os::fd::IntoRawFd;
    with(id, |_| ())?;
    if op != abi::op::EVENT_FD {
        return Err(Errno::EINVAL.into());
    }
    // `poll` looks at the window's queue instead of at this descriptor.
    let fd = std::fs::File::open("/dev/null").map_err(Error::from)?.into_raw_fd();
    with_app(|app| app.descriptors.push((fd, id)));
    Ok(fd as u64)
}
pub(crate) fn forget_descriptor(fd: i32) {
    APP.try_with(|app| {
        if let Ok(mut app) = app.try_borrow_mut() {
            if let Some(app) = app.as_mut() {
                app.descriptors.retain(|(known, _)| *known != fd);
            }
        }
    }).ok();
}

pub(crate) fn poll(fds: &mut [PollFd], timeout_ns: Option<u64>) -> Result<usize, Error> {
    let of = |fd: i32| with_app(|app| app.descriptors.iter().find(|(known, _)| *known == fd).map(|&(_, id)| id)).flatten();
    let windows: Vec<Option<u64>> = fds.iter().map(|fd| of(fd.fd)).collect();
    if !turns::is_main_thread() || windows.iter().all(Option::is_none) {
        return io::poll_plain(fds, timeout_ns);
    }
    let until = timeout_ns.map_or(u64::MAX, |ns| now_ns().saturating_add(ns));
    let others: Vec<PollFd> = fds.iter().zip(&windows).filter(|(_, w)| w.is_none()).map(|(fd, _)| *fd).collect();
    let mut looked = false;
    loop {
        let mut state = others.clone();
        let mut ready = if state.is_empty() { 0 } else { io::poll_plain(&mut state, Some(0))? };
        let mut state = state.iter();
        for (fd, window) in fds.iter_mut().zip(&windows) {
            fd.revents = match window {
                None => state.next().map_or(0, |s| s.revents),
                Some(id) if with(*id, |w| !w.queue.is_empty()).unwrap_or(true) => {
                    ready += 1;
                    io::poll_events::POLLIN
                }
                Some(_) => 0,
            };
        }
        if ready > 0 || (looked && now_ns() >= until) {
            return Ok(ready);
        }
        turn(windows.iter().flatten().copied().collect(), others.clone(), until);
        looked = true;
    }
}

/// When to draw the frame after one that was drawn at `last`: at a tick of the window's screen.
pub fn next_frame_ns(id: u64, last: u64) -> u64 {
    const STEADY: u64 = 16_000_000;
    let now = now_ns();
    let found = with(id, |w| {
        w.frame_asked = now;
        (w.link.clone(), w.view.clone(), w.tick, w.period)
    });
    let Ok((link, view, tick, period)) = found else { return last.saturating_add(STEADY) };
    match link {
        Some(link) => msg![link.id(), "setPaused:", false],
        None => {
            let link = pool(|| Own::share(view::link(view.id())));
            let _ = with(id, |w| w.link = link);
        }
    }
    if tick == 0 || period == 0 || now.saturating_sub(tick) > 1_000_000_000 {
        return last.saturating_add(STEADY);
    }
    // The first tick that is more than half a period after the last frame.
    let after = last + period / 2;
    if after < tick { tick } else { tick + (after - tick).div_ceil(period).max(1) * period }
}

/// The scale of the screen that the window is on.
pub fn scale(id: u64) -> u32 {
    with(id, |w| w.scale).unwrap_or(1)
}

/// Have the window get a touchpad's movement as `more::kind::SCROLL_FINE`, rather than as the steps of
/// a wheel.
pub fn set_fine_scroll(id: u64, fine: bool) -> Result<(), Error> {
    with(id, |w| w.fine = fine)
}

/// Say where text goes in, for the windows that an input method opens beside it.
pub fn set_caret(id: u64, caret: abi::Rect) -> Result<(), Error> {
    with(id, |w| w.caret = caret)
}

/// The program has no use for the key press of this number, which had Command held: the menus get it.
pub fn leave(serial: u64) {
    with_app(|app| {
        app.passed_on = app.chord.take_if(|(number, _)| *number == serial).map(|(_, event)| event).or(app.passed_on.take());
    });
}

/// Fill the screen with the window, or end that.
pub fn set_full_screen(id: u64, full: bool) -> Result<(), Error> {
    let window = with(id, |w| w.window.clone())?;
    const FULL_SCREEN: usize = 1 << 14;
    if (msg![window.id(), "styleMask"; usize] & FULL_SCREEN != 0) != full {
        pool(|| msg![window.id(), "toggleFullScreen:", NIL]);
    }
    Ok(())
}
