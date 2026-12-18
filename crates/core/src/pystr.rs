//! Python `str` and `re` semantics the port must keep: code-point slicing, Unicode whitespace (`str.strip`, `str.split`,
//! `str.splitlines`, `str.isalpha`) and Python-flavoured regexes on `fancy-regex` (`re.sub`, Unicode `\w \s \b`, `$`).

use fancy_regex::{Captures, Regex, RegexBuilder};
use std::sync::LazyLock;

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

/// `str.lstrip()`.
pub fn lstrip(s: &str) -> &str {
    s.trim_start_matches(is_space)
}

/// `str.splitlines()`: line boundaries are \n \r \r\n \v \f \x1c-\x1e \x85 U+2028 U+2029; no trailing empty line.
pub fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut iter) = (0, s.char_indices().peekable());
    while let Some((i, c)) = iter.next() {
        if !matches!(
            c,
            '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{1c}'
                ..='\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) {
            continue;
        }
        out.push(&s[start..i]);
        start = i + c.len_utf8();
        if c == '\r' && iter.peek().is_some_and(|&(_, n)| n == '\n') {
            start += 1;
            iter.next();
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// Python `repr(str)`: single quotes unless the text holds one and no double quote; backslash, quote, \n \r \t and
/// control characters escaped.
pub fn repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() && (c as u32) < 0x100 => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

/// Python `str(OSError)` for an error on `path`: `[Errno 2] No such file or directory: '/x'`. An error without an errno
/// keeps Rust's text.
pub fn os_error(e: &std::io::Error, path: &str) -> String {
    match e.raw_os_error() {
        Some(n) => {
            let text = e.to_string();
            let msg = text.split(" (os error").next().unwrap_or(&text);
            format!("[Errno {n}] {msg}: {}", repr(path))
        }
        None => e.to_string(),
    }
}

static ALPHA: LazyLock<Regex> = LazyLock::new(|| compile(r"\A\p{L}+\z", ""));

/// `str.isalpha()`: non-empty, every code point a letter (Unicode category L*).
pub fn is_alpha(s: &str) -> bool {
    ALPHA.is_match(s).unwrap_or(false)
}

const WORD: &str = r"\p{L}\p{N}_";

/// Rewrites a Python `re` pattern into fancy-regex syntax with Python's str-pattern meaning:
/// `\w` = letters, numbers and `_` (str.isalnum), `\s` also covers \x1c-\x1f (str.isspace), `\b` follows that `\w`,
/// and `$` also matches before a final "\n". Everything else passes through.
pub fn translate(pattern: &str) -> String {
    let mut out = String::new();
    let mut in_class = false;
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let n = chars.next().expect("pattern ends with a backslash");
                match (n, in_class) {
                    ('w', false) => out.push_str(&format!("[{WORD}]")),
                    ('w', true) => out.push_str(WORD),
                    ('s', false) => out.push_str(r"[\s\x1c-\x1f]"),
                    ('s', true) => out.push_str(r"\s\x1c-\x1f"),
                    ('S', false) => out.push_str(r"[^\s\x1c-\x1f]"),
                    ('b', false) => out.push_str(&format!(
                        "(?:(?<=[{WORD}])(?![{WORD}])|(?<![{WORD}])(?=[{WORD}]))"
                    )),
                    ('W' | 'S' | 'b', _) => panic!("unsupported escape \\{n} in {pattern}"),
                    _ => {
                        out.push('\\');
                        out.push(n);
                    }
                }
            }
            '[' if !in_class => {
                in_class = true;
                out.push(c);
            }
            ']' if in_class => {
                in_class = false;
                out.push(c);
            }
            '$' if !in_class => out.push_str(r"(?:(?=\n?\z))"),
            _ => out.push(c),
        }
    }
    out
}

/// Compiles a Python pattern; `flags` holds `i` (re.I) and/or `s` (re.S). Patterns are literals in this crate, so a
/// bad one is a programming error.
pub fn compile(pattern: &str, flags: &str) -> Regex {
    let flags: String = flags.chars().filter(|c| matches!(c, 'i' | 's')).collect();
    let translated = if flags.is_empty() {
        translate(pattern)
    } else {
        format!("(?{flags}){}", translate(pattern))
    };
    // Python never gives up on a backtracking pattern; keep the engine's limit far out of reach of real input.
    RegexBuilder::new(&translated)
        .backtrack_limit(1_000_000_000)
        .build()
        .unwrap_or_else(|e| panic!("bad pattern {pattern}: {e}"))
}

/// `rx.sub(f, text)`: every non-overlapping match replaced by `f(match)`.
pub fn sub(rx: &Regex, text: &str, f: impl Fn(&Captures) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for caps in rx.captures_iter(text) {
        let Ok(caps) = caps else { break };
        let m = caps.get(0).expect("group 0");
        out.push_str(&text[last..m.start()]);
        out.push_str(&f(&caps));
        last = m.end();
    }
    out.push_str(&text[last..]);
    out
}

/// `rx.sub(repl, text)` with a fixed replacement.
pub fn sub_str(rx: &Regex, text: &str, repl: &str) -> String {
    sub(rx, text, |_| repl.to_string())
}

/// `rx.search(text) is not None`.
pub fn found(rx: &Regex, text: &str) -> bool {
    rx.is_match(text).unwrap_or(false)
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

    #[test]
    fn splitlines_matches_python() {
        // python3: "a\r\nb\rc\x0bd\x85e\u2028f\n".splitlines() == ['a','b','c','d','e','f']; "a\n\nb".splitlines() == ['a','','b']
        assert_eq!(
            splitlines("a\r\nb\rc\u{b}d\u{85}e\u{2028}f\n"),
            ["a", "b", "c", "d", "e", "f"]
        );
        assert_eq!(splitlines("a\n\nb"), ["a", "", "b"]);
        assert!(splitlines("").is_empty());
        assert_eq!(splitlines("\n"), [""]);
    }

    #[test]
    fn isalpha_is_unicode_letters() {
        // python3: "한글".isalpha(), "abc".isalpha(), not "ab1".isalpha(), not "".isalpha(), not "²".isalpha()
        assert!(is_alpha("한글") && is_alpha("abc"));
        assert!(!is_alpha("ab1") && !is_alpha("") && !is_alpha("\u{b2}"));
    }

    #[test]
    fn python_word_and_space_classes() {
        // python3: re.findall(r"\w+", "a²_\u0301b 한") == ['a²_', 'b', '한'] (combining mark is not \w, ² is)
        let w = compile(r"\w+", "");
        let all: Vec<&str> = w
            .find_iter("a\u{b2}_\u{301}b 한")
            .map(|m| m.unwrap().as_str())
            .collect();
        assert_eq!(all, ["a\u{b2}_", "b", "한"]);
        // python3: re.split(r"\s+", "a\x1cb") == ['a', 'b']; re.search(r"\bx\b", "한x") is None
        assert!(found(&compile(r"a\sb", ""), "a\u{1c}b"));
        assert!(!found(&compile(r"\bx\b", ""), "한x"));
        assert!(found(&compile(r"\bx\b", ""), "1 x!"));
    }

    #[test]
    fn dollar_matches_before_a_final_newline() {
        // python3: re.search(r"a$", "a\n") matches; re.search(r"a$", "a\n\n") does not
        let rx = compile(r"a$", "");
        assert!(found(&rx, "a\n") && found(&rx, "a") && !found(&rx, "a\n\n"));
    }

    #[test]
    fn sub_replaces_every_match_with_the_closure() {
        let rx = compile(r"\d+", "");
        assert_eq!(sub(&rx, "a1b22", |c| format!("<{}>", &c[0])), "a<1>b<22>");
        assert_eq!(sub_str(&rx, "no digits", "#"), "no digits");
    }
}
