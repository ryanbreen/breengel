//! A page of words, the same in every run.

const WORDS: &str = "a window keeps the last frame that it was given and shows it again when it comes to the front \
the text on this page is drawn by the graphics processor from the outlines of the font one glyph at a time \
every shape has the same pixels on each system and a test compares them with a slower drawing made by the processor \
scroll with two fingers and let go while they move then the page runs on and comes to rest by itself \
make the window narrower and the lines break again at once while you still hold its corner \
when nothing moves nothing is drawn and the program sleeps until the next key or the next touch";

/// `count` words in paragraphs, seeded.
pub fn page(count: usize) -> Vec<String> {
    let words: Vec<&str> = WORDS.split_whitespace().collect();
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    let mut paragraphs = vec![String::new()];
    let mut sentence = 0;
    for n in 0..count {
        let text = paragraphs.last_mut().expect("there is always one");
        let word = words[next(words.len())];
        if !text.is_empty() {
            text.push(' ');
        }
        if sentence == 0 {
            sentence = 6 + next(12);
            text.extend(word.chars().next().map(|c| c.to_ascii_uppercase()));
            text.push_str(&word[1..]);
        } else {
            text.push_str(word);
        }
        sentence -= 1;
        if sentence == 0 || n + 1 == count {
            text.push('.');
            if next(5) == 0 && n + 1 < count {
                paragraphs.push(String::new());
            }
        }
    }
    paragraphs
}
