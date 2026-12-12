//! What Resume on a tab runs (#410, spec #400's Resume decision): one answer for the bar (`GET
//! /v1/sessions/{tab}/resume-plan`) and for the click (`sessions::resume_as`), so the bar shows exactly what the click
//! starts.
//!
//! - The supported harness that ran in the tab when it stopped (`SessionInfo::harness`, saved with the tab), whether the
//!   tab was launched as it or its shell ran it: its latest conversation in the tab, by the command History's "Copy
//!   resume command" builds, as the shell's launch command, in the conversation's own folder (the owner's ruling 48).
//! - The own agent the tab was launched as (the owner's ruling of 2026-12-11): its command, in the folder of the
//!   conversation its program's hooks filed.
//! - Anything else, a recognised harness and a harness that had exited included: the shell, in its last current
//!   directory.
//! - A folder that no longer exists is said, and the shell starts in the launch directory instead. A harness never
//!   starts anywhere else.
//!
//! Every directory here was reported (ADR 0008): it goes through the side pane's place (`place::place_of`) before
//! anything starts in it, so a network share or a remote path is never opened.

use super::AppState;
use super::place::{Place, Why, place_of};
use super::sessions::{Ask, Resume, recognised, resume_session};
use marshell_protocol::api::SessionInfo;
use std::path::PathBuf;

/// What a Resume starts.
pub(super) enum Starts {
    /// `agent` (a supported harness, or the own agent the tab was launched as) with its conversation.
    Harness { agent: String, resume: Resume },
    /// The tab's shell.
    Shell,
}

/// What a Resume of a stopped tab starts, and where.
pub(super) struct Plan {
    pub(super) starts: Starts,
    /// Where it starts: as this PC opens it, and as it was recorded. None when the tab has no folder.
    pub(super) dir: Option<(PathBuf, String)>,
    /// The recorded directory that no longer exists, when the shell starts in the launch directory instead.
    pub(super) gone: Option<String>,
}

impl Plan {
    /// The agent it starts, if a harness.
    pub(super) fn agent(&self) -> Option<&str> {
        match &self.starts {
            Starts::Harness { agent, .. } => Some(agent),
            Starts::Shell => None,
        }
    }

    /// The conversation's target for `resolve`: Codex is told its folder (the owner's ruling 49).
    pub(super) fn target(&self) -> Option<crate::profiles::detect::ResumeTarget<'_>> {
        match &self.starts {
            Starts::Harness { resume, .. } => resume.target_in(self.dir.as_ref().map_or("", |(dir, _)| dir_text(dir))),
            Starts::Shell => None,
        }
    }

    /// The conversation it resumes; a shell resumes none.
    pub(super) fn resume(&self) -> &Resume {
        match &self.starts {
            Starts::Harness { resume, .. } => resume,
            Starts::Shell => &Resume::Fresh,
        }
    }
}

fn dir_text(dir: &std::path::Path) -> &str {
    dir.to_str().unwrap_or_default()
}

/// The sentence a Resume is refused with when `folder` and the launch directory are both gone.
fn gone_sentence(folder: &str) -> String {
    format!("Its folder no longer exists: {folder}")
}

/// The supported harness whose conversations the own agent `agent` files, by its first command's program name (as
/// `sessions::own_agent_hooks` reads the program it starts). None for any other id.
fn filed_under(st: &AppState, agent: &str) -> Option<&'static str> {
    let agents = st.agents();
    let word = agents.manifest(agent)?.commands.first()?.clone();
    crate::profiles::detect::adapter_of_exe(&crate::profiles::detect::program_name(&word))
}

/// The folder of the tab's latest conversation of `agent` (a supported harness, or an own agent by the harness its
/// program is), as the history recorder keeps it (the owner's ruling 48): where Resume starts it, and where #450's typed
/// line goes. None when the index knows none. Blocking: it reads the History index.
pub(super) fn conversation_folder(st: &AppState, tab: &str, agent: &str) -> Option<String> {
    let filed = match agent {
        "claude" | "codex" | "antigravity" => Some(agent),
        own => filed_under(st, own),
    }?;
    st.history()
        .latest_for_tab_of(tab, filed)
        .filter(|meta| crate::history::valid_session_id(&meta.session_id))
        .map(|meta| meta.cwd)
        .filter(|cwd| !cwd.is_empty())
}

/// What a Resume of the stopped tab `info` starts (see the module's doc). `ask` says whether a WSL distro may be asked
/// about the transcript's path (`resume_session`). Err is the sentence the bar shows. Blocking: it reads the History
/// index, the transcript's file entry and the disk, and may ask WSL.
pub(super) fn plan(st: &AppState, info: &SessionInfo, ask: Ask) -> Result<Plan, String> {
    let launched_own = |h: &str| {
        info.agent.as_deref() == Some(h) && recognised(Some(h)).is_none() && st.agents().manifest(h).is_some()
    };
    // The harness to start: a supported one, or the own agent the tab was launched as.
    let starting = match info.harness.as_deref() {
        Some(h @ ("claude" | "codex" | "antigravity")) => Some(h.to_string()),
        Some(h) if launched_own(h) => Some(h.to_string()),
        _ => None,
    };
    let Some(agent) = starting else {
        return shell_in_current(st, info, ask);
    };
    let resume = resume_session(st, ask, &info.tab_id, Some(&agent))?;
    // The conversation's own folder, as the history recorder keeps it (the owner's ruling 48).
    let recorded = conversation_folder(st, &info.tab_id, &agent);
    let harness = |dir, gone: Option<String>| match gone {
        // The harness's folder is gone: the shell, in the launch directory.
        Some(gone) => in_launch(st, info, gone),
        None => Ok(Plan {
            starts: Starts::Harness {
                agent: agent.clone(),
                resume,
            },
            dir,
            gone: None,
        }),
    };
    let Some(folder) = recorded else {
        // No conversation says where: the tab's current directory, never the launch directory in its place.
        return match current_place(st, info, ask)? {
            (dir, Some(gone)) => harness(dir, Some(gone)),
            (dir, None) => harness(dir, None),
        };
    };
    // What only shows the command reads nothing on a distro's share (ruling 1 of issuecomment-7624903659 on #437):
    // the folder shows as it was recorded, and the click checks it.
    if quiet(st, info, &folder, ask) {
        return harness(Some((PathBuf::from(&folder), folder)), None);
    }
    let probe = SessionInfo {
        cwd: String::new(),
        current_dir: Some(folder.clone()),
        ssh: None,
        ..info.clone()
    };
    match place_of(st, &probe) {
        // The harness starts in the folder as it was recorded: a spelling that maps to another folder is not it.
        Place::Open { dir, .. } if dir == std::path::Path::new(&folder) => harness(Some((dir, folder)), None),
        Place::Open { .. } => Err(Place::Unopenable {
            shown: folder,
            why: Why::NotHere,
        }
        .sentence("Resume")),
        Place::Unopenable {
            why: Why::Gone | Why::GoneWithLaunch,
            ..
        } => harness(None, Some(folder)),
        other => Err(other.sentence("Resume")),
    }
}

/// Where a start runs, as this PC opens it and as the bar shows it, and the reported directory that is gone.
type StartsIn = (Option<(PathBuf, String)>, Option<String>);

/// The tab's current directory as this PC opens it, and the reported directory that is gone when the place fell back
/// to the launch directory. Err when neither can be opened.
fn current_place(st: &AppState, info: &SessionInfo, ask: Ask) -> Result<StartsIn, String> {
    let current = info
        .current_dir
        .as_deref()
        .filter(|dir| !dir.is_empty())
        .unwrap_or(&info.cwd);
    if !current.is_empty() && quiet(st, info, current, ask) {
        return Ok((Some((PathBuf::from(current), current.to_string())), None));
    }
    let row = SessionInfo {
        ssh: None,
        ..info.clone()
    };
    match place_of(st, &row) {
        Place::Open { dir, shown, fell_back } => Ok((Some((dir, shown)), fell_back)),
        Place::Unopenable {
            shown,
            why: Why::Gone | Why::GoneWithLaunch,
        } => Err(gone_sentence(&shown)),
        other @ Place::Unopenable { .. } => Err(other.sentence("Resume")),
        Place::Nowhere => Ok((None, None)),
    }
}

/// Whether `dir` shows as recorded, unchecked: what only shows the command (`Ask::IfRunning`) never reads a WSL
/// distro's share nor asks WSL (ruling 1 of issuecomment-7624903659 on #437), so a folder on a share, or any folder of
/// a WSL tab, is shown as it was recorded, and the click (`Ask::Distro`) checks it before anything starts.
fn quiet(st: &AppState, info: &SessionInfo, dir: &str, ask: Ask) -> bool {
    let wsl_tab = || {
        st.profiles_snapshot()
            .profiles
            .iter()
            .any(|p| p.id == info.profile_id && p.family == marshell_protocol::api::ShellFamily::Wsl)
    };
    ask == Ask::IfRunning && (crate::wsl::share_distro(dir).is_some() || wsl_tab())
}

/// The shell, in the tab's last current directory (the launch directory when that is gone, and said).
fn shell_in_current(st: &AppState, info: &SessionInfo, ask: Ask) -> Result<Plan, String> {
    let (dir, gone) = current_place(st, info, ask)?;
    Ok(Plan {
        starts: Starts::Shell,
        dir,
        gone,
    })
}

/// The shell in the launch directory, because `gone`, where a harness would have started, no longer exists.
fn in_launch(st: &AppState, info: &SessionInfo, gone: String) -> Result<Plan, String> {
    let row = SessionInfo {
        current_dir: None,
        ssh: None,
        ..info.clone()
    };
    match place_of(st, &row) {
        Place::Open { dir, shown, .. } => Ok(Plan {
            starts: Starts::Shell,
            dir: Some((dir, shown)),
            gone: Some(gone),
        }),
        Place::Unopenable {
            why: Why::Gone | Why::GoneWithLaunch,
            ..
        } => Err(gone_sentence(&gone)),
        other @ Place::Unopenable { .. } => Err(other.sentence("Resume")),
        Place::Nowhere => Ok(Plan {
            starts: Starts::Shell,
            dir: None,
            gone: Some(gone),
        }),
    }
}

/// What `resolve` starts for `plan` on the tab `info`: the harness with its conversation, in the mode and preset the
/// tab was launched with when it is the launched one, else the shell.
pub(super) async fn resolve_plan(
    st: &AppState,
    info: &SessionInfo,
    plan: &Plan,
) -> Result<super::sessions::Resolved, (axum::http::StatusCode, String)> {
    let agent = plan.agent();
    let launched = agent.is_some() && agent == info.agent.as_deref();
    let mode = agent
        .and_then(|agent| super::sessions::launch_mode(info.elevated, Some(agent), info.mode.filter(|_| launched)));
    super::sessions::resolve_with(
        st,
        Some(&info.profile_id),
        agent,
        None,
        plan.target(),
        mode,
        info.preset.as_deref().filter(|_| launched),
        true,
        info.elevated,
    )
    .await
}

/// `GET /v1/sessions/{tab}/resume-plan`: what Resume on the tab will run, for the bar to show before the click. A WSL
/// distro is asked about a transcript's path only while it runs, as for every shown command (`Ask::IfRunning`). A live
/// tab has a plan only while Resume would type into its shell; else the answer is why there is none.
pub async fn resume_plan(
    axum::extract::State(st): axum::extract::State<AppState>,
    axum::extract::Path(tab): axum::extract::Path<String>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    use marshell_protocol::api::{ResumeForm, ResumePlan, ResumeStart, SessionState};
    let Some(info) = st.registry().row(&tab) else {
        return (axum::http::StatusCode::NOT_FOUND, "No such terminal.").into_response();
    };
    if info.state == SessionState::Running {
        return match super::typing::typed_plan(&st, &info).await {
            Ok(plan) => axum::Json(plan).into_response(),
            Err(reason) => super::sessions::cannot_resume(reason),
        };
    }
    if let Some(reason) = super::sessions::profile_removed(&st, &info) {
        return super::sessions::cannot_resume(reason);
    }
    let plan = match plan_blocking(&st, &info, Ask::IfRunning).await {
        Ok(plan) => plan,
        Err(reason) => return super::sessions::cannot_resume(reason),
    };
    let run = match resolve_plan(&st, &info, &plan).await {
        Ok(run) => run,
        Err(err) => return err.into_response(),
    };
    let start = match (&plan.starts, run.bare_command()) {
        (Starts::Harness { agent, resume }, Some(command)) => ResumeStart::Harness {
            harness: agent.clone(),
            command: command.to_string(),
            form: match resume {
                Resume::Session(_) => ResumeForm::ById,
                Resume::Last => ResumeForm::ContinueLast,
                Resume::Fresh => ResumeForm::Fresh,
            },
        },
        _ => ResumeStart::Shell {
            profile: run.profile_name.clone(),
        },
    };
    axum::Json(ResumePlan {
        start,
        directory: plan.dir.map(|(_, shown)| shown),
        gone: plan.gone,
    })
    .into_response()
}

/// `plan` on a blocking thread.
pub(super) async fn plan_blocking(st: &AppState, info: &SessionInfo, ask: Ask) -> Result<Plan, String> {
    let (st, info) = (st.clone(), info.clone());
    match tokio::task::spawn_blocking(move || plan(&st, &info, ask)).await {
        Ok(result) => result,
        Err(err) => Err(err.to_string()),
    }
}
