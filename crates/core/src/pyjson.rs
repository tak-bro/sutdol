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
        Value::Number(n) => out.push_str(&py_number(n)),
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

/// A JSON number as Python prints it. With `arbitrary_precision` the literal is kept as written, so an integer stays
/// digit-exact (`-0` prints `0`) and a float goes through `float.__repr__`: shortest round-trip digits, positional for
/// 1e-4 <= |x| < 1e16, else `1e-05` / `1.5e+16` style.
pub fn py_number(n: &serde_json::Number) -> String {
    let lit = n.to_string();
    if !lit.contains(['.', 'e', 'E']) {
        return if lit == "-0" { "0".into() } else { lit };
    }
    let Ok(x) = lit.parse::<f64>() else {
        return lit;
    };
    if x == 0.0 {
        return if x.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    if x.is_infinite() {
        return if x < 0.0 { "-inf" } else { "inf" }.into();
    }
    // `{:e}` gives the shortest round-trip digits as `d.ddde<exp>`
    let sci = format!("{x:e}");
    let (mant, exp) = sci.split_once('e').expect("exponent");
    let exp: i32 = exp.parse().expect("exponent digits");
    let (sign, mant) = mant.strip_prefix('-').map_or(("", mant), |m| ("-", m));
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    if !(-4..16).contains(&exp) {
        let frac = if digits.len() > 1 {
            format!(".{}", &digits[1..])
        } else {
            String::new()
        };
        let sign_exp = if exp < 0 { '-' } else { '+' };
        return format!("{sign}{}{frac}e{sign_exp}{:02}", &digits[..1], exp.abs());
    }
    let body = if exp < 0 {
        format!("0.{}{digits}", "0".repeat((-exp - 1) as usize))
    } else if digits.len() as i32 <= exp + 1 {
        format!(
            "{digits}{}.0",
            "0".repeat((exp + 1) as usize - digits.len())
        )
    } else {
        format!(
            "{}.{}",
            &digits[..exp as usize + 1],
            &digits[exp as usize + 1..]
        )
    };
    format!("{sign}{body}")
}

/// Python truthiness of a parsed JSON value (`if row.get("uuid")`).
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

/// Python `str(value)` of a parsed JSON value: a string as is, the rest as its `repr` (None, True, 5, ['a'], {'k': 1}).
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => py_repr(other),
    }
}

fn py_repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => py_number(n),
        Value::String(s) => {
            // Python picks double quotes only when the text holds ' and no ".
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
                    c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                        let _ = write!(out, "\\x{:02x}", c as u32);
                    }
                    c => out.push(c),
                }
            }
            out.push(q);
            out
        }
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, x)| format!("{}: {}", py_repr(&Value::String(k.clone())), py_repr(x)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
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

    // python3: str(None), str(True), str(5), str(["a", "it's"]), str({"k": [1, None]}), bool({}), bool("0"), bool(0.0)
    #[test]
    fn python_str_and_truthiness() {
        assert_eq!(py_str(&Value::Null), "None");
        assert_eq!(py_str(&json!(true)), "True");
        assert_eq!(py_str(&json!(5)), "5");
        assert_eq!(py_str(&json!(["a", "it's"])), "['a', \"it's\"]");
        assert_eq!(py_str(&json!({"k": [1, null]})), "{'k': [1, None]}");
        assert_eq!(py_str(&json!("한")), "한");
        assert!(
            !truthy(&json!({}))
                && truthy(&json!("0"))
                && !truthy(&json!(0.0))
                && !truthy(&Value::Null)
        );
    }

    // python3: json.dumps(json.loads(x)) for each literal
    #[test]
    fn numbers_print_like_python() {
        for (lit, want) in [
            ("1e-05", "1e-05"),
            ("0.00001", "1e-05"),
            ("1e21", "1e+21"),
            (
                "123456789012345678901234567890",
                "123456789012345678901234567890",
            ),
            ("12345678901234567.0", "1.2345678901234568e+16"),
            ("-0.0", "-0.0"),
            ("-0", "0"),
            ("1.5", "1.5"),
            ("1e16", "1e+16"),
            ("1e15", "1000000000000000.0"),
            ("0.0001", "0.0001"),
            ("123.456", "123.456"),
            ("-2.5E+3", "-2500.0"),
            ("1.5e300", "1.5e+300"),
            ("5e-324", "5e-324"),
        ] {
            let v: Value = serde_json::from_str(lit).unwrap();
            assert_eq!(py_str(&v), want, "{lit}");
            assert_eq!(dumps(&v, Style::DEFAULT), want, "{lit}");
        }
    }
}
