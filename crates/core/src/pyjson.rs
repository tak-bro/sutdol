//! Writers matching Python `json.dumps` variants (learn.py / learn-recall.py call sites): ensure_ascii, separators, sort_keys.

use serde_json::Value;
use std::fmt::Write;

/// One `json.dumps` call shape.
#[derive(Clone, Copy)]
pub struct Style {
    pub ensure_ascii: bool,
    pub sort_keys: bool,
    pub item_sep: &'static str,
    pub key_sep: &'static str,
}

impl Style {
    /// `json.dumps(x)`: events.scopes, exposure rows.
    pub const DEFAULT: Style = Style {
        ensure_ascii: true,
        sort_keys: false,
        item_sep: ", ",
        key_sep: ": ",
    };
    /// `json.dumps(x, ensure_ascii=False)`: the hook's stdout.
    pub const UTF8: Style = Style {
        ensure_ascii: false,
        ..Style::DEFAULT
    };
    /// `json.dumps(x, ensure_ascii=False, sort_keys=True)`: recall.json (caller adds "\n"), call_context.
    pub const UTF8_SORTED: Style = Style {
        sort_keys: true,
        ..Style::UTF8
    };
    /// `json.dumps(x, ensure_ascii=False, separators=(",", ":"))`: schema_argv.
    pub const COMPACT: Style = Style {
        item_sep: ",",
        key_sep: ":",
        ..Style::UTF8
    };
}

pub fn dumps(v: &Value, style: Style) -> String {
    let mut out = String::new();
    write_value(&mut out, v, style);
    out
}

fn write_value(out: &mut String, v: &Value, st: Style) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => write_str(out, s, st.ensure_ascii),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(st.item_sep);
                }
                write_value(out, x, st);
            }
            out.push(']');
        }
        Value::Object(m) => {
            let mut entries: Vec<_> = m.iter().collect();
            if st.sort_keys {
                entries.sort_by(|a, b| a.0.cmp(b.0)); // UTF-8 byte order == code point order
            }
            out.push('{');
            for (i, (k, x)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push_str(st.item_sep);
                }
                write_str(out, k, st.ensure_ascii);
                out.push_str(st.key_sep);
                write_value(out, x, st);
            }
            out.push('}');
        }
    }
}

fn write_str(out: &mut String, s: &str, ensure_ascii: bool) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            // Python escapes everything outside ' '..='~' when ensure_ascii, only C0 controls otherwise.
            c if (c < ' ') || (ensure_ascii && !(' '..='~').contains(&c)) => {
                let mut units = [0u16; 2];
                for u in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{u:04x}");
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({"b": ["한국어", "🙂 x", "q\"\\\n\t\u{1}\u{7f}"], "a": {"z": 1, "y": null, "x": true}})
    }

    // Expected strings are python3 json.dumps output.
    #[test]
    fn default_escapes_non_ascii_with_surrogate_pairs() {
        assert_eq!(
            dumps(&sample(), Style::DEFAULT),
            r#"{"b": ["\ud55c\uad6d\uc5b4", "\ud83d\ude42 x", "q\"\\\n\t\u0001\u007f"], "a": {"z": 1, "y": null, "x": true}}"#
        );
    }

    #[test]
    fn utf8_sorted_keeps_text_and_sorts_keys() {
        assert_eq!(
            dumps(&sample(), Style::UTF8_SORTED),
            "{\"a\": {\"x\": true, \"y\": null, \"z\": 1}, \"b\": [\"한국어\", \"🙂 x\", \"q\\\"\\\\\\n\\t\\u0001\u{7f}\"]}"
        );
    }

    #[test]
    fn compact_has_no_spaces_and_keeps_order() {
        assert_eq!(
            dumps(&sample(), Style::COMPACT),
            "{\"b\":[\"한국어\",\"🙂 x\",\"q\\\"\\\\\\n\\t\\u0001\u{7f}\"],\"a\":{\"z\":1,\"y\":null,\"x\":true}}"
        );
    }
}
