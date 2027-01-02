use super::AppState;
use crate::agents::claude::compact;
use crate::agents::claude::status::{fold_event_with, fold_statusline_with_window, mode_of};
use crate::agents::common::{Gate, NeededFields, TurnEnd, readable};
use crate::agents::{antigravity, codex};
use crate::history::recorder::schedule_copy;
use crate::hooks::log::HookEventRecord;
use crate::registry::{HarnessReport, Reporter, Start};
use crate::wsl::RanIn;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use stackade_protocol::api::{LiveState, LiveStatus};
use stackade_protocol::hook::{HEADER_AGENT, HEADER_GENERATION, HEADER_ROLE, HEADER_TAB, HEADER_VERSION, HookRole};

/// How long after the request arrived a note may still be answered. The bridge gives an event 400 ms for the whole
/// request (`budget` in `crates/hook/src/post.rs`), then prints nothing and lets the prompt go on as it is, so a
/// note that comes later reaches no agent. 350 ms leaves the rest for the connect and the response.
pub const CONTEXT_BUDGET: std::time::Duration = std::time::Duration::from_millis(350);

/// The note when it is ready in time to reach the agent, else None. The header chip shows what this returns, so it
/// never claims a note the bridge had already given up on.
fn note_in_budget(
    found: Option<stackade_protocol::api::ReferenceNote>,
    elapsed: std::time::Duration,
    budget: std::time::Duration,
) -> Option<stackade_protocol::api::ReferenceNote> {
    found.filter(|_| elapsed <= budget)
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty())
}

fn is_identifier(value: &str) -> bool {
    value.len() <= 64
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// What the bridge posts. The body is the agent's hook JSON.
pub async fn post(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, (StatusCode, String)> {
    // The bridge's clock for this request started about now, so the note's budget is counted from here.
    let started = std::time::Instant::now();
    let role = header(&headers, HEADER_ROLE)
        .and_then(HookRole::parse)
        .ok_or((StatusCode::BAD_REQUEST, "unknown or missing role".to_string()))?;
    let agent = header(&headers, HEADER_AGENT)
        .ok_or((StatusCode::BAD_REQUEST, "missing agent".to_string()))?
        .to_string();
    // A harness with no adapter here changes nothing, and its body, which may carry a prompt, is kept nowhere: an
    // older StackADE installed hooks for Copilot CLI and Qwen Code, recognised harnesses since #359 and #360, and they
    // still call the bridge.
    if !matches!(agent.as_str(), "claude" | "codex" | "antigravity") {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    let mut json: serde_json::Value =
        serde_json::from_slice(&body).map_err(|e| (StatusCode::BAD_REQUEST, format!("body is not JSON: {e}")))?;
    // A prompt or an email is personal: it goes before anything else sees the body (the log, the fold,
    // the history), so the core keeps neither.
    // The prompt of a turn is kept in this local for the references resolver alone. It is taken out of the body
    // here, so the log, the fold and the history never see it.
    let mut prompt = None;
    if agent == "antigravity" {
        prompt = json
            .get("lastUserInput")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        antigravity::strip_personal(&mut json);
    } else if matches!(agent.as_str(), "claude" | "codex")
        && let Some(object) = json.as_object_mut()
    {
        prompt = match object.remove("prompt") {
            Some(serde_json::Value::String(text)) => Some(text),
            _ => None,
        };
    }
    let tab = header(&headers, HEADER_TAB).map(str::to_string);
    // Both come from the sender, so only a short identifier is logged: never free text a payload could carry.
    tracing::debug!(
        event_name = json
            .get("hook_event_name")
            .and_then(serde_json::Value::as_str)
            .filter(|v| is_identifier(v)),
        tab_id = tab.as_deref().filter(|v| is_identifier(v)),
        "hook event received"
    );
    if role == HookRole::Context {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    let at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let mut kept = json.clone();
    // A plan is the person's as a prompt is; its path says all that is needed (#798, #799).
    match agent.as_str() {
        "claude" => crate::agents::claude::panel::strip_plan_text(&mut kept),
        "antigravity" => crate::agents::antigravity::strip_plan_text(&mut kept),
        _ => {}
    }
    let rec = HookEventRecord {
        at_ms,
        role,
        agent: agent.clone(),
        tab: tab.clone(),
        bridge_version: header(&headers, HEADER_VERSION).unwrap_or("").to_string(),
        body: kept,
    };
    st.hook_log().push(rec, |tab| st.session(tab).is_some());
    // A call from an earlier process of the tab (one a Restart replaced, sent before it and arriving after) is that
    // process's word, never the new one's (#423): it names nothing, folds nothing and asks nothing, and only the history
    // notes it. A generation that can't be read is no current process's. A bridge that sends none (an older one) is
    // taken as before.
    // None: no generation sent; Some(None): one that can't be read.
    let generation = header(&headers, HEADER_GENERATION).map(|g| g.parse::<u64>().ok());
    let stale = tab.as_deref().zip(generation).is_some_and(|(tab, generation)| {
        generation.is_none_or(|generation| !st.registry().is_current(tab, generation))
    });
    if stale {
        if role == HookRole::Event
            && let Some(tab) = tab.as_deref()
            && st.registry().is_open(tab)
        {
            record_history_of(&st, &agent, tab, &json, at_ms, generation).await;
        }
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    // The process the call came from, which every write below names (`Reporter`): the check above is no lock, and the
    // fold waits before it writes, so a Restart may still come in between (#423).
    let from = generation.flatten();
    // And the harness and its session it came from: a report changes the row's status only while that harness is the
    // row's, and of it only the session the tab follows (#478, the owner's rulings 1 and 6).
    let session = session_of(&agent, &json);
    let by = |tab| Reporter {
        tab_id: tab,
        generation: from,
        agent: Some(agent.as_str()),
        session,
    };
    // What the harness says about the tab it runs in: that its session started, runs or ended there, and the directory
    // it works in. It comes first, so the check below sees the harness it names and an event of another agent in that
    // tab is dropped.
    let mut left = false;
    if let Some(tab) = tab.as_deref()
        && let Some(report) = harness_report(&agent, role, &json)
    {
        // A WSL tab's processes are Linux ones the foreground watcher can't read: there its hooks say which harness
        // runs. Anywhere else the watcher names it wherever it can, and a hook's name stands in only until its next read.
        // The end of a run below the harness in front (its Bash tool's `claude -p`) ends that run alone: the row's
        // harness goes on, so it folds into no status either.
        let below = match report {
            HarnessReport::Ended { agent, session_id } => Some(st.registry().runs_below(tab, agent, session_id)),
            _ => None,
        };
        // A tab is a WSL one by its profile's family alone, as the side pane's place reads it (`place::place_of`): one
        // whose distro can't be told is one all the same.
        if st.wsl_profile(tab).is_some() {
            // Asks WSL, off the request's path, for the installed distros the note reads (`note_folder`), when they are
            // missing or old: a harness's hooks report before its first prompt, so its first note finds them.
            drop(super::files::remembered_distros());
            st.registry().report_harness(by(tab), report);
        } else {
            st.registry().report_watched_harness(by(tab), report);
        }
        // The harness is gone from the row: nothing is left to fold into a status. A row whose harness runs on (one
        // launched as it: History's Resume opens `claude --resume ...; exec bash -l`) folds the SessionEnd, and shows
        // Ended, as one the watcher named does: the watcher takes the harness, with its status, once it sees it go.
        left = below.is_some_and(|below| below || st.registry().effective_agent(tab).is_none());
    }
    // What the event says of the questions in the terminal, kept before the fold, which waits for the harness's version and
    // shows nothing with live status off. Before the check below: the session that queued a question ends it also on a row
    // that names another harness, and the registry takes nothing else from that one (`Registry::question_followed`).
    if let Some(tab) = tab.as_deref() {
        match role {
            HookRole::Event => st.registry().question_followed(by(tab), &json),
            HookRole::Permission => st.registry().asker_asks(by(tab), &json),
            _ => {}
        }
    }
    // Grok Build runs Claude Code's hooks too. A tab that runs another agent takes no event or request
    // from this one, so its own prompt applies.
    if let Some(tab) = tab.as_deref()
        && st.registry().effective_agent(tab).is_some_and(|a| a != agent)
    {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    // Who started the turn this event is of, and what it leaves at work (#813), noted here, where the events are still in the
    // order they came. Of the prompt only what tells that is kept.
    let end = tab
        .as_deref()
        .filter(|_| matches!(role, HookRole::Event | HookRole::Permission))
        .map(|tab| st.registry().turn_end(by(tab), &json, prompt.as_deref(), at_ms))
        .unwrap_or_default();
    // An HTML file the agent's file tool wrote opens in the tab's side pane. It runs on its own and is not awaited, so
    // the answer and its time are as they were; it sits outside the status fold, so the live-status switch doesn't
    // reach it. Only the session the row follows opens one (`Registry::folds_live`): not a run in the background of the
    // tab, nor a second session of the row's harness (#478, the owner's ruling 1 of 2026-12-11).
    if role == HookRole::Event
        && let Some(tab) = tab.as_deref()
        && st.registry().is_open(tab)
        && st.registry().folds_live(by(tab))
        && let Some(job) = super::auto_open::pending(st.open_agent_html(), &agent, &json)
    {
        // Only the written paths and the folder move into the task: with the setting off or nothing written there is
        // no task and no copy of the body.
        tokio::spawn(super::auto_open::queue(st.clone(), agent.clone(), tab.to_string(), job));
    }
    // A permission request is passed on at once, whatever the harness and its mode (#715): it folds into the row's status
    // below, and the harness asks in its own terminal. Only an open tab that runs the requesting agent folds one: an agent
    // started from a plain shell tab inherits the tab's id (Antigravity's IDE reads the same hooks.json), and a hook's
    // name may stand for it on the row before the foreground watcher has seen it there (`Registry::asking_agent`). Nor
    // does the row take one of a second session of that harness, which runs below the one the tab follows (its Bash
    // tool's `claude -p`, #478's ruling 6). Those pass before they fold anything.
    if role == HookRole::Permission
        && !tab.as_deref().is_some_and(|t| {
            st.registry().is_open(t)
                && st.registry().asking_agent(t).as_deref() == Some(agent.as_str())
                && !st.registry().runs_below(t, &agent, session)
        })
    {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    // The harness is about to ask in its terminal, so StackADE types nothing there until that question is over. Kept
    // before the fold, which waits for the harness's version and shows nothing with live status off. Antigravity's
    // request is its `PreToolUse`, sent for every call, asked about or not: its status line says when it asks.
    if role == HookRole::Permission
        && let Some(tab) = tab.as_deref()
        && json.get("hook_event_name").and_then(serde_json::Value::as_str) == Some("PermissionRequest")
    {
        st.registry().question_asked(by(tab), &json);
    }
    // A prompt that names an alias gets the note as context. Every prompt of a tab that StackADE opened sets the
    // header chip, so a prompt that names nothing clears it. Antigravity has no prompt event: each model call of a
    // prompt is a `PreInvocation`, and the note a call adds stays in the model's context for the rest of the prompt,
    // so only the first call (`invocationNum` 0) is answered and the later ones leave the note and the chip alone. Only
    // the session the row follows gets a note (`Registry::folds_live`): a second session of the row's harness (the
    // `claude -p` its Bash tool runs) gets none (#478, the owner's ruling 2 of 2026-12-11).
    let note_tab = tab.as_deref().filter(|tab| {
        role == HookRole::Event
            && starts_prompt(&agent, &json)
            && st.registry().is_open(tab)
            && st.registry().effective_agent(tab).as_deref() == Some(agent.as_str())
            && st.registry().folds_live(by(tab))
    });
    // The lookup runs beside the fold and the history (the history's index lock can be held by a search) under what
    // is left of the budget, so a slow fold can't make the answer later than the bridge waits.
    let fold = async {
        if let Some(tab) = tab.as_deref() {
            if !left {
                fold_live_with(&st, &agent, role, by(tab), &json, at_ms, end).await;
                // A subagent's own end folds into nothing, and may come before its parent's `Stop` is folded, so each of the
                // two asks.
                if agent == "antigravity" && role == HookRole::Event && is_stop(&json) {
                    end_wait_later(&st, by(tab));
                }
            }
            if role == HookRole::Event && st.registry().is_open(tab) {
                record_history_of(&st, &agent, tab, &json, at_ms, generation).await;
            }
        }
    };
    let lookup = async {
        let tab = note_tab?;
        let left = st.context_budget().saturating_sub(started.elapsed());
        tokio::time::timeout(left, references_for(&st, tab, prompt))
            .await
            .unwrap_or(None)
    };
    let ((), found) = tokio::join!(fold, lookup);
    if let Some(tab) = note_tab {
        let found = note_in_budget(found, started.elapsed(), st.context_budget());
        st.registry().set_references(by(tab), found.clone());
        if let Some(found) = found {
            let output = match agent.as_str() {
                "codex" => codex::context_output(&found.note),
                "antigravity" => antigravity::context_output(&found.note),
                _ => crate::agents::claude::context_output(&found.note),
            };
            return Ok(Json(output).into_response());
        }
    }
    // A permission request too: with no answer the harness asks the person itself.
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// What a supported harness's hook call says about the tab it came from (`Registry::report_harness`), or None for a call
/// that says nothing of it (a context call, or a recording).
///
/// - A main session's `SessionStart` (a subagent's events carry its `agent_id`) is its start: it runs an ended session
///   again, and a tab whose launched harness returned to its shell takes this new one's reports, the start's own
///   included. `SessionEnd` is its end. Any other event, a permission request or a status line says it runs.
/// - A person's prompt starts a turn and `Stop` ends one. Antigravity's prompt may also be the first word of a
///   conversation the person picked or resumed (`HarnessReport::UnannouncedTurn`).
/// - The session is the body's `session_id`; Antigravity's hook events name it `conversationId` (its status line says
///   `session_id`).
/// - The directory is the body's `cwd`, exactly as the harness wrote it: Claude Code's and Codex's events and the status
///   lines of Claude Code and Antigravity carry one, and so do Antigravity 1.6.4's hook events
///   (`docs/research/2026-12-26-codex-antigravity-hook-events.md`). Antigravity 1.4's carry none, so there its status
///   line alone reports where it works. Its `workspacePaths` (empty on 1.4, the project folder on 1.6.4) is never read.
fn harness_report<'a>(agent: &'a str, role: HookRole, json: &'a serde_json::Value) -> Option<HarnessReport<'a>> {
    let text = |key: &str| json.get(key).and_then(serde_json::Value::as_str);
    let event = text("hook_event_name");
    if event != Some("SessionEnd") && !matches!(role, HookRole::Event | HookRole::Permission | HookRole::Statusline) {
        return None;
    }
    let session_id = session_of(agent, json);
    let dir = text("cwd");
    Some(match event {
        // A subagent of Antigravity is a conversation of its own, whose start is none of the tab's.
        Some("SessionStart") if agent == "antigravity" && !own_root(json) => {
            HarnessReport::Running { agent, session_id, dir }
        }
        Some("SessionStart") if role == HookRole::Event && json.get("agent_id").is_none() => {
            // Claude Code's and Codex's start says how it came about. Codex's `/new` says `startup` as a new process does
            // (`docs/research/2026-12-09-codex-conversation-split.md`), so only Claude Code's names a new process.
            // Antigravity's says nothing, and its `--conversation` sends no start at all.
            let start = match (agent, text("source")) {
                ("claude" | "codex", Some("resume")) => Start::Resumed,
                ("claude" | "codex", Some("compact")) => Start::Compacted,
                ("claude", Some("startup")) => Start::Process,
                _ => Start::Conversation,
            };
            HarnessReport::Started {
                agent,
                session_id,
                dir,
                start,
            }
        }
        Some("SessionEnd") => HarnessReport::Ended { agent, session_id },
        // Antigravity doesn't say when the person picks a conversation: neither its `/resume`
        // (`docs/research/2026-12-26-codex-antigravity-hook-events.md`) nor `--conversation`
        // (`docs/research/2026-10-26-antigravity-hooks.md`, A8) sends a start, so the first model call of a prompt is the
        // conversation's first word. Claude Code and Codex send a start that says `resume`, and their prompts aren't read
        // so: a background `claude -p` with `--input-format stream-json` sends several (#478).
        Some(_)
            if agent == "antigravity" && role == HookRole::Event && starts_prompt(agent, json) && own_root(json) =>
        {
            HarnessReport::UnannouncedTurn { agent, session_id, dir }
        }
        // A main session's turn starts at the person's prompt (Antigravity: at a model call) and ends at its `Stop`, or
        // where it was cut short (`turn_event`), so a new session between its turns is a new conversation and one in a
        // turn runs below it (#423).
        Some(name)
            if role == HookRole::Event && json.get("agent_id").is_none() && turn_event(agent, name).is_some() =>
        {
            HarnessReport::Turn {
                agent,
                session_id,
                dir,
                starts: turn_event(agent, name) == Some(true),
            }
        }
        _ => HarnessReport::Running { agent, session_id, dir },
    })
}

/// Whether hook event `json` of `agent` is a person's prompt: Claude Code's and Codex's `UserPromptSubmit`, and
/// Antigravity's first model call of a prompt (`invocationNum` 0), since it has no prompt event and each model call of a
/// prompt is a `PreInvocation`.
fn starts_prompt(agent: &str, json: &serde_json::Value) -> bool {
    let event = json.get("hook_event_name").and_then(serde_json::Value::as_str);
    match agent {
        "claude" | "codex" => event == Some("UserPromptSubmit"),
        "antigravity" => {
            event == Some("PreInvocation") && json.get("invocationNum").and_then(serde_json::Value::as_u64) == Some(0)
        }
        _ => false,
    }
}

/// Whether Antigravity's hook event `json` is of a conversation that belongs to no other: its `rootConversationId` is its
/// own id, as in every recording of a main conversation, or it names none (absent on 1.4; null or empty is read so too).
/// One that names another is a subagent's (recorded on 1.6.7, `waits/1.6.7/subagent-permission.jsonl`), whose start and
/// turn are never a person's pick.
fn own_root(json: &serde_json::Value) -> bool {
    json.get("rootConversationId")
        .is_none_or(|root| root.is_null() || root == "" || Some(root) == json.get("conversationId"))
}

/// The session a hook call of `agent` came from: the body's `session_id`, which Antigravity's hook events name
/// `conversationId` (its status line says `session_id`, the same id). Each supported harness names one; a subagent's
/// events carry its parent's (Claude Code's and Codex's, `docs/research/codex-cli.md`). None where the body names none.
fn session_of<'a>(agent: &str, json: &'a serde_json::Value) -> Option<&'a str> {
    let text = |key: &str| json.get(key).and_then(serde_json::Value::as_str);
    match agent {
        "antigravity" => text("conversationId").or_else(|| text("session_id")),
        _ => text("session_id"),
    }
}

/// Whether hook event `name` of `agent` starts a turn (true) or ends one (false), or neither (None). A turn cut short
/// ends too, as the history's copy reads it (`history::copy_event`): Codex sends `Interrupt` and no `Stop` after one,
/// and Claude Code's failed turn sends `StopFailure`. Antigravity sends nothing after a no or an Esc: its report ends that
/// turn (`registry::reported_end`), and in a version that reports nothing it ends at its next `Stop` alone.
fn turn_event(agent: &str, name: &str) -> Option<bool> {
    match (agent, name) {
        ("claude" | "codex", "UserPromptSubmit") | ("antigravity", "PreInvocation") => Some(true),
        (_, "Stop") | ("claude", "StopFailure") | ("codex", "Interrupt") => Some(false),
        _ => None,
    }
}

/// The note for the aliases `prompt` names in the project of the directory the agent works in, with paths in that
/// directory's own checkout. That directory is the tab's current directory: the one the harness reports, else the one
/// its shell last reported (a shell opened in repo A where the person ran `cd ..\B; claude` is in B), and the tab's
/// launch directory when neither reported one.
/// None when there is no prompt, the references are off, the file can't be read, or nothing matches: the prompt
/// then goes on as it is. Off the async workers, it reads every project's references file under the StackADE home
/// (`references::any_on`) and, only when one is on, the folder's project, its references file and its checkout.
async fn references_for(
    st: &AppState,
    tab: &str,
    prompt: Option<String>,
) -> Option<stackade_protocol::api::ReferenceNote> {
    let prompt = prompt?;
    let (home, asker, tab) = (st.home().to_path_buf(), st.clone(), tab.to_string());
    tokio::task::spawn_blocking(move || {
        note_with(&NoteSteps {
            any_on: &|| crate::references::any_on(&home),
            folder: &|| note_folder(&asker, &tab),
            project: &|cwd| std::path::PathBuf::from(crate::projects::project_of(cwd)),
            load: &|root| crate::references::load(&home, root).ok(),
            checkout: &|cwd| {
                crate::scripts::checkout_root(std::path::Path::new(cwd))
                    .unwrap_or_else(|| std::path::PathBuf::from(cwd))
            },
            // The note names the paths as the agent opens them, in a WSL tab by its distro.
            resolve: &|doc, checkout| {
                let row = super::files::row_of(&asker, &tab)?;
                crate::references::resolve(doc, checkout, &prompt, &|p| super::place::as_tab_names(&asker, &row, p))
            },
        })
    })
    .await
    .unwrap_or(None)
}

/// The steps of a reference note that read the disk, so a test can see which of them run.
struct NoteSteps<'a> {
    /// Whether any project's references may be on: reads the StackADE home alone.
    any_on: &'a dyn Fn() -> bool,
    /// The folder the note reads (`note_folder`).
    folder: &'a dyn Fn() -> Option<std::path::PathBuf>,
    /// The project of that folder, given as text.
    project: &'a dyn Fn(&str) -> std::path::PathBuf,
    /// The project's references.
    load: &'a dyn Fn(&std::path::Path) -> Option<crate::references::RefDoc>,
    /// The checkout the folder is in, else the folder.
    checkout: &'a dyn Fn(&str) -> std::path::PathBuf,
    /// The note for the references, with paths in the checkout.
    resolve: &'a dyn Fn(&crate::references::RefDoc, &std::path::Path) -> Option<stackade_protocol::api::ReferenceNote>,
}

/// The note `references_for` sends, from `steps`. With references off in every project, nothing under the folder is
/// read (#504): only the StackADE home is asked. The project's own toggle is read before its checkout is looked for.
fn note_with(steps: &NoteSteps) -> Option<stackade_protocol::api::ReferenceNote> {
    if !(steps.any_on)() {
        return None;
    }
    let cwd = (steps.folder)()?.to_string_lossy().into_owned();
    let root = (steps.project)(&cwd);
    let doc = (steps.load)(&root)?;
    if !doc.enabled || doc.aliases.is_empty() {
        return None;
    }
    let checkout = (steps.checkout)(&cwd);
    (steps.resolve)(&doc, &checkout)
}

/// The folder the note reads, as this PC opens it: the tab's place, the one check every reader of a tab's reported
/// directory goes through (`place::place_of`). A reported directory is untrusted (ADR 0008), so a network path, a
/// look-alike of a WSL share among them, and a relative one are no folder, and the note looks for no `.git` above them.
/// A gone directory falls back to the tab's launch folder, as the side pane's does. The note has a time budget, so a
/// WSL tab's distros are the ones WSL last named (`place::remembered_place_of`): it never waits for `wsl.exe`.
/// Blocking: it reads the disk.
fn note_folder(st: &AppState, tab: &str) -> Option<std::path::PathBuf> {
    let row = super::files::row_of(st, tab)?;
    super::place::remembered_place_of(st, &row)
        .dir()
        .map(std::path::Path::to_path_buf)
}

/// The own agent whose conversation `agent`'s event from `tab` is (#526, the owner's comment of 2026-12-11 on #440): the
/// one StackADE launched the tab as, while it runs in front and its program's hooks are `agent`'s
/// (`Registry::own_agent_hooks`, as a permission request is judged), named as `agents.json` names it now. None for any
/// other tab, and for `agent`'s session `session` when it runs below the one the tab follows (the own agent's Bash tool
/// running `claude -p`, #478: `Registry::runs_below`), which is no conversation of the own agent's. Read from the launch,
/// never from the body but for the session's id.
fn own_agent_of(
    st: &AppState,
    agent: &str,
    tab: &str,
    session: Option<&str>,
) -> Option<stackade_protocol::history::OwnAgentRef> {
    if st.registry().own_agent_hooks(tab).as_deref() != Some(agent) || st.registry().runs_below(tab, agent, session) {
        return None;
    }
    let id = st.registry().row(tab)?.agent?;
    let name = super::sessions::own_agent_name(&st.agents(), &id)?;
    Some(stackade_protocol::history::OwnAgentRef { id, name })
}

/// The WSL distro the paths of a call from `tab` about `agent`'s session `session` are recorded under: the one the process
/// it came from started in (`AppState::tab_distros`, #547), whatever its profile or the default distro became since.
/// `generation` is as `record_history_of` says. Where that can't be told, the default distro StackADE remembers, which may
/// ask `wsl.exe`. A call that names no process StackADE started in the tab is taken for the distro its profile gives now
/// (`wsl_distro_of`), which is right only when the profile names one that every process of the tab ran in. Any other is a
/// guess, kept with the conversation before its directory is recorded: it gets no copied line and no console while that is
/// on the guessed distro's share (`outside::guessed`). None for a tab of any other profile.
fn distro_of_call(
    st: &AppState,
    agent: &str,
    session: Option<&str>,
    tab: &str,
    generation: Option<Option<u64>>,
) -> Option<String> {
    let conversation = session
        .filter(|id| crate::history::valid_session_id(id))
        .map(|id| crate::outside::ConversationKey::by_id(agent, id));
    // Antigravity reports no directory, so a conversation with none recorded gets the tab's (`History::note_event_as`),
    // which may be one a Resume started it in by a guess.
    let recorded = |id: &str| matches!(st.history().get(agent, id), Ok(Some(meta)) if !meta.cwd.is_empty());
    if agent == "antigravity"
        && let Some(conversation) = &conversation
        && !session.is_some_and(recorded)
        && let Some(row) = st.registry().row(tab)
        && let Some(share) = super::outside::guessed_start(st, &row)
    {
        st.tab_distros().guess(conversation, &share);
    }
    let ran_in = match generation {
        // One that can't be read is no process's.
        Some(None) => RanIn::NoProcess,
        sent => (st.tab_distros()).reported(tab, sent.flatten(), conversation.as_ref()),
    };
    let (distro, known) = match ran_in {
        RanIn::Distro(distro) => return Some(distro),
        RanIn::Unknown => ((st.0.default_distro)(), false),
        RanIn::NoProcess => {
            let profile = st.wsl_profile(tab)?;
            let named = crate::wsl::distro_of_argv(&profile.command);
            let known = named.is_some_and(|named| st.tab_distros().all_ran_in(tab, &named));
            (st.wsl_distro_of(&profile), known)
        }
    };
    if !known && let (Some(conversation), Some(distro)) = (&conversation, &distro) {
        st.tab_distros().guess(conversation, distro);
    }
    distro
}

/// Notes the event in the history. The index update is short, so it is awaited; the copy it may ask for
/// runs on its own and the response does not wait for it. `generation` is what the bridge sent (#423), None when it sent
/// none (an older bridge, taken as the current process's), `Some(None)` when it can't be read, which is no process's:
/// only the tab's current process speaks for the own agent it was launched as.
async fn record_history_of(
    st: &AppState,
    agent: &str,
    tab: &str,
    body: &serde_json::Value,
    at_ms: u64,
    generation: Option<Option<u64>>,
) {
    let history = st.history();
    let current = generation.is_none_or(|g| g.is_some_and(|g| st.registry().is_current(tab, g)));
    let own = current
        .then(|| own_agent_of(st, agent, tab, session_of(agent, body)))
        .flatten();
    // One that runs below the one in front of the tab isn't what the tab resumes (#689).
    let below = current && st.registry().runs_below(tab, agent, session_of(agent, body));
    let (agent, tab, body) = (agent.to_string(), tab.to_string(), body.clone());
    let (noter, asker) = (history.clone(), st.clone());
    // A WSL tab's agent reports Linux paths: the note reads them under the distro the call's process runs in (where that
    // isn't known, the first lookup of a profile without `-d` runs `wsl.exe`, so it sits in the blocking task).
    let meta = tokio::task::spawn_blocking(move || {
        let distro = distro_of_call(&asker, &agent, session_of(&agent, &body), &tab, generation);
        noter.note_event_as(&agent, &tab, &body, at_ms, distro.as_deref(), own.as_ref(), below)
    })
    .await
    .unwrap_or(None);
    if let Some(meta) = meta {
        schedule_copy(history, meta);
    }
}

/// Folds what an agent (Claude Code, Codex or Antigravity) reported into the tab's live status. A permission
/// request counts as an event (it folds to Needs permission). With a version older than the recorded ones, a pre-release
/// or one that can't be read, or with the switch off, the row gets a note saying why and keeps no status; so it does from
/// the first event of a newer version that lacks a field its fold needs (#690). Claude Code and Antigravity send a status
/// line.
#[cfg(test)]
async fn fold_live(st: &AppState, agent: &str, role: HookRole, tab: &str, body: &serde_json::Value, at_ms: u64) {
    fold_live_with(st, agent, role, tab.into(), body, at_ms, TurnEnd::default()).await;
}

/// `fold_live`, for the call of the tab's process `by` names. `end`: what `Registry::turn_end` said of it.
async fn fold_live_with(
    st: &AppState,
    agent: &str,
    role: HookRole,
    by: Reporter<'_>,
    body: &serde_json::Value,
    at_ms: u64,
    end: TurnEnd,
) {
    let tab = by.tab_id;
    if !matches!(role, HookRole::Event | HookRole::Permission | HookRole::Statusline)
        || (role == HookRole::Statusline && !matches!(agent, "claude" | "antigravity"))
        // An open row whose foreground harness sent it, or the shell panel's shell: its turns count before it is on the
        // list (`Registry::folds_live`).
        || !st.registry().folds_live(by)
    {
        return;
    }
    type VersionGate = fn(Option<&str>) -> Gate;
    let (name, gate, needed): (&str, VersionGate, NeededFields) = match agent {
        "claude" => (
            "Claude Code",
            crate::agents::claude::version_gate,
            crate::agents::claude::status::NEEDED,
        ),
        "codex" => ("Codex", codex::version_gate, codex::status::NEEDED),
        "antigravity" => ("Antigravity", antigravity::version_gate, antigravity::status::NEEDED),
        _ => return,
    };
    let off = st.0.settings.lock().unwrap().status_off.iter().any(|a| a == agent);
    if off {
        st.registry()
            .set_status_off(by, format!("Live status is off for {name}"));
        return;
    }
    // A Claude Code MCP tool's server is named as configured: its files are read in the same blocking call, before the
    // registry's lock, so the fold waits on no other call and holds no other lock. The `cwd` is checked as text here, and
    // `McpNames::name` walks its links with the file guard before it reads or stamps a file in it (#502, ADR 0008).
    let mcp = (agent == "claude")
        .then(|| crate::agents::claude::status::mcp_tool_of(body))
        .flatten()
        .map(|tool| {
            let project = body
                .get("cwd")
                .and_then(serde_json::Value::as_str)
                .filter(|path| !super::files::refused(path))
                .map(std::path::PathBuf::from)
                .filter(|path| path.is_absolute());
            (tool.to_string(), project)
        });
    // A cold cache runs `<agent> --version` (inside the distro for a WSL tab, whose agent is not the Windows one): keep
    // that, and the distro lookup, off the async workers.
    let (asker, tab_id) = (st.clone(), tab.to_string());
    let which = agent.to_string();
    let (version, distro, server) = tokio::task::spawn_blocking(move || match asker.wsl_distro_of_tab(&tab_id) {
        // A WSL tab's Claude Code reads its servers inside the distro, which StackADE doesn't: its MCP tools use a tool.
        Some(distro) => (asker.agent_version_in(&distro, &which), Some(distro), None),
        None => {
            let server = mcp.and_then(|(tool, project)| {
                let roots = super::instructions::windows_roots(&asker)?;
                asker.0.mcp_names.name(&roots, project.as_deref(), &tool)
            });
            // A launched own agent's own program (a preset that runs a Codex of its own), else the harness sessions run.
            let exe = asker
                .registry()
                .own_agent_program(&tab_id, &which)
                .or_else(|| asker.agent_exe_of(&which));
            (asker.agent_version(&which, exe.as_deref()), None, server)
        }
    })
    .await
    .unwrap_or((None, None, None));
    // The person's message to the session itself: a subagent's first model call is none, though Antigravity's looks like one.
    let message = starts_prompt(agent, body) && body.get("agent_id").is_none() && own_root(body);
    // From here every write names the process the call came from (`Reporter`): a Restart may have come during the wait
    // above, and a call of the process it replaced then writes nothing to the new one's row (#423).
    match gate(version.as_deref()) {
        Gate::Unknown(_) if version.is_none() && distro.is_some() => st.registry().set_status_note(
            by,
            Some(format!("Can't read {name}'s version in {}", distro.unwrap_or_default())),
        ),
        Gate::Unknown(note) => st.registry().set_status_note(by, Some(note)),
        // This version's event lacks a field its fold needs (#690): the process shows no status from here on, and this
        // event is not folded. Asked of each such event, since a mark taken off wrongly comes back with the next one
        // (`registry::unreadable`); a false answer means the row takes no status from this call, so nothing is left to do.
        //
        // A status line is not checked, for either harness that sends one: it says neither Working nor Done, and a
        // number or a model it leaves out is unknown on the row, never wrong. The one thing Antigravity's says of the
        // turn, that its own prompt waits, is a flag that is absent whenever none does.
        Gate::Newer(note) if role != HookRole::Statusline && !readable(needed, body) => {
            st.registry().set_unreadable(by, &note);
        }
        Gate::Known | Gate::Newer(_) if agent == "codex" => {
            // No Done hold, subagent count or stuck check: those follow Claude Code's events.
            st.registry()
                .update_live_event(by, body, message, |prev| codex::status::fold_event(prev, body, at_ms));
            if let Some(mode) = codex::status::mode_of(body) {
                st.registry().set_live_mode(by, agent, mode);
            }
            st.registry().set_status_note(by, None);
        }
        Gate::Known | Gate::Newer(_) if agent == "antigravity" => {
            if role == HookRole::Statusline {
                st.registry().note_review(by, body);
                st.registry()
                    .update_live_prompt(by, antigravity::status::confirmation_pending(body), |prev| {
                        Some(antigravity::status::fold_statusline(prev, body, at_ms))
                    });
            } else {
                // Any hook event means agy went on: its own prompt, if one was showing, is answered.
                st.registry().agent_prompt(by, false);
                st.registry().end_before(by, body);
                st.registry().update_live_event(by, body, message, |prev| {
                    antigravity::status::fold_event_with(prev, body, end, at_ms)
                });
                // Held until its report says how the turn ended (`registry::reported_end`), and no longer than this.
                if is_stop(body)
                    && let Some(held_ms) = st.registry().held_end(by)
                {
                    settle_later(st, by, Some(held_ms));
                }
            }
            st.registry().set_status_note(by, None);
        }
        Gate::Known | Gate::Newer(_) => {
            if role == HookRole::Statusline {
                // Read settings off the async workers and before taking the registry lock.
                let paths =
                    st.0.claude_compact_paths
                        .clone()
                        .or_else(|| super::files::home_dir().map(|home| (home, compact::managed_settings_paths())));
                let settings_body = body.clone();
                let window = tokio::task::spawn_blocking(move || {
                    let (home, managed) = paths?;
                    let project = settings_body
                        .pointer("/workspace/project_dir")
                        .and_then(serde_json::Value::as_str)
                        .or_else(|| settings_body.get("cwd").and_then(serde_json::Value::as_str))
                        .filter(|path| !super::files::refused(path))
                        .map(std::path::Path::new)
                        .filter(|path| path.is_absolute());
                    let files = compact::read_settings(&home, project, &managed);
                    let model = settings_body.pointer("/model/id").and_then(serde_json::Value::as_str);
                    compact::compact_window(model, &files)
                })
                .await
                .unwrap_or(None);
                st.registry()
                    .update_live(by, |prev| Some(fold_statusline_with_window(prev, body, at_ms, window)));
            } else {
                // A Stop that would read Done is held for `done_settle`: a turn that resumes within it
                // (the next event cancels the hold) never shows Done.
                let mut done = None;
                st.registry().update_live_event(by, body, message, |prev| {
                    match fold_event_with(prev, body, at_ms, server.as_deref()) {
                        Some(next) if is_stop(body) && next.state == LiveState::Done => {
                            let woken = end.woken;
                            done = Some(LiveStatus { woken, ..next });
                            None
                        }
                        other => other,
                    }
                });
                st.registry()
                    .stuck_event(by, crate::agents::claude::stuck::stuck_signal(body), at_ms);
                st.registry().update_subagents(by, body);
                // Cancels a hold from an earlier event, so it runs before this Stop's own.
                st.registry().follow_subagent_wait(by, body);
                if let Some(done) = done {
                    if st.registry().hold_done(by, done.clone()) {
                        settle_later(st, by, None);
                    } else {
                        // Not a row that holds (another agent's): show it at once, as before.
                        st.registry().update_live_event(by, body, false, |_| Some(done));
                    }
                }
                end_wait_later(st, by);
                if let Some(mode) = mode_of(body) {
                    st.registry().set_live_mode(by, agent, mode);
                }
            }
            st.registry().set_status_note(by, None);
        }
    }
}

/// Where the row of `by`'s tab waits for subagents and the last one has ended, ends that wait once `subagent_wait` has
/// passed with nothing after it (`Registry::settle_subagent_wait`).
pub(super) fn end_wait_later(st: &AppState, by: Reporter<'_>) {
    let Some(timed) = st.registry().time_subagent_wait(by) else {
        return;
    };
    let st = st.clone();
    let tab = by.tab_id.to_string();
    // As the Done's timer: only the wait of the process that armed it.
    let generation = by.generation;
    tokio::spawn(async move {
        tokio::time::sleep(st.subagent_wait()).await;
        let by = Reporter {
            tab_id: &tab,
            generation,
            agent: None,
            session: None,
        };
        st.registry().settle_subagent_wait(by, timed);
    });
}

/// Shows the Done held in `by`'s tab once `done_settle` has passed, if it is still held. `held_ms`: only the one of that
/// time (`Registry::settle_end`).
fn settle_later(st: &AppState, by: Reporter<'_>, held_ms: Option<u64>) {
    let st = st.clone();
    let tab = by.tab_id.to_string();
    // The timer names the process that held the Done, so it never settles a later one's (#423).
    let generation = by.generation;
    tokio::spawn(async move {
        tokio::time::sleep(st.done_settle()).await;
        let by = Reporter {
            tab_id: &tab,
            generation,
            agent: None,
            session: None,
        };
        match held_ms {
            Some(held_ms) => st.registry().settle_end(by, held_ms),
            None => st.registry().settle_done(by),
        }
    });
}

/// Whether the body is the main turn's Stop.
fn is_stop(body: &serde_json::Value) -> bool {
    body.get("hook_event_name").and_then(serde_json::Value::as_str) == Some("Stop")
}

#[derive(Deserialize)]
pub struct EventsQuery {
    tab: Option<String>,
}

/// The kept events, oldest first: a tab's, or the untabbed ones without `?tab=`.
pub async fn events(State(st): State<AppState>, Query(q): Query<EventsQuery>) -> Json<Vec<HookEventRecord>> {
    Json(st.hook_log().recent(q.tab.as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use stackade_protocol::api::{SessionMode, Stuck, StuckReason};
    use std::time::Duration;

    /// The steps `note_with` ran, by name, with a project whose references are `doc`.
    fn note_steps(any_on: bool, doc: crate::references::RefDoc) -> (Vec<&'static str>, bool) {
        let ran = std::cell::RefCell::new(Vec::new());
        let step = |name: &'static str| ran.borrow_mut().push(name);
        let note = note_with(&NoteSteps {
            any_on: &|| {
                step("any_on");
                any_on
            },
            folder: &|| {
                step("folder");
                Some(std::path::PathBuf::from("/p"))
            },
            project: &|_| {
                step("project");
                std::path::PathBuf::from("/p")
            },
            load: &|_| {
                step("load");
                Some(doc.clone())
            },
            checkout: &|_| {
                step("checkout");
                std::path::PathBuf::from("/p")
            },
            resolve: &|_, _| {
                step("resolve");
                Some(stackade_protocol::api::ReferenceNote {
                    names: vec!["a".into()],
                    note: "References: 'a' = /p/a.".into(),
                })
            },
        });
        (ran.into_inner(), note.is_some())
    }

    fn refs(enabled: bool, aliases: usize) -> crate::references::RefDoc {
        crate::references::RefDoc {
            root: "/p".into(),
            enabled,
            aliases: (0..aliases)
                .map(|i| stackade_protocol::api::Alias {
                    name: format!("a{i}"),
                    path: "a".into(),
                })
                .collect(),
        }
    }

    // #504: with references off in every project, a prompt reads nothing under its folder: not its place, its project
    // or its checkout. Only the StackADE home is asked.
    #[test]
    fn a_prompt_with_references_off_everywhere_reads_no_folder() {
        assert_eq!(note_steps(false, refs(true, 1)), (vec!["any_on"], false));
    }

    // #504: with this project's references off (or none saved), its checkout is never looked for.
    #[test]
    fn a_prompt_in_a_project_with_references_off_never_looks_for_its_checkout() {
        for doc in [refs(false, 1), refs(true, 0)] {
            assert_eq!(
                note_steps(true, doc),
                (vec!["any_on", "folder", "project", "load"], false)
            );
        }
        assert_eq!(
            note_steps(true, refs(true, 1)),
            (vec!["any_on", "folder", "project", "load", "checkout", "resolve"], true)
        );
    }

    fn note() -> stackade_protocol::api::ReferenceNote {
        stackade_protocol::api::ReferenceNote {
            names: vec!["login button".into()],
            note: "References: 'login button' = /x/login.rs.".into(),
        }
    }

    #[test]
    fn a_note_inside_the_budget_is_kept_and_a_late_one_is_dropped() {
        let b = CONTEXT_BUDGET;
        assert_eq!(b, Duration::from_millis(350));
        assert_eq!(note_in_budget(Some(note()), Duration::from_millis(10), b), Some(note()));
        assert_eq!(note_in_budget(Some(note()), b, b), Some(note()));
        // The bridge has given up by then and printed nothing: the chip must not claim a note the agent never got.
        assert_eq!(note_in_budget(Some(note()), b + Duration::from_millis(1), b), None);
        assert_eq!(note_in_budget(Some(note()), Duration::from_millis(500), b), None);
        assert_eq!(note_in_budget(None, Duration::from_millis(1), b), None);
        // A longer budget, as the integration tests set, keeps a note a default budget would drop.
        assert_eq!(
            note_in_budget(Some(note()), Duration::from_millis(500), Duration::from_secs(30)),
            Some(note())
        );
    }

    // Review of #460: the row named an MCP tool's server by the tool name's middle ("Using plugin_gh_github",
    // "Using claude_ai_Gmail", "Using My_Server"). It names the server as configured, or none when it isn't found.
    #[tokio::test]
    async fn an_mcp_tool_names_its_server_as_configured_or_uses_a_tool() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("user");
        let cache = dir.path().join("plugcache");
        let put = |path: &std::path::Path, value: serde_json::Value| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, value.to_string()).unwrap();
        };
        put(
            &user.join(".claude.json"),
            json!({"mcpServers": {"My Server": {"command": "x"}}}),
        );
        put(
            &user.join(".claude").join("settings.json"),
            json!({"enabledPlugins": {"gh@mk": true}}),
        );
        put(
            &user.join(".claude").join("plugins").join("installed_plugins.json"),
            json!({"plugins": {"gh@mk": [{"installPath": cache.to_string_lossy()}]}}),
        );
        put(
            &cache.join(".mcp.json"),
            json!({"mcpServers": {"github": {"command": "p"}}}),
        );
        // The project is a folder of the test's own, so no lookup reads a real one.
        let work = dir.path().join("work");
        put(
            &work.join(".mcp.json"),
            json!({"mcpServers": {"proj docs": {"command": "d"}}}),
        );
        let cwd = work.to_string_lossy().into_owned();
        let st = AppState::new("test-token".into(), 5555, vec![], dir.path().join("home"), vec![])
            .with_claude_version(Some("2.1.302".into()))
            .with_ext_home(user.clone());
        st.registry().reserve(
            "a",
            crate::registry::Relaunch {
                elevated: false,
                profile_id: "test".into(),
                agent: Some("claude".into()),
                cwd: cwd.clone(),
                mode: None,
                name: "A".into(),
                preset: None,
            },
        );
        let phrase = |st: &AppState| {
            st.registry().snapshot().sessions[0]
                .live
                .as_ref()
                .map(|l| l.phrase.clone())
        };
        for (event, tool, want) in [
            ("PreToolUse", "mcp__plugin_gh_github__create_issue", "Using github"),
            ("PreToolUse", "mcp__My_Server__search", "Using My Server"),
            ("PreToolUse", "mcp__proj_docs__search", "Using proj docs"),
            ("PreToolUse", "mcp__claude_ai_Gmail__search", "Using a Tool"),
            (
                "PermissionRequest",
                "mcp__plugin_gh_github__create_issue",
                "Wants to Use github",
            ),
            (
                "PermissionRequest",
                "mcp__claude_ai_Gmail__search",
                "Wants to Use a Tool",
            ),
        ] {
            let body = json!({"hook_event_name": event, "tool_name": tool, "tool_input": {}, "cwd": cwd});
            let role = if event == "PermissionRequest" {
                HookRole::Permission
            } else {
                HookRole::Event
            };
            fold_live(&st, "claude", role, "a", &body, 10).await;
            assert_eq!(phrase(&st).as_deref(), Some(want), "{event} {tool}");
        }
    }

    /// A Claude Code tab "a" on `profile`, whose user servers are `servers` (the `mcpServers` and `projects` of
    /// `~/.claude.json`), and the phrase after one `PreToolUse` of `tool` from `cwd`.
    async fn mcp_phrase(
        profiles: Vec<stackade_protocol::api::Profile>,
        profile_id: &str,
        claude_json: serde_json::Value,
        tool: &str,
        cwd: &str,
    ) -> Option<String> {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("user");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(user.join(".claude.json"), claude_json.to_string()).unwrap();
        let st = AppState::new("test-token".into(), 5555, vec![], dir.path().join("home"), profiles)
            .with_claude_version(Some("2.1.302".into()))
            .with_wsl_version(Some("2.1.302".into()))
            .with_ext_home(user);
        st.registry().reserve(
            "a",
            crate::registry::Relaunch {
                elevated: false,
                profile_id: profile_id.into(),
                agent: Some("claude".into()),
                cwd: dir.path().to_string_lossy().into_owned(),
                mode: None,
                name: "A".into(),
                preset: None,
            },
        );
        let body = json!({"hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": {}, "cwd": cwd});
        fold_live(&st, "claude", HookRole::Event, "a", &body, 10).await;
        st.registry().snapshot().sessions[0]
            .live
            .as_ref()
            .map(|l| l.phrase.clone())
    }

    // Review of #460: a UNC `cwd` never reaches the file system (`files::refused`), so the project's servers aren't
    // looked for there: its MCP tools use a tool, even when `~/.claude.json` names a server for that share.
    #[tokio::test]
    async fn an_mcp_tool_called_from_a_unc_folder_uses_a_tool() {
        let claude_json = json!({"projects": {"//192.0.2.1/share": {"mcpServers": {"share docs": {"command": "x"}}}}});
        let phrase = mcp_phrase(
            vec![],
            "test",
            claude_json,
            "mcp__share_docs__search",
            r"\\192.0.2.1\share",
        )
        .await;
        assert_eq!(phrase.as_deref(), Some("Using a Tool"));
    }

    // Review of #460: a WSL tab's Claude Code reads its servers inside the distro, which StackADE doesn't, so the
    // Windows servers aren't looked up for it: its MCP tools use a tool, even one a Windows server shares a name with.
    #[tokio::test]
    async fn an_mcp_tool_in_a_wsl_tab_uses_a_tool() {
        let profile = stackade_protocol::api::Profile {
            id: "wsl-ubuntu".into(),
            name: "Ubuntu".into(),
            command: vec!["wsl.exe".into(), "-d".into(), "Ubuntu".into()],
            family: stackade_protocol::api::ShellFamily::Wsl,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        };
        let claude_json = json!({"mcpServers": {"win docs": {"command": "x"}}});
        let phrase = mcp_phrase(
            vec![profile],
            "wsl-ubuntu",
            claude_json,
            "mcp__win_docs__search",
            "/home/me/work",
        )
        .await;
        assert_eq!(phrase.as_deref(), Some("Using a Tool"));
    }

    #[tokio::test]
    async fn stuck_statusline_neither_resets_repeats_nor_counts_as_progress() {
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new("test-token".into(), 5555, vec![], home.path().into(), vec![])
            .with_claude_version(Some("2.1.302".into()))
            .with_claude_compact_paths(home.path().join("user"), vec![]);
        st.registry().reserve(
            "a",
            crate::registry::Relaunch {
                elevated: false,
                profile_id: "test".into(),
                agent: Some("claude".into()),
                cwd: "C:/work".into(),
                mode: None,
                name: "A".into(),
                preset: None,
            },
        );
        let call = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": "pwd"}});
        for ms in 1..=9 {
            fold_live(&st, "claude", HookRole::Event, "a", &call, ms * 10).await;
            fold_live(
                &st,
                "claude",
                HookRole::Event,
                "a",
                &json!({"hook_event_name": "PostToolUse"}),
                ms * 10 + 1,
            )
            .await;
            fold_live(
                &st,
                "claude",
                HookRole::Event,
                "a",
                &json!({"hook_event_name": "Notification", "notification_type": "other"}),
                ms * 10 + 2,
            )
            .await;
            fold_live(
                &st,
                "claude",
                HookRole::Statusline,
                "a",
                &json!({"model": {"id": "test"}}),
                ms * 10 + 3,
            )
            .await;
        }
        assert_eq!(
            st.registry().snapshot().sessions[0].stuck,
            Some(Stuck {
                reason: StuckReason::Repeat,
                since_ms: 90
            })
        );
        fold_live(
            &st,
            "claude",
            HookRole::Event,
            "a",
            &json!({"hook_event_name": "UserPromptSubmit"}),
            100,
        )
        .await;
        fold_live(&st, "claude", HookRole::Statusline, "a", &json!({}), 600_099).await;
        st.registry().check_stuck(600_100, 600_000);
        assert_eq!(
            st.registry().snapshot().sessions[0].stuck,
            Some(Stuck {
                reason: StuckReason::Quiet,
                since_ms: 600_100
            })
        );
    }

    /// A StackADE home with one project (a `.git` folder and `src/login.rs`) whose references are on, and a state
    /// with an open Claude Code tab "a" in it.
    struct WithAReference {
        _dir: tempfile::TempDir,
        st: AppState,
        file: std::path::PathBuf,
    }

    fn with_a_reference(budget: Duration) -> WithAReference {
        let dir = tempfile::tempdir().unwrap();
        let repo = crate::projects::canonical(dir.path()).join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src").join("login.rs"), "fn login() {}").unwrap();
        let home = dir.path().join("home");
        let st = AppState::new("test-token".into(), 5555, vec![], home, vec![])
            .with_claude_version(Some("2.1.302".into()))
            .with_claude_compact_paths(dir.path().join("user"), vec![])
            .with_context_budget(budget);
        crate::references::save(
            st.home(),
            &stackade_protocol::api::ReferencesUpdate {
                root: repo.to_string_lossy().into_owned(),
                enabled: true,
                aliases: vec![stackade_protocol::api::Alias {
                    name: "login button".into(),
                    path: "src/login.rs".into(),
                }],
            },
        )
        .unwrap();
        st.registry().reserve(
            "a",
            crate::registry::Relaunch {
                elevated: false,
                profile_id: "test".into(),
                agent: Some("claude".into()),
                cwd: repo.to_string_lossy().into_owned(),
                mode: None,
                name: "A".into(),
                preset: None,
            },
        );
        let file = repo.join("src").join("login.rs");
        WithAReference { _dir: dir, st, file }
    }

    /// Posts a prompt of tab "a" and returns the answer's status and body text.
    async fn prompt(st: &AppState, text: &str) -> (StatusCode, String) {
        prompt_from(st, text, None).await
    }

    /// `prompt`, from a harness that says it works in `cwd`.
    async fn prompt_from(st: &AppState, text: &str, cwd: Option<&std::path::Path>) -> (StatusCode, String) {
        use tower::ServiceExt;
        let mut body = json!({"hook_event_name": "UserPromptSubmit", "prompt": text});
        if let Some(cwd) = cwd {
            body["cwd"] = cwd.to_string_lossy().into_owned().into();
        }
        let request = axum::http::Request::builder()
            .method("POST")
            .uri("/v1/hook")
            .header(axum::http::header::HOST, "127.0.0.1:5555")
            .header(axum::http::header::AUTHORIZATION, "Bearer test-token")
            .header("x-stackade-role", "event")
            .header("x-stackade-agent", "claude")
            .header("x-stackade-tab", "a")
            .header("x-stackade-version", "0.0.0")
            .body(axum::body::Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap();
        let res = crate::server::router(st.clone()).oneshot(request).await.unwrap();
        let code = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (code, String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Posts a prompt of Claude Code's session `session` in tab "a" and returns the answer's status.
    async fn prompt_of(st: &AppState, session: &str, text: &str) -> StatusCode {
        use tower::ServiceExt;
        let body = json!({"hook_event_name": "UserPromptSubmit", "session_id": session, "prompt": text});
        let request = axum::http::Request::builder()
            .method("POST")
            .uri("/v1/hook")
            .header(axum::http::header::HOST, "127.0.0.1:5555")
            .header(axum::http::header::AUTHORIZATION, "Bearer test-token")
            .header("x-stackade-role", "event")
            .header("x-stackade-agent", "claude")
            .header("x-stackade-tab", "a")
            .header("x-stackade-version", "0.0.0")
            .body(axum::body::Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap();
        crate::server::router(st.clone())
            .oneshot(request)
            .await
            .unwrap()
            .status()
    }

    /// #478, the owner's ruling 6: the note chip on the row is the prompt of the session that drives it. A prompt of a
    /// second session of the harness (the `claude -p` its Bash tool runs) neither sets nor clears it.
    #[tokio::test]
    async fn a_second_sessions_prompt_leaves_the_rows_note_chip() {
        let c = with_a_reference(Duration::from_secs(30));
        let chip = || c.st.registry().snapshot().sessions[0].references.clone();
        assert_eq!(prompt_of(&c.st, "front", "fix the login button").await, StatusCode::OK);
        let set = chip();
        assert!(set.is_some(), "the front session's prompt sets it");
        prompt_of(&c.st, "inner", "list the files").await;
        assert_eq!(chip(), set, "a second session's prompt that names nothing");
        prompt_of(&c.st, "front", "list the files").await;
        assert_eq!(chip(), None, "the front session's next prompt");
    }

    fn expected_answer(file: &std::path::Path) -> serde_json::Value {
        let note = format!("References: 'login button' = {}.", file.display());
        json!({"hookSpecificOutput": {"hookEventName": "UserPromptSubmit", "additionalContext": note}})
    }

    /// #571: a prompt with a reference gets its note, and StackADE keeps no list of the references a person uses: the
    /// project's folder in the StackADE home holds what it held before.
    #[tokio::test]
    async fn a_prompt_with_a_reference_gets_its_note_and_writes_no_counter() {
        let c = with_a_reference(Duration::from_secs(30));
        let files = || {
            let mut names: Vec<_> = std::fs::read_dir(c.st.home().join("projects"))
                .unwrap()
                .flat_map(|project| std::fs::read_dir(project.unwrap().path()).unwrap())
                .map(|entry| entry.unwrap().path())
                .collect();
            names.sort();
            names
        };
        let before = files();
        assert_eq!(before.len(), 1, "the project's references alone: {before:?}");
        let (code, text) = prompt(&c.st, "fix the login button").await;
        assert_eq!(code, StatusCode::OK, "{text}");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&text).unwrap(),
            expected_answer(&c.file)
        );
        // A count was written off the answer's path, so one would come a little after it.
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(files(), before);
    }

    /// The note reads the project the harness works in now, as its own report says, not the one its tab opened in: a
    /// harness in another checkout (a worktree, or `cd ..\B; claude` in the tab's shell) gets that checkout's aliases, with
    /// its paths.
    #[tokio::test]
    async fn the_note_follows_the_directory_the_harness_reports() {
        let c = with_a_reference(Duration::from_secs(30));
        let other = crate::projects::canonical(c._dir.path()).join("other");
        std::fs::create_dir_all(other.join(".git")).unwrap();
        std::fs::create_dir_all(other.join("src")).unwrap();
        std::fs::write(other.join("src").join("login.rs"), "fn login() {}").unwrap();
        crate::references::save(
            c.st.home(),
            &stackade_protocol::api::ReferencesUpdate {
                root: other.to_string_lossy().into_owned(),
                enabled: true,
                aliases: vec![stackade_protocol::api::Alias {
                    name: "login button".into(),
                    path: "src/login.rs".into(),
                }],
            },
        )
        .unwrap();
        let (code, text) = prompt_from(&c.st, "fix the login button", Some(&other)).await;
        assert_eq!(code, StatusCode::OK, "{text}");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&text).unwrap(),
            expected_answer(&other.join("src").join("login.rs"))
        );
    }

    /// #553: a WSL tab whose distro can't be told, while StackADE remembers no default, gets the note of its checkout on a
    /// drive, with the paths a program in any distro opens, never their Windows spelling.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_wsl_tabs_note_names_a_path_on_a_drive_as_linux_does_whatever_its_distro() {
        let mut c = with_a_reference(Duration::from_secs(30));
        c.st = c.st.with_default_distro(|| None);
        c.st.0.profiles.lock().unwrap().profiles = vec![stackade_protocol::api::Profile {
            id: "test".into(),
            name: "WSL".into(),
            command: vec!["wsl.exe".into()],
            family: stackade_protocol::api::ShellFamily::Wsl,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        }];
        let linux = |path: &std::path::Path| {
            let text = path.to_string_lossy().replace('\\', "/");
            let (drive, rest) = text.split_once(":/").unwrap();
            format!("/mnt/{}/{rest}", drive.to_ascii_lowercase())
        };
        let repo = linux(c.file.parent().unwrap().parent().unwrap());
        c.st.registry().report_harness(
            "a",
            HarnessReport::Running {
                agent: "claude",
                session_id: Some("s1"),
                dir: Some(&repo),
            },
        );
        assert_eq!(row_of(&c.st).current_dir, Some(repo));
        let note = references_for(&c.st, "a", Some("fix the login button".into()))
            .await
            .expect("a note");
        assert_eq!(note.note, format!("References: 'login button' = {}.", linux(&c.file)));
    }

    /// A reported directory is untrusted (ADR 0008): the note never reads a network share, a look-alike of a WSL one
    /// included, nor a relative path, which would resolve against StackADE's own folder. The harness's own checkout is
    /// read as before.
    #[tokio::test]
    async fn the_note_reads_no_network_or_relative_directory_a_harness_reports() {
        let c = with_a_reference(Duration::from_secs(30));
        let report = |dir: &str| {
            c.st.registry().report_harness(
                "a",
                HarnessReport::Running {
                    agent: "claude",
                    session_id: Some("s1"),
                    dir: Some(dir),
                },
            );
            note_folder(&c.st, "a")
        };
        for refused in [
            r"\\wsl.localhost.evil\Ubuntu\x",
            r"\\host\share\x",
            "rel",
            r"rel\deeper",
        ] {
            assert_eq!(report(refused), None, "{refused}");
        }
        let repo = c.file.parent().unwrap().parent().unwrap().to_path_buf();
        assert_eq!(report(&repo.to_string_lossy()), Some(repo));
    }

    /// When the directory the harness reports is gone (a deleted worktree), the note reads the tab's launch folder, as the
    /// side pane does, the owner ruled on #408: the prompt still gets that checkout's aliases.
    #[tokio::test]
    async fn a_gone_directory_gives_the_note_the_tabs_launch_folder() {
        let c = with_a_reference(Duration::from_secs(30));
        let repo = c.file.parent().unwrap().parent().unwrap().to_path_buf();
        let gone = repo.join("gone");
        let (code, text) = prompt_from(&c.st, "fix the login button", Some(&gone)).await;
        assert_eq!(row_of(&c.st).current_dir, Some(gone.to_string_lossy().into_owned()));
        assert_eq!(note_folder(&c.st, "a"), Some(repo));
        assert_eq!(code, StatusCode::OK, "{text}");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&text).unwrap(),
            expected_answer(&c.file)
        );
    }

    #[tokio::test]
    async fn a_note_with_no_time_left_is_dropped() {
        let c = with_a_reference(Duration::ZERO);
        let (code, text) = prompt(&c.st, "fix the login button").await;
        assert_eq!(code, StatusCode::NO_CONTENT, "{text}");
    }

    /// A state whose tab "a" was launched as `launched`, which has returned to its shell: a shell row with no harness in
    /// front, that takes no late word of the harness that left.
    fn returned_to_shell(home: &std::path::Path, launched: &str) -> AppState {
        let st = AppState::new("test-token".into(), 5555, vec![], home.into(), vec![])
            .with_claude_version(Some("2.1.302".into()))
            .with_codex_version(Some("0.163.0".into()))
            .with_agy_version(Some("1.4.7".into()))
            .with_claude_compact_paths(home.join("user"), vec![]);
        let generation = st.registry().reserve(
            "a",
            crate::registry::Relaunch {
                elevated: false,
                profile_id: "test".into(),
                agent: Some(launched.into()),
                cwd: "C:/work".into(),
                mode: None,
                name: "A".into(),
                preset: None,
            },
        );
        st.registry().set_harness_exited("a", generation);
        st
    }

    /// Posts `agent`'s hook event `body` from tab "a", from a bridge that sends no process generation.
    async fn event(st: &AppState, agent: &str, body: serde_json::Value) {
        event_from(st, agent, body, None).await;
    }

    /// Posts `agent`'s hook event `body` from tab "a", from the process `generation` names when it names one.
    async fn event_from(st: &AppState, agent: &str, body: serde_json::Value, generation: Option<&str>) {
        use tower::ServiceExt;
        let mut request = axum::http::Request::builder()
            .method("POST")
            .uri("/v1/hook")
            .header(axum::http::header::HOST, "127.0.0.1:5555")
            .header(axum::http::header::AUTHORIZATION, "Bearer test-token")
            .header("x-stackade-role", "event")
            .header("x-stackade-agent", agent)
            .header("x-stackade-tab", "a")
            .header("x-stackade-version", "0.0.0");
        if let Some(generation) = generation {
            request = request.header("x-stackade-generation", generation);
        }
        let request = request
            .body(axum::body::Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap();
        let res = crate::server::router(st.clone()).oneshot(request).await.unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
    }

    /// #423: a report names only the process it came from. After a Restart, a report the old process sent (its
    /// generation, or one that can't be read) names nothing, moves no directory and folds no status, in a WSL tab, where
    /// hooks name the harness, and in a tab the watcher reads. One from the new process, and one from a bridge that sends
    /// no generation (an older bridge), still do.
    #[tokio::test]
    async fn a_report_from_an_earlier_process_names_nothing_in_the_tabs_new_one() {
        let cases: [(&str, TabIn, &str); 2] = [
            ("a WSL tab", |home| wsl_tab(home, None, "2.1.302"), "/home/me/a"),
            ("a watched shell tab", windows_shell_tab, "C:/work/a"),
        ];
        for (case, tab, dir) in cases {
            let home = tempfile::tempdir().unwrap();
            let st = tab(home.path());
            let old = st.registry().generation("a").unwrap();
            let (_, new) = st.registry().begin_restart("a", None).unwrap();
            st.registry().process_started("a", new);
            shell_mark(&st, crate::pty::Mark::Executed);
            let report = |name: &str| json!({"hook_event_name": name, "session_id": "s1", "cwd": dir});
            for stale in [old.to_string(), "not-a-number".to_string()] {
                for name in ["SessionStart", "UserPromptSubmit"] {
                    event_from(&st, "claude", report(name), Some(&stale)).await;
                }
                let row = row_of(&st);
                assert_eq!(row.harness, None, "{case}, {stale}");
                assert_eq!(row.foreground, None, "{case}, {stale}");
                assert_eq!(row.live, None, "{case}, {stale}");
                assert_eq!(row.current_dir.as_deref(), Some("C:/work"), "{case}, {stale}");
            }
            event_from(&st, "claude", report("SessionStart"), Some(&new.to_string())).await;
            event_from(&st, "claude", report("UserPromptSubmit"), Some(&new.to_string())).await;
            let row = row_of(&st);
            assert_eq!(row.harness.as_deref(), Some("claude"), "{case}");
            assert_eq!(row.current_dir.as_deref(), Some(dir), "{case}");
            assert_eq!(row.live.map(|l| l.state), Some(LiveState::Working), "{case}");
        }
        // A bridge that sends no generation is taken as it is today.
        let home = tempfile::tempdir().unwrap();
        let st = wsl_tab(home.path(), None, "2.1.302");
        shell_mark(&st, crate::pty::Mark::Executed);
        event(
            &st,
            "claude",
            json!({"hook_event_name": "SessionStart", "session_id": "s1", "cwd": "/home/me/a"}),
        )
        .await;
        assert_eq!(row_of(&st).harness.as_deref(), Some("claude"));
    }

    /// #423: the status fold waits for the harness's version before it writes, so a Restart can come between the check
    /// that a call is the tab's current process's and the fold's writes. A call of the process the Restart replaced then
    /// writes nothing to the new process's row: no status, no held Done, no mode, no attention, no references chip, no
    /// harness or directory. Each harness, in a tab launched as it.
    #[tokio::test]
    async fn a_call_whose_process_a_restart_replaced_meanwhile_writes_nothing() {
        let note = || {
            Some(stackade_protocol::api::ReferenceNote {
                names: vec!["x".into()],
                note: "References: 'x' = /x.".into(),
            })
        };
        for agent in ["claude", "codex", "antigravity"] {
            let home = tempfile::tempdir().unwrap();
            let st = returned_to_shell(home.path(), agent);
            let (_, old) = st.registry().begin_restart("a", None).unwrap();
            st.registry().process_started("a", old);
            let (_, new) = st.registry().begin_restart("a", None).unwrap();
            st.registry().process_started("a", new);
            let before = row_of(&st);
            let body = |name: &str| {
                json!({
                    "hook_event_name": name, "session_id": "s1", "conversationId": "s1", "invocationNum": 0,
                    "cwd": "C:/work/old", "permission_mode": "plan", "last_assistant_message": "done",
                })
            };
            let process = |generation| Reporter {
                tab_id: "a",
                generation: Some(generation),
                agent: Some(agent),
                session: Some("s1"),
            };
            let by = process(old);
            for name in ["SessionStart", "UserPromptSubmit", "PreInvocation", "Stop"] {
                fold_live_with(&st, agent, HookRole::Event, by, &body(name), 10, TurnEnd::default()).await;
            }
            let line = json!({"session_id": "s1", "cwd": "C:/work/old", "tool_confirmation_pending": true});
            fold_live_with(&st, agent, HookRole::Statusline, by, &line, 20, TurnEnd::default()).await;
            st.registry().settle_done("a");
            let report = HarnessReport::Started {
                agent,
                session_id: Some("s1"),
                dir: Some("C:/work/old"),
                start: Start::Conversation,
            };
            assert!(!st.registry().report_harness(by, report), "{agent}");
            assert!(!st.registry().report_watched_harness(by, report), "{agent}");
            st.registry().set_references(by, note());
            let after = row_of(&st);
            assert_eq!(after.live, None, "{agent}");
            assert_eq!(after.attention, None, "{agent}");
            assert_eq!(after.mode, before.mode, "{agent}");
            assert_eq!(after.references, None, "{agent}");
            assert_eq!(after.harness, before.harness, "{agent}");
            assert_eq!(after.current_dir, before.current_dir, "{agent}");
            // The new process's own call still writes.
            for name in ["UserPromptSubmit", "PreInvocation"] {
                fold_live_with(
                    &st,
                    agent,
                    HookRole::Event,
                    process(new),
                    &body(name),
                    30,
                    TurnEnd::default(),
                )
                .await;
            }
            assert_eq!(live_of(&st), Some(LiveState::Working), "{agent}: the new process");
        }
    }

    /// Restarts tab "a", whose new process runs the harness it was launched as, and returns that process's reports.
    fn restart(st: &AppState) -> Reporter<'static> {
        let (_, generation) = st.registry().begin_restart("a", None).unwrap();
        st.registry().process_started("a", generation);
        Reporter {
            tab_id: "a",
            generation: Some(generation),
            agent: Some("claude"),
            session: None,
        }
    }

    /// Folds Claude Code's hook events `bodies` from `by`, in order, as the route does.
    async fn fold_all(st: &AppState, by: Reporter<'_>, bodies: &[serde_json::Value]) {
        for body in bodies {
            fold_live_with(st, "claude", HookRole::Event, by, body, 10, TurnEnd::default()).await;
        }
    }

    /// #423: the timer a Stop's held Done waits on names the process that held it. After a Restart, the old process's
    /// timer, firing while the new process's own Stop is held, leaves the row Working; the new process's timer settles it.
    #[tokio::test(start_paused = true)]
    async fn the_old_processs_done_timer_leaves_the_new_ones_held_done() {
        const SETTLE: Duration = Duration::from_millis(1_000);
        let home = tempfile::tempdir().unwrap();
        let st = returned_to_shell(home.path(), "claude").with_done_settle(SETTLE);
        let turn = [
            json!({"hook_event_name": "UserPromptSubmit", "session_id": "s1"}),
            json!({"hook_event_name": "Stop", "session_id": "s1", "last_assistant_message": "done"}),
        ];
        let old = restart(&st);
        fold_all(&st, old, &turn).await;
        let new = restart(&st);
        tokio::time::sleep(SETTLE / 2).await;
        fold_all(&st, new, &turn).await;
        assert_eq!(live_of(&st), Some(LiveState::Working), "the new process's Stop is held");
        tokio::time::sleep(SETTLE / 2 + Duration::from_millis(10)).await;
        assert_eq!(live_of(&st), Some(LiveState::Working), "the old process's timer");
        tokio::time::sleep(SETTLE).await;
        assert_eq!(live_of(&st), Some(LiveState::Done), "the new process's timer");
    }

    /// #423: as the Done's timer, the wait for subagents' timer names the process whose wait it ends. After a Restart,
    /// the old process's timer, firing while the new process waits for its own subagents, leaves the row waiting; the new
    /// process's timer ends the wait.
    #[tokio::test(start_paused = true)]
    async fn the_old_processs_subagent_timer_leaves_the_new_ones_wait() {
        use crate::agents::common::WAITING_PHRASE;
        const WAIT: Duration = Duration::from_millis(1_000);
        let home = tempfile::tempdir().unwrap();
        let st = returned_to_shell(home.path(), "claude").with_subagent_wait(WAIT);
        let turn = [
            json!({"hook_event_name": "UserPromptSubmit", "session_id": "s1"}),
            json!({
                "hook_event_name": "Stop", "session_id": "s1",
                "background_tasks": [{ "id": "x", "type": "subagent", "status": "running" }],
            }),
            json!({"hook_event_name": "SubagentStop", "session_id": "s1", "agent_id": "x"}),
        ];
        let waiting = |st: &AppState| {
            st.registry().snapshot().sessions[0]
                .live
                .as_ref()
                .map(|l| (l.state, l.phrase.clone()))
        };
        let old = restart(&st);
        fold_all(&st, old, &turn).await;
        let new = restart(&st);
        tokio::time::sleep(WAIT / 2).await;
        fold_all(&st, new, &turn).await;
        let expected = Some((LiveState::Working, WAITING_PHRASE.to_string()));
        assert_eq!(waiting(&st), expected, "the new process waits");
        tokio::time::sleep(WAIT / 2 + Duration::from_millis(10)).await;
        assert_eq!(waiting(&st), expected, "the old process's timer");
        tokio::time::sleep(WAIT).await;
        assert_eq!(live_of(&st).unwrap(), LiveState::Done, "the new process's timer");
    }

    /// #423: a permission request of a process a Restart replaced is no question in the new process's terminal; one of
    /// the new process, or from a bridge that sends no generation, is.
    #[test]
    fn a_permission_request_of_a_replaced_process_is_no_question_of_the_new_one() {
        let home = tempfile::tempdir().unwrap();
        let st = returned_to_shell(home.path(), "claude");
        let asks = |generation: Option<u64>| {
            let by = Reporter {
                tab_id: "a",
                generation,
                agent: Some("claude"),
                session: None,
            };
            let request = json!({"hook_event_name": "PermissionRequest", "tool_name": "Bash"});
            st.registry().question_asked(by, &request);
            let asks = st.registry().awaits_answer("a");
            st.registry().note_input("a");
            asks
        };
        let restart = || {
            let (_, generation) = st.registry().begin_restart("a", None).unwrap();
            st.registry().process_started("a", generation);
            generation
        };
        let old = restart();
        assert!(asks(Some(old)), "before the Restart");
        let new = restart();
        assert!(!asks(Some(old)), "the replaced process");
        assert!(asks(Some(new)), "the new process");
        assert!(asks(None), "a bridge that sends no generation");
    }

    fn live_of(st: &AppState) -> Option<LiveState> {
        st.registry().snapshot().sessions[0].live.as_ref().map(|l| l.state)
    }

    fn shell_mark(st: &AppState, mark: crate::pty::Mark) {
        let view = stackade_protocol::api::UiView {
            window_focused: false,
            visible_tabs: Vec::new(),
            main_tab: None,
            selected_tab: None,
        };
        st.registry().mark("a", mark, &view);
    }

    /// A supported harness typed into the shell of a tab whose launched harness has left starts a session before the
    /// watcher names it: the row takes its reports from that start on, the start's own included (Claude Code's and
    /// Codex's read Idle; Antigravity's shows nothing of its own). Each harness's own start event counts: agy sends
    /// `SessionStart` at a new conversation's first prompt. The shell reports the command that runs it: one that doesn't
    /// waits for the watcher (#478).
    #[tokio::test]
    async fn a_session_started_in_a_launched_tabs_shell_shows_from_its_start() {
        let cases = [
            ("claude", "antigravity", Some(LiveState::Idle), "UserPromptSubmit"),
            ("codex", "antigravity", Some(LiveState::Idle), "UserPromptSubmit"),
            ("antigravity", "claude", None, "PreInvocation"),
        ];
        for (agent, launched, at_start, next) in cases {
            let home = tempfile::tempdir().unwrap();
            let st = returned_to_shell(home.path(), launched);
            shell_mark(&st, crate::pty::Mark::Executed);
            let report = json!({"hook_event_name": next, "session_id": "s2", "invocationNum": 1});
            event(
                &st,
                agent,
                json!({"hook_event_name": "SessionStart", "session_id": "s2"}),
            )
            .await;
            assert_eq!(live_of(&st), at_start, "{agent}");
            event(&st, agent, report).await;
            assert_eq!(live_of(&st), Some(LiveState::Working), "{agent}");
        }
    }

    /// The late word of a launched harness that returned to its shell, after its session's end (a status line or a Stop
    /// that lands after `SessionEnd`), names nothing and folds nothing, though its shell sends no prompt mark.
    #[tokio::test]
    async fn a_launched_harnesss_word_after_its_end_names_nothing_in_its_shell() {
        let home = tempfile::tempdir().unwrap();
        let st = returned_to_shell(home.path(), "claude");
        event(
            &st,
            "claude",
            json!({"hook_event_name": "SessionEnd", "session_id": "s1", "cwd": "C:/work/x"}),
        )
        .await;
        event(
            &st,
            "claude",
            json!({"hook_event_name": "Stop", "session_id": "s1", "cwd": "C:/work/x"}),
        )
        .await;
        statusline(&st, "claude", json!({"session_id": "s1", "cwd": "C:/work/x"})).await;
        let row = row_of(&st);
        assert_eq!(row.harness, None);
        assert_eq!(row.foreground, None);
        assert_eq!(row.live, None);
        assert_eq!(row.current_dir.as_deref(), Some("C:/work"));
    }

    /// A session that starts while the shell is at its prompt runs nothing in front of it (a background `claude -p … &`,
    /// a `Start-Job`, a `/clear` just after `/exit`): the row takes none of its reports. One that starts in a command
    /// takes them while that command runs, and what it reported goes when the command is over, or with its session's
    /// end, which leaves the shell row nothing to show.
    #[tokio::test]
    async fn only_a_session_started_in_a_running_command_reaches_the_row_and_only_while_it_runs() {
        use crate::pty::Mark;
        let home = tempfile::tempdir().unwrap();
        let st = returned_to_shell(home.path(), "antigravity");
        shell_mark(&st, Mark::Executed);
        shell_mark(&st, Mark::Finished(Some(0)));
        for name in ["SessionStart", "UserPromptSubmit", "Stop", "SessionEnd"] {
            event(&st, "claude", json!({"hook_event_name": name, "session_id": "bg"})).await;
        }
        assert_eq!(live_of(&st), None, "at the prompt");

        shell_mark(&st, Mark::Executed);
        for name in ["SessionStart", "UserPromptSubmit"] {
            event(&st, "claude", json!({"hook_event_name": name, "session_id": "s2"})).await;
        }
        assert_eq!(live_of(&st), Some(LiveState::Working), "in a running command");
        event(
            &st,
            "claude",
            json!({"hook_event_name": "SessionEnd", "session_id": "s2"}),
        )
        .await;
        assert_eq!(row_of(&st).harness, None, "its session ended");
        assert_eq!(live_of(&st), None, "its session ended");

        for name in ["SessionStart", "UserPromptSubmit"] {
            event(&st, "claude", json!({"hook_event_name": name, "session_id": "s3"})).await;
        }
        assert_eq!(live_of(&st), Some(LiveState::Working), "a new session in the command");
        shell_mark(&st, Mark::Finished(Some(0)));
        assert_eq!(live_of(&st), None, "its command is over");
        event(&st, "claude", json!({"hook_event_name": "Stop", "session_id": "s3"})).await;
        assert_eq!(live_of(&st), None, "a late word after it");
    }

    /// How long a test's held Done waits before it shows (`with_done_settle`), and how long a test waits for it.
    const SETTLE: Duration = Duration::from_millis(20);
    const SETTLED: Duration = Duration::from_millis(150);

    /// One run of `agent`, as its hooks report it from session `session`: its start, a prompt, a tool, a wait for the
    /// person (Claude Code's permission prompt, Antigravity's own confirmation), a finished turn and a failed one, and
    /// its status line where it sends one. Each sets a phrase, attention, Done or an error on a row that takes it.
    /// The role ("event" or "statusline") goes with each body.
    fn a_whole_run(agent: &str, session: &str) -> Vec<(&'static str, serde_json::Value)> {
        let report = |name: &str, extra: serde_json::Value| {
            let mut body = match agent {
                "antigravity" => json!({"hook_event_name": name, "conversationId": session}),
                _ => json!({"hook_event_name": name, "session_id": session, "cwd": "C:/work/bg"}),
            };
            if let (Some(body), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
                body.extend(extra.clone());
            }
            ("event", body)
        };
        let none = json!({});
        // A new process's start, as Claude Code and Codex say it.
        let startup = json!({"source": "startup"});
        match agent {
            "claude" => vec![
                report("SessionStart", startup.clone()),
                report("UserPromptSubmit", none.clone()),
                report(
                    "PreToolUse",
                    json!({"tool_name": "Bash", "tool_input": {"command": "cargo test"}}),
                ),
                report(
                    "Notification",
                    json!({"notification_type": "permission_prompt", "message": "Claude needs your permission"}),
                ),
                ("statusline", json!({"session_id": session, "cwd": "C:/work/bg"})),
                report("Stop", none.clone()),
                report("StopFailure", json!({"error": "rate_limit"})),
            ],
            "codex" => vec![
                report("SessionStart", startup),
                report("UserPromptSubmit", none.clone()),
                report(
                    "PreToolUse",
                    json!({"tool_name": "shell", "tool_input": {"command": ["cargo", "test"]}}),
                ),
                report("Stop", none.clone()),
            ],
            "antigravity" => {
                let mut pending: serde_json::Value = serde_json::from_str(include_str!(
                    "../../tests/fixtures/antigravity/statusline/1.4.7/pending.json"
                ))
                .unwrap();
                // Its status line names the conversation its hooks do.
                pending["session_id"] = session.into();
                pending["conversation_id"] = session.into();
                vec![
                    report("SessionStart", none.clone()),
                    report("PreInvocation", json!({"invocationNum": 0})),
                    report(
                        "PreToolUse",
                        json!({"toolName": "run_command", "toolInput": {"command": "cargo test"}}),
                    ),
                    ("statusline", pending),
                    report("Stop", json!({"error": ""})),
                    report("Stop", json!({"error": "quota exhausted"})),
                ]
            }
            _ => unreachable!("no run for {agent}"),
        }
    }

    /// Posts each report of `run` from tab "a", and gives a held Done time to show.
    async fn post_run(st: &AppState, agent: &str, run: Vec<(&'static str, serde_json::Value)>) {
        for (role, body) in run {
            match role {
                "statusline" => statusline(st, agent, body).await,
                _ => event(st, agent, body).await,
            }
        }
        tokio::time::sleep(SETTLED).await;
    }

    /// The shell tab "a" of `windows_shell_tab`, whose held Done shows after `SETTLE`.
    fn settling_shell_tab(home: &std::path::Path) -> AppState {
        windows_shell_tab(home)
            .with_done_settle(SETTLE)
            .with_subagent_wait(SETTLE)
    }

    /// Asserts the row is as it was `before`: no harness, phrase, attention, Done, error or note.
    fn unchanged(st: &AppState, before: &stackade_protocol::api::SessionInfo, case: &str) {
        let after = row_of(st);
        assert_eq!(after.harness, None, "{case}");
        assert_eq!(after.live, None, "{case}");
        assert_eq!(after.attention, None, "{case}");
        assert_eq!(after.status_note, None, "{case}");
        assert_eq!(&after, before, "{case}");
    }

    /// #478, the owner's rule 1 of 2026-12-10: a harness started in the background of a shell tab at its prompt
    /// (`claude -p … &`) never drives the row. Nothing it reports sets a phrase, attention, Done, an error or a note, so
    /// the notifier, which reads only the row, tells nothing either.
    async fn a_background_run_at_the_prompt_leaves_the_row(agent: &str) {
        use crate::pty::Mark;
        let home = tempfile::tempdir().unwrap();
        let st = settling_shell_tab(home.path());
        // The selected tab, where a command that ends says nothing itself (#800).
        st.report_view(stackade_protocol::api::UiView {
            window_focused: false,
            visible_tabs: Vec::new(),
            main_tab: Some("a".into()),
            selected_tab: None,
        });
        shell_mark(&st, Mark::Executed);
        shell_mark(&st, Mark::Finished(Some(0)));
        let before = row_of(&st);
        post_run(&st, agent, a_whole_run(agent, "bg")).await;
        unchanged(&st, &before, agent);
    }

    #[tokio::test]
    async fn claude_code_in_the_background_of_a_shell_at_its_prompt_never_drives_its_row() {
        a_background_run_at_the_prompt_leaves_the_row("claude").await;
    }

    #[tokio::test]
    async fn codex_in_the_background_of_a_shell_at_its_prompt_never_drives_its_row() {
        a_background_run_at_the_prompt_leaves_the_row("codex").await;
    }

    #[tokio::test]
    async fn antigravity_in_the_background_of_a_shell_at_its_prompt_never_drives_its_row() {
        a_background_run_at_the_prompt_leaves_the_row("antigravity").await;
    }

    /// #478: a background run whose report the row refused at the shell's prompt stays out of it when the next command
    /// starts. Before the watcher's first reading of that command a hook can't be told from one in front, and a name it
    /// gave there would hold over the runtime the reading finds (`npm test` runs as `node`, the owner's ruling on #422).
    async fn a_background_run_stays_out_when_the_next_command_starts(agent: &str) {
        use crate::pty::Mark;
        let home = tempfile::tempdir().unwrap();
        let st = settling_shell_tab(home.path());
        shell_mark(&st, Mark::Executed);
        shell_mark(&st, Mark::Finished(Some(0)));
        post_run(&st, agent, vec![a_prompt(agent, "bg")]).await;
        shell_mark(&st, Mark::Executed);
        let before = row_of(&st);
        post_run(&st, agent, a_whole_run(agent, "bg")).await;
        unchanged(&st, &before, &format!("{agent}, before the watcher reads the command"));
        watcher_reads_chain(&st, &["node.exe"], None);
        let read = row_of(&st);
        assert_eq!(read.harness, None, "{agent}");
        assert_eq!(read.live, None, "{agent}");
        assert_eq!(read.attention, None, "{agent}");
    }

    #[tokio::test]
    async fn claude_code_in_the_background_stays_out_when_the_next_command_starts() {
        a_background_run_stays_out_when_the_next_command_starts("claude").await;
    }

    #[tokio::test]
    async fn codex_in_the_background_stays_out_when_the_next_command_starts() {
        a_background_run_stays_out_when_the_next_command_starts("codex").await;
    }

    #[tokio::test]
    async fn antigravity_in_the_background_stays_out_when_the_next_command_starts() {
        a_background_run_stays_out_when_the_next_command_starts("antigravity").await;
    }

    /// #478, the review of `ecd9a127` (its first finding): a session refused at the shell's trusted prompt runs in the
    /// background, and stays out of the row once the watcher names its harness in front. When another run of that
    /// harness starts in front, what the background one reports (its prompt, Needs you, Done, an error, its folder)
    /// changes nothing, though it comes before the front one's first report; the front one then drives the row. A
    /// background run sends its start and its first prompt at once, at the prompt; the rest of its run comes later: its
    /// later model calls, and, where its harness sends them, a `compact` start and a later prompt (`claude -p` with
    /// `--input-format stream-json` takes several).
    async fn a_background_run_stays_out_once_the_watcher_names_its_harness(agent: &str) {
        use crate::pty::Mark;
        let home = tempfile::tempdir().unwrap();
        let st = settling_shell_tab(home.path());
        shell_mark(&st, Mark::Executed);
        shell_mark(&st, Mark::Finished(Some(0)));
        let mut rest = a_whole_run(agent, "bg");
        let at_once = rest.drain(..2).collect();
        post_run(&st, agent, at_once).await;
        shell_mark(&st, Mark::Executed);
        watcher_sees(&st, Some(agent));
        let before = row_of(&st);
        assert_eq!(before.harness.as_deref(), Some(agent), "{agent}");
        let later = match agent {
            "antigravity" => json!({"hook_event_name": "PreInvocation", "conversationId": "bg", "invocationNum": 1}),
            _ => {
                json!({"hook_event_name": "SessionStart", "session_id": "bg", "cwd": "C:/work/bg", "source": "compact"})
            }
        };
        rest.insert(0, ("event", later));
        if agent != "antigravity" {
            rest.insert(1, a_prompt(agent, "bg"));
        }
        post_run(&st, agent, rest).await;
        assert_eq!(row_of(&st), before, "{agent}: the background run's reports");
        post_run(&st, agent, vec![a_start(agent, "front"), a_prompt(agent, "front")]).await;
        assert_eq!(
            live_of(&st),
            Some(LiveState::Working),
            "{agent}: the front run's prompt"
        );
        post_run(&st, agent, vec![a_stop(agent, "front")]).await;
        assert_eq!(live_of(&st), Some(LiveState::Done), "{agent}: the front run's Stop");
    }

    /// #478, the review of `ecd9a127` (its first finding): a permission request of a session refused at the shell's
    /// trusted prompt is no question of the row once the watcher names its harness in front, and the row doesn't read
    /// Needs permission: the background run asks in its own way.
    #[tokio::test]
    async fn a_background_sessions_permission_request_is_no_question_once_the_watcher_names_its_harness() {
        use crate::pty::Mark;
        let home = tempfile::tempdir().unwrap();
        let st = settling_shell_tab(home.path());
        shell_mark(&st, Mark::Executed);
        shell_mark(&st, Mark::Finished(Some(0)));
        post_run(&st, "claude", a_whole_run("claude", "bg")[..2].to_vec()).await;
        shell_mark(&st, Mark::Executed);
        watcher_sees(&st, Some("claude"));
        let before = row_of(&st);
        let request = json!({"hook_event_name": "PermissionRequest", "session_id": "bg", "cwd": "C:/work/bg",
            "tool_name": "Bash", "tool_input": {"command": "rm -rf /tmp/x"}});
        let answer = permission_request(&st, "claude", request).await;
        assert_eq!(answer.status(), StatusCode::NO_CONTENT);
        assert!(!st.registry().awaits_answer("a"), "the background session's question");
        assert_eq!(row_of(&st), before);
    }

    #[tokio::test]
    async fn claude_code_in_the_background_stays_out_once_the_watcher_names_claude_code() {
        a_background_run_stays_out_once_the_watcher_names_its_harness("claude").await;
    }

    #[tokio::test]
    async fn codex_in_the_background_stays_out_once_the_watcher_names_codex() {
        a_background_run_stays_out_once_the_watcher_names_its_harness("codex").await;
    }

    #[tokio::test]
    async fn antigravity_in_the_background_stays_out_once_the_watcher_names_antigravity() {
        a_background_run_stays_out_once_the_watcher_names_its_harness("antigravity").await;
    }

    /// The version of `agent` a WSL tab's distro is pinned to, one StackADE has status for.
    fn wsl_version_of(agent: &str) -> &'static str {
        match agent {
            "codex" => "0.163.0",
            "antigravity" => "1.4.7",
            _ => "2.1.302",
        }
    }

    /// #478, the review of `ecd9a127` (its second finding), and the owner's ruling 6: a session refused at the shell's
    /// trusted prompt that is resumed in front under its own id (Claude Code's `--resume` or `-c` and Codex's `resume`,
    /// whose start says `resume`; Antigravity's `--conversation`, which sends no start, so the first model call of a
    /// person's prompt says it) takes the row over: in a WSL tab at once, and in a watched tab once the watcher reads its
    /// harness in front, before the resume's first report or after it.
    async fn a_resumed_run_takes_the_row(agent: &str) {
        use crate::pty::Mark;
        let cases = [
            ("a WSL tab", true, false),
            ("the watcher reads it first", false, true),
            ("the resume reports first", false, false),
        ];
        for (case, wsl, watcher_first) in cases {
            let case = format!("{agent}, {case}");
            let home = tempfile::tempdir().unwrap();
            let st = if wsl {
                wsl_tab(home.path(), None, wsl_version_of(agent))
            } else {
                settling_shell_tab(home.path())
            };
            shell_mark(&st, Mark::Executed);
            shell_mark(&st, Mark::Finished(Some(0)));
            post_run(&st, agent, a_whole_run(agent, "x")[..2].to_vec()).await;
            // The background run ends before it is resumed (Antigravity sends no end).
            if agent != "antigravity" {
                let end = json!({"hook_event_name": "SessionEnd", "session_id": "x"});
                post_run(&st, agent, vec![("event", end)]).await;
            }
            shell_mark(&st, Mark::Executed);
            if watcher_first {
                watcher_sees(&st, Some(agent));
            }
            let resumed = match agent {
                "antigravity" => a_prompt(agent, "x"),
                _ => (
                    "event",
                    json!({"hook_event_name": "SessionStart", "session_id": "x", "cwd": "C:/work/front", "source": "resume"}),
                ),
            };
            post_run(&st, agent, vec![resumed]).await;
            if !wsl && !watcher_first {
                watcher_sees(&st, Some(agent));
            }
            post_run(&st, agent, vec![a_prompt(agent, "x")]).await;
            assert_eq!(row_of(&st).harness.as_deref(), Some(agent), "{case}");
            assert_eq!(live_of(&st), Some(LiveState::Working), "{case}");
        }
    }

    #[tokio::test]
    async fn claude_code_resumed_in_front_takes_the_row() {
        a_resumed_run_takes_the_row("claude").await;
    }

    #[tokio::test]
    async fn codex_resumed_in_front_takes_the_row() {
        a_resumed_run_takes_the_row("codex").await;
    }

    #[tokio::test]
    async fn antigravity_resumed_in_front_takes_the_row() {
        a_resumed_run_takes_the_row("antigravity").await;
    }

    /// #478: in a WSL tab, where hooks alone name the harness, a background run's later start that says no resume
    /// (Claude Code's and Codex's `compact`, in a later command) and the rest of its run change nothing on the row: the
    /// hole `e620b19c` closed stays closed beside a resume.
    #[tokio::test]
    async fn in_a_wsl_tab_a_background_runs_compact_in_a_later_command_changes_nothing() {
        use crate::pty::Mark;
        for agent in ["claude", "codex"] {
            let home = tempfile::tempdir().unwrap();
            let st = wsl_tab(home.path(), None, wsl_version_of(agent));
            shell_mark(&st, Mark::Executed);
            shell_mark(&st, Mark::Finished(Some(0)));
            let mut rest = a_whole_run(agent, "bg");
            let at_once = rest.drain(..2).collect();
            post_run(&st, agent, at_once).await;
            shell_mark(&st, Mark::Executed);
            let before = row_of(&st);
            let compact = json!({"hook_event_name": "SessionStart", "session_id": "bg", "cwd": "C:/work/bg", "source": "compact"});
            rest.insert(0, ("event", compact));
            post_run(&st, agent, rest).await;
            unchanged(&st, &before, agent);
        }
    }

    /// #478, the owner's ruling 3 of 2026-12-11, which overrides #423's rule here: a new session of the row's harness
    /// takes the row only where it is accepted as in front. A `claude -p` the front Claude Code's Bash tool starts in the
    /// background is a new process (its start says `startup`), never a conversation the front one switched to: though
    /// its start comes between the front session's turns, it changes nothing on the row (no phrase, Needs you, Done or
    /// error), and the front session drives it on. In a shell tab the watcher named Claude Code in, and in a tab launched
    /// as it.
    #[tokio::test]
    async fn a_background_claude_p_from_the_front_sessions_bash_tool_never_takes_the_row() {
        use crate::pty::Mark;
        for launched in [false, true] {
            let case = if launched { "launched" } else { "shell" };
            let home = tempfile::tempdir().unwrap();
            let st = if launched {
                let st = returned_to_shell(home.path(), "claude")
                    .with_done_settle(SETTLE)
                    .with_subagent_wait(SETTLE);
                let (_, generation) = st.registry().begin_restart("a", None).unwrap();
                st.registry().process_started("a", generation);
                st
            } else {
                let st = settling_shell_tab(home.path());
                shell_mark(&st, Mark::Executed);
                watcher_sees(&st, Some("claude"));
                st
            };
            let tool = json!({"hook_event_name": "PreToolUse", "session_id": "front", "tool_name": "Bash",
                "tool_input": {"command": "claude -p \"tidy the logs\"", "run_in_background": true}});
            let front = vec![
                a_start("claude", "front"),
                a_prompt("claude", "front"),
                ("event", tool),
                a_stop("claude", "front"),
            ];
            post_run(&st, "claude", front).await;
            let before = row_of(&st);
            assert_eq!(
                before.live.as_ref().map(|l| l.state),
                Some(LiveState::Done),
                "{case}: the front session's turn"
            );
            post_run(&st, "claude", a_whole_run("claude", "inner")).await;
            assert_eq!(row_of(&st), before, "{case}: the background run");
            post_run(&st, "claude", vec![a_prompt("claude", "front")]).await;
            assert_eq!(
                live_of(&st),
                Some(LiveState::Working),
                "{case}: the front session's next prompt"
            );
        }
    }

    /// #478, the owner's ruling 1 of 2026-12-11: an HTML file written by a session the row doesn't follow doesn't open
    /// in the side pane: not one a run in the background of a shell tab writes, before the watcher names its harness or
    /// after, nor one a second session of the row's harness writes. One the followed session writes does.
    #[tokio::test]
    async fn only_the_session_the_row_follows_opens_the_html_it_writes() {
        use crate::pty::Mark;
        let home = tempfile::tempdir().unwrap();
        let st = settling_shell_tab(home.path());
        let dir = tempfile::tempdir().unwrap();
        let write = |session: &str| {
            let path = dir.path().join(format!("{session}.html"));
            std::fs::write(&path, "<p>hi</p>").unwrap();
            let body = json!({"hook_event_name": "PostToolUse", "session_id": session, "tool_name": "Write",
                "tool_input": {"file_path": path.to_string_lossy()}});
            ("event", body)
        };
        let opened = || {
            let opens = st.opens().subscribe().borrow().clone();
            opens.into_iter().map(|open| open.target).collect::<Vec<_>>()
        };
        shell_mark(&st, Mark::Executed);
        shell_mark(&st, Mark::Finished(Some(0)));
        let bg = vec![a_start("claude", "bg"), a_prompt("claude", "bg"), write("bg")];
        post_run(&st, "claude", bg).await;
        shell_mark(&st, Mark::Executed);
        watcher_sees(&st, Some("claude"));
        let front = vec![a_start("claude", "front"), a_prompt("claude", "front")];
        post_run(&st, "claude", front).await;
        let inner = vec![a_start("claude", "inner"), write("inner"), write("bg")];
        post_run(&st, "claude", inner).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(
            opened(),
            Vec::<String>::new(),
            "the background and the second session's"
        );
        post_run(&st, "claude", vec![write("front")]).await;
        for _ in 0..100 {
            if !opened().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let front = dir.path().join("front.html").to_string_lossy().into_owned();
        assert_eq!(opened(), vec![front], "the followed session's");
    }

    /// #478, the owner's ruling 2 of 2026-12-11: a second session's prompt (the `claude -p` the followed session's Bash
    /// tool runs) that names an alias gets no note as hook context.
    #[tokio::test]
    async fn a_second_sessions_prompt_gets_no_alias_note() {
        let c = with_a_reference(Duration::from_secs(30));
        assert_eq!(
            prompt_of(&c.st, "front", "list the files").await,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            prompt_of(&c.st, "inner", "fix the login button").await,
            StatusCode::NO_CONTENT,
            "no note for the second session"
        );
    }

    /// The start of `agent`'s session `session` (`SessionStart`), as a run in front sends it.
    fn a_start(agent: &str, session: &str) -> (&'static str, serde_json::Value) {
        match agent {
            "antigravity" => (
                "event",
                json!({"hook_event_name": "SessionStart", "conversationId": session}),
            ),
            _ => (
                "event",
                json!({"hook_event_name": "SessionStart", "session_id": session, "cwd": "C:/work/front", "source": "startup"}),
            ),
        }
    }

    /// The start of a turn of `agent`'s session `session`: the person's prompt (Antigravity: its first model call).
    fn a_prompt(agent: &str, session: &str) -> (&'static str, serde_json::Value) {
        match agent {
            "antigravity" => (
                "event",
                json!({"hook_event_name": "PreInvocation", "conversationId": session, "invocationNum": 0}),
            ),
            _ => (
                "event",
                json!({"hook_event_name": "UserPromptSubmit", "session_id": session, "cwd": "C:/work/bg"}),
            ),
        }
    }

    /// #478, the owner's rule 2 of 2026-12-10: where a hook can't tell whether its harness runs in front of the shell,
    /// the row waits for the watcher's own reading. With another program in front (`npm test`, which runs as `node`,
    /// while `claude -p … &` reports) and in a shell that sends no Executed mark (cmd, which sends no mark at all, or one
    /// that sends only its prompt), nothing the harness reports reaches the row until the watcher reads it in front; from
    /// then on its status flows.
    async fn a_run_the_watcher_has_not_seen_in_front_waits_for_it(agent: &str) {
        use crate::pty::Mark;
        let cases: [(&str, &[Mark], Option<&str>); 3] = [
            ("another program in front", &[Mark::Executed], Some("node.exe")),
            ("no marks at all", &[], None),
            ("only prompt marks", &[Mark::PromptStart], None),
        ];
        for (case, marks, in_front) in cases {
            let case = format!("{agent}, {case}");
            let home = tempfile::tempdir().unwrap();
            let st = settling_shell_tab(home.path());
            for mark in marks {
                shell_mark(&st, mark.clone());
            }
            if let Some(program) = in_front {
                watcher_reads_chain(&st, &[program], None);
            }
            let before = row_of(&st);
            post_run(&st, agent, a_whole_run(agent, "s1")).await;
            unchanged(&st, &before, &case);
            watcher_sees(&st, Some(agent));
            post_run(&st, agent, vec![a_prompt(agent, "s1")]).await;
            assert_eq!(row_of(&st).harness.as_deref(), Some(agent), "{case}");
            assert_eq!(live_of(&st), Some(LiveState::Working), "{case}");
        }
    }

    #[tokio::test]
    async fn claude_code_waits_for_the_watcher_where_its_hook_cant_tell_it_is_in_front() {
        a_run_the_watcher_has_not_seen_in_front_waits_for_it("claude").await;
    }

    #[tokio::test]
    async fn codex_waits_for_the_watcher_where_its_hook_cant_tell_it_is_in_front() {
        a_run_the_watcher_has_not_seen_in_front_waits_for_it("codex").await;
    }

    #[tokio::test]
    async fn antigravity_waits_for_the_watcher_where_its_hook_cant_tell_it_is_in_front() {
        a_run_the_watcher_has_not_seen_in_front_waits_for_it("antigravity").await;
    }

    /// #478: a harness started in front of a shell that reports its commands drives its row from its first report,
    /// before the watcher's first reading, and goes on once the watcher reads it.
    #[tokio::test]
    async fn a_harness_started_in_front_of_the_shell_shows_its_status_before_the_watcher_reads_it() {
        use crate::pty::Mark;
        for agent in ["claude", "codex", "antigravity"] {
            let home = tempfile::tempdir().unwrap();
            let st = settling_shell_tab(home.path());
            shell_mark(&st, Mark::Executed);
            let start = match agent {
                "antigravity" => json!({"hook_event_name": "SessionStart", "conversationId": "s1"}),
                _ => json!({"hook_event_name": "SessionStart", "session_id": "s1", "cwd": "C:/work/bg"}),
            };
            post_run(&st, agent, vec![("event", start), a_prompt(agent, "s1")]).await;
            let before_watcher = row_of(&st);
            watcher_sees(&st, Some(agent));
            let read = row_of(&st);
            assert_eq!(before_watcher.harness.as_deref(), Some(agent), "{agent}");
            assert_eq!(
                before_watcher.live.map(|l| l.state),
                Some(LiveState::Working),
                "{agent}"
            );
            assert_eq!(read.harness.as_deref(), Some(agent), "{agent}");
            assert_eq!(read.live.map(|l| l.state), Some(LiveState::Working), "{agent}");
        }
    }

    /// The end of a turn of `agent`'s session `session`.
    fn a_stop(agent: &str, session: &str) -> (&'static str, serde_json::Value) {
        match agent {
            "antigravity" => (
                "event",
                json!({"hook_event_name": "Stop", "conversationId": session, "error": ""}),
            ),
            _ => ("event", json!({"hook_event_name": "Stop", "session_id": session})),
        }
    }

    /// #478, the owner's ruling 6 of 2026-12-10: only the session that named the row's harness drives the row. A second
    /// session of the same harness in the same tab (Claude Code running `claude -p` through its own Bash tool, Codex
    /// running `codex exec` through its shell tool, Antigravity running `agy -p` through `run_command`) starts in the
    /// front session's turn and changes nothing on the row: no phrase, no Needs you, no Done, no error, no note, so no
    /// notification. The front session goes on driving it. On a shell tab whose watcher named the harness, and on one a
    /// hook of the front session named before the watcher's first reading.
    #[tokio::test]
    async fn a_second_session_of_the_rows_harness_changes_nothing_on_the_row() {
        use crate::pty::Mark;
        for agent in ["claude", "codex", "antigravity"] {
            for named_by_watcher in [true, false] {
                let case = format!("{agent}, named by the watcher: {named_by_watcher}");
                let home = tempfile::tempdir().unwrap();
                let st = settling_shell_tab(home.path());
                shell_mark(&st, Mark::Executed);
                if named_by_watcher {
                    watcher_sees(&st, Some(agent));
                }
                post_run(&st, agent, vec![a_prompt(agent, "front")]).await;
                let before = row_of(&st);
                assert_eq!(before.harness.as_deref(), Some(agent), "{case}");
                assert_eq!(
                    before.live.as_ref().map(|l| l.state),
                    Some(LiveState::Working),
                    "{case}"
                );
                post_run(&st, agent, a_whole_run(agent, "inner")).await;
                assert_eq!(row_of(&st), before, "{case}: the second session's run");
                post_run(&st, agent, vec![a_stop(agent, "front")]).await;
                assert_eq!(live_of(&st), Some(LiveState::Done), "{case}: the front session's Stop");
            }
        }
    }

    /// #478, the owner's ruling 6: a new conversation in front takes the row over (`/clear`, which ends the old session
    /// first in Claude Code and doesn't in Codex; Codex's `/new`; Antigravity's new conversation, which has no end hook).
    /// From its start the new session drives the row, and the old one's late word (a turn Codex finishes after `/new`,
    /// a status line already on its way) changes nothing on it. On a shell tab whose watcher named the harness, and on
    /// one a hook named.
    #[tokio::test]
    async fn a_new_conversation_in_front_takes_the_row_over_and_the_old_ones_late_word_changes_nothing() {
        use crate::pty::Mark;
        for agent in ["claude", "codex", "antigravity"] {
            for named_by_watcher in [true, false] {
                let case = format!("{agent}, named by the watcher: {named_by_watcher}");
                let home = tempfile::tempdir().unwrap();
                let st = settling_shell_tab(home.path());
                shell_mark(&st, Mark::Executed);
                if named_by_watcher {
                    watcher_sees(&st, Some(agent));
                }
                post_run(&st, agent, vec![a_prompt(agent, "old"), a_stop(agent, "old")]).await;
                assert_eq!(live_of(&st), Some(LiveState::Done), "{case}: the old one's turn");
                if agent == "claude" {
                    let end = json!({"hook_event_name": "SessionEnd", "session_id": "old", "reason": "clear"});
                    post_run(&st, agent, vec![("event", end)]).await;
                }
                let start = match agent {
                    "antigravity" => json!({"hook_event_name": "SessionStart", "conversationId": "new"}),
                    _ => json!({"hook_event_name": "SessionStart", "session_id": "new", "source": "clear"}),
                };
                post_run(&st, agent, vec![("event", start), a_prompt(agent, "new")]).await;
                let taken = row_of(&st);
                assert_eq!(taken.harness.as_deref(), Some(agent), "{case}");
                assert_eq!(
                    taken.live.as_ref().map(|l| l.state),
                    Some(LiveState::Working),
                    "{case}: the new one's prompt"
                );
                // The old one's late word: everything its run sends but its start.
                post_run(&st, agent, a_whole_run(agent, "old").split_off(1)).await;
                assert_eq!(row_of(&st), taken, "{case}: the old one's late word");
                post_run(&st, agent, vec![a_stop(agent, "new")]).await;
                assert_eq!(live_of(&st), Some(LiveState::Done), "{case}: the new one's Stop");
            }
        }
    }

    /// #478, the owner's ruling 6: the harness's own subagents report its session, so they still count on the row, while
    /// a subagent of a second session (one the `claude -p` its Bash tool runs starts) counts nowhere. A report that names
    /// no session is taken by its harness alone, as before the ruling.
    #[tokio::test]
    async fn the_front_sessions_subagents_count_and_a_second_sessions_dont() {
        use crate::pty::Mark;
        let home = tempfile::tempdir().unwrap();
        let st = settling_shell_tab(home.path());
        shell_mark(&st, Mark::Executed);
        watcher_sees(&st, Some("claude"));
        let subagent = |session: &str, id: &str| {
            let body = json!({"hook_event_name": "SubagentStart", "session_id": session, "agent_id": id, "agent_type": "Explore"});
            ("event", body)
        };
        post_run(&st, "claude", vec![a_prompt("claude", "front")]).await;
        post_run(&st, "claude", a_whole_run("claude", "inner")[..2].to_vec()).await;
        post_run(&st, "claude", vec![subagent("front", "a1"), subagent("inner", "b1")]).await;
        let counted = row_of(&st).live.expect("a live status");
        assert_eq!(counted.subagents, 1, "the front session's subagent alone");
        assert_eq!(counted.state, LiveState::Working);
        let unnamed =
            json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": "cargo build"}});
        post_run(&st, "claude", vec![("event", unnamed)]).await;
        let phrase = row_of(&st).live.map(|l| l.phrase);
        assert_ne!(
            phrase.as_deref(),
            Some(counted.phrase.as_str()),
            "a report that names no session"
        );
    }

    /// Posts `agent`'s permission request `body` from tab "a" and returns its answer, which must come within 5 s.
    async fn permission_request(st: &AppState, agent: &str, body: serde_json::Value) -> Response {
        use tower::ServiceExt;
        let request = axum::http::Request::builder()
            .method("POST")
            .uri("/v1/hook")
            .header(axum::http::header::HOST, "127.0.0.1:5555")
            .header(axum::http::header::AUTHORIZATION, "Bearer test-token")
            .header("x-stackade-role", "permission")
            .header("x-stackade-agent", agent)
            .header("x-stackade-tab", "a")
            .header("x-stackade-version", "0.0.0")
            .body(axum::body::Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap();
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            crate::server::router(st.clone()).oneshot(request),
        )
        .await
        .expect("answered at once")
        .unwrap()
    }

    /// #478, the owner's ruling 6: in a tab launched as Claude Code, a `claude -p` its Bash tool runs is a second session
    /// of the row's harness. Its permission mode is not the row's (nor what Resume starts), and its permission request
    /// is no question of the row: it asks in its own way, and the row neither reads Needs permission nor waits for an
    /// answer.
    #[tokio::test]
    async fn a_second_session_in_a_launched_tab_sets_no_mode_and_asks_nothing_there() {
        let home = tempfile::tempdir().unwrap();
        let st = returned_to_shell(home.path(), "claude");
        let (_, generation) = st.registry().begin_restart("a", None).unwrap();
        st.registry().process_started("a", generation);
        let report = |name: &str, session: &str, mode: &str| json!({"hook_event_name": name, "session_id": session, "cwd": "C:/work", "permission_mode": mode});
        event(&st, "claude", report("SessionStart", "front", "plan")).await;
        event(&st, "claude", report("UserPromptSubmit", "front", "plan")).await;
        let before = row_of(&st);
        assert_eq!(before.mode, Some(SessionMode::Plan));
        assert_eq!(before.live.as_ref().map(|l| l.state), Some(LiveState::Working));
        event(&st, "claude", report("SessionStart", "inner", "bypassPermissions")).await;
        event(&st, "claude", report("UserPromptSubmit", "inner", "bypassPermissions")).await;
        let mut request = report("PermissionRequest", "inner", "bypassPermissions");
        request["tool_name"] = "Bash".into();
        request["tool_input"] = json!({"command": "rm -rf /tmp/x"});
        let answer = permission_request(&st, "claude", request).await;
        assert_eq!(answer.status(), StatusCode::NO_CONTENT);
        assert!(!st.registry().awaits_answer("a"), "the second session's question");
        assert_eq!(row_of(&st), before);
        // The write checks again under the registry's lock, as every write of the fold does: the fold's first check
        // holds no lock, and the followed session may change before the write.
        let inner = Reporter {
            tab_id: "a",
            generation: Some(generation),
            agent: Some("claude"),
            session: Some("inner"),
        };
        st.registry().set_live_mode(inner, "claude", SessionMode::Bypass);
        assert_eq!(row_of(&st).mode, Some(SessionMode::Plan), "the mode, written directly");
    }

    /// A state whose tab "a" runs in the WSL distro Ubuntu, where the foreground watcher can't see its processes, from the
    /// launch directory `C:/work`: launched as `launched`, or a shell tab. Every harness's version in the distro is pinned
    /// to `version`.
    fn wsl_tab(home: &std::path::Path, launched: Option<&str>, version: &str) -> AppState {
        let profile = stackade_protocol::api::Profile {
            id: "wsl-ubuntu".into(),
            name: "Ubuntu".into(),
            command: vec!["wsl.exe".into(), "-d".into(), "Ubuntu".into()],
            family: stackade_protocol::api::ShellFamily::Wsl,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        };
        // No harness on Windows itself: the distro's is the one that counts.
        let st = AppState::new("test-token".into(), 5555, vec![], home.into(), vec![profile])
            .with_wsl_version(Some(version.into()))
            .with_claude_version(None)
            .with_codex_version(None)
            .with_agy_version(None)
            .with_claude_compact_paths(home.join("user"), vec![]);
        st.registry().reserve(
            "a",
            crate::registry::Relaunch {
                elevated: false,
                profile_id: "wsl-ubuntu".into(),
                agent: launched.map(str::to_string),
                cwd: "C:/work".into(),
                mode: None,
                name: "A".into(),
                preset: None,
            },
        );
        st
    }

    fn row_of(st: &AppState) -> stackade_protocol::api::SessionInfo {
        st.registry().snapshot().sessions[0].clone()
    }

    /// A harness typed into a WSL tab's shell after the harness it was launched as returned there names the row from its
    /// own reports, works in the directory it reports, and takes both away when its session ends: the watcher can't see
    /// it there.
    #[tokio::test]
    async fn a_harness_typed_after_a_wsl_tabs_launched_one_left_names_the_row_until_it_ends() {
        let home = tempfile::tempdir().unwrap();
        let st = wsl_tab(home.path(), Some("codex"), "2.1.302");
        let generation = st.registry().generation("a").unwrap();
        st.registry().set_harness_exited("a", generation);
        let start = json!({"hook_event_name": "SessionStart", "session_id": "c2", "cwd": "/home/me/proj"});
        event(&st, "claude", start).await;
        event(
            &st,
            "claude",
            json!({"hook_event_name": "UserPromptSubmit", "session_id": "c2", "cwd": "/home/me/proj"}),
        )
        .await;
        let running = row_of(&st);
        event(
            &st,
            "claude",
            json!({"hook_event_name": "SessionEnd", "session_id": "c2", "cwd": "/home/me/proj"}),
        )
        .await;
        let back = row_of(&st);
        assert_eq!(running.harness.as_deref(), Some("claude"));
        assert_eq!(running.current_dir.as_deref(), Some("/home/me/proj"));
        assert_eq!(running.live.map(|l| l.state), Some(LiveState::Working));
        assert_eq!(back.harness, None);
        assert_eq!(back.current_dir.as_deref(), Some("C:/work"));
        assert_eq!(back.live, None);
    }

    /// A state whose shell tab "a" (no WSL) was opened in `C:/work`, with each supported harness's version pinned.
    fn windows_shell_tab(home: &std::path::Path) -> AppState {
        let st = AppState::new("test-token".into(), 5555, vec![], home.into(), vec![])
            .with_claude_version(Some("2.1.302".into()))
            .with_codex_version(Some("0.163.0".into()))
            .with_agy_version(Some("1.4.7".into()))
            .with_claude_compact_paths(home.join("user"), vec![]);
        st.registry().reserve(
            "a",
            crate::registry::Relaunch {
                elevated: false,
                profile_id: "test".into(),
                agent: None,
                cwd: "C:/work".into(),
                mode: None,
                name: "A".into(),
                preset: None,
            },
        );
        st
    }

    /// A state with tab "a", made in a scratch home.
    type TabIn = fn(&std::path::Path) -> AppState;

    /// The foreground watcher's reading of tab "a": `agent`'s program in front of its shell, or nothing.
    fn watcher_sees(st: &AppState, agent: Option<&str>) {
        watcher_reads(st, agent, agent);
    }

    /// The foreground watcher's reading of tab "a": `program` in front of its shell, naming `agent`, or nothing.
    fn watcher_reads(st: &AppState, program: Option<&str>, agent: Option<&str>) {
        let generation = st.registry().generation("a").unwrap();
        let foreground = program.map(|program| stackade_protocol::api::Foreground {
            program: program.into(),
            command_line: None,
            agent: agent.map(str::to_string),
        });
        st.registry().set_foreground("a", generation, foreground);
    }

    /// The foreground watcher's reading of tab "a"'s process chain, outermost first: the row shows the deepest process,
    /// and the outermost is what the shell started. An empty chain is nothing in front.
    fn watcher_reads_chain(st: &AppState, chain: &[&str], agent: Option<&str>) {
        let generation = st.registry().generation("a").unwrap();
        let foreground = chain.last().map(|program| stackade_protocol::api::Foreground {
            program: (*program).into(),
            command_line: None,
            agent: agent.map(str::to_string),
        });
        let started = match chain.first() {
            Some(program) => crate::registry::Started::Program((*program).into()),
            None => crate::registry::Started::Nothing,
        };
        st.registry().set_read_foreground("a", generation, foreground, started);
    }

    /// A permission request under a hook's stand-in name, `wsl` typed in a PowerShell tab included, passes at once and
    /// folds nothing, as the owner ruled on #408, and Claude Code asks in its own terminal.
    #[tokio::test]
    async fn a_permission_request_under_a_hooks_stand_in_name_asks_in_its_own_terminal() {
        use tower::ServiceExt;
        let home = tempfile::tempdir().unwrap();
        let st = windows_shell_tab(home.path());
        shell_mark(&st, crate::pty::Mark::Executed);
        watcher_reads_chain(&st, &["wsl.exe"], None);
        event(
            &st,
            "claude",
            json!({"hook_event_name": "UserPromptSubmit", "session_id": "s1"}),
        )
        .await;
        watcher_reads_chain(&st, &["wsl.exe", "wslhost.exe"], None);
        let body = json!({
            "hook_event_name": "PermissionRequest",
            "session_id": "s1",
            "tool_name": "Bash",
            "tool_input": {"command": "rm -rf /tmp/x"},
        });
        let request = axum::http::Request::builder()
            .method("POST")
            .uri("/v1/hook")
            .header(axum::http::header::HOST, "127.0.0.1:5555")
            .header(axum::http::header::AUTHORIZATION, "Bearer test-token")
            .header("x-stackade-role", "permission")
            .header("x-stackade-agent", "claude")
            .header("x-stackade-tab", "a")
            .header("x-stackade-version", "0.0.0")
            .body(axum::body::Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap();
        let answer = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            crate::server::router(st.clone()).oneshot(request),
        )
        .await
        .expect("answered at once")
        .unwrap();
        assert_eq!(row_of(&st).harness.as_deref(), Some("claude"));
        assert_eq!(answer.status(), StatusCode::NO_CONTENT);
        assert_eq!(live_of(&st), Some(LiveState::Working));
    }

    /// Each tab where only hooks name the harness, whose version StackADE can't read, so that no live status follows: a
    /// WSL tab, and `wsl` typed in a PowerShell tab.
    fn tabs_named_by_hooks(home: &std::path::Path) -> [(&'static str, AppState); 2] {
        let wsl = wsl_tab(home, None, "").with_wsl_version(None);
        shell_mark(&wsl, crate::pty::Mark::Executed);
        let typed = windows_shell_tab(home)
            .with_claude_version(None)
            .with_codex_version(None)
            .with_agy_version(None);
        shell_mark(&typed, crate::pty::Mark::Executed);
        watcher_reads_chain(&typed, &["wsl.exe"], None);
        [("a WSL tab", wsl), ("`wsl` typed", typed)]
    }

    /// The program in tab "a" prints that `app` waits for a permission.
    fn prints_a_wait(st: &AppState, app: &str) {
        let report = crate::pty::StatusReport {
            state: crate::pty::ReportedState::Blocked,
            kind: Some(crate::pty::BlockedKind::Permission),
            id: None,
            app: Some(app.into()),
        };
        let generation = st.registry().generation("a").unwrap();
        st.registry().status_reported("a", generation, report);
    }

    const APPS: [(&str, &str); 3] = [
        ("claude", "claude-code"),
        ("codex", "codex"),
        ("antigravity", "antigravity"),
    ];

    fn session_start(id: &str) -> serde_json::Value {
        json!({"hook_event_name": "SessionStart", "source": "startup", "session_id": id, "conversationId": id})
    }

    /// The review of #795: `cat notes.txt; claude`. What was printed before a hook names the harness was not it, as no
    /// harness runs a hook while the question it starts with is open. What it reports from then on is.
    #[tokio::test]
    async fn a_report_from_before_a_hook_names_the_harness_is_not_its_own() {
        for (agent, app) in APPS {
            let home = tempfile::tempdir().unwrap();
            for (why, st) in tabs_named_by_hooks(home.path()) {
                prints_a_wait(&st, app);
                event(&st, agent, session_start("s1")).await;
                let row = row_of(&st);
                assert_eq!(row.harness.as_deref(), Some(agent), "{why}");
                assert_eq!(row.live, None, "{why} {agent}");
                assert_eq!(row.attention, None, "{why} {agent}");
                assert!(!st.registry().awaits_answer("a"), "{why} {agent}");
                prints_a_wait(&st, app);
                assert!(row_of(&st).attention.is_some(), "{why} {agent}: its own");
            }
        }
    }

    /// As above, where StackADE's first word of the harness is no start: Antigravity's `--conversation` sends none, and a
    /// status line can come before it. The name alone drops what was printed.
    #[tokio::test]
    async fn a_report_from_before_another_hook_than_the_start_names_the_harness_is_not_its_own() {
        for (agent, app, line, name) in [
            ("antigravity", "antigravity", false, "PreInvocation"),
            ("antigravity", "antigravity", true, ""),
            ("claude", "claude-code", false, "UserPromptSubmit"),
            ("claude", "claude-code", true, ""),
            ("codex", "codex", false, "UserPromptSubmit"),
        ] {
            let home = tempfile::tempdir().unwrap();
            for (why, st) in tabs_named_by_hooks(home.path()) {
                prints_a_wait(&st, app);
                if line {
                    statusline(&st, agent, json!({"session_id": "s1"})).await;
                } else {
                    let first = json!({"hook_event_name": name, "session_id": "s1", "conversationId": "s1"});
                    event(&st, agent, first).await;
                }
                let row = row_of(&st);
                assert_eq!(row.harness.as_deref(), Some(agent), "{why} {name}");
                assert_eq!(row.attention, None, "{why} {agent} {name}");
                assert!(!st.registry().awaits_answer("a"), "{why} {agent} {name}");
                prints_a_wait(&st, app);
                assert!(row_of(&st).attention.is_some(), "{why} {agent} {name}: its own");
            }
        }
    }

    /// #799: Antigravity's status line runs on its first screens, where it has no conversation yet. What was reported by then
    /// is the question it starts with where the watcher has read it in the tab. Anywhere else that may be a printed file's,
    /// so the line drops it, as any harness's first hook does: in an administrator tab, whose processes the watcher can't
    /// read, inside WSL, and before the watcher has looked.
    #[tokio::test]
    async fn antigravitys_first_status_line_leaves_the_question_only_where_the_watcher_read_it() {
        let recorded = |text: &str| -> serde_json::Value { serde_json::from_str(text).unwrap() };
        let line = || {
            recorded(include_str!(
                "../../tests/fixtures/antigravity/statusline/1.6.4/authenticating.json"
            ))
        };
        let home = tempfile::tempdir().unwrap();
        let st = windows_shell_tab(home.path()).with_agy_version(Some("1.6.4".into()));
        let shows = |when: &str| {
            let row = row_of(&st);
            assert_eq!(row.harness.as_deref(), Some("antigravity"), "{when}");
            let words = row
                .live
                .map(|live| live.phrase)
                .or_else(|| row.attention.and_then(|a| a.message));
            assert_eq!(words.as_deref(), Some("Needs Permission"), "{when}");
            assert!(st.registry().awaits_answer("a"), "{when}");
        };
        shell_mark(&st, crate::pty::Mark::Executed);
        prints_a_wait(&st, "antigravity");
        watcher_reads(&st, Some("agy"), Some("antigravity"));
        shows("read by the watcher");
        statusline(&st, "antigravity", line()).await;
        shows("its first line");
        let next = include_str!("../../tests/fixtures/antigravity/statusline/1.6.4/initializing.json");
        statusline(&st, "antigravity", recorded(next)).await;
        shows("its next line");
        let unread = |reading: bool| {
            let st = windows_shell_tab(home.path()).with_agy_version(Some("1.6.4".into()));
            shell_mark(&st, crate::pty::Mark::Executed);
            if reading {
                let generation = st.registry().generation("a").unwrap();
                let nothing_read = crate::registry::Started::Unread;
                st.registry().set_read_foreground("a", generation, None, nothing_read);
            }
            st
        };
        let mut tabs = Vec::from(tabs_named_by_hooks(home.path()));
        tabs.push(("an administrator tab", unread(true)));
        tabs.push(("before the watcher's first look", unread(false)));
        for (why, st) in tabs {
            prints_a_wait(&st, "antigravity");
            statusline(&st, "antigravity", line()).await;
            assert_eq!(row_of(&st).harness.as_deref(), Some("antigravity"), "{why}");
            assert!(!st.registry().awaits_answer("a"), "{why}");
        }
    }

    /// #796 in a tab where only the hooks name the harness: a WSL tab, and `wsl` typed in a PowerShell tab. A hook and a
    /// report of one wait are one there too, in either order, and its reported end shows and opens nothing.
    #[tokio::test]
    async fn a_report_and_a_hook_are_one_wait_in_a_wsl_tab_too() {
        use crate::pty::{BlockedKind, ReportedState, StatusReport};
        for (agent, app, version) in [("claude", "claude-code", "2.1.302"), ("codex", "codex", "0.174.0")] {
            for report_first in [true, false] {
                let home = tempfile::tempdir().unwrap();
                let version = Some(version.to_string());
                let known = tabs_named_by_hooks(home.path()).map(|(why, st)| {
                    let st = st.with_wsl_version(version.clone());
                    (
                        why,
                        match agent {
                            "claude" => st.with_claude_version(version.clone()),
                            _ => st.with_codex_version(version.clone()),
                        },
                    )
                });
                for (why, st) in known {
                    let why = format!("{why} {agent}, report first: {report_first}");
                    let says = |state, kind| {
                        let generation = st.registry().generation("a").unwrap();
                        let report = StatusReport {
                            state,
                            kind,
                            id: None,
                            app: Some(app.into()),
                        };
                        st.registry().status_reported("a", generation, report);
                    };
                    let tool = |name: &str| json!({"hook_event_name": name, "session_id": "s1", "tool_name": "Bash", "tool_input": {"command": "npm test"}});
                    event(&st, agent, session_start("s1")).await;
                    says(ReportedState::Working, None);
                    event(&st, agent, tool("UserPromptSubmit")).await;
                    event(&st, agent, tool("PreToolUse")).await;
                    if report_first {
                        says(ReportedState::Blocked, Some(BlockedKind::Permission));
                    } else {
                        event(&st, agent, tool("PermissionRequest")).await;
                    }
                    let first = row_of(&st).live.expect(&why);
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                    if report_first {
                        event(&st, agent, tool("PermissionRequest")).await;
                    } else {
                        says(ReportedState::Blocked, Some(BlockedKind::Permission));
                    }
                    let both = row_of(&st).live.unwrap();
                    assert_eq!(both.state, LiveState::NeedsPermission, "{why}");
                    assert_eq!(both.since_ms, first.since_ms, "{why}");
                    assert_eq!(both.detail.as_deref(), Some("npm test"), "{why}");
                    says(ReportedState::Idle, None);
                    assert_eq!(row_of(&st).live.unwrap().state, LiveState::Idle, "{why}");
                    assert!(st.registry().awaits_answer("a"), "{why}");
                }
            }
        }
    }

    /// A harness that was killed says no end, and the shell in `wsl` marks no prompt, so its name stands until the next
    /// one starts: what was printed in between is not the next one's.
    #[tokio::test]
    async fn a_report_from_before_a_harness_starts_again_under_a_hooks_name_is_not_its_own() {
        for (agent, app) in APPS {
            let home = tempfile::tempdir().unwrap();
            for (why, st) in tabs_named_by_hooks(home.path()) {
                event(&st, agent, session_start("s1")).await;
                prints_a_wait(&st, app);
                // One that starts below it, in its turn, is not the one in front.
                event(
                    &st,
                    agent,
                    json!({"hook_event_name": "UserPromptSubmit", "session_id": "s1"}),
                )
                .await;
                event(&st, agent, session_start("below")).await;
                let below = row_of(&st).attention.is_some();
                event(&st, agent, session_start("s1")).await;
                assert_eq!(row_of(&st).attention, None, "{why} {agent}");
                assert!(!st.registry().awaits_answer("a"), "{why} {agent}");
                if agent != "antigravity" {
                    assert!(below, "{why} {agent}: the one below");
                }
            }
        }
    }

    /// Tab "a", which was the Sidebar Shell until just now. Codex CLI's session `s1` queued a question there, and no hook of
    /// it has come since the move, so nothing names the row's harness.
    struct Moved {
        st: AppState,
        /// One for all its hooks: each `router` starts work of its own beside the core's.
        app: axum::Router,
        /// A WSL shell that marks no prompt, where hooks name the harness; else PowerShell, where the watcher does.
        wsl: bool,
        /// The process the hooks come from.
        generation: u64,
        _home: tempfile::TempDir,
    }

    impl Moved {
        /// Not moved: a tab whose shell marks no command (Command Prompt). Codex CLI's session `s1` was started there with
        /// a message, which came before the watcher read it, and queued a question after.
        async fn typed_in_command_prompt() -> Self {
            let home = tempfile::tempdir().unwrap();
            let st = windows_shell_tab(home.path());
            let tab = Self {
                app: crate::server::router(st.clone()),
                generation: st.registry().generation("a").unwrap(),
                st,
                wsl: false,
                _home: home,
            };
            tab.run(&["s1 SessionStart", "s1 UserPromptSubmit", "reads codex"])
                .await;
            tab.run(&["s1 PreToolUse:queued", "s1 PostToolUse:queued"]).await;
            tab
        }

        async fn new(wsl: bool) -> Self {
            let home = tempfile::tempdir().unwrap();
            let st = if wsl {
                wsl_tab(home.path(), None, "2.1.302")
            } else {
                windows_shell_tab(home.path())
            };
            let app = crate::server::router(st.clone());
            let moved = Self {
                st,
                app,
                wsl,
                generation: 7,
                _home: home,
            };
            moved.again().await;
            moved
        }

        /// A new shell in place of the one before it, with a question of its own.
        async fn again(&self) {
            let reg = self.st.registry();
            reg.release("a");
            let shell = || crate::registry::Relaunch {
                elevated: false,
                profile_id: if self.wsl { "wsl-ubuntu" } else { "test" }.into(),
                agent: None,
                cwd: "C:/work".into(),
                mode: None,
                name: "A".into(),
                preset: None,
            };
            reg.open_panel("a", shell(), "C:/work".into(), 7, || None);
            self.run(&["s1 UserPromptSubmit", "s1 PreToolUse:queued", "s1 PostToolUse:queued"])
                .await;
            reg.adopt("a", shell(), "C:/work".into(), 7, || None);
            assert_eq!(row_of(&self.st).harness, None);
        }

        /// Runs `steps`: `reads claude` is what the watcher reads in front, and any other a hook of a session, whose first
        /// letter says the harness: `s1` and `s2` are Codex CLI's, `c1` Claude Code's, `g1` Antigravity's.
        async fn run(&self, steps: &[&str]) {
            for step in steps {
                match step.split_once(' ').unwrap() {
                    ("reads", "wsl.exe") => watcher_reads(&self.st, Some("wsl.exe"), None),
                    ("reads", agent) => watcher_sees(&self.st, Some(agent)),
                    (session, name) => self.hook(session, name).await,
                }
            }
        }

        async fn hook(&self, session: &str, name: &str) {
            use tower::ServiceExt;
            let agent = match &session[..1] {
                "c" => "claude",
                "g" => "antigravity",
                _ => "codex",
            };
            let (name, queued) = name.split_once(':').map_or((name, false), |(name, _)| (name, true));
            let tool = if queued { "request_user_input_async" } else { "Bash" };
            let body = json!({
                "hook_event_name": name, "session_id": session, "source": "startup", "cwd": "C:/work",
                "tool_name": tool, "tool_input": {"command": "npm test"}, "tool_use_id": tool, "stop_hook_active": false,
                "last_assistant_message": "Done.", "background_tasks": [], "conversationId": session,
                "rootConversationId": session, "invocationNum": 0, "fullyIdle": true, "stepIdx": 2, "error": "",
                "terminationReason": "NO_TOOL_CALL",
                "toolCall": {"name": "run_command", "args": {"CommandLine": "npm test"}},
            });
            let role = if name == "PermissionRequest" {
                "permission"
            } else {
                "event"
            };
            let request = axum::http::Request::builder()
                .method("POST")
                .uri("/v1/hook")
                .header(axum::http::header::HOST, "127.0.0.1:5555")
                .header(axum::http::header::AUTHORIZATION, "Bearer test-token")
                .header("x-stackade-role", role)
                .header("x-stackade-agent", agent)
                .header("x-stackade-tab", "a")
                .header("x-stackade-version", "0.0.0")
                .header("x-stackade-generation", self.generation.to_string())
                .body(axum::body::Body::from(serde_json::to_vec(&body).unwrap()))
                .unwrap();
            let res = self.app.clone().oneshot(request).await.unwrap();
            assert_eq!(res.status(), StatusCode::NO_CONTENT);
        }

        /// Whether the question stands: the row and the guard on StackADE's typing say the same of it, and so does what the
        /// window was last told.
        fn asks(&self, why: &str) -> bool {
            let told = self.st.registry().subscribe().borrow().sessions[0].live.clone();
            assert_eq!(told, row_of(&self.st).live, "{why}: told to the window");
            let shown = live_of(&self.st) == Some(LiveState::NeedsQuestion);
            assert_eq!(
                self.st.registry().awaits_answer("a"),
                shown,
                "{why}: the guard and the row"
            );
            shown
        }
    }

    /// #797: `wsl` typed in a PowerShell Sidebar Shell, and Codex CLI in it. Once the shell is a tab the watcher reads only
    /// `wsl.exe` there, so nothing names Codex CLI, and its own word ends the question all the same.
    #[tokio::test]
    async fn a_moved_question_ends_where_the_watcher_reads_only_wsl() {
        let tab = Moved::new(false).await;
        for over in ["UserPromptSubmit", "Stop", "Interrupt", "SessionEnd"] {
            tab.again().await;
            tab.run(&["reads wsl.exe", "s1 PreToolUse"]).await;
            assert!(tab.asks(over), "{over}: moved");
            tab.hook("s1", over).await;
            assert!(!tab.asks(over), "{over}");
            let row = row_of(&tab.st);
            assert_eq!(row.harness, None, "{over}: the row takes no other report of it");
            assert_eq!(row.live.unwrap().state, LiveState::Working, "{over}: as it was moved");
        }
    }

    /// #797: a WSL Sidebar Shell that marks no prompt. The first hook after the move is the end of a Codex CLI that quit,
    /// which names no harness.
    #[tokio::test]
    async fn a_moved_question_ends_with_a_codex_that_quits_in_a_wsl_shell() {
        let tab = Moved::new(true).await;
        assert!(tab.asks("moved"));
        tab.hook("s1", "SessionEnd").await;
        assert!(!tab.asks("it quit"));
        assert_eq!(row_of(&tab.st).harness, None);
    }

    /// The rows that follow the session that asked and didn't see its turn start: moved in that turn, and typed in Command
    /// Prompt. The session has spoken there since.
    async fn rows_that_missed_the_turns_start() -> [(&'static str, Moved); 3] {
        let tabs = [
            ("moved, WSL", Moved::new(true).await),
            ("moved, PowerShell", Moved::new(false).await),
            ("Command Prompt", Moved::typed_in_command_prompt().await),
        ];
        for (why, tab) in &tabs {
            if !tab.wsl {
                tab.run(&["reads codex"]).await;
            }
            tab.run(&["s1 PreToolUse"]).await;
            assert_eq!(row_of(&tab.st).harness.as_deref(), Some("codex"), "{why}");
            assert!(tab.asks(why), "{why}");
        }
        tabs
    }

    /// #797: a tool of the asking turn runs `codex exec`. The row knows of no turn that it could run in, so it takes that
    /// session for the next conversation; the question is back with the asking turn's next word all the same.
    #[tokio::test]
    async fn a_session_the_asking_turn_starts_hides_its_question_and_never_ends_it() {
        for (why, tab) in rows_that_missed_the_turns_start().await {
            for nested in ["s2 SessionStart", "s2 UserPromptSubmit"] {
                tab.run(&[nested]).await;
                assert!(!tab.asks(why), "{why}, {nested}");
            }
            for beside in ["s1 PostToolUse", "s2 Stop", "s2 SessionEnd", "s1 PreToolUse"] {
                tab.run(&[beside]).await;
                assert!(tab.asks(why), "{why}, {beside}");
            }
            tab.run(&["s1 Stop"]).await;
            assert!(!tab.asks(why), "{why}: its turn is over");
        }
    }

    /// #797: the asking turn failed without a word, and `/new` began the next conversation: the question is gone, and what
    /// that conversation asks is the row's, and closed to StackADE's typing, as on a row that had no question.
    #[tokio::test]
    async fn the_conversation_after_a_failed_asking_turn_has_the_row_and_its_own_waits() {
        for (why, tab) in rows_that_missed_the_turns_start().await {
            tab.run(&["s2 SessionStart", "s2 UserPromptSubmit"]).await;
            assert!(!tab.asks(why), "{why}: gone");
            tab.run(&["s2 PermissionRequest"]).await;
            assert!(tab.st.registry().awaits_answer("a"), "{why}: its request");
            assert_eq!(live_of(&tab.st), Some(LiveState::NeedsPermission), "{why}");
            tab.run(&["s2 PostToolUse", "s2 Stop"]).await;
            assert!(!tab.asks(why), "{why}: over");
            assert_eq!(live_of(&tab.st), Some(LiveState::Done), "{why}");
            // `hook` gives every session's question the same call id, as one that names none would have.
            tab.run(&["s2 UserPromptSubmit", "s2 PreToolUse:queued"]).await;
            assert!(tab.asks(why), "{why}: its own question");
            tab.run(&["s2 Stop"]).await;
            assert!(!tab.asks(why), "{why}: over with its turn");
        }
    }

    /// Each state of the row a queued question was moved to, as what makes it: hooks of other sessions, or `reads` and the
    /// harness the watcher reads. In a WSL tab hooks name the harness; in the others only the watcher does. In the last
    /// ones the row followed the session that asked, before the other one came.
    const MOVED_ROWS: [(bool, &[&str]); 21] = [
        (false, &[]),
        (false, &["reads claude"]),
        (false, &["reads codex"]),
        (false, &["c1 SessionStart", "c1 UserPromptSubmit"]),
        (false, &["c1 SessionStart", "c1 SessionEnd"]),
        (false, &["s2 SessionStart", "s2 UserPromptSubmit"]),
        (false, &["reads codex", "s2 SessionStart", "s2 UserPromptSubmit"]),
        (false, &["reads codex", "s2 SessionStart", "s2 SessionEnd"]),
        (true, &[]),
        // Named by an event that is no start, so nothing took the question's place.
        (true, &["c1 PreToolUse"]),
        (true, &["c1 SessionStart", "c1 UserPromptSubmit"]),
        // Named, and dropped again.
        (true, &["c1 PreToolUse", "c1 SessionEnd"]),
        (
            true,
            &["c1 SessionStart", "c1 UserPromptSubmit", "c1 Stop", "c1 SessionEnd"],
        ),
        // Antigravity says no end, so the row goes on naming it.
        (true, &["g1 PreInvocation", "g1 Stop"]),
        (true, &["s2 SessionStart", "s2 UserPromptSubmit"]),
        (
            true,
            &["s2 SessionStart", "s2 UserPromptSubmit", "s2 Stop", "s2 SessionEnd"],
        ),
        (true, &["s1 PreToolUse", "s2 SessionStart", "s2 UserPromptSubmit"]),
        (true, &["s1 PreToolUse", "s2 SessionStart", "s2 SessionEnd"]),
        (true, &["s1 PreToolUse", "c1 SessionStart", "c1 UserPromptSubmit"]),
        (
            false,
            &[
                "reads codex",
                "s1 PreToolUse",
                "s2 SessionStart",
                "s2 UserPromptSubmit",
                "s2 Stop",
            ],
        ),
        (
            false,
            &["reads codex", "s1 PreToolUse", "s2 SessionStart", "s2 SessionEnd"],
        ),
    ];

    /// #797: whatever harness the moved row names, or named and dropped, and whichever session it follows, the session that
    /// asked ends its question, straight away or after it said that its turn goes on.
    #[tokio::test]
    async fn a_moved_question_ends_with_its_own_session_whatever_the_row_names() {
        let tabs = [Moved::new(false).await, Moved::new(true).await];
        for (wsl, steps) in MOVED_ROWS {
            let tab = &tabs[usize::from(wsl)];
            for over in ["UserPromptSubmit", "Stop", "Interrupt", "SessionStart", "SessionEnd"] {
                for speaks in [true, false] {
                    let why = format!("WSL: {wsl}, {steps:?}, speaks: {speaks}, {over}");
                    tab.again().await;
                    tab.run(steps).await;
                    if speaks {
                        tab.hook("s1", "PostToolUse").await;
                        assert!(tab.asks(&why), "{why}: it goes on");
                    }
                    tab.hook("s1", over).await;
                    assert!(!tab.asks(&why), "{why}");
                    tab.hook("s1", "PreToolUse").await;
                    assert!(!tab.asks(&why), "{why}: for good");
                }
            }
        }
    }

    /// #797: nothing that another session sends ends it, the first one's own next word aside, in each of those rows: a
    /// session that started hides it, and it is back.
    #[tokio::test]
    async fn no_other_sessions_event_ends_a_moved_question() {
        let tabs = [Moved::new(false).await, Moved::new(true).await];
        for (wsl, steps) in MOVED_ROWS {
            let tab = &tabs[usize::from(wsl)];
            for other in ["s2", "c1", "g1"] {
                for name in ["PreToolUse", "Stop", "Interrupt", "SessionEnd"] {
                    let why = format!("WSL: {wsl}, {steps:?}, {other} {name}");
                    tab.again().await;
                    tab.run(steps).await;
                    tab.hook("s1", "PostToolUse").await;
                    tab.hook(other, name).await;
                    // Also where that one had the row, and its status went with it.
                    assert!(tab.asks(&why), "{why}");
                    tab.hook("s1", "PostToolUse").await;
                    assert!(tab.asks(&why), "{why}: its turn goes on");
                }
            }
        }
    }

    /// #797: the asking turn's permission request brings a hidden question back also where the row takes no request of it,
    /// and the row then says the question at once.
    #[tokio::test]
    async fn a_moved_question_is_back_with_a_request_the_row_doesnt_take() {
        for first in ["reads wsl.exe", "reads claude"] {
            let tab = Moved::new(false).await;
            tab.run(&[first, "s2 SessionStart"]).await;
            assert!(!tab.asks(first), "{first}: hidden");
            tab.hook("s1", "PermissionRequest").await;
            assert!(tab.asks(first), "{first}");
        }
    }

    /// #797: Codex CLI reports that the turn failed, which no hook says, on a row that names another harness: the question
    /// is off the row at once, and off the guard with the next key, as on a row of its own. The other's report says nothing.
    #[tokio::test]
    async fn a_moved_question_is_over_once_its_harness_reports_so_whatever_the_row_names() {
        for (wsl, steps) in MOVED_ROWS {
            let tab = Moved::new(wsl).await;
            tab.run(steps).await;
            tab.hook("s1", "PostToolUse").await;
            for (app, over) in [("claude-code", false), ("antigravity", false), ("codex", true)] {
                let why = format!("WSL: {wsl}, {steps:?}, {app}");
                // The last key is known by its millisecond.
                tokio::time::sleep(Duration::from_millis(5)).await;
                for state in [crate::pty::ReportedState::Working, crate::pty::ReportedState::Error] {
                    let report = crate::pty::StatusReport {
                        state,
                        kind: None,
                        id: None,
                        app: Some(app.into()),
                    };
                    tab.st.registry().status_reported("a", 7, report);
                }
                let shown = live_of(&tab.st) == Some(LiveState::NeedsQuestion);
                assert_eq!(!shown, over, "{why}");
                assert!(tab.st.registry().awaits_answer("a"), "{why}: a report opens nothing");
                tab.st.registry().note_typed("a", crate::registry::Typed::Text);
                assert_eq!(!tab.st.registry().awaits_answer("a"), over, "{why}");
            }
        }
    }

    /// #797: another session finished its turn on the row while the question showed before it. That turn counts as the
    /// question goes with its own turn. The asker's next message ends the question too, but its turn goes on, so nothing is
    /// counted then, nor with what the harness reports next.
    #[tokio::test]
    async fn a_turn_that_finished_behind_a_moved_question_counts_once_the_asking_turn_is_over() {
        let tab = Moved::new(true).await;
        let finished = || row_of(&tab.st).turns.finished;
        let behind: [&[&str]; 2] = [
            &["c1 PreToolUse", "c1 Stop"],
            &["s2 SessionStart", "s2 UserPromptSubmit", "s1 PostToolUse", "s2 Stop"],
        ];
        for steps in behind {
            for (over, counts) in [
                ("Stop", 1),
                ("Interrupt", 1),
                ("SessionStart", 1),
                ("SessionEnd", 1),
                ("UserPromptSubmit", 0),
            ] {
                let why = format!("{steps:?}, {over}");
                if over == "SessionStart" && steps[0] == "s2 SessionStart" {
                    // It takes the row back from the other Codex CLI session, whose status goes, as on any row.
                    continue;
                }
                tab.again().await;
                tab.run(steps).await;
                // Claude Code's Done is held for a moment.
                tab.st.registry().settle_done(Reporter {
                    generation: Some(7),
                    ..Reporter::from("a")
                });
                assert!(tab.asks(&why), "{why}");
                assert_eq!(finished(), 0, "{why}: behind the question");
                tab.hook("s1", over).await;
                assert_eq!(live_of(&tab.st), Some(LiveState::Done), "{why}");
                assert_eq!(finished(), counts, "{why}");
                let report = crate::pty::StatusReport {
                    state: crate::pty::ReportedState::Working,
                    kind: None,
                    id: None,
                    app: Some("codex".into()),
                };
                tab.st.registry().status_reported("a", 7, report);
                tab.hook("s1", "PostToolUse").await;
                assert_eq!(finished(), counts, "{why}: once");
            }
        }
    }

    /// #797: with a harness's live status switched off its question shows on no row, with a status under it or none, and no
    /// question shows on the row of a harness whose own is off. StackADE's typing stays closed until the question is over.
    #[tokio::test]
    async fn a_moved_question_shows_nowhere_with_live_status_off_and_keeps_the_guard() {
        const ALONE: &[&str] = &["c1 PreToolUse", "c1 SessionEnd", "s1 PreToolUse"];
        let tab = Moved::new(true).await;
        let switch_off = |harnesses: &[&str]| {
            let off: Vec<String> = harnesses.iter().map(|h| h.to_string()).collect();
            tab.st.0.settings.lock().unwrap().status_off = off.clone();
            tab.st.registry().live_status_off(&off);
        };
        for (steps, off, next, says) in [
            (ALONE, "codex", "s1 PostToolUse", None),
            (&["c1 PreToolUse"], "codex", "s1 PostToolUse", Some(LiveState::Working)),
            (ALONE, "claude", "c2 PreToolUse", Some(LiveState::NeedsQuestion)),
            (&["c1 PreToolUse", "c1 SessionEnd"], "claude", "c2 PreToolUse", None),
        ] {
            let why = format!("{steps:?}, {off} off");
            tab.again().await;
            tab.run(steps).await;
            assert!(tab.asks(&why), "{why}: before");
            switch_off(&[off]);
            tab.run(&[next]).await;
            assert_eq!(live_of(&tab.st), says, "{why}");
            assert!(tab.st.registry().awaits_answer("a"), "{why}: the guard");
            switch_off(&[]);
            assert!(tab.asks(&why), "{why}: on again");
            switch_off(&[off]);
            tab.run(&["s1 Stop"]).await;
            assert!(!tab.st.registry().awaits_answer("a"), "{why}: over");
            switch_off(&[]);
        }
    }

    /// #797: a Restart ends it with the process it was asked in, whose late hooks bring nothing back.
    #[tokio::test]
    async fn a_moved_question_goes_with_a_restart() {
        for wsl in [false, true] {
            let tab = Moved::new(wsl).await;
            tab.st.registry().begin_restart("a", None).unwrap();
            assert!(!tab.st.registry().awaits_answer("a"), "{wsl}");
            tab.run(&["s1 PostToolUse", "s1 PreToolUse:queued"]).await;
            assert!(!tab.asks("the old process"), "{wsl}");
        }
    }

    /// A reading that couldn't read the chain names the row's program from the typed line alone: it is never what a
    /// hook's name is given over, so the name stays over what the watcher last read the shell start (`wsl.exe`), and
    /// such a reading takes nothing from it.
    #[tokio::test]
    async fn a_hooks_name_is_never_given_over_a_program_from_the_typed_line() {
        let home = tempfile::tempdir().unwrap();
        let st = windows_shell_tab(home.path());
        shell_mark(&st, crate::pty::Mark::Executed);
        watcher_reads_chain(&st, &["wsl.exe"], None);
        let generation = st.registry().generation("a").unwrap();
        let typed = || {
            Some(stackade_protocol::api::Foreground {
                program: "python".into(),
                command_line: Some("python x.py".into()),
                agent: None,
            })
        };
        st.registry()
            .set_read_foreground("a", generation, typed(), crate::registry::Started::Unread);
        event(
            &st,
            "claude",
            json!({"hook_event_name": "UserPromptSubmit", "session_id": "s1"}),
        )
        .await;
        st.registry()
            .set_read_foreground("a", generation, typed(), crate::registry::Started::Unread);
        let typed_again = row_of(&st);
        watcher_reads_chain(&st, &["wsl.exe", "wslhost.exe"], None);
        let read = row_of(&st);
        assert_eq!(typed_again.harness.as_deref(), Some("claude"));
        assert_eq!(read.harness.as_deref(), Some("claude"));
    }

    /// A hook's name stays while what the shell started stays in front, whatever runs below it: a `bun` that runs the
    /// harness, or `wsl` typed in a PowerShell tab, starts tool children (`bash`, `git`, an MCP server, `wslhost`, the
    /// bridge itself through interop) that come and go as the deepest process. Another program the shell starts still
    /// takes the name. A `bun` the watcher reads before any hook is another program in front, whose harness the watcher
    /// names by its script (the owner's rule 2 of 2026-12-10, #478): here the hook names it before that first reading,
    /// as the owner's ruling on #422 keeps. `wsl.exe` hides its harness from the watcher, so a hook names it after.
    #[tokio::test]
    async fn a_hooks_name_stays_while_what_the_shell_started_stays_in_front_whatever_runs_below_it() {
        for (started, below, hook_first) in [("bun.exe", "bash.exe", true), ("wsl.exe", "wslhost.exe", false)] {
            let home = tempfile::tempdir().unwrap();
            let st = windows_shell_tab(home.path());
            shell_mark(&st, crate::pty::Mark::Executed);
            if !hook_first {
                watcher_reads_chain(&st, &[started], None);
            }
            event(
                &st,
                "claude",
                json!({"hook_event_name": "UserPromptSubmit", "session_id": "s1", "cwd": "C:/work/tree"}),
            )
            .await;
            if hook_first {
                watcher_reads_chain(&st, &[started], None);
            }
            let named = row_of(&st);
            watcher_reads_chain(&st, &[started, below], None);
            let below_it = row_of(&st);
            watcher_reads_chain(&st, &[started, "git.exe"], None);
            watcher_reads_chain(&st, &[started, "stackade-hook.exe"], None);
            watcher_reads_chain(&st, &[started], None);
            let kept = row_of(&st);
            watcher_reads_chain(&st, &["python.exe"], None);
            let gone = row_of(&st);
            assert_eq!(named.harness.as_deref(), Some("claude"), "{started}");
            assert_eq!(below_it.harness.as_deref(), Some("claude"), "{started} over {below}");
            assert_eq!(
                below_it.current_dir.as_deref(),
                Some("C:/work/tree"),
                "{started} over {below}"
            );
            assert_eq!(below_it.live, named.live, "{started} over {below}");
            assert_eq!(kept.harness.as_deref(), Some("claude"), "{started}");
            assert_eq!(kept.live, named.live, "{started}");
            assert_eq!(gone.harness, None, "{started}");
            assert_eq!(gone.live, None, "{started}");
        }
    }

    /// The watcher names a tab's harness wherever it can, and a supported harness's hooks name it before the watcher's
    /// first read: a harness started in another folder (`codex -C C:\dev\x`, or `Set-Location x; claude`) shows that
    /// folder from its start report on, and keeps it once the watcher names it. Its session's end puts the shell's
    /// directory back, and the watcher takes the harness when it sees the process go.
    #[tokio::test]
    async fn on_a_tab_the_watcher_sees_a_harnesss_start_report_names_it_and_moves_the_directory_at_once() {
        for agent in ["claude", "codex"] {
            let home = tempfile::tempdir().unwrap();
            let st = windows_shell_tab(home.path());
            shell_mark(&st, crate::pty::Mark::Executed);
            let report = |name: &str| json!({"hook_event_name": name, "session_id": "s1", "cwd": "C:/work/tree"});
            event(&st, agent, report("SessionStart")).await;
            let before_watcher = row_of(&st);
            watcher_sees(&st, Some(agent));
            let watched = row_of(&st);
            event(&st, agent, report("UserPromptSubmit")).await;
            let running = row_of(&st);
            event(&st, agent, report("SessionEnd")).await;
            let ended = row_of(&st);
            watcher_sees(&st, None);
            let back = row_of(&st);
            assert_eq!(before_watcher.harness.as_deref(), Some(agent), "{agent}");
            assert_eq!(before_watcher.current_dir.as_deref(), Some("C:/work/tree"), "{agent}");
            assert_eq!(watched.harness.as_deref(), Some(agent), "{agent}");
            assert_eq!(watched.current_dir.as_deref(), Some("C:/work/tree"), "{agent}");
            assert_eq!(running.current_dir.as_deref(), Some("C:/work/tree"), "{agent}");
            assert_eq!(ended.current_dir.as_deref(), Some("C:/work"), "{agent}");
            assert_eq!(back.harness, None, "{agent}");
            assert_eq!(back.current_dir.as_deref(), Some("C:/work"), "{agent}");
        }
    }

    /// Where the watcher sees the tab's processes, a name a hook gave the tab goes once the watcher reads another program
    /// in front than the one the name was given over: a harness that quit without its end report (a crash, a closed
    /// console) is gone from the row when `python` runs. That holds in a shell tab and in the shell a launched harness
    /// returned to, where nothing else would take it. While the watcher reads nothing in front, as it did when the hook
    /// named the harness, the name stays, as the owner ruled on #408. Since the owner's rule 2 of 2026-12-10 (#478) a
    /// hook names the harness only in a shell that sends an Executed mark: in cmd (`start /b claude -p`) it waits for
    /// the watcher (`claude_code_waits_for_the_watcher_where_its_hook_cant_tell_it_is_in_front`).
    #[tokio::test]
    async fn a_name_a_hook_gave_a_watched_tab_goes_when_the_watcher_reads_another_program() {
        let start = json!({"hook_event_name": "SessionStart", "session_id": "s1", "cwd": "C:/work/tree"});
        let cases: [(&str, TabIn, Option<&str>, bool); 4] = [
            ("a shell tab, nothing in front", windows_shell_tab, None, true),
            (
                "a shell tab, python in front",
                windows_shell_tab,
                Some("python.exe"),
                false,
            ),
            (
                "a launched tab's shell, nothing in front",
                |home| returned_to_shell(home, "codex"),
                None,
                true,
            ),
            (
                "a launched tab's shell, python in front",
                |home| returned_to_shell(home, "codex"),
                Some("python.exe"),
                false,
            ),
        ];
        for (case, tab, program, stays) in cases {
            let home = tempfile::tempdir().unwrap();
            let st = tab(home.path());
            shell_mark(&st, crate::pty::Mark::Executed);
            event(&st, "claude", start.clone()).await;
            let named = row_of(&st);
            watcher_reads(&st, program, None);
            let read = row_of(&st);
            event(&st, "claude", json!({"hook_event_name": "Stop", "session_id": "s1"})).await;
            assert_eq!(named.harness.as_deref(), Some("claude"), "{case}");
            if stays {
                assert_eq!(read.harness.as_deref(), Some("claude"), "{case}");
                assert_eq!(read.current_dir.as_deref(), Some("C:/work/tree"), "{case}");
                assert_eq!(read.live, named.live, "{case}");
                continue;
            }
            assert_eq!(read.harness, None, "{case}");
            assert_eq!(
                read.foreground.map(|f| f.program),
                program.map(str::to_string),
                "{case}"
            );
            assert_eq!(read.current_dir.as_deref(), Some("C:/work"), "{case}");
            assert_eq!(read.live, None, "{case}");
        }
    }

    /// Where the watcher sees the tab's processes but can't name the harness (`wsl` typed in a PowerShell tab, then
    /// `claude` inside it), a hook's name stays while the program in front is the one that was there when the hook
    /// named it, as the owner ruled on #408: such a reading takes neither the name nor the live status, the attention
    /// or a held Done. Another program taking the front still takes them all.
    #[tokio::test]
    async fn a_hooks_name_stays_while_the_program_it_was_given_over_stays_in_front() {
        let home = tempfile::tempdir().unwrap();
        let st = windows_shell_tab(home.path());
        shell_mark(&st, crate::pty::Mark::Executed);
        watcher_reads(&st, Some("wsl.exe"), None);
        event(
            &st,
            "claude",
            json!({"hook_event_name": "UserPromptSubmit", "session_id": "s1"}),
        )
        .await;
        // The harness asks in its own terminal: the row needs the person.
        st.registry().agent_prompt("a", true);
        let mut done = row_of(&st).live.expect("the prompt's status");
        done.state = LiveState::Done;
        assert!(st.registry().hold_done("a", done));
        let named = row_of(&st);
        watcher_reads(&st, Some("wsl.exe"), None);
        watcher_reads(&st, Some("WSL.EXE"), None);
        let kept = row_of(&st);
        st.registry().settle_done("a");
        let settled = row_of(&st);
        watcher_reads(&st, Some("python.exe"), None);
        let gone = row_of(&st);
        assert_eq!(named.harness.as_deref(), Some("claude"));
        assert!(named.attention.is_some());
        assert_eq!(kept.harness.as_deref(), Some("claude"));
        assert_eq!(kept.name, named.name);
        assert_eq!(kept.live, named.live);
        assert_eq!(kept.attention, named.attention);
        assert_eq!(settled.live.map(|l| l.state), Some(LiveState::Done), "the held Done");
        assert_eq!(gone.harness, None);
        assert_eq!(gone.foreground.map(|f| f.program).as_deref(), Some("python.exe"));
        assert_eq!(gone.live, None);
        assert_eq!(gone.attention, None);
    }

    /// On a tab launched as one harness, another that takes its place (the person quit Claude Code and typed `codex`)
    /// may report before the watcher names it: the directory in that first report becomes the tab's once the watcher
    /// does, not only from its next report on.
    #[tokio::test]
    async fn a_displacing_harnesss_first_report_moves_the_tab_once_it_names_the_row() {
        let home = tempfile::tempdir().unwrap();
        let st = returned_to_shell(home.path(), "claude");
        // The launched Claude Code runs: it has not returned to its shell.
        let relaunch = st.registry().begin_restart("a", None).unwrap();
        st.registry().process_started("a", relaunch.1);
        let start = json!({"hook_event_name": "SessionStart", "session_id": "c1", "cwd": "C:/work/codex"});
        event(&st, "codex", start).await;
        let before = row_of(&st);
        st.registry()
            .set_displacing_agent("a", relaunch.1, Some("codex".into()));
        let displaced = row_of(&st);
        assert_eq!(before.current_dir.as_deref(), Some("C:/work"));
        assert_eq!(displaced.harness.as_deref(), Some("codex"));
        assert_eq!(displaced.current_dir.as_deref(), Some("C:/work/codex"));
    }

    /// A run of the same harness below the one in front (Claude Code's Bash tool running `claude -p` from a subfolder)
    /// shares the tab's id: its reports neither move the tab's directory nor, with its end, end the outer harness, take
    /// its name or the status it reported. In a WSL tab, a shell tab the watcher reads and a tab launched as the harness.
    #[tokio::test]
    async fn a_nested_run_of_the_same_harness_neither_moves_nor_ends_the_outer_one() {
        let cases: [(&str, TabIn, &str); 3] = [
            ("a WSL tab", |home| wsl_tab(home, None, "2.1.302"), "/home/me/a"),
            ("a watched shell tab", windows_shell_tab, "C:/work/a"),
            ("a launched tab", |home| returned_to_shell(home, "claude"), "C:/work/a"),
        ];
        for (case, tab, outer) in cases {
            let home = tempfile::tempdir().unwrap();
            let st = tab(home.path());
            if case == "a launched tab" {
                // The launched Claude Code runs: it has not returned to its shell.
                let generation = st.registry().generation("a").unwrap();
                let relaunch = st.registry().begin_restart("a", None).unwrap();
                assert!(relaunch.1 > generation);
                st.registry().process_started("a", relaunch.1);
            } else {
                shell_mark(&st, crate::pty::Mark::Executed);
            }
            let report = |name: &str, session: &str, cwd: &str| json!({"hook_event_name": name, "session_id": session, "cwd": cwd});
            event(&st, "claude", report("SessionStart", "outer", outer)).await;
            if case == "a watched shell tab" {
                watcher_sees(&st, Some("claude"));
            }
            event(&st, "claude", report("UserPromptSubmit", "outer", outer)).await;
            let inner = format!("{outer}/sub");
            for name in ["SessionStart", "UserPromptSubmit", "SessionEnd"] {
                event(&st, "claude", report(name, "inner", &inner)).await;
            }
            let row = row_of(&st);
            assert_eq!(row.harness.as_deref(), Some("claude"), "{case}");
            assert_eq!(row.current_dir.as_deref(), Some(outer), "{case}");
            assert_eq!(row.live.map(|l| l.state), Some(LiveState::Working), "{case}");
            event(&st, "claude", report("SessionEnd", "outer", outer)).await;
            assert_ne!(
                row_of(&st).current_dir.as_deref(),
                Some(outer),
                "{case}: the outer one's end"
            );
        }
    }

    /// The owner's ruling of 2026-12-09 (#423): a tab runs one conversation of a harness at a time, so a new one that
    /// starts between turns of the one the tab follows, without that one's end (Codex's `/new`, `/clear` and `/resume`;
    /// Antigravity, which has no end hook), ends the old one and is the tab's: its directory is the tab's, its end gives
    /// the tab back to the shell, and the old one's late word moves nothing. Claude Code ends the old one first. One
    /// that starts in a turn runs below it (Claude Code's Bash tool running `claude -p`). Per harness, in a WSL tab, where
    /// only hooks name the harness, and with a version StackADE has no status for (Codex 0.162.0), since the turns are
    /// read from the hooks' own events. A turn the person interrupted ends it as a `Stop` does: Codex sends `Interrupt` and
    /// no `Stop`, and Claude Code's failed turn sends `StopFailure`; neither then sends the old one's end.
    #[tokio::test]
    async fn a_new_conversation_between_turns_ends_the_old_one_and_is_the_tabs() {
        for (agent, version, turn_end) in [
            ("claude", "2.1.302", "Stop"),
            ("claude", "2.1.302", "StopFailure"),
            ("codex", "0.163.0", "Stop"),
            ("codex", "0.163.0", "Interrupt"),
            ("codex", "0.162.0", "Stop"),
            ("antigravity", "1.4.7", "Stop"),
        ] {
            let home = tempfile::tempdir().unwrap();
            let st = wsl_tab(home.path(), None, version);
            shell_mark(&st, crate::pty::Mark::Executed);
            // A turn starts, and says where `agent` works: Antigravity's first model call and its status line, the
            // others' prompt.
            let works = async |session: &str, cwd: &str| {
                if agent == "antigravity" {
                    let call =
                        json!({"hook_event_name": "PreInvocation", "conversationId": session, "invocationNum": 0});
                    event(&st, agent, call).await;
                    statusline(&st, agent, json!({"session_id": session, "cwd": cwd})).await;
                } else {
                    let body = json!({"hook_event_name": "UserPromptSubmit", "session_id": session, "cwd": cwd});
                    event(&st, agent, body).await;
                }
            };
            let start = |session: &str, cwd: &str| match agent {
                "antigravity" => json!({"hook_event_name": "SessionStart", "conversationId": session}),
                _ => json!({"hook_event_name": "SessionStart", "session_id": session, "cwd": cwd}),
            };
            let ends = |name: &str, session: &str| match agent {
                "antigravity" => json!({"hook_event_name": name, "conversationId": session}),
                _ => json!({"hook_event_name": name, "session_id": session}),
            };
            let stop = |session: &str| ends("Stop", session);
            event(&st, agent, start("one", "/home/me/a")).await;
            works("one", "/home/me/a").await;
            // In the turn: a run below it, which neither ends it nor moves the tab.
            event(&st, agent, start("inner", "/home/me/inner")).await;
            works("inner", "/home/me/inner").await;
            event(&st, agent, stop("inner")).await;
            let nested = row_of(&st);
            assert_eq!(nested.harness.as_deref(), Some(agent), "{agent} {version}: nested");
            assert_eq!(
                nested.current_dir.as_deref(),
                Some("/home/me/a"),
                "{agent} {version}: nested"
            );
            event(&st, agent, ends(turn_end, "one")).await;
            if agent == "claude" && turn_end == "Stop" {
                event(
                    &st,
                    agent,
                    json!({"hook_event_name": "SessionEnd", "session_id": "one"}),
                )
                .await;
            }
            event(&st, agent, start("two", "/home/me/b")).await;
            works("two", "/home/me/b").await;
            let switched = row_of(&st);
            assert_eq!(switched.harness.as_deref(), Some(agent), "{agent} after {turn_end}");
            assert_eq!(
                switched.current_dir.as_deref(),
                Some("/home/me/b"),
                "{agent} after {turn_end}"
            );
            // The old one's late word (Codex sends its end at quit, if ever) moves nothing.
            works("one", "/home/me/a").await;
            if agent == "codex" {
                event(
                    &st,
                    agent,
                    json!({"hook_event_name": "SessionEnd", "session_id": "one"}),
                )
                .await;
            }
            let late = row_of(&st);
            assert_eq!(late.harness.as_deref(), Some(agent), "{agent}: the old one's late word");
            assert_eq!(
                late.current_dir.as_deref(),
                Some("/home/me/b"),
                "{agent}: the old one's late word"
            );
            if agent != "antigravity" {
                event(
                    &st,
                    agent,
                    json!({"hook_event_name": "SessionEnd", "session_id": "two"}),
                )
                .await;
                let back = row_of(&st);
                assert_eq!(back.harness, None, "{agent}: the new one's end");
                assert_eq!(
                    back.current_dir.as_deref(),
                    Some("C:/work"),
                    "{agent}: the new one's end"
                );
            }
        }
        // In a tab launched as Codex, which still runs: the new conversation is the one the tab follows.
        let home = tempfile::tempdir().unwrap();
        let st = returned_to_shell(home.path(), "codex");
        let (_, generation) = st.registry().begin_restart("a", None).unwrap();
        st.registry().process_started("a", generation);
        let report =
            |name: &str, session: &str, cwd: &str| json!({"hook_event_name": name, "session_id": session, "cwd": cwd});
        event(&st, "codex", report("SessionStart", "one", "C:/work/a")).await;
        event(&st, "codex", report("UserPromptSubmit", "one", "C:/work/a")).await;
        event(&st, "codex", report("Stop", "one", "C:/work/a")).await;
        event(&st, "codex", report("SessionStart", "two", "C:/work/b")).await;
        event(&st, "codex", report("UserPromptSubmit", "one", "C:/work/a")).await;
        let row = row_of(&st);
        assert_eq!(row.harness.as_deref(), Some("codex"));
        assert_eq!(row.current_dir.as_deref(), Some("C:/work/b"));
    }

    /// #689: a session that runs below the one in front (its Bash tool's `claude -p` or `codex exec`) never becomes the
    /// tab's latest conversation, which "Copy resume command", Resume and Restart read, also when it ends after the turn
    /// it was started in. It is recorded as one of the tab's all the same.
    #[tokio::test]
    async fn a_session_below_the_one_in_front_is_never_the_tabs_latest_conversation() {
        const FRONT: &str = "00000000-0000-4000-8000-00000000000a";
        const BELOW: &str = "00000000-0000-4000-8000-00000000000b";
        for agent in ["claude", "codex"] {
            let home = tempfile::tempdir().unwrap();
            let st = settling_shell_tab(home.path());
            st.history().set_settle(Duration::from_millis(60));
            shell_mark(&st, crate::pty::Mark::Executed);
            let says = async |id: &str, name: &str| {
                let file = match agent {
                    "codex" => format!("rollout-2026-12-26T03-41-46-{id}.jsonl"),
                    _ => format!("{id}.jsonl"),
                };
                // The latest is told by the millisecond.
                tokio::time::sleep(Duration::from_millis(5)).await;
                std::fs::write(home.path().join(&file), "{}\n").unwrap();
                let body = json!({
                    "hook_event_name": name, "session_id": id, "cwd": home.path(), "source": "startup",
                    "transcript_path": home.path().join(file),
                });
                event(&st, agent, body).await;
            };
            let latest = || st.history().latest_for_tab_of("a", agent).unwrap().session_id;
            for name in ["SessionStart", "UserPromptSubmit"] {
                says(FRONT, name).await;
            }
            for name in ["SessionStart", "UserPromptSubmit", "Stop"] {
                says(BELOW, name).await;
                assert_eq!(latest(), FRONT, "{agent}: {name} in the turn");
            }
            says(FRONT, "Stop").await;
            says(BELOW, "Stop").await;
            assert_eq!(latest(), FRONT, "{agent}: after the turn");
            // The copies the turns' ends asked for carry the times of those ends.
            while !st.history().is_idle() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert_eq!(latest(), FRONT, "{agent}: after the copies");
            // The index is rebuilt from the sidecars.
            let kept = |id: &str| {
                crate::history::archive::read_meta(home.path(), agent, id)
                    .unwrap()
                    .unwrap()
            };
            assert!(kept(FRONT).updated_ms > kept(BELOW).updated_ms, "{agent}");
            let below = st.history().get(agent, BELOW).unwrap().unwrap();
            assert_eq!(below.tab_id, "a", "{agent}");
            assert_eq!(below.previous_in_tab.as_deref(), Some(FRONT), "{agent}");
        }
    }

    /// #689: an empty id names no session, so a status line that names none, sent from the background of the shell,
    /// refuses nothing of the Antigravity started in front of it next.
    #[tokio::test]
    async fn a_status_line_with_an_empty_id_is_no_background_session() {
        use crate::pty::Mark;
        let home = tempfile::tempdir().unwrap();
        let st = wsl_tab(home.path(), None, "1.6.4");
        let line = || json!({"session_id": "", "cwd": "/home/me"});
        shell_mark(&st, Mark::Executed);
        shell_mark(&st, Mark::Finished(Some(0)));
        statusline(&st, "antigravity", line()).await;
        assert_eq!(row_of(&st).harness, None);
        shell_mark(&st, Mark::Executed);
        statusline(&st, "antigravity", line()).await;
        assert_eq!(row_of(&st).harness.as_deref(), Some("antigravity"));
    }

    /// #689: only Antigravity leaves a picked conversation unannounced. Claude Code and Codex send a start for one, so a
    /// prompt of another session with none, between turns of the one the tab follows, is still no pick (#478: a
    /// background `claude -p` sends several prompts), in a WSL tab and in one launched as the harness.
    #[tokio::test]
    async fn a_prompt_of_another_claude_code_or_codex_session_between_turns_takes_nothing_over() {
        for (agent, version) in [("claude", "2.1.302"), ("codex", "0.163.0")] {
            for launched in [None, Some(agent)] {
                let home = tempfile::tempdir().unwrap();
                let st = wsl_tab(home.path(), launched, version).with_done_settle(SETTLE);
                shell_mark(&st, crate::pty::Mark::Executed);
                let front = vec![a_start(agent, "one"), a_prompt(agent, "one"), a_stop(agent, "one")];
                post_run(&st, agent, front).await;
                let before = row_of(&st);
                assert_eq!(live_of(&st), Some(LiveState::Done), "{agent}, {launched:?}");
                post_run(&st, agent, vec![a_prompt(agent, "two"), a_stop(agent, "two")]).await;
                assert_eq!(row_of(&st), before, "{agent}, {launched:?}");
            }
        }
    }

    /// A Codex hook body as Codex 0.163.0 sent it.
    fn codex_hook(name: &str) -> serde_json::Value {
        let text = match name {
            "SessionStart" => include_str!("../../tests/fixtures/codex/hooks/0.163.0/SessionStart.json"),
            "UserPromptSubmit" => include_str!("../../tests/fixtures/codex/hooks/0.163.0/UserPromptSubmit.json"),
            "SessionEnd" => include_str!("../../tests/fixtures/codex/hooks/0.163.0/SessionEnd.json"),
            _ => unreachable!("no fixture for {name}"),
        };
        serde_json::from_str(text).unwrap()
    }

    /// Codex's own hooks report its start, its directory and its end, as it sent them: in a shell tab its start names
    /// the row and moves it to the directory Codex works in, and its end gives the tab back to the shell; in a tab
    /// launched as Codex the directory follows it too, and the row shows Ended.
    #[tokio::test]
    async fn codexs_hooks_report_its_start_directory_and_end() {
        let dir = codex_hook("SessionStart")["cwd"].as_str().unwrap().to_string();
        for launched in [false, true] {
            let home = tempfile::tempdir().unwrap();
            let st = if launched {
                let st = returned_to_shell(home.path(), "codex");
                let (_, generation) = st.registry().begin_restart("a", None).unwrap();
                st.registry().process_started("a", generation);
                st
            } else {
                let st = windows_shell_tab(home.path());
                shell_mark(&st, crate::pty::Mark::Executed);
                st
            };
            event(&st, "codex", codex_hook("SessionStart")).await;
            let started = row_of(&st);
            event(&st, "codex", codex_hook("UserPromptSubmit")).await;
            let running = row_of(&st);
            event(&st, "codex", codex_hook("SessionEnd")).await;
            let ended = row_of(&st);
            let case = if launched { "launched" } else { "shell" };
            assert_eq!(started.harness.as_deref(), Some("codex"), "{case}");
            assert_eq!(started.current_dir.as_deref(), Some(dir.as_str()), "{case}");
            assert_eq!(running.live.map(|l| l.state), Some(LiveState::Working), "{case}");
            assert_eq!(ended.current_dir.as_deref(), Some("C:/work"), "{case}");
            if launched {
                assert_eq!(ended.harness.as_deref(), Some("codex"));
                assert_eq!(ended.live.map(|l| l.state), Some(LiveState::Ended));
            } else {
                assert_eq!(ended.harness, None);
                assert_eq!(ended.live, None);
            }
        }
    }

    /// A tab is a WSL one by its profile's family alone, as the side pane's place reads it: one whose distro can't be
    /// named (no `-d`, and WSL slow to say its default) still runs processes the watcher can't see, so its hooks' name is
    /// never one the watcher's reading takes. A tab of any other profile is watched.
    #[tokio::test]
    async fn a_tab_is_wsl_by_its_profiles_family_whatever_its_distro() {
        let home = tempfile::tempdir().unwrap();
        let profile = |id: &str, family, command: &[&str]| stackade_protocol::api::Profile {
            id: id.into(),
            name: id.into(),
            command: command.iter().map(|c| c.to_string()).collect(),
            family,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        };
        use stackade_protocol::api::ShellFamily;
        let st = AppState::new(
            "test-token".into(),
            5555,
            vec![],
            home.path().into(),
            vec![
                profile("wsl-default", ShellFamily::Wsl, &["wsl.exe"]),
                profile("pwsh", ShellFamily::PowerShell, &["pwsh.exe"]),
            ],
        );
        for (tab, profile_id) in [("w", "wsl-default"), ("p", "pwsh"), ("u", "unknown")] {
            st.registry().reserve(
                tab,
                crate::registry::Relaunch {
                    elevated: false,
                    profile_id: profile_id.into(),
                    agent: None,
                    cwd: "C:/work".into(),
                    mode: None,
                    name: tab.into(),
                    preset: None,
                },
            );
        }
        assert!(st.wsl_profile("w").is_some());
        assert!(st.wsl_profile("p").is_none());
        assert!(st.wsl_profile("u").is_none());
    }

    /// In a WSL tab the watcher reads only Windows processes (`wsl.exe`), which name no harness: a hook's name stays.
    #[tokio::test]
    async fn in_a_wsl_tab_the_watchers_reading_leaves_a_hooks_name() {
        let home = tempfile::tempdir().unwrap();
        let st = wsl_tab(home.path(), None, "2.1.302");
        shell_mark(&st, crate::pty::Mark::Executed);
        event(
            &st,
            "claude",
            json!({"hook_event_name": "SessionStart", "session_id": "s1", "cwd": "/home/me/a"}),
        )
        .await;
        watcher_reads(&st, Some("wsl.exe"), None);
        let row = row_of(&st);
        assert_eq!(row.harness.as_deref(), Some("claude"));
        assert_eq!(row.current_dir.as_deref(), Some("/home/me/a"));
    }

    /// In a WSL tab, where only hooks name the harness, a report names only the harness that runs in front of the shell:
    /// a harness that another one runs below itself (Claude Code's Bash tool running `codex exec`) shares the tab's id
    /// but names nothing, and a late report of a harness that left (after the shell's prompt came back) names nothing.
    #[tokio::test]
    async fn in_a_wsl_tab_neither_a_harness_below_another_nor_a_late_report_names_the_row() {
        use crate::pty::Mark;
        let home = tempfile::tempdir().unwrap();
        let st = wsl_tab(home.path(), None, "2.1.302");
        shell_mark(&st, Mark::Executed);
        let report =
            |name: &str, session: &str, cwd: &str| json!({"hook_event_name": name, "session_id": session, "cwd": cwd});
        event(&st, "claude", report("SessionStart", "s1", "/home/me/a")).await;
        event(&st, "codex", report("SessionStart", "x1", "/home/me/b")).await;
        event(&st, "codex", report("PreToolUse", "x1", "/home/me/b")).await;
        let below = row_of(&st);
        shell_mark(&st, Mark::Finished(Some(1)));
        event(&st, "claude", report("Stop", "s1", "/home/me/a")).await;
        let late = row_of(&st);
        assert_eq!(below.harness.as_deref(), Some("claude"));
        assert_eq!(below.current_dir.as_deref(), Some("/home/me/a"));
        assert_eq!(late.harness, None);
        assert_eq!(late.current_dir.as_deref(), Some("C:/work"));
    }

    /// A recognised harness gets no reports from its hooks (an older StackADE installed some for Qwen Code and Copilot
    /// CLI): even in a WSL tab, where hooks name the harness, its call names none and moves no directory.
    #[tokio::test]
    async fn a_recognised_harnesss_hook_names_nothing_and_moves_no_directory() {
        let home = tempfile::tempdir().unwrap();
        let st = wsl_tab(home.path(), None, "2.1.302");
        shell_mark(&st, crate::pty::Mark::Executed);
        for agent in ["qwen", "copilot"] {
            for name in ["SessionStart", "UserPromptSubmit"] {
                event(
                    &st,
                    agent,
                    json!({"hook_event_name": name, "session_id": "q1", "cwd": "/home/me/elsewhere"}),
                )
                .await;
            }
        }
        let row = row_of(&st);
        assert_eq!(row.harness, None);
        assert_eq!(row.foreground, None);
        assert_eq!(row.current_dir.as_deref(), Some("C:/work"));
    }

    /// Posts `agent`'s status line `body` from tab "a".
    async fn statusline(st: &AppState, agent: &str, body: serde_json::Value) {
        use tower::ServiceExt;
        let request = axum::http::Request::builder()
            .method("POST")
            .uri("/v1/hook")
            .header(axum::http::header::HOST, "127.0.0.1:5555")
            .header(axum::http::header::AUTHORIZATION, "Bearer test-token")
            .header("x-stackade-role", "statusline")
            .header("x-stackade-agent", agent)
            .header("x-stackade-tab", "a")
            .header("x-stackade-version", "0.0.0")
            .body(axum::body::Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap();
        let res = crate::server::router(st.clone()).oneshot(request).await.unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
    }

    /// An Antigravity hook body as agy 1.4.7 sent it, with the event name the bridge adds from `--event`.
    fn agy_event(name: &str, body: &str) -> serde_json::Value {
        let mut body: serde_json::Value = serde_json::from_str(body).unwrap();
        body["hook_event_name"] = name.into();
        body
    }

    /// Antigravity's hooks name the WSL tab's harness, and its status line, the only report of it that carries a
    /// directory, says where it works. It has no session-end hook: the shell's prompt takes both when it exits.
    #[tokio::test]
    async fn antigravity_names_a_wsl_tab_and_its_status_line_reports_the_directory() {
        let home = tempfile::tempdir().unwrap();
        let st = wsl_tab(home.path(), None, "1.4.7");
        shell_mark(&st, crate::pty::Mark::Executed);
        let line: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/antigravity/statusline/1.4.7/working.json"
        ))
        .unwrap();
        let dir = line["cwd"].as_str().unwrap().to_string();
        event(
            &st,
            "antigravity",
            agy_event(
                "SessionStart",
                include_str!("../../tests/fixtures/antigravity/hooks/1.4.7/SessionStart.json"),
            ),
        )
        .await;
        let started = row_of(&st);
        statusline(&st, "antigravity", line).await;
        let running = row_of(&st);
        shell_mark(&st, crate::pty::Mark::Finished(Some(0)));
        let back = row_of(&st);
        assert_eq!(started.harness.as_deref(), Some("antigravity"));
        assert_eq!(running.current_dir.as_deref(), Some(dir.as_str()));
        assert!(
            running.live.is_some(),
            "the status line folds into the row: {running:?}"
        );
        assert_eq!(back.harness, None);
        assert_eq!(back.current_dir.as_deref(), Some("C:/work"));
    }

    // ---- The distro a WSL tab started in (#547) ----

    /// Two distros no PC has: a file call on the share of a stopped one would start it.
    #[cfg(windows)]
    const A: &str = "NoSuchDistro547a";
    #[cfg(windows)]
    const B: &str = "NoSuchDistro547b";

    /// A state with the bare WSL profile "wsl", which names no distro. `remembered` is the default distro StackADE asked
    /// for once, and `now` the one WSL's registry key names. An administrator tab's process is a stand-in that waits, and no
    /// console opens, so nothing runs `wsl.exe`.
    #[cfg(windows)]
    fn bare_wsl(home: &std::path::Path, remembered: fn() -> Option<String>, now: fn() -> Option<String>) -> AppState {
        let profile = stackade_protocol::api::Profile {
            id: "wsl".into(),
            name: "WSL".into(),
            command: vec!["wsl.exe".into()],
            family: stackade_protocol::api::ShellFamily::Wsl,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: false,
        };
        AppState::new("test-token".into(), 5555, vec![], home.into(), vec![profile])
            .with_agent_check(|_| true)
            .with_agent_path(|_| None)
            .with_claude_version(Some("2.1.302".into()))
            .with_claude_compact_paths(home.join("user"), vec![])
            .with_running_distros(Vec::new)
            .with_tab_path(|| None)
            .with_default_distro(remembered)
            .with_default_distro_now(now)
            .with_console(|_, _, _, _| Err(std::io::Error::other("a console was opened")))
            .with_elevated_spawner(std::sync::Arc::new(stand_in))
    }

    /// Starts a process that waits in place of what `spec` runs.
    #[cfg(windows)]
    fn stand_in(id: String, mut spec: crate::pty::SpawnSpec) -> anyhow::Result<std::sync::Arc<crate::pty::Session>> {
        spec.argv = ["ping.exe", "-n", "60", "127.0.0.1"].map(String::from).to_vec();
        crate::pty::Session::spawn_marked_elevated_for_tests(id, spec)
    }

    /// Starts a Claude Code tab of `profile` as administrator in `work`: its id.
    #[cfg(windows)]
    async fn start_claude(st: &AppState, profile: &str, work: &std::path::Path) -> String {
        start_harness(st, "claude", profile, work).await
    }

    /// `start_claude` for any harness.
    #[cfg(windows)]
    async fn start_harness(st: &AppState, agent: &str, profile: &str, work: &std::path::Path) -> String {
        let req = json!({
            "cols": 80, "rows": 24, "profile_id": profile, "agent": agent, "elevated": true,
            "cwd": work.to_string_lossy(),
        });
        let created = st
            .trusted_for_tests()
            .create(serde_json::from_value(req).unwrap())
            .await;
        created.unwrap().tab_id
    }

    /// Records what Claude Code's session `id` reports from the tab's process `generation`, as the hook route does: it
    /// started in the Linux directory `cwd`, with its transcript in `work`. The route itself also asks WSL for its default
    /// distro, which no test may.
    #[cfg(windows)]
    async fn reports(
        st: &AppState,
        tab: &str,
        generation: Option<Option<u64>>,
        work: &std::path::Path,
        id: &str,
        cwd: &str,
    ) {
        let transcript = work.join(format!("{id}.jsonl"));
        std::fs::write(&transcript, "{}\n").unwrap();
        let text = transcript.to_string_lossy().replace('\\', "/");
        let (drive, rest) = text.split_once(':').unwrap();
        let body = json!({
            "hook_event_name": "SessionStart",
            "session_id": id,
            "transcript_path": format!("/mnt/{}{rest}", drive.to_lowercase()),
            "cwd": cwd,
        });
        record_history_of(st, "claude", tab, &body, 1, generation).await;
    }

    /// The directory and the distro recorded for Claude Code's session `id`.
    #[cfg(windows)]
    fn recorded(st: &AppState, id: &str) -> (String, Option<String>) {
        let meta = crate::history::archive::read_meta(st.home(), "claude", id)
            .unwrap()
            .expect("the session is recorded");
        (meta.cwd, meta.distro)
    }

    /// The answer of "Copy resume command" on the tab: its status and body.
    #[cfg(windows)]
    async fn copied(st: &AppState, tab: &str) -> (StatusCode, String) {
        call(st, "GET", &format!("/v1/sessions/{tab}/resume-command")).await
    }

    /// The answer of a route with no body: its status and body.
    #[cfg(windows)]
    async fn call(st: &AppState, method: &str, uri: &str) -> (StatusCode, String) {
        use tower::ServiceExt;
        let request = axum::http::Request::builder()
            .method(method)
            .uri(uri)
            .header(axum::http::header::HOST, "127.0.0.1:5555")
            .header(axum::http::header::AUTHORIZATION, "Bearer test-token")
            .body(axum::body::Body::empty())
            .unwrap();
        let res = crate::server::router(st.clone()).oneshot(request).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The share `\\wsl.localhost\<distro>` with `/home/u` in it.
    #[cfg(windows)]
    fn home_in(distro: &str) -> String {
        format!(r"\\wsl.localhost\{distro}\home\u")
    }

    /// #547, the first order: the tab starts in A, the default becomes B, and only then StackADE first asks for the
    /// default. The tab's directories stay A's, so its line, which would run in B, is refused.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_tab_keeps_its_distro_when_the_default_changes_before_stackade_first_asks() {
        static NOW: std::sync::Mutex<&str> = std::sync::Mutex::new(A);
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let st = bare_wsl(home.path(), || Some(B.into()), || Some(NOW.lock().unwrap().to_string()));
        let tab = start_claude(&st, "wsl", work.path()).await;
        *NOW.lock().unwrap() = B;
        reports(
            &st,
            &tab,
            Some(st.registry().generation(&tab)),
            work.path(),
            "s1",
            "/home/u",
        )
        .await;
        let refused = copied(&st, &tab).await;
        st.remove_session(&tab).unwrap().force_kill();

        assert_eq!(recorded(&st, "s1"), (home_in(A), Some(A.into())));
        assert_eq!(refused.0, StatusCode::CONFLICT, "{}", refused.1);
    }

    /// #547, the second order: StackADE remembers A, a tab starts in B, and the default goes back to A. The tab's
    /// directories are B's, so its line, which would run in A, is refused, and one copied while B is the default isn't.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_tab_keeps_its_distro_when_the_default_goes_back_to_the_one_stackade_remembers() {
        static NOW: std::sync::Mutex<&str> = std::sync::Mutex::new(B);
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let st = bare_wsl(home.path(), || Some(A.into()), || Some(NOW.lock().unwrap().to_string()));
        let tab = start_claude(&st, "wsl", work.path()).await;
        reports(&st, &tab, None, work.path(), "s1", "/home/u").await;
        let in_b = copied(&st, &tab).await;
        *NOW.lock().unwrap() = A;
        reports(&st, &tab, None, work.path(), "s2", "/home/u").await;
        let refused = copied(&st, &tab).await;
        st.remove_session(&tab).unwrap().force_kill();

        for id in ["s1", "s2"] {
            assert_eq!(recorded(&st, id), (home_in(B), Some(B.into())), "{id}");
        }
        assert_eq!(in_b.0, StatusCode::OK, "{}", in_b.1);
        assert_eq!(refused.0, StatusCode::CONFLICT, "{}", refused.1);
    }

    /// #547: each process of a tab has its own distro. After a Restart in B, a late report of the process it replaced is
    /// still A's, and the new one's is B's.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_late_report_of_a_restarted_tab_is_recorded_under_the_old_process_distro() {
        static NOW: std::sync::Mutex<&str> = std::sync::Mutex::new(A);
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let st = bare_wsl(home.path(), || Some(A.into()), || Some(NOW.lock().unwrap().to_string()));
        let tab = start_claude(&st, "wsl", work.path()).await;
        let old = st.registry().generation(&tab);
        *NOW.lock().unwrap() = B;
        let again = json!({"mode": "manual", "cols": 80, "rows": 24});
        let restarted = st
            .trusted_for_tests()
            .restart(&tab, serde_json::from_value(again).unwrap())
            .await;
        restarted.unwrap();
        let new = st.registry().generation(&tab);
        reports(&st, &tab, Some(new), work.path(), "new", "/home/u").await;
        reports(&st, &tab, Some(old), work.path(), "old", "/home/u").await;
        st.remove_session(&tab).unwrap().force_kill();

        assert_ne!(old, new);
        assert_eq!(recorded(&st, "new"), (home_in(B), Some(B.into())));
        assert_eq!(recorded(&st, "old"), (home_in(A), Some(A.into())));
    }

    /// #547: what the profile becomes while its tab runs moves the tab to no other distro. A profile that names its distro
    /// records under that one as before, and needs no default.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_tab_keeps_its_distro_when_its_profile_changes() {
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let st = bare_wsl(home.path(), || Some(B.into()), || Some(A.into()));
        let name = |distro: &str| {
            let command = ["wsl.exe", "-d", distro].map(String::from).to_vec();
            st.0.profiles.lock().unwrap().profiles[0].command = command;
        };
        let bare = start_claude(&st, "wsl", work.path()).await;
        name("NoSuchDistro547c");
        reports(&st, &bare, None, work.path(), "bare", "/home/u").await;
        let named = start_claude(&st, "wsl", work.path()).await;
        reports(&st, &named, None, work.path(), "named", "/home/u").await;
        for tab in [&bare, &named] {
            st.remove_session(tab).unwrap().force_kill();
        }

        assert_eq!(recorded(&st, "bare"), (home_in(A), Some(A.into())));
        let c = "NoSuchDistro547c";
        assert_eq!(recorded(&st, "named"), (home_in(c), Some(c.into())));
    }

    /// #547: where the distro a tab started in can't be told, what it reports is recorded under the default distro
    /// StackADE remembers, as before, and its line is refused, though the default is that one now: it is a guess.
    /// It can't be told when WSL's registry key can't be read at the start, or names another default once the process has
    /// started (an administrator start can wait for minutes between the two).
    #[cfg(windows)]
    #[tokio::test]
    async fn a_tab_whose_distro_cant_be_told_copies_no_line() {
        static NOW: std::sync::Mutex<Option<&str>> = std::sync::Mutex::new(None);
        let work = tempfile::tempdir().unwrap();
        for (at_start, once_started) in [(None, None), (Some(B), Some(A)), (Some(A), None), (None, Some(A))] {
            let home = tempfile::tempdir().unwrap();
            *NOW.lock().unwrap() = at_start;
            let st = bare_wsl(home.path(), || Some(A.into()), || NOW.lock().unwrap().map(String::from))
                .with_elevated_spawner(std::sync::Arc::new(move |id, spec| {
                    *NOW.lock().unwrap() = once_started;
                    stand_in(id, spec)
                }));
            let tab = start_claude(&st, "wsl", work.path()).await;
            *NOW.lock().unwrap() = Some(A);
            reports(&st, &tab, None, work.path(), "s1", "/home/u").await;
            let refused = copied(&st, &tab).await;
            st.remove_session(&tab).unwrap().force_kill();

            let case = format!("{at_start:?}, then {once_started:?}");
            assert_eq!(recorded(&st, "s1"), (home_in(A), Some(A.into())), "{case}");
            assert_eq!(refused.0, StatusCode::CONFLICT, "{case}: {}", refused.1);
        }
    }

    /// #547: a call that names no process of the tab (its generation can't be read, or is one StackADE started no process
    /// with) says nothing of the distro it ran in, so what it reports is a guess, and the tab's line is refused.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_report_of_no_known_process_copies_no_line() {
        for unknown in [None, Some(u64::MAX)] {
            let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let st = bare_wsl(home.path(), || Some(A.into()), || Some(A.into()));
            let tab = start_claude(&st, "wsl", work.path()).await;
            reports(&st, &tab, None, work.path(), "s1", "/home/u").await;
            let known = copied(&st, &tab).await;
            reports(&st, &tab, Some(unknown), work.path(), "s2", "/home/u").await;
            let refused = copied(&st, &tab).await;
            st.remove_session(&tab).unwrap().force_kill();

            assert_eq!(known.0, StatusCode::OK, "{}", known.1);
            assert_eq!(recorded(&st, "s2"), (home_in(A), Some(A.into())));
            assert_eq!(refused.0, StatusCode::CONFLICT, "{unknown:?}: {}", refused.1);
        }
    }

    /// Fails unless `answer` refuses the copied line for a directory on the share of `distro`.
    #[cfg(windows)]
    #[track_caller]
    fn assert_no_line(answer: &(StatusCode, String), distro: &str) {
        assert_eq!(answer.0, StatusCode::CONFLICT, "{}", answer.1);
        let sentence = format!(
            "Its directory is in the WSL distro {distro} and its profile names no distro, so there is no command to copy."
        );
        assert!(answer.1.contains(&sentence), "{}", answer.1);
    }

    /// Fails unless `answer` refuses "Open in system terminal" for a directory on the share of `distro`.
    #[cfg(windows)]
    #[track_caller]
    fn assert_not_opened(answer: &(StatusCode, String), distro: &str) {
        assert_eq!(answer.0, StatusCode::CONFLICT, "{}", answer.1);
        let sentence = format!(
            "Its directory is in the WSL distro {distro} and its profile names no distro, so Open in system terminal \
             doesn't open it."
        );
        assert!(answer.1.contains(&sentence), "{}", answer.1);
    }

    /// Fails unless `answer` refuses the copied line for a guessed directory (#567) of `whose`, "this tab" or "this
    /// conversation".
    #[cfg(windows)]
    #[track_caller]
    fn assert_no_line_for_a_guess(answer: &(StatusCode, String), whose: &str) {
        assert_eq!(answer.0, StatusCode::CONFLICT, "{}", answer.1);
        let sentence =
            format!("StackADE can't tell which WSL distro {whose}'s directory is in, so there is no command to copy.");
        assert!(answer.1.contains(&sentence), "{}", answer.1);
    }

    /// `assert_no_line_for_a_guess` for "Open in system terminal".
    #[cfg(windows)]
    #[track_caller]
    fn assert_guess_not_opened(answer: &(StatusCode, String), whose: &str) {
        assert_eq!(answer.0, StatusCode::CONFLICT, "{}", answer.1);
        let sentence = format!(
            "StackADE can't tell which WSL distro {whose}'s directory is in, so Open in system terminal doesn't open it."
        );
        assert!(answer.1.contains(&sentence), "{}", answer.1);
    }

    /// Stops the tab's process, as its exit does.
    #[cfg(windows)]
    fn stop(st: &AppState, tab: &str) {
        let generation = st.registry().generation(tab).unwrap();
        st.remove_session(tab).unwrap().force_kill();
        st.registry().mark_exited(tab, generation, 0);
    }

    /// Restarts the tab's process.
    #[cfg(windows)]
    async fn restart_wsl(st: &AppState, tab: &str) {
        let again = json!({"mode": "manual", "cols": 80, "rows": 24});
        let req = serde_json::from_value(again).unwrap();
        st.trusted_for_tests().restart(tab, req).await.unwrap();
    }

    /// #547: a directory recorded under a guess stays one whichever tab takes its conversation over, twice here, though that
    /// tab's distro is known and the guess is the default again: neither a copied line nor a console is for it.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_guess_stays_one_in_every_tab_that_takes_its_conversation_over() {
        static NOW: std::sync::Mutex<Option<&str>> = std::sync::Mutex::new(None);
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let st = bare_wsl(home.path(), || Some(A.into()), || NOW.lock().unwrap().map(String::from));
        let first = start_claude(&st, "wsl", work.path()).await;
        reports(&st, &first, None, work.path(), "s1", "/home/u").await;
        stop(&st, &first);
        let mut copies = Vec::new();
        let mut opens = Vec::new();
        for runs_in in [B, A] {
            *NOW.lock().unwrap() = Some(runs_in);
            let next = start_claude(&st, "wsl", work.path()).await;
            reports(&st, &next, None, work.path(), "s1", "/home/u").await;
            assert_eq!(recorded(&st, "s1"), (home_in(A), Some(runs_in.into())), "{runs_in}");
            *NOW.lock().unwrap() = Some(A);
            copies.push(copied(&st, &next).await);
            stop(&st, &next);
            opens.push(call(&st, "POST", &format!("/v1/sessions/{next}/open-outside")).await);
        }

        for (copy, open) in copies.iter().zip(&opens) {
            assert_no_line_for_a_guess(copy, "this tab");
            assert_guess_not_opened(open, "this tab");
        }
    }

    /// #547: a process whose distro can't be told keeps it so through any edit of its profile, one that names a distro, the
    /// guessed one too, or one to another shell: what it reports is recorded under the default StackADE remembers, and is a
    /// guess. The next process starts by the edited profile, so a conversation of its own gets its line.
    #[cfg(windows)]
    #[tokio::test]
    async fn an_edit_of_the_profile_tells_no_distro_of_a_process_that_runs() {
        use stackade_protocol::api::ShellFamily;
        const C: &str = "NoSuchDistro547c";
        for (family, command) in [
            (ShellFamily::Wsl, vec!["wsl.exe", "-d", C]),
            (ShellFamily::Wsl, vec!["wsl.exe", "-d", A]),
            (ShellFamily::PowerShell, vec!["pwsh.exe"]),
        ] {
            let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let st = bare_wsl(home.path(), || Some(A.into()), || None);
            let tab = start_claude(&st, "wsl", work.path()).await;
            {
                let mut doc = st.0.profiles.lock().unwrap();
                doc.profiles[0].family = family;
                doc.profiles[0].command = command.iter().map(|word| word.to_string()).collect();
            }
            reports(&st, &tab, None, work.path(), "s1", "/home/u").await;
            let refused = copied(&st, &tab).await;
            restart_wsl(&st, &tab).await;
            // The Restart goes on with the conversation, whose directory is still the guess.
            let kept = copied(&st, &tab).await;
            let named = (family == ShellFamily::Wsl).then(|| command[2]);
            if named.is_some() {
                reports(&st, &tab, None, work.path(), "s2", "/home/u").await;
            }
            let next = copied(&st, &tab).await;
            stop(&st, &tab);

            assert_eq!(recorded(&st, "s1"), (home_in(A), Some(A.into())), "{command:?}");
            assert_no_line_for_a_guess(&refused, "this tab");
            assert_no_line_for_a_guess(&kept, "this tab");
            if let Some(named) = named {
                assert_eq!(recorded(&st, "s2"), (home_in(named), Some(named.into())));
                assert_eq!(next.0, StatusCode::OK, "{command:?}: {}", next.1);
            }
        }
    }

    /// #547: a call that names no process of the tab may be of one that started before the profile was edited to name its
    /// distro, so what it reports is a guess, unless every process of the tab ran in that distro.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_report_of_no_known_process_after_an_edit_copies_no_line() {
        const C: &str = "NoSuchDistro547c";
        for (started_in, guess) in [(None, true), (Some(A), true), (Some(C), false)] {
            static NOW: std::sync::Mutex<Option<&str>> = std::sync::Mutex::new(None);
            *NOW.lock().unwrap() = started_in;
            let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let st = bare_wsl(home.path(), || Some(A.into()), || NOW.lock().unwrap().map(String::from));
            let tab = start_claude(&st, "wsl", work.path()).await;
            st.0.profiles.lock().unwrap().profiles[0].command = ["wsl.exe", "-d", C].map(String::from).to_vec();
            reports(&st, &tab, Some(None), work.path(), "s1", "/home/u").await;
            let answer = copied(&st, &tab).await;
            stop(&st, &tab);

            assert_eq!(recorded(&st, "s1"), (home_in(C), Some(C.into())), "{started_in:?}");
            if guess {
                assert_no_line_for_a_guess(&answer, "this tab");
            } else {
                assert_eq!(answer.0, StatusCode::OK, "{}", answer.1);
            }
        }
    }

    /// #547: what a process reports before its start is over is recorded under the distro read before it. When the read
    /// after it names another, that was a guess, and it stays one in the next tab too.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_report_during_a_start_that_turns_out_a_guess_stays_one() {
        static NOW: std::sync::Mutex<&str> = std::sync::Mutex::new(A);
        static STATE: std::sync::Mutex<Option<AppState>> = std::sync::Mutex::new(None);
        static WORK: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let st = bare_wsl(home.path(), || Some(A.into()), || Some(NOW.lock().unwrap().to_string()))
            .with_elevated_spawner(std::sync::Arc::new(|id, spec| {
                // The first tab's start alone.
                if let Some(st) = STATE.lock().unwrap().take() {
                    let work = WORK.lock().unwrap().take().unwrap();
                    let generation = st.registry().generation(&id);
                    let report = reports(&st, &id, Some(generation), &work, "s1", "/home/u");
                    tokio::runtime::Handle::current().block_on(report);
                    *NOW.lock().unwrap() = B;
                }
                stand_in(id, spec)
            }));
        *WORK.lock().unwrap() = Some(work.path().to_path_buf());
        *STATE.lock().unwrap() = Some(st.clone());
        let first = start_claude(&st, "wsl", work.path()).await;
        stop(&st, &first);
        let next = start_claude(&st, "wsl", work.path()).await;
        reports(&st, &next, None, work.path(), "s1", "/home/u").await;
        *NOW.lock().unwrap() = A;
        let refused = copied(&st, &next).await;
        stop(&st, &next);

        assert_eq!(recorded(&st, "s1"), (home_in(A), Some(B.into())));
        assert_no_line_for_a_guess(&refused, "this tab");
    }

    /// Imports Claude Code's session `id` from its transcript in `work`, as the History importer does: it names the
    /// directory as the distro does, `/home/u`, and no distro.
    #[cfg(windows)]
    async fn imports(st: &AppState, work: &std::path::Path, id: &str) {
        imports_in(st, work, id, "/home/u").await;
    }

    /// `imports`, from a transcript that names the directory `cwd`.
    #[cfg(windows)]
    async fn imports_in(st: &AppState, work: &std::path::Path, id: &str, cwd: &str) {
        let source = work.join(format!("{id}.jsonl"));
        std::fs::write(&source, "{}\n").unwrap();
        let meta = crate::history::SessionMeta {
            agent: "claude".into(),
            session_id: id.into(),
            tab_id: String::new(),
            cwd: cwd.into(),
            transcript_path: source.to_string_lossy().into_owned(),
            started_ms: 1,
            updated_ms: 2,
            previous_in_tab: None,
            client: stackade_protocol::history::Client::Terminal,
            preset: None,
            distro: None,
            own_agent: None,
        };
        let history = st.history().clone();
        let copied = tokio::task::spawn_blocking(move || history.import(&meta, &source)).await;
        assert!(copied.unwrap().unwrap());
    }

    /// Adds a profile "wsl-a" that names the distro A.
    #[cfg(windows)]
    fn add_named(st: &AppState) {
        let mut doc = st.0.profiles.lock().unwrap();
        let mut named = doc.profiles[0].clone();
        named.id = "wsl-a".into();
        named.command = ["wsl.exe", "-d", A].map(String::from).to_vec();
        doc.profiles.push(named);
    }

    /// #547: History's import of a conversation whose directory is a guess, before the tab reports it or after, takes no
    /// refusal away: not the tab's copied line's or console's, nor History's. Two leading slashes spell a Linux directory
    /// too, though Windows takes `//wsl.localhost/B` for B's share.
    #[cfg(windows)]
    #[tokio::test]
    async fn an_import_leaves_a_guess_a_guess() {
        let in_b = format!("//wsl.localhost/{B}/home/u");
        let spelled = ["/home/u", "//home/u", in_b.as_str()];
        let cases = [false, true].map(|first| spelled.map(|dir| (first, dir)));
        for (import_first, imported) in cases.into_iter().flatten() {
            // Shown when it fails: the case the assertions below are about.
            eprintln!("import first: {import_first}, {imported}");
            static NOW: std::sync::Mutex<Option<&str>> = std::sync::Mutex::new(None);
            *NOW.lock().unwrap() = None;
            let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let st = bare_wsl(home.path(), || Some(A.into()), || NOW.lock().unwrap().map(String::from));
            add_named(&st);
            let tab = start_claude(&st, "wsl", work.path()).await;
            if import_first {
                imports_in(&st, work.path(), "s1", imported).await;
            }
            reports(&st, &tab, None, work.path(), "s1", "/home/u").await;
            if !import_first {
                imports_in(&st, work.path(), "s1", imported).await;
            }
            *NOW.lock().unwrap() = Some(A);
            let copy = copied(&st, &tab).await;
            stop(&st, &tab);
            let open = call(&st, "POST", &format!("/v1/sessions/{tab}/open-outside")).await;
            let in_history = "/v1/history/claude/s1";
            let history_copy = call(&st, "GET", &format!("{in_history}/resume-command")).await;
            let history_open = call(&st, "POST", &format!("{in_history}/open-outside")).await;

            assert_no_line_for_a_guess(&copy, "this tab");
            assert_guess_not_opened(&open, "this tab");
            assert_no_line_for_a_guess(&history_copy, "this conversation");
            assert_guess_not_opened(&history_open, "this conversation");
        }
    }

    /// #544's rule stays through an import: a tab whose profile names no distro and starts B now gets no line and no
    /// console for a conversation recorded in A. One imported before any tab held it is where the tab that reported it
    /// ran: in A here, so its line comes once A is the default, with two leading slashes too.
    #[cfg(windows)]
    #[tokio::test]
    async fn an_import_leaves_a_known_directory_in_its_distro() {
        for (import_first, imported) in [(false, "/home/u"), (true, "/home/u"), (true, "//home/u")] {
            // Shown when it fails: the case the assertions below are about.
            eprintln!("import first: {import_first}, {imported}");
            static NOW: std::sync::Mutex<&str> = std::sync::Mutex::new(A);
            *NOW.lock().unwrap() = A;
            let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let st = bare_wsl(home.path(), || Some(B.into()), || Some(NOW.lock().unwrap().to_string()));
            let mut tab = start_claude(&st, "wsl", work.path()).await;
            if import_first {
                imports_in(&st, work.path(), "s1", imported).await;
            }
            reports(&st, &tab, None, work.path(), "s1", "/home/u").await;
            *NOW.lock().unwrap() = B;
            if !import_first {
                // A tab in B takes the conversation over, and its directory stays in A.
                stop(&st, &tab);
                tab = start_claude(&st, "wsl", work.path()).await;
                reports(&st, &tab, None, work.path(), "s1", "/home/u").await;
                imports_in(&st, work.path(), "s1", imported).await;
            }
            let refused = copied(&st, &tab).await;
            *NOW.lock().unwrap() = A;
            let line = copied(&st, &tab).await;
            *NOW.lock().unwrap() = B;
            stop(&st, &tab);
            let open = call(&st, "POST", &format!("/v1/sessions/{tab}/open-outside")).await;

            assert_no_line(&refused, A);
            assert_eq!(line.0, StatusCode::OK, "{}", line.1);
            assert!(line.1.contains("cd '/home/u'"), "{}", line.1);
            assert_not_opened(&open, A);
        }
    }

    /// A conversation imported before its tab reported it keeps its directory as the distro names it, and a profile of
    /// another shell since then copies no line for that one, as before #547: PowerShell has no `/home/u`.
    #[cfg(windows)]
    #[tokio::test]
    async fn an_imported_directory_gets_no_line_in_another_shell() {
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let st = bare_wsl(home.path(), || Some(A.into()), || Some(A.into()));
        let tab = start_claude(&st, "wsl", work.path()).await;
        imports(&st, work.path(), "s1").await;
        reports(&st, &tab, None, work.path(), "s1", "/home/u").await;
        let in_wsl = copied(&st, &tab).await;
        {
            let mut doc = st.0.profiles.lock().unwrap();
            doc.profiles[0].family = stackade_protocol::api::ShellFamily::PowerShell;
            doc.profiles[0].command = vec!["pwsh.exe".into()];
        }
        let refused = copied(&st, &tab).await;
        stop(&st, &tab);

        assert_eq!(in_wsl.0, StatusCode::OK, "{}", in_wsl.1);
        assert_eq!(refused.0, StatusCode::CONFLICT, "{}", refused.1);
        assert!(refused.1.contains("isn't a full path"), "{}", refused.1);
    }

    /// #547: Antigravity reports no directory, so a conversation it brings back keeps the one recorded for it. One recorded
    /// in a known distro is no guess, though the tab stands on that distro's share and another conversation's directory is
    /// a guess there.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_known_antigravity_conversation_is_no_guess_for_another_ones() {
        const ID: &str = "0a1b2c3d-0000-4000-8000-000000000548";
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let st = bare_wsl(home.path(), || Some(A.into()), || Some(A.into()));
        let logs = work
            .path()
            .join(format!("antigravity-cli/brain/{ID}/.system_generated/logs"));
        std::fs::create_dir_all(&logs).unwrap();
        let transcript = logs.join("transcript_full.jsonl");
        std::fs::write(&transcript, "{}\n").unwrap();
        let body = json!({
            "hook_event_name": "PreInvocation", "conversationId": ID,
            "transcriptPath": transcript.to_string_lossy(),
        });
        let mut answers = Vec::new();
        for dir in ["/home/u".to_string(), home_in(A)] {
            let tab = start_harness(&st, "antigravity", "wsl", work.path()).await;
            let generation = st.registry().generation(&tab).unwrap();
            st.registry().report_dir(&tab, generation, &dir);
            record_history_of(&st, "antigravity", &tab, &body, 1, None).await;
            let row = st.history().latest_for_tab(&tab).expect("the conversation is recorded");
            assert_eq!((row.session_id.as_str(), row.cwd), (ID, home_in(A)));
            answers.push(copied(&st, &tab).await);
            stop(&st, &tab);
            st.tab_distros()
                .guess(&crate::outside::ConversationKey::by_id("claude", "other"), A);
        }

        for answer in answers {
            assert_eq!(answer.0, StatusCode::OK, "{}", answer.1);
        }
    }

    /// #547: a Resume starts a tab in its conversation's directory, a guess here, which stays the tab's current one when
    /// another tab takes the conversation over. "Open in system terminal" opens nothing there, and a new conversation of
    /// Antigravity, which reports no directory and gets the tab's, is on a guess too, though its process's distro is known.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_tab_started_in_a_guessed_directory_keeps_the_guess() {
        const ID: &str = "0a1b2c3d-0000-4000-8000-000000000547";
        static NOW: std::sync::Mutex<Option<&str>> = std::sync::Mutex::new(None);
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let st = bare_wsl(home.path(), || Some(A.into()), || NOW.lock().unwrap().map(String::from));
        let first = start_claude(&st, "wsl", work.path()).await;
        reports(&st, &first, None, work.path(), "s1", "/home/u").await;
        stop(&st, &first);
        for agent in ["claude", "antigravity"] {
            *NOW.lock().unwrap() = Some(B);
            let tab = start_harness(&st, agent, "wsl", work.path()).await;
            // As a Resume leaves it (`Registry::process_started_in`): its own start would read the distro's share.
            let generation = st.registry().generation(&tab).unwrap();
            st.registry().report_dir(&tab, generation, &home_in(A));
            if agent == "antigravity" {
                let logs = format!("antigravity-cli/brain/{ID}/.system_generated/logs/transcript_full.jsonl");
                let body = json!({
                    "hook_event_name": "PreInvocation", "conversationId": ID,
                    "transcriptPath": format!("/mnt/c/none/{logs}"),
                });
                record_history_of(&st, agent, &tab, &body, 1, None).await;
                let row = st.history().latest_for_tab(&tab).expect("the conversation is recorded");
                assert_eq!((row.session_id.as_str(), row.cwd), (ID, home_in(A)));
            }
            *NOW.lock().unwrap() = Some(A);
            stop(&st, &tab);
            let open = call(&st, "POST", &format!("/v1/sessions/{tab}/open-outside")).await;
            assert_guess_not_opened(&open, "this tab");
        }
    }

    /// #551: a directory the tab's shell reported, with no conversation recorded, is in the distro its process started in,
    /// whatever its profile is edited to since. "Open in system terminal" never opens it in the distro the profile names now.
    #[cfg(windows)]
    #[tokio::test]
    async fn an_edited_profile_opens_no_directory_of_the_distro_its_tab_ran_in() {
        const C: &str = "NoSuchDistro547c";
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let st = bare_wsl(home.path(), || Some(A.into()), || Some(B.into()));
        let tab = start_claude(&st, "wsl", work.path()).await;
        let generation = st.registry().generation(&tab).unwrap();
        st.registry().report_dir(&tab, generation, "/home/u");
        st.0.profiles.lock().unwrap().profiles[0].command = ["wsl.exe", "-d", C].map(String::from).to_vec();
        stop(&st, &tab);
        let open = call(&st, "POST", &format!("/v1/sessions/{tab}/open-outside")).await;

        assert_eq!(open.0, StatusCode::CONFLICT, "{}", open.1);
        let sentence = format!(
            "Its directory is in the WSL distro {B} and its profile names {C}, so Open in system terminal doesn't open it."
        );
        assert!(open.1.contains(&sentence), "{}", open.1);
    }

    /// #551: a conversation imported before its tab reported it is in the distro that tab ran in, A here, while Resume's
    /// check looks for its directory in the one the tab's last process ran in: B, or one that can't be told. StackADE can't
    /// tell which it is, so "Open in system terminal" says so and reads no share.
    #[cfg(windows)]
    #[tokio::test]
    async fn an_imported_directory_opens_nothing_once_its_tab_ran_in_another_distro() {
        for next in [Some(B), None] {
            static NOW: std::sync::Mutex<Option<&str>> = std::sync::Mutex::new(None);
            *NOW.lock().unwrap() = Some(A);
            let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let st = bare_wsl(home.path(), || Some(A.into()), || NOW.lock().unwrap().map(String::from));
            let tab = start_claude(&st, "wsl", work.path()).await;
            imports(&st, work.path(), "s1").await;
            reports(&st, &tab, None, work.path(), "s1", "/home/u").await;
            *NOW.lock().unwrap() = next;
            restart_wsl(&st, &tab).await;
            stop(&st, &tab);
            *NOW.lock().unwrap() = Some(A);
            let open = call(&st, "POST", &format!("/v1/sessions/{tab}/open-outside")).await;

            assert_eq!(recorded(&st, "s1"), ("/home/u".into(), Some(A.into())), "{next:?}");
            assert_guess_not_opened(&open, "this tab");
        }
    }

    /// #547: the guess is the directory's, not the tab's: a conversation a later process of the tab starts, whose distro is
    /// known, gets its line, and so does the guessed one once a process in a known distro says its own directory.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_directory_a_known_process_reports_later_is_no_guess() {
        static NOW: std::sync::Mutex<Option<&str>> = std::sync::Mutex::new(None);
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let st = bare_wsl(home.path(), || Some(A.into()), || NOW.lock().unwrap().map(String::from));
        let tab = start_claude(&st, "wsl", work.path()).await;
        reports(&st, &tab, None, work.path(), "s1", "/home/u").await;
        *NOW.lock().unwrap() = Some(B);
        restart_wsl(&st, &tab).await;
        reports(&st, &tab, None, work.path(), "s2", "/home/u").await;
        let new = copied(&st, &tab).await;
        // Claude Code's own directory for the conversation: the one its transcript is filed under.
        let filed = work.path().join("-home-u");
        std::fs::create_dir(&filed).unwrap();
        reports(&st, &tab, None, &filed, "s1", "/home/u").await;
        let said = copied(&st, &tab).await;
        stop(&st, &tab);

        for id in ["s1", "s2"] {
            assert_eq!(recorded(&st, id), (home_in(B), Some(B.into())), "{id}");
        }
        assert_eq!(new.0, StatusCode::OK, "{}", new.1);
        assert_eq!(said.0, StatusCode::OK, "{}", said.1);
    }

    /// #547: History copies no line and opens no console for a conversation whose directory is a guess, though a profile
    /// names the guessed distro, and a tab of that profile that takes the conversation over copies none either. One recorded
    /// in a known distro gets its line there.
    #[cfg(windows)]
    #[tokio::test]
    async fn history_gives_no_line_and_no_console_for_a_guess() {
        static NOW: std::sync::Mutex<Option<&str>> = std::sync::Mutex::new(None);
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let st = bare_wsl(home.path(), || Some(A.into()), || NOW.lock().unwrap().map(String::from));
        add_named(&st);
        let tab = start_claude(&st, "wsl", work.path()).await;
        reports(&st, &tab, None, work.path(), "s1", "/home/u").await;
        stop(&st, &tab);
        let copy = call(&st, "GET", "/v1/history/claude/s1/resume-command").await;
        let open = call(&st, "POST", "/v1/history/claude/s1/open-outside").await;
        *NOW.lock().unwrap() = Some(A);
        for (profile, id) in [("wsl", "s2"), ("wsl-a", "s1")] {
            let tab = start_claude(&st, profile, work.path()).await;
            reports(&st, &tab, None, work.path(), id, "/home/u").await;
            if id == "s1" {
                assert_no_line_for_a_guess(&copied(&st, &tab).await, "this tab");
            }
            stop(&st, &tab);
        }
        let known = call(&st, "GET", "/v1/history/claude/s2/resume-command").await;

        assert_eq!(recorded(&st, "s1"), (home_in(A), Some(A.into())));
        assert_no_line_for_a_guess(&copy, "this conversation");
        assert_guess_not_opened(&open, "this conversation");
        assert_eq!(known.0, StatusCode::OK, "{}", known.1);
    }
}
