//! Qwen Code's history, read for the Doctor's usage items: MCP tool calls and skill uses. Reads only what is new in
//! each chat file since the cursor, and never writes.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use crate::agents::common::rfc3339_ms;
use crate::agents::usage_scan::{self, Listed};
use crate::doctor::ext::ExtRoots;
use crate::doctor::usage::{AgentStore, Cursor, Event, EventKind, Scan, UseKey};

/// `projects/*/chats/*.jsonl`, without the `*.ledger.jsonl` files.
fn history_files(projects: &Path) -> Vec<Listed> {
    let mut out = Vec::new();
    for project in usage_scan::dirs(projects) {
        out.extend(usage_scan::files(&project.join("chats"), |name| {
            let name = name.as_encoded_bytes();
            name.ends_with(b".jsonl") && !name.ends_with(b".ledger.jsonl")
        }));
    }
    out
}

fn used(key: UseKey, at_ms: u64, cwd: &Option<String>) -> Event {
    Event {
        kind: EventKind::Used,
        key,
        at_ms,
        cwd: cwd.clone(),
    }
}

fn record_events(rec: &Value, at: u64, cwd: &Option<String>, out: &mut Vec<Event>) {
    let parts = rec.pointer("/message/parts").and_then(Value::as_array);
    match rec.get("type").and_then(Value::as_str) {
        Some("user") => {
            let first_text = parts
                .into_iter()
                .flatten()
                .find_map(|p| p.get("text").and_then(Value::as_str));
            if let Some(text) = first_text
                && let Some(rest) = text.strip_prefix('/')
                && let Some(word) = rest.split_whitespace().next()
            {
                out.push(used(UseKey::SkillName(word.to_string()), at, cwd));
            }
        }
        _ => {
            for call in parts.into_iter().flatten().filter_map(|p| p.get("functionCall")) {
                let name = call.get("name").and_then(Value::as_str);
                if let Some(n) = name.filter(|n| n.starts_with("mcp__")) {
                    out.push(used(UseKey::Tool(n.to_string()), at, cwd));
                }
                if name == Some("skill")
                    && let Some(skill) = call.pointer("/args/skill").and_then(Value::as_str)
                {
                    out.push(used(UseKey::SkillName(skill.to_string()), at, cwd));
                }
                // A deferred tool is called through a bridge tool that carries the MCP name in its arguments.
                if let Some(n) = call
                    .pointer("/args/name")
                    .and_then(Value::as_str)
                    .filter(|n| n.starts_with("mcp__"))
                {
                    out.push(used(UseKey::Tool(n.to_string()), at, cwd));
                }
            }
        }
    }
}

/// Reads the new lines of one chat file. `None` when the file can't be read now.
fn read_file(path: &Path, old: Option<&Cursor>) -> Option<(Vec<Event>, Cursor)> {
    let mut events = Vec::new();
    let cur = usage_scan::read_lines(path, old.cloned().unwrap_or_default(), |line, cur| {
        let Ok(rec) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let at = rec.get("timestamp").and_then(Value::as_str).and_then(rfc3339_ms);
        if let Some(t) = at {
            cur.first_ms.get_or_insert(t);
        }
        if let Some(c) = rec.get("cwd").and_then(Value::as_str) {
            cur.cwd = Some(c.to_string());
        }
        if let Some(at) = at {
            record_events(&rec, at, &cur.cwd, &mut events);
        }
    })
    .ok()?;
    Some((events, cur))
}

/// One scan of Qwen Code's history, reading each chat file from where `store` left off.
pub fn scan(roots: &ExtRoots, store: &AgentStore) -> Scan {
    let projects = roots.qwen_runtime.join("projects");
    match std::fs::read_dir(&projects) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {
            return Scan {
                events: Vec::new(),
                cursors: store.cursors.clone(),
                unreadable: Some("Its history folder can't be listed.".to_string()),
            };
        }
    }
    let mut out = Scan::default();
    let mut cursors = BTreeMap::new();
    for (key, got) in usage_scan::read_changed(&history_files(&projects), store, read_file) {
        if let Some((events, cur)) = got {
            out.events.extend(events);
            cursors.insert(key, cur);
        }
    }
    out.cursors = cursors;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots(h: &Path) -> ExtRoots {
        ExtRoots {
            home: h.to_path_buf(),
            claude_dir: h.join(".claude"),
            claude_json: h.join(".claude.json"),
            claude_settings: h.join(".claude").join("settings.json"),
            codex_home: h.join(".codex"),
            qwen_dir: h.join(".qwen"),
            claude_tool_search: None,
            qwen_runtime: h.join(".qwen"),
            gemini_dir: h.join(".gemini"),
            copilot_dir: h.join(".copilot"),
            copilot_home_set: false,
            copilot_offline: false,
        }
    }

    fn ms(s: &str) -> u64 {
        rfc3339_ms(s).unwrap()
    }

    fn ev(key: UseKey, at: &str) -> Event {
        Event {
            kind: EventKind::Used,
            key,
            at_ms: ms(at),
            cwd: Some("c:/dev/x".into()),
        }
    }

    const T1: &str = "2026-11-01T10:00:00.000Z";
    const T2: &str = "2026-11-01T11:00:00.000Z";
    const T3: &str = "2026-11-01T12:00:00.000Z";
    const T4: &str = "2026-11-01T13:00:00.000Z";
    const T5: &str = "2026-11-01T14:00:00.000Z";

    // #311: an unchanged chat file isn't opened again, so one that can't be opened now keeps its cursor and the totals.
    #[cfg(windows)]
    #[test]
    fn qwen_unchanged_chat_is_not_reopened() {
        use crate::doctor::usage::merge;
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let chats = tmp.path().join(".qwen").join("projects").join("c--dev-x").join("chats");
        std::fs::create_dir_all(&chats).unwrap();
        let f = chats.join("s1.jsonl");
        std::fs::write(
            &f,
            format!(
                "{}\n",
                format_args!(
                    r#"{{"timestamp":"{T1}","type":"assistant","cwd":"c:/dev/x","message":{{"parts":[{{"functionCall":{{"name":"mcp__gh__list","args":{{}}}}}}]}}}}"#
                )
            ),
        )
        .unwrap();
        let r = roots(tmp.path());
        let mut once = AgentStore::default();
        merge(&mut once, scan(&r, &AgentStore::default()), ms(T5));
        assert_eq!(once.used.len(), 1);
        let _held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        let again = scan(&r, &once);
        assert_eq!(again.cursors, once.cursors, "the unchanged chat keeps its cursor");
        let mut twice = once.clone();
        merge(&mut twice, again, ms(T5));
        assert_eq!(twice, once, "the totals don't change");
    }

    // #321 review: a chat file that grew but couldn't be opened lost its cursor, so the next scan read it from byte 0
    // and its first time dropped out of the coverage. It keeps its cursor until it can be read.
    #[cfg(windows)]
    #[test]
    fn qwen_grown_chat_that_cant_be_opened_keeps_its_cursor() {
        use crate::doctor::usage::merge;
        use std::io::Write;
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let chats = tmp.path().join(".qwen").join("projects").join("c--dev-x").join("chats");
        std::fs::create_dir_all(&chats).unwrap();
        let f = chats.join("s1.jsonl");
        let call = |t: &str, name: &str| {
            format!(
                r#"{{"timestamp":"{t}","type":"assistant","cwd":"c:/dev/x","message":{{"parts":[{{"functionCall":{{"name":"{name}","args":{{}}}}}}]}}}}"#
            )
        };
        std::fs::write(&f, format!("{}\n", call(T1, "mcp__gh__list"))).unwrap();
        let r = roots(tmp.path());
        let mut once = AgentStore::default();
        merge(&mut once, scan(&r, &AgentStore::default()), ms(T5));
        assert!(once.oldest_ms.is_some());
        let mut h = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
        writeln!(h, "{}", call(T2, "mcp__docs__get")).unwrap();
        drop(h);
        // The file can't be opened while this handle shares nothing; it can still be listed, longer than its cursor.
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        let again = scan(&r, &once);
        assert!(again.events.is_empty());
        assert_eq!(again.cursors, once.cursors, "the grown chat keeps its cursor");
        let mut twice = once.clone();
        merge(&mut twice, again, ms(T5));
        assert_eq!(twice, once, "the totals don't change");
        // Once it can be opened, only the new line is read.
        drop(held);
        let later = scan(&r, &twice);
        assert_eq!(later.events.len(), 1, "only the line added since the cursor");
    }

    // #321 review: a chat file whose name isn't valid Unicode was never listed, as the name was checked as text.
    #[cfg(windows)]
    #[test]
    fn qwen_chat_named_outside_unicode_is_read() {
        use std::os::windows::ffi::OsStringExt;
        let tmp = tempfile::tempdir().unwrap();
        let chats = tmp.path().join(".qwen").join("projects").join("c--dev-x").join("chats");
        std::fs::create_dir_all(&chats).unwrap();
        let mut name: Vec<u16> = vec![0xD800];
        name.extend(".jsonl".encode_utf16());
        let f = chats.join(std::ffi::OsString::from_wide(&name));
        std::fs::write(
            &f,
            format!(
                "{}\n",
                format_args!(
                    r#"{{"timestamp":"{T1}","type":"assistant","cwd":"c:/dev/x","message":{{"parts":[{{"functionCall":{{"name":"mcp__gh__list","args":{{}}}}}}]}}}}"#
                )
            ),
        )
        .unwrap();
        // A ledger is still left out, whatever its name.
        let mut ledger: Vec<u16> = vec![0xD800];
        ledger.extend(".ledger.jsonl".encode_utf16());
        std::fs::copy(&f, chats.join(std::ffi::OsString::from_wide(&ledger))).unwrap();
        let s = scan(&roots(tmp.path()), &AgentStore::default());
        assert_eq!(s.events.len(), 1);
        assert_eq!(s.cursors.len(), 1);
    }

    #[test]
    fn qwen_events() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let chats = home.join(".qwen").join("projects").join("c--dev-x").join("chats");
        std::fs::create_dir_all(&chats).unwrap();
        let rec = |t: &str, ty: &str, parts: &str| {
            format!(
                r#"{{"uuid":"u","sessionId":"s","timestamp":"{t}","type":"{ty}","cwd":"c:/dev/x","message":{{"role":"x","parts":[{parts}]}}}}"#
            )
        };
        let lines = [
            rec(T1, "user", r#"{"text":"/review the diff"}"#),
            rec(T2, "user", r#"{"text":"please /not-a-command"}"#),
            rec(
                T3,
                "assistant",
                r#"{"text":"ok"},{"functionCall":{"id":"1","name":"mcp__gh__list","args":{}}},{"functionCall":{"id":"2","name":"skill","args":{"skill":"Ship","args":"x"}}},{"functionCall":{"id":"3","name":"read_file","args":{"path":"a"}}}"#,
            ),
            rec(
                T4,
                "assistant",
                r#"{"functionCall":{"id":"4","name":"tool_call","args":{"name":"mcp__plug__q","arguments":{}}}},{"functionCall":{"id":"5","name":"tool_call","args":{"name":"other"}}}"#,
            ),
            "not json".to_string(),
        ];
        std::fs::write(
            chats.join("s1.jsonl"),
            lines.iter().map(|l| format!("{l}\n")).collect::<String>(),
        )
        .unwrap();
        // A ledger file is not a chat.
        std::fs::write(
            chats.join("s1.ledger.jsonl"),
            format!(
                "{}\n",
                rec(
                    T5,
                    "assistant",
                    r#"{"functionCall":{"name":"mcp__ledger__t","args":{}}}"#
                )
            ),
        )
        .unwrap();

        let s = scan(&roots(home), &AgentStore::default());
        assert_eq!(
            s.events,
            vec![
                ev(UseKey::SkillName("review".into()), T1),
                ev(UseKey::Tool("mcp__gh__list".into()), T3),
                ev(UseKey::SkillName("Ship".into()), T3),
                ev(UseKey::Tool("mcp__plug__q".into()), T4),
            ]
        );
        assert_eq!(s.unreadable, None);
        assert_eq!(s.cursors.len(), 1);
        let c = &s.cursors[&chats.join("s1.jsonl").display().to_string()];
        assert_eq!(c.first_ms, Some(ms(T1)));

        // A second scan with the cursors finds nothing new.
        let store = AgentStore {
            cursors: s.cursors,
            ..AgentStore::default()
        };
        assert!(scan(&roots(home), &store).events.is_empty());

        // No history folder: no history, and not an error.
        let none = tempfile::tempdir().unwrap();
        assert_eq!(scan(&roots(none.path()), &AgentStore::default()), Scan::default());
    }
}
