//! Antigravity CLI (`agy`): its hook entries and status line, planned as config changes, and its hook events and
//! status line folded into live status.

pub mod hooks;
pub(crate) mod library;
pub mod request;
pub mod status;
pub mod turns;
pub mod writes;

use serde_json::Value;
use std::path::Path;

pub use super::common::Gate;

/// The setting that skips every prompt, when Antigravity's user settings enable it.
pub fn skips_all(user_home: &Path) -> Option<String> {
    let text = std::fs::read_to_string(hooks::settings_path(user_home)).ok()?;
    let settings: Value = serde_json::from_str(&text).ok()?;
    (settings.get("dangerouslySkipPermissions")?.as_bool() == Some(true))
        .then(|| "dangerouslySkipPermissions".to_string())
}

/// The Antigravity versions whose hook events and status line are recorded in
/// `tests/fixtures/antigravity/{hooks,statusline}/<version>/`. One entry per minor line: its oldest recorded patch.
pub const FIXTURE_VERSIONS: &[(u32, u32, u32)] = &[(1, 4, 7), (1, 6, 4)];

/// Known: the same minor line as a recorded fixture set, and not older than its oldest patch. Newer: see `common`.
pub fn version_gate(version: Option<&str>) -> Gate {
    super::common::version_gate("Antigravity", FIXTURE_VERSIONS, version)
}

/// Takes out what the core never keeps: a hook body's `lastUserInput` (the person's prompt), and a status line's
/// `email` and `conversation_title` (agy 1.6 makes the title from the prompt). Called on a body as it arrives, before
/// any log, store, fold or hold sees it.
pub fn strip_personal(body: &mut Value) {
    if let Some(object) = body.as_object_mut() {
        object.remove("lastUserInput");
        object.remove("email");
        object.remove("conversation_title");
    }
}

/// Takes the text and the summary out of tool event `body` where it writes a file that asks for the person's review, as
/// agy's plan does, so the hook log has neither (#799). The path and the flags stay.
pub fn strip_plan_text(body: &mut Value) {
    let Some(args) = body.pointer_mut("/toolCall/args").and_then(Value::as_object_mut) else {
        return;
    };
    let Some(artifact) = args.get_mut("ArtifactMetadata").and_then(Value::as_object_mut) else {
        return;
    };
    if artifact.get("RequestFeedback").and_then(Value::as_bool) == Some(true) {
        artifact.remove("Summary");
        args.remove("Content");
    }
}

/// What `PreInvocation` answers to add `note` for the model: one ephemeral step, which the model sees and agy's
/// terminal does not show. The same note text as Claude Code and Codex get.
pub fn context_output(note: &str) -> Value {
    serde_json::json!({ "injectSteps": [{ "ephemeralMessage": note }] })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn skip_setting_requires_a_json_boolean_true() {
        let user_home = tempfile::tempdir().unwrap();
        let settings = hooks::settings_path(user_home.path());
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        for (text, expected) in [
            (
                r#"{"dangerouslySkipPermissions":true}"#,
                Some("dangerouslySkipPermissions"),
            ),
            (r#"{"dangerouslySkipPermissions":false}"#, None),
            ("{}", None),
            (r#"{"dangerouslySkipPermissions":"true"}"#, None),
            (r#"{"dangerouslySkipPermissions":1}"#, None),
            (r#"{"dangerouslySkipPermissions":null}"#, None),
            (r#"{"dangerouslySkipPermissions":true"#, None),
            (r#"{"dangerouslySkipPermissions":true,}"#, None),
        ] {
            std::fs::write(&settings, text).unwrap();
            assert_eq!(skips_all(user_home.path()).as_deref(), expected, "{text}");
        }
    }

    #[test]
    fn a_missing_or_unreadable_settings_file_has_no_skip_setting() {
        let user_home = tempfile::tempdir().unwrap();
        assert_eq!(skips_all(user_home.path()), None);
        // A directory at the file's path is unreadable as settings text on every platform.
        std::fs::create_dir_all(hooks::settings_path(user_home.path())).unwrap();
        assert_eq!(skips_all(user_home.path()), None);
    }

    #[test]
    fn the_context_output_is_one_ephemeral_step() {
        assert_eq!(
            context_output("References: 'a' = /r/a."),
            json!({"injectSteps": [{"ephemeralMessage": "References: 'a' = /r/a."}]})
        );
    }

    #[test]
    fn antigravity_1_4_7_and_1_6_4_are_known() {
        for v in ["1.4.7", "1.4.9", "1.6.4", "1.6.5"] {
            assert_eq!(version_gate(Some(v)), Gate::Known, "{v}");
        }
    }

    #[test]
    fn a_later_version_is_newer_but_for_an_early_patch_of_a_recorded_line() {
        for v in ["1.5.0", "1.7.0"] {
            assert_eq!(
                version_gate(Some(v)),
                Gate::Newer(format!("Antigravity {v} sends events StackADE can't read"))
            );
        }
        // A patch of a recorded line, older than the one recorded.
        assert_eq!(
            version_gate(Some("1.6.3")),
            Gate::Unknown("Antigravity 1.6.3 is older than the versions StackADE knows".to_string())
        );
    }

    #[test]
    fn an_earlier_version_is_older() {
        assert_eq!(
            version_gate(Some("1.4.6")),
            Gate::Unknown("Antigravity 1.4.6 is older than the versions StackADE knows".to_string())
        );
        assert_eq!(
            version_gate(Some("1.3.9")),
            Gate::Unknown("Antigravity 1.3.9 is older than the versions StackADE knows".to_string())
        );
    }

    #[test]
    fn an_unreadable_version_says_so() {
        assert_eq!(
            version_gate(None),
            Gate::Unknown("Antigravity's version could not be read".to_string())
        );
    }

    #[test]
    fn the_version_is_read_from_the_bare_output() {
        let read = crate::agents::parse_any_version("1.4.7\r\n");
        assert_eq!(version_gate(read.as_deref()), Gate::Known);
    }

    #[test]
    fn strip_personal_removes_the_last_user_input_and_the_email() {
        let mut stop: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/antigravity/hooks/1.4.7/Stop.json"
        ))
        .unwrap();
        assert!(stop.get("lastUserInput").is_some());
        strip_personal(&mut stop);
        assert!(stop.get("lastUserInput").is_none());
        assert!(!stop.to_string().contains("Run the shell command"));
        // Nothing else goes.
        assert_eq!(stop["conversationId"], "00000000-0000-4000-8000-000000000002");
        assert_eq!(stop["terminationReason"], "NO_TOOL_CALL");

        let mut line: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/antigravity/statusline/1.4.7/working.json"
        ))
        .unwrap();
        assert!(line.get("email").is_some());
        strip_personal(&mut line);
        assert!(line.get("email").is_none());
        assert!(!line.to_string().contains("user@example.com"));
        assert_eq!(line["agent_state"], "working");
    }

    #[test]
    fn strip_personal_leaves_other_bodies_alone() {
        for mut body in [
            json!(null),
            json!("x"),
            json!([1]),
            json!({}),
            json!({"a": {"email": "keep"}}),
        ] {
            let before = body.clone();
            strip_personal(&mut body);
            assert_eq!(body, before);
        }
    }
}
