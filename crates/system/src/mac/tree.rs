//! What a window shows, for VoiceOver and every other program that reads the screen: one object of AppKit's
//! accessibility for each element, a child of the window's view or of another element.
//!
//! Nothing is made before somebody asks. From then on the program hands over its elements with each frame, an
//! element keeps its object for as long as its key and its kind stay, and AppKit is told what changed.

use core::cell::Cell;
use std::collections::HashMap;
use std::sync::OnceLock;

use super::objc::{string, to_array, ClassBuilder, Id, NsRange, Own, Point, Rect, Sel, NIL};
use super::turns;
use super::view::{methods, push, yes};
use super::window::{event, with_app, with_view, Win};
use crate::shared::more::{act, kind, Element, Said};
use crate::window_abi::WindowEvent;

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    fn NSAccessibilityPostNotification(element: Id, name: Id);
}

thread_local! {
    /// Whether some program reads what this one shows.
    static READ: Cell<bool> = const { Cell::new(false) };
}
pub(super) fn read() -> bool {
    READ.get()
}

/// A window's elements, in the program's order: each after its parent.
#[derive(Default)]
pub(super) struct Shown {
    all: Vec<(Element, Own)>,
    /// Where the element of an object is in `all`.
    at: HashMap<usize, usize>,
}

impl Shown {
    pub fn objects(self) -> impl Iterator<Item = Own> {
        self.all.into_iter().map(|(_, own)| own)
    }
}

/// What an element does when it is asked to, and so which class its object is of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Does {
    Nothing,
    Press,
    Step,
    Edit,
}

/// AppKit's role and subrole for one of libbui's names, and what it does.
fn role(element: &Element) -> (&'static str, &'static str, Does) {
    use Does::*;
    match element.role {
        "button" => ("AXButton", "", Press),
        "checkbox" => ("AXCheckBox", "", Press),
        "switch" => ("AXCheckBox", "AXSwitch", Press),
        "radio" => ("AXRadioButton", "", Press),
        "tab" => ("AXRadioButton", "AXTabButton", Press),
        "tablist" => ("AXTabGroup", "", Nothing),
        "link" => ("AXLink", "", Press),
        "menuitem" => ("AXMenuItem", "", Press),
        "menu" => ("AXMenu", "", Nothing),
        "menubar" => ("AXToolbar", "", Nothing),
        "slider" => ("AXSlider", "", Step),
        "textfield" if matches!(element.value, Said::Secret(_)) => ("AXTextField", "AXSecureTextField", Edit),
        "textfield" => ("AXTextField", "", Edit),
        "terminal" => ("AXTextArea", "", Edit),
        "label" | "text" | "status" => ("AXStaticText", "", Nothing),
        "heading" => ("AXHeading", "", Nothing),
        "listitem" => ("AXStaticText", "", Press),
        "list" => ("AXList", "", Nothing),
        "image" => ("AXImage", "", Nothing),
        "progressbar" => ("AXProgressIndicator", "", Nothing),
        "scrollbar" => ("AXScrollBar", "", Nothing),
        "scrollthumb" => ("AXValueIndicator", "", Nothing),
        "splitter" => ("AXSplitter", "", Nothing),
        "tooltip" => ("AXHelpTag", "", Nothing),
        "page" => ("AXWebArea", "", Nothing),
        _ => ("AXGroup", "", Nothing),
    }
}

// ── From the program ─────────────────────────────────────────────────────────────────────────────

/// The program's elements of now, for the window of `view`.
pub(super) fn show(view: Id, elements: Vec<Element>) {
    let Some(old) = with_view(view, |w| core::mem::take(&mut w.shown_tree)) else { return };
    // AppKit is not called while the window is borrowed, so the new state is made beside it.
    let mut before: HashMap<String, (Element, Own)> = old.all.into_iter().map(|(element, own)| (element.key.clone(), (element, own))).collect();
    let mut new = Shown::default();
    let mut news: Vec<(Id, &'static str)> = Vec::new();
    let mut other = false;
    for element in elements {
        let kind = role(&element);
        let known = before.remove(&element.key).filter(|(was, _)| role(was) == kind);
        let own = match known {
            Some((was, own)) => {
                change(&own, &was, &element, &mut news);
                other |= was.bounds != element.bounds || was.parent != element.parent;
                own
            }
            None => {
                let Some(own) = Own::given(msg![class(kind.2), "new"; Id]) else { continue };
                msg![own.id(), "setAccessibilityRole:", string(kind.0)];
                if !kind.1.is_empty() {
                    msg![own.id(), "setAccessibilitySubrole:", string(kind.1)];
                }
                msg![own.id(), "setAccessibilityIdentifier:", string(&element.key)];
                set(&own, &element);
                if element.focused {
                    news.push((own.id(), "AXFocusedUIElementChanged"));
                }
                other = true;
                own
            }
        };
        new.at.insert(own.id() as usize, new.all.len());
        new.all.push((element, own));
    }
    other |= !before.is_empty();
    if other {
        let mut children: Vec<Vec<Id>> = vec![Vec::new(); new.all.len() + 1];
        for (element, own) in &new.all {
            let parent = element.parent.filter(|&p| p < new.all.len());
            children[parent.map_or(0, |p| p + 1)].push(own.id());
            msg![own.id(), "setAccessibilityParent:", parent.map_or(view, |p| new.all[p].1.id())];
        }
        for ((_, own), children) in new.all.iter().zip(&children[1..]) {
            msg![own.id(), "setAccessibilityChildren:", to_array(children)];
        }
    }
    with_view(view, |w| w.shown_tree = new);
    for (_, own) in before.values() {
        msg![own.id(), "setAccessibilityParent:", NIL];
        post(own.id(), "AXUIElementDestroyed");
    }
    if other {
        post(view, "AXLayoutChanged");
    }
    for (object, name) in news {
        post(object, name);
    }
    // AppKit may hold one of them in a call that it is inside of.
    with_app(|app| app.gone.extend(before.into_values().map(|(_, own)| own)));
}

fn post(object: Id, name: &str) {
    // SAFETY: an object that lives, and the name of a notification.
    unsafe { NSAccessibilityPostNotification(object, string(name)) };
}

/// Everything that AppKit keeps for a new element.
fn set(own: &Own, element: &Element) {
    label(own, element);
    value(own, element);
    msg![own.id(), "setAccessibilityEnabled:", element.enabled];
    msg![own.id(), "setAccessibilitySelected:", element.selected];
    if let Some(expanded) = element.expanded {
        msg![own.id(), "setAccessibilityExpanded:", expanded];
    }
}
/// What is other than it was, and whom to tell.
fn change(own: &Own, was: &Element, is: &Element, news: &mut Vec<(Id, &'static str)>) {
    if was.name != is.name {
        label(own, is);
        news.push((own.id(), "AXTitleChanged"));
    }
    if was.value != is.value || was.range != is.range || was.name != is.name {
        value(own, is);
        news.push((own.id(), "AXValueChanged"));
    }
    if was.selection != is.selection && is.selection.is_some() {
        news.push((own.id(), "AXSelectedTextChanged"));
    }
    if was.enabled != is.enabled {
        msg![own.id(), "setAccessibilityEnabled:", is.enabled];
    }
    if was.selected != is.selected {
        msg![own.id(), "setAccessibilitySelected:", is.selected];
    }
    if was.expanded != is.expanded {
        msg![own.id(), "setAccessibilityExpanded:", is.expanded.unwrap_or(false)];
    }
    if is.focused && !was.focused {
        news.push((own.id(), "AXFocusedUIElementChanged"));
    }
}
/// A text that only stands there says itself, and what it is called beside that. Everything else has a name.
fn label(own: &Own, element: &Element) {
    let says = role(element).0 == "AXStaticText" && !matches!(element.value, Said::Text(_));
    msg![own.id(), "setAccessibilityLabel:", if says || element.name.is_empty() { NIL } else { string(&element.name) }];
}
fn value(own: &Own, element: &Element) {
    let number = |n: f64| msg![class!("NSNumber"), "numberWithDouble:", n; Id];
    let value = match &element.value {
        Said::Text(text) if element.role == "link" => {
            msg![own.id(), "setAccessibilityURL:", msg![class!("NSURL"), "URLWithString:", string(text); Id]];
            NIL
        }
        Said::Text(text) => string(text),
        Said::Number(n) => number(*n),
        Said::Secret(length) => string(&"\u{2022}".repeat(*length)),
        Said::Nothing if role(element).0 == "AXStaticText" => string(&element.name),
        Said::Nothing => NIL,
    };
    msg![own.id(), "setAccessibilityValue:", value];
    if let Some((least, most)) = element.range {
        msg![own.id(), "setAccessibilityMinValue:", number(least)];
        msg![own.id(), "setAccessibilityMaxValue:", number(most)];
    }
}

// ── From AppKit ──────────────────────────────────────────────────────────────────────────────────

/// Use the element of an object, and its window.
fn with<R>(object: Id, f: impl FnOnce(&Win, &Element) -> R) -> Option<R> {
    with_app(|app| {
        app.windows.iter().find_map(|w| w.shown_tree.at.get(&(object as usize)).map(|&at| (w, &w.shown_tree.all[at].0))).map(|(w, element)| f(w, element))
    }).flatten()
}

/// A rectangle of the view's device pixels as one of the screen's points.
fn on_screen(view: Id, scale: u32, bounds: crate::window_abi::Rect) -> Rect {
    let part = |v: i32| f64::from(v) / f64::from(scale);
    let at = Rect::new(part(bounds.x), part(bounds.y), part(bounds.w), part(bounds.h));
    let at = msg![view, "convertRect:toView:", at, NIL; Rect];
    msg![msg![view, "window"; Id], "convertRectToScreen:", at; Rect]
}
extern "C" fn frame(object: Id, _: Sel) -> Rect {
    with(object, |w, element| (w.view.id(), w.scale, element.bounds)).map_or(Rect::default(), |(view, scale, bounds)| on_screen(view, scale, bounds))
}
extern "C" fn is_focused(object: Id, _: Sel) -> bool {
    with(object, |_, element| element.focused).unwrap_or(false)
}
extern "C" fn focus(object: Id, _: Sel, on: bool) {
    if on {
        ask(object, act::FOCUS);
    }
}
/// The program hears what somebody asks of an element, by its key.
fn ask(object: Id, what: u32) -> bool {
    let Some((view, key)) = with(object, |w, element| (w.view.id(), element.enabled.then(|| element.key.clone()))) else { return false };
    let Some(key) = key else { return false };
    let mut asked = WindowEvent { button: what, ..event(kind::ACT) };
    asked.set_text(&key);
    let whole = asked.text_len as usize == key.len();
    if whole {
        push(view, asked);
    }
    whole
}
extern "C" fn press(object: Id, _: Sel) -> bool {
    ask(object, act::PRESS)
}
extern "C" fn increment(object: Id, _: Sel) -> bool {
    ask(object, act::INCREMENT)
}
extern "C" fn decrement(object: Id, _: Sel) -> bool {
    ask(object, act::DECREMENT)
}

/// An editable element's text as AppKit counts it, in units of UTF-16, and what is selected in it.
fn units(element: &Element) -> (Vec<u16>, NsRange) {
    let (text, selected) = match &element.value {
        Said::Text(text) => {
            let count = |at: usize| text.get(..at).map_or(0, |part| part.encode_utf16().count());
            (text.encode_utf16().collect(), element.selection.map(|(from, to)| (count(from), count(to))))
        }
        Said::Secret(length) => (vec![0x2022; *length], element.selection.map(|(from, to)| (from.min(*length), to.min(*length)))),
        _ => (Vec::new(), None),
    };
    let (from, to) = selected.unwrap_or((text.len(), text.len()));
    (text, NsRange { location: from, length: to.saturating_sub(from) })
}
fn part(object: Id, of: impl FnOnce(NsRange) -> NsRange) -> Id {
    let text = with(object, |_, element| {
        let (text, selected) = units(element);
        let range = of(selected);
        let to = range.location.saturating_add(range.length).min(text.len());
        String::from_utf16_lossy(&text[range.location.min(to)..to])
    });
    string(&text.unwrap_or_default())
}
extern "C" fn count(object: Id, _: Sel) -> isize {
    with(object, |_, element| units(element).0.len()).unwrap_or(0) as isize
}
extern "C" fn all_of_it(object: Id, _: Sel) -> NsRange {
    NsRange { location: 0, length: count(object, core::ptr::null()) as usize }
}
extern "C" fn selected_text(object: Id, _: Sel) -> Id {
    part(object, |selected| selected)
}
extern "C" fn selected_range(object: Id, _: Sel) -> NsRange {
    with(object, |_, element| units(element).1).unwrap_or_default()
}
extern "C" fn string_for(object: Id, _: Sel, range: NsRange) -> Id {
    part(object, |_| range)
}
extern "C" fn attributed_for(object: Id, _: Sel, range: NsRange) -> Id {
    let made = msg![msg![class!("NSAttributedString"), "alloc"; Id], "initWithString:", part(object, |_| range); Id];
    msg![made, "autorelease"; Id]
}
/// A field is one line, and the place of a part of it is the field's.
extern "C" fn line_for(_: Id, _: Sel, _: isize) -> isize {
    0
}
extern "C" fn line(_: Id, _: Sel) -> isize {
    0
}
extern "C" fn range_for(object: Id, _: Sel, _: isize) -> NsRange {
    all_of_it(object, core::ptr::null())
}
extern "C" fn frame_for(object: Id, this: Sel, _: NsRange) -> Rect {
    frame(object, this)
}

fn class(does: Does) -> Id {
    static CLASSES: [OnceLock<usize>; 4] = [const { OnceLock::new() }; 4];
    let (at, name) = match does {
        Does::Nothing => (0, c"BreenGLElement"),
        Does::Press => (1, c"BreenGLPressed"),
        Does::Step => (2, c"BreenGLStepped"),
        Does::Edit => (3, c"BreenGLEdited"),
    };
    *CLASSES[at].get_or_init(|| {
        let class = ClassBuilder::new(name, class!("NSAccessibilityElement"));
        let class = methods![class;
            "accessibilityFrame" c"{CGRect={CGPoint=dd}{CGSize=dd}}@:" frame;
            "isAccessibilityFocused" c"B@:" is_focused;
        ];
        let class = match does {
            Does::Nothing => class,
            Does::Press => methods![class;
                "accessibilityPerformPress" c"B@:" press;
                "setAccessibilityFocused:" c"v@:B" focus;
            ],
            Does::Step => methods![class;
                "accessibilityPerformIncrement" c"B@:" increment;
                "accessibilityPerformDecrement" c"B@:" decrement;
                "setAccessibilityFocused:" c"v@:B" focus;
            ],
            Does::Edit => methods![class;
                "setAccessibilityFocused:" c"v@:B" focus;
                "accessibilityNumberOfCharacters" c"q@:" count;
                "accessibilityVisibleCharacterRange" c"{_NSRange=QQ}@:" all_of_it;
                "accessibilitySelectedText" c"@@:" selected_text;
                "accessibilitySelectedTextRange" c"{_NSRange=QQ}@:" selected_range;
                "accessibilityInsertionPointLineNumber" c"q@:" line;
                "accessibilityStringForRange:" c"@@:{_NSRange=QQ}" string_for;
                "accessibilityAttributedStringForRange:" c"@@:{_NSRange=QQ}" attributed_for;
                "accessibilityLineForIndex:" c"q@:q" line_for;
                "accessibilityRangeForLine:" c"{_NSRange=QQ}@:q" range_for;
                "accessibilityFrameForRange:" c"{CGRect={CGPoint=dd}{CGSize=dd}}@:{_NSRange=QQ}" frame_for;
            ],
        };
        class.register() as usize
    }) as Id
}

/// Somebody reads the window. The first time the program gets a turn at once, so that the answer is whole.
fn watch(view: Id) {
    if READ.replace(true) {
        return;
    }
    with_app(|app| app.windows.iter_mut().for_each(|w| w.push(event(kind::READ))));
    if turns::on_appkit() && with_view(view, |_| ()).is_some() {
        turns::to_program();
    }
}
extern "C" fn children(view: Id, _: Sel) -> Id {
    watch(view);
    let tops = with_view(view, |w| w.shown_tree.all.iter().filter(|(element, _)| element.parent.is_none()).map(|(_, own)| own.id()).collect::<Vec<_>>());
    to_array(&tops.unwrap_or_default())
}
/// The last element that shows at a place of the screen: one is above its parent, and above those before it.
extern "C" fn hit(view: Id, _: Sel, at: Point) -> Id {
    watch(view);
    let at = msg![msg![view, "window"; Id], "convertPointFromScreen:", at; Point];
    let at = msg![view, "convertPoint:fromView:", at, NIL; Point];
    with_view(view, |w| {
        let (x, y) = ((at.x * f64::from(w.scale)) as i32, (at.y * f64::from(w.scale)) as i32);
        let over = |r: crate::window_abi::Rect| (r.x..r.x.saturating_add(r.w)).contains(&x) && (r.y..r.y.saturating_add(r.h)).contains(&y);
        w.shown_tree.all.iter().rev().find(|(element, _)| over(element.shown)).map(|(_, own)| own.id())
    }).flatten().unwrap_or(view)
}
extern "C" fn focused(view: Id, _: Sel) -> Id {
    watch(view);
    with_view(view, |w| w.shown_tree.all.iter().find(|(element, _)| element.focused).map(|(_, own)| own.id())).flatten().unwrap_or(view)
}
extern "C" fn group(_: Id, _: Sel) -> Id {
    string("AXGroup")
}

/// The view's answers.
pub(super) fn answers(class: ClassBuilder) -> ClassBuilder {
    methods![class;
        "isAccessibilityElement" c"B@:" yes;
        "accessibilityRole" c"@@:" group;
        "accessibilityChildren" c"@@:" children;
        "accessibilityHitTest:" c"@@:{CGPoint=dd}" hit;
        "accessibilityFocusedUIElement" c"@@:" focused;
    ]
}
