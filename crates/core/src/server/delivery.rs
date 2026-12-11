//! The delivery seam (#428): how Marshell hands text to the harness running in a tab. The tab's harness class, from
//! the harness tables, picks the answer, so a feature asks this seam and never which harness runs. A supported
//! harness is typed into, as it always was: its hooks and status line say when a menu shows. A recognised harness
//! gets a copy instead, since Marshell can't see its menus and one may take typed text as an answer (Grok Build's
//! permission card picks an option on any digit, `docs/research/2026-12-10-grok-card-hooks.md`).

use super::AppState;
use crate::agents::recognised;
use marshell_protocol::api::SessionInfo;

/// Which table a tab's harness is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    /// Claude Code, Codex CLI or Antigravity: an adapter tells Marshell what it shows.
    Supported,
    /// One of the recognised harnesses: Marshell knows its name and mark, never its menus.
    Recognised,
    /// A plain terminal, or an agent of the person's own: neither table holds it, and it stays as it was.
    Other,
}

/// How text reaches the tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    /// Typed onto its prompt line, behind the usual readiness checks.
    Type,
    /// Copied for the person to paste: nothing is typed.
    Copy,
}

/// The harness running in front in the tab: the row's `harness`. Every feature that asks this seam reads it here.
pub(crate) fn harness_in_front(_st: &AppState, row: &SessionInfo) -> Option<String> {
    row.harness.clone()
}

/// The class of `harness`, the id of the harness running in the tab now (`SessionInfo::harness`), None while only
/// the shell runs.
pub(crate) fn class(harness: Option<&str>) -> Class {
    match harness {
        Some("claude" | "codex" | "antigravity") => Class::Supported,
        Some(id) if recognised::get(id).is_some() => Class::Recognised,
        _ => Class::Other,
    }
}

/// How text reaches a tab whose harness is of `class`.
pub(crate) fn delivery(class: Class) -> Delivery {
    match class {
        Class::Recognised => Delivery::Copy,
        Class::Supported | Class::Other => Delivery::Type,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_recognised_harness_gets_a_copy_and_the_rest_are_typed_into() {
        for id in [
            "qwen", "copilot", "cursor", "opencode", "amp", "grok", "kimi", "aider", "crush",
        ] {
            assert_eq!(class(Some(id)), Class::Recognised, "{id}");
            assert_eq!(delivery(class(Some(id))), Delivery::Copy, "{id}");
        }
        for id in ["claude", "codex", "antigravity"] {
            assert_eq!(class(Some(id)), Class::Supported, "{id}");
            assert_eq!(delivery(class(Some(id))), Delivery::Type, "{id}");
        }
        // A plain terminal and an agent of the person's own stay as they were.
        for harness in [None, Some("my-agent")] {
            assert_eq!(class(harness), Class::Other, "{harness:?}");
            assert_eq!(delivery(class(harness)), Delivery::Type, "{harness:?}");
        }
    }
}
