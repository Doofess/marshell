//! The agent catalog the launcher reads, and the person's own agents in `agents.json`.

use super::{AgentFinder, AppState};
use crate::agents::identify::find;
use crate::agents::manifest::{AgentManifest, PromptStyle};
use crate::agents::own::{self, SaveError};
use crate::agents::presets;
use crate::agents::recognised::{self, RECOGNISED, Recognised};
use crate::profiles::detect::{agent_command, mode_args};
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use marshell_protocol::api::{Profile, SessionMode};
use marshell_protocol::manifest::{AgentCatalog, CatalogAgent, CatalogPreset, HarnessKind, OwnAgents, OwnAgentsSave};

/// The supported harnesses, in launcher order: id, name, CLI, first-prompt style.
fn adapters() -> [(&'static str, &'static str, &'static str, PromptStyle); 3] {
    [
        ("claude", "Claude Code", "Claude Code", PromptStyle::Positional),
        ("codex", "Codex", "Codex CLI", PromptStyle::Positional),
        (
            "antigravity",
            "Antigravity",
            "Antigravity CLI",
            PromptStyle::Flag { flag: "-i".into() },
        ),
    ]
}

/// Recognised harnesses whose program is still found by their adapter's own search (Copilot CLI looks past VS Code's
/// launcher), until #359 and #360 delete those adapters.
const FOUND_BY_ADAPTER: [&str; 2] = ["qwen", "copilot"];

/// The five modes the launcher offers an adapter (`MODES` in `sessionModes.ts`). Don't ask is only reported, never offered.
const OFFERED: [SessionMode; 5] = [
    SessionMode::Manual,
    SessionMode::Plan,
    SessionMode::AutoEdit,
    SessionMode::FullAuto,
    SessionMode::Bypass,
];

/// An own agent: its manifest's prompt, modes and continue.
fn own_entry(st: &AppState, finder: &AgentFinder, m: &AgentManifest) -> CatalogAgent {
    let found = find(m, &|c| finder.path_of(c), &|p| st.0.agent_versions.get(p)).ok();
    CatalogAgent {
        id: m.id.clone(),
        name: m.name.clone(),
        cli: m.cli.clone(),
        mark: m.mark.clone(),
        harness: None,
        adapter: false,
        own: true,
        found: found.is_some(),
        version: found.and_then(|f| f.version),
        prompt: m.prompt.clone(),
        modes: m.modes.keys().copied().collect(),
        can_continue: m.continue_args.is_some(),
    }
}

/// A recognised harness: launch only, so no mode, first prompt or continue.
fn recognised_entry(
    st: &AppState,
    finder: &AgentFinder,
    profiles: &[Profile],
    r: &Recognised,
    versions: bool,
) -> CatalogAgent {
    let (found, version) = if !r.windows {
        (false, None)
    } else if FOUND_BY_ADAPTER.contains(&r.id) {
        let exe = st.adapter_exe(profiles, r.id, finder);
        let version = exe
            .as_deref()
            .filter(|_| versions)
            .and_then(|exe| st.agent_version(r.id, Some(exe)));
        (exe.is_some(), version)
    } else {
        let found = find(&r.manifest(), &|c| finder.path_of(c), &|p| st.0.agent_versions.get(p)).ok();
        (found.is_some(), found.and_then(|f| f.version))
    };
    CatalogAgent {
        id: r.id.into(),
        name: r.name.into(),
        cli: r.cli.into(),
        mark: r.mark.into(),
        harness: Some(HarnessKind::Recognised),
        adapter: false,
        own: false,
        found,
        version,
        prompt: PromptStyle::None,
        modes: Vec::new(),
        can_continue: false,
    }
}

/// Runs processes (`--version`) on a cold cache, so it goes through `spawn_blocking`.
fn build(st: &AppState) -> AgentCatalog {
    build_for(st, &[], true)
}

/// The catalog as seen from a shell whose own environment is `profile_env` (its PATH wins). `versions` false leaves
/// an adapter's version unread, for a caller that only wants `found`.
pub(super) fn build_for(st: &AppState, profile_env: &[(String, String)], versions: bool) -> AgentCatalog {
    let agents = st.agents();
    // One PATH for the whole catalog: the one a tab gets, read once.
    let finder = st.agent_finder(profile_env);
    let profiles = st.0.profiles.lock().unwrap_or_else(|e| e.into_inner()).profiles.clone();
    let mut list: Vec<CatalogAgent> = adapters()
        .into_iter()
        .map(|(id, name, cli, prompt)| {
            let exe = st.adapter_exe(&profiles, id, &finder);
            let version = exe
                .as_deref()
                .filter(|_| versions)
                .and_then(|exe| st.agent_version(id, Some(exe)));
            CatalogAgent {
                id: id.into(),
                name: name.into(),
                cli: cli.into(),
                mark: id.into(),
                harness: Some(HarnessKind::Supported),
                adapter: true,
                own: false,
                found: exe.is_some(),
                version,
                prompt,
                modes: OFFERED
                    .into_iter()
                    .filter(|mode| mode_args(&agents, id, *mode).is_some())
                    .collect(),
                can_continue: true,
            }
        })
        .collect();
    list.extend(
        RECOGNISED
            .iter()
            .map(|r| recognised_entry(st, &finder, &profiles, r, versions)),
    );
    list.extend(
        agents
            .manifests()
            .filter(|m| recognised::get(&m.id).is_none())
            .map(|m| own_entry(st, &finder, m)),
    );
    AgentCatalog {
        agents: list,
        // Whether the key is set is all that is read of it; the value goes nowhere.
        presets: vec![CatalogPreset {
            id: presets::DEEPSEEK.into(),
            name: "DeepSeek".into(),
            agent: "claude".into(),
            mark: presets::DEEPSEEK.into(),
            problem: presets::problem(presets::DEEPSEEK, (st.0.deepseek_key)()),
        }],
    }
}

/// What a WSL distro is asked for, per catalog agent in catalog order: the id and the word its shell starts, or None for
/// an agent Marshell doesn't drive in WSL. A recognised harness's or an own agent's word is its first command.
pub(super) fn wsl_words(st: &AppState) -> Vec<(String, Option<String>)> {
    let mut list: Vec<(String, Option<String>)> = adapters()
        .into_iter()
        .map(|(id, ..)| (id.to_string(), agent_command(id).map(String::from)))
        .collect();
    list.extend(RECOGNISED.iter().map(|r| {
        let word = r.commands.first().map(|c| c.to_string()).filter(|_| r.wsl);
        (r.id.to_string(), word)
    }));
    list.extend(
        st.agents()
            .manifests()
            .filter(|m| recognised::get(&m.id).is_none())
            .map(|m| {
                let word = m.commands.first().cloned().unwrap_or_else(|| m.id.clone());
                (m.id.clone(), Some(word))
            }),
    );
    list
}

fn failed(err: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
}

pub async fn catalog(State(st): State<AppState>) -> Result<Json<AgentCatalog>, (StatusCode, String)> {
    let catalog = tokio::task::spawn_blocking(move || build(&st)).await.map_err(failed)?;
    Ok(Json(catalog))
}

pub async fn get_own(State(st): State<AppState>) -> Result<Json<OwnAgents>, (StatusCode, String)> {
    let loaded = tokio::task::spawn_blocking(move || st.0.own_agents.get(&st.0.home))
        .await
        .map_err(failed)?;
    Ok(Json(loaded.own.clone()))
}

/// 409 when the file changed since it was read, 422 with the problems (a list) when the file can't be read or an entry is
/// refused, 200 with the saved agents otherwise.
pub async fn put_own(State(st): State<AppState>, Json(req): Json<OwnAgentsSave>) -> Response {
    let saved = tokio::task::spawn_blocking(move || {
        let _one_at_a_time = st.0.own_agents_write.lock().unwrap_or_else(|e| e.into_inner());
        let saved = own::save(&st.0.home, req);
        // A failed write may still have changed the file.
        st.0.own_agents.forget();
        saved
    })
    .await;
    match saved {
        Ok(Ok(own)) => Json(own).into_response(),
        Ok(Err(SaveError::Stale)) => (StatusCode::CONFLICT, "agents.json changed since you opened it.").into_response(),
        Ok(Err(SaveError::Unreadable(problems) | SaveError::Invalid(problems))) => {
            (StatusCode::UNPROCESSABLE_ENTITY, Json(problems)).into_response()
        }
        Ok(Err(SaveError::Io(e))) => (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}
