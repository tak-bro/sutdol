//! Python `str` semantics the port must keep: code-point slicing and Unicode whitespace (`str.strip`, `str.split`).

/// `s[:n]` — n code points, not bytes.
pub fn clip(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// `len(s)` in code points.
pub fn len(s: &str) -> usize {
    s.chars().count()
}

/// `str.isspace` for one character (differs from `char::is_whitespace`: includes U+001C..U+001F).
pub fn is_space(c: char) -> bool {
    matches!(c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | '\u{1c}'..='\u{1f}' | ' ' | '\u{85}' | '\u{a0}' | '\u{1680}'
        | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}')
}

/// `str.strip()`.
pub fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// `str.split()` with no argument: runs of whitespace separate, no empty items.
pub fn split(s: &str) -> Vec<&str> {
    s.split(is_space).filter(|w| !w.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_counts_code_points() {
        assert_eq!(clip("한🙂국어x", 3), "한🙂국");
        assert_eq!(clip("ab", 5), "ab");
        assert_eq!(clip("ab", 0), "");
        assert_eq!(len("한🙂"), 2);
    }

    #[test]
    fn whitespace_matches_python() {
        // python3: "\x1c a\xa0b　c\x85 ".split() == ['a', 'b', 'c']; " \x1f".strip() == ""
        assert_eq!(split("\u{1c} a\u{a0}b\u{3000}c\u{85} "), ["a", "b", "c"]);
        assert_eq!(strip(" \u{1f}\u{200a}x\u{2028}"), "x");
        assert!(!is_space('\u{200b}'));
    }
}
