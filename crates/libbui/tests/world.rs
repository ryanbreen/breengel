//! Text that the widgets' own fonts do not show: it is in a font of the system's, and where a reader looks for it.
#![cfg(target_os = "macos")]
use libbui::widget::text_field::TextField;
use libbui::{text, text::Align, InputState, Key, KeyInput, Rect, Theme};
use libgfx::{color::Color, surface::{Format, Surface}};

/// A row of text, in logical units.
const W: usize = 400;
const ROW: usize = 32;
const WORDS: [&str; 14] = [
    "\u{4e2d}\u{6587}\u{7f51}\u{9875} 2027, News",
    "\u{65e5}\u{672c}\u{8a9e}\u{306e}\u{30da}\u{30fc}\u{30b8}",
    "\u{d55c}\u{ad6d}\u{c5b4} \u{c704}\u{d0a4}",
    "\u{627}\u{644}\u{639}\u{631}\u{628}\u{64a}\u{629} - Wikipedia (2027)",
    "News: \u{627}\u{62e}\u{628}\u{627}\u{631} 123, more",
    "\u{5e2}\u{5d1}\u{5e8}\u{5d9}\u{5ea} (\u{5d3}\u{5e3} 7)",
    "\u{939}\u{93f}\u{928}\u{94d}\u{926}\u{940} \u{930}\u{94d}\u{915}\u{93f}",
    "\u{9ac}\u{9be}\u{982}\u{9b2}\u{9be} \u{9b0}\u{9cd}\u{995}\u{9cd}\u{9b7}\u{9cb}",
    "\u{ba4}\u{bae}\u{bbf}\u{bb4}\u{bcd} \u{b95}\u{bca}",
    "\u{e20}\u{e32}\u{e29}\u{e32}\u{e44}\u{e17}\u{e22} \u{e19}\u{e49}\u{e33}",
    "\u{1797}\u{17b6}\u{179f}\u{17b6}\u{1781}\u{17d2}\u{1798}\u{17c2}\u{179a}",
    "\u{1019}\u{103c}\u{1014}\u{103a}\u{1019}\u{102c} \u{f56}\u{f7c}\u{f51}",
    "Hi \u{1f469}\u{200d}\u{1f680}\u{1f44d}\u{1f3fd}\u{1f1eb}\u{1f1f7} \u{1f9a9}!",
    "Plain words, \u{e9}t\u{e9}, and \u{43c}\u{438}\u{440}",
];

fn surface(h: usize) -> Surface {
    let scale = Surface::new(8, 8, Format::BGRX).unwrap().ui_scale() as usize;
    let mut s = Surface::new(W * scale, h * scale, Format::BGRX).unwrap();
    s.clear(Color::rgb(255, 255, 255));
    s
}
fn pixels(s: &Surface) -> Vec<u8> {
    assert_eq!(s.error(), None);
    let mut all = vec![0; s.width() * s.height() * 4];
    s.read(&mut all, s.width() * 4).unwrap();
    all
}
fn ink(s: &Surface) -> usize {
    pixels(s).chunks_exact(4).filter(|p| p[..3] != [255; 3]).count()
}
fn field(theme: &Theme, rect: Rect, words: &str) -> TextField {
    let mut f = TextField::new(rect, 200);
    f.set_theme(theme);
    f.insert_str(words);
    f.set_focused(true);
    f
}

/// What the fonts of a Mac are is its own affair, so this asks only for what holds whichever they are.
#[test]
fn letters_of_any_script_are_shown_where_they_belong() {
    let theme = &Theme { use_bitmap_font: false, ..Theme::light() };
    assert!(theme.radius > 0);
    let black = Color::rgb(0, 0, 0);
    let draw = |words: &str| {
        let mut s = surface(ROW);
        text::draw_text_at(&mut s, words.as_bytes(), 10, 6, 15.0, black, theme);
        s
    };
    // A box is the same for every letter, and these are not.
    for pair in [["\u{4e2d}", "\u{6587}"], ["\u{d55c}", "\u{ad6d}"], ["\u{915}", "\u{916}"], ["\u{1781}", "\u{179f}"], ["\u{1f9a9}", "\u{1f9a8}"]] {
        let both = pair.map(|t| pixels(&draw(t)));
        assert!(both[0] != both[1], "{pair:?} look alike");
        assert!(pair.iter().all(|t| ink(&draw(t)) > 40), "{pair:?} are not seen");
    }
    // Letters that join are narrower than they are alone, and a mark takes no room.
    let width = |t: &str| text::text_width_at(t.as_bytes(), 40.0, theme);
    assert!(width("\u{639}\u{639}\u{639}") < 3 * width("\u{639}"));
    assert_eq!(width("\u{e17}\u{e35}\u{e48}"), width("\u{e17}"));
    assert_eq!(width("\u{1f469}\u{200d}\u{1f680}"), width("\u{1f9a9}"), "three characters are one picture");
    // A text that is too wide is cut at a character.
    for words in WORDS {
        let whole = text::text_width_at(words.as_bytes(), 15.0, theme);
        for room in (0..whole).step_by(7) {
            let short = text::fit(words, room, 15.0, theme);
            assert!(text::text_width_at(short.as_bytes(), 15.0, theme) <= room);
        }
    }

    let rect = Rect::new(10, 2, 380, 28);
    let (mut sheet, mut wide) = (Vec::new(), 0);
    for words in WORDS {
        let mut f = field(theme, rect, words);
        let count = words.chars().count();
        // A press where the caret is puts it there again, wherever that is on the line. Where two directions meet, one place on
        // the line is two places of the text.
        let both = words.chars().any(|c| ('\u{590}'..'\u{700}').contains(&c)) && words.contains(|c: char| c.is_ascii_alphanumeric());
        for i in 0..=count {
            f.select(i, i);
            let x = f.cursor_x();
            assert!((rect.x..rect.right()).contains(&x), "the caret of {i} in {words:?} is at {x}");
            // Far enough apart that no two of them are a double-click.
            let press = InputState::from_raw(x, rect.y + rect.h / 2, 1, 0, 10_000 * i as u64);
            f.update(&press);
            assert!(both || (f.cursor_x() - x).abs() <= 1, "a press at {x} in {words:?} put the caret of {i} at {}", f.cursor_x());
            f.update(&InputState::from_raw(x, rect.y + rect.h / 2, 0, 1, 10_000 * i as u64));
        }
        f.select(count / 3, count * 2 / 3);
        let mut s = surface(2 * ROW);
        f.draw(&mut s, theme);
        text::draw_in(&mut s, words, &Rect::new(10, 32, 180, 30), Align::Center, 15.0, black, theme);
        text::draw_in(&mut s, words, &Rect::new(210, 32, 70, 30), Align::Left, 13.0, black, theme);
        sheet.extend(pixels(&s));
        wide = s.width();
    }
    // Hebrew: the caret starts at the right and goes left, and so does the key.
    let mut f = field(theme, rect, "\u{5d0}\u{5d1}\u{5d2}");
    f.select(0, 0);
    let right = f.cursor_x();
    f.key(&KeyInput::new(Key::Left));
    assert!(f.cursor_x() < right);
    f.key(&KeyInput::text("\u{5d3}"));
    assert_eq!(f.text(), "\u{5d0}\u{5d3}\u{5d1}\u{5d2}");
    // A text longer than the field keeps its caret in view from either end.
    for words in ["\u{4e2d}\u{6587}".repeat(60), "\u{5d0}\u{5d1} ".repeat(50)] {
        let mut f = field(theme, rect, &words);
        let count = words.chars().count();
        for i in (0..=count).rev().chain(0..=count) {
            f.select(i, i);
            assert!((rect.x..=rect.right()).contains(&f.cursor_x()), "{i}: {}", f.cursor_x());
        }
    }
    if let Some(to) = std::env::var_os("SHEET") {
        let rgb: Vec<u8> = sheet.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
        std::fs::write(to, libimg::bmp::encode_bmp_24(wide as u32, (sheet.len() / 4 / wide) as u32, &rgb)).unwrap();
    }
}
