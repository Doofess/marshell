//! Antigravity CLI's history, read for the Doctor's usage items: the `SKILL.md` files its conversations viewed. Reads
//! only what is new in each transcript since the cursor, and never writes.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use crate::agents::common::rfc3339_ms;
use crate::agents::usage_scan::{self, Listed};
use crate::doctor::ext::ExtRoots;
use crate::doctor::usage::{AgentStore, Cursor, Event, EventKind, Scan, UseKey, norm_path};

/// Conversation id to workspace, from `history.jsonl`. A missing or broken file, or line, gives nothing.
fn workspaces(history: &Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Ok(bytes) = std::fs::read(history) else {
        return map;
    };
    for line in String::from_utf8_lossy(&bytes).lines() {
        let Ok(rec) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let (Some(id), Some(ws)) = (
            rec.get("conversationId").and_then(Value::as_str),
            rec.get("workspace").and_then(Value::as_str),
        ) {
            map.insert(id.to_string(), ws.to_string());
        }
    }
    map
}

/// A conversation's transcript: the untruncated one when there is one.
fn transcript(brain_dir: &Path) -> Option<Listed> {
    let logs = brain_dir.join(".system_generated").join("logs");
    ["transcript_full.jsonl", "transcript.jsonl"]
        .iter()
        .find_map(|n| usage_scan::file(logs.join(n)))
}

fn record_events(rec: &Value, at: u64, cwd: &Option<String>, out: &mut Vec<Event>) {
    let Some(calls) = rec.get("tool_calls").and_then(Value::as_array) else {
        return;
    };
    for call in calls {
        if call.get("name").and_then(Value::as_str) != Some("view_file") {
            continue;
        }
        // `args` is an object, or JSON text holding one.
        let parsed;
        let args = match call.get("args") {
            Some(Value::String(s)) => {
                parsed = serde_json::from_str::<Value>(s).unwrap_or(Value::Null);
                &parsed
            }
            Some(v) => v,
            None => continue,
        };
        let Some(path) = args.get("AbsolutePath").and_then(Value::as_str) else {
            continue;
        };
        if path.to_ascii_lowercase().ends_with("skill.md") {
            out.push(Event {
                kind: EventKind::Used,
                key: UseKey::SkillFile(norm_path(path)),
                at_ms: at,
                cwd: cwd.clone(),
            });
        }
    }
}

/// Reads the new lines of one transcript. `None` when the file can't be read now.
fn read_file(path: &Path, old: Option<&Cursor>, place: Option<&String>) -> Option<(Vec<Event>, Cursor)> {
    let mut from = old.cloned().unwrap_or_default();
    if let Some(p) = place {
        from.cwd = Some(p.clone());
    }
    let mut events = Vec::new();
    let cur = usage_scan::read_lines(path, from, |line, cur| {
        if cur.first_ms.is_some() && !line.contains("view_file") {
            return;
        }
        let Ok(rec) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let Some(at) = rec.get("created_at").and_then(Value::as_str).and_then(rfc3339_ms) else {
            return;
        };
        cur.first_ms.get_or_insert(at);
        record_events(&rec, at, &cur.cwd, &mut events);
    })
    .ok()?;
    Some((events, cur))
}

/// One scan of Antigravity's history, reading each transcript from where `store` left off.
pub fn scan(roots: &ExtRoots, store: &AgentStore) -> Scan {
    let base = roots.gemini_dir.join("antigravity-cli");
    let brain = base.join("brain");
    match std::fs::read_dir(&brain) {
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
    let places = workspaces(&base.join("history.jsonl"));
    let mut out = Scan::default();
    let found: Vec<(Listed, Option<&String>)> = usage_scan::dirs(&brain)
        .into_iter()
        .filter_map(|dir| {
            let file = transcript(&dir)?;
            let id = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            Some((file, places.get(id)))
        })
        .collect();
    let read = usage_scan::read_each(&found, |(file, place)| {
        let key = usage_scan::cursor_key(&file.path);
        let old = store.cursors.get(&key);
        let got = match usage_scan::unchanged(file.len, old) {
            Some(cur) => Some((Vec::new(), cur)),
            None => usage_scan::or_kept(read_file(&file.path, old, *place), old),
        };
        // A cursor kept without a read (unchanged, or not openable now) takes the place `history.jsonl` gives now, as
        // a read sets it.
        let got = got.map(|(events, mut cur)| {
            if let Some(p) = place {
                cur.cwd = Some((*p).clone());
            }
            (events, cur)
        });
        (key, got)
    });
    for (key, got) in read {
        if let Some((events, cur)) = got {
            out.events.extend(events);
            out.cursors.insert(key, cur);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::common::rfc3339_ms;
    use crate::doctor::usage::{Event, EventKind, UseKey};
    use serde_json::json;
    use std::path::Path;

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

    fn ev(key: &str, at: &str, cwd: Option<&str>) -> Event {
        Event {
            kind: EventKind::Used,
            key: UseKey::SkillFile(key.into()),
            at_ms: ms(at),
            cwd: cwd.map(String::from),
        }
    }

    const T1: &str = "2026-10-10T10:00:00.000Z";
    const T2: &str = "2026-10-10T09:00:00.000Z";
    const T3: &str = "2026-10-11T10:00:00.000Z";

    fn logs(h: &Path, id: &str) -> std::path::PathBuf {
        let d = h
            .join(".gemini")
            .join("antigravity-cli")
            .join("brain")
            .join(id)
            .join(".system_generated")
            .join("logs");
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn view(t: &str, name: &str, args: serde_json::Value) -> String {
        json!({"type":"MODEL","source":"model","status":"DONE","step_index":1,"created_at":t,
            "tool_calls":[{"name":name,"args":args}]})
        .to_string()
    }

    fn put(path: &Path, lines: &[String]) {
        std::fs::write(path, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    }

    // #311: an unchanged transcript isn't opened again, so one that can't be opened now keeps its cursor and the totals.
    #[cfg(windows)]
    #[test]
    fn antigravity_unchanged_transcript_is_not_reopened() {
        use crate::doctor::usage::merge;
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let f = logs(home, "c1").join("transcript_full.jsonl");
        put(
            &f,
            &[view(T1, "view_file", json!({"AbsolutePath":"C:/dev/s/foo/SKILL.md"}))],
        );
        let r = roots(home);
        let mut once = AgentStore::default();
        merge(&mut once, scan(&r, &AgentStore::default()), rfc3339_ms(T3).unwrap());
        assert_eq!(once.used.len(), 1);
        let _held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        let again = scan(&r, &once);
        assert_eq!(again.cursors, once.cursors, "the unchanged transcript keeps its cursor");
        let mut twice = once.clone();
        merge(&mut twice, again, rfc3339_ms(T3).unwrap());
        assert_eq!(twice, once, "the totals don't change");
    }

    // #321 review: a transcript that grew but couldn't be opened lost its cursor, so the next scan read it from byte 0
    // and its first time dropped out of the coverage. It keeps its cursor until it can be read.
    #[cfg(windows)]
    #[test]
    fn antigravity_grown_transcript_that_cant_be_opened_keeps_its_cursor() {
        use crate::doctor::usage::merge;
        use std::io::Write;
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let f = logs(home, "c1").join("transcript_full.jsonl");
        put(
            &f,
            &[view(T1, "view_file", json!({"AbsolutePath":"C:/dev/s/foo/SKILL.md"}))],
        );
        let r = roots(home);
        let mut once = AgentStore::default();
        merge(&mut once, scan(&r, &AgentStore::default()), ms(T3));
        assert!(once.oldest_ms.is_some());
        let mut h = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
        writeln!(
            h,
            "{}",
            view(T3, "view_file", json!({"AbsolutePath":"C:/dev/s/bar/SKILL.md"}))
        )
        .unwrap();
        drop(h);
        // The file can't be opened while this handle shares nothing; it can still be listed, longer than its cursor.
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        let again = scan(&r, &once);
        assert!(again.events.is_empty());
        assert_eq!(again.cursors, once.cursors, "the grown transcript keeps its cursor");
        let mut twice = once.clone();
        merge(&mut twice, again, ms(T3));
        assert_eq!(twice, once, "the totals don't change");
        // Once it can be opened, only the new line is read.
        drop(held);
        let later = scan(&r, &twice);
        assert_eq!(later.events.len(), 1, "only the line added since the cursor");
    }

    // #321 review: a kept cursor takes the workspace `history.jsonl` gives now, whether the transcript is unchanged or
    // grew but can't be opened.
    #[cfg(windows)]
    #[test]
    fn antigravity_kept_cursor_takes_the_workspace_history_gives_now() {
        use std::io::Write;
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let history = home.join(".gemini").join("antigravity-cli").join("history.jsonl");
        let place =
            |ws: &str| json!({"display":"a","timestamp":1,"workspace":ws,"conversationId":"c1"}).to_string() + "\n";
        let f = logs(home, "c1").join("transcript_full.jsonl");
        std::fs::write(&history, place("C:/a")).unwrap();
        put(
            &f,
            &[view(T1, "view_file", json!({"AbsolutePath":"C:/dev/s/foo/SKILL.md"}))],
        );
        let r = roots(home);
        let first = scan(&r, &AgentStore::default());
        let key = f.display().to_string();
        assert_eq!(first.cursors[&key].cwd.as_deref(), Some("C:/a"));
        let store = AgentStore {
            cursors: first.cursors,
            ..AgentStore::default()
        };
        std::fs::write(&history, place("C:/b")).unwrap();
        let mut h = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
        writeln!(
            h,
            "{}",
            view(T3, "view_file", json!({"AbsolutePath":"C:/dev/s/bar/SKILL.md"}))
        )
        .unwrap();
        drop(h);
        let _held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        let again = scan(&r, &store);
        assert_eq!(again.cursors[&key].cwd.as_deref(), Some("C:/b"));
        assert_eq!(again.cursors[&key].read_to, store.cursors[&key].read_to);
    }

    // #321 review: two conversation folders whose names differ only where they aren't valid Unicode keyed their
    // transcripts alike, so each was read from the other's cursor. Each keeps its own.
    #[cfg(windows)]
    #[test]
    fn antigravity_conversations_named_outside_unicode_keep_their_own_cursors() {
        use std::io::Write;
        use std::os::windows::ffi::OsStringExt;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let brain = home.join(".gemini").join("antigravity-cli").join("brain");
        let named = |unit: u16| {
            let d = brain
                .join(std::ffi::OsString::from_wide(&[0x63, unit]))
                .join(".system_generated")
                .join("logs");
            std::fs::create_dir_all(&d).unwrap();
            d.join("transcript_full.jsonl")
        };
        let (a, b) = (named(0xD800), named(0xD801));
        let skill = |t: &str, name: &str| {
            view(
                t,
                "view_file",
                json!({"AbsolutePath": format!("C:/dev/s/{name}/SKILL.md")}),
            )
        };
        put(&a, &[skill(T1, "a")]);
        put(&b, &[skill(T1, "b"), skill(T1, "bb")]);
        let r = roots(home);
        let first = scan(&r, &AgentStore::default());
        assert_eq!(first.events.len(), 3);
        assert_eq!(first.cursors.len(), 2, "one cursor per transcript");

        let store = AgentStore {
            cursors: first.cursors,
            ..AgentStore::default()
        };
        let mut h = std::fs::OpenOptions::new().append(true).open(&a).unwrap();
        writeln!(h, "{}", skill(T3, "aa")).unwrap();
        drop(h);
        let again = scan(&r, &store);
        assert_eq!(again.events, vec![ev("c:/dev/s/aa/skill.md", T3, None)]);
        assert_eq!(again.cursors.len(), 2);
    }

    #[test]
    fn antigravity_events() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let dir = home.join(".gemini/antigravity-cli");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("history.jsonl"),
            [
                json!({"display":"a","timestamp":1,"workspace":r"C:\dev\x","conversationId":"c1"}).to_string(),
                json!({"display":"b","timestamp":2,"workspace":r"C:\dev\z"}).to_string(),
                "not json".to_string(),
                String::new(),
            ]
            .join("\n"),
        )
        .unwrap();
        put(
            &logs(home, "c1").join("transcript_full.jsonl"),
            &[
                view(
                    T1,
                    "view_file",
                    json!({"AbsolutePath":r"C:\Users\Home Office\.gemini\skills\foo\SKILL.md"}),
                ),
                // Out of time order, a lower-case name, forward slashes.
                view(T2, "view_file", json!({"AbsolutePath":"C:/dev/s/bar/skill.md"})),
                view(T1, "view_file", json!({"AbsolutePath":"C:/dev/readme.md"})),
                view(T1, "run_command", json!({"AbsolutePath":"C:/dev/other/SKILL.md"})),
                view(T1, "view_file", json!({"AbsolutePath":"C:/dev/SKILL.md.bak"})),
                "also not json".to_string(),
            ],
        );
        // No full transcript: the short one is read. An id the history doesn't know has no place.
        put(
            &logs(home, "c2").join("transcript.jsonl"),
            &[view(T3, "view_file", json!({"AbsolutePath":"C:/dev/s/baz/SKILL.md"}))],
        );
        // Both present: only the full one is read.
        put(
            &logs(home, "c3").join("transcript_full.jsonl"),
            &[view(T3, "view_file", json!({"AbsolutePath":"C:/dev/s/full/SKILL.md"}))],
        );
        put(
            &logs(home, "c3").join("transcript.jsonl"),
            &[view(T3, "view_file", json!({"AbsolutePath":"C:/dev/s/short/SKILL.md"}))],
        );
        let s = scan(&roots(home), &AgentStore::default());
        let x = Some(r"C:\dev\x");
        let want = vec![
            ev("c:/users/home office/.gemini/skills/foo/skill.md", T1, x),
            ev("c:/dev/s/bar/skill.md", T2, x),
            ev("c:/dev/s/baz/skill.md", T3, None),
            ev("c:/dev/s/full/skill.md", T3, None),
        ];
        assert_eq!(s.events, want);
        assert_eq!(s.unreadable, None);
        assert_eq!(s.cursors.len(), 3);
        let c1 = logs(home, "c1").join("transcript_full.jsonl");
        let c = &s.cursors[&c1.display().to_string()];
        assert_eq!(c.first_ms, Some(ms(T1)));
        assert_eq!(c.cwd.as_deref(), Some(r"C:\dev\x"));

        // Incremental: nothing new, nothing found.
        let store = AgentStore {
            cursors: s.cursors,
            ..AgentStore::default()
        };
        assert!(scan(&roots(home), &store).events.is_empty());

        // A missing history.jsonl: the events have no place.
        std::fs::remove_file(dir.join("history.jsonl")).unwrap();
        let s = scan(&roots(home), &AgentStore::default());
        assert_eq!(s.events.len(), 4);
        assert!(s.events.iter().all(|e| e.cwd.is_none()));

        // No Antigravity folder: no history, and not an error.
        let none = tempfile::tempdir().unwrap();
        assert_eq!(scan(&roots(none.path()), &AgentStore::default()), Scan::default());
    }
}
