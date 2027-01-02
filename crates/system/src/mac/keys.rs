//! A Mac keyboard's keys as the Linux key codes that BreenGL's events carry: by place, not by letter.

/// The code of the key that AppKit numbers `key`, or 0 for one that has none.
pub fn code(key: u16) -> u32 {
    const CODES: [u8; 128] = [
        30, 31, 32, 33, 35, 34, 44, 45, 46, 47, 86, 48, 16, 17, 18, 19, // a s d f h g z x c v § b q w e r
        21, 20, 2, 3, 4, 5, 7, 6, 13, 10, 8, 12, 9, 11, 27, 24, // y t 1 2 3 4 6 5 = 9 7 - 8 0 ] o
        22, 26, 23, 25, 28, 38, 36, 40, 37, 39, 43, 51, 53, 49, 50, 52, // u [ i p return l j ' k ; \ , / n m .
        15, 57, 41, 14, 96, 1, 126, 125, 42, 58, 56, 29, 54, 100, 97, 0, // tab space ` delete enter esc the modifiers
        0, 83, 0, 55, 0, 78, 0, 69, 0, 0, 0, 98, 96, 0, 74, 0, // f17 . * + clear volume / enter -
        0, 117, 82, 79, 80, 81, 75, 76, 77, 71, 0, 72, 73, 124, 89, 121, // f18 f19 = 0 to 7, 8, 9, yen, _, and ,
        63, 64, 65, 61, 66, 67, 0, 87, 0, 0, 0, 0, 0, 68, 127, 88, // f5 f6 f7 f3 f8 f9 f11 f13 f16 f14 f10 menu f12
        0, 0, 110, 102, 104, 111, 62, 107, 60, 109, 59, 105, 106, 108, 103, 0, // help home up del f4 end f2 down f1 the arrows
    ];
    CODES.get(usize::from(key)).map_or(0, |&code| code.into())
}

/// Whether the key of this code is a modifier, and the bit that AppKit has for it.
pub fn modifier(code: u32) -> Option<usize> {
    Some(match code {
        42 | 54 => 1 << 17,
        29 | 97 => 1 << 18,
        56 | 100 => 1 << 19,
        125 | 126 => 1 << 20,
        58 => 1 << 16,
        _ => return None,
    })
}

/// The modifiers of an event, in BreenGL's bits.
pub fn modifiers(flags: usize) -> u32 {
    use crate::window_abi::modifier::{ALT, CTRL, SHIFT, SUPER};
    [(17, SHIFT), (18, CTRL), (19, ALT), (20, SUPER)].into_iter().filter(|(bit, _)| flags >> bit & 1 == 1).map(|(_, m)| m).sum()
}

/// The text that a key types. AppKit gives the keys that type nothing characters from U+F700 on, and
/// Return, Enter, and Delete the ones of a terminal.
pub fn typed(code: u32, text: &str) -> String {
    if code == 96 {
        return "\n".into();
    }
    text.chars()
        .filter(|c| !('\u{f700}'..='\u{f8ff}').contains(c))
        .map(|c| match (code, c) {
            (28, '\r') => '\n',
            (_, '\u{7f}') => '\u{8}',
            // Tab with Shift. With Control, this is the letter Y.
            (15, '\u{19}') => '\t',
            _ => c,
        })
        .collect()
}

/// The character that a shortcut with Command goes by, from the ones that the key has with no modifier,
/// with Command (and Shift, if it is held), and with Shift alone if it is held. A layout of other
/// letters than the Latin ones has those with Command held, and so has one that changes places then.
pub fn letter(plain: &str, command: &str, shifted: &str) -> String {
    let latin = command.chars().all(|c| c.is_ascii_graphic()) && !command.is_empty();
    // A dead key has no character until Command is held.
    if latin && command != plain || shifted.is_empty() { command.into() } else { shifted.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_goes_by_the_latin_letter() {
        // As macOS 27.3.1 gives them: the layout, the key and what it has alone, with Command, and with Shift.
        for (key, plain, command, shifted, wanted) in [
            ("US, C", "c", "c", "c", "c"), ("US, Shift Z", "z", "z", "Z", "Z"), ("US, =", "=", "=", "=", "="),
            ("German, Y", "y", "y", "y", "y"), ("German, Shift 7", "7", "7", "/", "/"), ("German, ´", "", "´", "", "´"),
            ("French, A", "a", "a", "a", "a"), ("French, &", "&", "&", "&", "&"), ("French, Shift &", "&", "1", "1", "1"),
            ("Spanish, `", "", "`", "", "`"), ("Spanish, º", "º", "º", "º", "º"),
            ("Russian, С", "с", "c", "с", "c"), ("Russian, Shift Я", "я", "Z", "Я", "Z"),
            ("Greek, ψ", "ψ", "c", "ψ", "c"), ("Greek, ;", ";", "q", ";", "q"), ("Hebrew, ב", "ב", "c", "ב", "c"), ("Hebrew, /", "/", "q", "/", "q"),
            ("Dvorak, J", "j", "j", "j", "j"), ("Dvorak with QWERTY for Command, J", "j", "c", "j", "c"),
            ("Arabic, ذ", "ذ", "c", "ذ", "c"), ("Korean, ㅎ", "ㅎ", "g", "ㅎ", "g"),
            ("Return", "\r", "\r", "\r", "\r"), ("left", "\u{f702}", "\u{1c}", "\u{f702}", "\u{f702}"), ("Backspace", "\u{7f}", "\u{8}", "\u{7f}", "\u{7f}"),
        ] {
            assert_eq!(letter(plain, command, shifted), wanted, "{key}");
        }
    }

    #[test]
    fn keys_keep_their_places() {
        // By the numbers of Carbon's Events.h and of Linux's input-event-codes.h.
        for (key, code_wanted) in [(0x00, 30), (0x0c, 16), (0x24, 28), (0x30, 15), (0x31, 57), (0x33, 14), (0x35, 1), (0x37, 125), (0x52, 82),
            (0x5c, 73), (0x75, 111), (0x73, 102), (0x77, 107), (0x74, 104), (0x79, 109), (0x7a, 59), (0x6f, 88), (0x7b, 105), (0x7c, 106),
            (0x7d, 108), (0x7e, 103), (0x4c, 96), (0x2b, 51), (0x2f, 52)] {
            assert_eq!(code(key), code_wanted, "{key:#x}");
        }
        assert_eq!(code(0xffff), 0);
        for (code, text, wanted) in [(28, "\r", "\n"), (96, "\u{3}", "\n"), (46, "\u{3}", "\u{3}"), (105, "\u{f702}", ""), (14, "\u{7f}", "\u{8}"), (18, "é", "é"),
            (15, "\u{19}", "\t"), (21, "\u{19}", "\u{19}"), (50, "\r", "\r")] {
            assert_eq!(typed(code, text), wanted);
        }
    }
}
