//! The sidebar's shell panel: one pty of its own, kept out of the tab list and out of layout.json
//! (it has no registry row) until "Open in a pane" adopts it as a tab. The registry keeps its agent's turns meanwhile
//! (`Registry::open_panel`), and the row it is adopted as takes them over.

use super::AppState;
use super::files::after_two_separators;
use super::place::{Place, distros_reached, on_network_drive, place_of};
use super::sessions::{folder_for, resolve, spawn_into_map};
use super::terminal_colours::Colours;
use crate::auth;
use crate::history::follow::RUNNING_LIST_WAIT;
use crate::pty::Session;
use crate::registry::{Registry, Relaunch};
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use marshell_protocol::api::{
    CommandState, SessionInfo, SessionState, ShellFamily, ShellPanelRequest, ShellPanelResponse,
};
use serde::Serialize;
use std::sync::Arc;

type ApiError = (StatusCode, String);

/// The generation the panel shell's exit callback carries, and the row gets when the shell is
/// adopted. The panel has no row to restart or resume before that, so one value is enough.
pub(super) const PANEL_GENERATION: u64 = 0;

/// What adopting needs to know about the running panel shell.
pub(super) struct PanelShell {
    tab_id: String,
    profile_id: String,
    /// The profile's name, which becomes the tab's name.
    name: String,
    cwd: String,
    /// The project of `cwd`, worked out once when the shell starts.
    project: String,
    /// The background it started with, for the tab it becomes (`Registry::set_background`).
    background: Option<String>,
}

impl PanelShell {
    /// How the shell runs: a plain shell of its profile, in the folder it started in.
    /// What `open` answers: the shell's id, its folder and the profile it runs.
    fn answer(&self) -> ShellPanelResponse {
        ShellPanelResponse {
            tab_id: self.tab_id.clone(),
            cwd: self.cwd.clone(),
            profile_id: Some(self.profile_id.clone()),
            profile_name: Some(self.name.clone()),
        }
    }

    fn relaunch(&self) -> Relaunch {
        Relaunch {
            elevated: false,
            profile_id: self.profile_id.clone(),
            agent: None,
            cwd: self.cwd.clone(),
            mode: None,
            name: self.name.clone(),
            preset: None,
        }
    }
}

/// What adopting answers: only the tab's id. Only `open` answers with the folder too.
#[derive(Serialize)]
pub struct PanelResponse {
    tab_id: String,
}

/// True while the session is still in the sessions map and its process has not exited.
fn is_alive(st: &AppState, tab_id: &str) -> bool {
    st.session(tab_id).is_some_and(|s| !s.has_exited())
}

/// The answer for the panel shell if it is alive. A stored shell that has exited is forgotten.
fn alive_panel(st: &AppState) -> Option<ShellPanelResponse> {
    let mut panel = st.0.shell_panel.lock().unwrap();
    let answer = panel.as_ref().map(PanelShell::answer)?;
    let tab_id = answer.tab_id.clone();
    if is_alive(st, &tab_id) {
        return Some(answer);
    }
    *panel = None;
    // Its turns went with the process; the exit callback has normally dropped them already.
    st.0.registry.drop_panel(&tab_id);
    // The finished process is no use to anyone; drop it from the map too.
    discard_recording(st, st.remove_session(&tab_id));
    None
}

/// Deletes the recording of a panel session that ends without becoming a tab. The recorder closes
/// its file after the process output ends, and a file that is still open can't be deleted on
/// Windows, so a plain thread waits for the close (never on an async worker). A tab with a row
/// keeps its recording, and a removal error is ignored: retention deletes what is left.
fn discard_recording(st: &AppState, session: Option<Arc<Session>>) {
    let Some(session) = session else { return };
    let Some(path) = session.recording_path() else { return };
    let registry = st.0.registry.clone();
    std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while session.open_recording().is_some() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        if session.open_recording().is_none() && registry.row(session.id()).is_none() {
            let _ = std::fs::remove_file(path);
        }
    });
}

impl AppState {
    /// The id of the panel shell, while there is one. It may have exited since.
    pub(super) fn panel_tab(&self) -> Option<String> {
        self.0.shell_panel.lock().unwrap().as_ref().map(|p| p.tab_id.clone())
    }

    /// A row for the panel's shell while `tab` is its id: no agent, Running, launched in the folder it started in and
    /// in the current directory its reports moved it to (the registry's panel entry follows them).
    /// Locks the panel only to clone the record; builds the row after the lock is dropped.
    pub(super) fn panel_row(&self, tab: &str) -> Option<SessionInfo> {
        let shell = {
            let panel = self.0.shell_panel.lock().unwrap();
            let p = panel.as_ref().filter(|p| p.tab_id == tab)?;
            (p.name.clone(), p.profile_id.clone(), p.cwd.clone(), p.project.clone())
        };
        let (name, profile_id, cwd, project) = shell;
        let current = self.0.registry.current_dir(tab).unwrap_or_else(|| cwd.clone());
        Some(SessionInfo {
            tab_id: tab.to_string(),
            name,
            agent: None,
            harness: None,
            profile_id,
            subfolder: crate::projects::reported_subfolder(&current, &project),
            current_dir: Some(current),
            ssh: None,
            cwd,
            project,
            current_project: None,
            mode: None,
            preset: None,
            state: SessionState::Running,
            command: CommandState::Unknown,
            paused: false,
            foreground: None,
            live: None,
            activity: None,
            status_note: None,
            muted: false,
            elevated: false,
            attention: None,
            stuck: None,
            ports: Vec::new(),
            script: None,
            setup: None,
            references: None,
            turns: Default::default(),
        })
    }

    /// Whether the panel shell is running in a folder `in_folder` accepts.
    pub(crate) fn panel_running_where(&self, in_folder: impl Fn(&str) -> bool) -> bool {
        let panel = self.0.shell_panel.lock().unwrap();
        panel
            .as_ref()
            .is_some_and(|p| in_folder(&p.cwd) && is_alive(self, &p.tab_id))
    }

    /// Takes the panel shell out of the panel (so it is free again) when it started in a folder
    /// `in_folder` accepts, and returns its id. The caller closes the session.
    pub(crate) fn take_panel_where(&self, in_folder: impl Fn(&str) -> bool) -> Option<String> {
        let mut panel = self.0.shell_panel.lock().unwrap();
        if !panel.as_ref().is_some_and(|p| in_folder(&p.cwd)) {
            return None;
        }
        let tab_id = panel.take().map(|p| p.tab_id)?;
        drop(panel);
        self.0.registry.drop_panel(&tab_id);
        // The caller closes the session, which is never adopted from here.
        discard_recording(self, self.session(&tab_id));
        Some(tab_id)
    }
}

/// The directory the listed tab `tab` is in now, when the core may open it for a new panel. A reported directory is
/// untrusted (ADR 0008), so it goes through the side pane's place, off the async workers (#503): None for a tab that
/// isn't listed, one on another machine over `ssh`, and a directory that is gone, on the network or has no form this PC
/// opens. The panel then starts where it would without this, in the folder the request names.
async fn tab_directory(st: &AppState, tab: String, family: ShellFamily) -> Option<String> {
    let row = st.0.registry.row(&tab)?;
    let asker = st.clone();
    tokio::task::spawn_blocking(move || start_directory(&asker, &row, family, &place_of))
        .await
        .ok()
        .flatten()
}

/// `tab_directory` for the row `row`, with the panel's shell of `family` and the `place` the row is read through (a test
/// hands over its own). Blocking: it reads the disk.
fn start_directory(
    st: &AppState,
    row: &SessionInfo,
    family: ShellFamily,
    place: &dyn Fn(&AppState, &SessionInfo) -> Place,
) -> Option<String> {
    // A mapped network drive is a network location by its drive alone, asked before the disk is read (the place
    // doesn't ask it, as Resume's check does not either).
    if row
        .current_dir
        .as_deref()
        .is_some_and(|dir| on_network_drive(st, row, dir))
    {
        return None;
    }
    // An automatic start never starts a distro (the owner's ruling 53): the place reads a WSL tab's folders through its
    // distro, and a stopped one starts at the first read, so the distros are asked about first, within a deadline.
    if !distros_run(st, row) {
        return None;
    }
    // Command Prompt can't start in a share (it falls back to the Windows folder), so its panel opens in the launch
    // directory whenever the tab is in one (the owner's ruling 54). A share is judged where the place leads as well:
    // a WSL tab's Linux directory opens through its distro's share.
    let share = |text: &str| after_two_separators(text).is_some();
    if family == ShellFamily::Cmd && row.current_dir.as_deref().is_some_and(share) {
        return None;
    }
    match place(st, row) {
        Place::Open {
            dir, fell_back: None, ..
        } => Some(dir.to_string_lossy().into_owned()).filter(|dir| family != ShellFamily::Cmd || !share(dir)),
        _ => None,
    }
}

/// Whether every WSL distro that reading `row`'s place reaches into runs now, as `wsl --list --running` says, which
/// starts none. A WSL tab whose distro isn't named by its profile is not read at all (`distros_reached`).
fn distros_run(st: &AppState, row: &SessionInfo) -> bool {
    let Some(distros) = distros_reached(st, row) else {
        return false;
    };
    if distros.is_empty() {
        return true;
    }
    let running = st.running_until(std::time::Instant::now() + RUNNING_LIST_WAIT);
    distros
        .iter()
        .all(|distro| running.iter().any(|name| name.eq_ignore_ascii_case(distro)))
}

/// Puts the folder the request named, which the panel didn't start in, among the recent projects, as the start would
/// have. A failure is logged, as the start's is.
async fn record_named(st: &AppState, folder: String) {
    let home = st.0.home.clone();
    let recorded = tokio::task::spawn_blocking(move || {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        crate::projects::record(&home, std::path::Path::new(&folder), now_ms)
    })
    .await;
    if let Ok(Err(err)) = recorded {
        tracing::warn!("could not record the project: {err:#}");
    }
}

/// Starts the default shell in the focused tab's current directory when the request names the tab and the core may open
/// it (`tab_directory`), else in the folder the request names, else the profile's, else the default folder, else home;
/// or returns the one that is already running, with the folder it started in.
/// It never changes folder later: a second call with another folder returns the same shell and its folder.
/// Only a request that names a folder puts it among the recent projects.
pub async fn open(
    State(st): State<AppState>,
    Json(req): Json<ShellPanelRequest>,
) -> Result<Json<ShellPanelResponse>, ApiError> {
    if let Some(answer) = alive_panel(&st) {
        return Ok(Json(answer));
    }
    let run = resolve(&st, None, None, None, None, None, None).await?;
    // An empty folder is no folder, as it is for the start folder below.
    let named = req.cwd.as_deref().is_some_and(|c| !c.is_empty());
    let current = match req.tab_id {
        Some(tab) => tab_directory(&st, tab, run.family).await,
        None => None,
    };
    // Only a folder the request named becomes a recent project: not the tab's reported directory the panel starts in.
    let moved = current.is_some();
    let asked = req.cwd.clone();
    let cwd = folder_for(&st, &run, current.or(req.cwd)).await;
    let tab_id = auth::new_id("t");
    let project = {
        let folder = cwd.clone();
        tokio::task::spawn_blocking(move || crate::projects::project_of(&folder))
            .await
            .unwrap_or_else(|_| cwd.clone())
    };
    let colours = Colours::sent(req.terminal_background.as_deref(), None);
    let shell = PanelShell {
        tab_id: tab_id.clone(),
        profile_id: run.profile_id.clone(),
        name: run.profile_name.clone(),
        cwd: cwd.clone(),
        project,
        background: colours.background().map(str::to_string),
    };
    spawn_into_map(
        &st,
        &tab_id,
        PANEL_GENERATION,
        run,
        None,
        cwd,
        (req.cols, req.rows),
        colours,
        true,
        false,
        named && !moved,
    )
    .await?;
    if named && moved {
        record_named(&st, asked.unwrap_or_default()).await;
    }
    // Two requests can both start a shell; the first to store its id wins.
    let mut panel = st.0.shell_panel.lock().unwrap();
    if let Some(other) = panel.as_ref().map(PanelShell::answer) {
        if is_alive(&st, &other.tab_id) {
            drop(panel);
            if let Some(extra) = st.remove_session(&tab_id) {
                discard_recording(&st, Some(extra.clone()));
                extra.kill();
            }
            return Ok(Json(other));
        }
        // The stored one has exited: ours replaces it, and the finished process leaves the map.
        st.0.registry.drop_panel(&other.tab_id);
        discard_recording(&st, st.remove_session(&other.tab_id));
    }
    // Under the panel's lock, as adopting is: its agent's reports fold, its current directory follows the shell and its
    // turns count from now, off the list. A report the shell sent before is read here.
    let session = st.session(&tab_id);
    st.0.registry.open_panel(
        &tab_id,
        shell.relaunch(),
        shell.project.clone(),
        PANEL_GENERATION,
        || reported_dir(session.as_deref()),
    );
    let answer = shell.answer();
    *panel = Some(shell);
    Ok(Json(answer))
}

/// Turns the panel shell into a tab at the end of the list, still running. The panel is free again.
pub async fn adopt(State(st): State<AppState>) -> Result<Json<PanelResponse>, ApiError> {
    match take_and_adopt(&st, None) {
        Some(tab_id) => Ok(Json(PanelResponse { tab_id })),
        None => Err((StatusCode::NOT_FOUND, "There is no shell in the panel.".to_string())),
    }
}

/// Takes the panel shell out of the panel and registers it as a tab, in one critical section, so
/// when the route and the foreground watcher both try, exactly one adopts and the other gets None.
/// With `only`, the panel is taken only while it is still that shell: the watcher's reading may be
/// older than the panel it finds. None also when the shell has already exited.
pub(super) fn take_and_adopt(st: &AppState, only: Option<&str>) -> Option<String> {
    let mut panel = st.0.shell_panel.lock().unwrap();
    if only.is_some_and(|only| panel.as_ref().is_none_or(|p| p.tab_id != only)) {
        return None;
    }
    let shell = panel.take()?;
    let Some(session) = st.session(&shell.tab_id).filter(|s| !s.has_exited()) else {
        st.0.registry.drop_panel(&shell.tab_id);
        discard_recording(st, st.remove_session(&shell.tab_id));
        return None;
    };
    // The registry moves the panel's turns into the row in the same critical section that adds it.
    adopt_session(&st.0.registry, &session, shell.relaunch(), shell.project.clone());
    st.0.registry
        .set_background(&shell.tab_id, PANEL_GENERATION, shell.background.as_deref());
    Some(shell.tab_id)
}

/// The directory the shell last reported, if it reported one.
fn reported_dir(session: Option<&Session>) -> Option<String> {
    session?.current_cwd().map(|p| p.to_string_lossy().into_owned())
}

/// Gives a running pty a registry row, in the directory its shell last reported (`Registry::adopt`), so the row does
/// not start where the shell started. If the process exited before the row existed, its exit
/// callback found nothing to mark, so mark the row here. The exit code is read after the row is
/// added: `None` then means the callback has not run yet and will find the row. `project` is the one the shell found
/// when it started: this runs under the panel's lock, where finding it again could wait for WSL (#503).
fn adopt_session(registry: &Registry, session: &Session, relaunch: Relaunch, project: String) {
    let tab_id = session.id().to_string();
    registry.adopt(&tab_id, relaunch, project, PANEL_GENERATION, || {
        reported_dir(Some(session))
    });
    if let Some(code) = session.exit_code() {
        registry.mark_exited(&tab_id, PANEL_GENERATION, code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pty::SpawnSpec;
    use marshell_protocol::api::SessionState;

    #[test]
    fn a_shell_that_exited_before_adoption_is_adopted_as_exited() {
        let argv: Vec<String> = if cfg!(windows) {
            ["cmd", "/c", "exit 3"].map(String::from).to_vec()
        } else {
            ["sh", "-c", "exit 3"].map(String::from).to_vec()
        };
        // No exit callback: it already ran in the race, and found no row to mark.
        let session = Session::spawn(
            "t1".into(),
            SpawnSpec {
                argv,
                cwd: None,
                env: Vec::new(),
                env_remove: Vec::new(),
                env_strip: None,
                cols: 80,
                rows: 24,
                on_exit: None,
                on_mark: None,
                record: None,
                classify: None,
                initial_command: None,
                nonce: None,
                wslenv: vec![],
            },
        )
        .unwrap();
        let start = std::time::Instant::now();
        while session.exit_code().is_none() {
            assert!(start.elapsed() < std::time::Duration::from_secs(10), "it never exited");
            std::thread::sleep(std::time::Duration::from_millis(25));
        }

        let registry = Registry::new();
        let relaunch = Relaunch {
            elevated: false,
            profile_id: "p".into(),
            agent: None,
            cwd: String::new(),
            mode: None,
            name: "Shell".into(),
            preset: None,
        };
        adopt_session(&registry, &session, relaunch, String::new());
        let row = registry.snapshot().sessions.remove(0);
        assert_eq!(row.tab_id, "t1");
        assert_eq!(row.state, SessionState::Exited { code: 3 });
    }

    /// The panel's row (what Files reads for the panel's shell) follows the shell's reports, as a tab's row does.
    #[tokio::test]
    async fn the_panel_row_follows_its_shells_reports() {
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        let shell = PanelShell {
            tab_id: "p".into(),
            profile_id: "pwsh".into(),
            name: "Shell".into(),
            cwd: "C:/work".into(),
            project: "C:/work".into(),
            background: None,
        };
        st.0.registry
            .open_panel("p", shell.relaunch(), shell.project.clone(), PANEL_GENERATION, || None);
        *st.0.shell_panel.lock().unwrap() = Some(shell);
        assert_eq!(st.panel_row("p").unwrap().current_dir.as_deref(), Some("C:/work"));

        st.0.registry.report_dir("p", PANEL_GENERATION, "C:/work/src");
        let row = st.panel_row("p").unwrap();
        assert_eq!(row.cwd, "C:/work");
        assert_eq!(row.current_dir.as_deref(), Some("C:/work/src"));
        assert_eq!(row.subfolder, "src");
    }

    /// A listed tab in `cwd`, now in `current`, as the registry would list it.
    fn tab_in(st: &AppState, cwd: &str, current: &str) -> SessionInfo {
        let shell = PanelShell {
            tab_id: "p".into(),
            profile_id: "pwsh".into(),
            name: "Shell".into(),
            cwd: cwd.into(),
            project: cwd.into(),
            background: None,
        };
        st.0.registry
            .open_panel("p", shell.relaunch(), shell.project.clone(), PANEL_GENERATION, || None);
        *st.0.shell_panel.lock().unwrap() = Some(shell);
        let mut row = st.panel_row("p").unwrap();
        row.current_dir = Some(current.into());
        row
    }

    const SHARE: &str = r"\\wsl.localhost\Ubuntu\home\me";

    /// A place that opens `dir`, whatever the disk says, and counts how often it is asked.
    fn opens(
        dir: &'static str,
        asked: &'static std::sync::atomic::AtomicUsize,
    ) -> impl Fn(&AppState, &SessionInfo) -> Place {
        move |_, _| {
            asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Place::Open {
                dir: dir.into(),
                shown: dir.to_string(),
                fell_back: None,
            }
        }
    }

    /// Ruling 54 on #412: Command Prompt can't start in a share, so its panel opens in the launch directory whenever the
    /// tab is in one, a distro's share included. Any other shell starts there, and a Command Prompt panel starts in a
    /// folder of a drive.
    #[tokio::test]
    async fn a_command_prompt_panel_never_starts_in_a_share() {
        static ASKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new())
            .with_running_distros(|| vec!["Ubuntu".to_string()]);
        let row = tab_in(&st, "C:/work", SHARE);
        assert_eq!(
            start_directory(&st, &row, ShellFamily::Cmd, &opens(SHARE, &ASKED)),
            None
        );
        assert_eq!(
            start_directory(&st, &row, ShellFamily::PowerShell, &opens(SHARE, &ASKED)).as_deref(),
            Some(SHARE)
        );
        // A Linux directory of a WSL tab is a share once the place maps it: the share it opens is judged, not the text.
        let linux = tab_in(&st, "C:/work", "/home/me");
        assert_eq!(
            start_directory(&st, &linux, ShellFamily::Cmd, &opens(SHARE, &ASKED)),
            None
        );
        let drive = tab_in(&st, "C:/work", r"C:\work\src");
        assert_eq!(
            start_directory(&st, &drive, ShellFamily::Cmd, &opens(r"C:\work\src", &ASKED)).as_deref(),
            Some(r"C:\work\src")
        );
    }

    /// Ruling 53 on #412: a tab in a stopped distro's share is never read, so the distro is never started: the place is
    /// not asked at all. The same tab with the distro running is read.
    #[tokio::test]
    async fn a_share_of_a_stopped_distro_is_not_read() {
        static STOPPED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        static RUNNING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let home = tempfile::tempdir().unwrap();
        let stopped = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new())
            .with_running_distros(Vec::new);
        let row = tab_in(&stopped, "C:/work", SHARE);
        assert_eq!(
            start_directory(&stopped, &row, ShellFamily::PowerShell, &opens(SHARE, &STOPPED)),
            None
        );
        assert_eq!(
            STOPPED.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "the place was read"
        );

        let home = tempfile::tempdir().unwrap();
        let running = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new())
            .with_running_distros(|| vec!["ubuntu".to_string()]);
        let row = tab_in(&running, "C:/work", SHARE);
        assert_eq!(
            start_directory(&running, &row, ShellFamily::PowerShell, &opens(SHARE, &RUNNING)).as_deref(),
            Some(SHARE)
        );
        assert_eq!(RUNNING.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// Spellings of a distro's share that Windows reads as one: each of the two leading separators is a `\` or a `/`.
    const SPELLINGS: [&str; 4] = [
        r"\/wsl.localhost\Ubuntu\home\me",
        r"/\wsl.localhost\Ubuntu\home\me",
        "//wsl.localhost/Ubuntu/home/me",
        r"\/wsl$\Ubuntu\home\me",
    ];

    /// A counter that lives as long as the process, for `opens`.
    fn counter() -> &'static std::sync::atomic::AtomicUsize {
        Box::leak(Box::new(std::sync::atomic::AtomicUsize::new(0)))
    }

    /// The share of a stopped distro is never read in any spelling the place opens (round 2 of #412's review): the
    /// distro is found by the place's own parser, so a spelling it opens is one whose distro is asked about first.
    #[tokio::test]
    async fn a_share_of_a_stopped_distro_is_not_read_in_any_spelling() {
        let home = tempfile::tempdir().unwrap();
        let stopped = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new())
            .with_running_distros(Vec::new);
        for spelling in SPELLINGS {
            let asked = counter();
            let row = tab_in(&stopped, "C:/work", spelling);
            assert_eq!(
                start_directory(&stopped, &row, ShellFamily::PowerShell, &opens(spelling, asked)),
                None,
                "{spelling}"
            );
            assert_eq!(
                asked.load(std::sync::atomic::Ordering::SeqCst),
                0,
                "{spelling} was read"
            );
        }
    }

    /// Command Prompt's panel keeps out of a share in any of those spellings too (ruling 54).
    #[tokio::test]
    async fn a_command_prompt_panel_never_starts_in_a_share_in_any_spelling() {
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new())
            .with_running_distros(|| vec!["Ubuntu".to_string()]);
        for spelling in SPELLINGS {
            let row = tab_in(&st, "C:/work", spelling);
            assert_eq!(
                start_directory(&st, &row, ShellFamily::Cmd, &opens(spelling, counter())),
                None,
                "{spelling}"
            );
            // The place maps a WSL tab's Linux directory to the share, in the spelling it gives.
            let linux = tab_in(&st, "C:/work", "/home/me");
            assert_eq!(
                start_directory(&st, &linux, ShellFamily::Cmd, &opens(spelling, counter())),
                None,
                "{spelling}"
            );
            assert_eq!(
                start_directory(&st, &row, ShellFamily::PowerShell, &opens(spelling, counter())).as_deref(),
                Some(spelling)
            );
        }
    }

    /// A tab that runs `ssh` is on another machine: the panel never starts in the directory its own shell was in.
    #[tokio::test]
    async fn an_ssh_tabs_local_directory_is_not_where_the_panel_starts() {
        let home = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let here = folder.path().to_string_lossy().into_owned();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        let mut row = tab_in(&st, &here, &here);
        assert_eq!(
            start_directory(&st, &row, ShellFamily::PowerShell, &place_of).as_deref(),
            Some(here.as_str())
        );
        row.ssh = Some(marshell_protocol::api::SshInfo {
            target: Some(marshell_protocol::api::SshTarget {
                user: Some("me".into()),
                host: "box.example".into(),
                port: None,
            }),
            directory: None,
        });
        assert_eq!(start_directory(&st, &row, ShellFamily::PowerShell, &place_of), None);
    }

    /// #503: the panel's row, and the tab it is adopted as, take the project the panel shell found when it started
    /// (off the async workers), never one found again under the panel's lock: finding one may wait for WSL.
    #[tokio::test]
    async fn the_panel_row_and_its_tab_keep_the_project_found_when_it_started() {
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
        // A folder of no repository, so finding its project again would give the folder itself.
        let shell = PanelShell {
            tab_id: "p".into(),
            profile_id: "pwsh".into(),
            name: "Shell".into(),
            cwd: "C:/repo.invalid/app".into(),
            project: "C:/repo.invalid".into(),
            background: None,
        };
        let (relaunch, project) = (shell.relaunch(), shell.project.clone());
        st.0.registry
            .open_panel("p", relaunch.clone(), project.clone(), PANEL_GENERATION, || None);
        *st.0.shell_panel.lock().unwrap() = Some(shell);
        let row = st.panel_row("p").unwrap();
        assert_eq!(
            (row.project.as_str(), row.subfolder.as_str()),
            ("C:/repo.invalid", "app")
        );
        st.0.registry.adopt("p", relaunch, project, PANEL_GENERATION, || None);
        let tab = st.0.registry.snapshot().sessions.remove(0);
        assert_eq!(
            (tab.project.as_str(), tab.subfolder.as_str()),
            ("C:/repo.invalid", "app")
        );
    }
}
