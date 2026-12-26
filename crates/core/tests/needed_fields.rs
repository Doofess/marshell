//! #690: the fields an event of a newer harness version must have (`NEEDED` in each harness's `agents/<harness>/status.rs`)
//! are held to the recordings and to the folds. A new recording that lacks one fails here, and so does a fold that reads
//! another field every recording has.

use marshell_core::agents::common::{Needed, NeededFields, readable};
use marshell_core::agents::{antigravity, claude, codex};
use marshell_protocol::api::{LiveState, LiveStatus};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const HARNESSES: [(&str, NeededFields); 3] = [
    ("claude", claude::status::NEEDED),
    ("codex", codex::status::NEEDED),
    ("antigravity", antigravity::status::NEEDED),
];

/// Fields a fold reads and every recording has, which are not needed all the same. The list in the harness's own
/// `status.rs` says why.
const LEFT_OUT: [(&str, &str, &str); 3] = [
    ("claude", "Stop", "/last_assistant_message"),
    ("claude", "StopFailure", "/last_assistant_message"),
    ("antigravity", "Stop", "/error"),
];

/// A field that is needed though no fold reads it. The list in the harness's own `status.rs` says why.
const UNREAD: [(&str, &str, &str); 1] = [("antigravity", "Stop", "/terminationReason")];

/// The field that names the session an event came from: the hook route reads it, for every event Marshell knows.
fn session(agent: &str) -> &'static str {
    match agent {
        "antigravity" => "/conversationId",
        _ => "/session_id",
    }
}

/// The events of `agent` that Marshell knows: those it installs a hook for, and those a fold takes a status from.
fn known(agent: &str) -> BTreeSet<&'static str> {
    let (hooks, others): (&[&str], &[&str]) = match agent {
        "claude" => (&claude::hooks::STATUS_EVENTS, &["PermissionRequest", "PostToolBatch"]),
        "codex" => (&codex::hooks::STATUS_EVENTS, &["PermissionRequest"]),
        _ => (&antigravity::hooks::STATUS_EVENTS, &["PreToolUse"]),
    };
    hooks.iter().chain(others).copied().collect()
}

/// #690: an event that doesn't name its session may be another run's, so every event Marshell knows needs it, and one
/// the status takes nothing from needs nothing.
#[test]
fn every_event_marshell_knows_needs_its_session_and_no_other_event_needs_a_field() {
    for (agent, list) in HARNESSES {
        let listed: BTreeSet<&str> = list.iter().map(|(event, _)| *event).collect();
        assert_eq!(listed, known(agent), "{agent}");
        assert_eq!(listed.len(), list.len(), "{agent}: an event is listed twice");
        for (event, fields) in list {
            let named = fields.iter().any(|field| pointer(field) == session(agent));
            assert!(named, "{agent} {event}");
        }
        for (event, bodies) in recordings(agent) {
            for (file, body) in &bodies {
                let folds = status_of(agent, body) != status_of(agent, &json!({}));
                assert!(!folds || listed.contains(event.as_str()), "{}", file.display());
            }
        }
    }
}

/// Every recorded hook event of `agent`, all its versions, by the event's name: the file and the body the core gets.
fn recordings(agent: &str) -> BTreeMap<String, Vec<(PathBuf, Value)>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(agent);
    // Claude Code's folder holds other fixtures too: its events are in the folders named by a version.
    let versions = if agent == "claude" { root } else { root.join("hooks") };
    let mut found: BTreeMap<String, Vec<_>> = BTreeMap::new();
    for version in std::fs::read_dir(versions).unwrap() {
        let version = version.unwrap().path();
        let named = version.file_name().unwrap().to_string_lossy().into_owned();
        if !named.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        for file in std::fs::read_dir(version).unwrap() {
            let file = file.unwrap().path();
            let stem = file.file_stem().unwrap().to_string_lossy().into_owned();
            if stem == "statusline" {
                continue;
            }
            let mut body: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            if agent == "antigravity" {
                // The bridge adds the name from its `--event` flag.
                body["hook_event_name"] = stem.split('-').next().unwrap().into();
            }
            let name = body["hook_event_name"].as_str().unwrap().to_string();
            found.entry(name).or_default().push((file, body));
        }
    }
    found
}

fn pointer(field: &Needed) -> &'static str {
    match field {
        // What a recording has, where Marshell reads another in its place.
        Needed::Value(at) | Needed::Nullable(at) | Needed::Either(at, _) => at,
    }
}

fn needed_of(list: NeededFields, event: &str) -> &'static [Needed] {
    list.iter().find(|(name, _)| *name == event).map_or(&[], |(_, f)| f)
}

#[test]
fn every_recorded_event_has_the_fields_its_status_needs() {
    for (agent, list) in HARNESSES {
        let recorded = recordings(agent);
        for (event, bodies) in &recorded {
            for (file, body) in bodies {
                for field in needed_of(list, event) {
                    let value = body.pointer(pointer(field));
                    assert!(value.is_some(), "{} has no {}", file.display(), pointer(field));
                }
                assert!(readable(list, body), "{}", file.display());
            }
        }
        for (event, fields) in list {
            let bodies = recorded.get(*event).unwrap_or_else(|| panic!("no {agent} {event}"));
            for field in *fields {
                let null = bodies
                    .iter()
                    .any(|(_, body)| body.pointer(pointer(field)).unwrap().is_null());
                let nullable = matches!(field, Needed::Nullable(_));
                assert_eq!(null, nullable, "{agent} {event} {field:?}: null in a recording");
            }
        }
    }
}

/// The pointers of every field of `body`, an object's own fields included.
fn fields_of(body: &Value, at: &str, found: &mut BTreeSet<String>) {
    for (key, value) in body.as_object().into_iter().flatten() {
        let at = format!("{at}/{key}");
        fields_of(value, &at, found);
        found.insert(at);
    }
}

/// `body` with the field at `at` taken out, and with other values in its place.
fn changed(body: &Value, at: &str) -> Vec<Value> {
    let (parent, key) = at.rsplit_once('/').unwrap();
    let with = |value: Option<Value>| {
        let mut body = body.clone();
        let object = body.pointer_mut(parent).unwrap().as_object_mut().unwrap();
        match value {
            Some(value) => object.insert(key.into(), value),
            None => object.remove(key),
        };
        body
    };
    let running = json!([{ "id": "probe", "type": "subagent", "status": "running" }]);
    [None, Some(Value::Null), Some(json!("probe")), Some(running)]
        .map(with)
        .into()
}

/// What the row's status takes from an event of `agent`, from each status the row may have had. Not its `detail`: only
/// the approval cards read it.
fn status_of(agent: &str, body: &Value) -> String {
    let before = |state, phrase: &str| LiveStatus {
        state,
        phrase: phrase.into(),
        detail: None,
        since_ms: 1,
        recap: None,
        model: None,
        effort: None,
        context_pct: None,
        five_hour_pct: None,
        five_hour_resets_at: None,
        seven_day_pct: None,
        subagents: 0,
        subagents_finished: 0,
    };
    let befores = [
        None,
        Some(before(LiveState::Idle, "")),
        Some(before(LiveState::Working, "Running Bash")),
        Some(before(LiveState::NeedsPermission, "Wants to Run Bash")),
        Some(before(LiveState::Done, "Done")),
    ];
    let mut read = String::new();
    for prev in &befores {
        let folds = match agent {
            "claude" => vec![claude::status::fold_event(prev.as_ref(), body, 2)],
            "codex" => vec![codex::status::fold_event(prev.as_ref(), body, 2)],
            _ => vec![
                antigravity::status::fold_event(prev.as_ref(), body, 2, false),
                antigravity::status::fold_event(prev.as_ref(), body, 2, true),
            ],
        };
        for mut next in folds {
            if let Some(next) = &mut next {
                next.detail = None;
            }
            read += &format!("{next:?}\n");
        }
    }
    if agent == "claude" {
        let mut running: BTreeSet<String> = ["probe".to_string(), "other".to_string()].into();
        claude::status::fold_subagents(&mut running, body);
        read += &format!("{running:?}\n{:?}", claude::stuck::stuck_signal(body));
    }
    read
}

#[test]
fn a_field_the_status_reads_and_every_recording_has_is_on_the_list() {
    let mut left_out = Vec::new();
    for (agent, list) in HARNESSES {
        for (event, mut bodies) in recordings(agent) {
            // Every recording of the event has it.
            let mut common: Option<BTreeSet<String>> = None;
            for (_, body) in &bodies {
                let mut fields = BTreeSet::new();
                fields_of(body, "", &mut fields);
                common = Some(match common {
                    Some(common) => common.intersection(&fields).cloned().collect(),
                    None => fields,
                });
            }
            // The recorded failure is one Marshell has a line for; one it hasn't is read by other fields.
            if event == "StopFailure" {
                let mut unknown = bodies[0].1.clone();
                unknown["error"] = "something_new".into();
                bodies.push((PathBuf::new(), unknown));
            }
            let needed = needed_of(list, &event);
            for at in common.unwrap() {
                let is_read = bodies.iter().any(|(_, body)| {
                    let as_recorded = status_of(agent, body);
                    changed(body, &at)
                        .iter()
                        .any(|body| status_of(agent, body) != as_recorded)
                });
                // The name is needed of every event (`readable`). The object that holds a needed field, and what a needed
                // field holds, are covered by that field.
                let listed = at == "/hook_event_name"
                    || needed.iter().map(pointer).any(|field| {
                        field == at || field.starts_with(&format!("{at}/")) || at.starts_with(&format!("{field}/"))
                    });
                if is_read && !listed {
                    left_out.push((agent, event.clone(), at.clone()));
                }
                let on_the_list = needed.iter().any(|field| pointer(field) == at);
                let read_elsewhere = at == session(agent) || UNREAD.contains(&(agent, event.as_str(), at.as_str()));
                assert!(!(is_read && read_elsewhere), "{agent} {event}: a fold reads {at}");
                assert!(
                    is_read || read_elsewhere || !on_the_list,
                    "{agent} {event}: nothing reads {at}"
                );
            }
        }
    }
    let expected: Vec<_> = LEFT_OUT
        .iter()
        .map(|(agent, event, at)| (*agent, event.to_string(), at.to_string()))
        .collect();
    assert_eq!(left_out, expected);
}
