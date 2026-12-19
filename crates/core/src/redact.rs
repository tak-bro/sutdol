//! Ports self-improve.py `redact` / `hide_pem` / `key_run` and learn.py `scrub`: credentials never reach the db or a prompt.

use crate::pystr::{compile, sub, sub_str};
use fancy_regex::Regex;
use std::sync::LazyLock;

// `sk-` starts a word (a JSON-escaped \n or a URL/ANSI escape before it still counts) and then has a vendor prefix,
// a digit somewhere in 20+ key characters, or 20+ unbroken alphanumerics.
const SK: &str = concat!(
    r"(?:(?<![A-Za-z0-9])|(?<=\\[nrt])|(?<=%[0-9A-Fa-f]{2})|(?<=\\u[0-9A-Fa-f]{4})",
    r"|(?<=[\[;]m)|(?<=[\[;][0-9]m)|(?<=[\[;][0-9]{2}m)|(?<=;[0-9]{3}m)|(?<=\[[0-9]{3}m))sk-(?:(?:ant|proj|svcacct|admin|or-v1|lf)-[A-Za-z0-9_-]{16,}",
    r"|(?=[A-Za-z_-]{0,64}[0-9])[A-Za-z0-9_-]{20,}|[A-Za-z0-9]{20,})"
);

static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        &format!(
            "{}{SK}{}",
            r"(?:gh[pousr]_|github_pat_)[A-Za-z0-9_]{20,}|",
            concat!(
                r"|AKIA[0-9A-Z]{16}|xox[abprs]-[A-Za-z0-9-]{10,}",
                r"|eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}"
            )
        ),
        "",
    )
});
static PEM_MARK: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"-----(BEGIN|END) [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----",
        "",
    )
});
static KEY_RUN: LazyLock<Regex> = LazyLock::new(|| compile(r"[A-Za-z0-9+/=\\]{16,}", ""));

static ENV_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r#"\b([A-Za-z_][A-Za-z0-9_]*(?:KEY|TOKEN|SECRET|PASS|PASSWORD|PASSWD|PWD|AUTH)[A-Za-z0-9_]*=)(?:'[^']*'|"[^"]*"|\S+)"#,
        "i",
    )
});
static BEARER: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"\b(Bearer)(\s+)[A-Za-z0-9._~+/=-]{8,}|\b(token|Basic)(\s+)[A-Za-z0-9._~+/=-]{20,}",
        "i",
    )
});
static URL_CRED: LazyLock<Regex> =
    LazyLock::new(|| compile(r"\b([a-z][a-z0-9+.-]*://)[^/\s:@]+:[^/\s@]+@", "i"));

/// `SECRET.sub(mark, text)`. Every alternative starts with a literal, so a text with none of them skips the regex:
/// the pattern has lookarounds and runs on the slow backtracking engine.
fn sub_secret(text: &str, mark: &str) -> String {
    const STARTS: [&str; 10] = [
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "sk-",
        "AKIA",
        "xox",
        "eyJ",
    ];
    if STARTS.iter().any(|p| text.contains(p)) {
        sub_str(&SECRET, text, mark)
    } else {
        text.to_string()
    }
}

/// `key_run`: a run reads as key material when it has both cases and a digit or `+`.
fn key_run(run: &str, mark: &str) -> String {
    let mixed = run.to_lowercase() != run && run.to_uppercase() != run;
    if mixed && run.chars().any(|c| c.is_ascii_digit() || c == '+') {
        mark.to_string()
    } else {
        run.to_string()
    }
}

/// `hide_pem`: every PEM key block becomes `mark`; a marker left unpaired also hides every key-looking run.
pub fn hide_pem(text: &str, mark: &str) -> String {
    if !text.contains("PRIVATE KEY") {
        return text.to_string();
    }
    let mut out = String::new();
    let (mut done, mut begin, mut cut) = (0usize, None::<(usize, usize)>, false);
    for caps in PEM_MARK.captures_iter(text).flatten() {
        let m = caps.get(0).expect("group 0");
        if &caps[1] == "BEGIN" {
            begin = begin.or(Some((m.start(), m.end())));
            continue;
        }
        cut = cut || begin.is_none();
        out.push_str(&text[done..begin.map_or(m.start(), |b| b.0)]);
        out.push_str(mark);
        done = m.end();
        begin = None;
    }
    if let Some((start, end)) = begin {
        cut = true;
        out.push_str(&text[done..start]);
        out.push_str(mark);
        done = end;
    }
    out.push_str(&text[done..]);
    if !cut {
        return out;
    }
    // whole tokens first: the run pass would cut one in the middle and SECRET would no longer match the rest
    let text = sub_secret(&out, mark);
    sub(&KEY_RUN, &text, |c| key_run(&c[0], mark))
}

/// self-improve.py `redact`.
pub fn redact(text: &str) -> String {
    sub_secret(&hide_pem(text, "<secret>"), "<secret>")
}

/// True when a case-insensitive pattern needing one of `words` (lowercase ASCII) cannot match `text`. A text with
/// any non-ASCII character is never ruled out: Unicode case folding maps a few of them onto ASCII letters (U+212A
/// KELVIN SIGN folds to k, U+017F LONG S to s).
fn lacks_any(text: &str, words: &[&str]) -> bool {
    text.is_ascii() && {
        let lower = text.to_ascii_lowercase();
        !words.iter().any(|w| lower.contains(w))
    }
}

/// learn.py `scrub`: `redact` plus NAME_KEY=value, Bearer tokens and URL credentials. Each pass is skipped when
/// the text lacks a literal its pattern requires (the backtracking engine is the costly part of a transcript walk),
/// which never changes the result.
pub fn scrub(text: &str) -> String {
    let mut text = redact(text);
    if text.contains('=') && !lacks_any(&text, &["key", "token", "secret", "pass", "pwd", "auth"]) {
        text = sub(&ENV_SECRET, &text, |c| format!("{}<redacted>", &c[1]));
    }
    if !lacks_any(&text, &["bearer", "token", "basic"]) {
        text = sub(&BEARER, &text, |c| {
            let g = |a, b| c.get(a).or_else(|| c.get(b)).map_or("", |m| m.as_str());
            format!("{}{}<redacted>", g(1, 3), g(2, 4))
        });
    }
    if text.contains("://") && text.contains('@') {
        text = sub(&URL_CRED, &text, |c| format!("{}<redacted>@", &c[1]));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `scrub` with every pass run: the reference the prefiltered one must equal.
    fn scrub_unfiltered(text: &str) -> String {
        let text = redact(text);
        let text = sub(&ENV_SECRET, &text, |c| format!("{}<redacted>", &c[1]));
        let text = sub(&BEARER, &text, |c| {
            let g = |a, b| c.get(a).or_else(|| c.get(b)).map_or("", |m| m.as_str());
            format!("{}{}<redacted>", g(1, 3), g(2, 4))
        });
        sub(&URL_CRED, &text, |c| format!("{}<redacted>@", &c[1]))
    }

    /// Property: skipping a pass whose literal is missing never changes the result, Unicode case folding included
    /// (U+212A folds to k, U+017F to s).
    #[test]
    fn prefiltered_scrub_equals_every_pass() {
        let parts = [
            "API_KEY=",
            "\u{212a}EY=",
            "PA\u{17f}\u{17f}=",
            "token ",
            "Bearer ",
            "bAsIc ",
            "https://",
            "u:p@",
            "@",
            "=",
            "abcdefghijklmnopqrstuvwx1",
            "'q z'",
            " ",
            "\n",
            "sk-",
            "ghp_",
            "x",
            "한",
        ];
        let mut seed: u64 = 0x5c1b;
        for case in 0..3000 {
            let mut text = String::new();
            for _ in 0..(case % 13) {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                text.push_str(parts[(seed >> 33) as usize % parts.len()]);
            }
            assert_eq!(
                scrub(&text),
                scrub_unfiltered(&text),
                "case {case}: {text:?}"
            );
        }
    }

    // Expected values below are python3 output of SI.redact / learn.scrub on the same input (Python reference learn.py @ 83eeea20).
    #[test]
    fn redact_hides_vendor_keys_and_keeps_lookalikes() {
        for (input, want) in [
            (
                "key sk-ant-api03-abcdefghijklmnop1234 end",
                "key <secret> end",
            ),
            ("ghp_abcdefghijklmnopqrstuv1234 x", "<secret> x"),
            ("AKIAABCDEFGHIJKLMNOP", "<secret>"),
            ("xoxb-1234567890-abc", "<secret>"),
            (
                "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abcdefghijk",
                "<secret>",
            ),
            (
                "task-abcdefghijklmnopqrstuvwxyz disk-1234567890123456789012",
                "task-abcdefghijklmnopqrstuvwxyz disk-1234567890123456789012",
            ),
            ("한글 sk-abcdefghij1234567890xy 🙂", "한글 <secret> 🙂"),
            ("\\nsk-abcdefghij1234567890xy", "\\n<secret>"),
            ("%2Fsk-abcdefghij1234567890xy", "%2F<secret>"),
            ("\u{1b}[31msk-abcdefghij1234567890xy", "\u{1b}[31m<secret>"),
        ] {
            assert_eq!(redact(input), want, "{input}");
        }
    }

    #[test]
    fn pem_blocks_and_unpaired_markers() {
        let pem = "a -----BEGIN RSA PRIVATE KEY-----\nMIIabc\n-----END RSA PRIVATE KEY----- b";
        assert_eq!(redact(pem), "a <secret> b");
        // unpaired BEGIN: the rest is cut and mixed-case digit runs elsewhere go too
        assert_eq!(
            redact("Zm9vQmFyMTIzNDU2Nzg5 -----BEGIN PRIVATE KEY-----\nabc"),
            "<secret> <secret>\nabc"
        );
        assert_eq!(redact("no key here"), "no key here");
    }

    #[test]
    fn scrub_covers_env_bearer_and_url_credentials() {
        for (input, want) in [
            ("API_KEY=abc123 next", "API_KEY=<redacted> next"),
            (
                "export db_password='a b c' x",
                "export db_password=<redacted> x",
            ),
            ("MY_TOKEN=\"x y\" z", "MY_TOKEN=<redacted> z"),
            (
                "Authorization: Bearer abcdefgh12345",
                "Authorization: Bearer <redacted>",
            ),
            ("bearer   abcdefgh", "bearer   <redacted>"),
            ("Basic abcdefghijklmnopqrstuv==", "Basic <redacted>"),
            ("token short", "token short"),
            (
                "git clone https://user:pa55@github.com/x",
                "git clone https://<redacted>@github.com/x",
            ),
            ("한국어 XPASS=값 🙂", "한국어 XPASS=<redacted> 🙂"),
            ("한국어 PASS=값 🙂", "한국어 PASS=값 🙂"),
            ("keyboard=1", "keyboard=1"),
        ] {
            assert_eq!(scrub(input), want, "{input}");
        }
    }
}
