//! The menu bar: what every Mac program has there. An item does what its keys do, so that a program
//! hears of both in the same way, as a key.

use super::objc::{string, ClassBuilder, Id, Sel, NIL};
use super::view::{methods, strike};
use crate::window_abi::modifier::{SHIFT, SUPER};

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

    let menu = add(bar, "File");
    item(menu, "Close", sel!("performClose:"), "w", COMMAND_KEY);

    let menu = add(bar, "Edit");
    item(menu, "Undo", sel!("undo:"), "z", COMMAND_KEY);
    item(menu, "Redo", sel!("redo:"), "z", COMMAND_KEY | SHIFT_KEY);
    line(menu);
    item(menu, "Cut", sel!("cut:"), "x", COMMAND_KEY);
    item(menu, "Copy", sel!("copy:"), "c", COMMAND_KEY);
    item(menu, "Paste", sel!("paste:"), "v", COMMAND_KEY);
    item(menu, "Select All", sel!("selectAll:"), "a", COMMAND_KEY);

    let menu = add(bar, "View");
    item(menu, "Enter Full Screen", sel!("toggleFullScreen:"), "f", COMMAND_KEY | CONTROL_KEY);

    let menu = add(bar, "Window");
    item(menu, "Minimize", sel!("performMiniaturize:"), "m", COMMAND_KEY);
    item(menu, "Zoom", sel!("performZoom:"), "", 0);
    line(menu);
    item(menu, "Bring All to Front", sel!("arrangeInFront:"), "", 0);
    msg![app, "setWindowsMenu:", menu];

    let menu = add(bar, "Help");
    msg![app, "setHelpMenu:", menu];
    msg![app, "setMainMenu:", bar];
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
fn line(menu: Id) {
    msg![menu, "addItem:", msg![class!("NSMenuItem"), "separatorItem"; Id]];
}

/// The view of the window in front.
pub(super) fn front(app: Id) -> Id {
    let window = msg![app, "keyWindow"; Id];
    let window = if window.is_null() { msg![app, "mainWindow"; Id] } else { window };
    let view = msg![window, "contentView"; Id];
    let ours = !view.is_null() && msg![view, "isKindOfClass:", super::view::class(); bool];
    if ours { view } else { NIL }
}
pub(super) fn quit(view: Id) {
    strike(view, 'q', 16, SUPER);
}

extern "C" fn undo(view: Id, _: Sel, _: Id) {
    strike(view, 'z', 44, SUPER);
}
extern "C" fn redo(view: Id, _: Sel, _: Id) {
    strike(view, 'z', 44, SUPER | SHIFT);
}
extern "C" fn cut(view: Id, _: Sel, _: Id) {
    strike(view, 'x', 45, SUPER);
}
extern "C" fn copy(view: Id, _: Sel, _: Id) {
    strike(view, 'c', 46, SUPER);
}
extern "C" fn paste(view: Id, _: Sel, _: Id) {
    strike(view, 'v', 47, SUPER);
}
extern "C" fn select_all(view: Id, _: Sel, _: Id) {
    strike(view, 'a', 30, SUPER);
}

/// The view's answers to the items.
pub(super) fn actions(class: ClassBuilder) -> ClassBuilder {
    methods![class;
        "undo:" c"v@:@" undo;
        "redo:" c"v@:@" redo;
        "cut:" c"v@:@" cut;
        "copy:" c"v@:@" copy;
        "paste:" c"v@:@" paste;
        "selectAll:" c"v@:@" select_all;
    ]
}
