//! Windows: AppKit's, each with one target that its frames are drawn into.
//!
//! The program's side of this module makes windows, shows frames, and waits for events; `view` is
//! AppKit's side, which puts events into the windows' queues. Both are on the main thread, in turns
//! (`turns`). No message goes to AppKit while `APP` is borrowed: it may call `view` before it returns.

use core::cell::RefCell;
use core::ffi::c_void;

use super::frames::Frames;
use super::objc::{pool, string, Id, Own, Point, Rect, Size, NIL};
use super::queue::Queue;
use super::runloop::{default_mode, Alarm, Watched};
use super::ui_clock::real_now_ns as now_ns;
use super::{desktop, gpu, menu, tree, turns, view};
use crate::basic::{errno::Errno, error::Error, io::{self, PollFd}};

/// The words in which windows are spoken of.
pub mod abi {
    pub use crate::window_abi::*;
}
pub use crate::shared::more;
use abi::{event_kind as kind, win_flags, Plain, WindowEvent};

pub(super) struct Win {
    pub id: u64,
    pub window: Own,
    pub view: Own,
    pub layer: Own,
    frames: Frames,
    /// Device pixels to the point.
    pub scale: u32,
    queue: Queue,
    commit: u64,
    pixels: u64,
    meta: abi::Meta,
    /// Whether it was ordered on the screen.
    ordered: bool,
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
    menus: Vec<more::MenuList>,
    pub shown_tree: tree::Shown,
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
    /// The menus that the bar should have, when they are others than it has.
    menus: Option<Vec<more::MenuList>>,
    ending: Ending,
    /// What belonged to windows that are closed. AppKit may be inside one of their calls still, so
    /// they live until it is back in its own loop.
    pub gone: Vec<Own>,
}

/// Whether the program was asked to end, and whether AppKit waits for what it decides.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    No,
    Asked,
    Waits,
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
        self.queue.push(event);
    }
    pub fn push_all(&mut self, parts: Vec<WindowEvent>) {
        self.queue.push_all(parts);
    }
    /// The size of its target.
    pub fn size(&self) -> (u32, u32) {
        self.frames.size
    }
    /// Whether a frame is to be shown that somebody would see.
    pub fn owes(&self) -> bool {
        self.ordered && !self.minimized && !self.covered && self.frames.waiting().is_some()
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
    let app = view::application();
    loop {
        pool(|| {
            drop(with_app(|app| core::mem::take(&mut app.gone)));
            if let Some(event) = with_app(|app| app.passed_on.take()).flatten() {
                view::pass_on(&event);
            }
            // Here no menu is open, which the user would see change.
            if let Some(menus) = with_app(|app| app.menus.take()).flatten() {
                menu::show(&menus);
            }
            let over = over();
            // All that is there already comes in before the program goes on.
            let until = if over { msg![class!("NSDate"), "distantPast"; Id] } else { msg![class!("NSDate"), "distantFuture"; Id] };
            const ANY: u64 = u64::MAX;
            let event = msg![app, "nextEventMatchingMask:untilDate:inMode:dequeue:", ANY, until, default_mode(), true; Id];
            if !event.is_null() {
                view::send(app, event);
            } else if over {
                turns::to_program();
            }
        });
    }
}

/// Have AppKit's own loop go around once, when everything that it is inside of is done: an event for
/// nobody ends its wait there.
fn go_around() {
    const FOR_THE_PROGRAM: usize = 15;
    pool(|| {
        let event = msg![class!("NSEvent"), "otherEventWithType:location:modifierFlags:timestamp:windowNumber:context:subtype:data1:data2:",
            FOR_THE_PROGRAM, Point::default(), 0usize, 0.0f64, 0isize, NIL, 0i16, 0isize, 0isize; Id];
        msg![view::application(), "postEvent:atStart:", event, false];
    });
}

/// Let AppKit work until something of `windows` or `fds` comes, or `until`, or until it wants the
/// program to draw.
fn turn(windows: Vec<u64>, fds: Vec<PollFd>, until: u64) {
    let watched: Vec<Watched> = fds.iter()
        .filter_map(|fd| Watched::new(fd.fd, fd.events & io::poll_events::POLLIN != 0, fd.events & io::poll_events::POLLOUT != 0))
        .collect();
    gpu::flush();
    let ended = with_app(|app| {
        app.waiting = Waiting { windows, until, fds };
        app.alarm.set((until != u64::MAX).then(|| until.saturating_sub(now_ns())));
        app.windows.is_empty()
    });
    // A program that was asked to end, and has no window left, has nothing to ask the user any more.
    if ended == Some(true) {
        decide(true);
    }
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
        let app = view::application();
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
            menus: None,
            ending: Ending::No,
            gone: Vec::new(),
        }));
        msg![app, "finishLaunching"];
    });
    Ok(())
}

// ── The program's side ───────────────────────────────────────────────────────────────────────────

/// The pages that a test reads a window's tree from. A Mac has none: its programs read `show_tree`'s elements.
pub struct Trees;
impl Trees {
    pub fn of(_window: &abi::Create) -> Result<Self, Error> {
        Ok(Self)
    }
    /// How many readers the window's tree has: one, as soon as another program has asked for it.
    pub fn readers(&self) -> u64 {
        tree::read().into()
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
        let mut queue = Queue::default();
        queue.push_all(core::mem::take(&mut app.files));
        app.windows.push(Win {
            id: app.ids, window, view, layer: layer.clone(), frames: Frames::new(target, (width, height)), scale,
            queue, commit: 0, pixels: 0, meta: abi::Meta::ZERO,
            ordered: false, covered: false, minimized: false, focused: false, shown: (0, 0), together: false,
            cursor: 0, fine: false, owed: (0.0, 0.0), caret: abi::Rect::default(), typing: Default::default(), menus: Vec::new(), shown_tree: Default::default(), tick: 0, period: 0, link: None, frame_asked: 0,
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
    let Win { window, view, layer, link, frames, shown_tree, .. } = gone;
    with_app(|app| app.gone.extend([window, view, layer].into_iter().chain(link).chain(shown_tree.objects())));
    go_around();
    frames.all().for_each(|target| _ = gpu::resource_destroy(target));
    Ok(0)
}

/// The program's windows, and how many there are.
pub fn list(out: &mut [abi::WinInfo]) -> Result<usize, Error> {
    with_app(|app| {
        for (to, w) in out.iter_mut().zip(&app.windows) {
            let flag = |on: bool, flag| if on { flag } else { 0 };
            let flags = win_flags::REGISTERED | flag(!w.minimized, win_flags::VISIBLE) | flag(w.minimized, win_flags::MINIMIZED)
                | flag(w.focused, win_flags::FOCUSED) | flag(w.covered && w.ordered, win_flags::COVERED);
            let (width, height) = w.size();
            *to = abi::WinInfo { id: w.id, flags, width, height };
        }
        app.windows.len()
    }).ok_or(Errno::ENOENT.into())
}

/// The target for the next frame: always the same one, with the last frame in it.
pub fn acquire(id: u64, _timeout_ns: u64) -> Result<abi::Acquire, Error> {
    let (view, commit, waits) = with(id, |w| (w.view.clone(), w.commit, w.frames.begin().then(|| (w.frames.target, w.size()))))?;
    view::use_screen(view.id());
    if let Some((from, (width, height))) = waits {
        // Without room for the copy, nothing is shown before the program commits.
        if let Ok(copy) = target(width, height) {
            if gpu::carry_over(from, copy).is_ok() {
                with(id, |w| w.frames.keep(copy))?;
            } else {
                gpu::resource_destroy(copy);
            }
        }
    }
    Ok(abi::Acquire { base: commit, replay_full: 1, ..abi::Acquire::default() })
}

/// Show what the target holds.
pub fn commit(id: u64, _buffer: u32, _damage: &[abi::Rect], meta: Option<&abi::Meta>) -> Result<abi::Commit, Error> {
    let (done, old) = with(id, |w| {
        w.commit += 1;
        w.pixels += 1;
        if let Some(meta) = meta {
            w.meta = *meta;
        }
        (abi::Commit { commit_id: w.commit, pixel_gen: w.pixels }, w.frames.commit())
    })?;
    old.map(gpu::resource_destroy);
    show(id)?;
    Ok(done)
}

/// Put the last committed frame on the screen, if it is not there and somebody could see it. When the
/// screen has no room for it, it is tried again with the screen's next picture.
fn show(id: u64) -> Result<(), Error> {
    let (layer, window, frame, first, together) = with(id, |w| {
        let frame = w.frames.waiting().filter(|_| !w.ordered || w.owes());
        (w.layer.clone(), w.window.clone(), frame, !w.ordered, w.together)
    })?;
    let Some((target, size)) = frame else { return Ok(()) };
    view::size_layer(layer.id(), size.0, size.1);
    let shown = gpu::show(target, layer.id(), together);
    if shown != Ok(false) {
        let old = with(id, |w| w.frames.settled())?;
        old.map(gpu::resource_destroy);
    }
    let shown = shown.map_err(|e| Error::Os(Errno::from_raw(-e)))?;
    with(id, |w| {
        w.ordered = true;
        if shown {
            w.shown = size;
        }
    })?;
    if first {
        pool(|| {
            msg![window.id(), "makeKeyAndOrderFront:", NIL];
            msg![view::application(), "activateIgnoringOtherApps:", true];
        });
    }
    if !shown {
        run_link(id)?;
    }
    Ok(())
}
/// The window can be seen again, or the screen has its next picture: show what waits for it.
pub(super) fn catch_up(view: Id) {
    let owes = with_view(view, |w| w.owes().then_some(w.id)).flatten();
    if let Some(id) = owes.filter(|&id| show(id).is_err()) {
        // The frame is lost with the device. The program draws it again, as for a new size.
        let _ = with(id, |w| {
            let (width, height) = w.size();
            w.push(WindowEvent { width, height, ..event(kind::RESIZE_REQUESTED) });
        });
    }
}
/// Have the view hear the ticks of its screen.
fn run_link(id: u64) -> Result<(), Error> {
    let (link, view) = with(id, |w| (w.link.clone(), w.view.clone()))?;
    match link {
        Some(link) => msg![link.id(), "setPaused:", false],
        None => {
            let link = pool(|| Own::share(view::link(view.id())));
            with(id, |w| w.link = link)?;
        }
    }
    Ok(())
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
    let (old, window, view, scale) = with(id, |w| (w.frames.target, w.window.clone(), w.view.clone(), w.scale))?;
    let new = target(width, height)?;
    let _ = gpu::carry_over(old, new);
    let free = with(id, |w| {
        w.push(WindowEvent { width, height, ..event(kind::RESIZED) });
        w.frames.replace(new, (width, height))
    })?;
    free.map(gpu::resource_destroy);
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
        let count = with(id, |w| w.queue.read(out))?;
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
    // A program without a window is still one that the user, or the end of the session, can end.
    let none_left = with_app(|app| app.windows.is_empty()).unwrap_or(false);
    if !turns::is_main_thread() || (windows.iter().all(Option::is_none) && !none_left) {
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
        (w.tick, w.period)
    });
    let Ok((tick, period)) = found else { return last.saturating_add(STEADY) };
    let _ = run_link(id);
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

/// Whether the system shows a window's menus, in a bar that is not the window's.
pub const HAS_MENUS: bool = true;

/// The window's menus. The menu bar has them while the window has the keyboard, among the items that every
/// Mac program has (`menu`).
pub fn set_menus(id: u64, menus: Vec<more::MenuList>) -> Result<(), Error> {
    let view = with(id, |w| {
        let other = w.menus != menus;
        w.menus = menus;
        other.then(|| w.view.clone())
    })?;
    if let Some(view) = view {
        let alone = with_app(|app| app.windows.len() == 1).unwrap_or(false);
        if alone || with(id, |w| w.focused)? {
            show_menus(view.id());
        }
    }
    Ok(())
}
/// The bar gets the menus of this view's window.
pub(super) fn show_menus(view: Id) {
    let menus = with_view(view, |w| w.menus.clone());
    with_app(|app| app.menus = menus);
    go_around();
}

/// What the window shows with its next frame, each element after its parent, for programs that read the screen.
/// It is worth making only while `Trees::readers` is not 0.
pub fn show_tree(id: u64, elements: Vec<more::Element>) -> Result<(), Error> {
    let view = with(id, |w| w.view.clone())?;
    pool(|| tree::show(view.id(), elements));
    Ok(())
}

/// The program has no use for the key press of this number, which had Command held: the menus get it.
pub fn leave(serial: u64) {
    let passes = with_app(|app| {
        let event = app.chord.take_if(|(number, _)| *number == serial).map(|(_, event)| event);
        event.map(|event| app.passed_on = Some(event)).is_some()
    });
    if passes == Some(true) {
        go_around();
    }
}

/// The user, or the end of the session, wants the program to end: each of its windows is asked to close.
/// What to answer AppKit at once.
pub(super) fn ask_to_end() -> Answer {
    with_app(|app| {
        app.ending = Ending::Asked;
        app.ask();
    });
    // Most programs close their windows now, and end.
    if turns::on_appkit() {
        turns::to_program();
    }
    let (answer, shows, window) = with_app(|app| {
        let window = app.windows.first().map(|w| w.window.clone());
        let answer = match app.ending {
            _ if window.is_none() => Answer::Now,
            // It was decided already.
            Ending::No => Answer::No,
            _ => Answer::Later,
        };
        if answer == Answer::Later {
            app.ending = Ending::Waits;
        }
        (answer, app.windows.iter().any(|w| !w.minimized), window)
    }).unwrap_or((Answer::Now, true, None));
    // It may ask the user something, in a window that has to be seen for that.
    if let Some(window) = window {
        if !shows {
            msg![window.id(), "deminiaturize:", NIL];
        }
        msg![view::application(), "activateIgnoringOtherApps:", true];
    }
    answer
}
/// Ask once more while AppKit waits for the answer. False when it does not.
pub(super) fn ask_again() -> bool {
    with_app(|app| {
        let waits = app.ending == Ending::Waits;
        if waits {
            app.ask();
        }
        waits
    }).unwrap_or(false)
}
impl App {
    fn ask(&mut self) {
        for w in &mut self.windows {
            w.push(event(kind::CLOSE_REQUESTED));
        }
    }
}
/// AppKit's `NSApplicationTerminateReply`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Answer {
    No,
    Now,
    Later,
}
/// Tell AppKit what came of the request to end, if it waits for that.
fn decide(end: bool) {
    let before = with_app(|app| {
        let before = core::mem::replace(&mut app.ending, Ending::No);
        // A key that came while the request was open, such as a second Command Q, was part of it.
        if before != Ending::No {
            app.passed_on = None;
        }
        before
    });
    if before == Some(Ending::Waits) {
        pool(|| msg![view::application(), "replyToApplicationShouldTerminate:", end]);
    }
}
/// The program was asked to end, and goes on: the user decided so. The end of the session stops there.
pub fn stay() {
    decide(false);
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
