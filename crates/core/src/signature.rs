//! Ports self-improve.py `error_line` and `signature`: the line that names an error, folded into a grouping key.

use crate::pystr::{clip, compile, found, is_alpha, lstrip, splitlines, strip, sub, sub_str};
use crate::redact::{hide_pem, redact};
use fancy_regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

const SIGNATURE_MAX: usize = 160;
const TRACEBACK: &str = "Traceback (most recent call last):";

static TAG: LazyLock<Regex> = LazyLock::new(|| compile(r"</?[a-z_]+>", ""));
static EXIT: LazyLock<Regex> = LazyLock::new(|| compile(r"^Exit code \d+$", ""));
static EXCEPTION: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"^[A-Za-z_][\w.]*(?:Error|Exception|Exit|Interrupt|Warning)\b",
        "",
    )
});
pub(crate) static HOOK: LazyLock<Regex> =
    LazyLock::new(|| compile(r"hooks/([A-Za-z0-9_.-]+\.(?:py|sh|js|mjs|ts))", ""));
static PATH: LazyLock<Regex> =
    LazyLock::new(|| compile(r#"(?:~|\.{0,2})?/[^\s'"`()\[\]{}<>,;:]+"#, ""));
static UUID: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b",
        "i",
    )
});
static HEX: LazyLock<Regex> = LazyLock::new(|| compile(r"\b[0-9a-f]{7,40}\b", "i"));
static NUM: LazyLock<Regex> = LazyLock::new(|| compile(r"\d+(?:\.\d+)?", ""));
pub(crate) static WS: LazyLock<Regex> = LazyLock::new(|| compile(r"\s+", ""));

/// `" ".join(text.split())`: whitespace runs folded to one space, ends stripped.
pub(crate) fn fold_ws(text: &str) -> String {
    strip(&sub_str(&WS, text, " ")).to_string()
}
static FILLER: LazyLock<Regex> =
    LazyLock::new(|| compile(r"^exit: |^Exit code |<n>|<hex>|<id>|<path>|<empty>", ""));
static LETTER: LazyLock<Regex> = LazyLock::new(|| compile(r"[A-Za-z]", ""));

/// The line that names the error: the first non-empty one, except a bare `Exit code N` defers to the line under it,
/// a Python traceback is named by its last exception line, and a JSON array of issues by its first message.
pub fn error_line(text: &str) -> String {
    let text = hide_pem(text, "[private key]");
    if lstrip(&text).starts_with('[')
        && let Ok(Value::Array(issues)) = serde_json::from_str::<Value>(&text)
        && let Some(Value::Object(first)) = issues.first()
        && let Some(Value::String(message)) = first.get("message")
    {
        return message.clone();
    }
    let lines: Vec<String> = splitlines(&text)
        .into_iter()
        .map(|x| strip(&sub_str(&TAG, x, "")).to_string())
        .filter(|ln| !ln.is_empty())
        .collect();
    let exited = lines.len() > 1 && found(&EXIT, &lines[0]);
    let mut body: &[String] = if exited { &lines[1..] } else { &lines };
    let raised: Vec<String>;
    if body.first().is_some_and(|l| l == TRACEBACK) {
        raised = body
            .iter()
            .filter(|l| found(&EXCEPTION, l))
            .cloned()
            .collect();
        if let Some(last) = raised.last() {
            body = std::slice::from_ref(last);
        }
    }
    let first = body.first().cloned().unwrap_or_default();
    if exited {
        format!("exit: {first}")
    } else {
        first
    }
}

/// The error line normalized (paths, ids, numbers folded); a line that names nothing is told apart by `prog`.
pub fn signature(text: &str, prog: &str) -> String {
    let line = redact(&error_line(text));
    if let Ok(Some(hook)) = HOOK.captures(&line) {
        return format!("hook:{}", &hook[1]);
    }
    let line = sub_str(&UUID, &line, "<id>");
    let line = sub_str(&PATH, &line, "<path>");
    let line = sub(&HEX, &line, |c| {
        if is_alpha(&c[0]) {
            c[0].to_string()
        } else {
            "<hex>".to_string()
        }
    });
    let line = sub_str(&NUM, &line, "<n>");
    let line = fold_ws(&line);
    let sig = match clip(&line, SIGNATURE_MAX) {
        "" => "<empty>".to_string(),
        s => s.to_string(),
    };
    let named = found(&LETTER, &sub_str(&FILLER, &sig, ""));
    if !prog.is_empty() && !named {
        clip(&format!("{sig} · {prog}"), SIGNATURE_MAX).to_string()
    } else {
        sig
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values: python3 SI.error_line / SI.signature (Python reference learn.py @ 83eeea20) on the same input.
    #[test]
    fn error_line_cases() {
        for (input, want) in [
            (
                "Exit code 1\nGraphQL: Could not resolve",
                "exit: GraphQL: Could not resolve",
            ),
            ("Exit code 1", "Exit code 1"),
            (
                "Exit code 2\r\nfatal: not a git repository (또는 상위) 🙂\r\n",
                "exit: fatal: not a git repository (또는 상위) 🙂",
            ),
            (
                "Exit code 1\nTraceback (most recent call last):\n  File \"x.py\", line 1\nValueError: bad 값",
                "exit: ValueError: bad 값",
            ),
            (
                "Traceback (most recent call last):\n  x\nKeyError: 'a'\nDuring handling\nOSError: boom",
                "OSError: boom",
            ),
            (
                "Traceback (most recent call last):\n  x",
                "Traceback (most recent call last):",
            ),
            (
                "<tool_use_error>File not found</tool_use_error>",
                "File not found",
            ),
            ("[{\"message\": \"Invalid input\"}, 2]", "Invalid input"),
            ("[not json\nsecond", "[not json"),
            ("  \n\u{85}\nreal\u{2028}other", "real"),
            ("", ""),
            (
                "a\n-----BEGIN PRIVATE KEY-----\nabc\n-----END PRIVATE KEY-----\nb",
                "a",
            ),
            (
                "-----BEGIN PRIVATE KEY-----\nabc\n-----END PRIVATE KEY-----\nb",
                "[private key]",
            ),
        ] {
            assert_eq!(error_line(input), want, "{input:?}");
        }
    }

    #[test]
    fn signature_cases() {
        for (input, prog, want) in [
            (
                "Exit code 1\nGraphQL: Could not resolve to a PullRequest",
                "gh",
                "exit: GraphQL: Could not resolve to a PullRequest",
            ),
            ("Exit code 1", "grep", "Exit code <n> · grep"),
            ("Exit code 1", "", "Exit code <n>"),
            (
                "PreToolUse:Bash hook error: [~/.claude/hooks/commit-convention.py]: subject must be English",
                "git",
                "hook:commit-convention.py",
            ),
            (
                "Error at /Users/x/a b.py:12 for 3f2c1a9b-1234-5678-9abc-def012345678",
                "",
                "Error at <path> b.py:<n> for <id>",
            ),
            (
                "sha deadbeef1 and abcdefabc and 12345678",
                "",
                "sha <hex> and abcdefabc and <hex>",
            ),
            (
                "ENOENT ~/x/y ./z ../w 1.5s",
                "",
                "ENOENT <path> <path> <path> <n>s",
            ),
            (
                "한글 오류 🙂 코드 42",
                "bash",
                "한글 오류 🙂 코드 <n> · bash",
            ),
            (
                "key sk-ant-api03-abcdefghijklmnop1234 failed",
                "",
                "key <secret> failed",
            ),
            ("\n\n", "", "<empty>"),
            ("\n\n", "gh", "<empty> · gh"),
            ("Exit code 7\n/tmp/x", "rm", "exit: <path> · rm"),
            ("٣ items", "", "<n> items"),
        ] {
            assert_eq!(signature(input, prog), want, "{input:?} {prog}");
        }
    }
}
