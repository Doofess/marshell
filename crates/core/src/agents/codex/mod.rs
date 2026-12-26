//! Codex CLI's side: its rollout files, read into a common conversation, its hook entries and whether Codex trusts them, and its hook events folded into live status.

pub mod hooks;
pub mod library;
pub mod request;
pub mod rollout;
pub mod status;
pub mod trust;
pub mod writes;

pub use super::common::Gate;

/// The `UserPromptSubmit` hook output that adds `note` to the prompt as context. Codex fails the hook on plain
/// stdout that is not JSON, so the note always travels as this object.
pub fn context_output(note: &str) -> serde_json::Value {
    serde_json::json!({"hookSpecificOutput": {"hookEventName": "UserPromptSubmit", "additionalContext": note}})
}

/// The Codex versions whose hook events are recorded in `tests/fixtures/codex/hooks/<version>/`.
/// One entry per minor line: its oldest recorded patch.
pub const FIXTURE_VERSIONS: &[(u32, u32, u32)] = &[(0, 163, 0), (0, 174, 0)];

/// Known: the same minor line as a recorded fixture set, and not older than its oldest patch. Newer: see `common`.
pub fn version_gate(version: Option<&str>) -> Gate {
    super::common::version_gate("Codex", FIXTURE_VERSIONS, version)
}

/// The first Codex verified to accept `--no-daemon` (slice 6a decision 14).
const NO_DAEMON_SINCE: (u32, u32, u32) = (0, 163, 0);

/// Whether Marshell starts this Codex with `--no-daemon`: its version is 0.163.0 or newer. An older
/// version, a pre-release of 0.163.0 itself, or one that can't be read gets no flag.
pub fn supports_no_daemon(version: Option<&str>) -> bool {
    let Some((triple, prerelease)) = no_daemon_version(version) else {
        return false;
    };
    triple > NO_DAEMON_SINCE || (triple == NO_DAEMON_SINCE && !prerelease)
}

/// Why this Codex cannot start as administrator: without `--no-daemon` it may attach to an
/// ordinary-user daemon, losing both elevation and the session's hook identity.
pub fn admin_unavailable(version: Option<&str>) -> Option<String> {
    if supports_no_daemon(version) {
        return None;
    }
    match version.filter(|_| no_daemon_version(version).is_some()) {
        Some(version) => Some(format!(
            "Codex {version} can't run as administrator. Marshell needs Codex 0.163.0 or newer to keep an administrator Codex apart from your other Codex sessions. Update Codex, then try again."
        )),
        None => Some("Marshell couldn't read this Codex's version, so it can't start it as administrator.".into()),
    }
}

fn no_daemon_version(version: Option<&str>) -> Option<((u32, u32, u32), bool)> {
    let version = version?;
    let (core, prerelease) = match version.find(['-', '+']) {
        Some(at) => (&version[..at], version[at..].starts_with('-')),
        None => (version, false),
    };
    let mut parts = core.split('.').map(|p| p.parse::<u32>().ok());
    let (Some(Some(major)), Some(Some(minor)), Some(Some(patch)), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    Some(((major, minor, patch), prerelease))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::parse_any_version;

    #[test]
    fn no_daemon_goes_to_0_163_and_newer() {
        for v in ["0.163.0", "0.170.2", "1.0.0", "0.163.0+build", "0.164.0-alpha.1"] {
            assert!(supports_no_daemon(Some(v)), "{v}");
        }
    }

    #[test]
    fn no_daemon_stays_off_for_older_or_unreadable_versions() {
        for v in [
            "0.162.9",
            "0.100.0",
            "0.163.0-alpha.1",
            "0.162.9-rc.1",
            "garbage",
            "0.163",
            "",
        ] {
            assert!(!supports_no_daemon(Some(v)), "{v}");
        }
        assert!(!supports_no_daemon(None));
    }

    #[test]
    fn the_version_is_read_after_codex_cli() {
        let read = parse_any_version("codex-cli 0.163.0\r\n");
        assert_eq!(read.as_deref(), Some("0.163.0"));
        assert_eq!(version_gate(read.as_deref()), Gate::Known);
    }

    #[test]
    fn codex_0_163_and_0_174_are_known() {
        for v in ["0.163.0", "0.163.4", "0.174.0", "0.174.2"] {
            assert_eq!(version_gate(Some(v)), Gate::Known, "{v}");
        }
    }

    #[test]
    fn codex_0_170_and_0_180_are_newer() {
        for v in ["0.170.0", "0.180.0", "1.0.0"] {
            assert_eq!(
                version_gate(Some(v)),
                Gate::Newer(format!("Codex {v} sends events Marshell can't read"))
            );
        }
    }

    #[test]
    fn codex_0_162_is_older() {
        assert_eq!(
            version_gate(Some("0.162.9")),
            Gate::Unknown("Codex 0.162.9 is older than the versions Marshell knows".to_string())
        );
    }

    #[test]
    fn a_prerelease_of_a_newer_line_is_not_recorded() {
        assert_eq!(
            version_gate(Some("0.164.0-alpha.1")),
            Gate::Unknown("Codex 0.164.0-alpha.1 is not one Marshell has recorded yet".to_string())
        );
    }

    #[test]
    fn a_prerelease_is_never_known() {
        assert_eq!(
            version_gate(Some("0.163.0-alpha.1")),
            Gate::Unknown("Codex 0.163.0-alpha.1 is older than the versions Marshell knows".to_string())
        );
        assert_eq!(
            version_gate(Some("0.163.4-pre")),
            Gate::Unknown("Codex 0.163.4-pre is not one Marshell has recorded yet".to_string())
        );
        assert_eq!(
            version_gate(Some("0.100.0-beta")),
            Gate::Unknown("Codex 0.100.0-beta is older than the versions Marshell knows".to_string())
        );
    }

    #[test]
    fn build_metadata_is_the_same_release() {
        assert_eq!(version_gate(Some("0.163.0+build")), Gate::Known);
        assert_eq!(version_gate(Some("0.163.2+build.7")), Gate::Known);
    }

    #[test]
    fn an_unreadable_codex_version_says_so() {
        let unread = Gate::Unknown("Codex's version could not be read".to_string());
        assert_eq!(version_gate(None), unread);
        assert_eq!(version_gate(Some("garbage")), unread);
    }
}
