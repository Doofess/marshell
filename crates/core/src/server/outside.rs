//! `GET .../resume-command` and `POST .../open-outside`, for a session and for a conversation in History. The
//! command and the console are built only from what the core holds: the tab, its history row and its profile. No
//! request carries a command line, and an id reaches one only after `sidecar_allowed` (`resume_session`, `look_up`).

use super::files::{after_two_separators, wsl_distro};
use super::history::{Found, already_running, folder_refusal, gone, look_up, starting_agent, wsl_profile_of};
use super::place::is_launch_dir;
use super::sessions::{
    Ask, CUSTOM_PROFILE, Resume, cannot_resume, check_agent_installed, check_before_command_prompt, find_program,
    profile_removed, recognised, resolve_with, resume_args_of, resume_session, resume_session_blocking, start_folder,
};
use super::{AppState, StartClaim};
use crate::agents::presets;
use crate::outside::{AT_A_PROMPT, ConversationKey, console_env, copy_line, lookup_path, needs_a_prompt};
use crate::profiles::detect::{
    Program, agent_command, build_line, in_shell, session_base_env, start_line, tab_pathext, tab_program,
};
use crate::registry::RunsIn;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use stackade_protocol::api::{
    OpenedOutside, Profile, ResumeCommand, ResumeForm, SessionInfo, SessionMode, ShellFamily,
};
use std::path::PathBuf;

/// Why a running session can't be opened outside: two CLIs must not write one conversation.
const END_FIRST: &str = "End the terminal first.";
/// Why a conversation can't be resumed or opened again while the console StackADE opened for it still runs.
pub(super) const OPEN_IN_TERMINAL: &str = "It's open in a system terminal.";
const NO_AGENT: &str = "A plain terminal has no resume command.";
/// Whether `GET .../resume-command` (the copy line, and the bars' `for=resume` and `for=restart` commands) reads a WSL
/// distro's share and asks the distro about the transcript's path. Showing a command starts nothing, so it must not
/// start a distro either: it does only while the distro already runs, and then shows the true command (ruling 1 of
/// issuecomment-7624903659 on #437). While the distro is stopped it answers the by-id command Resume and Restart will
/// run, and Resume's own check refuses at the click if the path then fails.
const COMMAND_ASKS: Ask = Ask::IfRunning;
const CONTROL_IN_FOLDER: &str =
    "Its folder's name holds a line break or another control character, so there is no one-line command to copy.";
const NOT_A_WINDOWS_NAME: &str = "Its directory holds a character no Windows folder name can have (\", <, >, |, *, ? \
                                  or :), so there is no command to copy.";
const NOT_A_FULL_PATH: &str = "Its directory isn't a full path, so there is no command to copy.";
const CONTROL_IN_COMMAND: &str =
    "Its command holds a line break or another control character, so there is no one-line command to copy.";

/// The conversation a start of `agent` with `resume` in `folder` would write, if it is one. A plain shell has none,
/// and a start with no resume flag is a new conversation, so neither is kept. "Continue the last conversation" is
/// keyed by agent and folder, which is as close as StackADE can say which one that is.
pub(super) fn console_key(agent: Option<&str>, resume: &Resume, folder: &str) -> Option<ConversationKey> {
    let agent = agent?;
    match resume {
        Resume::Session(id) => Some(ConversationKey::by_id(agent, id)),
        Resume::Last => Some(ConversationKey::last_in(agent, folder)),
        Resume::Fresh => None,
    }
}

/// Whether a console StackADE opened still holds the conversation `resume` would start. A Resume or a Restart asks
/// this before it starts anything.
pub(super) fn in_console(st: &AppState, agent: Option<&str>, resume: &Resume, folder: &str) -> bool {
    console_key(agent, resume, folder).is_some_and(|key| st.0.consoles.is_open(&key))
}

/// Takes the conversation `id` of `agent` for one start of it until the answer is dropped: History's Resume, a tab's Resume
/// or Restart, or a console (#662). Each then asks whether it runs (`Registry::runs_in`) and whether a console holds it,
/// and lets it go only once its own start shows there, so of two starts at once one goes on. Err is the refusal while
/// another start has it.
pub(super) fn claim_start_of(st: &AppState, agent: &str, id: &str) -> Result<StartClaim, &'static str> {
    st.claim_conversation(agent, id).ok_or_else(|| {
        // A console that is starting holds its key already.
        match st.0.consoles.is_open(&ConversationKey::by_id(agent, id)) {
            true => OPEN_IN_TERMINAL,
            false => "It is already starting.",
        }
    })
}

/// `claim_start_of` the conversation a start picks up by its id; None for a start that names none.
pub(super) fn claim_named(
    st: &AppState,
    conversation: Option<(&str, &str)>,
) -> Result<Option<StartClaim>, &'static str> {
    conversation
        .map(|(agent, id)| claim_start_of(st, agent, id))
        .transpose()
}

/// Why `conversation`, the one a start picks up by its id, can't start: it runs in another tab than `tab` (None: than any)
/// or in the Sidebar Shell (#662).
pub(super) fn runs_elsewhere(st: &AppState, conversation: Option<(&str, &str)>, tab: Option<&str>) -> Option<String> {
    let (agent, id) = conversation?;
    let there = st.registry().runs_in(agent, id, tab)?;
    Some(already_running(&there))
}

/// What the command or the console is built from, taken from the core's own record.
struct Plan {
    agent: String,
    cwd: String,
    /// Whether `cwd` is the tab's launch directory, taken because no conversation recorded one: the person's own setting,
    /// not a report (ADR 0008). Only the copied line reads it (`command_of`).
    launch_dir: bool,
    /// Whether the distro whose share `cwd` is on may be a guess (`guessed`, #547): a report recorded it, and the distro its
    /// process ran in can't be told. It gets no line and no console, whatever its profile starts.
    guessed: bool,
    /// Whose directory `cwd` is, for the refusal of a guess (`guess_refusal`).
    whose: Whose,
    mode: Option<SessionMode>,
    /// None: the default profile.
    profile_id: Option<String>,
    resume: Resume,
    /// The agent the console is held under (`console_key`): the conversation's own harness for one from History, as
    /// History's Resume and Fork check it (`history::open_in_new_tab`), whatever starts it; else `agent`.
    held_as: String,
    /// The program word the copied line names, where it was found for an own agent (`history::starting_agent`); None
    /// names the agent's own (`program_word`).
    program: Option<String>,
    /// What the person is told when it doesn't start what the conversation ran as (`history::Starting::note`).
    note: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Copy,
    Open,
}

/// How a refusal of "Copy resume command" ends, after "so".
const NOT_COPIED: &str = "there is no command to copy";
/// How a refusal of "Open in system terminal" ends, after "so".
const NOT_OPENED: &str = "Open in system terminal doesn't open it";
/// How a refusal of Resume ends, after "so", for a stopped tab and in History (#552).
pub(super) const NOT_RESUMED: &str = "Resume doesn't open it";
/// How a refusal of the Restart of a tab ends, after "so" (#552).
pub(super) const NOT_RESTARTED: &str = "Restart doesn't open it";
/// How a refusal of History's Fork ends, after "so" (#552).
pub(super) const NOT_FORKED: &str = "Fork doesn't open it";

/// Whose directory a refusal speaks of: a tab's, or in History, where there is no tab, a conversation's.
#[derive(Clone, Copy)]
pub(super) enum Whose {
    Tab,
    /// The one a tab was launched in, where that isn't the directory the tab was last in: a Restart starts there, and so
    /// does Resume's shell when the last one can't be used (#552).
    Launch,
    Conversation,
}

/// The refusal for a directory whose distro is only a guess (`Plan::guessed`; #567, the owner's ruling Q28 on #400): it
/// names no distro, and says nothing of the profile, which may name one. `so` is how it ends (`NOT_OPENED`).
fn guess_refusal(whose: Whose, so: &str) -> String {
    let whose = match whose {
        Whose::Tab | Whose::Launch => "this tab's",
        Whose::Conversation => "this conversation's",
    };
    format!("StackADE can't tell which WSL distro {whose} directory is in, so {so}.")
}

/// The refusal for a preset's session: it needs the environment StackADE builds for it, which never leaves StackADE.
fn preset_refusal(preset: &str, purpose: Purpose) -> String {
    let name = match preset {
        presets::DEEPSEEK => "DeepSeek",
        other => other,
    };
    match purpose {
        Purpose::Copy => format!("A {name} terminal needs StackADE to start it, so there is no command to copy."),
        Purpose::Open => format!("A {name} terminal needs StackADE to start it."),
    }
}

/// The refusal for a manifest agent with no `continue` arguments, if `agent` is one.
fn no_resume(st: &AppState, agent: &str) -> Option<String> {
    let agents = st.agents();
    let m = agents.manifest(agent)?;
    m.continue_args
        .is_none()
        .then(|| format!("{} has no resume command.", m.name))
}

/// `copy_line`, refusing a folder whose name, or a command that, would make the result more than one line, and one
/// Command Prompt can't be told safely.
fn one_line(family: ShellFamily, cwd: &str, line: &str) -> Result<String, &'static str> {
    if cwd.chars().any(char::is_control) {
        return Err(CONTROL_IN_FOLDER);
    }
    // The directory may be a report (ADR 0008): a `"` would end cmd's quotes and run what follows it, and `cd` takes a
    // `*`, a `?`, a `<` or a `>` as a wildcard, so the line could go to another folder. A `:` after a `%` would end the
    // name of a variable, and a batch file the line is pasted into drops an unknown one up to there, with one of
    // `copy_line`'s quotes. No Windows folder has one of these in its name, so no real one is refused (`\\?\C:\x` is, and
    // cmd can't go to one).
    let colon = cwd.split_once('%').is_some_and(|(_, rest)| rest.contains(':'));
    if family == ShellFamily::Cmd && (colon || cwd.contains(['"', '<', '>', '|', '*', '?'])) {
        return Err(NOT_A_WINDOWS_NAME);
    }
    let copied = copy_line(family, cwd, line);
    if copied.chars().any(char::is_control) {
        return Err(CONTROL_IN_COMMAND);
    }
    Ok(copied)
}

/// What the tab's conversation is resumed with. `ask` says whether a WSL distro may be asked about a Linux link on the
/// transcript's way (`resume_session`). Blocking: it reads the History index and the transcript's file entry, and may
/// run `wsl.exe`.
fn tab_plan(st: &AppState, info: &SessionInfo, purpose: Purpose, ask: Ask) -> Result<Plan, String> {
    if let Some(preset) = &info.preset {
        return Err(preset_refusal(preset, purpose));
    }
    if purpose == Purpose::Open {
        return open_plan(st, info, ask);
    }
    let Some(agent) = info.agent.clone() else {
        return Err(NO_AGENT.into());
    };
    if let Some(reason) = no_resume(st, &agent) {
        return Err(reason);
    }
    let resume = resume_session(st, ask, &info.tab_id, Some(&agent))?;
    // The copied line goes to the conversation's own directory, as the history recorder keeps it (#410, the owner's
    // ruling 48), else the launch one.
    let recorded = super::resume_plan::conversation(st, info, &agent).map(|conversation| {
        // The share of a directory recorded as its distro names it is for the refusals of a guess and of a WSL profile:
        // another shell's line keeps the directory as recorded.
        let wsl = || copy_profile(st, Some(&info.profile_id)).is_ok_and(|profile| profile.family == ShellFamily::Wsl);
        match folder_of(st, &conversation) {
            (dir, guessed) if guessed || wsl() => (dir, guessed),
            _ => (conversation.cwd, false),
        }
    });
    let launch_dir = recorded.is_none();
    let (cwd, guessed) = recorded.unwrap_or_else(|| (info.cwd.clone(), false));
    Ok(Plan {
        held_as: agent.clone(),
        agent,
        launch_dir,
        guessed,
        whose: Whose::Tab,
        cwd,
        mode: info.mode,
        profile_id: Some(info.profile_id.clone()),
        resume,
        program: None,
        note: None,
    })
}

/// Why "Open in system terminal" has nothing to open for a tab whose Resume starts its shell.
const OPEN_NO_HARNESS: &str = "Resume opens the shell for this terminal, so there is no harness to open in a system \
                               terminal.";

/// What "Open in system terminal" opens for the stopped tab `info`: the harness Resume brings back, the one running when
/// it stopped, with its conversation (the owner's ruling 34), in the directory Resume starts it in, with Resume's checks
/// (ruling 15): one that is gone, a network location or has no Windows form is refused with its sentence, and nothing
/// opens in another. Where Resume starts the shell, the sentence says why. Blocking, as `resume_plan::pick`.
fn open_plan(st: &AppState, info: &SessionInfo, ask: Ask) -> Result<Plan, String> {
    use super::resume_plan::{NoHarness, Pick, pick};
    let harness = info.harness.as_deref();
    // An own agent with no resume command is refused for that wherever its directory is, so before `pick` reads it (#551).
    let own = harness.filter(|h| info.agent.as_deref() == Some(*h) && recognised(Some(h)).is_none());
    if let Some(reason) = own.and_then(|agent| no_resume(st, agent)) {
        return Err(reason);
    }
    // Asked before the tab's own directory is judged: when the default distro changes between the two, the later answer
    // refuses that one, and nothing is read.
    let launch_elsewhere =
        in_another_distro(st, Some(&info.profile_id), &info.cwd, false, Whose::Tab, NOT_OPENED).is_some();
    if let Some(reason) = unread_in_another_distro(st, info, NOT_OPENED) {
        return Err(reason);
    }
    // Where the recorded directory is gone, `pick` looks at the one the tab was launched in, where nothing opens. One in
    // another distro, or on any distro's share for a shell that isn't WSL's, is left out, since the look would start that
    // distro (#551). It stays when it is the tab's own directory, which opens.
    let recorded = harness
        .and_then(|agent| super::resume_plan::conversation_folder(st, info, agent))
        .or_else(|| info.current_dir.clone())
        .filter(|dir| !dir.is_empty() && !is_launch_dir(dir, &info.cwd));
    let other_shell = || copy_profile(st, Some(&info.profile_id)).is_ok_and(|p| p.family != ShellFamily::Wsl);
    let left_out = recorded.is_some() && (launch_elsewhere || (distro_share_of(&info.cwd).is_some() && other_shell()));
    let without_launch = left_out.then(|| SessionInfo {
        cwd: String::new(),
        ..info.clone()
    });
    let (agent, resume, place) = match pick(st, without_launch.as_ref().unwrap_or(info), ask)? {
        Pick::Harness { agent, resume, place } => (agent, resume, place),
        Pick::Shell(NoHarness::None) if info.agent.is_none() && info.harness.is_none() => return Err(NO_AGENT.into()),
        Pick::Shell(NoHarness::None) => return Err(OPEN_NO_HARNESS.into()),
        Pick::Shell(NoHarness::NotInstalled(why)) => return Err(why + "."),
        Pick::Shell(NoHarness::Lost(name)) => {
            return Err(format!(
                "{name} no longer has this conversation, so it can't be resumed."
            ));
        }
    };
    if let Some(unusable) = place.instead_of {
        return Err(unusable.sentence());
    }
    // The mode goes with the harness the tab was launched as, as Resume's does (`resume_plan::resolve_plan`).
    let launched = info.agent.as_deref() == Some(agent.as_str());
    Ok(Plan {
        cwd: place
            .dir
            .map(|(dir, _)| dir.to_string_lossy().into_owned())
            .unwrap_or_default(),
        launch_dir: false,
        guessed: guessed_folder(st, info, &agent),
        whose: Whose::Tab,
        mode: info.mode.filter(|_| launched),
        profile_id: Some(info.profile_id.clone()),
        held_as: agent.clone(),
        agent,
        resume,
        program: None,
        note: None,
    })
}

/// The profile History copies or opens the conversation `meta` in (None: the default one), or why it does neither.
fn history_profile(
    st: &AppState,
    meta: &crate::history::SessionMeta,
    purpose: Purpose,
) -> Result<Option<String>, String> {
    // The conversation's tab, if StackADE still has it: a DeepSeek conversation needs DeepSeek again.
    let preset = meta
        .preset
        .clone()
        .or_else(|| st.registry().preset_of_tab(&meta.tab_id));
    if let Some(preset) = preset {
        return Err(preset_refusal(&preset, purpose));
    }
    // A conversation that ran in a WSL distro starts in that distro's profile, as Resume starts it: the distro holds the
    // conversation, and what starts it may be installed only there. With no profile for it they refuse with Resume's
    // sentence (`history::open_in_new_tab`), since no other shell holds the conversation.
    let Some(distro) = meta.distro.as_deref() else {
        return Ok(None);
    };
    let profile = wsl_profile_of(st, distro).ok_or_else(|| format!("No WSL profile for {distro}."))?;
    Ok(Some(profile))
}

/// `in_another_distro` for the conversation `meta` that History's "Open in system terminal" would open, before anything on a
/// distro's share is read (#551). One it refuses whatever its directory (`history_profile`) gets that sentence first.
/// Blocking: it may read the conversation's record.
fn unread_conversation(st: &AppState, meta: &crate::history::SessionMeta) -> Option<String> {
    let id = match history_profile(st, meta, Purpose::Open) {
        Ok(id) => id,
        Err(reason) => return Some(reason),
    };
    let (dir, guessed) = folder_of(st, meta);
    in_another_distro(st, id.as_deref(), &dir, guessed, Whose::Conversation, NOT_OPENED)
}

async fn history_plan(st: &AppState, agent: &str, session_id: &str, purpose: Purpose) -> Result<Plan, Box<Response>> {
    // Opening a console starts the conversation's distro anyway, so it may ask it about the transcript's path; a copied
    // command starts nothing, so it asks only a distro that runs (`COMMAND_ASKS`), as the tab's does.
    let ask = match purpose {
        Purpose::Open => Ask::Distro,
        Purpose::Copy => COMMAND_ASKS,
    };
    // Before the transcript or the folder is read, which would start the other distro. A copy reads neither while the distro
    // is stopped, and refuses a guess itself (`command_of`).
    let asker = st.clone();
    let refuse = move |meta: &crate::history::SessionMeta| match purpose {
        Purpose::Open => unread_conversation(&asker, meta),
        Purpose::Copy => None,
    };
    let found = look_up(st, agent, session_id, purpose == Purpose::Open, ask, refuse)
        .await
        .map_err(|err| Box::new(err.into_response()))?;
    let meta = match found {
        Found::Usable(meta, _) => *meta,
        Found::Gone => return Err(Box::new(cannot_resume(gone(agent)))),
        Found::Running(RunsIn::Tab(_)) => return Err(Box::new(cannot_resume(END_FIRST))),
        Found::Running(there) => return Err(Box::new(cannot_resume(already_running(&there)))),
        Found::Refused(sentence) => return Err(Box::new(cannot_resume(sentence))),
    };
    let profile_id = history_profile(st, &meta, purpose).map_err(|reason| Box::new(cannot_resume(reason)))?;
    let (meta, guessed) = {
        let asker = st.clone();
        tokio::task::spawn_blocking(move || {
            let (dir, guessed) = folder_of(&asker, &meta);
            // A guess is refused by the share it is on. Any other keeps the directory as recorded: its profile names the
            // distro it is in.
            let cwd = if guessed { dir } else { meta.cwd.clone() };
            (crate::history::SessionMeta { cwd, ..meta }, guessed)
        })
        .await
        .map_err(|err| Box::new((StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response()))?
    };
    // Again, right before the folder is read: the default distro may have changed while the transcript was looked for.
    if purpose == Purpose::Open
        && let Some(reason) = opens_elsewhere(st, profile_id.as_deref(), &meta.cwd, guessed, Whose::Conversation).await
    {
        return Err(Box::new(cannot_resume(reason)));
    }
    // The folder came from a hook: it goes through the side pane's guard before anything touches it. A copied command
    // only names it.
    if purpose == Purpose::Open
        && let Some(reason) = folder_refusal(st, profile_id.as_deref(), &meta.cwd, "Open in system terminal").await
    {
        return Err(Box::new(cannot_resume(reason)));
    }
    // They run the command History's Resume runs (#410, the owner's rulings 23 and 34): an own agent's conversation starts
    // the own agent, or its harness with the sentence Resume says (#526).
    let what = match purpose {
        Purpose::Copy => "the copied command opens this conversation",
        Purpose::Open => "Open in system terminal opens this conversation",
    };
    let starting = starting_agent(st, profile_id.as_deref(), agent, meta.own_agent.as_ref(), what)
        .await
        .map_err(|(status, message)| match purpose {
            // A copy is refused with its reason, as its other refusals are; an open answers as its start would.
            Purpose::Copy => Box::new(cannot_resume(message)),
            Purpose::Open => Box::new((status, message).into_response()),
        })?;
    Ok(Plan {
        agent: starting.agent,
        cwd: meta.cwd,
        launch_dir: false,
        guessed,
        whose: Whose::Conversation,
        mode: None,
        profile_id,
        // `look_up` found it only after `sidecar_allowed`, so the id is safe in a command line.
        resume: Resume::Session(meta.session_id),
        held_as: agent.to_string(),
        program: starting.program,
        note: starting.note,
    })
}

/// The profile whose shell the copied line is for: the session's, else the default.
fn copy_profile(st: &AppState, id: Option<&str>) -> Result<Profile, String> {
    let doc = st.0.profiles.lock().unwrap();
    id.and_then(|id| doc.profiles.iter().find(|p| p.id == id))
        .or_else(|| doc.profiles.iter().find(|p| p.id == doc.default_id))
        .cloned()
        .ok_or_else(|| "Its shell profile was removed.".to_string())
}

/// The harness's word in any shell but Command Prompt (`copied_program`): the adapter's command, else the manifest's first.
/// No lookup on PATH.
fn program_word(st: &AppState, agent: &str) -> String {
    agent_command(agent)
        .map(String::from)
        .or_else(|| st.agents().manifest(agent).and_then(|m| m.commands.first().cloned()))
        .unwrap_or_else(|| agent.to_string())
}

/// The harness's word in the line copied for `plan` in `profile`'s shell, which `pasted_line` finds the file of. Command
/// Prompt's is that file's full path already (#543), found on the PATH a tab of that profile gets, so with no such file
/// there is no line. Blocking: that search touches the disk, and may run a program's `--version`.
fn copied_program(st: &AppState, profile: &Profile, plan: &Plan) -> Result<String, String> {
    if let Some(word) = &plan.program {
        return Ok(word.clone());
    }
    if profile.family != ShellFamily::Cmd {
        return Ok(program_word(st, &plan.agent));
    }
    match find_program(st, &plan.agent, profile.family, &profile.env) {
        Ok((word, _)) => Ok(word),
        // The one that ends in what to do ("…, then try again.") stays as it is.
        Err((_, reason)) => Err(match reason.strip_suffix('.') {
            Some(why) if !why.ends_with("try again") => format!("{why}, so there is no command to copy."),
            _ => reason,
        }),
    }
}

/// Whether `dir` begins with a drive letter, its `:` and a separator. `C:` and `C:proj` don't: they are that drive's
/// current directory and one below it, wherever the shell is.
fn on_drive(dir: &str) -> bool {
    matches!(dir.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic())
}

/// Whether `dir` is a full path to a shell of `family`, one its `cd` takes to the same directory wherever the shell is: one
/// on a drive, a network or device path, and for Git Bash one from its own `/` (off Windows, for every shell). A WSL tab's
/// is judged by `wsl_directory`. Reads the text only.
fn is_full_path(family: ShellFamily, dir: &str) -> bool {
    let sep = ['\\', '/'];
    // Two separators alike and then a name. PowerShell takes `\/proj`, and Git Bash `\\\proj`, as one on a drive the text
    // doesn't name.
    let after_two_alike = dir.strip_prefix(r"\\").or_else(|| dir.strip_prefix("//"));
    let share = after_two_alike.is_some_and(|rest| !rest.is_empty() && !rest.starts_with(sep));
    let from_root = if cfg!(windows) {
        family == ShellFamily::Posix && dir.strip_prefix('/').is_some_and(|rest| !rest.starts_with(sep))
    } else {
        dir.starts_with('/')
    };
    on_drive(dir) || share || from_root
}

/// Whether the WSL profile `profile`, which names no distro, may start another one than `share`, whose share its directory
/// is on: it starts the default distro (#544), and refusing is the safe answer whenever that isn't known to be `share`. The
/// default is read each time a line or a console is built: the one `wsl::default_distro` remembers may have changed since,
/// and asking it could start it. False for a profile that names its distro. Blocking: it reads the registry and the disk.
fn may_start_another_distro(st: &AppState, profile: &Profile, share: &str) -> bool {
    crate::wsl::distro_of_argv(&profile.command).is_none()
        && starts_in(st, &profile.command, &profile.env).is_none_or(|now| !share.eq_ignore_ascii_case(&now))
}

/// The directory of `conversation` for the checks of the distro it is in, and whether that distro is a guess (#547,
/// `TabDistros::guessed`): it may then be another one's, whichever tab holds the conversation now and whatever that one's
/// profile starts.
///
/// History's import records a directory as the distro names it (`/home/u`) when no hook had said it yet, and a hook's
/// report can keep that one (`History::note_event_as`). Such a one is put on the share of the distro the conversation was
/// reported from: the guessed one, if any report of it was a guess, else the one its record keeps. It stays as it is on a
/// drive, which every distro has, and when no tab reported the conversation. Blocking: it may read the record.
pub(super) fn folder_of(st: &AppState, conversation: &crate::history::SessionMeta) -> (String, bool) {
    let key = ConversationKey::by_id(&conversation.agent, &conversation.session_id);
    let dir = &conversation.cwd;
    // A path `to_windows` won't translate (a `..` in it) is still that distro's, and no shell finds it.
    let on_share = |distro: &str| match crate::wsl::to_windows(distro, dir) {
        Some(path) => path.to_string_lossy().into_owned(),
        None => format!(r"\\wsl.localhost\{distro}{}", dir.replace('/', r"\")),
    };
    let guess = st.tab_distros().guess_of(&key);
    // Two leading slashes are a Linux directory too, as they are to a distro. `//wsl.localhost/A` is A's share to Windows, so
    // it stays that one's, whose distro reading it would start, unless the conversation has a guess: no spelling frees one.
    let linux = dir.starts_with('/') && (guess.is_some() || distro_share_of(dir).is_none());
    if !linux {
        let guessed = distro_share_of(dir).is_some_and(|share| st.tab_distros().guessed(&key, share));
        return (dir.clone(), guessed);
    }
    let recorded = || {
        let record = crate::history::archive::read_meta(st.home(), &conversation.agent, &conversation.session_id);
        record.ok().flatten()?.distro
    };
    let guessed = guess.is_some();
    match guess.or_else(recorded).map(|distro| on_share(&distro)) {
        Some(share) if distro_share_of(&share).is_some() => (share, guessed),
        _ => (dir.clone(), false),
    }
}

/// The distro `command`, a WSL profile's or the one a tab of it runs, starts at this moment with the variables `env`: the
/// one it names, else the default distro as WSL's registry key names it now. None when that can't be told: the key can't
/// be read, or the command may start another distro. Starts nothing. Blocking: it reads the registry and the disk.
fn starts_in(st: &AppState, command: &[String], env: &[(String, String)]) -> Option<String> {
    crate::wsl::distro_of_argv(command).or_else(|| {
        let default = crate::wsl::starts_default_distro(command) && !runs_a_wrapper(st, command, env);
        default.then(st.0.default_distro_now).flatten()
    })
}

/// The start of a WSL tab's process, whose distro is kept with it (`AppState::tab_distros`, #547): the hooks' directories
/// are recorded under it, whatever the default distro becomes.
pub(super) struct WslStart {
    st: AppState,
    tab: String,
    generation: u64,
    argv: Vec<String>,
    env: Vec<(String, String)>,
}

impl WslStart {
    pub(super) fn new(st: &AppState, tab: &str, generation: u64, spec: &crate::pty::SpawnSpec) -> Self {
        Self {
            st: st.clone(),
            tab: tab.to_string(),
            generation,
            argv: spec.argv.clone(),
            env: spec.env.clone(),
        }
    }

    /// Runs `start`, which starts the process, and keeps the distro it starts in: read before it, so the process's first
    /// hook finds it, and again after it, since the default may change in between (an administrator start waits for UAC).
    /// Blocking: `starts_in`, and `start` itself.
    pub(super) fn run<T>(self, start: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<T> {
        let Self {
            st,
            tab,
            generation,
            argv,
            env,
        } = self;
        let distro = starts_in(&st, &argv, &env);
        st.tab_distros().starting(&tab, generation, distro);
        let started = start();
        match &started {
            Ok(_) => {
                let now = starts_in(&st, &argv, &env);
                st.tab_distros().started(&tab, generation, now);
            }
            Err(_) => st.tab_distros().not_started(&tab, generation),
        }
        started
    }
}

/// Whether a tab that runs `command`, whose word is `wsl` or `wsl.exe` (`wsl::starts_default_distro`), runs another file
/// for it, such as a person's own `wsl.cmd` in a folder ahead of System32 (#546): that may start any distro. The PATH and
/// its endings are the ones in `env`, the profile's own, else what every tab gets, as a tab's start takes them. False when
/// no file is found: a tab then runs no wrapper either, and `Sysnative`, which StackADE can't see, passes by its name.
fn runs_a_wrapper(st: &AppState, command: &[String], env: &[(String, String)]) -> bool {
    let own = |wanted: &str| {
        let mut set = env.iter().rev();
        set.find(|(name, _)| crate::outside::same_name(name, wanted))
            .map(|(_, value)| std::ffi::OsString::from(value))
    };
    let Some(word) = command.first() else {
        return false;
    };
    let Some(path) = own("PATH").or_else(|| (st.0.tab_path)()) else {
        return false;
    };
    tab_program(word, &path, &own("PATHEXT").unwrap_or_else(tab_pathext)).is_some_and(|file| {
        !file
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("wsl.exe"))
    })
}

/// The distro whose share `dir` is on, by its text, in any spelling Windows opens it by: doubled separators, `\\?\UNC\`,
/// `\\.\UNC\` and `\??\UNC\` too. Looser than `wsl_distro` on purpose, and only for a refusal: a copied line's `cd` fails
/// in a spelling StackADE doesn't know, but a console has no `cd`, so `wsl.exe` would start in the wrong distro there.
fn distro_share_of(dir: &str) -> Option<&str> {
    let rest = after_two_separators(dir).or_else(|| dir.strip_prefix(r"\??\"))?;
    // What stands before the server in those spellings; the server is the next part, never a folder further on.
    let before_server = |part: &&str| matches!(*part, "" | "?" | ".") || part.eq_ignore_ascii_case("UNC");
    let mut parts = rest.split(['\\', '/']).skip_while(before_server);
    let server = parts.next()?;
    if !(server.eq_ignore_ascii_case("wsl.localhost") || server.eq_ignore_ascii_case("wsl$")) {
        return None;
    }
    parts.find(|part| !part.is_empty())
}

/// Why the profile `profile_id` (None: the default one) starts nothing in `dir`, on the share of a distro it doesn't start:
/// it names another (#551), or it names none and may not start that one (#546, the refusal a copied line has). A `guessed`
/// directory, as `Plan::guessed` says, has a sentence of its own (`guess_refusal`). `so` is how the sentence ends
/// (`NOT_OPENED`): what does nothing. Blocking: it reads the registry. Nothing in `dir` is read, so ask before a read.
pub(super) fn in_another_distro(
    st: &AppState,
    profile_id: Option<&str>,
    dir: &str,
    guessed: bool,
    whose: Whose,
    so: &str,
) -> Option<String> {
    let share = distro_share_of(dir)?;
    let profile = match copy_profile(st, profile_id) {
        Ok(profile) => profile,
        Err(reason) => return Some(reason),
    };
    if guessed {
        return Some(guess_refusal(whose, so));
    }
    // A tab of a command of its own starts again as this PC's default shell (`resolve_with`), which is no WSL one, though
    // `copy_profile` takes the default profile for it (#552).
    if profile.family != ShellFamily::Wsl || profile_id == Some(CUSTOM_PROFILE) {
        return None;
    }
    let names = match crate::wsl::distro_of_argv(&profile.command) {
        Some(named) => (!named.eq_ignore_ascii_case(share)).then_some(named),
        None => may_start_another_distro(st, &profile, share).then(|| "no distro".to_string()),
    }?;
    let its = match whose {
        Whose::Tab | Whose::Conversation => "Its directory",
        Whose::Launch => "The directory it started in",
    };
    Some(format!(
        "{its} is in the WSL distro {share} and its profile names {names}, so {so}."
    ))
}

/// `in_another_distro`, off the async workers.
pub(super) async fn starts_elsewhere(
    st: &AppState,
    profile_id: Option<&str>,
    dir: &str,
    guessed: bool,
    whose: Whose,
    so: &'static str,
) -> Option<String> {
    let (st, id, dir) = (st.clone(), profile_id.map(str::to_string), dir.to_string());
    tokio::task::spawn_blocking(move || in_another_distro(&st, id.as_deref(), &dir, guessed, whose, so))
        .await
        // A check that could not run starts nothing.
        .unwrap_or_else(|err| Some(err.to_string()))
}

/// Why a Restart of the tab `info` starts nothing: it starts the tab where it was launched, and that is in a distro its
/// profile doesn't start (#552). The launch directory is never a guess: no report set it.
pub(super) async fn restarts_elsewhere(st: &AppState, info: &SessionInfo) -> Option<String> {
    let profile = Some(info.profile_id.as_str());
    starts_elsewhere(st, profile, &info.cwd, false, Whose::Launch, NOT_RESTARTED).await
}

/// `starts_elsewhere` for "Open in system terminal".
async fn opens_elsewhere(
    st: &AppState,
    profile_id: Option<&str>,
    dir: &str,
    guessed: bool,
    whose: Whose,
) -> Option<String> {
    starts_elsewhere(st, profile_id, dir, guessed, whose, NOT_OPENED).await
}

/// `in_another_distro` for the harness Resume brings back in the stopped tab `info`, in the directory it was
/// recorded in (`resume_plan::harness_starts_in`), before `resume_plan::pick` reads that directory: reading another
/// distro's share starts that distro. So it comes before what `pick` says of the conversation's file (gone, or one
/// StackADE won't open), which can be on that share too. None for a tab with no harness to bring back, which keeps its own
/// sentence. Blocking: it reads the History index.
pub(super) fn unread_in_another_distro(st: &AppState, info: &SessionInfo, so: &str) -> Option<String> {
    use super::place::{Why, opened_as};
    let agent = info.harness.as_deref()?;
    let launched = info.agent.as_deref() == Some(agent);
    let supported = matches!(agent, "claude" | "codex" | "antigravity");
    let own = || launched && recognised(Some(agent)).is_none() && st.agents().manifest(agent).is_some();
    if !(supported || own()) {
        return None;
    }
    // `recorded` is the directory's own text, which `pick` reads by (`opened_as`).
    let (recorded, (dir, guessed)) = match super::resume_plan::conversation(st, info, agent) {
        Some(conversation) => (conversation.cwd.clone(), folder_of(st, &conversation)),
        None => {
            // The harness a shell tab ran comes back only with a conversation: here one recorded with no directory.
            if !launched && st.history().latest_for_tab_of(&info.tab_id, agent).is_none() {
                return None;
            }
            let current = info.current_dir.clone().filter(|dir| !dir.is_empty());
            let dir = current.unwrap_or_else(|| info.cwd.clone());
            (dir.clone(), (dir, guessed_folder(st, info, agent)))
        }
    };
    // The profile's shell may be another since the directory was recorded under a guess; only a WSL one starts a distro.
    if !guessed && copy_profile(st, Some(&info.profile_id)).ok()?.family != ShellFamily::Wsl {
        return None;
    }
    let opened = opened_as(st, info, &recorded);
    // `place::place_of` has no place for a Linux one of a distro that can't be told (#553), and `pick` would only say that
    // StackADE can't tell where it is, after it looked for the conversation's file: it is refused as any other guess, which
    // names the distro as the reason. One on a drive is the same from any distro, so it opens.
    let guessed_linux = guessed && is_linux(&dir) && crate::wsl::to_windows("", &dir).is_none();
    if guessed_linux || opened == Err(Why::NoDistro) {
        return Some(guess_refusal(Whose::Tab, so));
    }
    // Where that is known, `pick` looks for it on the share of the distro the tab's process started in, whatever the profile
    // names since (#551).
    let opened = opened.map_or(recorded, |path| path.to_string_lossy().into_owned());
    let dir = if is_linux(&dir) { opened.clone() } else { dir };
    // A conversation imported with a Linux one is judged by the distro it was reported from (`folder_of`). When the tab ran
    // in another since, `pick` would read that one's share, so which it is in can't be told (#551).
    let another = distro_share_of(&opened)
        .is_some_and(|read| !distro_share_of(&dir).is_some_and(|share| share.eq_ignore_ascii_case(read)));
    in_another_distro(st, Some(&info.profile_id), &dir, guessed, Whose::Tab, so)
        .or_else(|| another.then(|| guess_refusal(Whose::Tab, so)))
}

/// `Plan::guessed` for the directory Resume starts the harness `agent` of the stopped tab `info` in
/// (`resume_plan::harness_starts_in`): the conversation's, recorded under a guess, or, with none recorded, one a Resume
/// started the tab in by a guess (`guessed_start`), or a Linux one the tab reported, when the distro of the tab's last
/// process can't be told. Never a share the tab was launched on, which nothing guessed. Blocking: it reads the History index.
fn guessed_folder(st: &AppState, info: &SessionInfo, agent: &str) -> bool {
    if let Some(conversation) = super::resume_plan::conversation(st, info, agent) {
        return folder_of(st, &conversation).1;
    }
    let dir = info.current_dir.as_deref().filter(|dir| !dir.is_empty());
    guessed_start(st, info).is_some()
        || (is_linux(dir.unwrap_or(&info.cwd)) && st.tab_distros().last_is_unknown(&info.tab_id))
}

/// The distro on whose share the WSL tab `info` stands by a guess (#547), if it does: a Resume starts a tab in its
/// conversation's directory and makes that the tab's current one, which stays when another tab takes the conversation over
/// or its copy is deleted. A WSL tab's own shell and its harnesses report Linux directories, so a share other than the
/// launch directory's came from a Resume. Which conversation it was isn't kept, so any guess of that distro counts.
pub(super) fn guessed_start(st: &AppState, info: &SessionInfo) -> Option<String> {
    let dir = info.current_dir.as_deref()?;
    let share = distro_share_of(dir).filter(|_| !is_launch_dir(dir, &info.cwd))?;
    let guessed = st.tab_distros().any_guess(&info.tab_id, share);
    guessed.then(|| share.to_string())
}

/// Whether `dir` is a path as a distro names it, not a share spelled with `/`.
fn is_linux(dir: &str) -> bool {
    dir.starts_with('/') && after_two_separators(dir).is_none()
}

/// Why there is no line to copy for a directory on the share of the distro `share`.
fn no_line_in(share: &str) -> String {
    format!(
        "Its directory is in the WSL distro {share} and its profile names no distro, so there is no command to copy."
    )
}

/// The directory the line copied for a WSL profile changes to: `dir` as the profile's distro names it, when it is on that
/// distro's share or on a drive, else its own text. That text is a Linux path, or a Windows one the distro can't name (a
/// network share, another distro's), which bash looks for under the shell's own directory and doesn't find, so the `cd`
/// fails and nothing starts in a directory of the same name in the wrong distro. Refused with a sentence: a reported
/// directory that isn't absolute, since `cd` takes one (`-`, `-P`, `proj`) somewhere else, but not the launch directory
/// (`launch_dir`), as `command_of` says; and, when the profile names no distro, a directory on the share of any but the
/// one it starts, the default distro (`may_start_another_distro`). Nothing in `dir` is read.
fn wsl_directory(st: &AppState, profile: &Profile, plan: &Plan) -> Result<String, String> {
    let dir = plan.cwd.as_str();
    // `one_line` refuses a control character, with its own sentence.
    if dir.is_empty() || dir.chars().any(char::is_control) {
        return Ok(dir.to_string());
    }
    let share = wsl_distro(dir);
    let named = crate::wsl::distro_of_argv(&profile.command);
    let elsewhere = match (share, &named) {
        // Refused, not left to a `cd` that fails: the line's `cd` is the distro's own path, which another distro can have.
        (Some(share), None) if may_start_another_distro(st, profile, share) => return Err(no_line_in(share)),
        (Some(_), None) => false,
        (Some(share), Some(named)) => !share.eq_ignore_ascii_case(named),
        (None, _) => false,
    };
    let after_separators = after_two_separators(dir);
    if !plan.launch_dir && !(dir.starts_with('/') || after_separators.is_some() || on_drive(dir)) {
        return Err(NOT_A_FULL_PATH.into());
    }
    if elsewhere {
        return Ok(dir.to_string());
    }
    // `wsl_distro` takes the two leading separators in any mix, `to_linux` only alike.
    let windows = after_separators.map_or_else(|| dir.to_string(), |rest| format!(r"\\{rest}"));
    let linux = crate::wsl::to_linux(share.unwrap_or_default(), std::path::Path::new(&windows));
    Ok(linux.unwrap_or_else(|| dir.to_string()))
}

/// The line that starts a harness whose word is `word` and whose file in `profile`'s shell is `file`, for a terminal
/// StackADE didn't start: `start_line`'s, but where Windows PowerShell and PowerShell 7 read a path with brackets each in
/// its own way, the line has both and the one it is pasted into takes its own. `write` writes the line of a profile. A
/// program whose word is its full path keeps the line of the profile's own PowerShell.
fn pasted_line(
    profile: &Profile,
    word: &str,
    file: Option<&std::path::Path>,
    write: impl Fn(&Profile, Program) -> Result<String, String>,
) -> Result<String, String> {
    let is_program = |path: &std::path::Path| {
        let ending = path.extension().unwrap_or_default();
        ending.eq_ignore_ascii_case("exe") || ending.eq_ignore_ascii_case("com")
    };
    start_line(profile, word, file, |program| match program {
        Program::Path(path) | Program::Batch(path)
            if profile.family == ShellFamily::PowerShell
                && path.to_string_lossy().contains(['[', ']'])
                && !(is_program(path) && path == std::path::Path::new(word)) =>
        {
            let line_in = |shell: &str| {
                let command = vec![shell.to_string()];
                write(
                    &Profile {
                        command,
                        ..profile.clone()
                    },
                    program,
                )
            };
            Ok(format!(
                "if ($PSVersionTable.PSVersion.Major -lt 6) {{ {} }} else {{ {} }}",
                line_in("powershell")?,
                line_in("pwsh")?
            ))
        }
        _ => write(profile, program),
    })
}

/// The line copied for `plan`: it names the file the profile's shell starts for the harness, by the rule the line of a
/// launch has (#564, `start_line`). Blocking, as `copied_program`.
fn command_of(st: &AppState, plan: &Plan) -> Result<ResumeCommand, String> {
    let profile = copy_profile(st, plan.profile_id.as_deref())?;
    let word = copied_program(st, &profile, plan)?;
    let agents = st.agents();
    // `resume_line`'s words, but an own agent's conversation by its id takes the arguments of the harness its program is,
    // as its start does (`sessions::resume_args_of`), never its "continue the last one" (#526).
    let mut held = None;
    let target = in_shell(profile.family, plan.resume.target_in(&plan.cwd), &mut held);
    let extra = match target {
        Some(target) => resume_args_of(&agents, &plan.agent, Some(&(word.clone(), None)), target)?,
        None => Vec::new(),
    };
    // Before the harness's arguments, which can hold the folder too, are judged.
    if plan.cwd.chars().any(char::is_control) {
        return Err(CONTROL_IN_FOLDER.into());
    }
    let file = st.agent_finder(&profile.env).shell_file(profile.family, &word);
    let line = pasted_line(&profile, &word, file.as_deref(), |profile, program| {
        build_line(profile, &agents, &plan.agent, program, None, &extra, plan.mode, false)
    })?;
    // Before the profile is asked: whatever it starts, the directory may be another distro's.
    if plan.guessed && distro_share_of(&plan.cwd).is_some() {
        return Err(guess_refusal(plan.whose, NOT_COPIED));
    }
    let directory = match profile.family {
        ShellFamily::Wsl => wsl_directory(st, &profile, plan)?,
        // With no directory the line has no `cd`.
        _ if plan.cwd.is_empty() => String::new(),
        // The `cd` would take a reported one from wherever the shell the line is pasted into is, and start the harness there.
        // The launch directory is the profile's Folder as the person wrote it (`D:`, `~`), so it stays theirs to choose.
        family if !plan.launch_dir && !is_full_path(family, &plan.cwd) => return Err(NOT_A_FULL_PATH.into()),
        _ => plan.cwd.clone(),
    };
    let mut command = one_line(profile.family, &directory, &line)?;
    // In Command Prompt the harness's word is its file's full path (`copied_program`).
    if profile.family == ShellFamily::Cmd && needs_a_prompt(&directory, &word) {
        command.insert_str(0, AT_A_PROMPT);
    }
    let form = match plan.resume {
        Resume::Session(_) => ResumeForm::ById,
        Resume::Last => ResumeForm::ContinueLast,
        Resume::Fresh => ResumeForm::Fresh,
    };
    Ok(ResumeCommand {
        command,
        form,
        note: plan.note.clone(),
    })
}

fn answer(result: Result<ResumeCommand, String>) -> Response {
    match result {
        Ok(command) => Json(command).into_response(),
        Err(reason) => cannot_resume(reason),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandPurpose {
    Restart,
    Resume,
}

#[derive(Default, serde::Deserialize)]
pub struct CommandQuery {
    #[serde(rename = "for")]
    purpose: Option<CommandPurpose>,
    mode: Option<SessionMode>,
}

/// `GET /v1/sessions/{tab}/resume-command`: works on every agent session, running or not.
/// With `for`, returns the bare command of the in-app start; without it, the copy line stays unchanged.
pub async fn tab_resume_command(
    State(st): State<AppState>,
    Path(tab): Path<String>,
    Query(query): Query<CommandQuery>,
) -> Response {
    let Some(info) = st.registry().row(&tab) else {
        return (StatusCode::NOT_FOUND, "No such terminal.").into_response();
    };
    let Some(purpose) = query.purpose else {
        // tab_plan reads the History index, the archive meta and the transcript: off the async workers.
        let (st, info) = (st.clone(), info.clone());
        return match tokio::task::spawn_blocking(move || {
            tab_plan(&st, &info, Purpose::Copy, COMMAND_ASKS).and_then(|plan| command_of(&st, &plan))
        })
        .await
        {
            Ok(result) => answer(result),
            Err(err) => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
        };
    };
    let mode = match purpose {
        // What `POST .../restart` runs, asked for the same mode: none is the launch's own, which had none, and an
        // administrator agent's is Manual (#410).
        CommandPurpose::Restart => super::sessions::restart_mode(&info, query.mode),
        // The command Resume runs is its plan's (#410), the one `GET .../resume-plan` shows.
        CommandPurpose::Resume => return resume_bar_command(&st, &info).await,
    };
    // As the click refuses it (`sessions::restart_as`, #552), before the conversation's file, which can be on that distro's
    // share, is looked for.
    if profile_removed(&st, &info).is_none()
        && let Some(reason) = restarts_elsewhere(&st, &info).await
    {
        return cannot_resume(reason);
    }
    // The History index, the archive meta and the transcript are read from disk: off the async workers.
    let session = match resume_session_blocking(&st, COMMAND_ASKS, &tab, info.agent.as_deref()).await {
        Ok(session) => session,
        Err(reason) => return cannot_resume(reason),
    };
    if let Err((_, reason)) = check_before_command_prompt(&st, Some(&info.profile_id), info.agent.as_deref()) {
        return cannot_resume(reason);
    }
    // The same resolver as restart_as/resume_as chooses the profile, program, resume arguments and mode flags.
    let run = match resolve_with(
        &st,
        Some(&info.profile_id),
        info.agent.as_deref(),
        None,
        session.target(),
        mode,
        info.preset.as_deref(),
        true,
        info.elevated,
    )
    .await
    {
        Ok(run) => run,
        Err(err) => return err.into_response(),
    };
    // The bars show it as the line a person would type: the argv the restart runs keeps PowerShell's `& `.
    let Some(command) = run.bare_command().map(str::to_string) else {
        return cannot_resume(NO_AGENT);
    };
    let form = match session {
        Resume::Session(_) => ResumeForm::ById,
        Resume::Last => ResumeForm::ContinueLast,
        Resume::Fresh => ResumeForm::Fresh,
    };
    Json(ResumeCommand {
        command,
        form,
        note: None,
    })
    .into_response()
}

/// `?for=resume`: the harness's command Resume's plan starts (`resume_plan`), or why there is none (a plan that starts
/// the shell has no command).
async fn resume_bar_command(st: &AppState, info: &SessionInfo) -> Response {
    use super::resume_plan::{Starts, plan_blocking, resolve_plan};
    let plan = match plan_blocking(st, info, COMMAND_ASKS).await {
        Ok(plan) => plan,
        Err(reason) => return cannot_resume(reason),
    };
    // A plan that starts the shell in a harness's place says why (#410, ruling 18), else that a shell has no command.
    let Starts::Harness { resume, .. } = &plan.starts else {
        return cannot_resume(plan.note.clone().unwrap_or_else(|| NO_AGENT.into()));
    };
    let form = match resume {
        Resume::Session(_) => ResumeForm::ById,
        Resume::Last => ResumeForm::ContinueLast,
        Resume::Fresh => ResumeForm::Fresh,
    };
    match resolve_plan(st, info, &plan).await {
        Ok(run) => match run.bare_command() {
            Some(command) => Json(ResumeCommand {
                command: command.to_string(),
                form,
                note: None,
            })
            .into_response(),
            None => cannot_resume(NO_AGENT),
        },
        Err(err) => err.into_response(),
    }
}

/// `GET /v1/history/{agent}/{session_id}/resume-command`.
pub async fn history_resume_command(
    State(st): State<AppState>,
    Path((agent, session_id)): Path<(String, String)>,
) -> Response {
    let plan = match history_plan(&st, &agent, &session_id, Purpose::Copy).await {
        Ok(plan) => plan,
        Err(response) => return *response,
    };
    match tokio::task::spawn_blocking(move || command_of(&st, &plan)).await {
        Ok(result) => answer(result),
        Err(err) => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
    }
}

/// Runs the resume in a new console window: the profile's shell runs the agent and stays open after it. The profile's
/// own variables are all it gets (a preset never reaches here), and none of StackADE's session markers. It runs the
/// command Resume runs (#410, the owner's ruling 23): Codex is told the conversation's folder with `-C`, which
/// `resolve_with` leaves out on Command Prompt (ruling 49), as Resume's start does.
async fn open(st: &AppState, plan: Plan) -> Response {
    if let Err((_, message)) = check_before_command_prompt(st, plan.profile_id.as_deref(), Some(&plan.agent)) {
        return cannot_resume(message);
    }
    let run = match resolve_with(
        st,
        plan.profile_id.as_deref(),
        Some(&plan.agent),
        None,
        plan.resume.target_in(&plan.cwd),
        plan.mode,
        None,
        false,
        false,
    )
    .await
    {
        Ok(run) => run,
        Err(err) => return err.into_response(),
    };
    if let Err((_, message)) = check_agent_installed(st, &run, Some(&plan.agent)) {
        return cannot_resume(message);
    }
    let folder = start_folder(&run, Some(plan.cwd.clone()), None);
    // Asked of the folder the console would start in: a Linux directory is mapped by now, and an empty one is the profile's
    // Folder, which no earlier check has seen. `wsl.exe` there would start the harness in the wrong distro.
    if let Some(reason) = opens_elsewhere(st, plan.profile_id.as_deref(), &folder, plan.guessed, plan.whose).await {
        return cannot_resume(reason);
    }
    // Held to the end, when the console holds the conversation: a Resume of it meanwhile, in a tab or from History, is
    // refused, and one that has it refuses this. Then whether it runs is asked again, as of now.
    let conversation = plan.resume.conversation(Some(&plan.held_as));
    let _conversation = match claim_named(st, conversation) {
        Ok(claim) => claim,
        Err(reason) => return cannot_resume(reason),
    };
    if let Some(reason) = runs_elsewhere(st, conversation, None) {
        return cannot_resume(reason);
    }
    // Taken before anything starts and held until the console is in the map, so a second open of the conversation
    // is refused while this one is starting. No lock is held across the spawn.
    let reservation = match console_key(Some(&plan.held_as), &plan.resume, &folder) {
        Some(key) => match st.0.consoles.reserve(key) {
            Some(reservation) => Some(reservation),
            None => return cannot_resume(OPEN_IN_TERMINAL),
        },
        None => None,
    };
    let cwd = PathBuf::from(&folder);
    let note = plan.note;
    let profile_env = run.env.clone();
    let bin = crate::paths::bin_dir(st.home());
    let read_tab_path = st.0.tab_path;
    let argv = run.argv;
    let open_console = st.console_opener();
    // The environment and the PATH are read as a session's are (the registry on Windows), off the async workers.
    let started = tokio::task::spawn_blocking(move || {
        let env = console_env(session_base_env(), &profile_env, &bin);
        let path = lookup_path(&profile_env, read_tab_path(), &bin);
        open_console(&argv, &env, path.as_deref(), &cwd)
    })
    .await;
    match started {
        Ok(Ok(probe)) => {
            if let Some(reservation) = reservation {
                reservation.finish(probe);
            }
            match note {
                Some(note) => Json(OpenedOutside { note }).into_response(),
                None => StatusCode::NO_CONTENT.into_response(),
            }
        }
        Ok(Err(err)) if err.kind() == std::io::ErrorKind::Unsupported => cannot_resume(err.to_string()),
        // The page adds "Couldn't open a system terminal: " itself.
        Ok(Err(err)) => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
        Err(err) => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
    }
}

/// `POST /v1/sessions/{tab}/open-outside`: an Ended or Exited tab only, so two CLIs never write one conversation.
pub async fn tab_open_outside(State(st): State<AppState>, Path(tab): Path<String>) -> Response {
    let Some(info) = st.registry().row(&tab) else {
        return (StatusCode::NOT_FOUND, "No such terminal.").into_response();
    };
    // A preset's refusal is final, so it comes before "End the terminal first.".
    if let Some(preset) = &info.preset {
        return cannot_resume(preset_refusal(preset, Purpose::Open));
    }
    // Held until the console is started, so a Resume can't start the tab in between.
    let Some(_claim) = st.claim_start(&tab) else {
        return cannot_resume(END_FIRST);
    };
    let Some(info) = st.registry().row(&tab) else {
        return (StatusCode::NOT_FOUND, "No such terminal.").into_response();
    };
    if info.running() {
        return cannot_resume(END_FIRST);
    }
    // Where it opens is checked as Resume checks it (`tab_plan`, the owner's ruling 15), not the launch directory.
    if let Some(reason) = profile_removed(&st, &info) {
        return cannot_resume(reason);
    }
    // It starts the distro anyway, so it may ask it about a Linux link (ruling 3 of 2026-12-11 on #437), which can run
    // `wsl.exe`: off the async workers.
    let planned = {
        let (st, info) = (st.clone(), info.clone());
        tokio::task::spawn_blocking(move || tab_plan(&st, &info, Purpose::Open, Ask::Distro)).await
    };
    match planned {
        Ok(Ok(plan)) => open(&st, plan).await,
        Ok(Err(reason)) => cannot_resume(reason),
        Err(err) => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
    }
}

/// `POST /v1/history/{agent}/{session_id}/open-outside`.
pub async fn history_open_outside(
    State(st): State<AppState>,
    Path((agent, session_id)): Path<(String, String)>,
) -> Response {
    match history_plan(&st, &agent, &session_id, Purpose::Open).await {
        Ok(plan) => open(&st, plan).await,
        Err(response) => *response,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::detect::ResumeTarget;
    use stackade_protocol::api::Profile;

    fn profile(id: &str, family: ShellFamily, command: &[&str]) -> Profile {
        Profile {
            id: id.into(),
            name: id.into(),
            command: command.iter().map(|c| c.to_string()).collect(),
            family,
            cwd: None,
            env: vec![("EDITOR".into(), "vim".into())],
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        }
    }

    #[tokio::test]
    async fn open_outside_argv_keeps_the_shell_open() {
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new(
            "t".into(),
            1,
            Vec::new(),
            home.path().to_path_buf(),
            vec![
                profile("ps", ShellFamily::PowerShell, &["pwsh.exe"]),
                profile("cmd", ShellFamily::Cmd, &["cmd.exe"]),
                profile("sh", ShellFamily::Posix, &["bash"]),
            ],
        )
        .with_agent_path(|command| Some(PathBuf::from(format!(r"C:\A B\{command}.exe"))));
        let line = "claude --resume abc --permission-mode plan";
        let run = |id: &'static str| {
            let st = st.clone();
            async move {
                // As `open` asks for it.
                resolve_with(
                    &st,
                    Some(id),
                    Some("claude"),
                    None,
                    Some(ResumeTarget::Session("abc")),
                    Some(SessionMode::Plan),
                    None,
                    false,
                    false,
                )
                .await
                .ok()
                .unwrap()
            }
        };
        let ps = run("ps").await;
        assert_eq!(
            ps.argv,
            ["pwsh.exe", "-NoExit", "-Command", format!("& {line}").as_str()]
        );
        let cmd = run("cmd").await;
        // Command Prompt's line names the harness's file (#543); the other shells look a program's command word up.
        assert_eq!(
            cmd.argv,
            [
                "cmd.exe",
                "/k",
                "@",
                r"C:\A B\claude.exe",
                "--resume",
                "abc",
                "--permission-mode",
                "plan"
            ]
        );
        let sh = run("sh").await;
        let stays = format!("trap : INT; {line}; exec \"$SHELL\" -l");
        assert_eq!(sh.argv, ["bash", "-c", stays.as_str()]);
        // The profile's own variables are all it has: no preset's, and no `bin` folder in a PATH.
        assert_eq!(ps.env, [("EDITOR".to_string(), "vim".to_string())]);
    }

    // ---- A conversation that runs in another tab, or is starting (#662) ----

    const HELD_ID: &str = "00000000-0000-4000-8000-000000000662";

    /// A state whose stopped tab `t1`, launched as `harness` in `work`, holds that harness's conversation `HELD_ID`. Its
    /// shell is no program on this PC, so a Resume or Restart of it fails as it starts, and a console only says it opened.
    fn holds_a_conversation(home: &std::path::Path, work: &std::path::Path, harness: &str) -> AppState {
        use stackade_protocol::api::{LayoutDoc, SavedTab};
        let tab = SavedTab {
            tab_id: "t1".into(),
            name: "tab".into(),
            agent: Some(harness.into()),
            profile_id: "ps".into(),
            cwd: work.to_string_lossy().into_owned(),
            current_dir: None,
            mode: None,
            muted: false,
            elevated: false,
            preset: None,
            harness: Some(Some(harness.into())),
            named: None,
            terminal_background: None,
        };
        let layout = LayoutDoc {
            tabs: vec![tab],
            ..Default::default()
        };
        crate::layout::save(home, &layout).unwrap();
        let shell = profile("ps", ShellFamily::PowerShell, &["stackade-no-such-shell-662.exe"]);
        let st = AppState::new("t".into(), 1, Vec::new(), home.to_path_buf(), vec![shell])
            .with_agent_check(|_| true)
            .with_agent_path(|command| Some(PathBuf::from(command)))
            .with_codex_version(None)
            .with_console(|_, _, _, _| Ok(Box::new(|| false)));
        let file = match harness {
            "codex" => format!("rollout-2026-12-25T10-00-00-{HELD_ID}.jsonl"),
            "antigravity" => {
                format!("antigravity-cli/brain/{HELD_ID}/.system_generated/logs/transcript_full.jsonl")
            }
            _ => format!("{HELD_ID}.jsonl"),
        };
        let transcript = work.join(file);
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "{}\n").unwrap();
        let body = match harness {
            "antigravity" => serde_json::json!({
                "hook_event_name": "PreInvocation", "conversationId": HELD_ID,
                "transcriptPath": transcript.to_string_lossy(), "workspacePaths": [],
            }),
            _ => serde_json::json!({
                "hook_event_name": "SessionStart", "session_id": HELD_ID,
                "transcript_path": transcript.to_string_lossy(), "cwd": work.to_string_lossy(),
            }),
        };
        st.history().note_event(harness, "t1", &body, 1, None);
        let held = st.history().latest_for_tab_of("t1", harness).unwrap();
        assert_eq!(held.session_id, HELD_ID);
        st
    }

    /// The ways to start the stopped tab `t1`'s conversation from the tab.
    const STARTS: [&str; 3] = ["Resume", "Restart", "Open in system terminal"];

    /// What `start`, one of `STARTS`, of the stopped tab `t1` answers: why it started nothing, or none where it did.
    async fn start_of(st: &AppState, start: &str) -> Option<String> {
        use super::super::sessions;
        let failed = match start {
            "Resume" => {
                let req = sessions::ResumeRequest {
                    cols: 80,
                    rows: 24,
                    shown: None,
                    terminal_background: None,
                };
                sessions::resume_as(st, "t1".into(), req, false).await.err()
            }
            "Restart" => {
                let req = stackade_protocol::api::RestartRequest {
                    mode: None,
                    cols: 80,
                    rows: 24,
                    terminal_background: None,
                };
                sessions::restart_as(st, "t1".into(), req, false).await.err()
            }
            _ => {
                let (status, reason) = refusal_of(tab_open_outside(State(st.clone()), Path("t1".into())).await).await;
                return (status != StatusCode::NO_CONTENT).then_some(reason);
            }
        };
        failed.map(|refusal| refusal.into_text())
    }

    /// #662: the conversation of a stopped tab runs in another one: no click of the stopped tab starts it, and each names
    /// the tab it runs in, as the Resume bar does. It is free once that tab stops. Every supported harness alike.
    #[tokio::test]
    async fn no_click_of_a_tab_starts_a_conversation_that_runs_in_another_tab() {
        use crate::registry::{HarnessReport, Relaunch, Start};
        const THERE: &str = "This conversation is already running in the tab \"billing · Night work\".";
        for harness in ["claude", "codex", "antigravity"] {
            let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let st = holds_a_conversation(home.path(), work.path(), harness);
            let billing = work.path().join("billing");
            std::fs::create_dir(&billing).unwrap();
            let relaunch = Relaunch {
                elevated: false,
                profile_id: "ps".into(),
                agent: Some(harness.into()),
                cwd: billing.to_string_lossy().into_owned(),
                mode: None,
                name: "Night work".into(),
                preset: None,
            };
            st.registry().reserve("t2", relaunch);
            st.registry().rename("t2", "Night work");
            let report = HarnessReport::Started {
                agent: harness,
                session_id: Some(HELD_ID),
                dir: None,
                start: Start::Resumed,
            };
            st.registry().report_harness("t2", report);

            let bar = || super::super::resume_plan::resume_plan(State(st.clone()), Path("t1".into()));
            assert_eq!(refusal_of(bar().await).await.1, THERE, "{harness}: the bar");
            for start in STARTS {
                assert_eq!(start_of(&st, start).await.as_deref(), Some(THERE), "{harness}: {start}");
            }
            assert_eq!(
                st.registry().row("t1").unwrap().state,
                stackade_protocol::api::SessionState::Ended
            );

            st.registry()
                .set_state("t2", stackade_protocol::api::SessionState::Ended);
            assert_eq!(bar().await.status(), StatusCode::OK, "{harness}: the bar, free");
            let opened = start_of(&st, "Open in system terminal").await;
            assert_eq!(opened, None, "{harness}");
        }
    }

    /// #662: while one start of a conversation is on its way (History's Resume in a new tab here), no click of its old tab
    /// starts it. A start that failed lets it go, and so does a console once it is open.
    #[tokio::test]
    async fn no_click_of_a_tab_starts_a_conversation_that_is_starting() {
        for harness in ["claude", "codex", "antigravity"] {
            for start in STARTS {
                let case = format!("{harness}: {start}");
                let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
                let st = holds_a_conversation(home.path(), work.path(), harness);
                let claim = st.claim_conversation(harness, HELD_ID).expect("nothing starts it");
                let refused = start_of(&st, start).await;
                assert_eq!(refused.as_deref(), Some("It is already starting."), "{case}");
                let row = st.registry().row("t1").unwrap();
                assert_eq!(row.state, stackade_protocol::api::SessionState::Ended, "{case}");
                drop(claim);

                let answer = start_of(&st, start).await;
                let fails = start != "Open in system terminal";
                assert_eq!(answer.is_some(), fails, "{case}: {answer:?}");
                assert_ne!(answer.as_deref(), Some("It is already starting."), "{case}");
                assert!(st.claim_conversation(harness, HELD_ID).is_some(), "{case}: let go");
                assert!(st.registry().snapshot().conversations.is_empty(), "{case}");
            }
        }
    }

    /// What `open` answers for a Claude tab of a WSL profile that runs `command`, whose directory is `cwd` (empty: the
    /// profile's Folder, `folder`), where `default_now` says which distro a bare `wsl.exe` starts. The console only counts:
    /// `(answer, opened)`. Nothing here reads `cwd`, runs `command` or asks WSL.
    async fn opened_in_wsl(
        command: &[&str],
        cwd: &str,
        folder: Option<&str>,
        default_now: fn() -> Option<String>,
    ) -> ((StatusCode, String), bool) {
        opened_as_guessed(command, cwd, folder, default_now, false).await
    }

    /// `opened_in_wsl`, where `guessed` is the plan's.
    async fn opened_as_guessed(
        command: &[&str],
        cwd: &str,
        folder: Option<&str>,
        default_now: fn() -> Option<String>,
        guessed: bool,
    ) -> ((StatusCode, String), bool) {
        static CONSOLES: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
        let home = tempfile::tempdir().unwrap();
        let mut wsl = profile("wsl", ShellFamily::Wsl, command);
        wsl.cwd = folder.map(str::to_string);
        // Names this call's console: the opener is a plain function, and tests run beside each other.
        wsl.env
            .push(("STACKADE_TEST_HOME".into(), home.path().display().to_string()));
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), vec![wsl])
            .with_agent_check(|_| true)
            .with_tab_path(|| Some("/zz-stackade-tab-path".into()))
            .with_default_distro_now(default_now)
            .with_console(|_, env, _, _| {
                let named = env.iter().find(|(name, _)| name == "STACKADE_TEST_HOME").unwrap();
                CONSOLES.lock().unwrap().push(PathBuf::from(&named.1));
                Ok(Box::new(|| false))
            });
        let plan = Plan {
            agent: "claude".into(),
            cwd: cwd.into(),
            launch_dir: false,
            guessed,
            whose: Whose::Tab,
            mode: None,
            profile_id: Some("wsl".into()),
            resume: Resume::Session("abc-1".into()),
            held_as: "claude".into(),
            program: None,
            note: None,
        };
        let answer = refusal_of(open(&st, plan).await).await;
        let opened = CONSOLES.lock().unwrap().iter().any(|at| at == home.path());
        (answer, opened)
    }

    fn not_in_default(share: &str) -> (StatusCode, String) {
        let sentence = format!(
            "Its directory is in the WSL distro {share} and its profile names no distro, so Open in system terminal \
             doesn't open it."
        );
        (StatusCode::CONFLICT, sentence)
    }

    /// What "Open in system terminal" says of a tab's directory whose distro is a guess (#567).
    const GUESS_NOT_OPENED: &str = "StackADE can't tell which WSL distro this tab's directory is in, so Open in system \
                                    terminal doesn't open it.";

    /// #547: a Linux directory the tab reported, with no conversation recorded, is the distro's its last process started in,
    /// not the default's that StackADE remembers, on whose share `resume_plan::pick` would look for it. So with the default
    /// back at that one, "Open in system terminal" opens nothing. A start that failed changes no directory.
    #[cfg(windows)]
    #[test]
    fn a_linux_directory_is_the_one_of_the_distro_its_tab_ran_in() {
        const A: &str = "NoSuchDistro547a";
        const B: &str = "NoSuchDistro547b";
        let opens = |started_in: &str, guessed: bool, dir: &str| {
            let home = tempfile::tempdir().unwrap();
            let bare = profile("wsl", ShellFamily::Wsl, &["wsl.exe"]);
            let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), vec![bare])
                .with_tab_path(|| None)
                .with_default_distro(|| Some(A.into()))
                .with_default_distro_now(|| Some(A.into()));
            let relaunch = crate::registry::Relaunch {
                elevated: false,
                profile_id: "wsl".into(),
                agent: Some("claude".into()),
                cwd: r"C:\".into(),
                mode: None,
                name: "Claude Code".into(),
                preset: None,
            };
            let generation = st.registry().reserve("t1", relaunch);
            st.tab_distros().starting("t1", generation, Some(started_in.into()));
            st.tab_distros().started("t1", generation, Some(started_in.into()));
            st.registry().process_started("t1", generation);
            let failed = WslStart {
                st: st.clone(),
                tab: "t1".into(),
                generation: generation + 1,
                argv: vec!["wsl.exe".into()],
                env: Vec::new(),
            };
            assert!(failed.run(|| Err::<(), _>(anyhow::anyhow!("no process"))).is_err());
            if guessed {
                st.tab_distros().guess(&ConversationKey::by_id("claude", "s1"), A);
            }
            let mut info = st.registry().row("t1").unwrap();
            info.harness = Some("claude".into());
            info.current_dir = Some(dir.into());
            if !is_linux(dir) {
                info.cwd = dir.into();
            }
            unread_in_another_distro(&st, &info, NOT_OPENED)
        };
        let refused = opens(B, false, "/home/u");
        assert_eq!(refused.as_deref(), Some(not_in_default(B).1.as_str()));
        assert_eq!(opens(A, false, "/home/u"), None);
        // Every distro has the PC's drives, so the folder is the same one from any of them.
        assert_eq!(opens(B, false, "/mnt/c/work"), None);
        // A conversation's guess says nothing of the tab's own directory: it was launched here, or runs in a known distro.
        for dir in [r"\\wsl.localhost\NoSuchDistro547a\home\u", "/home/u"] {
            assert_eq!(opens(A, true, dir), None, "{dir}");
        }
    }

    /// #553: a Linux directory the tab reported, with no conversation recorded, in a distro StackADE can't tell is refused as
    /// a guess before anything reads it: the tab's process started in one it can't tell, or no process of the tab started
    /// since StackADE did and its profile names none. One on a drive, or of a profile that names its distro, goes on.
    #[cfg(windows)]
    #[test]
    fn a_linux_directory_of_a_distro_that_cant_be_told_opens_nothing() {
        const A: &str = "NoSuchDistro553a";
        let refusal = |command: &[&str], started: bool, dir: &str| {
            let home = tempfile::tempdir().unwrap();
            let st = AppState::new(
                "t".into(),
                1,
                Vec::new(),
                home.path().to_path_buf(),
                vec![profile("wsl", ShellFamily::Wsl, command)],
            )
            .with_tab_path(|| None)
            .with_default_distro(|| Some(A.into()))
            .with_default_distro_now(|| Some(A.into()));
            let relaunch = crate::registry::Relaunch {
                elevated: false,
                profile_id: "wsl".into(),
                agent: Some("claude".into()),
                cwd: r"C:\".into(),
                mode: None,
                name: "Claude Code".into(),
                preset: None,
            };
            let generation = st.registry().reserve("t1", relaunch);
            if started {
                st.tab_distros().starting("t1", generation, None);
                st.tab_distros().started("t1", generation, None);
                st.registry().process_started("t1", generation);
            }
            let mut info = st.registry().row("t1").unwrap();
            info.harness = Some("claude".into());
            info.current_dir = Some(dir.into());
            unread_in_another_distro(&st, &info, NOT_OPENED)
        };
        for started in [true, false] {
            assert_eq!(
                refusal(&["wsl.exe"], started, "/home/u").as_deref(),
                Some(GUESS_NOT_OPENED),
                "started: {started}"
            );
            assert_eq!(
                refusal(&["wsl.exe"], started, "/mnt/c/work"),
                None,
                "started: {started}"
            );
        }
        assert_eq!(refusal(&["wsl.exe", "-d", A], false, "/home/u"), None);
    }

    /// #546: the directory the console would start in decides, once a Linux one a tab reported is mapped to its distro's
    /// share and an empty one is the profile's Folder, and in every spelling of the share Windows opens.
    #[tokio::test]
    async fn open_starts_no_console_in_another_distros_share() {
        for dir in [
            r"\\wsl.localhost\NoSuchDistro6k\home\u",
            r"\\wsl.localhost\\NoSuchDistro6k\home\u",
            r"\\wsl.localhost\NoSuchDistro6k\home\.\u",
            r"\\?\UNC\wsl.localhost\NoSuchDistro6k\home\u",
            r"//?/unc/WSL$/NoSuchDistro6k/home/u",
            r"\\.\UNC\wsl.localhost\NoSuchDistro6k\home\u",
            r"\??\UNC\wsl.localhost\NoSuchDistro6k\home\u",
        ] {
            for (cwd, folder) in [(dir, None), ("", Some(dir))] {
                for default_now in [(|| None) as fn() -> Option<String>, || Some("NoSuchDistro7k".into())] {
                    let answer = opened_in_wsl(&["wsl.exe"], cwd, folder, default_now).await;
                    assert_eq!(answer, (not_in_default("NoSuchDistro6k"), false), "{cwd:?} {folder:?}");
                }
            }
        }
    }

    /// #547: a directory a conversation recorded under a guess, or a Linux one the tab reported while its process's distro
    /// can't be told, is a guess, and the recorded one is refused before it is read, whatever shell the tab's profile starts
    /// by now. The share the tab was launched on is none, so it opens as before.
    #[cfg(windows)]
    #[test]
    fn a_guess_is_what_a_report_said_never_where_the_tab_was_launched() {
        const A: &str = "NoSuchDistro547a";
        let home = tempfile::tempdir().unwrap();
        let bare = profile("wsl", ShellFamily::Wsl, &["wsl.exe"]);
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), vec![bare])
            .with_tab_path(|| None)
            .with_default_distro(|| Some(A.into()))
            .with_default_distro_now(|| Some(A.into()));
        let relaunch = crate::registry::Relaunch {
            elevated: false,
            profile_id: "wsl".into(),
            agent: Some("claude".into()),
            cwd: r"\\wsl.localhost\NoSuchDistro547a\home\u".into(),
            mode: None,
            name: "Claude Code".into(),
            preset: None,
        };
        let generation = st.registry().reserve("t1", relaunch);
        let mut info = st.registry().row("t1").unwrap();
        info.harness = Some("claude".into());
        info.current_dir = None;
        st.tab_distros().starting("t1", generation, None);
        st.tab_distros().started("t1", generation, Some(A.into()));
        st.registry().process_started("t1", generation);
        assert!(!guessed_folder(&st, &info, "claude"), "launched there");
        assert_eq!(unread_in_another_distro(&st, &info, NOT_OPENED), None);
        info.current_dir = Some("/home/u".into());
        assert!(guessed_folder(&st, &info, "claude"), "a Linux one the tab reported");
        let body = serde_json::json!({
            "hook_event_name": "SessionStart", "session_id": "s1", "transcript_path": "/mnt/c/none/s1.jsonl",
            "cwd": "/home/u",
        });
        // As a report of that process is recorded (`hook::distro_of_call`).
        st.tab_distros().guess(&ConversationKey::by_id("claude", "s1"), A);
        st.history().note_event("claude", "t1", &body, 1, Some(A));
        assert!(guessed_folder(&st, &info, "claude"), "a conversation's");
        for (family, command) in [
            (ShellFamily::Wsl, &["wsl.exe"][..]),
            (ShellFamily::Wsl, &["wsl.exe", "-d", A]),
            (ShellFamily::PowerShell, &["pwsh.exe"]),
        ] {
            st.0.profiles.lock().unwrap().profiles[0] = profile("wsl", family, command);
            let refused = unread_in_another_distro(&st, &info, NOT_OPENED);
            assert_eq!(refused.as_deref(), Some(GUESS_NOT_OPENED), "{command:?}");
        }
    }

    /// #547: a directory whose distro is only a guess opens no console, though the guess is the default distro or the one the
    /// profile names. One on a drive is the same from any distro, so it opens.
    #[tokio::test]
    async fn open_starts_no_console_in_a_guessed_distros_share() {
        let share = r"\\wsl.localhost\NoSuchDistro6k\home\u";
        let default = || Some("NoSuchDistro6k".to_string());
        for command in [&["wsl.exe"][..], &["wsl.exe", "-d", "NoSuchDistro6k"]] {
            let answer = opened_as_guessed(command, share, None, default, true).await;
            let refused = (StatusCode::CONFLICT, GUESS_NOT_OPENED.to_string());
            assert_eq!(answer, (refused, false), "{command:?}");
            let answer = opened_as_guessed(command, r"C:\", None, default, true).await;
            assert_eq!(answer, ((StatusCode::NO_CONTENT, String::new()), true), "{command:?}");
        }
    }

    /// What "Open in system terminal" says of a directory in the distro `share` where the profile names `named` (#551).
    fn named_another(share: &str, named: &str) -> String {
        format!(
            "Its directory is in the WSL distro {share} and its profile names {named}, so Open in system terminal doesn't \
             open it."
        )
    }

    /// #551: a profile that names its distro starts that one, so it opens no console in another's share, though that other
    /// one is the default. A profile's Folder is judged as a reported directory is.
    #[tokio::test]
    async fn open_starts_no_console_of_a_named_distro_in_anothers_share() {
        let share = r"\\wsl.localhost\NoSuchDistro6k\home\u";
        for (cwd, folder) in [(share, None), ("", Some(share))] {
            for default_now in [(|| None) as fn() -> Option<String>, || Some("NoSuchDistro6k".into())] {
                let answer = opened_in_wsl(&["wsl.exe", "-d", "NoSuchDistro7k"], cwd, folder, default_now).await;
                let refused = named_another("NoSuchDistro6k", "NoSuchDistro7k");
                assert_eq!(answer, ((StatusCode::CONFLICT, refused), false), "{cwd:?} {folder:?}");
            }
        }
    }

    /// #546: a directory in the default distro opens as before, as does one on a drive, and one in the distro its profile
    /// names.
    #[tokio::test]
    async fn open_starts_the_console_of_the_default_distro_and_of_a_named_one() {
        let share = r"\\wsl.localhost\NoSuchDistro6k\home\u";
        let default = || Some("nosuchdistro6k".to_string());
        for (command, cwd, default_now) in [
            (&["wsl.exe"][..], share, default as fn() -> Option<String>),
            (&["wsl.exe"], r"C:\", || None),
            // A folder of that name on another server, or on a drive, is no distro's share.
            (&["wsl.exe"], r"\\nohost.invalid\share\wsl$\proj", || None),
            (&["wsl.exe"], r"\\?\C:\wsl.localhost\proj", || None),
            (&["wsl.exe", "-d", "NoSuchDistro6k"], share, || None),
            (&["wsl.exe", "-d", "nosuchdistro6k"], share, || {
                Some("NoSuchDistro7k".into())
            }),
            (&["wsl.exe", "-d", "NoSuchDistro7k"], r"C:\", || None),
        ] {
            let answer = opened_in_wsl(command, cwd, None, default_now).await;
            assert_eq!(
                answer,
                ((StatusCode::NO_CONTENT, String::new()), true),
                "{command:?} {cwd}"
            );
        }
    }

    /// #546: the check made before a stopped tab's directory is read speaks only for a harness Resume would start in another
    /// distro. A tab in the default distro goes on to the checks it had, and one with no harness to bring back (its shell
    /// ran one that recorded no conversation, none runs, or a recognised one) keeps its sentence. `(launched as, harness that ran, default distro, refused)`; no conversation is recorded.
    #[test]
    fn the_check_before_the_directory_is_read_speaks_only_for_a_harness_in_another_distro() {
        use stackade_protocol::api::{LayoutDoc, SavedTab};
        for (agent, harness, default_now, refused) in [
            (
                Some("claude"),
                Some("claude"),
                (|| Some("NoSuchDistro7k".into())) as fn() -> Option<String>,
                true,
            ),
            (Some("claude"), Some("claude"), || Some("NoSuchDistro6k".into()), false),
            (None, Some("claude"), || None, false),
            (Some("claude"), None, || None, false),
            (Some("aider"), Some("aider"), || None, false),
        ] {
            let home = tempfile::tempdir().unwrap();
            let tab = SavedTab {
                tab_id: "t1".into(),
                name: "tab".into(),
                agent: agent.map(str::to_string),
                profile_id: "wsl".into(),
                cwd: r"\\wsl.localhost\NoSuchDistro6k\home\u".into(),
                current_dir: None,
                mode: None,
                muted: false,
                elevated: false,
                preset: None,
                harness: Some(harness.map(str::to_string)),
                named: None,
                terminal_background: None,
            };
            let layout = LayoutDoc {
                tabs: vec![tab],
                ..Default::default()
            };
            crate::layout::save(home.path(), &layout).unwrap();
            let wsl = profile("wsl", ShellFamily::Wsl, &["wsl.exe"]);
            let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), vec![wsl])
                .with_tab_path(|| Some("/zz-stackade-tab-path".into()))
                .with_default_distro_now(default_now);
            let info = st.registry().row("t1").unwrap();
            let said = unread_in_another_distro(&st, &info, NOT_OPENED);
            let expected = refused.then(|| not_in_default("NoSuchDistro6k").1);
            assert_eq!(said, expected, "{agent:?} {harness:?}");
        }
    }

    /// A directory on the share of a distro no PC has. A read of it finds nothing there, which the answer would then say.
    #[cfg(windows)]
    const IN_6K: &str = r"\\wsl.localhost\NoSuchDistro6k\home\u";

    /// A state with the stopped tab `t1` of a WSL profile that runs `command`, launched as `agent` in `cwd`, where `harness`
    /// ran, and last in `current`. The default distro is NoSuchDistro7k, and a console only says it opened.
    #[cfg(windows)]
    fn stopped_in_wsl(
        home: &std::path::Path,
        command: &[&str],
        (agent, harness): (Option<&str>, &str),
        cwd: &str,
        current: Option<&str>,
    ) -> AppState {
        use stackade_protocol::api::{LayoutDoc, SavedTab};
        let tab = SavedTab {
            tab_id: "t1".into(),
            name: "tab".into(),
            agent: agent.map(str::to_string),
            profile_id: "wsl".into(),
            cwd: cwd.into(),
            current_dir: current.map(str::to_string),
            mode: None,
            muted: false,
            elevated: false,
            preset: None,
            harness: Some(Some(harness.into())),
            named: None,
            terminal_background: None,
        };
        let layout = LayoutDoc {
            tabs: vec![tab],
            ..Default::default()
        };
        crate::layout::save(home, &layout).unwrap();
        let wsl = profile("wsl", ShellFamily::Wsl, command);
        AppState::new("t".into(), 1, Vec::new(), home.to_path_buf(), vec![wsl])
            .with_agent_check(|_| true)
            .with_tab_path(|| Some("/zz-stackade-tab-path".into()))
            .with_default_distro_now(|| Some("NoSuchDistro7k".into()))
            .with_console(|_, _, _, _| Ok(Box::new(|| false)))
    }

    /// Records the conversation `abc-1` of Claude Code for the tab `t1`, in the directory `cwd`, with its transcript in
    /// `work`.
    #[cfg(windows)]
    fn converses(st: &AppState, work: &std::path::Path, cwd: &str) {
        let transcript = work.join("abc-1.jsonl");
        std::fs::write(&transcript, "{}\n").unwrap();
        let body = serde_json::json!({
            "hook_event_name": "SessionStart", "session_id": "abc-1", "transcript_path": transcript.to_string_lossy(),
            "cwd": cwd,
        });
        st.history().note_event("claude", "t1", &body, 1, None);
        assert_eq!(st.history().latest_for_tab("t1").unwrap().cwd, cwd);
    }

    /// #551: when the conversation's directory is gone, "Open in system terminal" says so without reading the directory the
    /// tab was launched in, when that is on the share of a distro the profile doesn't start: nothing opens there, and the read
    /// would start that distro. The conversation's directory opens while it exists, wherever the tab was launched.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_launch_directory_in_another_distro_is_never_read_to_open_the_recorded_one() {
        for command in [&["wsl.exe"][..], &["wsl.exe", "-d", "NoSuchDistro7k"]] {
            let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let st = stopped_in_wsl(home.path(), command, (Some("claude"), "claude"), IN_6K, None);
            let gone = work.path().join("proj");
            std::fs::create_dir(&gone).unwrap();
            converses(&st, work.path(), gone.to_str().unwrap());
            let open = || tab_open_outside(State(st.clone()), Path("t1".into()));
            assert_eq!(open().await.status(), StatusCode::NO_CONTENT, "{command:?}");

            std::fs::remove_dir(&gone).unwrap();
            let sentence = format!("Its directory no longer exists: {}", gone.display());
            assert_eq!(
                refusal_of(open().await).await,
                (StatusCode::CONFLICT, sentence),
                "{command:?}"
            );
            // What a click finds of a share it reads is kept for the tab's next bar.
            assert!(st.registry().click_found("t1", IN_6K).is_none(), "{command:?}");
        }
    }

    /// #551: so it does for a tab of another shell launched on a distro's share. One whose directory is that very one opens
    /// there, so it is read.
    #[cfg(windows)]
    #[tokio::test]
    async fn another_shells_launch_directory_on_a_share_is_read_only_to_open_it() {
        for family in [ShellFamily::PowerShell, ShellFamily::Cmd, ShellFamily::Posix] {
            for elsewhere in [true, false] {
                let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
                let st = stopped_in_wsl(home.path(), &["wsl.exe"], (Some("claude"), "claude"), IN_6K, None)
                    .with_agent_path(|command| Some(PathBuf::from(command)));
                st.0.profiles.lock().unwrap().profiles[0] = profile("wsl", family, &["stackade-no-such-shell-551.exe"]);
                let gone = work.path().join("proj").to_string_lossy().into_owned();
                if elsewhere {
                    converses(&st, work.path(), &gone);
                }
                let answer = refusal_of(tab_open_outside(State(st.clone()), Path("t1".into())).await).await;
                let gone = if elsewhere { gone.as_str() } else { IN_6K };
                let sentence = format!("Its directory no longer exists: {gone}");
                assert_eq!(answer, (StatusCode::CONFLICT, sentence), "{family:?}");
                let read = st.registry().click_found("t1", IN_6K).is_some();
                assert_eq!(read, !elsewhere, "{family:?}");
            }
        }
    }

    /// #677: the launch directory on a distro's share, reported with the other separator and a trailing one, is still the
    /// tab's own, so "Open in system terminal" opens it: here it reads it, and finds it gone.
    #[cfg(windows)]
    #[test]
    fn a_launch_directory_on_a_share_in_another_spelling_is_read_to_open_it() {
        let home = tempfile::tempdir().unwrap();
        let reported = IN_6K.replace('\\', "/") + "/";
        let launched = (Some("claude"), "claude");
        let st = stopped_in_wsl(home.path(), &["wsl.exe"], launched, IN_6K, Some(&reported))
            .with_agent_path(|command| Some(PathBuf::from(command)));
        let shell = profile("wsl", ShellFamily::PowerShell, &["stackade-no-such-shell-677.exe"]);
        st.0.profiles.lock().unwrap().profiles[0] = shell;
        let answer =
            with_no_distros(async { refusal_of(tab_open_outside(State(st.clone()), Path("t1".into())).await).await });
        let sentence = format!("Its directory no longer exists: {reported}");
        assert_eq!(answer, (StatusCode::CONFLICT, sentence));
        assert!(st.registry().click_found("t1", IN_6K).is_some());
    }

    /// #677: the share a tab was launched on is no guess in any spelling of it: no Resume put the tab there.
    #[cfg(windows)]
    #[test]
    fn a_launch_directory_on_a_share_in_another_spelling_is_no_guess() {
        let home = tempfile::tempdir().unwrap();
        let st = stopped_in_wsl(home.path(), &["wsl.exe"], (None, "claude"), IN_6K, None);
        st.tab_distros().starting("t1", 1, None);
        st.tab_distros().started("t1", 1, None);
        st.tab_distros()
            .guess(&ConversationKey::by_id("claude", "other"), "NoSuchDistro6k");
        let mut info = st.registry().row("t1").unwrap();
        info.current_dir = Some(IN_6K.replace('\\', "/") + "/");
        assert_eq!(guessed_start(&st, &info), None);
        info.current_dir = Some(IN_6K.to_string() + r"\proj");
        assert_eq!(guessed_start(&st, &info).as_deref(), Some("NoSuchDistro6k"));
    }

    /// #677: the line copied for a WSL tab launched in `App` whose conversation was in `app` goes to `app`.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_linux_directory_that_differs_from_the_launch_one_in_case_is_the_one_copied() {
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let command = ["wsl.exe", "-d", "NoSuchDistro7k"];
        let launched = (Some("claude"), "claude");
        let st = stopped_in_wsl(home.path(), &command, launched, "/home/u/App", None);
        converses(&st, work.path(), "/home/u/app");
        let info = st.registry().row("t1").unwrap();
        let copied = tab_plan(&st, &info, Purpose::Copy, COMMAND_ASKS).and_then(|plan| command_of(&st, &plan));
        let line = "cd '/home/u/app' && claude --resume abc-1";
        assert_eq!(copied.map(|copied| copied.command), Ok(line.to_string()));
    }

    /// #677: "Open in system terminal" opens such a tab in `app` too, the directory its Resume bar shows. Here it is on a
    /// drive, so no distro is asked for it.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_linux_directory_that_differs_from_the_launch_one_in_case_is_the_one_opened() {
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let dir = work.path().join("app");
        std::fs::create_dir(&dir).unwrap();
        let linux = crate::wsl::to_linux("", &dir).unwrap();
        let launch = linux.strip_suffix("app").unwrap().to_string() + "App";
        let command = ["wsl.exe", "-d", "NoSuchDistro7k"];
        let launched = (Some("claude"), "claude");
        let st = stopped_in_wsl(home.path(), &command, launched, &launch, Some(&linux));
        let info = st.registry().row("t1").unwrap();
        let opened = open_plan(&st, &info, Ask::Distro).map(|plan| plan.cwd);
        assert_eq!(opened, Ok(dir.to_string_lossy().into_owned()));
    }

    /// #551: a default distro that changes while StackADE checks is a refusal, never a console in another directory, and
    /// nothing is read: here the tab's directory, the one it was launched in, is the default's at the first look and another's
    /// from then on.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_default_that_changes_between_the_checks_opens_nothing() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static READS: AtomicUsize = AtomicUsize::new(0);
        // A restored tab stands where it was launched; one that never said where it stands has no current directory.
        for current in [Some(IN_6K), None] {
            READS.store(0, Ordering::SeqCst);
            let home = tempfile::tempdir().unwrap();
            let st = stopped_in_wsl(home.path(), &["wsl.exe"], (Some("claude"), "claude"), IN_6K, None)
                .with_default_distro_now(|| {
                    let first = READS.fetch_add(1, Ordering::SeqCst) == 0;
                    Some(if first { "NoSuchDistro6k" } else { "NoSuchDistro7k" }.into())
                });
            let mut info = st.registry().row("t1").unwrap();
            info.current_dir = current.map(str::to_string);
            let asker = st.clone();
            let plan = tokio::task::spawn_blocking(move || open_plan(&asker, &info, Ask::Distro))
                .await
                .unwrap();
            let refused = not_in_default("NoSuchDistro6k").1;
            assert_eq!(plan.map(|plan| plan.cwd), Err(refused), "{current:?}");
            assert!(st.registry().click_found("t1", IN_6K).is_none(), "{current:?}");
        }
    }

    /// #551: an own agent with no resume command is refused with that sentence before its directory is read, in a distro the
    /// profile doesn't start and in the one it names.
    #[cfg(windows)]
    #[tokio::test]
    async fn an_own_agent_with_no_resume_command_reads_no_directory_in_a_distro() {
        let home = tempfile::tempdir().unwrap();
        let own = serde_json::json!({
            "id": "no-resume", "name": "No Resume", "cli": "No Resume", "mark": "generic", "commands": ["no-resume"],
            "prompt": {"style": "none"}, "continue": null, "modes": {"manual": []},
        });
        let agents = serde_json::json!({"version": 1, "agents": [own]});
        std::fs::write(home.path().join("agents.json"), agents.to_string()).unwrap();
        for command in [&["wsl.exe"][..], &["wsl.exe", "-d", "NoSuchDistro6k"]] {
            let st = stopped_in_wsl(home.path(), command, (Some("no-resume"), "no-resume"), IN_6K, None);
            let answer = refusal_of(tab_open_outside(State(st.clone()), Path("t1".into())).await).await;
            assert_eq!(
                answer,
                (StatusCode::CONFLICT, "No Resume has no resume command.".into()),
                "{command:?}"
            );
            assert!(st.registry().click_found("t1", IN_6K).is_none(), "{command:?}");
        }
    }

    /// #551: a harness a shell tab ran, whose conversation was recorded with no directory, is opened in the tab's current one,
    /// which is judged before it is read too.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_shell_tabs_conversation_with_no_directory_opens_nothing_in_another_distro() {
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let st = stopped_in_wsl(home.path(), &["wsl.exe"], (None, "claude"), r"C:\", Some(IN_6K));
        converses(&st, work.path(), "");
        let answer = refusal_of(tab_open_outside(State(st.clone()), Path("t1".into())).await).await;
        assert_eq!(answer, not_in_default("NoSuchDistro6k"));
    }

    // ---- Resume and Restart of a tab whose directory is in another distro (#552) ----

    /// What Resume says of a directory in the distro `share` where the profile names `named` ("no distro").
    fn not_resumed(share: &str, named: &str) -> String {
        format!("Its directory is in the WSL distro {share} and its profile names {named}, so Resume doesn't open it.")
    }

    /// Runs `ask` where WSL lists no distro, so a check that got past a refusal asks no `wsl.exe` and reads no share.
    fn with_no_distros<T>(ask: impl std::future::Future<Output = T>) -> T {
        let run = || tokio::runtime::Runtime::new().unwrap().block_on(ask);
        super::super::files::fake_wsl::with(|_| None, run)
    }

    /// Why Resume starts nothing in the stopped tab `t1`, None where it does, at every place that says it: its bar, the
    /// bar's command, the bar's "Check again" and the click.
    #[cfg(windows)]
    async fn resume_refusals(st: &AppState) -> Vec<(&'static str, Option<String>)> {
        use super::super::{resume_plan, sessions};
        let tab = || Path("t1".to_string());
        let refused = |answer: (StatusCode, String)| (answer.0 != StatusCode::OK).then_some(answer.1);
        let query = Query(CommandQuery {
            purpose: Some(CommandPurpose::Resume),
            mode: None,
        });
        let req = sessions::ResumeRequest {
            cols: 80,
            rows: 24,
            shown: None,
            terminal_background: None,
        };
        let bar = resume_plan::resume_plan(State(st.clone()), tab()).await;
        let command = tab_resume_command(State(st.clone()), tab(), query).await;
        let recheck = resume_plan::recheck(State(st.clone()), tab()).await;
        vec![
            ("bar", refused(refusal_of(bar).await)),
            ("command", refused(refusal_of(command).await)),
            ("recheck", refused(refusal_of(recheck).await)),
            (
                "click",
                sessions::resume_as(st, "t1".into(), req, false)
                    .await
                    .err()
                    .map(|refusal| refusal.into_text()),
            ),
        ]
    }

    /// Every place of `resume_refusals`, each refused with `sentence`.
    #[cfg(windows)]
    fn refused_everywhere(sentence: &str) -> Vec<(&'static str, Option<String>)> {
        ["bar", "command", "recheck", "click"]
            .map(|place| (place, Some(sentence.to_string())))
            .to_vec()
    }

    /// #552: Resume starts nothing for a stopped tab whose directory is on the share of a distro its profile doesn't start,
    /// and its bar and its click say why: a harness with no conversation recorded, in the directory the tab was launched in,
    /// one with a conversation, in the conversation's, and a shell, in its last one. Nothing on the share is read, which
    /// would start that distro.
    #[cfg(windows)]
    #[test]
    fn resume_starts_nothing_in_another_distro() {
        let mut wrong = Vec::new();
        for (command, named) in [
            (&["wsl.exe"][..], "no distro"),
            (&["wsl.exe", "-d", "NoSuchDistro7k"], "NoSuchDistro7k"),
        ] {
            for (case, launched, cwd, current, recorded) in [
                ("launched there", Some("claude"), IN_6K, None, false),
                ("its conversation there", Some("claude"), r"C:\", None, true),
                ("its shell there", None, r"C:\", Some(IN_6K), false),
            ] {
                let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
                let st = stopped_in_wsl(home.path(), command, (launched, "claude"), cwd, current);
                if recorded {
                    converses(&st, work.path(), IN_6K);
                }
                let given = with_no_distros(resume_refusals(&st));
                let found = st.registry().click_found("t1", IN_6K);
                if given != refused_everywhere(&not_resumed("NoSuchDistro6k", named)) || found.is_some() {
                    wrong.push((command, case, given, found));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// #552: a directory in the distro the profile starts is offered on the bar as before, whether the profile names that
    /// distro or none and it is the default, and so is one on a drive. With no default known, one on a share is refused.
    #[cfg(windows)]
    #[tokio::test]
    async fn resume_goes_on_in_the_distro_its_profile_starts() {
        use super::super::resume_plan::plan_blocking;
        let refused = || Err(not_resumed("NoSuchDistro6k", "no distro"));
        let default = || Some("nosuchdistro6k".to_string());
        let other = || Some("NoSuchDistro7k".to_string());
        for (command, dir, default_now, goes) in [
            (
                &["wsl.exe"][..],
                IN_6K,
                default as fn() -> Option<String>,
                Ok(IN_6K.to_string()),
            ),
            (&["wsl.exe"], IN_6K, || None, refused()),
            (&["wsl.exe"], r"C:\", || None, Ok(r"C:\".to_string())),
            (
                &["wsl.exe", "-d", "nosuchdistro6k"],
                IN_6K,
                other,
                Ok(IN_6K.to_string()),
            ),
        ] {
            for (launched, recorded) in [(Some("claude"), true), (Some("claude"), false), (None, false)] {
                let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
                let st = stopped_in_wsl(home.path(), command, (launched, "claude"), r"C:\", Some(dir))
                    .with_default_distro_now(default_now);
                if recorded {
                    converses(&st, work.path(), dir);
                }
                let info = st.registry().row("t1").unwrap();
                let plan = plan_blocking(&st, &info, Ask::IfRunning).await;
                let offered = plan.map(|plan| {
                    assert_eq!(plan.agent(), launched, "{command:?} {dir}");
                    assert_eq!(plan.note, None, "{command:?} {dir}");
                    plan.dir.unwrap().1
                });
                assert_eq!(offered, goes, "{command:?} {dir} {launched:?} {recorded}");
            }
        }
    }

    /// #552: where the recorded directory can't be used and the shell would start where the tab was launched, one in another
    /// distro is refused and left unread, and the sentence says both. The recorded one is resumed while it exists.
    #[cfg(windows)]
    #[test]
    fn resume_starts_no_shell_where_the_tab_was_launched_in_another_distro() {
        use super::super::resume_plan::plan_blocking;
        for launched in [Some("claude"), None] {
            let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let gone = work.path().join("proj");
            std::fs::create_dir(&gone).unwrap();
            let text = gone.to_str().unwrap().to_string();
            let st = stopped_in_wsl(home.path(), &["wsl.exe"], (launched, "claude"), IN_6K, Some(&text));
            if launched.is_some() {
                converses(&st, work.path(), &text);
            }
            let info = st.registry().row("t1").unwrap();
            let there = with_no_distros(plan_blocking(&st, &info, Ask::Distro)).map(|plan| plan.dir.unwrap().1);
            assert_eq!(there, Ok(text.clone()), "{launched:?}");

            std::fs::remove_dir(&gone).unwrap();
            let click = with_no_distros(plan_blocking(&st, &info, Ask::Distro)).map(|_| ());
            // The bar reads no directory of a WSL tab: it says what the click found.
            let bar = with_no_distros(plan_blocking(&st, &info, Ask::IfRunning)).map(|_| ());
            let sentence = format!(
                "Its directory {text} no longer exists. The directory it started in is in the WSL distro NoSuchDistro6k and \
                 its profile names no distro, so Resume doesn't open it."
            );
            assert_eq!(click, Err(sentence.clone()), "{launched:?}");
            assert_eq!(bar, Err(sentence), "{launched:?}");
            assert!(st.registry().click_found("t1", IN_6K).is_none(), "{launched:?}");
        }
    }

    /// #552: the default distro becomes another one after the bar offered Resume in it: the click starts nothing and says why.
    #[cfg(windows)]
    #[test]
    fn a_default_that_changed_since_the_bar_resumes_nothing() {
        static NOW: std::sync::Mutex<&str> = std::sync::Mutex::new("NoSuchDistro6k");
        let home = tempfile::tempdir().unwrap();
        let st = stopped_in_wsl(home.path(), &["wsl.exe"], (Some("claude"), "claude"), IN_6K, None)
            .with_default_distro_now(|| Some(NOW.lock().unwrap().to_string()));
        with_no_distros(async {
            use super::super::{resume_plan, sessions};
            let bar = resume_plan::resume_plan(State(st.clone()), Path("t1".into())).await;
            assert_eq!(bar.status(), StatusCode::OK);
            let bytes = axum::body::to_bytes(bar.into_body(), usize::MAX).await.unwrap();
            *NOW.lock().unwrap() = "NoSuchDistro7k";
            let req = sessions::ResumeRequest {
                cols: 80,
                rows: 24,
                shown: Some(serde_json::from_slice(&bytes).unwrap()),
                terminal_background: None,
            };
            let click = sessions::resume_as(&st, "t1".into(), req, false).await;
            let refused = click.err().map(|refusal| refusal.into_text());
            assert_eq!(refused, Some(not_resumed("NoSuchDistro6k", "no distro")));
        });
        assert!(st.registry().click_found("t1", IN_6K).is_none());
    }

    /// #552: a default distro that changes while a click checks starts nothing and reads nothing, a harness or a shell: here
    /// the tab's directory, the one it was launched in, is the default's at the first look and another's from then on.
    #[cfg(windows)]
    #[test]
    fn a_default_that_changes_between_the_checks_resumes_nothing() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static READS: AtomicUsize = AtomicUsize::new(0);
        let mut wrong = Vec::new();
        for launched in [Some("claude"), None] {
            // A restored tab stands where it was launched; one that never said where it stands has no current directory.
            for current in [Some(IN_6K), None] {
                READS.store(0, Ordering::SeqCst);
                let home = tempfile::tempdir().unwrap();
                let st = stopped_in_wsl(home.path(), &["wsl.exe"], (launched, "claude"), IN_6K, None)
                    .with_default_distro_now(|| {
                        let first = READS.fetch_add(1, Ordering::SeqCst) == 0;
                        Some(if first { "NoSuchDistro6k" } else { "NoSuchDistro7k" }.into())
                    });
                let mut info = st.registry().row("t1").unwrap();
                info.current_dir = current.map(str::to_string);
                let ask = super::super::resume_plan::plan_blocking(&st, &info, Ask::Distro);
                let refused = with_no_distros(ask).map(|_| ());
                let read = st.registry().click_found("t1", IN_6K);
                if refused != Err(not_resumed("NoSuchDistro6k", "no distro")) || read.is_some() {
                    wrong.push((launched, current, refused, read));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// #552: a shell tab that a Resume started in a directory whose distro is only a guess stays there when it stops, and
    /// Resume opens nothing in it, though the guess is the default distro (#547).
    #[cfg(windows)]
    #[test]
    fn resume_opens_no_shell_in_a_guessed_directory() {
        let home = tempfile::tempdir().unwrap();
        let st = stopped_in_wsl(home.path(), &["wsl.exe"], (None, "claude"), r"C:\", Some(IN_6K))
            .with_default_distro_now(|| Some("NoSuchDistro6k".into()));
        st.tab_distros().starting("t1", 1, None);
        st.tab_distros().started("t1", 1, None);
        st.tab_distros()
            .guess(&ConversationKey::by_id("claude", "other"), "NoSuchDistro6k");
        let sentence = "StackADE can't tell which WSL distro this tab's directory is in, so Resume doesn't open it.";
        assert_eq!(with_no_distros(resume_refusals(&st)), refused_everywhere(sentence));
    }

    /// #552: a conversation's directory recorded under a guess (#547) is refused as one in another distro is, though the guess
    /// is the default distro or the one the profile names, and so is one a distro names (`/home/u`) while the tab's own
    /// distro is known. Where that can't be told either, Resume opens the shell where the tab started, as #553 has it.
    #[cfg(windows)]
    #[test]
    fn resume_brings_no_harness_back_to_a_guessed_directory() {
        for (command, dir, ran_in, refused) in [
            (&["wsl.exe"][..], IN_6K, None, true),
            (&["wsl.exe", "-d", "NoSuchDistro6k"], IN_6K, None, true),
            (&["wsl.exe"], "/home/u", Some("NoSuchDistro6k"), true),
            (&["wsl.exe"], "/home/u", None, false),
        ] {
            let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let launch = work.path().to_str().unwrap();
            let st = stopped_in_wsl(home.path(), command, (Some("claude"), "claude"), launch, None)
                .with_default_distro_now(|| Some("NoSuchDistro6k".into()));
            let generation = st.registry().generation("t1").unwrap();
            st.tab_distros().starting("t1", generation, ran_in.map(str::to_string));
            st.tab_distros().started("t1", generation, ran_in.map(str::to_string));
            st.registry().process_started("t1", generation);
            converses(&st, work.path(), dir);
            st.tab_distros()
                .guess(&ConversationKey::by_id("claude", "abc-1"), "NoSuchDistro6k");
            if refused {
                let sentence =
                    "StackADE can't tell which WSL distro this tab's directory is in, so Resume doesn't open it.";
                let given = with_no_distros(resume_refusals(&st));
                assert_eq!(given, refused_everywhere(sentence), "{command:?} {dir}");
            } else {
                let info = st.registry().row("t1").unwrap();
                let ask = super::super::resume_plan::plan_blocking(&st, &info, Ask::Distro);
                let plan = with_no_distros(ask).unwrap();
                assert_eq!(plan.agent(), None);
                assert_eq!(plan.dir.unwrap().1, launch);
                let note = "StackADE can't tell where /home/u is on this PC, so the shell opens where the tab started.";
                assert_eq!(plan.note.as_deref(), Some(note));
            }
        }
    }

    /// #552: a tab that StackADE started from a command of its own, on no profile, resumes as this PC's default shell, which
    /// is no WSL one: the default profile's distro says nothing of it.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_tab_of_no_profile_is_not_judged_by_the_default_ones_distro() {
        use super::super::resume_plan::plan_blocking;
        let home = tempfile::tempdir().unwrap();
        let st = stopped_in_wsl(home.path(), &["wsl.exe"], (None, "claude"), r"C:\", Some(IN_6K));
        let mut info = st.registry().row("t1").unwrap();
        info.profile_id = "custom".into();
        let plan = plan_blocking(&st, &info, Ask::IfRunning).await;
        assert_eq!(plan.map(|plan| plan.dir.unwrap().1), Ok(IN_6K.to_string()));
    }

    /// What Restart says of a tab launched in the distro `share` where the profile names `named` ("no distro").
    fn not_restarted(share: &str, named: &str) -> String {
        format!(
            "The directory it started in is in the WSL distro {share} and its profile names {named}, so Restart doesn't \
             open it."
        )
    }

    /// The Restart bar's command for the tab `t1`, or why there is none.
    #[cfg(windows)]
    async fn restart_command(st: &AppState) -> Result<String, String> {
        let query = Query(CommandQuery {
            purpose: Some(CommandPurpose::Restart),
            mode: Some(SessionMode::Manual),
        });
        let answer = tab_resume_command(State(st.clone()), Path("t1".into()), query).await;
        let ok = answer.status() == StatusCode::OK;
        let bytes = axum::body::to_bytes(answer.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let said = |key: &str| body[key].as_str().unwrap().to_string();
        if ok { Ok(said("command")) } else { Err(said("reason")) }
    }

    /// Why the Restart that the row menu or a change of mode starts is refused for the tab `t1`, None when it started.
    #[cfg(windows)]
    async fn restart_refusal(st: &AppState) -> Option<String> {
        let req = stackade_protocol::api::RestartRequest {
            mode: Some(SessionMode::Manual),
            cols: 80,
            rows: 24,
            terminal_background: None,
        };
        let click = crate::server::sessions::restart_as(st, "t1".into(), req, false).await;
        click.err().map(|refusal| refusal.into_text())
    }

    /// A state with the running tab `t1` of a WSL profile that runs `command`, launched as Claude Code in `cwd`. A program
    /// that waits stands in for its process.
    #[cfg(windows)]
    fn running_in_wsl(
        home: &std::path::Path,
        command: &[&str],
        cwd: &str,
        default_now: fn() -> Option<String>,
    ) -> AppState {
        let wsl = profile("wsl", ShellFamily::Wsl, command);
        let st = AppState::new("t".into(), 1, Vec::new(), home.to_path_buf(), vec![wsl])
            .with_agent_check(|_| true)
            .with_tab_path(|| Some("/zz-stackade-tab-path".into()))
            .with_default_distro_now(default_now);
        let relaunch = crate::registry::Relaunch {
            elevated: false,
            profile_id: "wsl".into(),
            agent: Some("claude".into()),
            cwd: cwd.into(),
            mode: None,
            name: "Claude Code".into(),
            preset: None,
        };
        let generation = st.registry().reserve("t1", relaunch);
        st.registry().process_started("t1", generation);
        let waits = crate::pty::SpawnSpec {
            argv: ["ping.exe", "-n", "60", "127.0.0.1"].map(String::from).to_vec(),
            cwd: None,
            env: vec![],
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
        st.insert_session(crate::pty::Session::spawn("t1".into(), waits).unwrap());
        st
    }

    /// #552: a Restart starts the tab again where it was launched. When that is on the share of a distro its profile doesn't
    /// start, or no default is known, it is refused, its bar's command and its click alike, and what runs in the tab runs on.
    #[cfg(windows)]
    #[tokio::test]
    async fn restart_starts_nothing_in_another_distro_and_ends_nothing() {
        let other = || Some("NoSuchDistro7k".to_string());
        for (command, default_now, named) in [
            (&["wsl.exe"][..], other as fn() -> Option<String>, "no distro"),
            (&["wsl.exe"], || None, "no distro"),
            (&["wsl.exe", "-d", "NoSuchDistro7k"], other, "NoSuchDistro7k"),
        ] {
            let home = tempfile::tempdir().unwrap();
            let st = running_in_wsl(home.path(), command, IN_6K, default_now);
            let before = st.registry().generation("t1");
            let bar = restart_command(&st).await;
            let click = restart_refusal(&st).await;
            let (after, running) = (
                st.registry().generation("t1"),
                st.registry().row("t1").unwrap().running(),
            );
            let session = st.remove_session("t1");
            if let Some(session) = &session {
                session.force_kill();
            }

            let sentence = not_restarted("NoSuchDistro6k", named);
            assert_eq!(bar, Err(sentence.clone()), "{command:?}");
            assert_eq!(click, Some(sentence), "{command:?}");
            assert_eq!((after, running), (before, true), "{command:?}");
            assert!(session.is_some(), "{command:?}");
            assert!(st.registry().click_found("t1", IN_6K).is_none(), "{command:?}");
        }
    }

    /// #552: a tab launched in the distro its profile starts, or on a drive, is restarted as before; once the default is
    /// another one than the bar's command was for, the click starts nothing.
    #[cfg(windows)]
    #[tokio::test]
    async fn restart_goes_on_in_the_distro_its_profile_starts_until_the_default_changes() {
        static NOW: std::sync::Mutex<&str> = std::sync::Mutex::new("nosuchdistro6k");
        let default = || Some(NOW.lock().unwrap().to_string());
        let command = "claude --continue --permission-mode manual".to_string();
        for (words, cwd, default_now) in [
            (&["wsl.exe"][..], IN_6K, default as fn() -> Option<String>),
            (&["wsl.exe"], r"C:\", || None),
            (&["wsl.exe", "-d", "NoSuchDistro6k"], IN_6K, || None),
        ] {
            let home = tempfile::tempdir().unwrap();
            let st = running_in_wsl(home.path(), words, cwd, default_now);
            let bar = restart_command(&st).await;
            st.remove_session("t1").unwrap().force_kill();
            assert_eq!(bar, Ok(command.clone()), "{words:?} {cwd}");
        }
        let home = tempfile::tempdir().unwrap();
        let st = running_in_wsl(home.path(), &["wsl.exe"], IN_6K, default);
        let bar = restart_command(&st).await;
        *NOW.lock().unwrap() = "NoSuchDistro7k";
        let click = restart_refusal(&st).await;
        let session = st.remove_session("t1");
        if let Some(session) = &session {
            session.force_kill();
        }
        assert_eq!(bar, Ok(command));
        assert_eq!(click, Some(not_restarted("NoSuchDistro6k", "no distro")));
        assert!(session.is_some());
    }

    /// #551: a tab whose conversation ran in another distro than its profile names is refused before the conversation's
    /// file, on that distro's share, is looked for.
    #[tokio::test]
    async fn open_outside_asks_nothing_of_a_distro_the_profile_doesnt_name() {
        use crate::history::follow::fake;
        let (st, _home, _work) = ended_tab_on_a_share("open-named", none_runs);
        let named = ["wsl.exe", "-d", "NoSuchDistro7k"];
        st.0.profiles.lock().unwrap().profiles[0] = profile("ps", ShellFamily::Wsl, &named);
        let answer = refusal_of(tab_open_outside(State(st.clone()), Path("t1".into())).await).await;
        let refused = named_another("NoSuchDistro6k", "NoSuchDistro7k");
        assert_eq!(answer, (StatusCode::CONFLICT, refused));
        assert_eq!(fake::asked("open-named"), 0);
    }

    /// #551: History's "Open in system terminal" refuses a directory whose distro is a guess before it looks for the
    /// conversation's file on that distro's share, with a profile for the distro and without one.
    #[tokio::test]
    async fn history_asks_nothing_of_a_guessed_distro() {
        use crate::history::follow::fake;
        let (st, _home, _work) = ended_tab_on_a_share("history-guess", none_runs);
        st.tab_distros()
            .guess(&ConversationKey::by_id("claude", "abc-1"), fake::DISTRO);
        let open = || history_open_outside(State(st.clone()), Path(("claude".into(), "abc-1".into())));
        let no_profile = refusal_of(open().await).await;
        add_the_fake_distros_profile(&st);
        let guess = refusal_of(open().await).await;

        let refused = |sentence: &str| (StatusCode::CONFLICT, sentence.to_string());
        assert_eq!(no_profile, refused("No WSL profile for NoSuchDistro6k."));
        let sentence = "StackADE can't tell which WSL distro this conversation's directory is in, so Open in system \
                        terminal doesn't open it.";
        assert_eq!(guess, refused(sentence));
        assert_eq!(fake::asked("history-guess"), 0);
    }

    /// What History's Resume and Fork of the conversation `id` answered.
    async fn resume_and_fork(st: &AppState, id: &str) -> Vec<(StatusCode, String)> {
        use super::super::history::{fork, resume};
        let conversation = || Path(("claude".to_string(), id.to_string()));
        let req = || {
            axum::Json(crate::server::sessions::ResumeRequest {
                cols: 80,
                rows: 24,
                shown: None,
                terminal_background: None,
            })
        };
        vec![
            refusal_of(resume(State(st.clone()), conversation(), req()).await).await,
            refusal_of(fork(State(st.clone()), conversation(), req()).await).await,
        ]
    }

    /// The same sentence of both, each with its own name for what doesn't open the directory.
    fn both_refused(sentence: &str) -> Vec<(StatusCode, String)> {
        ["Resume", "Fork"]
            .map(|action| (StatusCode::CONFLICT, sentence.replace("{action}", action)))
            .to_vec()
    }

    /// #552: History's Resume and Fork start nothing for a conversation whose distro has no profile, or whose directory's
    /// distro is a guess, though a profile names that one. They say so before they look for the conversation's file on that
    /// distro's share, which would start it.
    #[test]
    fn historys_resume_and_fork_ask_nothing_of_a_distro_they_wont_start() {
        use crate::history::follow::fake;
        let (st, _home, _work) = ended_tab_on_a_share("history-unasked", none_runs);
        let no_profile = with_no_distros(resume_and_fork(&st, "abc-1"));
        add_the_fake_distros_profile(&st);
        st.tab_distros()
            .guess(&ConversationKey::by_id("claude", "abc-1"), fake::DISTRO);
        let guess = with_no_distros(resume_and_fork(&st, "abc-1"));

        assert_eq!(no_profile, both_refused("No WSL profile for NoSuchDistro6k."));
        let sentence =
            "StackADE can't tell which WSL distro this conversation's directory is in, so {action} doesn't open it.";
        assert_eq!(guess, both_refused(sentence));
        assert_eq!(fake::asked("history-unasked"), 0);
    }

    /// #552: so do they for a conversation whose directory is in another distro than the profile they start it in names: the
    /// one of the distro it was last reported from.
    #[test]
    fn historys_resume_and_fork_start_nothing_in_another_distro_than_the_conversations() {
        use crate::history::follow::fake;
        let user = "history-elsewhere";
        let (st, _home, _work) = ended_tab_on_a_share(user, none_runs);
        add_the_fake_distros_profile(&st);
        for (cwd, distro) in [("/srv/proj", "NoSuchDistro7k"), ("/srv", fake::DISTRO)] {
            let body = serde_json::json!({
                "hook_event_name": "SessionStart", "session_id": "abc-3",
                "transcript_path": fake::transcript(user, "abc-3"), "cwd": cwd,
            });
            st.history().note_event("claude", "t1", &body, 2, Some(distro));
        }
        let answers = with_no_distros(resume_and_fork(&st, "abc-3"));
        let sentence = "Its directory is in the WSL distro NoSuchDistro7k and its profile names NoSuchDistro6k, so {action} \
                        doesn't open it.";
        assert_eq!(answers, both_refused(sentence));
        assert_eq!(fake::asked(user), 0);
    }

    /// #552: a conversation with no distro on record starts in the default profile. Where that one names no distro, a
    /// directory on the share of any but the default distro, or with no default known, starts nothing. One in the default
    /// distro goes on to the checks it had: WSL, silent here, can't place it.
    #[cfg(windows)]
    #[test]
    fn historys_resume_and_fork_start_nothing_where_the_default_profile_starts_another_distro() {
        let refused = "Its directory is in the WSL distro NoSuchDistro6k and its profile names no distro, so {action} doesn't \
                       open it.";
        let goes_on = format!("WSL didn't answer, so {{action}} can't read {IN_6K}.");
        for (default_now, said) in [
            ((|| Some("NoSuchDistro7k".into())) as fn() -> Option<String>, refused),
            (|| None, refused),
            (|| Some("NoSuchDistro6k".into()), goes_on.as_str()),
        ] {
            let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let st = stopped_in_wsl(home.path(), &["wsl.exe"], (Some("claude"), "claude"), r"C:\", None)
                .with_default_distro_now(default_now);
            converses(&st, work.path(), IN_6K);
            assert_eq!(with_no_distros(resume_and_fork(&st, "abc-1")), both_refused(said));
        }
    }

    /// #552: a conversation recorded with no directory starts in its profile's Folder, which is judged as its directory is.
    #[cfg(windows)]
    #[test]
    fn historys_resume_and_fork_start_nothing_in_a_profiles_folder_in_another_distro() {
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        // No program on this PC, so a start that a refusal missed starts nothing.
        let command = ["stackade-no-such-shell-552.exe", "-d", "NoSuchDistro7k"];
        let st = stopped_in_wsl(home.path(), &command, (Some("claude"), "claude"), r"C:\", None);
        st.0.profiles.lock().unwrap().profiles[0].cwd = Some(IN_6K.into());
        converses(&st, work.path(), "");
        let sentence = "Its directory is in the WSL distro NoSuchDistro6k and its profile names NoSuchDistro7k, so {action} \
                        doesn't open it.";
        assert_eq!(with_no_distros(resume_and_fork(&st, "abc-1")), both_refused(sentence));
    }

    /// #552: the default distro changes while the conversation's file is looked for: History's Resume and Fork refuse, before
    /// they read the directory, which was in the default distro at the first check.
    #[cfg(windows)]
    #[test]
    fn historys_resume_and_fork_start_nothing_once_the_default_changes_under_them() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static READS: AtomicUsize = AtomicUsize::new(0);
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        // Each click's first check reads the one, and its second the other.
        let st = stopped_in_wsl(home.path(), &["wsl.exe"], (Some("claude"), "claude"), r"C:\", None)
            .with_default_distro_now(|| {
                let first = READS.fetch_add(1, Ordering::SeqCst).is_multiple_of(2);
                Some(if first { "NoSuchDistro6k" } else { "NoSuchDistro7k" }.into())
            });
        converses(&st, work.path(), IN_6K);
        let sentence = "Its directory is in the WSL distro NoSuchDistro6k and its profile names no distro, so {action} doesn't \
                        open it.";
        assert_eq!(with_no_distros(resume_and_fork(&st, "abc-1")), both_refused(sentence));
        assert_eq!(READS.load(Ordering::SeqCst), 4);
    }

    /// #551: History's "Open in system terminal" gives a reason it already has before it looks for the conversation's file,
    /// which would start the distro only to refuse: here the distro has no profile, then the conversation ran on a preset.
    #[tokio::test]
    async fn history_asks_nothing_of_a_distro_with_no_profile() {
        use crate::history::follow::fake;
        let (st, _home, _work) = ended_tab_on_a_share("history-no-profile", none_runs);
        let open = history_open_outside(State(st.clone()), Path(("claude".into(), "abc-1".into()))).await;
        let sentence = "No WSL profile for NoSuchDistro6k.".to_string();
        assert_eq!(refusal_of(open).await, (StatusCode::CONFLICT, sentence));
        assert_eq!(fake::asked("history-no-profile"), 0);

        let meta = crate::history::SessionMeta {
            preset: Some(presets::DEEPSEEK.into()),
            ..st.history().latest_for_tab("t1").unwrap()
        };
        let refused = unread_conversation(&st, &meta);
        assert_eq!(refused, Some(preset_refusal(presets::DEEPSEEK, Purpose::Open)));
    }

    /// #551: so it does for a directory recorded in another distro than the one the conversation was last reported from,
    /// whose profile History starts it in.
    #[tokio::test]
    async fn history_asks_nothing_of_a_distro_for_a_directory_in_another() {
        use crate::history::follow::fake;
        let (st, _home, _work) = ended_tab_on_a_share("history-moved", none_runs);
        add_the_fake_distros_profile(&st);
        for (cwd, distro) in [("/home/history-moved/proj", "NoSuchDistro7k"), ("/srv", fake::DISTRO)] {
            let body = serde_json::json!({
                "hook_event_name": "SessionStart", "session_id": "abc-2",
                "transcript_path": fake::transcript("history-moved", "abc-2"), "cwd": cwd,
            });
            st.history().note_event("claude", "t1", &body, 2, Some(distro));
        }
        let open = history_open_outside(State(st.clone()), Path(("claude".into(), "abc-2".into()))).await;
        let refused = named_another("NoSuchDistro7k", "NoSuchDistro6k");
        assert_eq!(refusal_of(open).await, (StatusCode::CONFLICT, refused));
        assert_eq!(fake::asked("history-moved"), 0);
    }

    #[test]
    fn open_outside_one_line_refuses_a_folder_with_a_control_character() {
        assert!(one_line(ShellFamily::Posix, "/a\nb", "claude").is_err());
        assert!(one_line(ShellFamily::PowerShell, "C:/a\tb", "claude").is_err());
        // The command itself: a manifest's `commands` or `continue` could hold a line break.
        assert_eq!(
            one_line(ShellFamily::Posix, "/a", "claude --x\ny"),
            Err(CONTROL_IN_COMMAND)
        );
        assert_eq!(one_line(ShellFamily::Posix, "", "claude\r"), Err(CONTROL_IN_COMMAND));
        assert!(one_line(ShellFamily::Cmd, "C:\\a", "claude\u{1b}[31m").is_err());
        assert_eq!(
            one_line(ShellFamily::Posix, "/a b", "claude").unwrap(),
            "cd '/a b' && claude"
        );
    }

    /// Ruling 1 of issuecomment-7624903659 on #437: showing or copying a command starts nothing, so while the
    /// conversation's distro is stopped the resume command (copied, or the bars' `for=resume` and `for=restart`) never
    /// reads its share, which would start it, and never asks it anything. It answers the by-id command Resume and
    /// Restart will run (#415: the bar shows exactly what Resume runs); if the link then fails at the click, Resume
    /// refuses with the true sentence. Here the link leads to a network mount, which a read would have refused.
    #[tokio::test]
    async fn the_resume_command_never_touches_a_stopped_distros_share() {
        use crate::history::follow::fake;
        use stackade_protocol::api::{LayoutDoc, SavedTab};
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        fake::link_to_share("commander");
        // An Ended Claude tab, as the last run left it.
        let tab = SavedTab {
            tab_id: "t1".into(),
            name: "Claude Code".into(),
            agent: Some("claude".into()),
            profile_id: "ps".into(),
            cwd: work.path().to_string_lossy().into_owned(),
            current_dir: None,
            mode: None,
            muted: false,
            elevated: false,
            preset: None,
            harness: None,
            named: None,
            terminal_background: None,
        };
        let layout = LayoutDoc {
            tabs: vec![tab],
            ..Default::default()
        };
        crate::layout::save(home.path(), &layout).unwrap();
        let st = AppState::new(
            "t".into(),
            1,
            Vec::new(),
            home.path().to_path_buf(),
            vec![profile("ps", ShellFamily::PowerShell, &["pwsh.exe"])],
        )
        .with_agent_check(|_| true)
        .with_agent_path(|command| Some(PathBuf::from(command)))
        .with_links(fake::stopped())
        .with_running_distros(Vec::new);
        let body = serde_json::json!({
            "hook_event_name": "SessionStart",
            "session_id": "abc-1",
            "transcript_path": fake::transcript("commander", "abc-1"),
            "cwd": "/home/commander/proj",
        });
        st.history().note_event("claude", "t1", &body, 1, Some(fake::DISTRO));
        for (purpose, mode) in [
            (None, None),
            (Some(CommandPurpose::Resume), None),
            (Some(CommandPurpose::Restart), Some(SessionMode::Manual)),
        ] {
            let query = CommandQuery { purpose, mode };
            let resp = tab_resume_command(State(st.clone()), Path("t1".into()), Query(query)).await;
            let status = resp.status();
            let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            let body: serde_json::Value =
                serde_json::from_slice(&bytes).unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned().into());
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(body["form"], "by_id", "{body}");
            let command = body["command"].as_str().unwrap();
            assert!(command.contains("--resume abc-1"), "{command}");
        }
        assert_eq!(fake::asked("commander"), 0);
    }

    /// stackade-reviewer's Minor 2 on `5247c9bf` (issuecomment-7630560519 on #437): for a stopped distro WSL no longer
    /// lists, the resume command shows the fresh command, as the click starts fresh, not the by-id command. Listing
    /// the installed distros starts none, so it is asked before the running list.
    #[tokio::test]
    async fn the_resume_command_of_a_distro_wsl_no_longer_lists_is_the_fresh_one() {
        use crate::history::follow::{DistroAsk, Links, fake};
        let gone = Links {
            ask: DistroAsk {
                installed: |_| Some(Vec::new()),
                ..fake::stopped().ask
            },
            ..fake::stopped()
        };
        fake::link_to_share("uninstalled");
        let (st, _home, _work) = ended_tab_in_the_fake_distro_with("uninstalled", none_runs, gone);
        for (name, purpose, mode) in [
            ("copy", None, None),
            ("resume", Some(CommandPurpose::Resume), None),
            ("restart", Some(CommandPurpose::Restart), Some(SessionMode::Manual)),
        ] {
            let query = CommandQuery { purpose, mode };
            let resp = tab_resume_command(State(st.clone()), Path("t1".into()), Query(query)).await;
            let status = resp.status();
            let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            let body: serde_json::Value =
                serde_json::from_slice(&bytes).unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned().into());
            assert_eq!(status, StatusCode::OK, "{name}: {body}");
            assert_eq!(body["form"], "fresh", "{name}: {body}");
        }
        // The click agrees.
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("claude")),
            Ok(Resume::Fresh)
        );
        assert_eq!(fake::asked("uninstalled"), 0);
    }

    /// #437's follow-up round (the reviewer's Minor on `follow.rs:231`): when WSL's installed list is unknown (`wsl.exe
    /// -l -q` failed or was too slow), the distro counts as neither installed nor gone. The resume command shows the
    /// by-id command, as for a stopped distro, and asks nothing, even while the running list names the distro; a click
    /// goes on to ask the distro directly, and here refuses its link to a network mount.
    #[tokio::test]
    async fn an_unknown_installed_list_shows_the_by_id_command_and_a_click_asks_the_distro() {
        use crate::history::follow::{DistroAsk, Links, fake};
        let unknown = Links {
            ask: DistroAsk {
                installed: |_| None,
                ..fake::links().ask
            },
            ..fake::links()
        };
        fake::link_to_share("unlisted");
        for running in [none_runs as fn() -> Vec<String>, distro_runs] {
            let (st, _home, _work) = ended_tab_in_the_fake_distro_with("unlisted", running, unknown);
            for (name, purpose, mode) in [
                ("copy", None, None),
                ("resume", Some(CommandPurpose::Resume), None),
                ("restart", Some(CommandPurpose::Restart), Some(SessionMode::Manual)),
            ] {
                let query = CommandQuery { purpose, mode };
                let resp = tab_resume_command(State(st.clone()), Path("t1".into()), Query(query)).await;
                let status = resp.status();
                let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
                let body: serde_json::Value = serde_json::from_slice(&bytes)
                    .unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned().into());
                assert_eq!(status, StatusCode::OK, "{name}: {body}");
                assert_eq!(body["form"], "by_id", "{name}: {body}");
            }
            assert_eq!(fake::asked("unlisted"), 0);
        }
        let (st, _home, _work) = ended_tab_in_the_fake_distro_with("unlisted", none_runs, unknown);
        assert_eq!(
            resume_session(&st, Ask::Distro, "t1", Some("claude")),
            Err(TO_NETWORK.into())
        );
        assert_eq!(fake::asked("unlisted"), 1);
    }

    /// The sentence a conversation reached through a link to a network location is refused with (ruling 43 on #437).
    const TO_NETWORK: &str =
        "StackADE won't open this conversation: its file is reached through a link to a network location.";

    /// The fake distro, listed as running.
    fn distro_runs() -> Vec<String> {
        vec![crate::history::follow::fake::DISTRO.to_string()]
    }

    /// No distro runs: only a check that asks the distro anyway (`Ask::Distro`) asks it.
    fn none_runs() -> Vec<String> {
        Vec::new()
    }

    /// An Ended Claude tab `t1` whose conversation ran in the fake distro, where `user`'s `~/.claude` is a Linux link to
    /// a folder on a CIFS mount. Its profile's shell is no program on this PC, so a start a refusal missed still starts
    /// nothing. (No agent counted as installed before #410's ruling 18, which offers the shell in an uninstalled
    /// harness's place.) `running` lists the distros that run.
    fn ended_tab_on_a_share(
        user: &str,
        running: fn() -> Vec<String>,
    ) -> (AppState, tempfile::TempDir, tempfile::TempDir) {
        crate::history::follow::fake::link_to_share(user);
        ended_tab_in_the_fake_distro(user, running)
    }

    /// An Ended Claude tab `t1` whose conversation ran in the fake distro, as `ended_tab_on_a_share` sets it up, with
    /// whatever the fake distro holds for `user`.
    fn ended_tab_in_the_fake_distro(
        user: &str,
        running: fn() -> Vec<String>,
    ) -> (AppState, tempfile::TempDir, tempfile::TempDir) {
        ended_tab_in_the_fake_distro_with(user, running, crate::history::follow::fake::links())
    }

    /// `ended_tab_in_the_fake_distro`, the distro asked through `links`.
    fn ended_tab_in_the_fake_distro_with(
        user: &str,
        running: fn() -> Vec<String>,
        links: crate::history::follow::Links,
    ) -> (AppState, tempfile::TempDir, tempfile::TempDir) {
        use crate::history::follow::fake;
        use stackade_protocol::api::{LayoutDoc, SavedTab};
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let tab = SavedTab {
            tab_id: "t1".into(),
            name: "Claude Code".into(),
            agent: Some("claude".into()),
            profile_id: "ps".into(),
            cwd: work.path().to_string_lossy().into_owned(),
            current_dir: None,
            mode: None,
            muted: false,
            elevated: false,
            preset: None,
            harness: None,
            named: None,
            terminal_background: None,
        };
        let layout = LayoutDoc {
            tabs: vec![tab],
            ..Default::default()
        };
        crate::layout::save(home.path(), &layout).unwrap();
        let st = AppState::new(
            "t".into(),
            1,
            Vec::new(),
            home.path().to_path_buf(),
            vec![profile(
                "ps",
                ShellFamily::PowerShell,
                &["stackade-no-such-shell-410.exe"],
            )],
        )
        .with_agent_check(|_| true)
        .with_agent_path(|_| None)
        .with_links(links)
        .with_running_distros(running);
        let body = serde_json::json!({
            "hook_event_name": "SessionStart",
            "session_id": "abc-1",
            "transcript_path": fake::transcript(user, "abc-1"),
            "cwd": format!("/home/{user}/proj"),
        });
        st.history().note_event("claude", "t1", &body, 1, Some(fake::DISTRO));
        (st, home, work)
    }

    /// The review's Important 2 on `d13f2709`, with rulings 3 and 5 of 2026-12-11 on #437: Resume starts the distro
    /// anyway, so it asks it where a Linux link on the transcript's way leads, and a link to a network mount is refused
    /// with the network sentence. A Resume that stopped asking would start the conversation by id instead. The distro
    /// is stopped here (ruling 4 of issuecomment-7626500036, the review's finding 3 on `c193962d`), so a Resume that
    /// asked only a running distro (`Ask::IfRunning`) would ask nothing and fail this test.
    #[tokio::test]
    async fn resume_asks_the_distro_and_refuses_a_link_to_a_network_mount() {
        use crate::history::follow::fake;
        let (st, _home, _work) = ended_tab_on_a_share("resume-route", none_runs);
        let req = crate::server::sessions::ResumeRequest {
            cols: 80,
            rows: 24,
            shown: None,
            terminal_background: None,
        };
        let refusal = match crate::server::sessions::resume_as(&st, "t1".into(), req, false).await {
            Ok(_) => panic!("Resume started the tab"),
            Err(refusal) => refusal.into_text(),
        };
        assert_eq!(refusal, TO_NETWORK);
        assert_eq!(fake::asked("resume-route"), 1);
    }

    /// The same for Restart, which continues the conversation as Resume does, its distro stopped.
    #[tokio::test]
    async fn restart_asks_the_distro_and_refuses_a_link_to_a_network_mount() {
        use crate::history::follow::fake;
        let (st, _home, _work) = ended_tab_on_a_share("restart-route", none_runs);
        let req = stackade_protocol::api::RestartRequest {
            mode: Some(SessionMode::Manual),
            cols: 80,
            rows: 24,
            terminal_background: None,
        };
        let refusal = match crate::server::sessions::restart_as(&st, "t1".into(), req, false).await {
            Ok(_) => panic!("Restart started the tab"),
            Err(refusal) => refusal.into_text(),
        };
        assert_eq!(refusal, TO_NETWORK);
        assert_eq!(fake::asked("restart-route"), 1);
    }

    /// The same for "Open in system terminal", which starts the distro in a console, its distro stopped.
    #[tokio::test]
    async fn open_outside_asks_the_distro_and_refuses_a_link_to_a_network_mount() {
        use crate::history::follow::fake;
        let (st, _home, _work) = ended_tab_on_a_share("open-route", none_runs);
        let resp = tab_open_outside(State(st.clone()), Path("t1".into())).await;
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["reason"], TO_NETWORK);
        assert_eq!(fake::asked("open-route"), 1);
    }

    /// Ruling 2 of issuecomment-7630560519 on #437: Resume, Restart and "Open in system terminal", each a click, refuse
    /// with the distro's own sentence when it doesn't answer within the click's wait.
    #[tokio::test]
    async fn every_click_refuses_a_distro_that_doesnt_answer_in_time() {
        use crate::history::follow::fake;
        const LATE: &str = "StackADE won't open this conversation: NoSuchDistro6k didn't answer in time. Try again.";
        let (st, _home, _work) = ended_tab_in_the_fake_distro_with("late-clicks", none_runs, fake::silent());
        let req = crate::server::sessions::ResumeRequest {
            cols: 80,
            rows: 24,
            shown: None,
            terminal_background: None,
        };
        match crate::server::sessions::resume_as(&st, "t1".into(), req, false).await {
            Ok(_) => panic!("Resume started the tab"),
            Err(refusal) => assert_eq!(refusal.into_text(), LATE),
        }
        let req = stackade_protocol::api::RestartRequest {
            mode: Some(SessionMode::Manual),
            cols: 80,
            rows: 24,
            terminal_background: None,
        };
        match crate::server::sessions::restart_as(&st, "t1".into(), req, false).await {
            Ok(_) => panic!("Restart started the tab"),
            Err(refusal) => assert_eq!(refusal.into_text(), LATE),
        }
        let resp = tab_open_outside(State(st.clone()), Path("t1".into())).await;
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["reason"], LATE);
    }

    /// #410, the owner's ruling 38: a shown command never reads a distro's share: with the conversation's distro stopped,
    /// the Resume bar's plan asks it nothing, while the click (above) asks it.
    #[tokio::test]
    async fn the_resume_plan_never_asks_a_stopped_distro() {
        use crate::history::follow::fake;
        let (st, _home, _work) = ended_tab_on_a_share("plan-bar", none_runs);
        let resp = crate::server::resume_plan::resume_plan(State(st.clone()), Path("t1".into())).await;
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(fake::asked("plan-bar"), 0, "{body}");
        assert_ne!(body["reason"], TO_NETWORK);
    }

    /// Ruling 1 of issuecomment-7624903659 on #437: while the conversation's distro already runs, reading its share
    /// starts nothing, so the resume command (copied, and the bars' `for=resume` and `for=restart`) checks the file as
    /// Resume does and shows the true answer: here the refusal of a link to a network mount.
    #[tokio::test]
    async fn the_resume_command_checks_the_file_while_its_distro_runs() {
        use crate::history::follow::fake;
        let (st, _home, _work) = ended_tab_on_a_share("command-running", distro_runs);
        for (name, purpose, mode) in [
            ("copy", None, None),
            ("resume", Some(CommandPurpose::Resume), None),
            ("restart", Some(CommandPurpose::Restart), Some(SessionMode::Manual)),
        ] {
            let query = CommandQuery { purpose, mode };
            let resp = tab_resume_command(State(st.clone()), Path("t1".into()), Query(query)).await;
            let status = resp.status();
            let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            let body: serde_json::Value =
                serde_json::from_slice(&bytes).unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned().into());
            assert_eq!(status, StatusCode::CONFLICT, "{name}: {body}");
            assert_eq!(body["reason"], TO_NETWORK, "{name}");
        }
        assert_eq!(fake::asked("command-running"), 3);
    }

    /// Gives `st` the fake distro's WSL profile, in which History copies its conversation (#530). Its shell is no program
    /// on this PC.
    fn add_the_fake_distros_profile(st: &AppState) {
        let command = [
            "stackade-no-such-shell-530.exe",
            "-d",
            crate::history::follow::fake::DISTRO,
        ];
        let wsl = profile("wsl-fake", ShellFamily::Wsl, &command);
        st.0.profiles.lock().unwrap().profiles.push(wsl);
    }

    /// The status and the `reason` of a refused route's answer.
    async fn refusal_of(resp: Response) -> (StatusCode, String) {
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value =
            serde_json::from_slice(&bytes).unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned().into());
        (status, body["reason"].as_str().unwrap_or_default().to_string())
    }

    /// History's Resume, Fork and "Open in system terminal" of conversation `abc-1` of the fake distro's tab `t1`, each
    /// a click, and what each answered.
    async fn history_clicks(st: &AppState) -> Vec<(&'static str, (StatusCode, String))> {
        let open = history_open_outside(State(st.clone()), Path(("claude".into(), "abc-1".into())));
        let mut answers = resume_and_fork(st, "abc-1").await;
        answers.push(refusal_of(open.await).await);
        ["resume", "fork", "open"].into_iter().zip(answers).collect()
    }

    /// #440, on the owner's rulings 1 and 43 on #437 and the comment of 2026-12-11 on #440: History's Resume, Fork and
    /// "Open in system terminal" check the transcript as the tab's Resume does. Each starts the conversation's distro
    /// anyway, so each asks the stopped distro where the Linux link on the way leads, and refuses a link to a network
    /// mount with the network sentence, never "no longer has this conversation". A click that asked only a running
    /// distro would ask nothing and fail this test.
    #[tokio::test]
    async fn history_clicks_ask_the_distro_and_refuse_a_link_to_a_network_mount() {
        use crate::history::follow::fake;
        let (st, _home, _work) = ended_tab_on_a_share("history-clicks", none_runs);
        add_the_fake_distros_profile(&st);
        for (route, answer) in history_clicks(&st).await {
            assert_eq!(answer, (StatusCode::CONFLICT, TO_NETWORK.to_string()), "{route}");
        }
        assert_eq!(fake::asked("history-clicks"), 3);
    }

    /// The same three, for a transcript stored straight on a network mount, with no link on its way: the tab's Resume's
    /// own sentence for it (ruling 3 of issuecomment-7624903659 on #437), and nothing on the mount is read.
    #[tokio::test]
    async fn history_clicks_refuse_a_file_on_a_network_mount_with_its_own_sentence() {
        use crate::history::follow::fake;
        const ON_A_SHARE: &str = "StackADE won't open this conversation: its file is on a network location.";
        fake::home_on_share("history-on-share");
        let (st, _home, _work) = ended_tab_in_the_fake_distro("history-on-share", distro_runs);
        add_the_fake_distros_profile(&st);
        for (route, answer) in history_clicks(&st).await {
            assert_eq!(answer, (StatusCode::CONFLICT, ON_A_SHARE.to_string()), "{route}");
        }
        assert_eq!(fake::asked("history-on-share"), 0);
    }

    /// The same three, when the distro doesn't answer within the click's wait: the tab's Resume's sentence for it
    /// (ruling 2 of issuecomment-7630560519 on #437).
    #[tokio::test]
    async fn history_clicks_refuse_a_distro_that_doesnt_answer_in_time() {
        const LATE: &str = "StackADE won't open this conversation: NoSuchDistro6k didn't answer in time. Try again.";
        let (st, _home, _work) =
            ended_tab_in_the_fake_distro_with("history-late", none_runs, crate::history::follow::fake::silent());
        add_the_fake_distros_profile(&st);
        for (route, answer) in history_clicks(&st).await {
            assert_eq!(answer, (StatusCode::CONFLICT, LATE.to_string()), "{route}");
        }
    }

    /// The owner's comment of 2026-12-11 on #440: History follows a Linux link in a WSL distro (a dotfiles `~/.claude`)
    /// by asking the distro, as the tab's Resume does, and finds the conversation where it leads, a local folder here.
    /// The Resume click gets past the transcript's check to the conversation's directory, which WSL, silent here, can't
    /// place; the resume command, its distro running, shows the by-id command. A check of the reported path itself would
    /// find no file there and answer "no longer has this conversation".
    #[test]
    fn history_follows_a_linux_link_to_a_local_folder() {
        with_no_distros(follows_a_linux_link_to_a_local_folder());
    }

    async fn follows_a_linux_link_to_a_local_folder() {
        use crate::history::follow::fake;
        let dotfiles = tempfile::tempdir().unwrap();
        let file = dotfiles
            .path()
            .join("projects")
            .join("-home-history-local-proj")
            .join("abc-1.jsonl");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{}\n").unwrap();
        fake::link_to("history-local", dotfiles.path());
        let (st, _home, _work) = ended_tab_in_the_fake_distro("history-local", distro_runs);
        add_the_fake_distros_profile(&st);
        let conversation = || Path(("claude".to_string(), "abc-1".to_string()));
        let req = axum::Json(crate::server::sessions::ResumeRequest {
            cols: 80,
            rows: 24,
            shown: None,
            terminal_background: None,
        });
        let answer = refusal_of(super::super::history::resume(State(st.clone()), conversation(), req).await).await;
        let unplaced =
            r"WSL didn't answer, so Resume can't read \\wsl.localhost\NoSuchDistro6k\home\history-local\proj.";
        assert_eq!(answer, (StatusCode::CONFLICT, unplaced.to_string()));
        let resp = history_resume_command(State(st.clone()), conversation()).await;
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["form"], "by_id", "{body}");
        assert!(body["command"].as_str().unwrap().contains("--resume abc-1"), "{body}");
        assert_eq!(fake::asked("history-local"), 2);
    }

    /// History's "Copy resume command" starts nothing, so it checks the transcript as the tab's resume command does
    /// (ruling 1 of issuecomment-7624903659 on #437): while the distro is stopped it never reads its share or asks it,
    /// and shows the by-id command the click then checks; while it runs, it asks and shows the true refusal.
    #[tokio::test]
    async fn the_history_resume_command_asks_only_a_running_distro() {
        use crate::history::follow::fake;
        let conversation = || Path(("claude".to_string(), "abc-1".to_string()));
        fake::link_to_share("history-command");
        let (st, _home, _work) = ended_tab_in_the_fake_distro_with("history-command", none_runs, fake::stopped());
        add_the_fake_distros_profile(&st);
        let resp = history_resume_command(State(st.clone()), conversation()).await;
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["form"], "by_id", "{body}");
        assert!(body["command"].as_str().unwrap().contains("--resume abc-1"), "{body}");
        assert_eq!(fake::asked("history-command"), 0);

        let (st, _home, _work) = ended_tab_on_a_share("history-command-running", distro_runs);
        let answer = refusal_of(history_resume_command(State(st.clone()), conversation()).await).await;
        assert_eq!(answer, (StatusCode::CONFLICT, TO_NETWORK.to_string()));
        assert_eq!(fake::asked("history-command-running"), 1);
    }

    /// Ruling 3 of issuecomment-7624903659 on #437: a conversation file stored straight on a network mount, with no
    /// link on its way, is refused with its own sentence by Resume, Restart and "Open in system terminal" alike.
    #[tokio::test]
    async fn a_file_on_a_network_mount_with_no_link_is_refused_with_its_own_sentence() {
        use crate::history::follow::fake;
        const ON_A_SHARE: &str = "StackADE won't open this conversation: its file is on a network location.";
        fake::home_on_share("home-on-share");
        let (st, _home, _work) = ended_tab_in_the_fake_distro("home-on-share", distro_runs);
        let req = crate::server::sessions::ResumeRequest {
            cols: 80,
            rows: 24,
            shown: None,
            terminal_background: None,
        };
        match crate::server::sessions::resume_as(&st, "t1".into(), req, false).await {
            Ok(_) => panic!("Resume started the tab"),
            Err(refusal) => assert_eq!(refusal.into_text(), ON_A_SHARE),
        }
        let req = stackade_protocol::api::RestartRequest {
            mode: Some(SessionMode::Manual),
            cols: 80,
            rows: 24,
            terminal_background: None,
        };
        match crate::server::sessions::restart_as(&st, "t1".into(), req, false).await {
            Ok(_) => panic!("Restart started the tab"),
            Err(refusal) => assert_eq!(refusal.into_text(), ON_A_SHARE),
        }
        let resp = tab_open_outside(State(st.clone()), Path("t1".into())).await;
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["reason"], ON_A_SHARE);
        // The resume command, its distro running (`ended_tab_in_the_fake_distro`).
        let query = CommandQuery {
            purpose: Some(CommandPurpose::Resume),
            mode: None,
        };
        let resp = tab_resume_command(State(st.clone()), Path("t1".into()), Query(query)).await;
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["reason"], ON_A_SHARE);
        assert_eq!(fake::asked("home-on-share"), 0);
    }
}
