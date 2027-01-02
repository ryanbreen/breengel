//! The menu bar: what every Mac program has there, and the menus of the window that has the keyboard. An
//! item that every program has does what its keys do, so that a program hears of both in the same way, as a
//! key. One of the program's own comes as `kind::MENU`.

use core::cell::RefCell;

use super::objc::{string, text, ClassBuilder, Id, Own, Sel, NIL};
use super::view::{choose, methods, passed_on, push};
use super::window::event;
use crate::shared::more::{kind, MenuEntry, MenuList};
use crate::window_abi::modifier::{ALT, CTRL, SHIFT, SUPER};
use crate::window_abi::WindowEvent;

const SHIFT_KEY: usize = 1 << 17;
const CONTROL_KEY: usize = 1 << 18;
const OPTION_KEY: usize = 1 << 19;
const COMMAND_KEY: usize = 1 << 20;

/// The name that the menus have for the program: its bundle's, or its file's.
fn program() -> String {
    let info = msg![msg![class!("NSBundle"), "mainBundle"; Id], "objectForInfoDictionaryKey:", string("CFBundleName"); Id];
    match super::objc::text(info) {
        name if name.is_empty() => super::objc::text(msg![msg![class!("NSProcessInfo"), "processInfo"; Id], "processName"; Id]),
        name => name,
    }
}

/// The bar, and what the program's menus change in it.
#[derive(Default)]
struct Bar {
    bar: Option<Own>,
    /// The program's menus, as they are there now.
    shown: Vec<MenuList>,
    /// The menus that every program has and that take items of the program, by their titles.
    menus: Vec<(&'static str, Own)>,
    /// The items of Edit that every program has, each with its key, and the keys held with it. One gives way to
    /// one of the program with the same key.
    common: Vec<(Own, &'static str, usize)>,
    /// The program's: each with the menu that it is in.
    own: Vec<(Own, Own)>,
}
thread_local! {
    static BAR: RefCell<Bar> = RefCell::default();
}

pub(super) fn install(app: Id) {
    let bar = new_menu("");
    let name = program();

    let menu = add(bar, &name);
    item(menu, &format!("About {name}"), sel!("orderFrontStandardAboutPanel:"), "", 0);
    line(menu);
    let services = add(menu, "Services");
    msg![app, "setServicesMenu:", services];
    line(menu);
    item(menu, &format!("Hide {name}"), sel!("hide:"), "h", COMMAND_KEY);
    item(menu, "Hide Others", sel!("hideOtherApplications:"), "h", COMMAND_KEY | OPTION_KEY);
    item(menu, "Show All", sel!("unhideAllApplications:"), "", 0);
    line(menu);
    item(menu, &format!("Quit {name}"), sel!("terminate:"), "q", COMMAND_KEY);

    let file = add(bar, "File");
    item(file, "Close", sel!("performClose:"), "w", COMMAND_KEY);

    let edit = add(bar, "Edit");
    let mut common = Vec::new();
    for (title, action, key, held) in [
        ("Undo", sel!("undo:"), "z", COMMAND_KEY),
        ("Redo", sel!("redo:"), "z", COMMAND_KEY | SHIFT_KEY),
        ("Cut", sel!("cut:"), "x", COMMAND_KEY),
        ("Copy", sel!("copy:"), "c", COMMAND_KEY),
        ("Paste", sel!("paste:"), "v", COMMAND_KEY),
        ("Select All", sel!("selectAll:"), "a", COMMAND_KEY),
    ] {
        if title == "Cut" {
            line(edit);
        }
        common.extend(Own::share(item(edit, title, action, key, held)).map(|item| (item, key, held)));
    }

    let view = add(bar, "View");
    item(view, "Enter Full Screen", sel!("toggleFullScreen:"), "f", COMMAND_KEY | CONTROL_KEY);

    let menu = add(bar, "Window");
    let window = menu;
    item(menu, "Minimize", sel!("performMiniaturize:"), "m", COMMAND_KEY);
    item(menu, "Zoom", sel!("performZoom:"), "", 0);
    line(menu);
    item(menu, "Bring All to Front", sel!("arrangeInFront:"), "", 0);
    msg![app, "setWindowsMenu:", menu];

    let menu = add(bar, "Help");
    msg![app, "setHelpMenu:", menu];
    msg![app, "setMainMenu:", bar];

    let menus = [("File", file), ("Edit", edit), ("View", view), ("Window", window), ("Help", menu)];
    BAR.set(Bar {
        bar: Own::share(bar),
        menus: menus.into_iter().filter_map(|(title, menu)| Some((title, Own::share(menu)?))).collect(),
        common,
        ..Bar::default()
    });
}

/// Have the bar show these menus of the program. One with a title that the bar has already goes into that
/// menu: above what is there, or below it in Edit, Window, and Help. AppKit adds to Edit, and that stays last. Others
/// stand before Window.
pub(super) fn show(menus: &[MenuList]) {
    let same = BAR.with_borrow(|bar| bar.shown == menus);
    if same {
        return;
    }
    // AppKit may ask an item something meanwhile, and so the bar is not borrowed while it works.
    let mut bar = BAR.take();
    for (menu, item) in bar.own.drain(..) {
        msg![menu.id(), "removeItem:", item.id()];
    }
    let Some(top) = bar.bar.clone() else { return };
    let uses = |key: &str, held: usize| {
        menus.iter().flat_map(|m| &m.entries).any(|e| e.id != 0 && mask(e.held) == held && e.key.is_some_and(|k| key.chars().eq([k])))
    };
    // First, as AppKit takes the key from the second of two items that have the same one.
    for (item, key, held) in &bar.common {
        let gone = uses(key, *held);
        msg![item.id(), "setHidden:", gone];
        msg![item.id(), "setKeyEquivalent:", string(if gone { "" } else { key })];
    }
    // In a program whose own item has Command W, for a tab say, the window has Shift with it.
    if let Some((_, file)) = bar.menus.first() {
        let at = msg![file.id(), "indexOfItemWithTarget:andAction:", NIL, sel!("performClose:"); isize];
        if at >= 0 {
            let held = if uses("w", COMMAND_KEY) { COMMAND_KEY | SHIFT_KEY } else { COMMAND_KEY };
            msg![msg![file.id(), "itemAtIndex:", at; Id], "setKeyEquivalentModifierMask:", held];
        }
    }
    for menu in menus {
        let known = bar.menus.iter().find(|(title, _)| *title == menu.title).map(|(title, menu)| (*title, menu.clone()));
        let (title, into) = match known {
            Some(known) => known,
            None => {
                let Some(new) = Own::share(new_menu(&menu.title)) else { continue };
                let holder = msg![msg![class!("NSMenuItem"), "new"; Id], "autorelease"; Id];
                msg![holder, "setTitle:", string(&menu.title)];
                msg![holder, "setSubmenu:", new.id()];
                let end = bar.menus.iter().find(|(title, _)| *title == "Window");
                let end = end.map_or(-1, |(_, window)| msg![top.id(), "indexOfItemWithSubmenu:", window.id(); isize]);
                msg![top.id(), "insertItem:atIndex:", holder, if end < 0 { msg![top.id(), "numberOfItems"; isize] } else { end }];
                bar.own.extend(Own::share(holder).map(|holder| (top.clone(), holder)));
                ("", new)
            }
        };
        let mut there = msg![into.id(), "numberOfItems"; isize];
        if let Some((last, ..)) = bar.common.last().filter(|_| title == "Edit") {
            there = msg![into.id(), "indexOfItem:", last.id(); isize] + 1;
        }
        let below = matches!(title, "Edit" | "Window" | "Help");
        let mut items: Vec<Id> = menu.entries.iter().map(entry).collect();
        if there > 0 && !items.is_empty() {
            let between = msg![class!("NSMenuItem"), "separatorItem"; Id];
            items.insert(if below { 0 } else { items.len() }, between);
        }
        let from = if below { there } else { 0 };
        for (at, item) in (from..).zip(items) {
            msg![into.id(), "insertItem:atIndex:", item, at];
            bar.own.extend(Own::share(item).map(|item| (into.clone(), item)));
        }
    }
    bar.shown = menus.to_vec();
    BAR.set(bar);
}

/// The keys of `abi::modifier` in AppKit's bits.
fn mask(held: u32) -> usize {
    [(SHIFT, SHIFT_KEY), (CTRL, CONTROL_KEY), (ALT, OPTION_KEY), (SUPER, COMMAND_KEY)].into_iter().filter(|(bit, _)| held & bit != 0).map(|(_, key)| key).sum()
}

/// An item of the program's, which AppKit owns.
fn entry(entry: &MenuEntry) -> Id {
    if entry.id == 0 {
        return msg![class!("NSMenuItem"), "separatorItem"; Id];
    }
    let item = msg![class!("NSMenuItem"), "alloc"; Id];
    // Without an action it is dimmed.
    let action = if entry.enabled { sel!("chosen:") } else { core::ptr::null() };
    let key = entry.key.map(String::from).unwrap_or_default();
    let item = msg![item, "initWithTitle:action:keyEquivalent:", string(&entry.title), action, string(&key); Id];
    msg![item, "setKeyEquivalentModifierMask:", mask(entry.held)];
    msg![item, "setTag:", entry.id as isize];
    msg![item, "setState:", isize::from(entry.checked)];
    msg![item, "autorelease"; Id]
}

/// The user chose an item of the program's. A key that the program has heard, and had no use for, chooses it
/// only where it is a key that the user gave it in the system's settings, and the program does not know.
extern "C" fn chosen(view: Id, _: Sel, item: Id) {
    if !passed_on() || !text(msg![item, "userKeyEquivalent"; Id]).is_empty() {
        push(view, WindowEvent { button: msg![item, "tag"; isize] as u32, ..event(kind::MENU) });
    }
}

fn new_menu(title: &str) -> Id {
    let menu = msg![msg![class!("NSMenu"), "alloc"; Id], "initWithTitle:", string(title); Id];
    msg![menu, "autorelease"; Id]
}
fn add(to: Id, title: &str) -> Id {
    let menu = new_menu(title);
    let holder = item(to, title, core::ptr::null(), "", 0);
    msg![holder, "setSubmenu:", menu];
    menu
}
fn item(menu: Id, title: &str, action: Sel, key: &str, held: usize) -> Id {
    let item = msg![menu, "addItemWithTitle:action:keyEquivalent:", string(title), action, string(key); Id];
    msg![item, "setKeyEquivalentModifierMask:", held];
    item
}
fn line(menu: Id) -> Id {
    let line = msg![class!("NSMenuItem"), "separatorItem"; Id];
    msg![menu, "addItem:", line];
    line
}

extern "C" fn undo(view: Id, _: Sel, _: Id) {
    choose(view, 'z', 44, SUPER);
}
extern "C" fn redo(view: Id, _: Sel, _: Id) {
    choose(view, 'z', 44, SUPER | SHIFT);
}
extern "C" fn cut(view: Id, _: Sel, _: Id) {
    choose(view, 'x', 45, SUPER);
}
extern "C" fn copy(view: Id, _: Sel, _: Id) {
    choose(view, 'c', 46, SUPER);
}
extern "C" fn paste(view: Id, _: Sel, _: Id) {
    choose(view, 'v', 47, SUPER);
}
extern "C" fn select_all(view: Id, _: Sel, _: Id) {
    choose(view, 'a', 30, SUPER);
}

/// The view's answers to the items.
pub(super) fn actions(class: ClassBuilder) -> ClassBuilder {
    methods![class;
        "chosen:" c"v@:@" chosen;
        "undo:" c"v@:@" undo;
        "redo:" c"v@:@" redo;
        "cut:" c"v@:@" cut;
        "copy:" c"v@:@" copy;
        "paste:" c"v@:@" paste;
        "selectAll:" c"v@:@" select_all;
    ]
}
