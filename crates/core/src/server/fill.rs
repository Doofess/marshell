//! `POST /v1/sessions/{tab}/fill` and `/send`: put text on a session's prompt line. Like `/input` they never press
//! Enter (SCOPE.md "Never"), refuse every control character and type nothing while a question waits in the terminal.
//! Unlike `/input` they cap the text at 4000 characters, and with `wait` they hold the text back until the agent is
//! ready for it. `fill` never types into a recognised harness, whose menus StackADE can't see (`delivery`). `send` is
//! the `stade` CLI's, for what the person sends: it types into one, but where the seam says copy (`sent_delivery`) it
//! answers where to paste instead. `type_own_text`, what `/input` types through, is here too.

use super::AppState;
use super::delivery::{
    Delivery, class, copied_name, delivery, harness_in_front, harness_read_now, platform_of, sent_delivery,
};
use super::sessions::cannot_resume;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use stackade_protocol::agents::HookInstall;
use stackade_protocol::api::{FillRequest, SendCopy, SessionInfo};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The refusal for text that holds a control character.
pub const TEXT_REFUSED: &str =
    "The text can't hold line breaks or other control characters: StackADE never presses Enter.";
/// The refusal for text over `MAX_CHARS` characters.
pub const TEXT_TOO_LONG: &str = "The text is over 4000 characters.";
const MAX_CHARS: usize = 4000;

/// How long `wait` holds the text back before giving up with `not_ready`.
pub const FILL_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the session's output must have been quiet before the agent counts as ready.
pub const FILL_QUIET: Duration = Duration::from_millis(1500);
/// How often readiness is looked at.
const POLL: Duration = Duration::from_millis(100);

/// Whether the text could press a key other than a printable one: every C0 control (Enter, Tab, Ctrl+C and
/// the Escape that starts a CSI-u, keypad or win32-input-mode Enter or the end of a bracketed paste), DEL and
/// every C1 control (U+009B is a one-character CSI).
pub(super) fn has_control(text: &str) -> bool {
    text.chars().any(|c| c < ' ' || ('\u{7f}'..='\u{9f}').contains(&c))
}

/// Refuses text with a control character (`has_control`), and text over 4000 characters.
pub fn check_text(text: &str) -> Result<(), &'static str> {
    if has_control(text) {
        return Err(TEXT_REFUSED);
    }
    if text.chars().count() > MAX_CHARS {
        return Err(TEXT_TOO_LONG);
    }
    Ok(())
}

/// The refusal of `fill` and `/input` for a tab whose harness in front, `harness`, the delivery seam copies to rather
/// than types into: a recognised one, named by its program's own name, or an `agent` no install folder placed, named
/// `agent` (`copied_name`). None for every other tab.
pub(super) fn copy_only(harness: Option<&str>) -> Option<String> {
    if delivery(class(harness)) != Delivery::Copy {
        return None;
    }
    let name = copied_name(harness).unwrap_or("this harness");
    Some(format!(
        "StackADE can't tell when it is safe to type into {name}, so it types nothing there."
    ))
}

/// Whether the agent can take the text. `end` is the pty stream end, `quiet_for` how long it has not grown.
/// Output has started and then gone quiet for `FILL_QUIET`. A Claude Code row with hooks also needs its
/// `SessionStart`, which runs only once the folder-trust dialog is answered: that dialog is quiet too.
pub fn ready(claude_hooked: bool, started: bool, end: u64, quiet_for: Duration) -> bool {
    end > 0 && quiet_for >= FILL_QUIET && (!claude_hooked || started)
}

/// Whether a row waits for Claude Code's `SessionStart`: a Claude row with StackADE's hooks installed and live status
/// on. Without the hooks `SessionStart` never reaches StackADE, so quiet output is all there is to go on.
pub fn claude_hooked(agent: Option<&str>, status_note: Option<&str>, hooks: Option<HookInstall>) -> bool {
    agent == Some("claude") && status_note.is_none() && hooks == Some(HookInstall::Installed)
}

/// Why a session takes no text now. The order is the order of the checks: the first that holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Busy {
    /// The program or its agent has ended.
    Ended,
    /// An administrator session takes input only from StackADE's own window.
    Elevated,
    Paused,
    /// An answer is pending, and text would be taken as its keys.
    Waiting,
}

/// What `assess` found out about a session.
pub(super) struct Assessed {
    pub busy: Option<Busy>,
    /// The row waits for Claude Code's `SessionStart`.
    pub hooked: bool,
    /// Its `SessionStart` has come.
    pub started: bool,
}

/// Reads Claude Code's hook state off the async workers.
fn read_hooks(st: &AppState) -> tokio::task::JoinHandle<Option<HookInstall>> {
    let asker = st.clone();
    tokio::task::spawn_blocking(move || super::agents::setup_of(&asker).ok().map(|s| s.hooks))
}

/// The refusals of a write to a session, from the hooks already read. `hooks` is Claude Code's hook state, read once
/// by the caller, and None for any other agent.
pub(super) fn assess(
    st: &AppState,
    tab: &str,
    row: &SessionInfo,
    session: &crate::pty::Session,
    hooks: Option<HookInstall>,
) -> Assessed {
    let hooked = claude_hooked(row.harness.as_deref(), row.status_note.as_deref(), hooks);
    let started = st.registry().session_started(tab);
    let found = |busy| Assessed {
        busy: Some(busy),
        hooked,
        started,
    };
    if !row.running() || session.has_exited() {
        return found(Busy::Ended);
    }
    // An administrator session takes input only from StackADE's own window.
    if session.is_elevated() {
        return found(Busy::Elevated);
    }
    if session.is_frozen() {
        return found(Busy::Paused);
    }
    // A pending answer would take the text as its own keys (a digit, `y`), so nothing is typed until it is
    // answered (`Registry::awaits_answer`). One more answer can be pending that no hook tells: a hooked Claude row
    // without its `SessionStart` may still show the folder-trust dialog.
    let waiting = st.registry().awaits_answer(tab) || (hooked && !started);
    Assessed {
        busy: waiting.then_some(Busy::Waiting),
        hooked,
        started,
    }
}

/// How long Send and Review wait for Claude Code's settings before they call the session not ready.
const HOOKS_LOOKUP: Duration = Duration::from_secs(5);

/// Claude Code's settings took longer than `HOOKS_LOOKUP` to read.
#[derive(Debug)]
pub(super) struct NotReady;

/// The hook state `lookup` reads, or `NotReady` past `limit`. A lookup that failed reads as no hooks, as in `fill`.
async fn hooks_within(
    limit: Duration,
    lookup: impl std::future::Future<Output = Result<Option<HookInstall>, tokio::task::JoinError>>,
) -> Result<Option<HookInstall>, NotReady> {
    tokio::time::timeout(limit, lookup)
        .await
        .map(|done| done.ok().flatten())
        .map_err(|_| NotReady)
}

/// Claude Code's hook state for `row`, which `assess` judges it by: read off the async workers for a Claude row, for at
/// most `HOOKS_LOOKUP` (past it the session isn't ready, as `fill` answers), and None for any other row.
pub(super) async fn hooks_of(st: &AppState, row: &SessionInfo) -> Result<Option<HookInstall>, NotReady> {
    if row.harness.as_deref() == Some("claude") {
        hooks_within(HOOKS_LOOKUP, read_hooks(st)).await
    } else {
        Ok(None)
    }
}

/// The refusal of a write to a tab whose harness in front the delivery seam copies to (`copy_only`): the one `row`
/// names (`harness_in_front`), or `fresh`, the one a fresh read of its processes found (`harness_read_now`). Sync, so a
/// caller judges it with no await before its write.
pub(super) fn refused_in_front(st: &AppState, row: Option<&SessionInfo>, fresh: Option<&str>) -> Option<Response> {
    copy_only_in_front(st, row, fresh).map(cannot_resume)
}

/// The reason of `refused_in_front`'s refusal.
fn copy_only_in_front(st: &AppState, row: Option<&SessionInfo>, fresh: Option<&str>) -> Option<String> {
    let in_front = row.and_then(|row| harness_in_front(st, row));
    copy_only(in_front.as_deref()).or_else(|| copy_only(fresh))
}

/// Types text of StackADE's own ("Ask <agent> to fix them") into `tab`, or gives the reason why nothing was typed: what
/// `/input` and the window's door to an administrator terminal (`Trusted::type_own_text`) share (#717). Never for the
/// person's keys, which answer a question where this text must not, and may be any control character.
///
/// Judged as `changes::agent_ready` does it: Claude Code's settings and the tab's processes are read first, and only then
/// the tab as it is now, with no await before the write, whose own check for a question is one step with it (`write`). The
/// Sidebar Shell's tab has no row, so the fresh read alone judges it. The text of an ended tab goes nowhere, unrefused.
pub(super) async fn type_own_text(
    st: &AppState,
    tab: &str,
    session: &Arc<crate::pty::Session>,
    text: &str,
) -> Result<(), String> {
    // A control character could press a key, Enter among them, and a file name in the text can hold one. `/input` has
    // refused it before this, as a 400; the window's door has only this check.
    if has_control(text) {
        return Err(TEXT_REFUSED.into());
    }
    let hooks = match st.registry().row(tab) {
        Some(row) => hooks_of(st, &row).await.map_err(|NotReady| "not_ready")?,
        None => None,
    };
    let fresh = harness_read_now(st, tab, session.clone()).await;
    // From here to the write, nothing waits.
    let row = st.registry().row(tab);
    if let Some(reason) = copy_only_in_front(st, row.as_ref(), fresh.as_deref()) {
        return Err(reason);
    }
    if let Some(row) = &row {
        let Assessed { busy, hooked, started } = assess(st, tab, row, session, hooks);
        if busy == Some(Busy::Paused) {
            return Err("It is paused.".into());
        }
        // Not `busy` alone, which says `Elevated` of an administrator tab whose folder-trust dialog may show.
        if busy != Some(Busy::Ended) && hooked && !started {
            return Err("waiting".into());
        }
    }
    write(st, tab, session, text).ok_or("waiting")?;
    st.holds().release_tab(tab);
    Ok(())
}

pub async fn fill(State(st): State<AppState>, Path(tab): Path<String>, Json(req): Json<FillRequest>) -> Response {
    // A recognised harness's menus are out of StackADE's sight, and one may take the text as its answer (#464): the
    // seam says copy, and `fill` has nothing to copy to, so it types nothing.
    put_on_line(&st, &tab, req, |_, _, harness| copy_only(harness).map(cannot_resume)).await
}

/// `POST /v1/sessions/{tab}/send`: `fill` for the text the person sends themselves (`stade send`, `stade new
/// --prompt`), which is typed into a recognised harness too (the owner's rulings of 2026-12-10 on #464). Where the seam
/// says copy (`sent_delivery`), nothing is typed: the answer is a `SendCopy`, and the caller copies the text.
pub async fn send(State(st): State<AppState>, Path(tab): Path<String>, Json(req): Json<FillRequest>) -> Response {
    put_on_line(&st, &tab, req, |st, tab, harness| {
        if sent_delivery(harness, platform_of(st, tab)) != Delivery::Copy {
            return None;
        }
        let paste_into = copied_name(harness).unwrap_or("the harness").to_string();
        Some((StatusCode::OK, Json(SendCopy { paste_into })).into_response())
    })
    .await
}

/// What `fill` and `send` share: every refusal and check, and the wait. `gate` answers in place of typing for the harness
/// in front of the tab, at each look, so a harness that comes to the front while `wait` holds is answered too. It asks
/// after PLAN's refusals (ended, elevated, paused), which hold whatever runs in the tab.
async fn put_on_line(
    st: &AppState,
    tab: &str,
    req: FillRequest,
    gate: fn(&AppState, &str, Option<&str>) -> Option<Response>,
) -> Response {
    let (st, tab) = (st.clone(), tab.to_string());
    if st.registry().row(&tab).is_none() {
        return (StatusCode::NOT_FOUND, "No such terminal.").into_response();
    }
    if let Err(line) = check_text(&req.text) {
        return (StatusCode::BAD_REQUEST, line).into_response();
    }
    // The 30 s start here, so a slow settings or version lookup counts against them.
    let deadline = Instant::now() + FILL_TIMEOUT;
    // Claude Code's settings are read once, off the async workers: with or without `wait`, a row with the hooks
    // installed is not typed into before its `SessionStart`.
    let claude = st
        .registry()
        .row(&tab)
        .is_some_and(|r| r.harness.as_deref() == Some("claude"));
    let hooks = if claude {
        let lookup = read_hooks(&st);
        match tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), lookup).await {
            Ok(done) => done.ok().flatten(),
            Err(_) => return cannot_resume("not_ready"),
        }
    } else {
        None
    };
    // The stream end last seen, and when it last changed.
    let mut seen: Option<(u64, Instant)> = None;
    loop {
        let Some(row) = st.registry().row(&tab) else {
            return (StatusCode::NOT_FOUND, "No such terminal.").into_response();
        };
        // An ended row may have no session left to look at, and still says it ended.
        if !row.running() {
            return cannot_resume("ended");
        }
        let Some(session) = st.session(&tab) else {
            return (StatusCode::NOT_FOUND, "No such terminal.").into_response();
        };
        let Assessed { busy, hooked, started } = assess(&st, &tab, &row, &session, hooks);
        match busy {
            Some(Busy::Ended) => return cannot_resume("ended"),
            Some(Busy::Elevated) => return cannot_resume(crate::pty::elevated::API_WRITE_COPY),
            Some(Busy::Paused) => return cannot_resume("It is paused."),
            _ => {}
        }
        // Read on every look, so a harness started in front of the shell while `wait` holds is answered too.
        if let Some(answer) = gate(&st, &tab, harness_in_front(&st, &row).as_deref()) {
            return answer;
        }
        let waiting = busy == Some(Busy::Waiting);
        if waiting && !req.wait {
            return cannot_resume("waiting");
        }
        if !req.wait {
            match write_when_judged(&st, &tab, session, hooks, &req.text, gate).await {
                Some(answer) => return answer,
                // The tab changed while its processes were read: the next look answers why.
                None => continue,
            }
        }
        let now = Instant::now();
        let (end, _) = session.counters();
        let changed = match seen {
            Some((last, at)) if last == end => at,
            _ => now,
        };
        seen = Some((end, changed));
        if !waiting
            && ready(hooked, started, end, now - changed)
            && let Some(answer) = write_when_judged(&st, &tab, session, hooks, &req.text, gate).await
        {
            return answer;
        }
        if now >= deadline {
            return cannot_resume("not_ready");
        }
        tokio::time::sleep(POLL).await;
    }
}

/// Types the text into the session, after a fresh read of the tab's processes (`harness_read_now`), since the row's
/// reading may be up to a second old. After that read the tab is judged again with no await before the write (#510):
/// the row as it is now by `assess`, then `gate` for the harness the row names and for the one the read found. So a
/// question asked while the processes were read is seen, and the text is never typed as its answer. None when the tab
/// takes no text now: the caller looks again, and answers why.
async fn write_when_judged(
    st: &AppState,
    tab: &str,
    session: std::sync::Arc<crate::pty::Session>,
    hooks: Option<HookInstall>,
    text: &str,
    gate: fn(&AppState, &str, Option<&str>) -> Option<Response>,
) -> Option<Response> {
    let fresh = harness_read_now(st, tab, session).await;
    let (Some(row), Some(session)) = (st.registry().row(tab), st.session(tab)) else {
        return Some((StatusCode::NOT_FOUND, "No such terminal.").into_response());
    };
    if assess(st, tab, &row, &session, hooks).busy.is_some() {
        return None;
    }
    if let Some(answer) =
        gate(st, tab, harness_in_front(st, &row).as_deref()).or_else(|| gate(st, tab, fresh.as_deref()))
    {
        return Some(answer);
    }
    write(st, tab, &session, text)
}

/// Types the text into the session unless a question waits there, with the check and the write as one step
/// (`Registry::type_unless_asking`): one asked since `assess` judged the tab, on another worker, is never typed behind
/// (#510). None, with nothing typed, when one waits: the caller looks again, and without `wait` answers that the tab is
/// waiting.
fn write(st: &AppState, tab: &str, session: &crate::pty::Session, text: &str) -> Option<Response> {
    st.registry()
        .type_unless_asking(tab, || session.write_input(text.as_bytes().to_vec()))?;
    Some(StatusCode::NO_CONTENT.into_response())
}

/// `st` with the Claude Code tab "t1", whose harness has just asked for a permission.
#[cfg(test)]
pub(super) fn asking_state(home: &std::path::Path) -> AppState {
    let st = AppState::new("t".into(), 1, Vec::new(), home.join("home"), Vec::new());
    st.registry().reserve(
        "t1",
        crate::registry::Relaunch {
            elevated: false,
            profile_id: "none".into(),
            agent: Some("claude".into()),
            cwd: String::new(),
            mode: None,
            name: "t1".into(),
            preset: None,
        },
    );
    st.registry()
        .question_asked("t1", &serde_json::json!({"hook_event_name": "PermissionRequest"}));
    st
}

/// Set in the environment of `idle_session`'s child.
#[cfg(test)]
pub(super) const IDLE_CHILD: &str = "STACKADE_TEST_IDLE_CHILD";

/// A session of this test binary running the test `test` (its full path) alone, with `IDLE_CHILD` set: that test, when
/// it finds the variable, only sleeps, so the session takes what is typed to it and runs nothing. The caller kills it.
#[cfg(test)]
pub(super) fn idle_session(tab: &str, test: &str, cwd: &std::path::Path) -> std::sync::Arc<crate::pty::Session> {
    let spec = crate::pty::SpawnSpec {
        argv: vec![
            std::env::current_exe().unwrap().to_string_lossy().into_owned(),
            "--exact".into(),
            test.into(),
            "--nocapture".into(),
        ],
        cwd: Some(cwd.to_path_buf()),
        env: vec![(IDLE_CHILD.into(), "1".into())],
        env_remove: vec![],
        env_strip: None,
        cols: 80,
        rows: 24,
        on_exit: None,
        on_mark: None,
        classify: None,
        initial_command: None,
        nonce: None,
        wslenv: vec![],
    };
    crate::pty::Session::spawn(tab.into(), spec).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// #510: `fill`'s write checks for a question and writes as one step (`Registry::type_unless_asking`). One asked since
    /// the route judged the tab is never typed behind: the write types nothing, and the route looks again.
    #[test]
    fn fill_never_writes_behind_a_question_asked_since_the_tab_was_judged() {
        if std::env::var_os(IDLE_CHILD).is_some() {
            std::thread::sleep(Duration::from_secs(30));
            return;
        }
        let home = tempfile::tempdir().unwrap();
        let st = asking_state(home.path());
        let session = idle_session(
            "t1",
            "server::fill::tests::fill_never_writes_behind_a_question_asked_since_the_tab_was_judged",
            home.path(),
        );
        let res = write(&st, "t1", &session, "1");
        let waits = st.registry().awaits_answer("t1");
        st.registry().note_input("t1");
        let after = write(&st, "t1", &session, "1");
        session.force_kill();
        assert_eq!(
            res.map(|r| r.status()),
            None,
            "the text was typed behind the open question"
        );
        assert!(waits, "the question counts as answered");
        assert_eq!(after.map(|r| r.status()), Some(StatusCode::NO_CONTENT));
    }

    /// A settings read that never ends makes the session not ready, rather than a Send that never answers.
    #[tokio::test]
    async fn a_hook_lookup_past_its_limit_is_not_ready() {
        let slow = std::future::pending::<Result<Option<HookInstall>, tokio::task::JoinError>>();
        assert!(matches!(
            hooks_within(Duration::from_millis(20), slow).await,
            Err(NotReady)
        ));
        let quick = async { Ok::<_, tokio::task::JoinError>(None) };
        assert!(matches!(hooks_within(Duration::from_millis(20), quick).await, Ok(None)));
    }

    /// #509: an `agent` no install folder placed is refused by its program's name, as a recognised harness is by its own.
    #[test]
    fn an_agent_no_install_folder_placed_is_refused_by_its_program_name() {
        let unplaced = crate::agents::recognised::unplaced("agent");
        assert_eq!(
            copy_only(Some(&unplaced)).as_deref(),
            Some("StackADE can't tell when it is safe to type into agent, so it types nothing there.")
        );
        assert_eq!(
            copy_only(Some("grok")).as_deref(),
            Some("StackADE can't tell when it is safe to type into Grok Build, so it types nothing there.")
        );
        assert_eq!(copy_only(Some("claude")), None);
        assert_eq!(copy_only(None), None);
    }

    #[test]
    fn check_text_refuses_controls() {
        for text in [
            "a\rb",
            "a\nb",
            "\x1b[13u",
            "\x1b[201~",
            "\x03",
            "\x04",
            "a\tb",
            "\u{9b}",
            "\x7f",
        ] {
            assert_eq!(check_text(text), Err(TEXT_REFUSED), "{text:?}");
        }
        assert_eq!(check_text(&"x".repeat(4001)), Err(TEXT_TOO_LONG));
        assert_eq!(check_text(&"x".repeat(4000)), Ok(()));
        assert_eq!(check_text("fix the tests — please"), Ok(()));
    }

    #[test]
    fn ready_waits_for_output_then_quiet() {
        assert!(!ready(false, false, 0, Duration::from_secs(10)));
        assert!(!ready(false, false, 10, Duration::from_millis(1499)));
        assert!(ready(false, false, 10, Duration::from_millis(1500)));
    }

    #[test]
    fn only_installed_claude_hooks_wait_for_session_start() {
        assert!(claude_hooked(Some("claude"), None, Some(HookInstall::Installed)));
        // No hooks, or not all of them: SessionStart never comes, so quiet output is the signal.
        for hooks in [
            None,
            Some(HookInstall::None),
            Some(HookInstall::Partial),
            Some(HookInstall::Orphaned),
        ] {
            assert!(!claude_hooked(Some("claude"), None, hooks), "{hooks:?}");
        }
        // Live status off or an unknown version: the hooks may run, but nothing waits on them.
        assert!(!claude_hooked(
            Some("claude"),
            Some("off"),
            Some(HookInstall::Installed)
        ));
        assert!(!claude_hooked(Some("codex"), None, Some(HookInstall::Installed)));
        assert!(!claude_hooked(None, None, Some(HookInstall::Installed)));
    }

    #[test]
    fn claude_waits_for_session_start() {
        assert!(!ready(true, false, 10, Duration::from_secs(60)));
        assert!(ready(true, true, 10, Duration::from_millis(1500)));
    }
}
