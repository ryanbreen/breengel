//! Every loop in what reads a font is paid for from a budget, or says at its end why it needs none.
//!
//! `Data` cannot be had without a budget and each of its reads is paid for, so a loop that reads in every turn ends by itself.
//! This looks for the others: one that someone adds later and forgets to pay for.

const FILES: [&str; 8] = ["aat.rs", "cff.rs", "color.rs", "data.rs", "face.rs", "glyf.rs", "layout.rs", "vary.rs"];
/// What a loop may say of itself: that its body reads, that it is paid for elsewhere, or how few its turns are.
const REASONS: [&str; 7] = ["reads", "was read", "paid", "halves", "at most", "each once", "turns"];

/// Whether a line begins a loop, or goes over something with a closure.
fn goes_round(line: &str) -> bool {
    let word = |w: &str| line.starts_with(w) || [" ", "{ ", ": ", "(", "| "].iter().any(|b| line.contains(&format!("{b}{w}")));
    let over = [".map(", ".filter(", ".find(", ".find_map(", ".filter_map(", ".any(", ".all(", ".sum", ".position(", ".flat_map(", ".fold(", ".min()", ".max()"].iter().any(|a| line.contains(a));
    (word("for ") && line.contains(" in ")) || word("while ") || word("loop {") || over && (line.contains("..") && line.contains("(0..") || line.contains(".iter") || line.contains(".zip("))
}

#[test]
fn every_loop_over_a_font_is_paid_for() {
    let (mut wrong, mut loops) = (Vec::new(), 0);
    for file in FILES {
        let text = std::fs::read_to_string(format!("{}/src/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        for (n, line) in text.split("#[cfg(test)]").next().unwrap().lines().enumerate() {
            let (code, reason) = line.split_once(" // ").unwrap_or((line, ""));
            let code = code.trim();
            if code.starts_with("//") { continue; }
            // A number of the font is a `Num`, which cannot run over and is no index by itself.
            let plain = ["u8", "u16", "u24", "u32"].iter().any(|t| code.contains(&format!("usize::from(d.{t}(")) || code.contains(&format!(".{t}(")) && code.contains(")? as usize"));
            if plain { wrong.push(format!("{file}:{}: a number of the font that is no Num: {code}", n + 1)); }
            if !goes_round(code) || code.starts_with("impl") { continue; }
            loops += 1;
            if !(code.contains(".count(") || code.contains(".each(") || REASONS.iter().any(|r| reason.contains(r))) { wrong.push(format!("{file}:{}: a loop that nothing pays for: {code}", n + 1)); }
        }
    }
    assert!(loops > 60, "only {loops} loops were found");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
