//! An app's tree as the system's elements, for programs that read the screen.

use std::collections::HashMap;

use breengel_system::window::abi::Rect;
use breengel_system::window::more::{Element, Said};
use libbui::tree::{Flag, Node, Role, Tree};

/// What `tree` has below its window, in its order. Its places are in device pixels already.
pub fn elements(tree: &Tree) -> Vec<Element> {
    let mut out: Vec<Element> = Vec::with_capacity(tree.children.len());
    let mut at: HashMap<&str, usize> = HashMap::new();
    for node in &tree.children {
        let parent = node.parent.as_deref().and_then(|key| at.get(key).copied());
        // A field's caret is a node of its own in a tree, and here a part of the field.
        if let (Role::Text, Some(caret), Some(field)) = (node.role, node.value.get("at").and_then(|v| v.as_u64()), parent) {
            let end = |i: usize| node.value.get("selection").and_then(|v| v.get(i)).and_then(|v| v.as_u64());
            out[field].selection = Some((end(0).unwrap_or(caret) as usize, end(1).unwrap_or(caret) as usize));
            continue;
        }
        at.insert(&node.key, out.len());
        out.push(element(node, parent));
    }
    out
}

fn element(node: &Node, parent: Option<usize>) -> Element {
    let has = |flag| node.flags.contains(&flag);
    let number = |name: &str| node.value.get(name).and_then(|v| v.as_f64());
    let on = |on: bool| Said::Number(f64::from(u8::from(on)));
    let value = match node.role {
        Role::Tab => on(has(Flag::Selected)),
        Role::Checkbox | Role::Switch | Role::Radio => node.value.as_bool().map_or(Said::Number(2.0), on),
        Role::Slider => number("value").map_or(Said::Nothing, Said::Number),
        Role::Progressbar => number("fraction").map_or(Said::Nothing, Said::Number),
        // How far something is scrolled, or how wide it is, says nothing without the whole.
        Role::Scrollbar | Role::ScrollThumb | Role::Splitter | Role::Tablist => Said::Nothing,
        _ => match (node.value.as_str(), node.value.as_f64(), number("length")) {
            (Some(text), ..) if !text.is_empty() || node.role == Role::Textfield => Said::Text(text.into()),
            (None, Some(n), _) => Said::Number(n),
            (None, None, Some(length)) => Said::Secret(length as usize),
            _ => Said::Nothing,
        },
    };
    let range = match node.role {
        Role::Slider => number("min").zip(number("max")),
        Role::Progressbar => Some((0.0, 1.0)),
        _ => None,
    };
    let bounds = rect(node.bounds);
    Element {
        key: node.key.clone(),
        parent,
        role: node.role.name(),
        name: node.name.clone(),
        value,
        range,
        bounds,
        shown: if has(Flag::Visible) { visible(node).map_or(Rect::default(), rect) } else { Rect::default() },
        enabled: has(Flag::Enabled),
        focused: has(Flag::Focused),
        selected: has(Flag::Selected),
        expanded: has(Flag::Expanded).then_some(true),
        selection: None,
    }
}

/// The part of a node that can be seen: what its clip leaves of it.
pub fn visible(node: &Node) -> Option<[i64; 4]> {
    let ([x, y, w, h], [cx, cy, cw, ch]) = (node.bounds, node.clip);
    let (left, top) = (x.max(cx), y.max(cy));
    let (w, h) = ((x + w).min(cx + cw) - left, (y + h).min(cy + ch) - top);
    (w > 0 && h > 0).then_some([left, top, w, h])
}

fn rect(sides: [i64; 4]) -> Rect {
    let [x, y, w, h] = sides.map(|v| v.clamp(i32::MIN.into(), i32::MAX.into()) as i32);
    Rect::new(x, y, w, h)
}

#[test]
fn a_tree_becomes_elements() {
    use libbui::widget::{checkbox::Checkbox, slider::Slider, text_field::TextField, Widget};
    use libbui::{Rect as R, Theme};
    let clip = R::new(0, 0, 100, 100);
    let mut field = TextField::new(R::new(0, 0, 80, 20), 20).name("Name");
    field.insert_str("abc");
    field.set_focused(true);
    let mut children = field.tree_nodes("w/name", Some("w"), clip, Theme::active());
    let mut on = Checkbox::new(R::new(0, 90, 20, 20), "On");
    on.checked = true;
    children.push(on.tree_node("w/on", Some("w"), clip));
    children.push(Slider::new(R::new(0, 120, 20, 20), 0.0, 10.0).tree_node("w/size", Some("w/on"), clip));
    let root = children[0].clone();
    let all = elements(&Tree { root, children });
    assert_eq!(all.iter().map(|e| (e.key.as_str(), e.parent, e.role)).collect::<Vec<_>>(),
        [("w/name", None, "textfield"), ("w/on", None, "checkbox"), ("w/size", Some(1), "slider")]);
    assert_eq!((&all[0].value, all[0].focused, all[0].selection), (&Said::Text("abc".into()), true, Some((3, 3))));
    assert_eq!((&all[1].value, all[1].shown), (&Said::Number(1.0), Rect::new(0, 90, 20, 10)));
    assert_eq!((&all[2].value, all[2].range, all[2].shown), (&Said::Number(0.0), Some((0.0, 10.0)), Rect::default()));
}
