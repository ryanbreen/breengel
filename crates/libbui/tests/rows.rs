//! The rows a list shares with the file browser.
use libbui::tree::{Role, Tree};
use libbui::widget::list::{List, ListItem};
use libbui::widget::Widget;
use libbui::{Rect, Theme};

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
