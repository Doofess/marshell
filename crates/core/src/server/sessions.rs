use super::AppState;
use super::agents::install_kind_of;
use super::terminal_colours::{BACKGROUND, Colours};
use crate::agents::codex::supports_no_daemon;
use crate::agents::identify::Missing;
use crate::agents::install::update_argv;
use crate::agents::manifest::mode_label;
use crate::agents::presets::{self, PresetLaunch};
use crate::auth;
use crate::profiles::detect::{
    Program, ResumeTarget, agent_command, build_line, default_shell, harness_argv, line_with_end, mode_args,
    resume_args, start_line,
};
use crate::pty::{FreezeError, Session, SpawnSpec};
use crate::registry::{MarkRefusal, Naming, OwnHooks, Relaunch, ResumeRefusal};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use marshell_protocol::api::{
    CliTask, CliTaskKind, CreateSessionRequest, CreateSessionResponse, InputRequest, RenameRequest, ReopenRequest,
    ReorderRequest, RestartRequest, ResumeError, ScriptKind, SessionInfo, SessionMode, SessionState, SessionsSnapshot,
    SetupResult, ShellFamily,
};
use marshell_protocol::brand;
use marshell_protocol::hook::PeekRows;
use marshell_protocol::install::InstallKind;
use serde::Deserialize;
use std::path::PathBuf;

type ApiError = (StatusCode, String);

/// The profile id of a session started from an explicit `shell` argv.
pub(super) const CUSTOM_PROFILE: &str = "custom";

/// The name an agent session gets when the request names none, and the name a harness gives the row it runs in
/// (`registry::harness_name`). None for any other id; callers validate the id first.
pub(super) use crate::registry::harness_name as agent_display_name;

/// The `name` in `agents.json` of the own agent `agent`, for the row of a tab launched as it, under the rename rules
/// (`Naming::Follows::own`). None for any other id: a supported or recognised harness has a name of its own.
pub(super) fn own_agent_name(agents: &crate::agents::manifest::Agents, agent: &str) -> Option<String> {
    if agent_display_name(agent).is_some() {
        return None;
    }
    crate::history::marks::normalize_name(&agents.manifest(agent)?.name)
}

/// The supported harness whose hooks speak for the own agent `agent` (the owner's ruling of 2026-12-09 on #420): the one
/// `program`, the program word its process starts with and the file found for it, is (a preset that runs `codex`), with
/// that file, whose version gates the harness's status. Only that program counts, never another command `agents.json`
/// lists for it: a wrapper listed before `codex` runs `codex exec` inside it, which is no preset that runs Codex. None for
/// any other id, which has hooks of its own or none.
fn own_agent_hooks(
    agents: &crate::agents::manifest::Agents,
    agent: &str,
    program: Option<&(String, Option<PathBuf>)>,
) -> Option<OwnHooks> {
    if agent_display_name(agent).is_some() || agents.manifest(agent).is_none() {
        return None;
    }
    let (word, file) = program?;
    let harness = crate::profiles::detect::adapter_of_exe(&crate::profiles::detect::program_name(word))?;
    Some(OwnHooks {
        harness: harness.to_string(),
        program: file.clone(),
    })
}

/// The harness, supported or recognised, the own agent `agent`'s program is (a preset that runs `grok`): the program word
/// its process starts with, by the program names the harness tables give (`Agents::agent_of_exe`), as `own_agent_hooks`
/// reads it, and an `agent` by where the search found its file, as the watcher names a running one
/// (`Agents::agent_of_process`, #509): Grok Build's in `.grok\bin`, Cursor CLI's in `cursor-agent`. Else by the
/// recognised table's commands: Cursor CLI's Windows command `agent`, found anywhere else or not searched for, may be
/// either (`docs/research/2026-12-07-recognised-official-install.md`, finding 3), and stays Cursor CLI's (#464). The
/// delivery seam judges the own agent by it (#464). None for any other id.
fn own_agent_program(
    agents: &crate::agents::manifest::Agents,
    agent: &str,
    program: Option<&(String, Option<PathBuf>)>,
) -> Option<String> {
    if agent_display_name(agent).is_some() || agents.manifest(agent).is_none() {
        return None;
    }
    let (word, file) = program?;
    let name = crate::profiles::detect::program_name(word);
    crate::agents::manifest::Agents::shipped()
        .agent_of_process(&name, || file.clone())
        .or_else(|| {
            crate::agents::recognised::RECOGNISED
                .iter()
                .find(|r| r.commands.contains(&name.as_str()))
                .map(|r| r.id.to_string())
        })
}

/// The arguments that take `agent`, starting `program`, to the conversation `target` names. An own agent's manifest has
/// only "continue the last one", which could bring back another conversation, so a conversation by its id (History's
/// Resume and Fork of an own agent's conversation, #526) takes the arguments of the supported harness its program is
/// (`own_agent_hooks`), and an own agent whose program is none can't open one: Err says so. Its continue stays its own.
pub(super) fn resume_args_of(
    agents: &crate::agents::manifest::Agents,
    agent: &str,
    program: Option<&(String, Option<PathBuf>)>,
    target: ResumeTarget,
) -> Result<Vec<String>, String> {
    let by_id = matches!(
        target,
        ResumeTarget::Session(_) | ResumeTarget::SessionIn(..) | ResumeTarget::Fork(_)
    );
    let Some(name) = own_agent_name(agents, agent).filter(|_| by_id) else {
        return Ok(resume_args(agents, agent, target));
    };
    match own_agent_hooks(agents, agent, program) {
        Some(own) => Ok(resume_args(agents, &own.harness, target)),
        None => Err(format!("{name} can't open a conversation by its id.")),
    }
}

/// The supported harness the own agent `agent`'s program is, as a tab of the profile `profile_id` (None: the default one)
/// would start it (`program_of`, as `resolve` finds it), whose hooks speak for it: whose conversations it can open by
/// their id, with that program's word. Ok(None) when its program is none, Err when it isn't found. Searches PATH off the
/// async workers.
pub(super) async fn own_agent_harness(
    st: &AppState,
    profile_id: Option<&str>,
    agent: &str,
) -> Result<Option<(String, String)>, ApiError> {
    let profile = {
        let doc = st.0.profiles.lock().unwrap();
        let id = profile_id.filter(|id| !id.is_empty()).unwrap_or(&doc.default_id);
        doc.profiles.iter().find(|p| p.id == id).cloned()
    };
    let Some(p) = profile else {
        return Ok(None);
    };
    let program = program_of(st, agent, p.family, &p.env).await?;
    Ok(own_agent_hooks(&st.agents(), agent, Some(&program)).map(|own| (own.harness, program.0)))
}

/// The recognised harness `agent` names, if it does. One starts with its plain command: no mode, first prompt or resume.
pub(super) fn recognised(agent: Option<&str>) -> Option<&'static crate::agents::recognised::Recognised> {
    agent.and_then(crate::agents::recognised::get)
}

/// The variables a session starts with before ours: the terminal's `colours` (`COLORFGBG` and `TERMINAL_BACKGROUND`,
/// neither when they are unknown), then the profile's own, which come after so a profile can override them. `PATH` has
/// Marshell's `bin` folder in front (the profile's own `PATH` if it sets one, else `tab_path`, the PATH a new
/// tab gets, which on Windows has the registry's current value; the app's own if that can't be read), so an agent in
/// the session runs `marshell` by name. That is this session's environment only; nothing is written to the
/// person's own PATH. A WSL session is a Linux that can't run it (slice 6j).
fn spawn_env(
    colours: &Colours,
    profile_env: &[(String, String)],
    home: &std::path::Path,
    family: ShellFamily,
    tab_path: Option<&std::ffi::OsStr>,
) -> Vec<(String, String)> {
    let mut env = colours.env();
    // The person's own `TERMINAL_BACKGROUND` by the name programs look for, in whichever case they wrote it: Windows
    // takes them for one variable, but a WSL distro and Git Bash find a name only by its exact case.
    env.extend(profile_env.iter().cloned().map(|(name, value)| {
        if crate::outside::same_name(&name, BACKGROUND) {
            (BACKGROUND.to_string(), value)
        } else {
            (name, value)
        }
    }));
    if family != ShellFamily::Wsl {
        let is_path = |key: &str| {
            if cfg!(windows) {
                key.eq_ignore_ascii_case("PATH")
            } else {
                key == "PATH"
            }
        };
        let slot = env.iter().position(|(k, _)| is_path(k));
        let rest = match slot {
            Some(i) => std::ffi::OsString::from(&env[i].1),
            None => tab_path
                .map(std::ffi::OsStr::to_os_string)
                .or_else(|| std::env::var_os("PATH"))
                .unwrap_or_default(),
        };
        // Split first: `join_paths` would take a whole PATH as one folder and quote it.
        let parts = std::iter::once(crate::paths::bin_dir(home)).chain(std::env::split_paths(&rest));
        // A folder that can't be in a PATH (it holds the separator) is left out rather than breaking the PATH.
        if let Ok(joined) = std::env::join_paths(parts) {
            let joined = joined.to_string_lossy().into_owned();
            match slot {
                Some(i) => env[i].1 = joined,
                None => env.push(("PATH".to_string(), joined)),
            }
        }
    }
    env
}

/// Refuses a preset that is unknown, or that is not on Claude Code. A DeepSeek launch changes Claude Code's
/// environment only, so it has no meaning for another agent or a plain shell.
fn check_preset(agent: Option<&str>, preset: &str) -> Result<(), ApiError> {
    match preset {
        presets::DEEPSEEK if agent == Some("claude") => Ok(()),
        presets::DEEPSEEK => Err((StatusCode::BAD_REQUEST, presets::CLAUDE_ONLY.into())),
        other => Err((StatusCode::BAD_REQUEST, format!("Unknown preset: {other}."))),
    }
}

/// The environment a preset adds, built from the key as it is now. A refusal
/// (no key, a WSL profile) is a 400 and never starts anything.
fn preset_launch(st: &AppState, preset: &str, family: ShellFamily) -> Result<PresetLaunch, ApiError> {
    match preset {
        presets::DEEPSEEK => {
            presets::deepseek((st.0.deepseek_key)(), family).map_err(|message| (StatusCode::BAD_REQUEST, message))
        }
        other => Err((StatusCode::BAD_REQUEST, format!("Unknown preset: {other}."))),
    }
}

/// What to run: the profile it came from, the argv, and the profile's env and folder.
/// No `Debug`: `env` can hold a preset's key.
pub(super) struct Resolved {
    pub(super) profile_id: String,
    pub(super) profile_name: String,
    pub(super) family: ShellFamily,
    pub(super) argv: Vec<String>,
    /// The agent's command line before the shell wrapper; the restart and resume bars show `bare_command`.
    pub(super) command: Option<String>,
    /// The program word the agent's command line starts with, and the file the search found for it (`find_program`). None
    /// for a plain shell.
    program: Option<(String, Option<PathBuf>)>,
    pub(super) env: Vec<(String, String)>,
    /// Variables the child must not inherit, on top of the session markers: a preset's.
    env_remove: Vec<String>,
    /// Inherited variables the child must not get, decided at spawn from the environment the pty really builds.
    env_strip: Option<fn(&str) -> bool>,
    pub(super) cwd: Option<String>,
    /// Shell integration is on, so the output carries prompt marks.
    marks: bool,
    /// The nonce the shell's script attests its own marks with (#434), and the variables that carry it. Only a start
    /// that runs the script (`marks`) hands it on.
    nonce: Option<crate::shell::Nonce>,
    /// For an agent: the argv that also writes the end mark once the agent returns to its shell, and that mark's secret.
    /// Only a session Marshell hosts runs it (`spawn_into_map`); a console outside Marshell runs the plain `argv`.
    pub(super) end: Option<EndMarked>,
}

/// A launch argv that writes the end mark (`line_with_end`), and the per-launch secret the mark carries. Where the
/// shell has integration, the shell left behind once the harness returns has it too (`shell::integrate_after`, #423):
/// `leftover` is set, `env` holds the variables it adds, and `nonce` the one its marks are attested with.
pub(super) struct EndMarked {
    argv: Vec<String>,
    secret: String,
    env: Vec<(String, String)>,
    nonce: Option<crate::shell::Nonce>,
    leftover: bool,
}

impl Resolved {
    /// `command` as a person would type it: PowerShell's call operator is left off before a bare program name, and kept
    /// before a quoted one or a block (`detect::batch_scope`), which PowerShell runs only with it.
    pub(super) fn bare_command(&self) -> Option<&str> {
        let command = self.command.as_deref()?;
        match command.strip_prefix("& ") {
            Some(rest) if self.family == ShellFamily::PowerShell && !rest.starts_with(['\'', '"', '{']) => Some(rest),
            _ => Some(command),
        }
    }
}

/// Finds the profile (the default when `profile_id` is None) and builds the argv for the agent.
/// With a `resume` target the agent is told to continue that conversation, and there is no prompt.
/// The mode becomes the agent's own flags; a plain shell has none.
/// A Codex launch reads Codex's version first (off the async workers), to know whether it takes `--no-daemon`.
/// A `preset` adds its environment and takes the inherited provider variables away. It is looked at again on every
/// start (a Restart, a Resume, a Reopen), so a key that is gone is a 400 and never a plain Claude session.
pub(super) async fn resolve(
    st: &AppState,
    profile_id: Option<&str>,
    agent: Option<&str>,
    prompt: Option<&str>,
    resume: Option<ResumeTarget<'_>>,
    mode: Option<SessionMode>,
    preset: Option<&str>,
) -> Result<Resolved, ApiError> {
    resolve_with(st, profile_id, agent, prompt, resume, mode, preset, true, false).await
}

/// `resolve`, where `daemonless` says whether it is for a session Marshell starts. Its Codex gets `--no-daemon`, and its
/// line names the file its shell starts (`start_line`). A console the person opens outside runs the plain command, as the
/// copied line does.
#[allow(clippy::too_many_arguments)]
pub(super) async fn resolve_with(
    st: &AppState,
    profile_id: Option<&str>,
    agent: Option<&str>,
    prompt: Option<&str>,
    resume: Option<ResumeTarget<'_>>,
    mode: Option<SessionMode>,
    preset: Option<&str>,
    daemonless: bool,
    elevated: bool,
) -> Result<Resolved, ApiError> {
    if let Some(preset) = preset {
        check_preset(agent, preset)?;
    }
    // A recognised harness starts with its plain command: a conversation to resume is refused, and a mode or a
    // continue is dropped (a create that asks for a mode is refused before this, in `create_as`).
    let (resume, mode) = match recognised(agent) {
        Some(r)
            if matches!(
                resume,
                Some(ResumeTarget::Session(_) | ResumeTarget::SessionIn(..) | ResumeTarget::Fork(_))
            ) =>
        {
            return Err((
                StatusCode::BAD_REQUEST,
                format!(
                    "{} starts with its plain command, so Marshell can't resume its conversations.",
                    r.cli
                ),
            ));
        }
        Some(_) => (None, None),
        None => (resume, mode),
    };
    let no_daemon = daemonless && agent == Some("codex") && codex_takes_no_daemon(st, elevated).await?;
    let agents = st.agents();
    // An own agent has a mode only where its manifest maps one.
    let flagged = agent
        .and_then(|a| agents.manifest(a))
        .map(|m| (m.id.as_str(), m.name.as_str()));
    if let (Some((id, name)), Some(mode)) = (flagged, mode)
        && mode_args(&agents, id, mode).is_none()
    {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("{name} has no {} mode.", mode_label(mode)),
        ));
    }
    // Copy the profile out so the lock is gone before any await.
    let profile = {
        let doc = st.0.profiles.lock().unwrap();
        let id = profile_id.filter(|id| !id.is_empty()).unwrap_or(&doc.default_id);
        doc.profiles.iter().find(|p| p.id == id).cloned()
    };
    match (profile, profile_id) {
        (Some(p), _) => {
            // Before anything is looked up: the refusal is the same whether or not the program is installed.
            let launch = preset.map(|id| preset_launch(st, id, p.family)).transpose()?;
            // A WSL distro's harness is told the conversation's folder as the distro names it.
            let mut held = None;
            let resume = crate::profiles::detect::in_shell(p.family, resume, &mut held);
            let program = match agent {
                None => None,
                Some(id) => Some(program_of(st, id, p.family, &p.env).await?),
            };
            // An own agent whose program is Codex's is held to what holds a tab of Codex (slice 6a decisions 12 and 14,
            // the lead's ruling on #526), by the version of the file found for it: it gets `--no-daemon` where that
            // Codex takes it, and starts as administrator only then. In a WSL profile no file is searched for
            // (`program_of`), so there it goes by the version a tab of Codex goes by (`codex_takes_no_daemon`).
            let no_daemon = match agent.and_then(|id| own_agent_hooks(&agents, id, program.as_ref())) {
                Some(own) if daemonless && own.harness == "codex" => {
                    let file = own.program;
                    let version = codex_version_at(st, move |asker| file.or_else(|| asker.agent_exe_of("codex"))).await;
                    if elevated && let Some(reason) = crate::agents::codex::admin_unavailable(version.as_deref()) {
                        return Err((StatusCode::CONFLICT, reason));
                    }
                    supports_no_daemon(version.as_deref())
                }
                _ => no_daemon,
            };
            let file = match &program {
                Some((word, _)) => shell_file_of(st, p.family, &p.env, word).await?,
                None => None,
            };
            let command = agent
                .zip(program.as_ref())
                .map(|(id, launched)| {
                    let extra = match resume {
                        Some(target) => resume_args_of(&agents, id, Some(launched), target)?,
                        None => Vec::new(),
                    };
                    let prompt = if resume.is_some() { None } else { prompt };
                    let write =
                        |program: Program| build_line(&p, &agents, id, program, prompt, &extra, mode, no_daemon);
                    let word = launched.0.as_str();
                    // A tab's own start, and what its bars show, name the file its shell starts (#563).
                    if daemonless {
                        start_line(&p, word, file.as_deref(), write)
                    } else {
                        write(Program::of_command(word))
                    }
                })
                .transpose()
                .map_err(|msg| (StatusCode::BAD_REQUEST, msg))?;
            let mut argv = command
                .as_ref()
                .map_or_else(|| p.command.clone(), |line| harness_argv(&p, line.clone()));
            // A new secret for each start, so a mark a program prints, or one from an earlier process, can't pass.
            // Where the shell has integration, the shell the harness leaves behind has it too (#423), with a new nonce.
            let end = command.as_ref().map(|line| {
                let secret = auth::random_hex(16);
                let marked = line_with_end(&p, line.clone(), &secret);
                let after =
                    st.0.shell_dir.as_ref().and_then(|dir| {
                        crate::shell::integrate_after(&p, dir, &|k| std::env::var(k).ok(), &marked).ok()
                    });
                match after {
                    Some(applied) => EndMarked {
                        argv: applied.argv,
                        secret,
                        env: applied.env,
                        nonce: applied.nonce,
                        leftover: true,
                    },
                    None => EndMarked {
                        argv: harness_argv(&p, marked),
                        secret,
                        env: Vec::new(),
                        nonce: None,
                        leftover: false,
                    },
                }
            });
            let mut env = p.env.clone();
            let mut env_remove = Vec::new();
            let mut env_strip = None;
            if let Some(launch) = launch {
                // The profile's own provider variables too: an ANTHROPIC_API_KEY set there must not reach the preset's endpoint.
                env.retain(|(name, _)| !presets::strips(name));
                env.extend(launch.env);
                env_remove = launch.env_remove;
                env_strip = Some(presets::strips as fn(&str) -> bool);
            }
            let mut marks = false;
            let mut nonce = None;
            // Shell integration is for a plain shell; an agent session runs the agent instead.
            if agent.is_none()
                && let Some(dir) = &st.0.shell_dir
                && let Ok(applied) = crate::shell::integrate(&p, dir, &|k| std::env::var(k).ok())
            {
                argv = applied.argv;
                // After the profile's env, so ours win.
                env.extend(applied.env);
                marks = true;
                // A new one for each start, as the end mark's secret is.
                nonce = applied.nonce;
            }
            Ok(Resolved {
                profile_id: p.id,
                profile_name: p.name,
                family: p.family,
                argv,
                command,
                program,
                env,
                env_remove,
                env_strip,
                cwd: p.cwd,
                marks,
                nonce,
                end,
            })
        }
        // A reopened session that started from an explicit argv has no argv to restore.
        (None, Some(CUSTOM_PROFILE)) => Ok(custom(default_shell())),
        (None, id) => Err((
            StatusCode::BAD_REQUEST,
            format!("Unknown profile: {}.", id.unwrap_or("(default)")),
        )),
    }
}

/// `find_program`, off the async workers.
pub(super) async fn program_of(
    st: &AppState,
    id: &str,
    family: ShellFamily,
    profile_env: &[(String, String)],
) -> Result<(String, Option<PathBuf>), ApiError> {
    let (st, id, env) = (st.clone(), id.to_string(), profile_env.to_vec());
    tokio::task::spawn_blocking(move || find_program(&st, &id, family, &env))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

/// `AgentFinder::shell_file` for the program word `word` in a tab of a profile with the environment `profile_env`, off
/// the async workers.
async fn shell_file_of(
    st: &AppState,
    family: ShellFamily,
    profile_env: &[(String, String)],
    word: &str,
) -> Result<Option<PathBuf>, ApiError> {
    let (finder, word) = (st.agent_finder(profile_env), word.to_string());
    tokio::task::spawn_blocking(move || finder.shell_file(family, &word))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// The program word an agent starts with in a shell of `family`, and the file the search found for it (None where
/// nothing was searched for: a supported harness's fixed command, or a WSL distro's). A manifest agent's (a recognised
/// harness or an own agent) is the first of its commands that resolves on PATH as that agent, or the path the search
/// found when the bare command would not run that file (Copilot CLI past VS Code's launcher, or in its winget folder;
/// Qwen Code in its standalone folder); a WSL distro has its own PATH, so there it is the first command. A supported
/// harness's is fixed. In Command Prompt every agent's is the full path of its file, so one whose file isn't found is
/// refused (#543). An unknown id gets itself, and `launch_argv` refuses it. Blocking: it searches the PATH, and a version
/// check may run the program's `--version`.
pub(super) fn find_program(
    st: &AppState,
    id: &str,
    family: ShellFamily,
    profile_env: &[(String, String)],
) -> Result<(String, Option<PathBuf>), ApiError> {
    let finder = st.agent_finder(profile_env).for_shell(family);
    let Some(m) = st.agents().manifest(id).cloned() else {
        return match agent_command(id) {
            Some(command) if family == ShellFamily::Cmd => match finder.path_of(command) {
                Some(file) => Ok((file.to_string_lossy().into_owned(), Some(file))),
                None => Err((StatusCode::BAD_REQUEST, off_path(&finder, id, command) + ".")),
            },
            command => Ok((command.unwrap_or(id).to_string(), None)),
        };
    };
    if family == ShellFamily::Wsl {
        return Ok((m.commands.first().cloned().unwrap_or_else(|| id.to_string()), None));
    }
    let versions = st.0.agent_versions.clone();
    let name = m.name.clone();
    // The program's own name: beside another program of the same command, the product's name (GitHub Copilot beside VS
    // Code's shim) could be read as that one. An own agent's entry that didn't parse may have none.
    let program = if m.cli.trim().is_empty() {
        m.name.clone()
    } else {
        m.cli.clone()
    };
    let found = finder
        .find(&m, &|p| versions.get(p))
        .map(|found| (finder.launch_word(&found), Some(found.path)));
    match found {
        Ok(program) => Ok(program),
        // A command by that name exists, but in a folder the table gives to another program, so "isn't on PATH" would
        // be wrong.
        Err(Missing::Rejected { path }) => Err((
            StatusCode::BAD_REQUEST,
            format!(
                "Only {} was found, and it isn't {program}. Install {program}, then try again.",
                path.display()
            ),
        )),
        Err(missing @ (Missing::NotOnPath | Missing::WrongVersion { .. })) => {
            let commands: Vec<&str> = m.commands.iter().map(String::as_str).collect();
            let passed_over = (missing == Missing::NotOnPath)
                .then(|| finder.passed_over(&commands))
                .flatten();
            Err((
                StatusCode::BAD_REQUEST,
                match passed_over {
                    Some(why) => format!("{name} was found only as {why}."),
                    None => format!("{name} isn't installed, or isn't on PATH."),
                },
            ))
        }
    }
}

/// Whether the Codex that sessions run accepts `--no-daemon` (slice 6a decision 14). A cold version
/// cache runs `codex --version`, so this goes through `spawn_blocking`.
async fn codex_takes_no_daemon(st: &AppState, elevated: bool) -> Result<bool, ApiError> {
    let version = codex_version_at(st, |asker| asker.agent_exe_of("codex")).await;
    if elevated && let Some(reason) = crate::agents::codex::admin_unavailable(version.as_deref()) {
        return Err((StatusCode::CONFLICT, reason));
    }
    Ok(supports_no_daemon(version.as_deref()))
}

/// The Codex version of the file `exe` names, or the one a test pinned. A cold version cache runs it, so this goes
/// through `spawn_blocking`.
async fn codex_version_at<F>(st: &AppState, exe: F) -> Option<String>
where
    F: FnOnce(&AppState) -> Option<PathBuf> + Send + 'static,
{
    let asker = st.clone();
    tokio::task::spawn_blocking(move || {
        let exe = exe(&asker);
        asker.codex_version(exe.as_deref())
    })
    .await
    .ok()
    .flatten()
}

fn custom(argv: Vec<String>) -> Resolved {
    Resolved {
        profile_id: CUSTOM_PROFILE.into(),
        profile_name: "Shell".into(),
        family: ShellFamily::Posix,
        argv,
        command: None,
        program: None,
        env: Vec::new(),
        env_remove: Vec::new(),
        env_strip: None,
        cwd: None,
        marks: false,
        nonce: None,
        end: None,
    }
}

/// The argv of a sign-in or update tab for `agent`, built from the CLI's own command. `exe` is the file as found
/// (a `.cmd` shim stays a shim); `install` is how it was installed, which picks the update command.
pub(super) fn cli_task_argv(
    agent: &str,
    kind: CliTaskKind,
    exe: &std::path::Path,
    install: &InstallKind,
) -> Result<Vec<String>, ApiError> {
    let name =
        agent_display_name(agent).ok_or_else(|| (StatusCode::BAD_REQUEST, format!("Unknown agent: {agent}.")))?;
    match kind {
        CliTaskKind::SignIn => {
            let args: &[&str] = match agent {
                "claude" => &["auth", "login"],
                "codex" => &["login"],
                _ => return Err((StatusCode::BAD_REQUEST, format!("{name} has no sign-in command."))),
            };
            // A shim is not a program the pty can start: cmd.exe runs it.
            let shim = exe
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
            let mut argv: Vec<String> = if shim {
                ["cmd.exe", "/d", "/c"].map(String::from).to_vec()
            } else {
                Vec::new()
            };
            argv.push(exe.to_string_lossy().into_owned());
            argv.extend(args.iter().map(|a| a.to_string()));
            Ok(argv)
        }
        CliTaskKind::Update => update_argv(agent, install, exe).ok_or_else(|| {
            (
                StatusCode::CONFLICT,
                format!("Marshell can't tell how {name} was installed."),
            )
        }),
    }
}

/// The refusal for a CLI-task request that also names something else to run.
const CLI_TASK_ONLY: &str = "A sign-in or update terminal takes nothing else.";

/// Starts a sign-in or update tab. The core builds the command from the CLI it finds, and the tab runs it as a custom
/// argv in the home folder. It is remembered for no folder, and a restart or a reopen starts the default shell, so an
/// update never runs again by itself. A sign-in tab is not recorded: what is typed and printed there is a credential's.
async fn start_cli_task(
    st: &AppState,
    req: CreateSessionRequest,
    task: CliTask,
) -> Result<CreateSessionResponse, ApiError> {
    if req.shell.is_some() || req.agent.is_some() || req.prompt.is_some() || req.mode.is_some() || req.preset.is_some()
    {
        return Err((StatusCode::BAD_REQUEST, CLI_TASK_ONLY.into()));
    }
    let Some(name) = agent_display_name(&task.agent) else {
        return Err((StatusCode::BAD_REQUEST, format!("Unknown agent: {}.", task.agent)));
    };
    // The same file and install type the Accounts page showed. Looking for it may touch the disk.
    let looked = {
        let (st, agent) = (st.clone(), task.agent.clone());
        tokio::task::spawn_blocking(move || {
            st.agent_exe_of(&agent).map(|exe| {
                let install = install_kind_of(&agent, &exe);
                (exe, install)
            })
        })
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    };
    let Some((exe, install)) = looked else {
        return Err((StatusCode::CONFLICT, format!("{name} isn't installed.")));
    };
    let argv = cli_task_argv(&task.agent, task.kind, &exe, &install)?;
    let title = match task.kind {
        CliTaskKind::SignIn => format!("Sign in to {name}"),
        CliTaskKind::Update => format!("Update {name}"),
    };
    start_session(
        st,
        custom(argv),
        None,
        Some(title),
        None,
        (req.cols, req.rows),
        Colours::sent(req.terminal_background.as_deref(), req.color_scheme),
        None,
        None,
        task.kind != CliTaskKind::SignIn,
    )
    .await
}

/// Refuses a supported harness whose program is not on PATH. The shell would start anyway and say so
/// itself, so look for the agent first. A WSL distro has its own PATH: those are not checked. A manifest agent was
/// looked for already, when its program word was chosen (`program_of`).
pub(super) fn check_agent_installed(st: &AppState, run: &Resolved, agent: Option<&str>) -> Result<(), ApiError> {
    check_on_path(st, run.family, &run.env, agent)
}

/// `check_agent_installed` for a start in Command Prompt that isn't resolved yet: its line names the harness's file, so
/// without one `resolve` answers a plain error where the tab's bar shows this reason. Any other shell is checked after.
pub(super) fn check_before_command_prompt(
    st: &AppState,
    profile_id: Option<&str>,
    agent: Option<&str>,
) -> Result<(), ApiError> {
    let env = {
        let doc = st.0.profiles.lock().unwrap();
        let id = profile_id.filter(|id| !id.is_empty()).unwrap_or(&doc.default_id);
        doc.profiles
            .iter()
            .find(|p| p.id == id && p.family == ShellFamily::Cmd)
            .map(|p| p.env.clone())
    };
    env.map_or(Ok(()), |env| check_on_path(st, ShellFamily::Cmd, &env, agent))
}

fn check_on_path(
    st: &AppState,
    family: ShellFamily,
    env: &[(String, String)],
    agent: Option<&str>,
) -> Result<(), ApiError> {
    if let Some(agent) = agent
        && family != ShellFamily::Wsl
        && st.agents().manifest(agent).is_none()
        && let Some(command) = agent_command(agent)
        && let finder = st.agent_finder(env).for_shell(family)
        && !finder.on_path(command)
    {
        return Err((StatusCode::BAD_REQUEST, off_path(&finder, agent, command) + "."));
    }
    Ok(())
}

/// Why the supported harness `agent`, whose command is `command`, doesn't start: `finder` finds no file of it, or only
/// one Command Prompt can't start. With no full stop, for a sentence that goes on.
pub(super) fn off_path(finder: &super::AgentFinder, agent: &str, command: &str) -> String {
    let name = agent_display_name(agent).unwrap_or(command);
    match finder.passed_over(&[command]) {
        Some(why) => format!("{name} was found only as {why}"),
        None => format!("{name} isn't installed or isn't on PATH"),
    }
}

/// The folder a session starts in: the requested one, else the profile's, else `fallback`, else the home folder.
/// A blank profile folder counts as none, so the core and the launcher's "started in" line agree.
pub(super) fn start_folder(run: &Resolved, requested: Option<String>, fallback: Option<String>) -> String {
    let home = dirs::home_dir().map(|p| p.to_string_lossy().into_owned());
    requested
        .filter(|c| !c.is_empty())
        .or(run.cwd.clone().filter(|c| !c.trim().is_empty()))
        .or(fallback.filter(|c| !c.is_empty()))
        .or(home)
        .unwrap_or_default()
}

/// `start_folder` with the default folder as the fallback. The disk is only looked at when neither a request nor the
/// profile names a folder. Only a new session from the create route asks this; a restart, a resume and the rest keep
/// the folder they have.
pub(super) async fn folder_for(st: &AppState, run: &Resolved, requested: Option<String>) -> String {
    let named =
        requested.as_deref().is_some_and(|c| !c.is_empty()) || run.cwd.as_deref().is_some_and(|c| !c.trim().is_empty());
    let fallback = if named { None } else { st.default_folder_now().await };
    start_folder(run, requested, fallback)
}

/// Reserves the row, starts the process and records it. A failed spawn drops the row.
#[allow(clippy::too_many_arguments)]
pub(super) async fn start_session(
    st: &AppState,
    run: Resolved,
    agent: Option<String>,
    name: Option<String>,
    cwd: Option<String>,
    size: (u16, u16),
    colours: Colours,
    mode: Option<SessionMode>,
    preset: Option<String>,
    record: bool,
) -> Result<CreateSessionResponse, ApiError> {
    start_session_as(
        st, run, agent, name, cwd, size, colours, mode, preset, record, None, None, false,
    )
    .await
}

/// Starts a repo's `setup` or `run` script as a session: no agent, `argv` as given, and the row marked with `script`.
/// The row's relaunch is the plain default shell in that folder (a restart or reopen never runs the script again),
/// and nothing of it is remembered as the folder's launcher choice.
pub(super) async fn start_script(
    st: &AppState,
    argv: Vec<String>,
    name: &str,
    cwd: String,
    size: (u16, u16),
    colours: Colours,
    script: ScriptKind,
) -> Result<CreateSessionResponse, ApiError> {
    // The default profile with the script as its argv: the row and its Resume or Restart name that profile and run its
    // plain shell. No shell integration is injected into a script's shell. With no default profile, the argv runs as a
    // custom one.
    let run = match resolve(st, None, None, None, None, None, None).await {
        Ok(mut run) => {
            run.argv = argv;
            run.marks = false;
            run.nonce = None;
            run.end = None;
            run
        }
        Err(_) => custom(argv),
    };
    start_session_as(
        st,
        run,
        None,
        Some(name.to_string()),
        Some(cwd),
        size,
        colours,
        None,
        None,
        true,
        Some(script),
        None,
        false,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn start_session_as(
    st: &AppState,
    run: Resolved,
    agent: Option<String>,
    name: Option<String>,
    cwd: Option<String>,
    size: (u16, u16),
    colours: Colours,
    mode: Option<SessionMode>,
    preset: Option<String>,
    record: bool,
    script: Option<ScriptKind>,
    setup: Option<SetupResult>,
    elevated: bool,
) -> Result<CreateSessionResponse, ApiError> {
    check_agent_installed(st, &run, agent.as_deref())?;
    let cwd = start_folder(&run, cwd, None);
    // The base name: the requested one, else the agent, else the profile.
    // A requested name follows the rename rules, whoever asks: control characters dropped, trimmed, 120 characters. It
    // stays; Marshell's own name follows the harness running in the tab, and goes back to the profile's when it exits.
    let requested = name.and_then(|n| crate::history::marks::normalize_name(&n));
    let naming = match requested {
        Some(_) => Naming::Kept,
        None => Naming::Follows {
            shell: run.profile_name.clone(),
            own: agent.as_deref().and_then(|a| own_agent_name(&st.agents(), a)),
        },
    };
    let name = requested.unwrap_or_else(|| {
        let agent_name = agent.as_deref().and_then(agent_display_name);
        agent_name.map_or_else(|| run.profile_name.clone(), String::from)
    });

    let tab_id = auth::new_id("t");
    // The id is new, so the claim always succeeds. Held until the process is in the map, so a
    // Restart that finds the reserved row cannot start a second process for it.
    let _claim = st.claim_start(&tab_id);
    let relaunch = Relaunch {
        elevated,
        profile_id: run.profile_id.clone(),
        agent: agent.clone(),
        cwd: cwd.clone(),
        mode,
        name,
        preset,
    };
    // Off the async workers: finding the launch folder's project may wait for WSL's list of distros (#503).
    let (registry, reserved) = (st.0.registry.clone(), tab_id.clone());
    let generation = tokio::task::spawn_blocking(move || {
        // `launch` sets the own agent's hooks, from the program it starts.
        registry.reserve_script(&reserved, relaunch, script, setup, naming, None)
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if let Err(err) = launch(
        st, &tab_id, generation, run, agent, cwd, size, colours, record, elevated,
    )
    .await
    {
        // A spawn failed, or the tab was closed while it started (then there is no open row to release).
        st.0.registry.release(&tab_id);
        return Err(err);
    }
    Ok(CreateSessionResponse { tab_id, note: None })
}

/// Starts the process for a tab that is already in the registry, and stores its session.
/// The caller undoes the registry change when this fails.
#[allow(clippy::too_many_arguments)]
async fn launch(
    st: &AppState,
    tab_id: &str,
    generation: u64,
    run: Resolved,
    agent: Option<String>,
    cwd: String,
    size: (u16, u16),
    colours: Colours,
    record: bool,
    elevated: bool,
) -> Result<(), ApiError> {
    launch_as(
        st, tab_id, generation, run, agent, cwd, size, colours, record, elevated, None,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn launch_as(
    st: &AppState,
    tab_id: &str,
    generation: u64,
    run: Resolved,
    agent: Option<String>,
    cwd: String,
    size: (u16, u16),
    colours: Colours,
    record: bool,
    elevated: bool,
    started_in: Option<String>,
) -> Result<(), ApiError> {
    // Before the process starts, so its first hook finds them: what its program says of a launched own agent, for this
    // process alone (a new tab, a Resume, a Restart, after `agents.json` changed).
    let hooks = agent
        .as_deref()
        .and_then(|a| own_agent_hooks(&st.agents(), a, run.program.as_ref()));
    st.0.registry.set_own_hooks(tab_id, generation, hooks);
    let own_program = agent
        .as_deref()
        .and_then(|a| own_agent_program(&st.agents(), a, run.program.as_ref()));
    st.0.registry.set_own_program(tab_id, generation, own_program);
    let background = colours.background().map(str::to_string);
    spawn_into_map(
        st, tab_id, generation, run, agent, cwd, size, colours, record, elevated, true,
    )
    .await?;
    // What the tab's next start is given when nobody tells it the background (#344).
    st.0.registry.set_background(tab_id, generation, background.as_deref());
    // A close can land between reserve and insert, when the map has nothing to kill yet.
    // Checking after the insert catches it: a later close finds the session in the map.
    if !st.0.registry.is_open(tab_id) {
        if let Some(session) = st.remove_session(tab_id) {
            session.kill();
        }
        return Err((
            StatusCode::CONFLICT,
            "The terminal was closed while it was starting.".into(),
        ));
    }
    // Only now does a Restart or Resume take the tab back to its launch directory, or to where it started.
    st.0.registry
        .process_started_in(tab_id, generation, started_in.as_deref());
    Ok(())
}

/// `launch` in `cwd`, for a Resume that starts where its plan says: `started_in` is that directory as the row records
/// it (a WSL or Git Bash path as its shell wrote it), where the tab is from the start.
#[allow(clippy::too_many_arguments)]
async fn launch_in(
    st: &AppState,
    tab_id: &str,
    generation: u64,
    run: Resolved,
    agent: Option<String>,
    cwd: String,
    started_in: Option<String>,
    size: (u16, u16),
    colours: Colours,
    record: bool,
    elevated: bool,
) -> Result<(), ApiError> {
    launch_as(
        st, tab_id, generation, run, agent, cwd, size, colours, record, elevated, started_in,
    )
    .await
}

/// Starts the process and stores its session in the sessions map, without touching the registry.
/// The exit and mark callbacks name the tab in the registry and do nothing while it has no row:
/// the shell panel starts here and only gets a row when it is adopted. The exit callback carries
/// `generation`, so a process that a restart replaced cannot mark its successor Exited.
/// `record` is false for a tab whose output must not be kept (a sign-in tab); every other start passes true.
/// `record_project` is false for a start whose folder the user didn't name (the shell panel in the default or the
/// profile's folder), so that folder doesn't become a recent project; every other start passes true.
#[allow(clippy::too_many_arguments)]
pub(super) async fn spawn_into_map(
    st: &AppState,
    tab_id: &str,
    generation: u64,
    run: Resolved,
    agent: Option<String>,
    cwd: String,
    size: (u16, u16),
    colours: Colours,
    record: bool,
    elevated: bool,
    record_project: bool,
) -> Result<(), ApiError> {
    let agent = agent.unwrap_or_else(|| "shell".into());
    let program = run
        .argv
        .first()
        .and_then(|p| std::path::Path::new(p).file_name())
        .map(|p| p.to_string_lossy().into_owned());
    // The profile's variables first, so ours win.
    // Read like a console's is, off the async workers: on Windows it reads the registry.
    let tab_path = tokio::task::spawn_blocking(st.0.tab_path).await.unwrap_or(None);
    let mut env = spawn_env(&colours, &run.env, &st.0.home, run.family, tab_path.as_deref());
    env.extend([
        (brand::env_var("TAB_ID"), tab_id.to_string()),
        (brand::env_var("TERMINAL_ID"), tab_id.to_string()),
        // Which process of the tab this is: the hooks' bridge sends it with each call, so a call from a process a Restart
        // replaced never reaches the new one (#423). A WSL distro's bridge gets it as it gets the tab id, from the
        // Windows environment `wsl.exe` started with.
        (brand::env_var("TAB_GENERATION"), generation.to_string()),
        (brand::env_var("AGENT"), agent.clone()),
        ("TERM".into(), "xterm-256color".into()),
        ("COLORTERM".into(), "truecolor".into()),
    ]);
    // #516: the person's keys are the launched harness's to read until its launch line's end mark, where it is a supported
    // or recognised one, or an own agent whose program is one (`own_agent_program`, as the delivery seam judges it). The
    // program's harness is the one `launch` looked up and set for this process, read back, not looked up again.
    let launched_reads_keys = run.end.is_some()
        && (super::delivery::reads_its_own_keys(&agent)
            || st
                .0
                .registry
                .own_program_of(tab_id, generation)
                .is_some_and(|harness| super::delivery::reads_its_own_keys(&harness)));
    // An agent runs the argv that writes the end mark, and only this process's secret ends its harness. Where its shell
    // has integration, that shell's variables and nonce come with it (#423).
    let (mut argv, end_secret, end_nonce, leftover) = match run.end {
        Some(EndMarked {
            argv,
            secret,
            env: shell_env,
            nonce,
            leftover,
        }) => {
            // After the profile's env, so ours win.
            env.extend(shell_env);
            (argv, Some(secret), nonce, leftover)
        }
        None => (run.argv, None, None, false),
    };
    // Last, so nothing replaces it: the shell's script reads it before anything else runs and clears it (#434). Only a
    // start that runs the script gets it.
    // A WSL tab's entry for `WSLENV` goes on at the spawn, after the person's own value (`SpawnNonce::wslenv`).
    let mut line_file = crate::registry::LineFile::NoScript;
    let nonce = match run.nonce.filter(|_| run.marks).or(end_nonce) {
        Some(crate::shell::Nonce {
            value,
            env: carry,
            wslenv,
            input,
        }) => {
            env.extend(carry);
            let allows = crate::settings::allows_input(&st.0.settings.lock().unwrap());
            let input_file = gets_input_file(input, allows, elevated)
                .then(|| crate::paths::input_file(&st.0.home, &auth::random_hex(16)));
            if let Some(file) = &input_file {
                hand_input_file(file, wslenv.is_some(), &mut argv, &mut env);
                line_file = crate::registry::LineFile::Handed;
            } else if input && !allows {
                line_file = crate::registry::LineFile::SwitchOff;
            }
            Some(crate::pty::SpawnNonce {
                value,
                wslenv,
                input_file,
            })
        }
        None => None,
    };
    // For the tab's Resume bar, which offers a Restart where this process never takes a typed line (#540).
    st.0.registry.set_line_file(tab_id, generation, line_file);
    let attests = nonce.is_some();
    let registry = st.0.registry.clone();
    let exited_tab = tab_id.to_string();
    // Every session passes on terminal notifications, bells and directory reports (a shell Marshell has no script for
    // may report its own, as the session's `current_cwd` already takes); only one with shell integration has prompt
    // marks. A directory report carries this process's generation, so one the replaced process sends late moves
    // nothing. A remote shell's report (`Mark::Remote`) is not this PC's directory: it is the remote directory of the
    // tab's `ssh`, or, from a WSL tab's own distro by its own host name, the tab's (`registry::ssh`).
    let on_mark: Option<crate::pty::MarkCallback> = {
        let registry = st.0.registry.clone();
        let wake = st.0.foreground_wake.clone();
        // Not the `AppState`: it owns this session, so holding it here would be a reference cycle.
        let view = st.view_reader();
        let tab = tab_id.to_string();
        let marks = run.marks;
        // A WSL tab's distro, which may have a host name of its own (`Some(None)`: the default distro), and how to ask
        // it. Asked once per tab, when the first OSC 7 from a host that isn't this PC comes (the owner's ruling of
        // 2026-12-08): a distro is never started just to ask.
        let wsl_distro = (run.family == ShellFamily::Wsl).then(|| crate::wsl::distro_of_argv(&argv));
        let wsl_host = st.0.wsl_host;
        // Set at the shell's first mark with the tab's nonce (#434): from then on its directory is the attested one, and
        // every other report a program's. Until then, as in a tab without a nonce, so a shell whose integration never
        // loads keeps these rules.
        let attested = std::sync::atomic::AtomicBool::new(false);
        // The launch's end mark came: the harness has returned to its shell.
        let returned = std::sync::atomic::AtomicBool::new(false);
        Some(Box::new(move |mark| {
            if let crate::pty::Mark::HarnessEnd(secret) = &mark {
                // Program output can print an end mark too, but not with this launch's secret.
                if end_secret.as_deref() == Some(secret.as_str()) {
                    returned.store(true, std::sync::atomic::Ordering::Relaxed);
                    registry.set_harness_exited(&tab, generation);
                }
                return;
            }
            // An answer to Marshell's input keys (#450) is the guarded write's alone (`Session::type_at_prompt`).
            if matches!(mark, crate::pty::Mark::InputReply { .. }) {
                return;
            }
            if mark == crate::pty::Mark::Attested {
                attested.store(true, std::sync::atomic::Ordering::Relaxed);
                registry.shell_attests(&tab, generation);
                return;
            }
            if attested.load(std::sync::atomic::Ordering::Relaxed) {
                match mark {
                    crate::pty::Mark::Cwd(dir) => return registry.report_attested_dir(&tab, generation, &dir),
                    crate::pty::Mark::Remote(report) => return registry.report_unattested(&tab, generation, report),
                    _ => {}
                }
            }
            // A directory report that waits for the watcher's next reading to place it (`registry::ssh`): read now.
            let placed = || {
                if registry.ssh_watch(&tab).holds {
                    wake.notify_one();
                }
            };
            if let crate::pty::Mark::Cwd(dir) = &mark {
                registry.report_dir(&tab, generation, dir);
                placed();
                return;
            }
            if let crate::pty::Mark::Remote(report) = mark {
                let ask = registry.report_remote(&tab, generation, report);
                placed();
                if ask && let Some(distro) = &wsl_distro {
                    // Off the reader thread: `wsl.exe` may take seconds to answer.
                    let (registry, tab, distro) = (registry.clone(), tab.clone(), distro.clone());
                    std::thread::spawn(move || {
                        if let Some(host) = wsl_host(distro.as_deref()) {
                            registry.set_local_host(&tab, &host);
                        }
                    });
                }
                return;
            }
            // A launched harness's tab whose shell has integration (#423): the prompt marks are the shell's only once the
            // harness has returned to it, by the shell's own attested marks where it attests them, and after the end mark
            // in cmd, which has no nonce. What the harness prints while it runs never reaches the row, as in a launch
            // without integration.
            let shells = leftover
                && if attests {
                    attested.load(std::sync::atomic::Ordering::Relaxed)
                } else {
                    returned.load(std::sync::atomic::Ordering::Relaxed)
                };
            if !marks && !shells && !matches!(mark, crate::pty::Mark::Notify(_) | crate::pty::Mark::Bell) {
                return;
            }
            let wakes = matches!(
                mark,
                crate::pty::Mark::Executed | crate::pty::Mark::Finished(_) | crate::pty::Mark::PromptStart
            );
            // This process's, so a prompt mark that comes once a Restart replaced it is not the new shell's (#554).
            let by = crate::registry::Reporter {
                generation: Some(generation),
                ..(&tab).into()
            };
            // The view is read before the registry lock is taken.
            registry.mark(by, mark, &view());
            // A command just started: look at what it runs now, not up to a second later. After the
            // registry knows the command runs, which is what lets a program be shown for the row. A prompt mark may
            // be a remote shell's, sent through an `ssh` the watcher hasn't seen yet: look for it now too.
            if wakes {
                wake.notify_one();
            }
        }))
    };
    // The command in front of the shell is read at each command line, for the secrets it prints and for a login.
    let classify: crate::pty::Classifier = std::sync::Arc::new(crate::watch::watch_for);
    // `spec` takes the cwd; the closure below records the same folder.
    let marshell_home = st.0.home.clone();
    let project = cwd.clone();
    let unix_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let recording = crate::paths::recordings_dir(&st.0.home).join(format!("{tab_id}-{unix_ms}.cast"));
    let shell = argv.first().cloned();
    // The exit callback runs on the PTY wait thread; preserve the caller's subscriber there.
    let exit_dispatch = tracing::dispatcher::get_default(Clone::clone);
    let spec = SpawnSpec {
        argv,
        cwd: (!cwd.is_empty()).then(|| PathBuf::from(cwd)),
        env,
        // Every session, shell or agent: the markers would reach a shell's children too. The profile's
        // env still wins, since it is applied after. A preset's list follows the markers. The session number that
        // builds before slice 6aa-1 set goes too, in case the app was started from a terminal one of them opened. So does
        // the background of the terminal Marshell was started from, which isn't this one's (#344).
        env_remove: crate::agents::INHERITED_MARKERS
            .iter()
            .map(|k| k.to_string())
            .chain([brand::env_var("SESSION_NUMBER"), BACKGROUND.to_string()])
            .chain(run.env_remove)
            .collect(),
        env_strip: run.env_strip,
        cols: size.0,
        rows: size.1,
        on_exit: Some(Box::new(move |code| {
            tracing::dispatcher::with_default(&exit_dispatch, || {
                // The PTY uses -1 when waiting for the child failed, so its exit code is unknown.
                tracing::info!(tab_id = %exited_tab, exit_code = (code != -1).then_some(code), "session ended");
            });
            registry.mark_exited(&exited_tab, generation, code)
        })),
        on_mark,
        record: record.then_some((recording, shell)),
        classify: Some(classify),
        initial_command: None,
        nonce,
        wslenv: if run.family == ShellFamily::Wsl {
            vec![BACKGROUND.to_string()]
        } else {
            Vec::new()
        },
    };
    let id = tab_id.to_string();
    let spawner = elevated.then(|| st.elevated_spawner());
    // The distro a WSL tab's process starts in is kept with it, for what its hooks report (#547).
    let wsl = (run.family == ShellFamily::Wsl).then(|| super::outside::WslStart::new(st, tab_id, generation, &spec));
    // Spawning touches the OS (process creation, or the UAC prompt and the pipes) and recording writes a file:
    // keep both off the async worker threads.
    let spawned = tokio::task::spawn_blocking(move || {
        let start = || match spawner {
            Some(spawn) => spawn(id, spec),
            None => Session::spawn(id, spec),
        };
        let session = match wsl {
            Some(wsl) => wsl.run(start)?,
            None => start()?,
        };
        // Before the session is in the map, which the person's keys reach it through. A key that came before would count,
        // and a harness that ended already is never put in front (`Session::set_launched_harness`).
        if launched_reads_keys {
            session.set_launched_harness();
        }
        if record_project && !project.is_empty() {
            // The folder the process really started in. `record` skips the user's home folder.
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64);
            if let Err(err) = crate::projects::record(&marshell_home, std::path::Path::new(&project), now_ms) {
                tracing::warn!("could not record the project: {err:#}");
            }
        }
        Ok::<_, anyhow::Error>(session)
    })
    .await;
    let session = match spawned {
        Ok(Ok(session)) => session,
        // No prefix here: the UI already says "Couldn't start a shell." and appends this text.
        Ok(Err(e)) => return Err(spawn_failure(&e)),
        Err(e) => return Err((StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    };
    tracing::info!(tab_id, %agent, program = program.as_deref(), "session started");
    st.insert_session(session);
    Ok(())
}

/// The answer to a start that failed. A declined UAC prompt is a conflict, not a fault; the other helper failures
/// say their own words. Anything else keeps the error chain.
fn spawn_failure(error: &anyhow::Error) -> ApiError {
    match error.downcast_ref::<crate::pty::elevated::ElevatedError>() {
        Some(crate::pty::elevated::ElevatedError::Declined) => (StatusCode::CONFLICT, error.to_string()),
        Some(other) => (StatusCode::INTERNAL_SERVER_ERROR, other.to_string()),
        None => (StatusCode::INTERNAL_SERVER_ERROR, format!("{error:#}")),
    }
}

/// Whether a tab's shell gets the one-shot file Marshell's typed line comes in (#450, `MARSHELL_INPUT_FILE`): only while
/// "Allow Marshell to Input" is on at the start (`allows`), so a person who never turns it on keeps Ctrl+Shift+F9 to F12.
/// Only a shell whose script reads and clears it, as it does the nonce (`shell::Nonce::input`: PowerShell's, bash's, and
/// a WSL tab's bash): one whose script doesn't would hand the path to every program it starts. Never in an
/// administrator tab (review Minor 8): Marshell never types there (`typing::check_shell`, `typing::check_tab`), so that
/// shell gets no path into a folder a medium-integrity process can write, and binds no key.
fn gets_input_file(reads_it: bool, allows: bool, elevated: bool) -> bool {
    reads_it && allows && !elevated
}

/// Hands a tab's shell the one-shot file's path (#450). A WSL tab's `/bin/sh -c` script takes it as its argument
/// (`shell::wsl_input_file_args`) and hands it to bash on fd 9 (the owner's ruling 2 of 2026-12-11): never in the
/// environment, which only `WSLENV` carries into the distro and which `wsl.exe` hands every Windows program the distro
/// starts. Any other shell's script reads `MARSHELL_INPUT_FILE`, and clears it.
fn hand_input_file(file: &std::path::Path, wsl: bool, argv: &mut Vec<String>, env: &mut Vec<(String, String)>) {
    if wsl {
        argv.extend(crate::shell::wsl_input_file_args(file));
    } else {
        env.push((brand::env_var("INPUT_FILE"), file.to_string_lossy().into_owned()));
    }
}

/// The mode a session starts in. A recognised harness has none, whatever was asked or saved (an old launcher saved
/// one); an agent that runs as administrator always starts in Manual, whatever was asked (slice 6j2 decision 2); a
/// shell has none; an ordinary start keeps what was asked.
pub(super) fn launch_mode(elevated: bool, agent: Option<&str>, requested: Option<SessionMode>) -> Option<SessionMode> {
    if recognised(agent).is_some() {
        None
    } else if elevated && agent.is_some() {
        Some(SessionMode::Manual)
    } else {
        requested
    }
}

pub async fn create(
    State(st): State<AppState>,
    Json(req): Json<CreateSessionRequest>,
) -> Result<Json<CreateSessionResponse>, ApiError> {
    create_as(&st, req, false).await.map(Json)
}

/// Starts a session. `window` is true only for the window's own trusted door, which starts administrator sessions
/// and nothing else; the token-guarded route passes false and refuses an elevated start (slice 6j2 decision 10).
pub(super) async fn create_as(
    st: &AppState,
    req: CreateSessionRequest,
    window: bool,
) -> Result<CreateSessionResponse, ApiError> {
    if req.elevated && !cfg!(windows) {
        return Err((StatusCode::BAD_REQUEST, crate::pty::elevated::NON_WINDOWS_COPY.into()));
    }
    if req.elevated && !window {
        return Err((StatusCode::CONFLICT, crate::pty::elevated::API_CREATE_COPY.into()));
    }
    if window && !req.elevated {
        return Err((StatusCode::CONFLICT, crate::pty::elevated::NOT_ELEVATED_COPY.into()));
    }
    if let Some(task) = req.cli_task.clone() {
        // A sign-in or update tab runs a CLI's own command in the home folder: never as administrator.
        if req.elevated {
            return Err((StatusCode::BAD_REQUEST, CLI_TASK_ONLY.into()));
        }
        return start_cli_task(st, req, task).await;
    }
    if let Some(agent) = req.agent.as_deref().filter(|a| !st.agents().is_known(a)) {
        return Err((StatusCode::BAD_REQUEST, format!("Unknown agent: {agent}.")));
    }
    // Only a request that asks for a mode is refused; a start, restart or reopen that only carries one drops it.
    if let (Some(r), Some(_), None) = (recognised(req.agent.as_deref()), req.mode, &req.shell) {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("{} starts with its plain command, so it takes no mode.", r.cli),
        ));
    }
    // An explicit argv keeps the old behaviour: run it as given, as a custom profile.
    // A plain shell has no mode.
    let mode = launch_mode(
        req.elevated,
        req.agent.as_deref().filter(|_| req.shell.is_none()),
        req.mode.filter(|_| req.agent.is_some() && req.shell.is_none()),
    );
    // An explicit argv runs as given, so a preset has nothing to change there.
    if let Some(preset) = req.preset.as_deref() {
        check_preset(req.agent.as_deref().filter(|_| req.shell.is_none()), preset)?;
    }
    let (run, agent) = match req.shell {
        Some(argv) => {
            if argv.is_empty() {
                // `CommandBuilder::from_argv` would panic on an empty argv; refuse it before spawning.
                return Err((StatusCode::BAD_REQUEST, "The shell argv is empty.".into()));
            }
            (custom(argv), None)
        }
        None => (
            resolve_with(
                st,
                req.profile_id.as_deref(),
                req.agent.as_deref(),
                req.prompt.as_deref(),
                None,
                mode,
                req.preset.as_deref(),
                true,
                req.elevated,
            )
            .await?,
            req.agent,
        ),
    };
    let size = (req.cols, req.rows);
    // What the launcher offers next time for this folder. An explicit argv is not a launcher choice.
    let folder = req
        .cwd
        .clone()
        .filter(|c| !c.is_empty() && run.profile_id != CUSTOM_PROFILE);
    let choice = folder.map(|folder| (folder, run.profile_id.clone(), agent.clone()));
    // Only here does a start with no folder fall back to the default folder; it is not remembered as a choice.
    let start_in = folder_for(st, &run, req.cwd.clone()).await;
    let created = start_session_as(
        st,
        run,
        agent,
        req.name,
        Some(start_in),
        size,
        Colours::sent(req.terminal_background.as_deref(), req.color_scheme),
        mode,
        req.preset.clone(),
        true,
        None,
        req.setup,
        req.elevated,
    )
    .await?;
    // Decision 5: elevation is never remembered, and an elevated agent's Manual is forced, not chosen.
    if let Some((folder, profile_id, agent)) = choice.filter(|_| !req.elevated) {
        remember_choice(st, folder, profile_id, agent, mode, req.preset).await;
    }
    Ok(created)
}

/// Saves the launcher choice in layout.json under the layout lock, like `put_view`.
/// The session is already running, so a failed save is only logged.
async fn remember_choice(
    st: &AppState,
    folder: String,
    profile_id: String,
    agent: Option<String>,
    mode: Option<SessionMode>,
    preset: Option<String>,
) {
    let state = st.clone();
    let saved = tokio::task::spawn_blocking(move || {
        let mut current = state.0.layout.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = current.clone();
        crate::layout::remember(&mut next, &folder, profile_id, agent, mode, preset);
        let result = crate::layout::save(&state.0.home, &next);
        // The memory is updated even when the save failed, so the launcher still remembers this run.
        *current = next;
        result
    })
    .await;
    match saved {
        Ok(Ok(())) => {}
        Ok(Err(err)) => tracing::warn!("could not save the launcher choice: {err:#}"),
        Err(err) => tracing::warn!("saving the launcher choice failed: {err}"),
    }
}

pub async fn list(State(st): State<AppState>) -> Json<SessionsSnapshot> {
    Json(st.0.registry.snapshot())
}

#[derive(Deserialize)]
pub struct PeekQuery {
    #[serde(default = "default_peek_lines")]
    lines: usize,
}

fn default_peek_lines() -> usize {
    30
}

/// Returns the session's last rendered rows, after releasing its output lock.
pub async fn peek(
    State(st): State<AppState>,
    Path(tab): Path<String>,
    Query(query): Query<PeekQuery>,
) -> Result<Json<PeekRows>, ApiError> {
    let session = st
        .session(&tab)
        .ok_or((StatusCode::NOT_FOUND, "No such terminal.".into()))?;
    let rows = session.peek(query.lines);
    Ok(Json(PeekRows { rows }))
}

pub async fn rename(
    State(st): State<AppState>,
    Path(tab): Path<String>,
    Json(req): Json<RenameRequest>,
) -> Result<StatusCode, ApiError> {
    let name = crate::history::marks::normalize_name(&req.name)
        .ok_or((StatusCode::BAD_REQUEST, "The name is empty.".into()))?;
    tokio::task::spawn_blocking(move || {
        if !st
            .history()
            .rename_tab(&tab, &name)
            .map_err(|err| (StatusCode::INTERNAL_SERVER_ERROR, format!("{err:#}")))?
        {
            return Err((StatusCode::NOT_FOUND, "No such terminal.".into()));
        }
        Ok(StatusCode::NO_CONTENT)
    })
    .await
    .map_err(|err| (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?
}

#[derive(Deserialize)]
pub struct MutedRequest {
    muted: bool,
}

pub async fn muted(
    State(st): State<AppState>,
    Path(tab): Path<String>,
    Json(req): Json<MutedRequest>,
) -> Result<StatusCode, ApiError> {
    if st.0.registry.set_muted(&tab, req.muted) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err((StatusCode::NOT_FOUND, "No such terminal.".into()))
    }
}

/// Mark unread: the terminal's last finished turn is unread again, held so until the main area shows something else and
/// comes back to it. 409 when no turn has finished in it.
pub async fn mark_unread(State(st): State<AppState>, Path(tab): Path<String>) -> Result<StatusCode, ApiError> {
    match st.0.registry.mark_unread(&tab) {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(MarkRefusal::NotFound) => Err((StatusCode::NOT_FOUND, "No such terminal.".into())),
        Err(MarkRefusal::NoTurn) => Err((StatusCode::CONFLICT, "This terminal has no finished turn.".into())),
    }
}

/// Mark read: every finished turn of the terminal is seen.
pub async fn mark_read(State(st): State<AppState>, Path(tab): Path<String>) -> Result<StatusCode, ApiError> {
    if st.0.registry.mark_read(&tab) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err((StatusCode::NOT_FOUND, "No such terminal.".into()))
    }
}

/// Mark all terminals read: every open terminal's, muted ones included.
pub async fn mark_all_read(State(st): State<AppState>) -> StatusCode {
    st.0.registry.mark_all_read();
    StatusCode::NO_CONTENT
}

pub async fn reorder(State(st): State<AppState>, Json(req): Json<ReorderRequest>) -> Result<StatusCode, ApiError> {
    if st.0.registry.reorder(&req.tab_ids) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err((
            StatusCode::BAD_REQUEST,
            "The list must hold every open terminal exactly once.".into(),
        ))
    }
}

/// Types text into the session as if the user had typed it. The bytes go to the pty as they are;
/// no Enter is added, so the user reads it first and presses Enter themselves. A line break in the
/// text would submit it, so that is refused, and so is every other control character: an Escape
/// can start an encoded Enter (CSI-u, keypad, win32-input-mode) that a harness or ConPTY reads as one.
pub async fn input(State(st): State<AppState>, Path(tab): Path<String>, Json(req): Json<InputRequest>) -> Response {
    let Some(session) = st.session(&tab) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // An administrator session takes input only from Marshell's own window.
    if session.is_elevated() {
        return cannot_resume(crate::pty::elevated::API_WRITE_COPY);
    }
    if session.is_frozen() {
        return cannot_resume("It is paused.");
    }
    if req.text.contains(['\r', '\n']) {
        return (StatusCode::BAD_REQUEST, "The text can't contain a line break.").into_response();
    }
    if super::fill::has_control(&req.text) {
        return (StatusCode::BAD_REQUEST, super::fill::TEXT_REFUSED).into_response();
    }
    // A recognised harness's menus are out of Marshell's sight, and one may take the text as its answer (#464), as for
    // `fill`: the one the row names, and the one a fresh read of the tab's processes finds, since the row's reading may
    // be a second old and the Sidebar Shell's tab has no row. Before the held card is released below.
    let harness = st
        .registry()
        .row(&tab)
        .and_then(|row| super::delivery::harness_in_front(&st, &row));
    if let Some(line) = super::fill::copy_only(harness.as_deref()) {
        return cannot_resume(line);
    }
    let fresh = super::delivery::harness_read_now(&st, &tab, session.clone()).await;
    if let Some(line) = super::fill::copy_only(fresh.as_deref()) {
        return cannot_resume(line);
    }
    // Typed text answers in the terminal, the same as a key in the pane.
    st.holds().release_tab(&tab);
    st.registry().note_input(&tab);
    session.write_input(req.text.into_bytes());
    StatusCode::NO_CONTENT.into_response()
}

/// Where the session's asciicast recording is: the plain file, or the compressed one the storage thread leaves
/// after the program has exited. 404 for an unknown tab, and for one that has no recording.
pub async fn recording(State(st): State<AppState>, Path(tab): Path<String>) -> Response {
    match st.session(&tab).and_then(|s| s.recording_path()) {
        Some(path) => {
            let on_disk = path
                .parent()
                .zip(path.file_name().and_then(|name| name.to_str()))
                .and_then(|(dir, name)| crate::history::cast::resolve(dir, name))
                .unwrap_or(path);
            Json(serde_json::json!({ "path": on_disk })).into_response()
        }
        None => (StatusCode::NOT_FOUND, "This terminal has no recording.").into_response(),
    }
}

/// Always 204, also when the tab is already closed or unknown, so a retry is harmless.
pub async fn close(State(st): State<AppState>, Path(tab): Path<String>) -> StatusCode {
    st.0.registry.close(&tab);
    // After the row is gone, so a request that arrives now finds no session.
    st.opens().drop_session(&tab);
    if let Some(session) = st.remove_session(&tab) {
        session.kill();
    }
    StatusCode::NO_CONTENT
}

/// The body is optional: an empty body reopens the most recently closed session.
pub async fn reopen(State(st): State<AppState>, body: Bytes) -> Result<Json<CreateSessionResponse>, ApiError> {
    let req = if body.iter().all(u8::is_ascii_whitespace) {
        ReopenRequest::default()
    } else {
        serde_json::from_slice::<ReopenRequest>(&body).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?
    };
    reopen_as(&st, req, false).await.map(Json)
}

/// Reopens a closed session. `window` is true only for the window's own trusted door, which reopens administrator
/// sessions and nothing else; the token-guarded route passes false and refuses one (slice 6j2 decision 10).
pub(super) async fn reopen_as(
    st: &AppState,
    req: ReopenRequest,
    window: bool,
) -> Result<CreateSessionResponse, ApiError> {
    // Peek, not take: if the start fails below, the entry stays in the closed list.
    let Some((closed_id, saved)) = st.0.registry.peek_closed(req.tab_id.as_deref()) else {
        return Err((StatusCode::NOT_FOUND, "Nothing to reopen.".into()));
    };
    if saved.elevated != window {
        let copy = if saved.elevated {
            crate::pty::elevated::API_START_COPY
        } else {
            crate::pty::elevated::NOT_ELEVATED_COPY
        };
        return Err((StatusCode::CONFLICT, copy.into()));
    }
    // An administrator agent always comes back in Manual, whatever mode it was closed in (decision 2).
    let mode = launch_mode(saved.elevated, saved.agent.as_deref(), saved.mode);
    // A fresh session from the saved profile, agent, folder and name (not the old row).
    let run = resolve_with(
        st,
        Some(&saved.profile_id),
        saved.agent.as_deref(),
        None,
        None,
        mode,
        saved.preset.as_deref(),
        true,
        saved.elevated,
    )
    .await?;
    let colours = Colours::again(
        req.terminal_background.as_deref(),
        st.0.registry.background_of(&closed_id),
    );
    // The window resizes the terminal as soon as it attaches.
    // A name someone chose comes back; Marshell's own is given again, and follows the harness as before.
    let name = st.0.registry.name_kept(&closed_id).then_some(saved.name);
    let created = start_session_as(
        st,
        run,
        saved.agent,
        name,
        Some(saved.cwd),
        (80, 24),
        colours,
        mode,
        saved.preset,
        true,
        None,
        None,
        saved.elevated,
    )
    .await?;
    // Only now remove the entry. If another reopen took it first, drop the duplicate we started.
    if st.0.registry.take_closed(Some(&closed_id)).is_none() {
        st.0.registry.release(&created.tab_id);
        if let Some(session) = st.remove_session(&created.tab_id) {
            session.kill();
        }
        return Err((StatusCode::NOT_FOUND, "Nothing to reopen.".into()));
    }
    Ok(created)
}

#[derive(Deserialize)]
pub struct ResumeRequest {
    pub(super) cols: u16,
    pub(super) rows: u16,
    /// What the tab's Resume bar showed (`GET .../resume-plan`), exactly as the route answered it. The click works the
    /// plan out again and refuses when it differs (the owner's ruling 17). The token's route takes a request without it
    /// and starts the plan as it is now; the window's door refuses one (`NO_PLAN`). History's Resume ignores it.
    #[serde(default)]
    pub(super) shown: Option<marshell_protocol::api::ResumePlan>,
    /// The background the terminal draws right now, as `#rrggbb` (`CreateSessionRequest::terminal_background`). Absent:
    /// the one the tab's last shell started with; for History's Resume and Fork, whose tab is a new one, none.
    #[serde(default)]
    pub(super) terminal_background: Option<String>,
}

/// The refusal when the plan a Resume click works out differs from what the bar showed (the owner's ruling 17).
pub(super) const PLAN_CHANGED: &str = "The Resume command changed. Check the bar and try again.";

/// The refusal at the window's doors (`Trusted`) when a click from Resume doesn't send what its bar showed (the owner's
/// rulings 37 and 45 on #410): without it the click could start something the person never saw.
pub(super) const NO_PLAN: &str =
    "Marshell's window didn't say what the Resume bar showed, so nothing was started. Check the bar and try again.";

/// A 409 whose body tells the user why Resume cannot start the tab.
pub(super) fn cannot_resume(reason: impl Into<String>) -> Response {
    (StatusCode::CONFLICT, Json(ResumeError { reason: reason.into() })).into_response()
}

/// Whether the tab's launch directory, where a Restart starts, no longer exists (`restart_as` asks it after
/// `profile_removed`). Blocking: it touches the disk, and a WSL distro's share for a directory on one.
pub(super) fn launch_gone(info: &SessionInfo) -> bool {
    !info.cwd.is_empty() && !std::path::Path::new(&info.cwd).is_dir()
}

/// The sentence when the tab's launch directory `cwd` no longer exists.
pub(super) fn folder_gone(cwd: &str) -> String {
    format!("Its folder no longer exists: {cwd}")
}

/// Why the tab can't start again because its shell profile was removed, if it was. Resume asks this alone, and its plan
/// says where it starts (`resume_plan`).
pub(super) fn profile_removed(st: &AppState, info: &SessionInfo) -> Option<String> {
    let profile_known = info.profile_id == CUSTOM_PROFILE
        || st
            .0
            .profiles
            .lock()
            .unwrap()
            .profiles
            .iter()
            .any(|p| p.id == info.profile_id);
    (!profile_known).then(|| "Its shell profile was removed.".into())
}

/// The refusal when Marshell holds a copy of the tab's Claude conversation but Claude's transcript file is gone.
pub(super) const NO_CONVERSATION: &str = "Claude Code no longer has this conversation, so it can't be resumed.";

/// The refusal when the transcript path a hook reported is reached through a link to a network location (ADR 0008).
const LINK_TO_NETWORK: &str =
    "Marshell won't open this conversation: its file is reached through a link to a network location.";

/// The refusal when the transcript path a hook reported is reached through a link the file guard refuses for any other
/// reason: too many links, a loop, an unreadable link, a volume mount point.
const LINK_NOT_FOLLOWED: &str =
    "Marshell won't open this conversation: its file is reached through a link Marshell can't follow safely.";

/// The refusal when the transcript itself is on a network location with no link on its way: a mapped network drive,
/// or a network mount inside a WSL distro (ruling 3 of issuecomment-7624903659 on #437).
pub(super) const ON_NETWORK: &str = "Marshell won't open this conversation: its file is on a network location.";

/// The refusal when a folder or file on the way to the transcript couldn't be read, twice, and nothing says it is a
/// link (the owner's ruling 1 of 2026-12-11 on #437).
const FOLDER_UNREAD: &str = "Marshell won't open this conversation: a folder on the way to its file couldn't be read.";

/// The sentence a Resume, Restart or "Open in system terminal" refuses with when the file guard refuses the
/// transcript's path, by why it refused (ruling 43 on #437), History's included (#440). A Linux link that is still one
/// here is one whose distro Marshell may not ask, so it is a link it can't follow.
pub(super) fn linked_conversation(why: &super::files::LinkRefusal) -> &'static str {
    use super::files::LinkRefusal;
    match why {
        LinkRefusal::Network => LINK_TO_NETWORK,
        LinkRefusal::UnreadableFolder => FOLDER_UNREAD,
        LinkRefusal::Other | LinkRefusal::LinuxLink { .. } => LINK_NOT_FOLLOWED,
    }
}

/// Whether `resume_session` may read a WSL distro's share and ask the distro about the transcript's path: where a Linux
/// link on its way leads, and what the file is mounted on (the owner's ruling 3 of 2026-12-11 on #437). Every other
/// refusal of the file guard stands either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ask {
    /// Resume, Restart and "Open in system terminal" start the distro anyway, so they ask it right before.
    Distro,
    /// What only shows or copies a command starts nothing: it asks only while the distro already runs, listed afresh
    /// right before each read and question (`wsl.exe -l --running`, which starts none), and so shows the true command.
    /// While the distro is stopped it reads nothing on its share, takes the conversation as there and shows the by-id
    /// command Resume will run (ruling 1 of issuecomment-7624903659, keeping #415's "the bar shows exactly what Resume
    /// runs" wherever it can).
    IfRunning,
}

impl Ask {
    /// How long the questions to the distro wait in all: a click waits for a distro it may be starting, and what only
    /// shows a command keeps background work's short wait (ruling 2 of issuecomment-7630560519 on #437).
    fn wait(self) -> std::time::Duration {
        match self {
            Ask::Distro => crate::history::follow::CLICK_WAIT,
            Ask::IfRunning => crate::history::follow::SHORT_WAIT,
        }
    }
}

/// The sentence a click is refused with when `distro`, by the name WSL lists it under, didn't answer within
/// `CLICK_WAIT` (ruling 2 of issuecomment-7630560519 on #437).
pub(super) fn distro_late(distro: &str) -> String {
    format!("Marshell won't open this conversation: {distro} didn't answer in time. Try again.")
}

/// What a Resume or Restart starts.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Resume {
    /// One Claude, Codex or Antigravity conversation, by its session id.
    Session(String),
    /// The CLI's own continue flag: nothing is known about the tab, or the agent is an own agent.
    Last,
    /// A session with no transcript (Claude's never written, Codex's rollout missing), or a recognised harness: start
    /// the CLI with no resume flag. (Not its continue flag, which could pick up another tab's conversation in the same
    /// folder.)
    Fresh,
}

impl Resume {
    /// The target `resolve` is given; None starts the agent plainly.
    pub(super) fn target(&self) -> Option<ResumeTarget<'_>> {
        match self {
            Resume::Session(id) => Some(ResumeTarget::Session(id)),
            Resume::Last => Some(ResumeTarget::Last),
            Resume::Fresh => None,
        }
    }

    /// `target`, for a conversation whose own folder is `folder` (the history recorder's, the owner's ruling 48): Codex
    /// is told it with `-C` (ruling 49). An empty folder tells nothing.
    pub(super) fn target_in<'a>(&'a self, folder: &'a str) -> Option<ResumeTarget<'a>> {
        match self {
            Resume::Session(id) if !folder.is_empty() => Some(ResumeTarget::SessionIn(id, folder)),
            other => other.target(),
        }
    }
}

/// Which conversation a Resume or Restart of `tab` should pick up, from the sessions index: the tab's latest
/// conversation of its own agent. It never falls back to another conversation: `Err(message)` means Marshell
/// had this one and Claude has lost it, or won't open it.
/// - A recognised harness: `Resume::Fresh`, its plain command.
/// - No row of the tab's agent, a row that fails the id and path check, or an own agent: `Resume::Last`.
/// - The transcript path passes through a link the file guard refuses: `Err`, its sentence by why
///   (`linked_conversation`), and nothing follows it.
/// - The transcript (Codex's rollout, agy's `transcript_full.jsonl`) is a file: `Resume::Session(id)`.
/// - Claude's transcript is missing and Marshell holds an archive of it: `Err`, the conversation is lost.
/// - Claude's transcript is missing and there is no archive: the session never wrote anything (Claude may create
///   the file only at the first message, after the SessionStart that indexed it), so `Resume::Fresh`.
/// - Codex's rollout is missing: `Resume::Fresh`. Marshell keeps no copy of a rollout, so a deleted one can't be
///   told from one Codex never wrote (slice 6a2 decision 4). So is agy's transcript: the file exists from the
///   first prompt, so a missing one starts fresh.
pub(super) fn resume_session(st: &AppState, ask: Ask, tab: &str, agent: Option<&str>) -> Result<Resume, String> {
    // A recognised harness starts again as its plain command: Marshell reads none of its conversations.
    if recognised(agent).is_some() {
        return Ok(Resume::Fresh);
    }
    let Some(agent @ ("claude" | "codex" | "antigravity")) = agent else {
        return Ok(Resume::Last);
    };
    let Some(meta) = st.history().latest_for_tab_of(tab, agent) else {
        return Ok(Resume::Last);
    };
    // The id is checked before it is formatted into any path.
    if !crate::history::valid_session_id(&meta.session_id) {
        return Ok(Resume::Last);
    }
    // The row lives in the Marshell home and is checked again before its id reaches a command line or its
    // path a filesystem call. A row that fails counts as unknown.
    // A WSL row's transcript is on its distro's share, which only the distro the sidecar names admits; the index row
    // doesn't keep it.
    let distro = crate::history::archive::read_meta(st.home(), agent, &meta.session_id)
        .ok()
        .flatten()
        .and_then(|m| m.distro);
    if !crate::history::sidecar_allowed_in(agent, &meta.transcript_path, &meta.session_id, distro.as_deref()) {
        return Ok(Resume::Last);
    }
    // The path came from a hook (ADR 0008): a link on its way that leads to a network share is refused before
    // `is_file` would follow it. Nothing starts in its place, not even a blank conversation: the refusal says why.
    // A WSL path is checked by asking its distro, when `ask` lets it be asked: where a Linux link on the way leads, and
    // what the file itself is mounted on (ruling 3 of 2026-12-11 on #437), and the file is looked for there. Unasked (a
    // shown command while the distro is stopped), nothing on the share is read, not even whether the file is there, and
    // the conversation is taken as there: the command shown is the by-id one Resume will run, and Resume's own check
    // refuses at the click if the path then fails.
    use crate::history::follow::Unfollowed;
    let path = std::path::Path::new(&meta.transcript_path);
    // A file the bar may not read (a WSL distro's): what a click found of it is kept for the tab's next bar, which shows
    // the true plan from it without asking the distro (the owner's rulings 33 and 41 on #410). A distro that answered
    // late found nothing.
    use crate::registry::ClickFound;
    let unread = distro.is_some() || crate::wsl::share_distro(&meta.transcript_path).is_some();
    let keep = |found: Option<ClickFound>| {
        if ask == Ask::Distro && unread {
            st.registry().keep_click_found(tab, &meta.transcript_path, found);
        }
    };
    let refuse = |sentence: &str| {
        keep(Some(ClickFound::Refused(sentence.to_string())));
        Err(sentence.to_string())
    };
    let present = match follow_transcript(st, ask, path) {
        Ok(transcript) => transcript.is_file(),
        Err(Unfollowed::Refused(why)) => return refuse(linked_conversation(&why)),
        Err(Unfollowed::OnNetwork) => return refuse(ON_NETWORK),
        // A click waited `CLICK_WAIT`: it refuses, and the person can click again once the distro is up.
        Err(Unfollowed::Late { distro }) if ask == Ask::Distro => return Err(distro_late(&distro)),
        // What only shows the command, as while the distro is stopped: what a click found of the file, else the by-id
        // command Resume will run, whose own check refuses at the click if the path then fails.
        Err(Unfollowed::Unasked { .. } | Unfollowed::Late { .. }) => {
            match st.registry().click_found(tab, &meta.transcript_path) {
                Some(ClickFound::Refused(sentence)) => return Err(sentence),
                Some(_) => false,
                None => return Ok(Resume::Session(meta.session_id)),
            }
        }
        // The share of a distro WSL doesn't list: nothing can place it, so it is never read, and its file counts as
        // missing.
        Err(Unfollowed::Unserved) => false,
    };
    keep((!present).then_some(ClickFound::Missing));
    if present {
        return Ok(Resume::Session(meta.session_id));
    }
    // Marshell keeps no copy of an agy transcript either; agy writes the file from the first prompt.
    if agent != "claude" {
        return Ok(Resume::Fresh);
    }
    let (archive, _) = crate::history::archive::archive_paths(st.home(), "claude", &meta.session_id);
    if archive.is_file() {
        Err(NO_CONVERSATION.into())
    } else {
        Ok(Resume::Fresh)
    }
}

/// The path the hook-reported transcript `path` leads to, as `follow::follow` checks it for `ask`, or why it stopped
/// short: the tab's Resume and History's Resume, Fork, "Open in system terminal" and resume command all check it this
/// way (#440). A click asks the distro, and while WSL's installed list is unknown asks it directly; what only shows the
/// command asks only a distro listed as running right before each read and question, within the time the check has
/// left, and nothing while the list is unknown (#437's follow-up round). Blocking.
pub(super) fn follow_transcript(
    st: &AppState,
    ask: Ask,
    path: &std::path::Path,
) -> Result<std::path::PathBuf, crate::history::follow::Unfollowed> {
    use crate::history::follow::Caller;
    let runs = |distro: &str, by: std::time::Instant| {
        st.running_until(by)
            .iter()
            .any(|name| name.eq_ignore_ascii_case(distro))
    };
    let caller = match ask {
        Ask::Distro => Caller::Click,
        Ask::IfRunning => Caller::Quiet(&runs),
    };
    // One deadline for every question this check asks: a click waits `CLICK_WAIT` in all, not per question.
    let deadline = std::time::Instant::now() + ask.wait();
    crate::history::follow::follow(path, &st.links(), deadline, caller)
}

/// `resume_session` on a blocking thread: it reads the index, the sidecar and the transcript's file entry, which
/// for a WSL row is on a `\wsl.localhost` share.
pub(super) async fn resume_session_blocking(
    st: &AppState,
    ask: Ask,
    tab: &str,
    agent: Option<&str>,
) -> Result<Resume, String> {
    let (st, tab, agent) = (st.clone(), tab.to_string(), agent.map(str::to_string));
    match tokio::task::spawn_blocking(move || resume_session(&st, ask, &tab, agent.as_deref())).await {
        Ok(result) => result,
        Err(err) => Err(err.to_string()),
    }
}

/// Starts an Ended or Exited tab again in the same row. An agent gets the CLI's own continue flag, a Claude or
/// Codex tab whose session is known gets it by id (`--resume <id>`, `resume <id>`), and one whose session has
/// no transcript starts fresh (see `resume_session`).
pub async fn resume(State(st): State<AppState>, Path(tab): Path<String>, Json(req): Json<ResumeRequest>) -> Response {
    match resume_as(&st, tab, req, false).await {
        Ok(started) => Json(started).into_response(),
        Err(refusal) => refusal.into_response(),
    }
}

/// Why a Resume or Restart did not start. A reason is the 409 `ResumeError` body the tab's bar shows; anything else
/// keeps its own status and text.
pub(super) enum Refusal {
    Reason(String),
    Plain(ApiError),
}

impl Refusal {
    pub(super) fn reason(reason: impl Into<String>) -> Self {
        Self::Reason(reason.into())
    }

    pub(super) fn not_found() -> Self {
        Self::Plain((StatusCode::NOT_FOUND, "No such terminal.".into()))
    }

    /// The sentence the window shows.
    pub(super) fn into_text(self) -> String {
        match self {
            Self::Reason(reason) => reason,
            Self::Plain((_, text)) => text,
        }
    }

    pub(super) fn into_response(self) -> Response {
        match self {
            Self::Reason(reason) => cannot_resume(reason),
            Self::Plain(err) => err.into_response(),
        }
    }
}

impl From<ApiError> for Refusal {
    fn from(err: ApiError) -> Self {
        Self::Plain(err)
    }
}

/// Whether `window` (the trusted door) or the token-guarded route may start the row again (decision 10): the route
/// never starts an administrator session, and the door starts nothing else. Resume's recheck asks it too.
pub(super) fn start_door(info: &SessionInfo, window: bool) -> Result<(), Refusal> {
    match (info.elevated, window) {
        (true, false) => Err(Refusal::reason(crate::pty::elevated::API_START_COPY)),
        (false, true) => Err(Refusal::reason(crate::pty::elevated::NOT_ELEVATED_COPY)),
        _ => Ok(()),
    }
}

pub(super) async fn resume_as(
    st: &AppState,
    tab: String,
    req: ResumeRequest,
    window: bool,
) -> Result<CreateSessionResponse, Refusal> {
    let Some(info) = st.0.registry.snapshot().sessions.into_iter().find(|s| s.tab_id == tab) else {
        return Err(Refusal::not_found());
    };
    start_door(&info, window)?;
    // Held until the new process is in the map. Another start shows the row Running already.
    let Some(_claim) = st.claim_start(&tab) else {
        return Err(Refusal::reason("It is already running."));
    };
    // These checks come before begin_resume, so a refusal leaves the tab as it was.
    if info.state == SessionState::Running {
        return Err(Refusal::reason("It is already running."));
    }
    if let Some(reason) = profile_removed(st, &info) {
        return Err(Refusal::reason(reason));
    }
    // What the bar showed (`GET .../resume-plan`): the harness that ran when the tab stopped, else its shell, and where.
    let plan = super::resume_plan::plan_blocking(st, &info, Ask::Distro)
        .await
        .map_err(Refusal::reason)?;
    // An administrator agent comes back in Manual; Bypass is only chosen on the restart bar (decision 2).
    let mode = plan.agent().and_then(|agent| {
        launch_mode(
            info.elevated,
            Some(agent),
            info.mode.filter(|_| info.agent.as_deref() == Some(agent)),
        )
    });
    let run = super::resume_plan::resolve_plan(st, &info, &plan).await?;
    // The click starts only what the bar showed (the owner's ruling 17).
    if req
        .shown
        .as_ref()
        .is_some_and(|shown| *shown != super::resume_plan::shown(&info, &plan, &run))
    {
        return Err(Refusal::reason(PLAN_CHANGED));
    }
    check_agent_installed(st, &run, plan.agent()).map_err(|(_, message)| Refusal::reason(message))?;
    // A console Marshell opened for the conversation still runs: two CLIs must not write one conversation.
    let folder = match &plan.dir {
        Some((dir, _)) => dir.to_string_lossy().into_owned(),
        None => start_folder(&run, None, None),
    };
    if super::outside::in_console(st, plan.agent(), plan.resume(), &folder) {
        return Err(Refusal::reason(super::outside::OPEN_IN_TERMINAL));
    }
    // Again, right before the start: the default distro may have changed since the plan was made (#552).
    // The folder it starts in, which is the profile's where the plan has none.
    {
        use super::outside::{NOT_RESUMED, Whose, starts_elsewhere};
        let profile = Some(info.profile_id.as_str());
        if let Some(reason) = starts_elsewhere(st, profile, &folder, false, Whose::Tab, NOT_RESUMED).await {
            return Err(Refusal::reason(reason));
        }
    }
    // Whether the new process runs what the tab was launched as: a launched harness that had returned to its shell
    // starts its shell, a shell row from the start.
    let launched = plan.agent().is_some() && plan.agent() == info.agent.as_deref();
    // The check and the change to Running happen under one lock: of two resumes at once, one wins.
    let (saved, previous, generation) = match st
        .0
        .registry
        .begin_resume_starting(&tab, launched || info.agent.is_none())
    {
        Ok(started) => started,
        Err(ResumeRefusal::NotFound) => return Err(Refusal::not_found()),
        Err(ResumeRefusal::AlreadyRunning) => return Err(Refusal::reason("It is already running.")),
    };
    let saved_mode = saved.mode;
    if saved_mode != mode {
        st.0.registry.set_mode(&tab, mode);
    }
    // An Exited tab still has its old (finished) process in the map.
    if let Some(old) = st.remove_session(&tab) {
        old.kill();
    }
    // The tab keeps its row, so its name is not touched: no naming path runs here.
    let colours = Colours::again(req.terminal_background.as_deref(), st.0.registry.background_of(&tab));
    // It starts where the plan says, and the tab is there from the start; its launch directory stays (#410).
    match launch_in(
        st,
        &tab,
        generation,
        run,
        saved.agent,
        folder,
        plan.dir.map(|(_, shown)| shown),
        (req.cols, req.rows),
        colours,
        true,
        saved.elevated,
    )
    .await
    {
        Ok(()) => Ok(CreateSessionResponse {
            tab_id: tab,
            note: None,
        }),
        Err(err) => {
            st.0.registry.set_state(&tab, previous);
            st.0.registry.set_mode(&tab, saved_mode);
            Err(err.into())
        }
    }
}

/// Freezes the session's process tree, or thaws it. Holds the tab's start claim meanwhile, so a
/// Resume or Restart cannot replace the process under it. Pausing twice, or continuing a session
/// that isn't paused, changes nothing and still answers 204.
async fn set_frozen(st: AppState, tab: String, frozen: bool) -> Response {
    // The claim comes first: a Resume or Restart that finished before it has already bumped the
    // generation, and one that starts after it is refused. So the generation read below is the
    // one of the process this call acts on.
    let Some(_claim) = st.claim_start(&tab) else {
        return cannot_resume("It is already starting.");
    };
    let Some(generation) = st.0.registry.generation(&tab) else {
        return (StatusCode::NOT_FOUND, "No such terminal.").into_response();
    };
    let session = st.session(&tab);
    if frozen {
        let Some(session) = session else {
            return cannot_resume(FreezeError::NotRunning.to_string());
        };
        if let Err(err) = session.freeze() {
            return cannot_resume(err.to_string());
        }
    } else if let Some(session) = session {
        session.thaw();
    }
    st.0.registry.set_paused(&tab, generation, frozen);
    StatusCode::NO_CONTENT.into_response()
}

/// Freezes a running session: the program and everything it started.
pub async fn pause(State(st): State<AppState>, Path(tab): Path<String>) -> Response {
    set_frozen(st, tab, true).await
}

/// Thaws a paused session. (`continue` is a keyword.)
pub async fn cont(State(st): State<AppState>, Path(tab): Path<String>) -> Response {
    set_frozen(st, tab, false).await
}

/// Starts an agent session again in the same row in another mode, continuing its conversation as Resume does
/// (`--resume <id>` for a known Claude session, a plain start when it never wrote a transcript, otherwise the
/// CLI's own continue flag). The old process, if any, is killed. Every refusal comes before
/// that, so a refused restart leaves the session running.
pub async fn restart(State(st): State<AppState>, Path(tab): Path<String>, Json(req): Json<RestartRequest>) -> Response {
    match restart_as(&st, tab, req, false).await {
        Ok(started) => Json(started).into_response(),
        Err(refusal) => refusal.into_response(),
    }
}

/// The mode a Restart of the tab `info` starts in, asked for `requested`: none for a recognised harness, whose bar's is
/// dropped as it starts again as its plain command; else the one asked, and none when none is, as the tab was launched
/// with none; but an administrator agent asked for none starts in Manual (slice 6j2 decision 2). Resume's Restart plan
/// (`typing::restart_plan`) asks it for the tab's own mode.
pub(super) fn restart_mode(info: &SessionInfo, requested: Option<SessionMode>) -> Option<SessionMode> {
    if recognised(info.agent.as_deref()).is_some() {
        return None;
    }
    requested.or_else(|| (info.elevated && info.agent.is_some()).then_some(SessionMode::Manual))
}

/// The mode Resume's Restart of the tab `info` starts its harness in (the owner's ruling 36 on #410), asked for
/// `requested`: as `launch_mode` starts any Resume, so an administrator agent starts in Manual, Bypass included (slice
/// 6j2 decision 10); else as `restart_mode` restarts it. The bar's plan (`typing::restart_plan`) asks it for the tab's
/// own mode, and the click that sends that plan (`restart_as` with `shown`) for the mode it is sent with.
pub(super) fn resume_restart_mode(info: &SessionInfo, requested: Option<SessionMode>) -> Option<SessionMode> {
    restart_mode(info, launch_mode(info.elevated, info.agent.as_deref(), requested))
}

pub(super) async fn restart_as(
    st: &AppState,
    tab: String,
    req: RestartRequest,
    window: bool,
) -> Result<CreateSessionResponse, Refusal> {
    let Some(info) = st.0.registry.snapshot().sessions.into_iter().find(|s| s.tab_id == tab) else {
        return Err(Refusal::not_found());
    };
    start_door(&info, window)?;
    if info.agent.is_none() {
        return Err(Refusal::reason("Only an agent terminal has a mode."));
    }
    // Held until the new process is in the map, so a second Restart or a Resume cannot start one too.
    let Some(_claim) = st.claim_start(&tab) else {
        return Err(Refusal::reason("It is already starting."));
    };
    if let Some(reason) = profile_removed(st, &info) {
        return Err(Refusal::reason(reason));
    }
    // Before the directory is read, which would start the distro it is in (#552).
    if let Some(reason) = super::outside::restarts_elsewhere(st, &info).await {
        return Err(Refusal::reason(reason));
    }
    let gone = launch_gone(&info);
    // What it found of a launch directory the bar can't read is kept for the tab's next bar (the owner's ruling 33).
    super::resume_plan::found_by_click(st, &info, &info.cwd, gone.then_some(crate::registry::ClickFound::Gone));
    if gone {
        return Err(Refusal::reason(folder_gone(&info.cwd)));
    }
    let session = resume_session_blocking(st, Ask::Distro, &tab, info.agent.as_deref())
        .await
        .map_err(Refusal::reason)?;
    // A click that sends what Resume's bar showed is Resume's Restart: an administrator agent starts in Manual. The mode
    // bar's Restart sends no plan and keeps the mode it asks for, Bypass after its own confirmation (slice 6j2).
    let mode = if req.shown.is_some() {
        resume_restart_mode(&info, req.mode)
    } else {
        restart_mode(&info, req.mode)
    };
    check_before_command_prompt(st, Some(&info.profile_id), info.agent.as_deref())
        .map_err(|(_, message)| Refusal::reason(message))?;
    let run = resolve_with(
        st,
        Some(&info.profile_id),
        info.agent.as_deref(),
        None,
        session.target(),
        mode,
        info.preset.as_deref(),
        true,
        info.elevated,
    )
    .await?;
    // Resume's Restart starts only what its bar showed (the owner's rulings 17 and 36). With Allow Marshell to Input on,
    // why the tab restarts is asked again below (#540), so only what starts is compared here.
    let on = !info.elevated && crate::settings::allows_input(&st.0.settings.lock().unwrap());
    let note = |shown: &marshell_protocol::api::ResumePlan| match (on, info.elevated) {
        (true, _) => shown.note.clone(),
        (_, true) => Some(super::resume_plan::RESTARTS_ELEVATED.into()),
        _ => Some(super::resume_plan::RESTARTS.into()),
    };
    if let (Some(shown), Some(agent)) = (&req.shown, info.agent.as_deref())
        && super::resume_plan::restarted(&info, agent, &session, mode, &run, note(shown)).as_ref() != Ok(shown)
    {
        return Err(Refusal::reason(PLAN_CHANGED));
    }
    check_agent_installed(st, &run, info.agent.as_deref()).map_err(|(_, message)| Refusal::reason(message))?;
    let folder = start_folder(&run, Some(info.cwd.clone()), None);
    if super::outside::in_console(st, info.agent.as_deref(), &session, &folder) {
        return Err(Refusal::reason(super::outside::OPEN_IN_TERMINAL));
    }
    // The Restart a lasting refusal offered (#540) goes ahead only while the bar would still offer it, for the same
    // reason: a program the person started since, or a line the shell takes again, refuses it, and nothing is stopped.
    if let Some(shown) = req.shown.as_ref().filter(|_| on) {
        let now = super::typing::typed_plan_as(st, &info, Ask::IfRunning)
            .await
            .map_err(Refusal::reason)?;
        if now != *shown {
            return Err(Refusal::reason(PLAN_CHANGED));
        }
    }
    // Again, right before the old process ends: the default distro may have changed since, and the look for the
    // conversation can wait on a distro (#552).
    if let Some(reason) = super::outside::restarts_elsewhere(st, &info).await {
        return Err(Refusal::reason(reason));
    }
    // From here the restart goes ahead. The row takes the new mode and a new generation first, so the
    // old process's exit (which the kill below causes) no longer touches it.
    let (saved, generation) =
        st.0.registry
            .begin_restart(&tab, mode)
            .map_err(|_| Refusal::not_found())?;
    // No lock is held here: `remove_session` drops the map lock before it returns, and `kill` only
    // signals the process tree and returns.
    if let Some(old) = st.remove_session(&tab) {
        old.kill();
    }
    let colours = Colours::again(req.terminal_background.as_deref(), st.0.registry.background_of(&tab));
    match launch(
        st,
        &tab,
        generation,
        run,
        saved.agent,
        saved.cwd,
        (req.cols, req.rows),
        colours,
        true,
        saved.elevated,
    )
    .await
    {
        Ok(()) => Ok(CreateSessionResponse {
            tab_id: tab,
            note: None,
        }),
        Err(err) => {
            // The old process is gone, so the row cannot go back to Running. Only this run's generation counts:
            // a newer restart of the same tab keeps its own state.
            st.0.registry.mark_exited(&tab, generation, -1);
            Err(err.into())
        }
    }
}

/// `POST /v1/sessions/{tab}/focus`: asks the shell to bring its window forward on this session's tab. An ended
/// session that is still open can be focused too.
pub async fn focus(State(st): State<AppState>, Path(tab): Path<String>) -> Response {
    if st.registry().row(&tab).is_none() {
        return (StatusCode::NOT_FOUND, "No such terminal.").into_response();
    }
    let Some(sink) = st.focus_sink() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "Marshell's window isn't there to focus.",
        )
            .into_response();
    };
    sink(tab);
    StatusCode::NO_CONTENT.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #503, marshell-reviewer's round 3: a new tab's row is reserved off the async thread, since finding its launch
    /// folder's project may wait for WSL's list of distros. The fake WSL answers with no distro, so no share is read,
    /// and the elevated spawner fails, so no process starts.
    #[test]
    fn a_new_tab_waits_for_wsl_off_the_async_thread() {
        use std::sync::Mutex;
        static ASKED_FROM: Mutex<Vec<std::thread::ThreadId>> = Mutex::new(Vec::new());
        fn fetch(_: std::time::Duration) -> crate::server::files::Listing {
            ASKED_FROM.lock().unwrap().push(std::thread::current().id());
            Some(Vec::new())
        }
        let home = tempfile::tempdir().unwrap();
        let work = crate::projects::wsl_worktree_for_tests(home.path());
        let no_helper: crate::server::ElevatedSpawner =
            std::sync::Arc::new(|_, _| Err(anyhow::anyhow!("this test starts no process")));
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new())
            .with_elevated_spawner(no_helper);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let here = std::thread::current().id();
        let started = crate::server::files::fake_wsl::with(fetch, || {
            runtime.block_on(start_session_as(
                &st,
                custom(vec!["cmd.exe".into()]),
                None,
                None,
                Some(work.to_string_lossy().into_owned()),
                (80, 24),
                Colours::default(),
                None,
                None,
                false,
                None,
                None,
                true,
            ))
        });
        assert!(started.is_err(), "no process was to start");
        let asked = ASKED_FROM.lock().unwrap().clone();
        assert!(!asked.is_empty(), "WSL was never asked");
        assert!(!asked.contains(&here), "the async thread waited for WSL");
    }

    /// #509: an own agent whose program is `agent` is Grok Build's or Cursor CLI's by where the search found its file
    /// (empty stand-ins, never run: SCOPE.md); one found anywhere else, or not searched for (a WSL distro's), is Cursor
    /// CLI's by the recognised table's commands, as #464 has it.
    #[test]
    fn an_own_agents_agent_program_is_named_by_where_its_file_was_found() {
        let tmp = tempfile::tempdir().unwrap();
        let stand_in = |relative: &str| {
            let path = tmp.path().join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"").unwrap();
            path
        };
        let grok = stand_in(r"Users\u\.grok\bin\agent.exe");
        let cursor = stand_in(r"Users\u\AppData\Local\cursor-agent\agent.exe");
        let other = stand_in(r"tools\agent.exe");
        let shipped = crate::agents::manifest::Agents::shipped();
        let mut mine = shipped.manifest("aider").unwrap().clone();
        (mine.id, mine.name, mine.commands) = ("mine".into(), "Mine".into(), vec!["agent".into()]);
        let agents = crate::agents::manifest::Agents::with_own(vec![mine]);
        for (file, harness) in [
            (Some(grok), "grok"),
            (Some(cursor), "cursor"),
            (Some(other), "cursor"),
            (None, "cursor"),
        ] {
            let program = ("agent".to_string(), file.clone());
            assert_eq!(
                own_agent_program(&agents, "mine", Some(&program)).as_deref(),
                Some(harness),
                "{file:?}"
            );
        }
    }

    /// #450: only a tab whose script reads it, started with "Allow Marshell to Input" on, gets the one-shot file, a WSL
    /// tab's among them (the owner's ruling 2 of 2026-12-11); an administrator tab never does (review Minor 8): Marshell
    /// never types there, so its shell gets no path to read a line from and keeps the person's Ctrl+Shift+F9 to F12 free.
    #[test]
    fn only_a_plain_tab_whose_script_reads_it_started_with_the_toggle_on_gets_the_input_file() {
        assert!(gets_input_file(true, true, false));
        assert!(!gets_input_file(true, true, true), "elevated");
        assert!(!gets_input_file(true, false, false), "toggle off");
        assert!(!gets_input_file(false, true, false), "a script that doesn't read it");
    }

    /// The owner's ruling 2 of 2026-12-11: a WSL tab's script takes the one-shot file's path as its argument, never from
    /// the environment, which `WSLENV` would carry into the distro and `wsl.exe` hands every Windows program the distro
    /// starts. Any other shell's script reads `MARSHELL_INPUT_FILE`.
    #[test]
    fn a_wsl_tab_gets_the_input_files_path_as_its_scripts_argument() {
        let file = std::path::Path::new(r"C:\Users\me\.marshell\run\input-1");
        let script = || {
            vec![
                "wsl.exe".to_string(),
                "--exec".into(),
                "/bin/sh".into(),
                "-c".into(),
                "s".into(),
            ]
        };
        let (mut argv, mut env) = (script(), Vec::new());
        hand_input_file(file, true, &mut argv, &mut env);
        assert_eq!(argv[5..], ["sh", r"C:\Users\me\.marshell\run\input-1"]);
        assert!(env.is_empty(), "{env:?}");
        let (mut argv, mut env) = (vec!["pwsh.exe".to_string()], Vec::new());
        hand_input_file(file, false, &mut argv, &mut env);
        assert_eq!(argv, ["pwsh.exe"]);
        assert_eq!(
            env,
            [(
                brand::env_var("INPUT_FILE"),
                r"C:\Users\me\.marshell\run\input-1".to_string()
            )]
        );
    }

    #[test]
    fn start_folder_order() {
        let some = |t: &str| Some(t.to_string());
        let mut run = custom(vec!["x".into()]);
        run.cwd = some("P");
        assert_eq!(start_folder(&run, some("R"), some("F")), "R");
        assert_eq!(start_folder(&run, None, some("F")), "P");
        assert_eq!(start_folder(&run, some(""), some("F")), "P");
        // A blank profile folder is none.
        run.cwd = some("  ");
        assert_eq!(start_folder(&run, None, some("F")), "F");
        run.cwd = None;
        assert_eq!(start_folder(&run, None, some("F")), "F");
        assert_eq!(
            start_folder(&run, None, None),
            dirs::home_dir().unwrap().to_string_lossy()
        );
    }

    #[test]
    fn create_elevated_agent_starts_in_manual() {
        use SessionMode::{Bypass, Manual, Plan};
        // An agent that runs as administrator is Manual whatever was asked, and even when nothing was.
        for requested in [Some(Bypass), Some(Plan), Some(Manual), None] {
            assert_eq!(launch_mode(true, Some("claude"), requested), Some(Manual));
        }
        // A shell has no mode.
        assert_eq!(launch_mode(true, None, None), None);
        // Ordinary starts keep what was asked.
        for requested in [Some(Bypass), Some(Plan), Some(Manual), None] {
            assert_eq!(launch_mode(false, Some("claude"), requested), requested);
            assert_eq!(launch_mode(false, None, requested), requested);
        }
    }

    #[test]
    fn peek_query_defaults_to_thirty_lines() {
        let uri = "/v1/sessions/tab/peek".parse().unwrap();
        let query = axum::extract::Query::<PeekQuery>::try_from_uri(&uri).unwrap();
        assert_eq!(query.lines, 30);
        let uri = "/v1/sessions/tab/peek?lines=7".parse().unwrap();
        let query = axum::extract::Query::<PeekQuery>::try_from_uri(&uri).unwrap();
        assert_eq!(query.lines, 7);
    }

    fn resolved_codex_line(version: Option<&str>, resume: Option<ResumeTarget<'_>>) -> String {
        resolved_codex(version, resume).argv.last().unwrap().clone()
    }

    fn resolved_codex(version: Option<&str>, resume: Option<ResumeTarget<'_>>) -> Resolved {
        let pwsh = marshell_protocol::api::Profile {
            id: "pwsh".into(),
            name: "pwsh".into(),
            command: vec!["pwsh.exe".into()],
            family: ShellFamily::PowerShell,
            cwd: None,
            env: Vec::new(),
            shell_integration: false,
            terminal_theme: None,
            detected: true,
        };
        let home = tempfile::tempdir().unwrap().keep();
        let st = AppState::new("t".into(), 1, Vec::new(), home, vec![pwsh])
            .with_codex_version(version.map(str::to_string))
            .with_agent_path(|_| None);
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(resolve(&st, Some("pwsh"), Some("codex"), None, resume, None, None))
            .unwrap()
    }

    #[test]
    fn each_agent_start_gets_its_own_end_secret_and_only_the_hosted_argv_carries_it() {
        let first = resolved_codex(Some("0.170.2"), None);
        let second = resolved_codex(Some("0.170.2"), None);
        let (Some(a), Some(b)) = (&first.end, &second.end) else {
            panic!("an agent start writes the end mark");
        };
        assert_eq!(a.secret.len(), 32);
        assert_ne!(a.secret, b.secret, "a new secret for each start");
        assert!(a.argv.last().unwrap().contains(&format!("MarshellEnd={}", a.secret)));
        // The plain argv (a console outside Marshell runs it), the bar's command and the bare command never hold it.
        assert_eq!(first.argv.last().unwrap(), "& codex --no-daemon");
        assert!(!first.command.as_deref().unwrap().contains(&a.secret));
        assert!(!first.bare_command().unwrap().contains(&a.secret));
    }

    #[test]
    fn the_bars_command_has_no_call_operator_but_the_argv_keeps_it() {
        let run = resolved_codex(Some("0.170.2"), Some(ResumeTarget::Last));
        assert_eq!(run.argv.last().unwrap(), "& codex resume --last --no-daemon");
        assert_eq!(run.bare_command(), Some("codex resume --last --no-daemon"));
        // A quoted program, and a block, need the operator to run when pasted, so it stays.
        let mut quoted = run;
        for line in [
            r"& 'C:\Program Files\x\codex.exe' resume --last",
            r#"& "C:\x y\codex.exe""#,
            r"& { $was = $env:X; try { & C:\x\codex.cmd resume --last } finally { $env:X = $was } }",
        ] {
            quoted.command = Some(line.into());
            assert_eq!(quoted.bare_command(), Some(line), "{line}");
        }
    }

    #[test]
    fn codex_gets_no_daemon_only_from_the_version_that_takes_it() {
        assert_eq!(resolved_codex_line(Some("0.163.0"), None), "& codex --no-daemon");
        assert_eq!(resolved_codex_line(Some("0.162.9"), None), "& codex");
        assert_eq!(resolved_codex_line(None, None), "& codex");
        assert_eq!(
            resolved_codex_line(Some("0.170.2"), Some(ResumeTarget::Last)),
            "& codex resume --last --no-daemon"
        );
        assert_eq!(
            resolved_codex_line(Some("garbage"), Some(ResumeTarget::Last)),
            "& codex resume --last"
        );
    }

    fn argv_of(agent: &str, kind: CliTaskKind, exe: &str, install: &InstallKind) -> Result<Vec<String>, ApiError> {
        cli_task_argv(agent, kind, std::path::Path::new(exe), install)
    }

    fn words(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_sign_in_tab_runs_the_cli_own_command() {
        let unknown = InstallKind::Unknown;
        assert_eq!(
            argv_of("claude", CliTaskKind::SignIn, r"C:\x\claude.exe", &unknown).unwrap(),
            words(&[r"C:\x\claude.exe", "auth", "login"])
        );
        assert_eq!(
            argv_of("codex", CliTaskKind::SignIn, r"C:\x\codex.exe", &unknown).unwrap(),
            words(&[r"C:\x\codex.exe", "login"])
        );
    }

    /// Copilot CLI is a recognised harness (#359): Accounts has no sign-in for it.
    #[test]
    fn copilot_cli_has_no_sign_in_tab() {
        let (status, message) = argv_of(
            "copilot",
            CliTaskKind::SignIn,
            r"C:\x\copilot.exe",
            &InstallKind::Unknown,
        )
        .unwrap_err();
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(message, "Copilot CLI has no sign-in command.");
    }

    #[test]
    fn a_cmd_shim_runs_through_cmd_exe() {
        let unknown = InstallKind::Unknown;
        for exe in [r"C:\x\npm\claude.cmd", r"C:\x\npm\CLAUDE.BAT"] {
            assert_eq!(
                argv_of("claude", CliTaskKind::SignIn, exe, &unknown).unwrap(),
                words(&["cmd.exe", "/d", "/c", exe, "auth", "login"])
            );
        }
        // A space in the path stays in one word; the pty quotes it.
        let spaced = r"C:\Users\Home Office\AppData\Roaming\npm\codex.cmd";
        assert_eq!(
            argv_of("codex", CliTaskKind::SignIn, spaced, &unknown).unwrap(),
            words(&["cmd.exe", "/d", "/c", spaced, "login"])
        );
    }

    /// The real thing: a `.cmd` in a folder with a space, as `C:\Users\Home Office\AppData\Roaming\npm\claude.cmd` is,
    /// started through the pty a session uses.
    #[cfg(windows)]
    #[test]
    fn a_cmd_shim_in_a_folder_with_a_space_runs_through_the_pty() {
        use crate::pty::Pull;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Has Space");
        std::fs::create_dir_all(&folder).unwrap();
        let shim = folder.join("fake-signin.cmd");
        std::fs::write(&shim, "@echo signin-ok %*\r\n").unwrap();
        let argv = cli_task_argv("claude", CliTaskKind::SignIn, &shim, &InstallKind::Unknown).unwrap();
        let spec = SpawnSpec {
            argv,
            cwd: None,
            env: vec![],
            env_remove: vec![],
            env_strip: None,
            cols: 120,
            rows: 24,
            on_exit: None,
            on_mark: None,
            record: None,
            classify: None,
            initial_command: None,
            nonce: None,
            wslenv: vec![],
        };
        let session = Session::spawn("t-cmd-shim".into(), spec).unwrap();
        let (generation, _) = session.attach();
        session.resume(0);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let (mut cursor, mut all, mut exit) = (0u64, Vec::new(), None);
        while std::time::Instant::now() < deadline && exit.is_none() {
            match session.pull(cursor, 64 * 1024) {
                Pull::Data { seq, bytes } => {
                    cursor = seq + bytes.len() as u64;
                    all.extend(bytes);
                    session.ack(cursor);
                }
                Pull::Reset { seq, screen } => {
                    cursor = seq;
                    all.extend(screen);
                    session.ack(cursor);
                }
                Pull::Exit(code) => exit = Some(code),
                Pull::Idle => std::thread::sleep(std::time::Duration::from_millis(20)),
            }
        }
        session.detach(generation);
        let text = String::from_utf8_lossy(&all).into_owned();
        assert!(text.contains("signin-ok auth login"), "exit {exit:?}, output {text:?}");
        assert_eq!(exit, Some(0), "output {text:?}");
    }

    #[test]
    fn antigravity_has_no_sign_in_command() {
        assert_eq!(
            argv_of(
                "antigravity",
                CliTaskKind::SignIn,
                r"C:\x\agy.exe",
                &InstallKind::Native
            )
            .unwrap_err(),
            (
                StatusCode::BAD_REQUEST,
                "Antigravity has no sign-in command.".to_string()
            )
        );
    }

    #[test]
    fn an_update_tab_runs_the_update_command_or_is_refused() {
        assert_eq!(
            argv_of("claude", CliTaskKind::Update, r"C:\x\claude.exe", &InstallKind::Native).unwrap(),
            words(&[r"C:\x\claude.exe", "update"])
        );
        assert_eq!(
            argv_of("codex", CliTaskKind::Update, r"C:\x\codex.exe", &InstallKind::Unknown).unwrap_err(),
            (
                StatusCode::CONFLICT,
                "Marshell can't tell how Codex was installed.".to_string()
            )
        );
    }

    const TEST_KEY: &str = "sk-marshell-test-0000";

    fn preset_state(family: ShellFamily, key: fn() -> Option<String>) -> AppState {
        let profile = marshell_protocol::api::Profile {
            id: "p".into(),
            name: "p".into(),
            command: vec!["pwsh.exe".into()],
            family,
            cwd: None,
            // A provider variable set on the profile itself must not reach DeepSeek either.
            env: vec![var("ANTHROPIC_API_KEY", "profile-secret"), var("KEEP", "1")],
            shell_integration: false,
            terminal_theme: None,
            detected: true,
        };
        let home = tempfile::tempdir().unwrap().keep();
        AppState::new("t".into(), 1, Vec::new(), home, vec![profile])
            .with_agent_path(|_| None)
            .with_deepseek_key(key)
    }

    fn resolve_preset(st: &AppState, agent: Option<&str>, preset: Option<&str>) -> Result<Resolved, ApiError> {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(resolve(st, Some("p"), agent, None, None, None, preset))
    }

    #[test]
    fn a_deepseek_launch_sets_the_env_and_keeps_the_key_out_of_the_command_line() {
        let st = preset_state(ShellFamily::PowerShell, || Some(TEST_KEY.into()));
        let run = resolve_preset(&st, Some("claude"), Some("deepseek")).unwrap();
        let get = |name: &str| run.env.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
        assert_eq!(get("ANTHROPIC_AUTH_TOKEN"), Some(TEST_KEY));
        assert_eq!(get("ANTHROPIC_BASE_URL"), Some("https://api.deepseek.com/anthropic"));
        assert_eq!(get("KEEP"), Some("1"));
        // The profile's own ANTHROPIC_API_KEY is gone, and what the child inherits is stripped at spawn.
        assert_eq!(get("ANTHROPIC_API_KEY"), None);
        assert!(run.env_remove.contains(&"CLAUDE_CODE_USE_BEDROCK".to_string()));
        assert!(!run.env_remove.contains(&"ANTHROPIC_BASE_URL".to_string()));
        let strip = run.env_strip.expect("a preset launch strips at spawn");
        assert!(strip("ANTHROPIC_API_KEY") && strip("anthropic_custom_headers"));
        assert!(!strip("PATH"));
        // The key is in the child's env and nowhere else the spawn takes.
        assert!(run.argv.iter().all(|word| !word.contains(TEST_KEY)), "{:?}", run.argv);
        let spawn = spawn_env(&dark(), &run.env, std::path::Path::new("h"), run.family, None);
        assert_eq!(spawn.iter().filter(|(_, v)| v.contains(TEST_KEY)).count(), 1);
        assert_eq!(run.profile_id, "p");

        // Without a preset nothing of this is added.
        let plain = resolve_preset(&st, Some("claude"), None).unwrap();
        assert!(plain.env_remove.is_empty());
        assert!(plain.env_strip.is_none());
        assert!(plain.env.iter().any(|(k, _)| k == "ANTHROPIC_API_KEY"));
        assert!(plain.env.iter().all(|(k, _)| k != "ANTHROPIC_AUTH_TOKEN"));
    }

    #[test]
    fn a_preset_is_refused_with_its_reason() {
        let st = preset_state(ShellFamily::PowerShell, || Some(TEST_KEY.into()));
        let refused = |r: Result<Resolved, ApiError>| r.err().unwrap();
        assert_eq!(
            refused(resolve_preset(&st, Some("codex"), Some("deepseek"))),
            (
                StatusCode::BAD_REQUEST,
                "DeepSeek runs on Claude Code only.".to_string()
            )
        );
        assert_eq!(
            refused(resolve_preset(&st, None, Some("deepseek"))).1,
            "DeepSeek runs on Claude Code only."
        );
        assert_eq!(
            refused(resolve_preset(&st, Some("claude"), Some("x"))),
            (StatusCode::BAD_REQUEST, "Unknown preset: x.".to_string())
        );
        let keyless = preset_state(ShellFamily::PowerShell, || None);
        assert_eq!(
            refused(resolve_preset(&keyless, Some("claude"), Some("deepseek"))),
            (
                StatusCode::BAD_REQUEST,
                "Set DEEPSEEK_API_KEY, then restart Marshell to start DeepSeek.".to_string()
            )
        );
        let wsl = preset_state(ShellFamily::Wsl, || Some(TEST_KEY.into()));
        let (status, message) = refused(resolve_preset(&wsl, Some("claude"), Some("deepseek")));
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(message, "DeepSeek starts from a Windows shell profile, not WSL.");
    }

    fn var(name: &str, value: &str) -> (String, String) {
        (name.to_string(), value.to_string())
    }

    /// Two starts of one tab at once (a Restart during a Resume's spawn, or two Restarts) would
    /// both put a process in the map, and the first would run on unseen. One claim per tab.
    #[test]
    fn one_start_per_tab_at_a_time() {
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        let first = st.claim_start("a").expect("the first start claims the tab");
        assert!(st.claim_start("a").is_none());
        assert!(st.claim_start("b").is_some());
        drop(first);
        assert!(st.claim_start("a").is_some());
    }

    /// A SessionStart-like hook body that gives `tab` an index row for session `id` with its transcript at `path`.
    fn note_session(st: &AppState, tab: &str, id: &str, path: &std::path::Path) {
        let body = serde_json::json!({
            "hook_event_name": "SessionStart",
            "session_id": id,
            "transcript_path": path.to_string_lossy(),
            "cwd": path.parent().unwrap().to_string_lossy(),
        });
        assert!(st.history().note_event("claude", tab, None, &body, 1, None).is_none());
    }

    #[test]
    fn resume_session_prefers_the_tab_id() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        // No row yet: the CLI's own continue flag.
        assert_eq!(resume_session(&st, Ask::Distro, "t1", Some("claude")), Ok(Resume::Last));
        let transcript = work.path().join("abc-1.jsonl");
        std::fs::write(
            &transcript,
            "{}
",
        )
        .unwrap();
        note_session(&st, "t1", "abc-1", &transcript);
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("claude")),
            Ok(Resume::Session("abc-1".to_string()))
        );
        // Another tab has no row, and Claude's row is not Codex's.
        assert_eq!(resume_session(&st, Ask::Distro, "t2", Some("claude")), Ok(Resume::Last));
        assert_eq!(resume_session(&st, Ask::Distro, "t1", Some("codex")), Ok(Resume::Last));
        assert_eq!(resume_session(&st, Ask::Distro, "t1", None), Ok(Resume::Last));
        // Marshell holds a copy of it, but Claude's file is gone: the conversation is lost.
        let meta = st.history().latest_for_tab("t1").unwrap();
        crate::history::archive::copy_transcript(home.path(), &meta).unwrap();
        std::fs::remove_file(&transcript).unwrap();
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("claude")),
            Err(NO_CONVERSATION.into())
        );
    }

    /// A WSL row's transcript is on the distro's share, which `sidecar_allowed` without the distro refuses, so the
    /// row fell back to `--continue` and could resume another conversation in the same folder.
    #[test]
    fn resume_session_accepts_a_wsl_row() {
        use crate::history::follow::{DistroAsk, Links};
        let home = tempfile::tempdir().unwrap();
        // WSL lists no such distro, so nothing serves its share and no distro is asked about the file's mount.
        let not_installed = Links {
            ask: DistroAsk {
                installed: |_| Some(Vec::new()),
                ..Links::DEFAULT.ask
            },
            ..Links::DEFAULT
        };
        let st =
            AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new()).with_links(not_installed);
        let body = serde_json::json!({
            "hook_event_name": "SessionStart",
            "session_id": "abc-1",
            "transcript_path": "/home/u/.claude/projects/-home-u-proj/abc-1.jsonl",
            "cwd": "/home/u/proj",
        });
        // A distro that doesn't exist: its share can't be placed, so it is never read and no real distro starts.
        st.history()
            .note_event("claude", "t1", None, &body, 1, Some("NoSuchDistro6k"));
        assert_eq!(
            st.history().latest_for_tab("t1").unwrap().transcript_path,
            r"\\wsl.localhost\NoSuchDistro6k\home\u\.claude\projects\-home-u-proj\abc-1.jsonl"
        );
        // The transcript can't be read in a test and there is no archive: a fresh start, not `--continue`.
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("claude")),
            Ok(Resume::Fresh)
        );
    }

    /// Ruling 2 and 3 of 2026-12-11 on #437: a WSL tab's `~/.claude` that is a Linux link (dotfiles) resumes by id.
    /// Resume, Restart and "Open in system terminal" start the distro anyway, so they ask it where the link leads, and
    /// the file is looked for there. What only shows the command asks only while the distro runs; while it is stopped it
    /// takes the conversation as there: the by-id command Resume will run (ruling 1 of issuecomment-7624903659).
    #[test]
    fn resume_session_follows_a_linux_link_its_distro_names() {
        use crate::history::follow::fake;
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let dotfiles = work.path().join("dotfiles").join("claude");
        let file = dotfiles.join("projects").join("-home-resumer-proj").join("abc-1.jsonl");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{}\n").unwrap();
        fake::link_to("resumer", &dotfiles);
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new())
            .with_links(fake::links())
            .with_running_distros(Vec::new);
        let body = serde_json::json!({
            "hook_event_name": "SessionStart",
            "session_id": "abc-1",
            "transcript_path": fake::transcript("resumer", "abc-1"),
            "cwd": "/home/resumer/proj",
        });
        st.history()
            .note_event("claude", "t1", None, &body, 1, Some(fake::DISTRO));
        assert_eq!(
            resume_session(&st, Ask::IfRunning, "t1", Some("claude")),
            Ok(Resume::Session("abc-1".into()))
        );
        assert_eq!(fake::asked("resumer"), 0);
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("claude")),
            Ok(Resume::Session("abc-1".into()))
        );
        assert_eq!(fake::asked("resumer"), 1);
    }

    /// Ruling 2 of issuecomment-7630560519 on #437: a Resume, Restart or "Open in system terminal" click waits up to
    /// `CLICK_WAIT` for a distro that is still starting, so one that answers in 20 s resumes by id. One that never
    /// answers in time is refused with its own sentence, naming the distro. What only shows the command keeps the
    /// short wait, and shows the by-id command Resume will run, as for a stopped distro.
    #[test]
    fn a_click_waits_for_a_slow_distro_and_refuses_one_that_never_answers() {
        use crate::history::follow::fake;
        let tab_in = |user: &str, links| {
            let home = tempfile::tempdir().unwrap();
            let work = tempfile::tempdir().unwrap();
            let dotfiles = work.path().join("dotfiles").join("claude");
            let file = dotfiles
                .join("projects")
                .join(format!("-home-{user}-proj"))
                .join("abc-1.jsonl");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, "{}\n").unwrap();
            fake::link_to(user, &dotfiles);
            let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new())
                .with_links(links)
                .with_running_distros(|| vec![fake::DISTRO.into()]);
            let body = serde_json::json!({
                "hook_event_name": "SessionStart",
                "session_id": "abc-1",
                "transcript_path": fake::transcript(user, "abc-1"),
                "cwd": format!("/home/{user}/proj"),
            });
            st.history()
                .note_event("claude", "t1", None, &body, 1, Some(fake::DISTRO));
            (st, home, work)
        };
        let (st, _home, _work) = tab_in("slow-starter", fake::slow());
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("claude")),
            Ok(Resume::Session("abc-1".into()))
        );
        assert_eq!(fake::asked("slow-starter"), 1);
        assert_eq!(
            resume_session(&st, Ask::IfRunning, "t1", Some("claude")),
            Ok(Resume::Session("abc-1".into()))
        );
        assert_eq!(fake::asked("slow-starter"), 1);
        let (st, _home, _work) = tab_in("never-answers", fake::silent());
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("claude")),
            Err("Marshell won't open this conversation: NoSuchDistro6k didn't answer in time. Try again.".into())
        );
    }

    /// The reviewer's Important on `22ccc67c` (#437): what only shows the command lists the running distros within its
    /// own short wait. Every running-list check it makes is told the one deadline, `SHORT_WAIT` from the start.
    #[test]
    fn the_shown_command_lists_running_distros_within_its_one_deadline() {
        use crate::history::follow::{SHORT_WAIT, fake};
        use std::time::Instant;
        thread_local! {
            static TOLD: std::cell::RefCell<Vec<Instant>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let dotfiles = work.path().join("dotfiles").join("claude");
        let file = dotfiles.join("projects").join("-home-shown-proj").join("abc-1.jsonl");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{}\n").unwrap();
        fake::link_to("shown", &dotfiles);
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new())
            .with_links(fake::links())
            .with_running_by(|by| {
                TOLD.with_borrow_mut(|told| told.push(by));
                vec![fake::DISTRO.into()]
            });
        let body = serde_json::json!({
            "hook_event_name": "SessionStart",
            "session_id": "abc-1",
            "transcript_path": fake::transcript("shown", "abc-1"),
            "cwd": "/home/shown/proj",
        });
        st.history()
            .note_event("claude", "t1", None, &body, 1, Some(fake::DISTRO));
        let start = Instant::now();
        assert_eq!(
            resume_session(&st, Ask::IfRunning, "t1", Some("claude")),
            Ok(Resume::Session("abc-1".into()))
        );
        let end = Instant::now();
        assert_eq!(fake::asked("shown"), 1);
        let told = TOLD.with_borrow(Clone::clone);
        assert!(told.len() >= 4, "{told:?}");
        assert!(told.iter().all(|by| *by == told[0]), "{told:?}");
        assert!(start + SHORT_WAIT <= told[0] && told[0] <= end + SHORT_WAIT, "{told:?}");
    }

    /// Ruling 3 of issuecomment-7624903659 on #437: a transcript stored straight on a network location, with no link on
    /// its way, gets its own sentence, both in a WSL distro (its home on a CIFS mount) and on a mapped network drive.
    /// A link to one keeps the link's sentence.
    #[test]
    fn resume_session_refuses_a_file_on_a_network_location_with_its_own_sentence() {
        use crate::history::follow::fake;
        const ON_A_SHARE: &str = "Marshell won't open this conversation: its file is on a network location.";
        let home = tempfile::tempdir().unwrap();
        fake::home_on_share("on-share");
        let st =
            AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new()).with_links(fake::links());
        let body = serde_json::json!({
            "hook_event_name": "SessionStart",
            "session_id": "abc-1",
            "transcript_path": fake::transcript("on-share", "abc-1"),
            "cwd": "/home/on-share/proj",
        });
        st.history()
            .note_event("claude", "t1", None, &body, 1, Some(fake::DISTRO));
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("claude")),
            Err(ON_A_SHARE.into())
        );
        assert_eq!(fake::asked("on-share"), 0);

        // A Windows transcript on a mapped network drive: refused before anything reads it.
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new())
            .with_drive_is_remote(|letter| letter == 'Z');
        note_session(
            &st,
            "t1",
            "abc-1",
            std::path::Path::new(r"Z:\x\.claude\projects\p\abc-1.jsonl"),
        );
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("claude")),
            Err(ON_A_SHARE.into())
        );
    }

    /// The transcript path came from a hook: Resume, Restart and "Open in system terminal" look for the file only after
    /// the links on its way pass the file guard, so a folder that links to `\\host\share` never makes Windows connect
    /// to that host. The chain here is one the guard refuses that Windows follows to a local folder (ADR 0008). It is
    /// refused for its 45 hops, not for a network target, so the sentence is the one for any other link (ruling 43 on
    /// #437).
    #[cfg(windows)]
    #[test]
    fn resume_session_never_follows_the_transcript_path_through_a_link_the_guard_refuses() {
        const CANT_FOLLOW: &str =
            "Marshell won't open this conversation: its file is reached through a link Marshell can't follow safely.";
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        let transcript = crate::history::refused_link_chain(work.path()).join("abc-1.jsonl");
        std::fs::write(&transcript, "{}\n").unwrap();
        // Windows follows the chain, so without the guard the conversation would resume by id.
        assert!(transcript.is_file());
        note_session(&st, "t1", "abc-1", &transcript);
        // Refused with its own reason, with or without a copy: never a blank conversation, and never `--continue`,
        // which could pick up another one.
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("claude")),
            Err(CANT_FOLLOW.into())
        );
        let meta = st.history().latest_for_tab("t1").unwrap();
        crate::history::archive::copy_bytes(home.path(), &meta, b"{}\n").unwrap();
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("claude")),
            Err(CANT_FOLLOW.into())
        );
    }

    /// Ruling 43 on #437: the sentence names a network location only when the refused link leads to one. Every other
    /// refusal (too many links, a loop, an unreadable link, a volume mount point) says Marshell can't follow it safely.
    #[test]
    fn a_refused_link_is_refused_with_the_sentence_for_its_reason() {
        use super::super::files::LinkRefusal;
        assert_eq!(
            linked_conversation(&LinkRefusal::Network),
            "Marshell won't open this conversation: its file is reached through a link to a network location."
        );
        assert_eq!(
            linked_conversation(&LinkRefusal::Other),
            "Marshell won't open this conversation: its file is reached through a link Marshell can't follow safely."
        );
        // Ruling 1 of 2026-12-11: a folder the guard couldn't read, twice, is no link at all.
        assert_eq!(
            linked_conversation(&LinkRefusal::UnreadableFolder),
            "Marshell won't open this conversation: a folder on the way to its file couldn't be read."
        );
    }

    #[test]
    fn resume_session_checks_the_id_before_reading_a_meta() {
        use crate::history::{SessionMeta, index::Index};
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        // A decoy sidecar where the traversal of `../x` would land.
        let (_, sidecar) = crate::history::archive::archive_paths(home.path(), "claude", "../x");
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        std::fs::write(&sidecar, "{}").unwrap();
        let (index, _) = Index::open(home.path()).unwrap();
        index
            .upsert(&SessionMeta {
                agent: "claude".into(),
                session_id: "../x".into(),
                tab_id: "t1".into(),
                cwd: String::new(),
                transcript_path: String::new(),
                started_ms: 1,
                updated_ms: 2,
                previous_in_tab: None,
                recordings: vec![],
                client: Default::default(),
                preset: None,
                distro: None,
                own_agent: None,
            })
            .unwrap();
        assert_eq!(resume_session(&st, Ask::Distro, "t1", Some("claude")), Ok(Resume::Last));
    }

    #[test]
    fn resume_session_ignores_an_unsafe_row() {
        use crate::history::{SessionMeta, index::Index};
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        let row = |tab: &str, id: &str, path: &str| SessionMeta {
            agent: "claude".into(),
            session_id: id.into(),
            tab_id: tab.into(),
            cwd: String::new(),
            transcript_path: path.into(),
            started_ms: 1,
            updated_ms: 2,
            previous_in_tab: None,
            recordings: vec![],
            client: Default::default(),
            preset: None,
            distro: None,
            own_agent: None,
        };
        // An id that would reach the command line, with a transcript that really exists.
        let hostile = work.path().join("x; calc.jsonl");
        std::fs::write(&hostile, "{}\n").unwrap();
        // A transcript on a share.
        let unc = row("t2", "abc-2", r"\\host\share\abc-2.jsonl");
        // A row written to the index directly, as a damaged or planted index would hold it.
        let (index, _) = Index::open(home.path()).unwrap();
        index.upsert(&row("t1", "x; calc", &hostile.to_string_lossy())).unwrap();
        index.upsert(&unc).unwrap();
        // Neither row is used, and neither counts as a known conversation that was lost.
        assert_eq!(resume_session(&st, Ask::Distro, "t1", Some("claude")), Ok(Resume::Last));
        assert_eq!(resume_session(&st, Ask::Distro, "t2", Some("claude")), Ok(Resume::Last));
    }

    #[test]
    fn a_session_without_a_transcript_or_archive_starts_fresh() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        // SessionStart indexed the session, but Claude has not written its first message yet.
        let transcript = work.path().join("new-1.jsonl");
        note_session(&st, "t1", "new-1", &transcript);
        let fresh = resume_session(&st, Ask::Distro, "t1", Some("claude"));
        assert_eq!(fresh, Ok(Resume::Fresh));
        // Fresh means no resume flag at all, not even `--continue`.
        assert_eq!(Resume::Fresh.target(), None);
        assert_eq!(Resume::Last.target(), Some(ResumeTarget::Last));
        // The row is Claude's, so a Codex tab has none of its own: Codex's own continue flag.
        assert_eq!(resume_session(&st, Ask::Distro, "t1", Some("codex")), Ok(Resume::Last));
    }

    const CODEX_START: &str = include_str!("../../tests/fixtures/codex/hooks/0.163.0/SessionStart.json");

    /// Codex's SessionStart for `id` in `tab` at `at_ms`, with its rollout named as Codex names it, under `dir`.
    /// Returns the rollout's path; the file itself is not written.
    fn note_codex(st: &AppState, tab: &str, id: &str, dir: &std::path::Path, at_ms: u64) -> std::path::PathBuf {
        let rollout = dir.join(format!("rollout-2026-10-25T10-00-00-{id}.jsonl"));
        let mut body: serde_json::Value = serde_json::from_str(CODEX_START).unwrap();
        body["session_id"] = serde_json::json!(id);
        body["transcript_path"] = serde_json::json!(rollout.to_string_lossy());
        body["cwd"] = serde_json::json!(dir.to_string_lossy());
        st.history().note_event("codex", tab, None, &body, at_ms, None);
        rollout
    }

    const CODEX_ID: &str = "019a2b3c-4d5e-7f60-8a9b-0c1d2e3f4a5b";

    #[test]
    fn a_codex_tab_resumes_its_own_conversation_by_id() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        let rollout = note_codex(&st, "t1", CODEX_ID, work.path(), 1);
        std::fs::write(&rollout, "{}\n").unwrap();
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("codex")),
            Ok(Resume::Session(CODEX_ID.to_string()))
        );
    }

    #[test]
    fn a_codex_tab_with_no_conversation_on_record_resumes_the_last() {
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        assert_eq!(resume_session(&st, Ask::Distro, "t1", Some("codex")), Ok(Resume::Last));
    }

    /// Marshell keeps no copy of a Codex rollout, so a missing file can't be told from one Codex never wrote:
    /// Codex starts fresh, and never with another tab's conversation (slice 6a2 decision 4).
    #[test]
    fn a_codex_tab_whose_rollout_is_gone_starts_fresh() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        note_codex(&st, "t1", CODEX_ID, work.path(), 1);
        assert_eq!(resume_session(&st, Ask::Distro, "t1", Some("codex")), Ok(Resume::Fresh));
    }

    #[test]
    fn a_codex_row_that_fails_the_check_resumes_the_last() {
        use crate::history::{SessionMeta, index::Index};
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        let notes = work.path().join("notes.txt");
        std::fs::write(&notes, "{}\n").unwrap();
        let row = |tab: &str, id: &str, path: &str| SessionMeta {
            agent: "codex".into(),
            session_id: id.into(),
            tab_id: tab.into(),
            cwd: String::new(),
            transcript_path: path.into(),
            started_ms: 1,
            updated_ms: 2,
            previous_in_tab: None,
            recordings: vec![],
            client: Default::default(),
            preset: None,
            distro: None,
            own_agent: None,
        };
        // Rows written to the index directly, as a damaged or planted index would hold them: a file that is not a
        // rollout, a relative path, and an id that would reach the command line.
        let (index, _) = Index::open(home.path()).unwrap();
        index.upsert(&row("t1", CODEX_ID, &notes.to_string_lossy())).unwrap();
        index.upsert(&row("t2", CODEX_ID, "sessions/rollout-x.jsonl")).unwrap();
        let hostile = work.path().join("rollout-x.jsonl");
        std::fs::write(&hostile, "{}\n").unwrap();
        index.upsert(&row("t3", "x; calc", &hostile.to_string_lossy())).unwrap();
        for tab in ["t1", "t2", "t3"] {
            assert_eq!(
                resume_session(&st, Ask::Distro, tab, Some("codex")),
                Ok(Resume::Last),
                "{tab}"
            );
        }
    }

    /// A CLI started from inside another inherits the tab id, so a tab can hold rows of two agents. A newer row of
    /// the other agent never hides the tab's own conversation.
    #[test]
    fn a_tab_resumes_only_its_own_agents_conversation() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        let transcript = work.path().join("abc-1.jsonl");
        std::fs::write(&transcript, "{}\n").unwrap();
        note_session(&st, "t1", "abc-1", &transcript);
        let rollout = note_codex(&st, "t1", CODEX_ID, work.path(), 50);
        std::fs::write(&rollout, "{}\n").unwrap();
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("claude")),
            Ok(Resume::Session("abc-1".to_string()))
        );
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("codex")),
            Ok(Resume::Session(CODEX_ID.to_string()))
        );
    }

    #[test]
    fn a_resumed_codex_tab_runs_resume_with_its_id() {
        assert_eq!(
            resolved_codex_line(Some("0.163.0"), Some(ResumeTarget::Session(CODEX_ID))),
            format!("& codex resume {CODEX_ID} --no-daemon")
        );
    }

    const AGY_PRE: &str = include_str!("../../tests/fixtures/antigravity/hooks/1.4.7/PreInvocation.json");
    const AGY_ID: &str = "00000000-0000-4000-8000-000000000002";

    /// agy's PreInvocation for `id` in `tab`, as the bridge posts it, with agy's transcript path under `dir`.
    /// The tab is opened in the registry first, as it is when a hook arrives. Returns the transcript's path;
    /// the file itself is not written.
    fn note_agy(st: &AppState, tab: &str, id: &str, dir: &std::path::Path, at_ms: u64) -> std::path::PathBuf {
        let transcript = dir
            .join("antigravity-cli")
            .join("brain")
            .join(id)
            .join(".system_generated")
            .join("logs")
            .join("transcript_full.jsonl");
        st.registry().reserve(
            tab,
            crate::registry::Relaunch {
                elevated: false,
                profile_id: "pwsh".into(),
                agent: Some("antigravity".into()),
                cwd: dir.to_string_lossy().into_owned(),
                mode: None,
                name: "agy".into(),
                preset: None,
            },
        );
        let mut body: serde_json::Value = serde_json::from_str(AGY_PRE).unwrap();
        body["hook_event_name"] = serde_json::json!("PreInvocation");
        body["conversationId"] = serde_json::json!(id);
        body["transcriptPath"] = serde_json::json!(transcript.to_string_lossy());
        st.history().note_event("antigravity", tab, None, &body, at_ms, None);
        transcript
    }

    #[test]
    fn resume_of_an_antigravity_tab_uses_its_conversation() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        let transcript = note_agy(&st, "t1", AGY_ID, work.path(), 1);
        // agy writes the file from the first prompt.
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "{}\n").unwrap();
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("antigravity")),
            Ok(Resume::Session(AGY_ID.to_string()))
        );
        // The target the launch is given turns into `--conversation <id>`.
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("antigravity"))
                .unwrap()
                .target(),
            Some(ResumeTarget::Session(AGY_ID))
        );
        // The conversation is the tab's own: another tab continues.
        assert_eq!(
            resume_session(&st, Ask::Distro, "t2", Some("antigravity")),
            Ok(Resume::Last)
        );
    }

    #[test]
    fn an_antigravity_tab_with_none_on_record_continues() {
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("antigravity")),
            Ok(Resume::Last)
        );
    }

    /// agy's transcript exists from the first prompt, so a missing one is a conversation that is gone: start
    /// fresh, never with `--continue`, which could pick up another tab's.
    #[test]
    fn an_antigravity_tab_whose_transcript_is_gone_starts_fresh() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        note_agy(&st, "t1", AGY_ID, work.path(), 1);
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("antigravity")),
            Ok(Resume::Fresh)
        );
    }

    /// A recognised harness's tab starts again as its plain command: never by id, never with a continue flag.
    #[test]
    fn a_recognised_harness_tab_always_starts_fresh() {
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        for agent in ["qwen", "copilot", "cursor", "aider"] {
            assert_eq!(
                resume_session(&st, Ask::Distro, "t1", Some(agent)),
                Ok(Resume::Fresh),
                "{agent}"
            );
        }
        // An own agent still continues its last conversation, and a supported harness with none on record does too.
        assert_eq!(resume_session(&st, Ask::Distro, "t1", Some("mine")), Ok(Resume::Last));
        assert_eq!(resume_session(&st, Ask::Distro, "t1", Some("claude")), Ok(Resume::Last));
    }

    /// The launch of a recognised harness is its program and nothing else: a mode and a Last target are dropped, a
    /// conversation to resume is refused, and a WSL distro runs its own program by name.
    #[test]
    fn a_recognised_harness_resolves_to_its_plain_command() {
        let profile = |id: &str, family| marshell_protocol::api::Profile {
            id: id.into(),
            name: id.into(),
            command: vec!["pwsh.exe".into()],
            family,
            cwd: None,
            env: Vec::new(),
            shell_integration: false,
            terminal_theme: None,
            detected: true,
        };
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new(
            "t".into(),
            1,
            Vec::new(),
            home.path().to_path_buf(),
            vec![profile("p", ShellFamily::PowerShell), profile("w", ShellFamily::Wsl)],
        )
        .with_agent_path(|command| Some(PathBuf::from(command)));
        let run = |profile: &str, resume, mode| {
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap()
                .block_on(resolve(&st, Some(profile), Some("copilot"), None, resume, mode, None))
        };
        for mode in [None, Some(SessionMode::Manual), Some(SessionMode::Bypass)] {
            for resume in [None, Some(ResumeTarget::Last)] {
                assert_eq!(run("p", resume, mode).unwrap().command.as_deref(), Some("& copilot"));
            }
        }
        assert_eq!(run("w", None, None).unwrap().command.as_deref(), Some("copilot"));
        for target in [ResumeTarget::Session("abc-1"), ResumeTarget::Fork("abc-1")] {
            assert_eq!(
                run("p", Some(target), None).err(),
                Some((
                    StatusCode::BAD_REQUEST,
                    "Copilot CLI starts with its plain command, so Marshell can't resume its conversations.".into()
                ))
            );
        }
    }

    /// A dark terminal's colours, as a window that sends no background says them.
    fn dark() -> Colours {
        Colours::sent(None, Some(marshell_protocol::api::ColorScheme::Dark))
    }

    /// The env without `PATH`, which `spawn_env` always adds.
    fn without_path(env: Vec<(String, String)>) -> Vec<(String, String)> {
        env.into_iter().filter(|(k, _)| k != "PATH").collect()
    }

    #[test]
    fn spawn_env_puts_colorfgbg_before_profile_env() {
        let home = std::path::Path::new("h");
        // The profile sets its own COLORFGBG: it comes last, so it wins.
        let env = spawn_env(&dark(), &[var("COLORFGBG", "7;0")], home, ShellFamily::Posix, None);
        let last = env.iter().rev().find(|(k, _)| k == "COLORFGBG").unwrap();
        assert_eq!(last.1, "7;0");

        let env = spawn_env(&dark(), &[], home, ShellFamily::Posix, None);
        assert!(env.contains(&var("COLORFGBG", "15;0")));
    }

    #[test]
    fn spawn_env_without_a_scheme_sets_no_colorfgbg() {
        let env = spawn_env(
            &Colours::default(),
            &[var("A", "1")],
            std::path::Path::new("h"),
            ShellFamily::Posix,
            None,
        );
        assert_eq!(without_path(env), vec![var("A", "1")]);
    }

    #[test]
    fn spawn_env_puts_bin_first_on_path() {
        let home = std::path::Path::new("C:/m home");
        let bin = crate::paths::bin_dir(home);
        let sep = if cfg!(windows) { ';' } else { ':' };
        let joined = |rest: &std::ffi::OsStr| format!("{}{sep}{}", bin.display(), rest.to_string_lossy());
        // A profile PATH: the bin dir goes in front of it, and the profile's entry is the one that changes.
        let env = spawn_env(
            &Colours::default(),
            &[var("PATH", "C:\\a"), var("A", "1")],
            home,
            ShellFamily::Posix,
            None,
        );
        assert_eq!(
            env,
            vec![var("PATH", &joined(std::ffi::OsStr::new("C:\\a"))), var("A", "1")]
        );
        // No profile PATH: the bin dir, then the tab PATH (the registry's on Windows), not the app's own.
        let tab = std::ffi::OsString::from("C:\\tab-only");
        let env = spawn_env(&Colours::default(), &[], home, ShellFamily::Posix, Some(&tab));
        assert_eq!(env, vec![var("PATH", &joined(&tab))]);
        // A profile PATH wins over the tab PATH.
        let env = spawn_env(
            &Colours::default(),
            &[var("PATH", "C:\\a")],
            home,
            ShellFamily::Posix,
            Some(&tab),
        );
        assert_eq!(env, vec![var("PATH", &joined(std::ffi::OsStr::new("C:\\a")))]);
        // No tab PATH to read: the app's own.
        let own = std::env::var_os("PATH").unwrap_or_default();
        let env = spawn_env(&Colours::default(), &[], home, ShellFamily::Posix, None);
        assert_eq!(env, vec![var("PATH", &joined(&own))]);
        // A WSL session runs in a Linux that has no use for it (slice 6j).
        let env = spawn_env(
            &Colours::default(),
            &[var("A", "1")],
            home,
            ShellFamily::Wsl,
            Some(std::ffi::OsStr::new("C:\\tab-only")),
        );
        assert_eq!(env, vec![var("A", "1")]);
    }
}
