//! Ports self-improve.py `HumanTurns`, `_CORRECTION_RULES`, `correction_rule`, `clean_human`, `turn_action`, `result_text`
//! and `_REJECTED`: a person telling the model its last action was wrong.

use crate::pystr::{clip, compile, found, len, lstrip, strip, sub_str};
use crate::signature::WS;
use fancy_regex::Regex;
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::LazyLock;

pub const REJECTED: &str = "The user doesn't want to proceed with this tool use.";
const REJECT_SAID: &str = "the user said:";
const ASK_REJECT: &str = "The user wants to clarify these questions";
const HUMAN_MAX: usize = 400;
const HUMAN_RAW_MAX: usize = 20000;
const REPEAT_MIN: usize = 15;

static BLOCK: LazyLock<Regex> =
    LazyLock::new(|| compile(r"<([a-z][a-z0-9_-]*)(?:\s[^>]*)?>.*?</\1(?:\s[^>]*)?>", "s"));
static ATTACH: LazyLock<Regex> =
    LazyLock::new(|| compile(r"\[(?:Image|Pasted text) #\d+[^\]]*\]", ""));
static COMMAND: LazyLock<Regex> =
    LazyLock::new(|| compile(r"<command-name>\s*/?([^<\s]+)\s*</command-name>", ""));
static NO_RETRACT: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"^(?:아니\S*|아냐|아닌데)\s*(?:됐|괜찮|그래|맞|알겠)|(?:있네|있구나|맞네|되네|그렇구나)[.!?~\s]*$",
        "",
    )
});
static COMMAND_NAME: LazyLock<Regex> = LazyLock::new(|| compile(r"[^a-z0-9:_-]", ""));

/// First match wins; precision first (see self-improve.py for the corpus numbers behind the exclusions).
static RULES: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    [
        ("revert", r"되돌려|원복|롤백|원래대로|\brevert\b|\bundo\b|\broll ?back\b"),
        ("said-before", r"말했잖|했잖아|라고\s*했(?:잖|는데|지)|하라고\s*했|하라했|하자고\s*했|\bi (?:said|told you|asked you)\b"),
        ("dont", concat!(
            r"하지\s*말(?:라|랬|라니까|라고)|(?:하|쓰|건드리|넣|만들|지우|바꾸|묻|추정하|물어보)지\s*마(?:라|요)?(?=[\s,.!?~]|$)",
            r"|\bdon'?t (?:do|touch|use|change|add|ask)\b|\bstop (?:doing|that|it)\b")),
        ("why", concat!(
            r"왜\s*(?:\S+\s+){0,4}?\S*?(?:했어|했냐|했지|했음|함\?|한\s*거|안\s*했|안\s*넣|안\s*해|만들었|바꿨|지웠|넣었|썼|돌렸|설치함|삭제함|물어보)",
            r"|\bwhy (?:did|would) you\b")),
        ("wrong", r"잘못\s*(?:이해|했|봤|만들|알|짚|된\s*거)|틀렸|엉뚱한|\byou(?:'re| are) wrong\b|\bthat'?s wrong\b"),
        ("not-that", concat!(
            r"그게\s*아니|그거\s*아니|그런\s*게\s*아니|그런게\s*아니|그\s*말이\s*아니|(?:그거|그건|그런거|그런\s*거|이거)\s*말고",
            r"|\bthat'?s not what\b|\bnot what i\b")),
        ("no", r"^(?:아니(?:야|고|지|요|라|ㄴ데|었|잖아)?|아닌데|아냐|노노|no|nope)(?=[\s,.!?~]|$)"),
    ]
    .into_iter()
    .map(|(name, rx)| (name, compile(rx, "i")))
    .collect()
});

/// `result_text`: a string as is, a list of content blocks as its text blocks joined by "\n", anything else "".
pub fn result_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .map(|b| match b.get("text") {
                Some(Value::String(s)) => s.as_str(),
                _ => "", // Python would raise on a non-string text; an empty line is the closest harmless reading
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// What the person typed: harness blocks and attachment markers out, whitespace folded.
pub fn clean_human(text: &str) -> String {
    let text = sub_str(&BLOCK, text, " ");
    let text = sub_str(&ATTACH, &text, " ");
    strip(&sub_str(&WS, &text, " ")).to_string()
}

/// The rule a cleaned message matches, else None. After a rejected tool use the next message is the person's
/// instruction instead (unless it takes the rejection back: 아니다).
pub fn correction_rule(text: &str, after_reject: bool, prev: Option<&str>) -> Option<&'static str> {
    for (name, rx) in RULES.iter() {
        if found(rx, text) && !(*name == "no" && found(&NO_RETRACT, text)) {
            return Some(name);
        }
    }
    if after_reject && !text.starts_with("아니다") {
        return Some("after-reject");
    }
    if len(text) >= REPEAT_MIN && prev == Some(text) {
        return Some("repeat");
    }
    None
}

/// The heaviest kind of tool the assistant used since the person's last message.
pub fn turn_action(tools: &BTreeSet<String>) -> &'static str {
    let has = |names: &[&str]| names.iter().any(|n| tools.contains(*n));
    if has(&["Edit", "Write", "NotebookEdit", "MultiEdit"]) {
        "edit"
    } else if has(&["Bash"]) {
        "bash"
    } else if has(&["Agent", "Task"]) {
        "agent"
    } else if tools.is_empty() {
        "reply"
    } else {
        "tool"
    }
}

/// One correction a turn produced: `correction:<action>:<command>` signature, the rule, what the person typed.
pub type Correction = (String, &'static str, String);

/// One transcript's rows in order -> its correction events.
#[derive(Debug)]
pub struct HumanTurns {
    tools: BTreeSet<String>,
    pub command: String,
    rejected: bool,
    prev: Option<String>,
    assistant: bool,
    /// Typed (origin human, not meta) messages seen so far.
    pub humans: usize,
}

impl Default for HumanTurns {
    fn default() -> Self {
        HumanTurns {
            tools: BTreeSet::new(),
            command: "-".into(),
            rejected: false,
            prev: None,
            assistant: false,
            humans: 0,
        }
    }
}

impl HumanTurns {
    fn event(&self, rule: &'static str, text: &str) -> Correction {
        (
            format!("correction:{}:{}", turn_action(&self.tools), self.command),
            rule,
            text.to_string(),
        )
    }

    pub fn feed(&mut self, row: &Value) -> Vec<Correction> {
        let content = row.get("message").and_then(|m| m.get("content"));
        let kind = row.get("type").and_then(Value::as_str);
        if kind == Some("assistant") {
            self.assistant = true;
            if let Some(Value::Array(blocks)) = content {
                for b in blocks {
                    if b.get("type").and_then(Value::as_str) == Some("tool_use")
                        && let Some(name) = b.get("name").and_then(Value::as_str)
                    {
                        self.tools.insert(name.to_string());
                    }
                }
            }
            return vec![];
        }
        if kind != Some("user") {
            return vec![];
        }
        let mut out = vec![];
        if let Some(Value::Array(blocks)) = content {
            for b in blocks {
                let errored = b.get("is_error").is_some_and(crate::pyjson::truthy);
                if b.get("type").and_then(Value::as_str) != Some("tool_result") || !errored {
                    continue;
                }
                let text = result_text(b.get("content"));
                if !text.starts_with(REJECTED) || text.contains(ASK_REJECT) {
                    continue;
                }
                let feedback = match text.split_once(REJECT_SAID) {
                    Some((_, said)) if len(said) <= HUMAN_RAW_MAX => clean_human(said),
                    _ => String::new(),
                };
                if !feedback.is_empty() && len(&feedback) <= HUMAN_MAX {
                    out.push(self.event("rejected", &feedback));
                } else if feedback.is_empty() {
                    self.rejected = true;
                }
            }
        }
        let human = row
            .get("origin")
            .is_some_and(|o| o.get("kind").and_then(Value::as_str) == Some("human"));
        if !human || row.get("isMeta").is_some_and(crate::pyjson::truthy) {
            return out;
        }
        self.humans += 1;
        let raw = result_text(content);
        let command = if lstrip(&raw).starts_with("<command-") {
            COMMAND.captures(&raw).ok().flatten()
        } else {
            None
        };
        let mut text = (len(&raw) <= HUMAN_RAW_MAX).then(|| clean_human(&raw));
        let mut rule = None;
        if let Some(caps) = command {
            let name = crate::pystr::sub_str(&COMMAND_NAME, &caps[1].to_lowercase(), "");
            self.command = format!("/{}", clip(&name, 40));
            text = None; // a slash command's arguments are a new task
        } else if self.assistant
            && let Some(t) = text.as_deref()
            && !t.is_empty()
            && len(t) <= HUMAN_MAX
            && !t.starts_with('!')
            && !matches!(
                row.get("promptSource").and_then(Value::as_str),
                Some("suggestion_accepted" | "sdk")
            )
        {
            rule = correction_rule(t, self.rejected, self.prev.as_deref());
        }
        if let (Some(rule), Some(t)) = (rule, text.as_deref()) {
            out.push(self.event(rule, t));
        }
        self.tools.clear();
        self.rejected = false;
        self.prev = text;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Expected values: python3 SI.correction_rule / SI.clean_human / SI.HumanTurns (agent-config 83eeea20).
    #[test]
    fn each_rule_hits_and_misses() {
        let cases: &[(&str, Option<&str>)] = &[
            ("그거 되돌려 줘", Some("revert")),
            ("please REVERT this", Some("revert")),
            ("it reverted", None),
            ("undo한 걸 롤백해", Some("revert")),
            ("아까 말했잖아", Some("said-before")),
            ("I said use rust", Some("said-before")),
            ("영어로 하라고 했는데", Some("said-before")),
            ("삭제하지 마", Some("dont")),
            ("삭제하지 마라.", Some("dont")),
            ("건드리지마요!", Some("dont")),
            ("수정하지 말라니까", Some("dont")),
            ("Don't touch it", Some("dont")),
            ("stop doing that", Some("dont")),
            ("하지 마세요", None),
            ("왜 그렇게 했어", Some("why")),
            ("왜 이 파일을 지웠어?", Some("why")),
            ("why did you do that", Some("why")),
            ("왜", None),
            ("잘못 이해했어", Some("wrong")),
            ("You're wrong", Some("wrong")),
            ("틀렸어 🙂", Some("wrong")),
            ("그게 아니라 영어로", Some("not-that")),
            ("그거 말고 다른 거", Some("not-that")),
            ("that's not what I meant", Some("not-that")),
            ("아니 그거 말고 영어로 커밋해 🙂", Some("not-that")),
            ("아니 이렇게 해", Some("no")),
            ("아니", Some("no")),
            ("No, use gh", Some("no")),
            ("nope.", Some("no")),
            ("아니요", Some("no")),
            ("아니다 그냥 해", None),
            ("아냐 됐어", None),
            ("아니 찾았네 있네", None),
            ("nothing here", None),
            ("한국어와 emoji 🙂", None),
        ];
        for (text, want) in cases {
            assert_eq!(correction_rule(text, false, None), *want, "{text}");
        }
    }

    #[test]
    fn after_reject_and_repeat() {
        assert_eq!(
            correction_rule("다른 파일에 써줘", true, None),
            Some("after-reject")
        );
        assert_eq!(correction_rule("아니다 그냥 해", true, None), None);
        assert_eq!(
            correction_rule("아니 이거 말고", true, None),
            Some("not-that")
        );
        let long = "keep going with the next step";
        assert_eq!(correction_rule(long, false, Some(long)), Some("repeat"));
        assert_eq!(
            correction_rule("keep going", false, Some("keep going")),
            None
        );
        assert_eq!(correction_rule(long, false, Some("other")), None);
    }

    #[test]
    fn dollar_in_rules_sees_a_final_newline() {
        // python3: correction_rule("건드리지 마\n") == "dont"; correction_rule("아니\n") == "no"
        assert_eq!(correction_rule("건드리지 마\n", false, None), Some("dont"));
        assert_eq!(correction_rule("아니\n", false, None), Some("no"));
    }

    #[test]
    fn clean_human_drops_blocks_and_attachments() {
        // python3 clean_human
        assert_eq!(
            clean_human("a <system-reminder>x\ny</system-reminder> b [Image #1] c"),
            "a b c"
        );
        assert_eq!(
            clean_human("<pasted_content id=\"1\">zz</pasted_content id=\"1\">end"),
            "end"
        );
        assert_eq!(
            clean_human("한 \u{a0}글\r\n🙂 [Pasted text #2 +5 lines] "),
            "한 글 🙂"
        );
        assert_eq!(clean_human("<a>x</b> keep"), "<a>x</b> keep");
    }

    fn user(text: &str) -> Value {
        json!({"type": "user", "origin": {"kind": "human"}, "message": {"content": text}})
    }
    fn assistant(tool: &str) -> Value {
        json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "t", "name": tool, "input": {}}]}})
    }

    #[test]
    fn turns_emit_corrections_with_action_and_command() {
        let mut t = HumanTurns::default();
        assert!(
            t.feed(&user("<command-name>/Orch:Go!</command-name>"))
                .is_empty()
        );
        assert_eq!(t.command, "/orch:go");
        // before any assistant row nothing can be corrected
        assert!(t.feed(&user("아니 그거 말고")).is_empty());
        assert!(t.feed(&assistant("Write")).is_empty());
        let got = t.feed(&user("아니 그거 말고 영어로 🙂"));
        assert_eq!(
            got,
            [(
                "correction:edit:/orch:go".to_string(),
                "not-that",
                "아니 그거 말고 영어로 🙂".to_string()
            )]
        );
        assert_eq!(t.humans, 3);
        // a meta or non-human row neither counts nor resets
        let meta = json!({"type": "user", "origin": {"kind": "human"}, "isMeta": true, "message": {"content": "되돌려"}});
        assert!(t.feed(&meta).is_empty());
        assert_eq!(t.humans, 3);
        // the same message twice in a row
        t.feed(&assistant("Bash"));
        assert!(t.feed(&user("keep going with the next step")).is_empty());
        let rep = t.feed(&user("keep going with the next step"));
        assert_eq!(rep[0].1, "repeat");
        assert_eq!(rep[0].0, "correction:reply:/orch:go");
    }

    #[test]
    fn rejected_tool_use_feedback_and_after_reject() {
        let mut t = HumanTurns::default();
        t.feed(&assistant("Bash"));
        let said = |s: &str| {
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "is_error": true,
                "content": format!("{REJECTED} The tool use was rejected. the user said: {s}")}]}})
        };
        let got = t.feed(&said("그 파일 말고 <b>x</b> 다른 곳"));
        assert_eq!(
            got,
            [(
                "correction:bash:-".to_string(),
                "rejected",
                "그 파일 말고 다른 곳".to_string()
            )]
        );
        // no feedback: the next typed message is an instruction
        let bare = json!({"type": "user", "message": {"content": [{"type": "tool_result", "is_error": true, "content": REJECTED}]}});
        assert!(t.feed(&bare).is_empty());
        let got = t.feed(&user("다른 파일에 써줘"));
        assert_eq!(got[0].1, "after-reject");
        // AskUserQuestion's rejection is neither
        let ask = json!({"type": "user", "message": {"content": [{"type": "tool_result", "is_error": true,
            "content": format!("{REJECTED} The user wants to clarify these questions. the user said: x")}]}});
        assert!(t.feed(&ask).is_empty());
    }

    #[test]
    fn prompt_source_and_bang_and_long_texts_are_not_corrections() {
        let mut t = HumanTurns::default();
        t.feed(&assistant("Read"));
        let mut sug = user("되돌려");
        sug["promptSource"] = json!("suggestion_accepted");
        assert!(t.feed(&sug).is_empty());
        assert!(t.feed(&user("!되돌려")).is_empty());
        assert!(
            t.feed(&user(&format!("되돌려 {}", "가".repeat(400))))
                .is_empty()
        );
        assert_eq!(t.feed(&user("되돌려"))[0].0, "correction:reply:-");
    }
}
