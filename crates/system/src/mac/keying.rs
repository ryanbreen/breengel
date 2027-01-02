//! What the system says of a key, as what the program hears: a key press is either a command, which is
//! the key with its modifiers, or text, and never both.
//!
//! AppKit hands a key to the input context, and that calls the view: any number of times, for the text
//! of this key, for what an input method or a dead key had waiting, and for the key itself where it
//! means something else. Only all the calls together say what the key was. They are kept in their order
//! until the context is done, and then become events.
//!
//! An input method also asks for the text before the caret, and replaces some of it: the Korean one
//! changes a syllable that it has inserted already, and so does the list of accents. The program has
//! that text, and not this module, but what was typed since the last command is known here. To replace
//! it, the program hears Backspace, and then the text.

/// A location that is none.
pub const NOWHERE: usize = isize::MAX as usize;
/// The most text that is kept to be asked for, in UTF-16 units.
const KEPT: usize = 1024;

/// What the program hears.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    /// The key, as a command.
    Key,
    /// The key, and the text that it types.
    Typed(String),
    /// Text that is no key's own: an input method's, a dead key's, or a panel's.
    Text(String),
    /// Backspace, which nobody pressed.
    Back,
    /// What is not settled yet, and the bytes of it that change now.
    Marked(String, (usize, usize)),
}

#[derive(Default)]
pub struct Typing {
    /// What was typed since the last command, which the input method counts on from `base`.
    recent: Vec<u16>,
    base: usize,
    marked: String,
    /// The part of `marked` that changes now, in UTF-16 units.
    picked: (usize, usize),
    /// The marked text that the program has heard of.
    told: (String, (usize, usize)),
    /// The calls of the key that the input context has now.
    key: Option<Key>,
}
struct Key {
    composing: bool,
    outs: Vec<Out>,
}

impl Typing {
    /// Whether some text is not settled.
    pub fn composing(&self) -> bool {
        !self.marked.is_empty()
    }

    /// The input context gets a key now.
    pub fn begin(&mut self) {
        self.key = Some(Key { composing: self.composing(), outs: Vec::new() });
    }

    /// The input context is done with the key. When it said nothing at all, the key was the input
    /// method's own.
    pub fn end(&mut self) -> Vec<Out> {
        let Some(Key { composing, outs }) = self.key.take() else { return Vec::new() };
        let mut outs = self.news(outs);
        if let ([Out::Text(text)], false) = (&mut outs[..], composing) {
            if text.len() <= crate::window_abi::limits::EVENT_TEXT {
                return vec![Out::Typed(core::mem::take(text))];
            }
        }
        outs
    }

    /// Keep what a call said for the end of its key, or let it be heard at once.
    fn say(&mut self, outs: Vec<Out>) -> Vec<Out> {
        match &mut self.key {
            Some(key) => {
                key.outs.extend(outs);
                Vec::new()
            }
            None => self.news(outs),
        }
    }

    /// Without the marked text that gave way at once to other, or that is as it was.
    fn news(&mut self, outs: Vec<Out>) -> Vec<Out> {
        let mut news: Vec<Out> = Vec::with_capacity(outs.len());
        let mut next = outs.into_iter().peekable();
        while let Some(out) = next.next() {
            if let Out::Marked(text, range) = &out {
                let same = (text, range) == (&self.told.0, &self.told.1);
                if same || matches!(next.peek(), Some(Out::Marked(..))) {
                    continue;
                }
                self.told = (text.clone(), *range);
            }
            news.push(out);
        }
        news
    }

    fn end_of_recent(&self) -> usize {
        self.base + self.recent.len()
    }

    /// Put `text` in the place of `range`, which ends at the caret or before it. Without a range, or
    /// with one that reaches before what is known, it goes in at the caret.
    fn replace(&mut self, text: &str, range: Option<(usize, usize)>, outs: &mut Vec<Out>) {
        let end = self.end_of_recent();
        let (start, stop) = match range {
            Some((at, length)) if (self.base..=end).contains(&at) => (at - self.base, at.saturating_add(length).min(end) - self.base),
            _ => (end - self.base, end - self.base),
        };
        let old = String::from_utf16_lossy(&self.recent[start..]);
        let new = text.to_owned() + &String::from_utf16_lossy(&self.recent[stop..]);
        let same = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).count();
        outs.extend(old.chars().skip(same).map(|_| Out::Back));
        let more: String = new.chars().skip(same).collect();
        if !more.is_empty() {
            outs.push(Out::Text(more));
        }
        self.recent.truncate(start);
        self.recent.extend(new.encode_utf16());
        let over = self.recent.len().saturating_sub(KEPT);
        self.recent.drain(..over);
        self.base += over;
    }

    fn clear_mark(&mut self, outs: &mut Vec<Out>) {
        if !core::mem::take(&mut self.marked).is_empty() {
            outs.push(Out::Marked(String::new(), (0, 0)));
        }
        self.picked = (0, 0);
    }

    /// `insertText:replacementRange:`. It ends the marked text, and takes its place.
    pub fn insert(&mut self, text: &str, range: Option<(usize, usize)>) -> Vec<Out> {
        let mut outs = Vec::new();
        self.clear_mark(&mut outs);
        if self.key.is_some() && !text.is_empty() && text.chars().all(char::is_control) {
            // A character that no text has, from a key that means something.
            outs.push(Out::Key);
            self.forget();
        } else {
            self.replace(text, range, &mut outs);
        }
        self.say(outs)
    }

    /// `setMarkedText:selectedRange:replacementRange:`, with the ranges in UTF-16 units.
    pub fn mark(&mut self, text: &str, picked: (usize, usize), range: Option<(usize, usize)>) -> Vec<Out> {
        let mut outs = Vec::new();
        let end = self.end_of_recent();
        // Marked text stands at the caret: only what is right before it gives way to it.
        let range = range.filter(|(at, length)| at.saturating_add(*length) >= end);
        if range.is_some() {
            self.replace("", range, &mut outs);
        }
        let units = text.encode_utf16().count();
        let from = picked.0.min(units);
        (self.marked, self.picked) = (text.into(), (from, picked.1.min(units - from)));
        let byte = |unit: usize| {
            let mut units = 0;
            text.char_indices().find(|(_, c)| { let here = units >= unit; units += c.len_utf16(); here }).map_or(text.len(), |(at, _)| at)
        };
        outs.push(Out::Marked(text.into(), (byte(self.picked.0), byte(self.picked.0 + self.picked.1))));
        self.say(outs)
    }

    /// `unmarkText`: what was marked is text now, as it stands.
    pub fn unmark(&mut self) -> Vec<Out> {
        let mut outs = Vec::new();
        let text = self.marked.clone();
        self.clear_mark(&mut outs);
        self.replace(&text, None, &mut outs);
        self.say(outs)
    }

    /// `doCommandBySelector:`. The program knows its keys by themselves, so which command it is does
    /// not matter, and neither does a second one for the same key.
    pub fn command(&mut self) -> Vec<Out> {
        let first = self.key.as_ref().is_some_and(|key| !key.outs.contains(&Out::Key));
        self.forget();
        if first { self.say(vec![Out::Key]) } else { Vec::new() }
    }

    /// The caret may be elsewhere now.
    pub fn forget(&mut self) {
        self.base = self.end_of_recent();
        self.recent.clear();
    }

    /// `markedRange`.
    pub fn marked_range(&self) -> Option<(usize, usize)> {
        self.composing().then(|| (self.end_of_recent(), self.marked.encode_utf16().count()))
    }

    /// `selectedRange`: the caret, or the part of the marked text that changes now.
    pub fn selected_range(&self) -> (usize, usize) {
        (self.end_of_recent() + self.picked.0, self.picked.1)
    }

    /// The text of a range, as far as it is known, and where that begins.
    pub fn text_in(&self, (at, length): (usize, usize)) -> Option<(usize, String)> {
        let known: Vec<u16> = self.recent.iter().copied().chain(self.marked.encode_utf16()).collect();
        let from = at.max(self.base);
        let to = at.saturating_add(length).min(self.base + known.len());
        (from < to).then(|| (from, String::from_utf16_lossy(&known[from - self.base..to - self.base])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One call to the view, as the log of them has it.
    enum Call {
        Insert(String, Option<(usize, usize)>),
        Mark(String, (usize, usize), Option<(usize, usize)>),
        Unmark,
        Do(String),
    }

    /// `<3>` is the character 3.
    fn plain(text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some((before, after)) = rest.split_once('<') {
            let (number, after) = after.split_once('>').unwrap();
            out += before;
            out.push(char::from_u32(u32::from_str_radix(number, 16).unwrap()).unwrap());
            rest = after;
        }
        out + rest
    }
    fn range(text: &str) -> Option<(usize, usize)> {
        let (at, length) = text.split_once('+')?;
        Some((at.parse().unwrap(), length.parse().unwrap()))
    }
    fn calls(mut rest: &str) -> Vec<Call> {
        let mut calls = Vec::new();
        while !rest.trim().is_empty() {
            rest = rest.trim_start();
            if let Some(after) = rest.strip_prefix("unmark") {
                calls.push(Call::Unmark);
                rest = after;
                continue;
            }
            let (name, after) = rest.split_once('(').unwrap();
            let end = after.find(") ").or_else(|| after.rfind(')')).unwrap();
            let said = &after[..end];
            rest = &after[end + 1..];
            calls.push(match name {
                "insert" => {
                    let (text, to) = said.rsplit_once(", ").unwrap();
                    Call::Insert(plain(text), range(to))
                }
                "mark" => {
                    let (text, to) = said.rsplit_once(", ").unwrap();
                    let (text, picked) = text.rsplit_once(", ").unwrap();
                    Call::Mark(plain(text), range(picked).unwrap(), range(to))
                }
                "do" => Call::Do(said.into()),
                other => panic!("{other}"),
            });
        }
        calls
    }

    fn ask(typing: &mut Typing, calls: &[Call]) -> Vec<Out> {
        typing.begin();
        for call in calls {
            let early = match call {
                Call::Insert(text, range) => typing.insert(text, *range),
                Call::Mark(text, picked, range) => typing.mark(text, *picked, *range),
                Call::Unmark => typing.unmark(),
                Call::Do(_) => typing.command(),
            };
            assert!(early.is_empty(), "a key's calls wait for its end");
        }
        typing.end()
    }

    /// A program with a line of text, and the caret at its end.
    #[derive(Default)]
    struct Line {
        text: String,
        marked: String,
    }
    impl Line {
        fn hear(&mut self, outs: &[Out], command: &str) {
            for out in outs {
                match out {
                    Out::Typed(text) | Out::Text(text) => {
                        assert!(self.marked.is_empty(), "text comes after the end of the marked text");
                        self.text += text;
                    }
                    Out::Back => drop(self.text.pop()),
                    Out::Key if command == "deleteBackward:" => drop(self.text.pop()),
                    Out::Key => {}
                    Out::Marked(text, (from, to)) => {
                        assert!(from <= to && text.get(*from..*to).is_some());
                        self.marked = text.clone();
                    }
                }
            }
        }
    }

    /// What AppKit called in a view that keeps its text, on macOS 27.3.1, for keys of a keyboard: a key
    /// to the line, with the text that was then in the view. An `NSTextView` holds the same.
    const LOG: &str = include_str!("keying.log");

    #[test]
    fn a_program_has_the_text_that_a_view_of_appkit_has() {
        let (mut typing, mut line, mut source) = (Typing::default(), Line::default(), "");
        let mut keys = 0;
        for entry in LOG.lines().filter(|entry| !entry.starts_with('#')) {
            let Some((key, said)) = entry.split_once(": ") else {
                (typing, line) = (Typing::default(), Line::default());
                source = entry.strip_prefix("== ").unwrap_or(source);
                continue;
            };
            let (said, held) = said.rsplit_once("-> [").unwrap();
            let (text, marked) = held.rsplit_once(']').unwrap();
            let (mut text, marked) = (plain(text), marked.strip_prefix(" marked ").and_then(range));
            let calls = calls(said);
            let command = calls.iter().find_map(|call| if let Call::Do(name) = call { Some(name.as_str()) } else { None }).unwrap_or("");
            line.hear(&ask(&mut typing, &calls), command);
            keys += 1;
            // The log counts marked text in, which is always at the end.
            let units: Vec<u16> = text.encode_utf16().collect();
            let split = marked.map_or(units.len(), |(at, _)| at);
            text = String::from_utf16(&units[..split]).unwrap();
            let waiting = String::from_utf16(&units[split..]).unwrap();
            assert_eq!((&line.text, &line.marked), (&text, &waiting), "{source}, {key}: {said}");
            assert_eq!(typing.composing(), marked.is_some(), "{source}, {key}");
        }
        assert_eq!(keys, 134);
    }

    fn said(typing: &mut Typing, what: &str) -> Vec<Out> {
        ask(typing, &calls(what))
    }
    fn text(t: &str) -> Out {
        Out::Text(t.into())
    }
    fn marked(t: &str) -> Out {
        Out::Marked(t.into(), (t.len(), t.len()))
    }
    const NO_MARK: Out = Out::Marked(String::new(), (0, 0));

    #[test]
    fn a_key_is_a_command_or_text() {
        let t = &mut Typing::default();
        assert_eq!(said(t, "insert(a, none)"), [Out::Typed("a".into())]);
        // Option and a key, on a German keyboard.
        assert_eq!(said(t, "insert(@, none)"), [Out::Typed("@".into())]);
        assert_eq!(said(t, "do(insertNewline:)"), [Out::Key]);
        // Option and the up arrow: two commands, and one key.
        assert_eq!(said(t, "do(moveBackward:) do(moveToBeginningOfParagraph:)"), [Out::Key]);
        // A character of control is no text.
        assert_eq!(said(t, "insert(<3>, none)"), [Out::Key]);
        // The key that changes to another input method says nothing, and is nothing to the program.
        assert_eq!(said(t, ""), []);
        let long = "字".repeat(81);
        assert_eq!(said(t, &format!("insert({long}, none)")), [text(&long)]);
    }

    #[test]
    fn a_dead_key_and_a_letter_are_one_text() {
        let t = &mut Typing::default();
        assert_eq!(said(t, "mark(´, 1+0, none)"), [marked("´")]);
        assert_eq!(said(t, "insert(é, none)"), [NO_MARK, text("é")]);
        // A letter that takes no accent: both are text.
        assert_eq!(said(t, "mark(´, 1+0, none)"), [marked("´")]);
        assert_eq!(said(t, "insert(´, none) insert(x, none)"), [NO_MARK, text("´"), text("x")]);
        // A command: the accent first.
        assert_eq!(said(t, "mark(´, 1+0, none)"), [marked("´")]);
        assert_eq!(said(t, "insert(´, none) do(insertNewline:)"), [NO_MARK, text("´"), Out::Key]);
        // Twice: the first is text, and the second waits.
        assert_eq!(said(t, "mark(^, 1+0, none)"), [marked("^")]);
        assert_eq!(said(t, "insert(^, none) mark(^, 1+0, none)"), [NO_MARK, text("^"), marked("^")]);
    }

    #[test]
    fn marked_text_that_is_unmarked_stays() {
        let t = &mut Typing::default();
        said(t, "mark(に, 1+0, none)");
        assert_eq!(said(t, "unmark"), [NO_MARK, text("に")]);
        said(t, "mark(に, 1+0, none)");
        // A press of the pointer, or a shortcut, settles it too, and no key is there.
        assert_eq!(t.unmark(), [NO_MARK, text("に")]);
        assert_eq!(t.unmark(), []);
        // Empty marked text was taken back.
        said(t, "mark(n, 1+0, none)");
        assert_eq!(said(t, "mark(, 0+0, none)"), [NO_MARK]);
        assert_eq!(t.unmark(), []);
    }

    #[test]
    fn only_what_changed_of_the_marked_text_is_told() {
        let t = &mut Typing::default();
        assert_eq!(said(t, "mark(にほん, 3+0, none)"), [marked("にほん")]);
        assert_eq!(said(t, "mark(にほん, 3+0, none)"), []);
        // The same text, and another part of it: the bytes of its first two characters.
        assert_eq!(said(t, "mark(にほん, 0+2, none)"), [Out::Marked("にほん".into(), (0, 6))]);
        // Marked and inserted by one key: nobody sees it marked.
        let t = &mut Typing::default();
        assert_eq!(said(t, "mark(あ, 1+0, none) insert(あ, none)"), [Out::Typed("あ".into())]);
        // A range past the end is the end.
        assert_eq!(said(t, "mark(è, 1+1, none)"), [marked("è")]);
    }

    #[test]
    fn what_was_typed_can_be_replaced() {
        let t = &mut Typing::default();
        said(t, "insert(ㅎ, none)");
        assert_eq!(said(t, "insert(하, 0+1)"), [Out::Back, text("하")]);
        assert_eq!((t.selected_range(), t.text_in((0, 1))), ((1, 0), Some((0, "하".into()))));
        // The same again, and the key after it.
        assert_eq!(said(t, "insert(하, 0+1) insert(1, none)"), [Out::Typed("1".into())]);
        // From the list of accents, with no key.
        said(t, "insert(e, none)");
        assert_eq!(t.insert("é", Some((2, 1))), [Out::Back, text("é")]);
        assert_eq!(t.mark("è", (1, 1), Some((2, 1))), [Out::Back, marked("è")]);
        assert_eq!((t.marked_range(), t.text_in((0, 9))), (Some((2, 1)), Some((0, "하1è".into()))));
        assert_eq!(t.insert("è", None), [NO_MARK, text("è")]);
        // What is before the caret's text stays behind it.
        assert_eq!(t.insert("한", Some((0, 1))), [Out::Back, Out::Back, Out::Back, text("한1è")]);
    }

    #[test]
    fn after_a_command_nothing_before_it_is_known() {
        let t = &mut Typing::default();
        said(t, "insert(ab, none)");
        said(t, "do(moveLeft:)");
        assert_eq!((t.selected_range(), t.text_in((0, 2))), ((2, 0), None));
        assert_eq!(said(t, "insert(c, 0+1)"), [Out::Typed("c".into())]);
        assert_eq!(t.text_in((0, 9)), Some((2, "c".into())));
    }

    #[test]
    fn what_is_kept_has_an_end() {
        let t = &mut Typing::default();
        for _ in 0..KEPT + 10 {
            said(t, "insert(a, none)");
        }
        assert_eq!((t.recent.len(), t.selected_range()), (KEPT, (KEPT + 10, 0)));
    }
}
