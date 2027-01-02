//! What Resume on a tab runs (#410, spec #400's Resume decision): one answer for the bar (`GET
//! /v1/sessions/{tab}/resume-plan`) and for the click (`sessions::resume_as`), so the bar shows exactly what the click
//! starts, and the click refuses when it would start anything else (the owner's ruling 17).
//!
//! - The supported harness that ran in the tab when it stopped (`SessionInfo::harness`, saved with the tab), whether the
//!   tab was launched as it or its shell ran it: its latest conversation in the tab, by the command History's "Copy
//!   resume command" builds, as the shell's launch command, in the conversation's own directory (the owner's ruling 48).
//!   A shell tab brings back only a conversation recorded for the tab, never the harness's own "continue the last one"
//!   (ruling 19); a tab launched as the harness keeps its continue.
//! - The own agent the tab was launched as (the owner's ruling of 2026-12-11): its command, in the directory of the
//!   conversation its program's hooks filed.
//! - Anything else, a recognised harness, a harness that had exited and a shell tab's supported harness with no
//!   conversation recorded for the tab included: the shell, in its last current directory.
//! - A supported harness whose conversation is gone, or that isn't installed: one sentence says so, and the shell starts
//!   in the tab's last current directory (ruling 18).
//! - A directory that no longer exists, that is a network location (ruling 20), or that StackADE can't place on this PC
//!   (ruling 32: it has no Windows form, or it is in a WSL distro StackADE can't tell, #553) is said, and the shell starts
//!   in the launch directory instead. A harness never starts anywhere else.
//! - A directory in a WSL distro that the tab's profile doesn't start, or on a distro's share by a guess, starts nothing,
//!   the shell included, and one sentence says why (#552). So does a launch directory there that would take another's place.
//!
//! Every directory here but the launch directory was reported (ADR 0008): it goes through the side pane's place
//! (`place::place_of`) before anything starts in it, so a network share or a remote path is never opened, and a mapped
//! network drive is judged by the drive it opens through (`place::on_network_drive`). The launch directory is one the
//! person chose, so it opens on a share or a mapped network drive too, read as a Restart reads it (`launch_gone_as`, the
//! owner's ruling 47); the bar still never reads one there (ruling 43).

use super::AppState;
use super::outside::{NOT_RESUMED, Whose, guessed_start, in_another_distro, unread_in_another_distro};
use super::place::{Place, Why, in_untold_distro, is_launch_dir, opened_as, place_of};
use super::sessions::{Ask, NO_CONVERSATION, Resume, agent_display_name, recognised, resume_session};
use crate::registry::ClickFound;
use stackade_protocol::api::{SessionInfo, ShellFamily};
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
    /// Where it starts: as this PC opens it, and as it was recorded. None when the tab has no directory.
    pub(super) dir: Option<(PathBuf, String)>,
    /// The recorded directory that no longer exists, when the shell starts in the launch directory instead.
    pub(super) gone: Option<String>,
    /// What the bar says before the plan (`ResumePlan::note`), when there is anything to say.
    pub(super) note: Option<String>,
}

impl Plan {
    /// The agent it starts, if a harness.
    pub(super) fn agent(&self) -> Option<&str> {
        match &self.starts {
            Starts::Harness { agent, .. } => Some(agent),
            Starts::Shell => None,
        }
    }

    /// The conversation's target for `resolve`: Codex is told its directory (the owner's ruling 49).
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

/// A recorded directory nothing starts in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Unusable {
    /// It no longer exists.
    Gone(String),
    /// It is a network location, or reached through a link to one (ADR 0008, the owner's ruling 20).
    Network(String),
    /// It has no form this PC opens: a Git Bash or MSYS2 path such as `/tmp` or `/usr/bin` (the owner's ruling 32), or a
    /// Linux one of a WSL tab whose distro can't be told (#553).
    NoForm(String),
}

impl Unusable {
    /// The sentence that says why nothing starts in it, alone.
    pub(super) fn sentence(&self) -> String {
        match self {
            Unusable::Gone(dir) => format!("Its directory no longer exists: {dir}"),
            Unusable::Network(dir) => format!("{dir} is a network location, which StackADE won't open."),
            Unusable::NoForm(dir) => format!("StackADE can't tell where {dir} is on this PC."),
        }
    }

    /// The sentence that says why nothing starts in it, nor in `launch`, the directory the tab started in.
    fn sentence_with(&self, launch: &Unusable) -> String {
        match (self, launch) {
            (Unusable::Gone(dir), Unusable::Gone(launch)) => {
                format!("Its directory {dir} and the directory it started in, {launch}, no longer exist.")
            }
            (Unusable::Gone(dir), Unusable::Network(launch)) => format!(
                "Its directory {dir} no longer exists, and the directory it started in, {launch}, is a network \
                 location, which StackADE won't open."
            ),
            (Unusable::Network(dir), Unusable::Gone(launch)) => format!(
                "{dir} is a network location, which StackADE won't open, and the directory it started in, {launch}, \
                 no longer exists."
            ),
            (Unusable::Network(dir), Unusable::Network(launch)) => format!(
                "{dir} and the directory it started in, {launch}, are network locations, which StackADE won't open."
            ),
            (Unusable::Gone(dir), Unusable::NoForm(launch)) => format!(
                "Its directory {dir} no longer exists, and StackADE can't tell where the directory it started in, \
                 {launch}, is on this PC."
            ),
            (Unusable::Network(dir), Unusable::NoForm(launch)) => format!(
                "{dir} is a network location, which StackADE won't open, and StackADE can't tell where the directory \
                 it started in, {launch}, is on this PC."
            ),
            (Unusable::NoForm(dir), Unusable::Gone(launch)) => format!(
                "StackADE can't tell where {dir} is on this PC, and the directory it started in, {launch}, no longer \
                 exists."
            ),
            (Unusable::NoForm(dir), Unusable::Network(launch)) => format!(
                "StackADE can't tell where {dir} is on this PC, and the directory it started in, {launch}, is a \
                 network location, which StackADE won't open."
            ),
            (Unusable::NoForm(dir), Unusable::NoForm(launch)) => {
                format!("StackADE can't tell where {dir} or the directory it started in, {launch}, is on this PC.")
            }
        }
    }

    /// Why nothing starts in it, for a sentence that goes on.
    fn why(&self) -> String {
        match self {
            Unusable::Gone(dir) => format!("Its directory {dir} no longer exists"),
            Unusable::Network(dir) => format!("{dir} is a network location, which StackADE won't open"),
            Unusable::NoForm(dir) => format!("StackADE can't tell where {dir} is on this PC"),
        }
    }

    /// What the bar says when the shell starts in the launch directory instead (`launch`: whether the tab has one).
    fn note(&self, launch: bool) -> String {
        let instead = match self {
            // The owner's ruling 32, word for word.
            Unusable::NoForm(_) if launch => "so the shell opens where the tab started.",
            _ if launch => "so Resume opens the shell in the directory it started in.",
            _ => "so Resume opens the shell.",
        };
        format!("{}, {instead}", self.why())
    }

    /// The directory, when it is gone.
    fn gone(&self) -> Option<String> {
        match self {
            Unusable::Gone(dir) => Some(dir.clone()),
            Unusable::Network(_) | Unusable::NoForm(_) => None,
        }
    }
}

/// Where a start goes: the directory, as this PC opens it and as it was recorded (None when the tab has none), and the
/// recorded directory it would have gone to, when that can't be used and this is the launch directory instead.
pub(super) struct StartsIn {
    pub(super) dir: Option<(PathBuf, String)>,
    pub(super) instead_of: Option<Unusable>,
}

/// What the side pane's place says of the recorded directory `text` alone (no launch directory to fall back to).
enum Checked {
    Open(PathBuf),
    Unusable(Unusable),
    Refused(String),
}

/// `text`, a directory the tab reported, checked through the side pane's place. `exact`: a harness starts in its
/// conversation's directory as it was recorded, so a spelling that maps to another directory is not it.
fn check(st: &AppState, info: &SessionInfo, text: &str, exact: bool) -> Checked {
    let probe = SessionInfo {
        cwd: String::new(),
        current_dir: Some(text.to_string()),
        ssh: None,
        ..info.clone()
    };
    match place_of(st, &probe) {
        Place::Open { dir, .. } if !exact || dir == std::path::Path::new(text) => Checked::Open(dir),
        Place::Open { .. } => Checked::Refused(
            Place::Unopenable {
                shown: text.to_string(),
                why: Why::NotHere,
            }
            .sentence("Resume"),
        ),
        Place::Unopenable {
            why: Why::Gone | Why::GoneWithLaunch,
            ..
        } => Checked::Unusable(Unusable::Gone(text.to_string())),
        Place::Unopenable { why: Why::Network, .. } => Checked::Unusable(Unusable::Network(text.to_string())),
        // A Git Bash or MSYS2 path with no Windows form (the owner's ruling 32): like a network location, the shell
        // starts in the launch directory instead.
        Place::Unopenable { why: Why::NotHere, .. } => Checked::Unusable(Unusable::NoForm(text.to_string())),
        other => Checked::Refused(other.sentence("Resume")),
    }
}

impl Checked {
    /// What a click keeps of the directory for the tab's next bar (`found_by_click`): None when it opens.
    fn found(&self) -> Option<ClickFound> {
        match self {
            Checked::Open(_) => None,
            Checked::Unusable(Unusable::Gone(_)) => Some(ClickFound::Gone),
            Checked::Unusable(Unusable::Network(_)) => Some(ClickFound::Network),
            Checked::Unusable(Unusable::NoForm(_)) => Some(ClickFound::NoForm),
            Checked::Refused(sentence) => Some(ClickFound::Refused(sentence.clone())),
        }
    }

    /// The check a click made of the directory `text`, as it found it (`found`).
    fn of(found: ClickFound, text: &str) -> Checked {
        match found {
            ClickFound::Gone | ClickFound::Missing => Checked::Unusable(Unusable::Gone(text.to_string())),
            ClickFound::Network => Checked::Unusable(Unusable::Network(text.to_string())),
            ClickFound::NoForm => Checked::Unusable(Unusable::NoForm(text.to_string())),
            ClickFound::NotInstalled | ClickFound::WslSilent => {
                Checked::Refused(super::history::folder_sentence(&found, text, "Resume"))
            }
            ClickFound::Refused(sentence) => Checked::Refused(sentence),
        }
    }
}

/// `check` of the tab's directory `text`, as `ask` may read it. What only shows the plan takes a directory it can't read
/// (`quiet`) as recorded, unread, unless a click found otherwise (the owner's rulings 33 and 41): then it is what the
/// click found, still unread. A click reads it, and keeps what it found of such a directory for the tab's next bar.
fn look(st: &AppState, info: &SessionInfo, text: &str, exact: bool, ask: Ask) -> Checked {
    // A Linux directory of a distro that can't be told is opened nowhere, as one with no Windows form (#553, the owner's
    // ruling 32). It is known without a read, so the bar says it before any click, whatever an earlier one found.
    if in_untold_distro(st, info, text) {
        return Checked::Unusable(Unusable::NoForm(text.to_string()));
    }
    if ask == Ask::IfRunning
        && let Some(found) = found_by_a_click(st, info, text)
    {
        return Checked::of(found, text);
    }
    // A mapped network drive is a network location, by its drive alone, for the bar and the click (ruling 44): the drive
    // of the path that would be opened, whatever spelling was recorded (ruling 48).
    if on_network_drive(st, info, text) {
        return Checked::Unusable(Unusable::Network(text.to_string()));
    }
    if quiet(st, info, text, ask) {
        return Checked::Open(PathBuf::from(text));
    }
    let checked = check(st, info, text, exact);
    found_by_click(st, info, text, checked.found());
    checked
}

/// Keeps what a click found of the tab's directory `dir` (None: it opens as recorded), when it is one the bar can't
/// read (`unread`), for the tab's next bar (the owner's rulings 33, 41 and 43). Resume's click and a Restart keep it.
pub(super) fn found_by_click(st: &AppState, info: &SessionInfo, dir: &str, found: Option<ClickFound>) {
    if !dir.is_empty() && unread(st, info, dir) {
        st.registry().keep_click_found(&info.tab_id, dir, found);
    }
}

/// What a click found of the tab's directory or conversation file `what`, kept for the bar (`found_by_click`).
pub(super) fn found_by_a_click(st: &AppState, info: &SessionInfo, what: &str) -> Option<ClickFound> {
    st.registry().click_found(&info.tab_id, what)
}

/// The drive of this PC's temp folder, which a test takes for a mapped network drive (`AppState::with_drive_is_remote`):
/// a local disk, so no test reads a real network drive (stackade-reviewer's Minor on `10f87257`, #410).
#[cfg(test)]
pub(super) fn temp_drive_is_remote(letter: char) -> bool {
    let temp = std::env::temp_dir();
    let text = temp.to_string_lossy();
    text.as_bytes().get(1) == Some(&b':') && text.chars().next().is_some_and(|d| d.eq_ignore_ascii_case(&letter))
}

/// Whether the bar never reads the tab's directory `dir`: one `quiet` takes as recorded, or one the side pane's guard
/// refuses by its text (`files::refused`: a network share in any spelling of its separators, a device path, the NT
/// form), or one on a mapped network drive (`on_network_drive`), which a Restart's own check of its launch directory
/// would read (ADR 0008, the owner's ruling 43).
fn unread(st: &AppState, info: &SessionInfo, dir: &str) -> bool {
    quiet(st, info, dir, Ask::IfRunning) || super::files::refused(dir) || on_network_drive(st, info, dir)
}

/// Whether the tab's launch directory, where a Restart starts, is gone, as what only shows the plan may tell: one the
/// bar can't read (`unread`: a WSL tab's, one on a distro's share, a network location, a mapped network drive) only
/// when a click found it gone (the owner's rulings 33, 38 and 43). Blocking: it touches the disk.
pub(super) fn launch_gone_quietly(st: &AppState, info: &SessionInfo) -> bool {
    if info.cwd.is_empty() {
        return false;
    }
    if unread(st, info, &info.cwd) {
        return found_by_a_click(st, info, &info.cwd) == Some(ClickFound::Gone);
    }
    super::sessions::launch_gone(info)
}

/// Whether the tab's launch directory is gone, as `ask` may tell: what only shows the plan as `launch_gone_quietly`
/// does, a click by reading it, keeping what it found for the tab's next bar. The person chose the launch directory, so
/// it is read and opened on a share or a mapped network drive too: ADR 0008 holds for reported directories only (the
/// owner's ruling 47). Resume's start in it and Restart's both ask this. Blocking: it touches the disk.
pub(super) fn launch_gone_as(st: &AppState, info: &SessionInfo, ask: Ask) -> bool {
    match ask {
        Ask::IfRunning => launch_gone_quietly(st, info),
        Ask::Distro => {
            let gone = super::sessions::launch_gone(info);
            found_by_click(st, info, &info.cwd, gone.then_some(ClickFound::Gone));
            gone
        }
    }
}

/// The tab's launch directory, checked as a Restart checks it (`launch_gone_as`, the owner's ruling 47).
fn look_launch(st: &AppState, info: &SessionInfo, ask: Ask) -> Checked {
    if launch_gone_as(st, info, ask) {
        Checked::Unusable(Unusable::Gone(info.cwd.clone()))
    } else {
        Checked::Open(PathBuf::from(&info.cwd))
    }
}

/// Where a start that wants the recorded directory `wanted` goes (`exact` as `check` takes it): there, when it can be
/// opened; else, when it is gone, a network location or nowhere on this PC (`Unusable`), the launch directory, and why. Err is the sentence the bar shows
/// when neither can be used, or when the place refuses the directory for any other reason. An empty `wanted`, or one that
/// is the launch directory (`place::is_launch_dir`), is the launch directory itself (the owner's ruling 47). Blocking: it reads the disk, and may ask WSL for its distros.
pub(super) fn starts_in(
    st: &AppState,
    info: &SessionInfo,
    wanted: &str,
    exact: bool,
    ask: Ask,
) -> Result<StartsIn, String> {
    let here = |dir: PathBuf, shown: &str| StartsIn {
        dir: Some((dir, shown.to_string())),
        instead_of: None,
    };
    let launch = info.cwd.as_str();
    if wanted.is_empty() && launch.is_empty() {
        return Ok(StartsIn {
            dir: None,
            instead_of: None,
        });
    }
    // The launch directory itself, as a tab that never moved reports it (a restored tab's current directory is its
    // launch directory): the person's choice, read as a Restart reads it (the owner's ruling 47).
    if wanted.is_empty() || is_launch_dir(wanted, launch) {
        let shown = if wanted.is_empty() { launch } else { wanted };
        return match look_launch(st, info, ask) {
            Checked::Open(dir) => Ok(here(dir, shown)),
            Checked::Unusable(_) => Err(Unusable::Gone(shown.to_string()).sentence()),
            Checked::Refused(sentence) => Err(sentence),
        };
    }
    let instead_of = match look(st, info, wanted, exact, ask) {
        Checked::Open(dir) => return Ok(here(dir, wanted)),
        Checked::Unusable(unusable) => unusable,
        Checked::Refused(sentence) => return Err(sentence),
    };
    if launch.is_empty() {
        return Ok(StartsIn {
            dir: None,
            instead_of: Some(instead_of),
        });
    }
    // The launch directory is the person's choice, read as a Restart reads it (ruling 47): what only shows the plan never
    // reads one on a share or a mapped network drive (ruling 43), and the click opens it there.
    match look_launch(st, info, ask) {
        Checked::Open(dir) => Ok(StartsIn {
            dir: Some((dir, launch.to_string())),
            instead_of: Some(instead_of),
        }),
        Checked::Unusable(launch) => Err(instead_of.sentence_with(&launch)),
        Checked::Refused(sentence) => Err(sentence),
    }
}

/// The supported harness whose conversations the own agent `agent` files: the one its program is, by the command that
/// launches it on the tab's profile, the first of its commands the search finds (as `sessions::program_of` and
/// `sessions::own_agent_hooks` read the program it starts), or its first command in a WSL distro, whose PATH StackADE
/// doesn't search. None for any other id, and when no command is found. Blocking: the search touches the disk, and may
/// run a program's `--version`.
fn filed_under(st: &AppState, info: &SessionInfo, agent: &str) -> Option<&'static str> {
    let m = st.agents().manifest(agent)?.clone();
    let profile = st
        .profiles_snapshot()
        .profiles
        .into_iter()
        .find(|p| p.id == info.profile_id);
    let word = match &profile {
        Some(p) if p.family == ShellFamily::Wsl => m.commands.first()?.clone(),
        _ => {
            let finder = match &profile {
                Some(p) => st.agent_finder(&p.env).for_shell(p.family),
                None => st.agent_finder(&[]),
            };
            let versions = st.0.agent_versions.clone();
            let found = finder.find(&m, &|p| versions.get(p)).ok()?;
            finder.launch_word(&found)
        }
    };
    crate::profiles::detect::adapter_of_exe(&crate::profiles::detect::program_name(&word))
}

/// The directory of the tab `info`'s latest conversation of `agent` (a supported harness, or an own agent by the
/// harness its program is), as the history recorder keeps it (the owner's ruling 48): where Resume starts it. None when
/// the index knows none. Blocking: it reads the History index, and for an own agent searches for its program
/// (`filed_under`).
pub(super) fn conversation_folder(st: &AppState, info: &SessionInfo, agent: &str) -> Option<String> {
    conversation(st, info, agent).map(|meta| meta.cwd)
}

/// The conversation whose directory `conversation_folder` is, as the history recorder keeps it.
pub(super) fn conversation(st: &AppState, info: &SessionInfo, agent: &str) -> Option<crate::history::SessionMeta> {
    let filed = match agent {
        "claude" | "codex" | "antigravity" => Some(agent),
        own => filed_under(st, info, own),
    }?;
    st.history()
        .latest_for_tab_of(&info.tab_id, filed)
        .filter(|meta| crate::history::valid_session_id(&meta.session_id) && !meta.cwd.is_empty())
}

/// Why the supported harness `agent` doesn't run on the tab's profile (`sessions::off_path`), as
/// `sessions::check_agent_installed` asks it: its command isn't on the profile's PATH. None when it is. A WSL distro has
/// its own PATH, which isn't searched. Blocking: it touches the disk.
fn not_installed(st: &AppState, info: &SessionInfo, agent: &str) -> Option<String> {
    let command = crate::profiles::detect::agent_command(agent)?;
    let profile = st
        .profiles_snapshot()
        .profiles
        .into_iter()
        .find(|p| p.id == info.profile_id);
    let finder = match profile {
        Some(p) if p.family == ShellFamily::Wsl => return None,
        Some(p) => st.agent_finder(&p.env).for_shell(p.family),
        None => st.agent_finder(&[]),
    };
    (!finder.on_path(command)).then(|| super::sessions::off_path(&finder, agent, command))
}

/// Where the harness `agent` of the stopped tab `info` starts: its conversation's own directory, as the history
/// recorder keeps it (the owner's ruling 48), else the tab's current directory, never the launch directory in its place.
/// When that directory is gone or a network location, `instead_of` says so and `dir` is the launch directory, where only
/// the shell may start. "Open in system terminal" asks this too (the owner's ruling 15). Blocking, as `starts_in`.
pub(super) fn harness_starts_in(st: &AppState, info: &SessionInfo, agent: &str, ask: Ask) -> Result<StartsIn, String> {
    match conversation_folder(st, info, agent) {
        Some(folder) => starts_in(st, info, &folder, true, ask),
        None => starts_in(st, info, current(info), false, ask),
    }
}

/// The tab's last current directory, else its launch directory.
fn current(info: &SessionInfo) -> &str {
    info.current_dir
        .as_deref()
        .filter(|dir| !dir.is_empty())
        .unwrap_or(&info.cwd)
}

/// Why Resume starts no harness in the directory the stopped tab `info` would bring one back in: it is in a WSL distro the
/// tab's profile doesn't start (`outside::unread_in_another_distro`, #552). A Linux one of a distro that can't be told is
/// not refused: Resume starts the shell where the tab was launched, and says so (#553, the owner's ruling 32). Blocking, as
/// that check; it reads nothing on a share.
fn harness_elsewhere(st: &AppState, info: &SessionInfo) -> Option<String> {
    let recorded = conversation_folder(st, info, info.harness.as_deref()?);
    if in_untold_distro(st, info, recorded.as_deref().unwrap_or(current(info))) {
        return None;
    }
    unread_in_another_distro(st, info, NOT_RESUMED)
}

/// `harness_elsewhere` for the shell, in the tab's last current directory: the shell would start in another distro there
/// too. One that a Resume put the tab in by a guess is refused as a guess (`outside::guessed_start`, #547).
fn shell_elsewhere(st: &AppState, info: &SessionInfo) -> Option<String> {
    // A directory with no path here is `look`'s to say.
    let opened = opened_as(st, info, current(info)).ok()?;
    let guessed = guessed_start(st, info).is_some();
    let profile = Some(info.profile_id.as_str());
    in_another_distro(st, profile, dir_text(&opened), guessed, Whose::Tab, NOT_RESUMED)
}

/// Err when `place` would be the launch directory, for the reason `launch` that it was left out (#552): it is in another
/// distro.
fn unless_left_out(place: &StartsIn, launch: Option<&String>) -> Result<(), String> {
    match (&place.dir, launch) {
        (None, Some(launch)) => Err(match &place.instead_of {
            Some(unusable) => format!("{}. {launch}", unusable.why()),
            None => launch.clone(),
        }),
        _ => Ok(()),
    }
}

/// What a Resume of the stopped tab `info` starts (see the module's doc). `ask` says whether a WSL distro may be asked
/// about the transcript's path (`resume_session`). Err is the sentence the bar shows. Blocking: it reads the History
/// index, the transcript's file entry and the disk, and may ask WSL.
pub(super) fn plan(st: &AppState, info: &SessionInfo, ask: Ask) -> Result<Plan, String> {
    // Each directory is judged before anything on its distro's share is read, since the read would start that distro (#552).
    // The launch directory first: when the default distro changes between the two, the later answer refuses the tab's own.
    let launch = in_another_distro(st, Some(&info.profile_id), &info.cwd, false, Whose::Launch, NOT_RESUMED);
    if let Some(reason) = harness_elsewhere(st, info) {
        return Err(reason);
    }
    // Where the tab's own directory can't be used, the launch one takes its place. One in another distro is left out, since
    // the look would start that distro.
    let without_launch = launch.as_ref().map(|_| SessionInfo {
        cwd: String::new(),
        ..info.clone()
    });
    let read = without_launch.as_ref().unwrap_or(info);
    match pick(st, read, ask)? {
        Pick::Shell(why) => {
            let said = match why {
                NoHarness::None => None,
                NoHarness::NotInstalled(why) => Some(format!("{why}, so Resume opens the shell.")),
                NoHarness::Lost(name) => Some(format!(
                    "{name} no longer has this conversation, so Resume opens the shell."
                )),
            };
            if let Some(reason) = shell_elsewhere(st, info) {
                return Err(reason);
            }
            let place = starts_in(st, read, current(read), false, ask)?;
            unless_left_out(&place, launch.as_ref())?;
            Ok(shell_in(place, said))
        }
        Pick::Harness { agent, resume, place } => {
            unless_left_out(&place, launch.as_ref())?;
            Ok(match place.instead_of {
                None => Plan {
                    starts: Starts::Harness { agent, resume },
                    dir: place.dir,
                    gone: None,
                    note: None,
                },
                // The harness's directory can't be used: the shell, in the launch directory.
                Some(_) => shell_in(place, None),
            })
        }
    }
}

/// Why no harness comes back: none ran when the tab stopped (or ruling 19's shell tab recorded no conversation), or the
/// supported harness, by its name, isn't installed or no longer has its conversation (rulings 18 and 35).
pub(super) enum NoHarness {
    None,
    /// Why, as `sessions::off_path` says it.
    NotInstalled(String),
    Lost(String),
}

/// The harness a Resume of the stopped tab brings back, and where (`harness_starts_in`), or why it brings back none.
/// Resume (`plan`) and "Open in system terminal" pick it the same way (the owner's ruling 34).
pub(super) enum Pick {
    Harness {
        agent: String,
        resume: Resume,
        place: StartsIn,
    },
    Shell(NoHarness),
}

/// What harness `plan` starts for the stopped tab `info`: the supported harness that ran when it stopped, or the own agent
/// the tab was launched as. Err is a refusal said first (a conversation file StackADE won't open). Blocking, as `plan`.
pub(super) fn pick(st: &AppState, info: &SessionInfo, ask: Ask) -> Result<Pick, String> {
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
        return Ok(Pick::Shell(NoHarness::None));
    };
    let supported = agent_display_name(&agent).is_some();
    let name = agent_display_name(&agent).unwrap_or(&agent).to_string();
    // A conversation file StackADE won't open (a link it can't follow, a network location, a distro that didn't answer)
    // stays a refusal, whatever else holds: it is said first.
    let resume = match resume_session(st, ask, &info.tab_id, Some(&agent)) {
        Ok(resume) => Ok(resume),
        Err(reason) if supported && reason == NO_CONVERSATION => Err(reason),
        Err(reason) => return Err(reason),
    };
    // Ruling 18: a supported harness that isn't installed, or whose conversation is gone, gives the shell its place.
    if supported && let Some(why) = not_installed(st, info, &agent) {
        return Ok(Pick::Shell(NoHarness::NotInstalled(why)));
    }
    let Ok(resume) = resume else {
        return Ok(Pick::Shell(NoHarness::Lost(name)));
    };
    let launched = info.agent.as_deref() == Some(agent.as_str());
    if supported && !launched {
        match resume {
            // Ruling 19: a shell tab ran the harness, but no conversation was recorded for the tab, so there is none to
            // bring back, and the harness's own "continue the last one" could bring back another tab's. A tab launched as
            // the harness keeps its continue, as before: the ruling names a shell tab, and that start carries its mode
            // and preset.
            Resume::Last => return Ok(Pick::Shell(NoHarness::None)),
            // Ruling 35: the conversation recorded for the shell tab has no file left (a Codex rollout, a Claude Code or
            // an Antigravity transcript): it falls under ruling 18, and a fresh start is never brought back in its place.
            Resume::Fresh => return Ok(Pick::Shell(NoHarness::Lost(name))),
            Resume::Session(_) => {}
        }
    }
    let place = harness_starts_in(st, info, &agent, ask)?;
    Ok(Pick::Harness { agent, resume, place })
}

/// Whether `dir` shows as recorded, unchecked: what only shows the command (`Ask::IfRunning`) never reads a WSL
/// distro's share nor asks WSL (ruling 1 of issuecomment-7624903659 on #437), so a directory on a share, or any
/// directory of a WSL tab, is shown as it was recorded, and the click (`Ask::Distro`) checks it before anything starts.
pub(super) fn quiet(st: &AppState, info: &SessionInfo, dir: &str, ask: Ask) -> bool {
    let wsl_tab = || {
        st.profiles_snapshot()
            .profiles
            .iter()
            .any(|p| p.id == info.profile_id && p.family == ShellFamily::Wsl)
    };
    ask == Ask::IfRunning && (crate::wsl::share_distro(dir).is_some() || wsl_tab())
}

/// Whether the tab's directory `dir` is on a mapped network drive, by its drive's type alone
/// (`AppState::drive_is_remote_fn`), with nothing read on the share: a network location for the bar and the click alike
/// (ADR 0008, the owner's rulings 43 and 44). The drive is the one of the path this PC would open, so a Git Bash or WSL
/// spelling of it is judged as that path (`place::on_network_drive`, ruling 48). A local drive or a Dev Drive is none.
pub(super) fn on_network_drive(st: &AppState, info: &SessionInfo, dir: &str) -> bool {
    super::place::on_network_drive(st, info, dir)
}

/// The shell, in `place` (the launch directory when the one it would start in is gone or a network location, and said),
/// after `said`, what the bar says first when the shell starts in a harness's place.
fn shell_in(place: StartsIn, said: Option<String>) -> Plan {
    let instead = place.instead_of.as_ref().map(|u| u.note(place.dir.is_some()));
    let note = match (said, instead) {
        (Some(said), Some(instead)) => Some(format!("{said} {instead}")),
        (said, instead) => said.or(instead),
    };
    Plan {
        starts: Starts::Shell,
        gone: place.instead_of.as_ref().and_then(Unusable::gone),
        dir: place.dir,
        note,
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
    super::sessions::resolve_with(
        st,
        Some(&info.profile_id),
        agent,
        None,
        plan.target(),
        mode_of(info, plan),
        info.preset.as_deref().filter(|_| launched),
        true,
        info.elevated,
    )
    .await
}

/// The mode `plan` starts the stopped tab `info`'s harness in: the one the tab was launched with when it is the
/// launched one (Manual for an administrator agent), else none.
fn mode_of(info: &SessionInfo, plan: &Plan) -> Option<stackade_protocol::api::SessionMode> {
    let agent = plan.agent();
    let launched = agent.is_some() && agent == info.agent.as_deref();
    agent.and_then(|agent| super::sessions::launch_mode(info.elevated, Some(agent), info.mode.filter(|_| launched)))
}

/// How a Resume of `session` picks up its conversation, as the bar says it.
fn form_of(session: &Resume) -> stackade_protocol::api::ResumeForm {
    use stackade_protocol::api::ResumeForm;
    match session {
        Resume::Session(_) => ResumeForm::ById,
        Resume::Last => ResumeForm::ContinueLast,
        Resume::Fresh => ResumeForm::Fresh,
    }
}

/// What the bar shows for `plan` on the stopped tab `info`, started as `run`: the one the route answers and the click
/// compares with what the bar showed (the owner's ruling 17).
pub(super) fn shown(
    info: &SessionInfo,
    plan: &Plan,
    run: &super::sessions::Resolved,
) -> stackade_protocol::api::ResumePlan {
    use stackade_protocol::api::{ResumePlan, ResumeStart};
    let start = match (&plan.starts, run.bare_command()) {
        (Starts::Harness { agent, resume }, Some(command)) => ResumeStart::Harness {
            harness: agent.clone(),
            command: command.to_string(),
            form: form_of(resume),
            mode: mode_of(info, plan),
        },
        _ => ResumeStart::Shell {
            profile: run.profile_name.clone(),
        },
    };
    ResumePlan {
        start,
        directory: plan.dir.as_ref().map(|(_, shown)| shown.clone()),
        gone: plan.gone.clone(),
        note: plan.note.clone(),
    }
}

/// What a live tab's Resume plan says, whatever runs in it: it has none (the owner's decision of 2026-12-25, #607).
const LIVE: &str = "This terminal is still running, so resume a conversation from History instead.";

/// `GET /v1/sessions/{tab}/resume-plan`: what Resume on the tab will run, for the bar to show before the click. A WSL
/// distro is asked about a transcript's path only while it runs, as for every shown command (`Ask::IfRunning`). A live
/// tab has no plan (`LIVE`).
pub async fn resume_plan(
    axum::extract::State(st): axum::extract::State<AppState>,
    axum::extract::Path(tab): axum::extract::Path<String>,
) -> axum::response::Response {
    answer_plan(&st, &tab, Ask::IfRunning).await
}

/// `POST /v1/sessions/{tab}/resume-plan/recheck`: the bar's "Check again" (the owner's ruling 46 on #410). Drops what
/// Resume clicks found for the tab that the bar can't read (`ClickFound`), checks the plan again as a click does,
/// asking a WSL distro and reading what the bar doesn't, keeps what that check finds, and answers the fresh plan as
/// `GET .../resume-plan` does (a plan, or 409 with the reason there is none). It starts and types nothing. It sits behind
/// the token, which never starts an administrator tab (`sessions::start_door`), so it refuses one as the token's Restart
/// does, before it reads or drops anything of it (stackade-reviewer's Minor 2 on `b97c8398`).
pub async fn recheck(
    axum::extract::State(st): axum::extract::State<AppState>,
    axum::extract::Path(tab): axum::extract::Path<String>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    match recheck_as(&st, &tab, false).await {
        Ok(plan) => axum::Json(plan).into_response(),
        Err(refusal) => refusal.into_response(),
    }
}

/// "Check again" for the tab `tab`: `window` is the trusted door (`Trusted::recheck`, #443), which the window uses for an
/// administrator tab, and the route's `false` refuses one, each by `sessions::start_door` before it reads or drops
/// anything. Nothing else differs between the two.
pub(super) async fn recheck_as(
    st: &AppState,
    tab: &str,
    window: bool,
) -> Result<stackade_protocol::api::ResumePlan, super::sessions::Refusal> {
    if let Some(info) = st.registry().row(tab) {
        super::sessions::start_door(&info, window)?;
    }
    st.registry().forget_click_found(tab);
    plan_of(st, tab, Ask::Distro).await
}

/// The plan for Resume on the tab `tab`, checked as `ask` may, as the route answers it.
async fn answer_plan(st: &AppState, tab: &str, ask: Ask) -> axum::response::Response {
    use axum::response::IntoResponse;
    match plan_of(st, tab, ask).await {
        Ok(plan) => axum::Json(plan).into_response(),
        Err(refusal) => refusal.into_response(),
    }
}

/// The plan for Resume on the tab `tab`, checked as `ask` may, or why there is none (a 404 for no tab, else the reason).
async fn plan_of(
    st: &AppState,
    tab: &str,
    ask: Ask,
) -> Result<stackade_protocol::api::ResumePlan, super::sessions::Refusal> {
    use super::sessions::Refusal;
    use stackade_protocol::api::SessionState;
    let st = st.clone();
    let Some(info) = st.registry().row(tab) else {
        return Err(Refusal::not_found());
    };
    if info.state == SessionState::Running {
        return Err(Refusal::reason(LIVE));
    }
    if let Some(reason) = super::sessions::profile_removed(&st, &info) {
        return Err(Refusal::reason(reason));
    }
    let plan = plan_blocking(&st, &info, ask).await.map_err(Refusal::reason)?;
    // The click refuses it too (`sessions::resume_as`): the bar says where the conversation runs before it (#662).
    let conversation = plan.resume().conversation(plan.agent());
    if let Some(reason) = super::outside::runs_elsewhere(&st, conversation, Some(tab)) {
        return Err(Refusal::reason(reason));
    }
    let run = resolve_plan(&st, &info, &plan).await.map_err(Refusal::from)?;
    Ok(shown(&info, &plan, &run))
}

/// `plan` on a blocking thread.
pub(super) async fn plan_blocking(st: &AppState, info: &SessionInfo, ask: Ask) -> Result<Plan, String> {
    let (st, info) = (st.clone(), info.clone());
    match tokio::task::spawn_blocking(move || plan(&st, &info, ask)).await {
        Ok(result) => result,
        Err(err) => Err(err.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stackade_protocol::api::{LayoutDoc, Profile, SavedTab};

    /// stackade-reviewer's Minor on `d99cfc62` (#410): an own agent's conversations are filed under the harness its
    /// program is, by the command that launches it, the first of its commands the search finds (as `sessions::program_of`
    /// starts it). A wrapper listed first that isn't found is not its program, so it doesn't hide the conversation.
    #[test]
    fn an_own_agents_conversation_is_found_by_the_command_that_launches_it() {
        const ID: &str = "019b0000-0000-7000-8000-000000000411";
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let own = serde_json::json!({
            "id": "my-codex", "name": "My Codex", "cli": "My Codex", "mark": "generic",
            "commands": ["my-codex-wrapper", "codex"], "prompt": {"style": "none"}, "continue": ["resume", "--last"],
            "modes": {"manual": []},
        });
        std::fs::write(
            home.path().join("agents.json"),
            serde_json::json!({"version": 1, "agents": [own]}).to_string(),
        )
        .unwrap();
        let cwd = work.path().to_string_lossy().into_owned();
        let tab = SavedTab {
            tab_id: "t1".into(),
            name: "My Codex".into(),
            agent: Some("my-codex".into()),
            profile_id: "ps".into(),
            cwd: cwd.clone(),
            current_dir: None,
            mode: None,
            muted: false,
            elevated: false,
            preset: None,
            harness: Some(Some("my-codex".into())),
            named: None,
            terminal_background: None,
        };
        let layout = LayoutDoc {
            tabs: vec![tab],
            ..Default::default()
        };
        crate::layout::save(home.path(), &layout).unwrap();
        let ps = Profile {
            id: "ps".into(),
            name: "PowerShell".into(),
            command: vec!["pwsh.exe".into()],
            family: ShellFamily::PowerShell,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        };
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), vec![ps])
            .with_agent_path(|command| (command == "codex").then(|| PathBuf::from(r"C:\tools\codex.exe")));
        let rollout = work.path().join(format!("rollout-2026-12-12T10-00-00-{ID}.jsonl"));
        std::fs::write(&rollout, "{}\n").unwrap();
        let body = serde_json::json!({
            "hook_event_name": "SessionStart",
            "session_id": ID,
            "transcript_path": rollout.to_string_lossy(),
            "cwd": cwd,
        });
        st.history().note_event("codex", "t1", &body, 1, None);
        let info = st.registry().row("t1").unwrap();
        assert_eq!(conversation_folder(&st, &info, "my-codex"), Some(cwd));
    }

    /// #410, the owner's rulings 43, 44 and 47: a reported directory on a mapped network drive is a network location (ADR
    /// 0008), for the bar and the click alike, by its drive's type alone, never read. The launch directory is one the
    /// person chose, so Resume opens it on such a drive all the same (ruling 47): the bar takes it as there, unread
    /// (ruling 43), and only the click reads it. Here it is gone, so the bar offers the shell there and the click finds
    /// it gone. The temp folder's drive stands for the mapped one (`temp_drive_is_remote`), so nothing reads a real
    /// network drive.
    #[tokio::test]
    async fn a_stopped_tabs_launch_directory_on_a_mapped_network_drive_is_opened_and_its_last_one_is_not() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        std::fs::create_dir(work.path().join("project")).unwrap();
        std::fs::create_dir(work.path().join("launch")).unwrap();
        let project = work.path().join("project").to_string_lossy().into_owned();
        let launch = work.path().join("launch").to_string_lossy().into_owned();
        let launch = launch.as_str();
        let gone = project.clone();
        let tab = SavedTab {
            tab_id: "t1".into(),
            name: "PowerShell".into(),
            agent: None,
            profile_id: "ps".into(),
            cwd: launch.into(),
            current_dir: Some(gone.clone()),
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
        let ps = Profile {
            id: "ps".into(),
            name: "PowerShell".into(),
            command: vec!["stackade-no-such-shell-410.exe".into()],
            family: ShellFamily::PowerShell,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        };
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), vec![ps])
            .with_drive_is_remote(super::temp_drive_is_remote);
        let info = st.registry().row("t1").unwrap();
        let shell_where = |plan: Result<Plan, String>| {
            plan.map(|plan| {
                (
                    matches!(plan.starts, Starts::Shell),
                    plan.dir.map(|(_, shown)| shown),
                    plan.note,
                )
            })
        };
        let bar = shell_where(plan_blocking(&st, &info, Ask::IfRunning).await);
        std::fs::remove_dir(launch).unwrap();
        let unread = shell_where(plan_blocking(&st, &info, Ask::IfRunning).await);
        let click = shell_where(plan_blocking(&st, &info, Ask::Distro).await);
        let note = format!(
            "{project} is a network location, which StackADE won't open, so Resume opens the shell in the directory it \
             started in."
        );
        let offered = Ok((true, Some(launch.to_string()), Some(note)));
        assert_eq!(bar, offered);
        assert_eq!(
            unread, offered,
            "the bar read the launch directory on the network drive"
        );
        assert_eq!(
            click,
            Err(format!(
                "{project} is a network location, which StackADE won't open, and the directory it started in, \
                 {launch}, no longer exists."
            ))
        );
    }

    /// The owner's ruling 47 on #410 for a tab that never moved: it has only its launch directory, the person's choice,
    /// so Resume opens it on a mapped network drive, the bar and the click alike, with nothing to say.
    #[tokio::test]
    async fn a_tab_that_never_moved_opens_its_launch_directory_on_a_mapped_network_drive() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let launch = work.path().to_string_lossy().into_owned();
        let tab = SavedTab {
            tab_id: "t1".into(),
            name: "PowerShell".into(),
            agent: None,
            profile_id: "ps".into(),
            cwd: launch.clone(),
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
        let ps = Profile {
            id: "ps".into(),
            name: "PowerShell".into(),
            command: vec!["stackade-no-such-shell-410.exe".into()],
            family: ShellFamily::PowerShell,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        };
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), vec![ps])
            .with_drive_is_remote(super::temp_drive_is_remote);
        let info = st.registry().row("t1").unwrap();
        let shell_where = |plan: Result<Plan, String>| {
            plan.map(|plan| {
                (
                    matches!(plan.starts, Starts::Shell),
                    plan.dir.map(|(_, shown)| shown),
                    plan.note,
                )
            })
        };
        let bar = shell_where(plan_blocking(&st, &info, Ask::IfRunning).await);
        let click = shell_where(plan_blocking(&st, &info, Ask::Distro).await);
        let opened = Ok((true, Some(launch), None));
        assert_eq!(bar, opened, "the bar");
        assert_eq!(click, opened, "the click");
    }

    /// stackade-reviewer's Important 1 on `b97c8398` (#410, the owner's rulings 44 and 48): the drive judged is the one
    /// the recorded directory opens through, never its text, so a Git Bash `/<drive>/…` on a mapped network drive is a
    /// network location too. The bar and the click never read it: both offer the shell in the launch directory with
    /// ruling 20's sentence. The directory is there, so a read would have opened it.
    #[tokio::test]
    async fn a_git_bash_directory_on_a_mapped_network_drive_is_a_network_location() {
        a_linux_spelling_on_a_mapped_network_drive_is_a_network_location(ShellFamily::Posix, |drive, rest| {
            format!("/{drive}/{rest}")
        })
        .await;
    }

    /// Important 1 for a WSL tab's `/mnt/<drive>/…`, which the bar takes as recorded for any other directory.
    #[tokio::test]
    async fn a_wsl_directory_on_a_mapped_network_drive_is_a_network_location() {
        a_linux_spelling_on_a_mapped_network_drive_is_a_network_location(ShellFamily::Wsl, |drive, rest| {
            format!("/mnt/{drive}/{rest}")
        })
        .await;
    }

    /// A stopped shell tab of `family`, launched in one folder and stopped in another, which it reported as `spell`
    /// writes it (given the drive letter and the rest of the path): its plan, at the bar and at the click, is the shell
    /// in the launch directory, with ruling 20's sentence for the spelling reported. The temp folder's drive stands for
    /// the mapped one.
    async fn a_linux_spelling_on_a_mapped_network_drive_is_a_network_location(
        family: ShellFamily,
        spell: impl Fn(&str, &str) -> String,
    ) {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        std::fs::create_dir(work.path().join("project")).unwrap();
        std::fs::create_dir(work.path().join("launch")).unwrap();
        let text = work.path().join("project").to_string_lossy().replace('\\', "/");
        let (drive, rest) = text.split_once(":/").unwrap();
        let reported = spell(&drive.to_ascii_lowercase(), rest);
        let launch = work.path().join("launch").to_string_lossy().into_owned();
        let tab = SavedTab {
            tab_id: "t1".into(),
            name: "Shell".into(),
            agent: None,
            profile_id: "sh".into(),
            cwd: launch.clone(),
            current_dir: Some(reported.clone()),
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
        let sh = Profile {
            id: "sh".into(),
            name: "Shell".into(),
            command: vec!["stackade-no-such-shell-410.exe".into()],
            family,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        };
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), vec![sh])
            .with_drive_is_remote(super::temp_drive_is_remote);
        let info = st.registry().row("t1").unwrap();
        let shell_where = |plan: Result<Plan, String>| {
            plan.map(|plan| {
                (
                    matches!(plan.starts, Starts::Shell),
                    plan.dir.map(|(_, shown)| shown),
                    plan.note,
                )
            })
        };
        let bar = shell_where(plan_blocking(&st, &info, Ask::IfRunning).await);
        let click = shell_where(plan_blocking(&st, &info, Ask::Distro).await);
        let note = format!(
            "{reported} is a network location, which StackADE won't open, so Resume opens the shell in the directory \
             it started in."
        );
        let offered = Ok((true, Some(launch), Some(note)));
        assert_eq!(bar, offered, "the bar");
        assert_eq!(click, offered, "the click");
    }

    /// A state with the stopped shell tab `t1` of a profile of `family` that runs `command`, launched in `launch` and last
    /// in `current`.
    fn stopped_shell(
        home: &std::path::Path,
        family: ShellFamily,
        command: &[&str],
        launch: &str,
        current: &str,
    ) -> AppState {
        let tab = SavedTab {
            tab_id: "t1".into(),
            name: "Shell".into(),
            agent: None,
            profile_id: "sh".into(),
            cwd: launch.into(),
            current_dir: Some(current.into()),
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
        crate::layout::save(home, &layout).unwrap();
        let sh = Profile {
            id: "sh".into(),
            name: "Shell".into(),
            command: command.iter().map(|word| word.to_string()).collect(),
            family,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        };
        AppState::new("t".into(), 1, Vec::new(), home.to_path_buf(), vec![sh])
    }

    /// `dir` as a Git Bash (`/c/…`) and a WSL shell (`/mnt/c/…`) spell it, each with its family.
    #[cfg(windows)]
    fn spellings(dir: &std::path::Path) -> [(ShellFamily, String); 2] {
        let text = dir.to_string_lossy().replace('\\', "/");
        let (drive, rest) = text.split_once(":/").unwrap();
        let drive = drive.to_ascii_lowercase();
        [
            (ShellFamily::Posix, format!("/{drive}/{rest}")),
            (ShellFamily::Wsl, format!("/mnt/{drive}/{rest}")),
        ]
    }

    /// #677: `App` and `app` are two directories in a WSL distro, so a tab launched in the first that stopped in the second
    /// resumes in the second, the one its bar shows: a distro's own at the bar, which reads neither, and one on a drive at
    /// the click, which opens it there.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_linux_directory_that_differs_from_the_launch_one_in_case_is_where_resume_goes() {
        const NO_SHELL: &str = "stackade-no-such-shell-677.exe";
        let home = tempfile::tempdir().unwrap();
        let command = ["wsl.exe", "-d", "NoSuchDistro677"];
        let st = stopped_shell(home.path(), ShellFamily::Wsl, &command, "/home/u/App", "/home/u/app");
        let info = st.registry().row("t1").unwrap();
        let bar = plan_blocking(&st, &info, Ask::IfRunning).await.map(|plan| plan.dir);
        let app = (PathBuf::from("/home/u/app"), "/home/u/app".to_string());
        assert_eq!(bar, Ok(Some(app)), "the bar");

        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let dir = work.path().join("app");
        std::fs::create_dir(&dir).unwrap();
        let [_, (family, reported)] = spellings(&dir);
        let launch = reported.strip_suffix("app").unwrap().to_string() + "App";
        let st = stopped_shell(home.path(), family, &[NO_SHELL], &launch, &reported);
        let info = st.registry().row("t1").unwrap();
        let click = plan_blocking(&st, &info, Ask::Distro).await.map(|plan| plan.dir);
        assert_eq!(click, Ok(Some((dir, reported))), "the click");
    }

    /// #677, the owner's ruling 47: the launch directory as Git Bash or WSL spells it is the person's choice too. A tab that
    /// never left it resumes there from a mapped network drive, the bar and the click alike, with nothing to say, and once
    /// it is gone the click names it once. The path opened is the launch directory's own.
    #[cfg(windows)]
    #[tokio::test]
    async fn the_launch_directory_in_a_shells_own_spelling_is_the_launch_directory() {
        let work = tempfile::tempdir().unwrap();
        let launch = work.path().join("launch");
        for (family, reported) in spellings(&launch) {
            std::fs::create_dir(&launch).unwrap();
            let home = tempfile::tempdir().unwrap();
            let command = ["stackade-no-such-shell-677.exe"];
            let st = stopped_shell(home.path(), family, &command, launch.to_str().unwrap(), &reported)
                .with_drive_is_remote(super::temp_drive_is_remote);
            let info = st.registry().row("t1").unwrap();
            for (place, ask) in [("the bar", Ask::IfRunning), ("the click", Ask::Distro)] {
                let plan = plan_blocking(&st, &info, ask).await;
                assert_eq!(
                    plan.map(|plan| (plan.dir, plan.note)),
                    Ok((Some((launch.clone(), reported.clone())), None)),
                    "{place}: {reported}"
                );
            }
            std::fs::remove_dir(&launch).unwrap();
            let gone = plan_blocking(&st, &info, Ask::Distro).await.map(|plan| plan.dir);
            assert_eq!(gone, Err(format!("Its directory no longer exists: {reported}")));
        }
    }

    /// #553: after StackADE restarts, the tab of a WSL profile that names no distro (`command`) stopped in `/home/u/proj`:
    /// its plan at the bar, then at the click, as (the shell, where, the note), for a tab launched as `agent`, with a
    /// conversation recorded in that directory when `recorded`.
    async fn plans_after_a_restart(
        command: &[&str],
        agent: Option<&str>,
        recorded: bool,
        launch: &str,
    ) -> Vec<Result<(bool, Option<String>, Option<String>), String>> {
        const ID: &str = "abc-553";
        let home = tempfile::tempdir().unwrap();
        let claude_home = tempfile::tempdir().unwrap();
        let tab = SavedTab {
            tab_id: "t1".into(),
            name: "WSL".into(),
            agent: agent.map(str::to_string),
            profile_id: "wsl".into(),
            cwd: launch.into(),
            current_dir: Some("/home/u/proj".into()),
            mode: None,
            muted: false,
            elevated: false,
            preset: None,
            harness: Some(agent.map(str::to_string)),
            named: None,
            terminal_background: None,
        };
        let layout = LayoutDoc {
            tabs: vec![tab],
            ..Default::default()
        };
        crate::layout::save(home.path(), &layout).unwrap();
        let wsl = Profile {
            id: "wsl".into(),
            name: "WSL".into(),
            command: command.iter().map(|word| word.to_string()).collect(),
            family: ShellFamily::Wsl,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: false,
        };
        // A default distro is known, and is never taken for the tab's.
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), vec![wsl])
            .with_agent_check(|_| true)
            .with_tab_path(|| None)
            .with_running_distros(Vec::new)
            .with_default_distro(|| Some("NoSuchDistro553".into()))
            .with_default_distro_now(|| Some("NoSuchDistro553".into()));
        if recorded {
            let folder = claude_home.path().join("projects").join("-home-u-proj");
            std::fs::create_dir_all(&folder).unwrap();
            let file = folder.join(format!("{ID}.jsonl"));
            std::fs::write(&file, "{}\n").unwrap();
            let body = serde_json::json!({
                "hook_event_name": "SessionStart",
                "session_id": ID,
                "transcript_path": file.to_string_lossy(),
                "cwd": "/home/u/proj",
            });
            st.history().note_event("claude", "t1", &body, 1, None);
        }
        let info = st.registry().row("t1").unwrap();
        assert_eq!(info.current_dir.as_deref(), Some("/home/u/proj"));
        let kept = agent.and_then(|agent| conversation_folder(&st, &info, agent));
        assert_eq!(kept.as_deref(), recorded.then_some("/home/u/proj"));
        let mut plans = Vec::new();
        for ask in [Ask::IfRunning, Ask::Distro] {
            let plan = plan_blocking(&st, &info, ask).await;
            plans.push(plan.map(|plan| {
                let shell = matches!(plan.starts, Starts::Shell);
                (shell, plan.dir.map(|(_, shown)| shown), plan.note)
            }));
        }
        plans
    }

    /// #553, as the owner's ruling 32 has it for a directory with no Windows form: a stopped tab in a directory of a distro
    /// StackADE can't tell opens the shell where the tab started, and the bar says so before the click. A harness never
    /// starts there in its place, neither its conversation nor its "continue the last one".
    #[cfg(windows)]
    #[tokio::test]
    async fn a_directory_of_a_distro_that_cant_be_told_gives_the_shell_where_the_tab_started() {
        let work = tempfile::tempdir().unwrap();
        let launch = work.path().to_string_lossy().into_owned();
        let note = "StackADE can't tell where /home/u/proj is on this PC, so the shell opens where the tab started.";
        let offered = Ok((true, Some(launch.clone()), Some(note.to_string())));
        let cases = [
            ("a shell", None, false),
            ("a recognised harness", Some("aider"), false),
            ("a harness with no conversation recorded", Some("claude"), false),
            ("a harness with one", Some("claude"), true),
        ];
        // All of them at once, so a failure shows what each one gave.
        let mut given = Vec::new();
        for (case, agent, recorded) in cases {
            given.push((
                case,
                plans_after_a_restart(&["wsl.exe"], agent, recorded, &launch).await,
            ));
        }
        let bar_and_click = || vec![offered.clone(), offered.clone()];
        assert_eq!(given, cases.map(|(case, ..)| (case, bar_and_click())));
    }

    /// The same tab on a profile that names its distro is resumed in its directory, which the bar shows unread.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_directory_of_the_distro_its_profile_names_is_where_the_bar_says_resume_goes() {
        let work = tempfile::tempdir().unwrap();
        let launch = work.path().to_string_lossy().into_owned();
        let there = || Some("/home/u/proj".to_string());
        // The click lists the installed distros: here WSL names none, so it reads no share.
        let plans = |agent: Option<&'static str>| {
            let launch = launch.clone();
            super::super::files::fake_wsl::with(
                |_| None,
                move || {
                    let command = ["wsl.exe", "-d", "NoSuchDistro553"];
                    std::thread::spawn(move || {
                        let runtime = tokio::runtime::Runtime::new().unwrap();
                        runtime.block_on(plans_after_a_restart(&command, agent, false, &launch))
                    })
                    .join()
                    .unwrap()
                },
            )
        };
        assert_eq!(plans(None)[0], Ok((true, there(), None)), "a shell");
        assert_eq!(plans(Some("claude"))[0], Ok((false, there(), None)), "a harness");
    }

    /// #410, the owner's ruling 41 (stackade-reviewer's Important 2 on `9bc7a698`), the reboot case: a Claude Code
    /// tab's conversation ran in a WSL distro, and its transcript was deleted while the distro was stopped. The bar never
    /// asks a stopped distro, so it shows the by-id Resume; the click asks it, finds the file missing and refuses under
    /// ruling 17. The core remembers that for the tab, so the next bar shows the true plan, still asking nothing, and a
    /// click that sends it is not refused as changed. (Before, every click refused.)
    #[tokio::test]
    async fn a_conversation_file_a_click_found_missing_is_the_next_bars_plan() {
        use crate::history::follow::fake;
        const USER: &str = "reboot-410";
        const ID: &str = "abc-410";
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let claude_home = tempfile::tempdir().unwrap();
        fake::link_to(USER, claude_home.path());
        let folder = claude_home.path().join("projects").join(format!("-home-{USER}-proj"));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(format!("{ID}.jsonl"));
        std::fs::write(&file, "{}\n").unwrap();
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
            harness: Some(Some("claude".into())),
            named: None,
            terminal_background: None,
        };
        let layout = LayoutDoc {
            tabs: vec![tab],
            ..Default::default()
        };
        crate::layout::save(home.path(), &layout).unwrap();
        // The tab's shell is no program on this PC, so a start the plan let through still starts nothing.
        let ps = Profile {
            id: "ps".into(),
            name: "PowerShell".into(),
            command: vec!["stackade-no-such-shell-410.exe".into()],
            family: ShellFamily::PowerShell,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        };
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), vec![ps])
            .with_agent_check(|_| true)
            .with_agent_path(|command| Some(PathBuf::from(command)))
            .with_links(fake::links())
            .with_running_distros(Vec::new);
        let body = serde_json::json!({
            "hook_event_name": "SessionStart",
            "session_id": ID,
            "transcript_path": fake::transcript(USER, ID),
            "cwd": work.path().to_string_lossy(),
        });
        st.history().note_event("claude", "t1", &body, 1, Some(fake::DISTRO));
        std::fs::remove_file(&file).unwrap();
        let info = st.registry().row("t1").unwrap();
        let bar = || async {
            let plan = plan_blocking(&st, &info, Ask::IfRunning).await.unwrap();
            let run = resolve_plan(&st, &info, &plan).await.unwrap();
            shown(&info, &plan, &run)
        };
        let click = |shown| async {
            let req = super::super::sessions::ResumeRequest {
                cols: 80,
                rows: 24,
                shown: Some(shown),
                terminal_background: None,
            };
            match super::super::sessions::resume_as(&st, "t1".into(), req, false).await {
                Ok(_) => "started".to_string(),
                Err(refusal) => refusal.into_text(),
            }
        };
        let first = bar().await;
        let asked = fake::asked(USER);
        let refused = click(first.clone()).await;
        let second = bar().await;
        let asked_again = fake::asked(USER);
        let after = click(second.clone()).await;
        let form = |plan: &stackade_protocol::api::ResumePlan| match &plan.start {
            stackade_protocol::api::ResumeStart::Harness { form, .. } => Some(*form),
            _ => None,
        };
        use stackade_protocol::api::ResumeForm;
        assert_eq!(form(&first), Some(ResumeForm::ById), "{first:?}");
        assert_eq!(asked, 0, "the bar asked the stopped distro");
        assert_eq!(refused, super::super::sessions::PLAN_CHANGED);
        assert_eq!(form(&second), Some(ResumeForm::Fresh), "{second:?}");
        assert_eq!(asked_again, 1, "only the click asked the distro");
        assert_ne!(after, super::super::sessions::PLAN_CHANGED);
    }

    /// stackade-reviewer's Important 2 on `b97c8398` (#410, the owner's ruling 46): "Check again" drops every finding of
    /// the tab's clicks, not only the ones its own check reads again. A click on a stopped WSL tab finds its last
    /// directory and its launch directory gone, and both are made again. The recheck opens the shell in the last one, so
    /// it never reads the launch one, whose finding goes all the same. The same at the token's door and, for an
    /// administrator tab, at the window's (#443).
    #[tokio::test]
    async fn a_recheck_drops_the_findings_its_own_check_does_not_read_again() {
        for administrator in [false, true] {
            let home = tempfile::tempdir().unwrap();
            let work = tempfile::tempdir().unwrap();
            let (launch, project) = (work.path().join("launch"), work.path().join("project"));
            std::fs::create_dir(&launch).unwrap();
            std::fs::create_dir(&project).unwrap();
            let cwd = launch.to_string_lossy().into_owned();
            let text = project.to_string_lossy().replace('\\', "/");
            let (drive, rest) = text.split_once(":/").unwrap();
            let linux = format!("/mnt/{}/{rest}", drive.to_ascii_lowercase());
            let tab = SavedTab {
                tab_id: "t1".into(),
                name: "WSL".into(),
                agent: None,
                profile_id: "wsl".into(),
                cwd: cwd.clone(),
                current_dir: Some(linux.clone()),
                mode: None,
                muted: false,
                elevated: administrator,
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
            // The tab's shell is no program on this PC, and nothing here starts it.
            let wsl = Profile {
                id: "wsl".into(),
                name: "WSL".into(),
                command: vec!["stackade-no-such-shell-410.exe".into()],
                family: ShellFamily::Wsl,
                cwd: None,
                env: Vec::new(),
                shell_integration: true,
                terminal_theme: None,
                detected: true,
            };
            let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), vec![wsl]);
            let info = st.registry().row("t1").unwrap();
            std::fs::remove_dir(&launch).unwrap();
            std::fs::remove_dir(&project).unwrap();
            let click = plan_blocking(&st, &info, Ask::Distro).await.map(|_| ());
            let found = |dir: &str| st.registry().click_found("t1", dir);
            let kept = (found(&linux), found(&cwd));
            std::fs::create_dir(&launch).unwrap();
            std::fs::create_dir(&project).unwrap();
            let rechecked = recheck_as(&st, "t1", administrator)
                .await
                .map_err(super::super::sessions::Refusal::into_text);
            assert!(click.is_err(), "the click found both gone");
            let gone = Some(ClickFound::Gone);
            assert_eq!(kept, (gone.clone(), gone), "the click's findings");
            let answer = rechecked.unwrap();
            assert_eq!(answer.directory.as_deref(), Some(linux.as_str()), "{answer:?}");
            assert_eq!(found(&linux), None, "administrator {administrator}: read again");
            assert_eq!(
                found(&cwd),
                None,
                "administrator {administrator}: dropped, though not read again"
            );
        }
    }
}
