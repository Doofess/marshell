//! The delivery seam (#428): how Marshell hands text to the harness running in a tab. The tab's harness class, from
//! the harness tables, picks the answer, so a feature asks this seam and never which harness runs. A supported
//! harness is typed into, as it always was: its hooks and status line say when a menu shows. A recognised harness
//! gets a copy instead, since Marshell can't see its menus and one may take typed text as an answer (Grok Build's
//! permission card picks an option on any digit, `docs/research/2026-12-10-grok-card-hooks.md`). That is `delivery`, for
//! what Marshell puts in a tab itself (`fill`, `/input`). What the person sends themselves
//! (`marshell send`) has its own answer, `sent_delivery`, which also reads the platform.

use super::AppState;
use crate::agents::recognised;
use crate::pty::Session;
use marshell_protocol::api::SessionInfo;
use std::sync::Arc;

/// Which table a tab's harness is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    /// Claude Code, Codex CLI or Antigravity: an adapter tells Marshell what it shows.
    Supported,
    /// One of the recognised harnesses: Marshell knows its name and mark, never its menus.
    Recognised,
    /// A program only an install folder names (`agent`) that a fresh read found where no install folder placed it
    /// (`recognised::unplaced`): it may be Grok Build's or Cursor CLI's, so it is copied to as they are (#509).
    Unplaced,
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

/// The harness running in front in the tab, by which every feature that asks this seam judges it: the row's `harness`,
/// launched as one or run in front of a shell, but for a launched own agent while it runs, the harness its program is
/// (a preset that runs `grok` is Grok Build's), as #420 maps an own agent to its harness.
pub(crate) fn harness_in_front(st: &AppState, row: &SessionInfo) -> Option<String> {
    st.registry()
        .own_program_in_front(&row.tab_id)
        .or_else(|| row.harness.clone())
}

/// The harness a fresh read of `tab`'s processes finds in front of its shell (`ForegroundReader`), read right before a
/// write to it: the watcher reads a shell tab once a second, so a request within a second of the person typing `grok`
/// would find none in the row (#464). Judged beside `harness_in_front`, never in its place: either naming a harness the
/// seam copies to is enough. None for a tab launched as a harness that still runs in front, which the row names, and when
/// the processes couldn't be read.
pub(crate) async fn harness_read_now(st: &AppState, tab: &str, session: Arc<Session>) -> Option<String> {
    if st.registry().launched_in_front(tab) {
        return None;
    }
    let (agents, read) = (st.agents(), st.0.foreground_reader);
    tokio::task::spawn_blocking(move || read(&agents, &session))
        .await
        .ok()
        .flatten()
        .flatten()
}

/// The class of `harness`, the id of the harness running in the tab now (`harness_in_front`), None while only the shell
/// runs. The supported harnesses are those with an adapter's program (`agent_command`), the recognised ones those of
/// the recognised table.
pub(crate) fn class(harness: Option<&str>) -> Class {
    match harness {
        Some(id) if crate::profiles::detect::agent_command(id).is_some() => Class::Supported,
        Some(id) if recognised::get(id).is_some() => Class::Recognised,
        Some(id) if recognised::unplaced_program(id).is_some() => Class::Unplaced,
        _ => Class::Other,
    }
}

/// Whether what the person types while `harness` runs in front is that harness's to read (#516, the owner's ruling of
/// 2026-12-12, question 14): a supported or recognised harness's, so it is no typing at the prompt of the shell it
/// returns to (`Session::write_input`). An `agent` no install folder placed is not, nor is an own agent by its own id: a
/// launched one counts by the harness its program is (`sessions::own_agent_program`), as this seam judges it (#464).
pub(crate) fn reads_its_own_keys(harness: &str) -> bool {
    matches!(class(Some(harness)), Class::Supported | Class::Recognised)
}

/// How text reaches a tab whose harness is of `class`.
pub(crate) fn delivery(class: Class) -> Delivery {
    match class {
        Class::Recognised | Class::Unplaced => Delivery::Copy,
        Class::Supported | Class::Other => Delivery::Type,
    }
}

/// Where a tab's programs run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Platform {
    /// Windows itself, under ConPTY.
    Windows,
    /// A WSL distro.
    Wsl,
    /// Linux or macOS.
    Unix,
}

/// Where `tab`'s programs run: in WSL for a tab of a WSL profile, else on the platform Marshell runs on. Asks nothing of
/// WSL itself (`wsl_profile`).
pub(crate) fn platform_of(st: &AppState, tab: &str) -> Platform {
    if st.wsl_profile(tab).is_some() {
        Platform::Wsl
    } else if cfg!(windows) {
        Platform::Windows
    } else {
        Platform::Unix
    }
}

/// The harnesses whose cards take a digit as their answer on Windows itself, with no hook that marks every such card
/// gone, so what the person sends there is copied (the owner's rulings of 2026-12-10 on #464). Grok Build: crossterm gets
/// no paste event under ConPTY, and its permission, question, cancel-turn and feedback cards pick an option on a digit
/// (`docs/research/2026-12-10-grok-card-hooks.md`). Cursor CLI: its `agent` may be Grok Build's program
/// (`docs/research/2026-12-07-recognised-official-install.md`, finding 3). #471 may bring them back behind a signal.
const DIGIT_CARDS_ON_WINDOWS: [&str; 2] = ["grok", "cursor"];

/// How text the person sends themselves (`marshell send`, `marshell new --prompt`) reaches a tab whose harness in front is
/// `harness`, on `platform`. Typed into every harness, a recognised one too, but those of `DIGIT_CARDS_ON_WINDOWS` on
/// Windows itself: there it is copied, and so is an `agent` no install folder placed, which may be either (#509).
/// Marshell's own requests ask `delivery` instead.
pub(crate) fn sent_delivery(harness: Option<&str>, platform: Platform) -> Delivery {
    match harness {
        Some(id)
            if platform == Platform::Windows
                && (DIGIT_CARDS_ON_WINDOWS.contains(&id) || class(Some(id)) == Class::Unplaced) =>
        {
            Delivery::Copy
        }
        _ => Delivery::Type,
    }
}

/// The name a tab's harness in front, `harness`, is called by where nothing is typed into it: a recognised harness's
/// program's own name, or the program an `agent` no install folder placed runs as (`agent`). None for any other.
pub(crate) fn copied_name(harness: Option<&str>) -> Option<&str> {
    let id = harness?;
    recognised::get(id)
        .map(|r| r.cli)
        .or_else(|| recognised::unplaced_program(id))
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

    /// #509, the lead's ruling: an `agent` no install folder placed (`recognised::unplaced`) may be Grok Build's or
    /// Cursor CLI's, so it is copied to as they are: always for Marshell's own requests, and for what the person sends on
    /// Windows itself.
    #[test]
    fn an_agent_no_install_folder_placed_is_copied_to_as_grok_and_cursor_are() {
        let unplaced = recognised::unplaced("agent");
        assert_eq!(delivery(class(Some(&unplaced))), Delivery::Copy);
        assert_eq!(sent_delivery(Some(&unplaced), Platform::Windows), Delivery::Copy);
        for platform in [Platform::Wsl, Platform::Unix] {
            assert_eq!(sent_delivery(Some(&unplaced), platform), Delivery::Type, "{platform:?}");
        }
    }

    /// The owner's rulings of 2026-12-10 on #464: what the person sends is typed, but into Grok Build and Cursor CLI on
    /// Windows itself, where a digit answers a card Marshell can't see. In WSL and on Linux their cards ignore it.
    #[test]
    fn what_the_person_sends_is_copied_only_for_grok_and_cursor_on_windows() {
        for id in ["grok", "cursor"] {
            assert_eq!(sent_delivery(Some(id), Platform::Windows), Delivery::Copy, "{id}");
            for platform in [Platform::Wsl, Platform::Unix] {
                assert_eq!(sent_delivery(Some(id), platform), Delivery::Type, "{id} {platform:?}");
            }
        }
        let typed = [
            "qwen",
            "copilot",
            "opencode",
            "amp",
            "kimi",
            "aider",
            "crush",
            "claude",
            "codex",
            "antigravity",
            "my-agent",
        ];
        for platform in [Platform::Windows, Platform::Wsl, Platform::Unix] {
            for id in typed {
                assert_eq!(sent_delivery(Some(id), platform), Delivery::Type, "{id} {platform:?}");
            }
            assert_eq!(sent_delivery(None, platform), Delivery::Type, "{platform:?}");
        }
    }
}
