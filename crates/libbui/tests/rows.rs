//! The rows a list shares with the file browser.
use libbui::tree::{Role, Tree};
use libbui::widget::list::{List, ListEvent, ListItem};
use libbui::widget::Widget;
use libbui::{InputState, Rect, Theme};

#[test]
fn five_thousand_rows_report_only_those_in_view() {
    let items = (0..5000).map(|i| ListItem::new(&format!("row-{i}"), &format!("Row {i}"))).collect();
    let mut list = List::new(Rect::new(0, 0, 200, 300), 24, items);
    list.set_offset(60_000);
    let theme = Theme::active();
    let mut nodes = list.tree_nodes("list", None, list.rect(), theme);
    let rows: Vec<_> = nodes.iter().filter(|n| n.role == Role::Listitem).collect();
    let visible = list.visible();
    assert!(visible.contains(&2500) && visible.len() <= 14, "{visible:?}");
    assert_eq!(rows.len(), visible.len());
    assert_eq!(rows[0].key, format!("list/row-{}", visible.start));
    assert_eq!(nodes[0].value, libjson::json!({"count": 5000, "first": visible.start, "selected": null}));
    // The window's tree page holds it whole.
    let tree = Tree { root: nodes.remove(0), children: nodes };
    let mut page = vec![0; 16 * 1024];
    tree.write(&mut page).unwrap();
    assert_eq!(Tree::parse(&page).unwrap(), tree);
}

#[test]
fn a_first_click_that_was_canceled_is_not_half_of_a_double_click() {
    let items = (0..5).map(|i| ListItem::new(&format!("row-{i}"), "Row")).collect();
    let mut list = List::new(Rect::new(0, 0, 200, 300), 24, items);
    let r = list.rect_of(1);
    let at = |y: i32, now: u32, before: u32, ms: u64| InputState::from_raw(r.x + 40, y, now, before, ms);
    let (on, off) = (r.y + r.h / 2, r.y + 2 * r.h);
    // The first press is released on another row, or taken away with no release at all.
    for (ms, (y, before)) in [(1000, (off, 1)), (5000, (on, 0))] {
        list.update(&at(on, 1, 0, ms));
        assert_eq!(list.update(&at(y, 0, before, ms + 50)), ListEvent::None);
        list.update(&at(on, 1, 0, ms + 150));
        assert_eq!(list.update(&at(on, 0, 1, ms + 200)), ListEvent::None, "one whole click opened the row");
        // That click was whole, so the next one makes two.
        list.update(&at(on, 1, 0, ms + 300));
        assert_eq!(list.update(&at(on, 0, 1, ms + 350)), ListEvent::Activated(1));
    }
}
