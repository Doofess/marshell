mod activity;
pub(crate) mod agents;
mod attachments;
mod auto_open;
mod catalog;
mod changes;
mod config;
mod current_project;
mod delivery;
mod diagnostics;
pub(crate) mod doctor;
mod doctor_ext;
mod doctor_instr;
mod doctor_measure;
mod doctor_usage;
mod drafts;
mod events;
pub(crate) mod files;
mod fill;
mod folders;
mod foreground;
pub mod frames;
mod github;
mod guard;
mod history;
mod hook;
pub(crate) mod ignores;
mod instructions;
mod layout;
mod merge;
pub mod opens;
mod outside;
mod permissions;
mod place;
mod ports;
mod profiles;
mod projects;
mod pty_ws;
mod references;
pub(crate) mod reports;
mod resume_plan;
mod save;
mod screenshots;
mod scripts;
mod search;
mod sessions;
mod settings;
mod shell_panel;
mod tasks;
mod terminal_colours;
mod tree;
mod typing;
mod view;

pub use typing::{Refusal as TypingRefusal, Typist};

// A transcript path that leads to `/mnt/<drive>` in a distro is checked for a mapped network drive with it.
pub(crate) use attachments::drive_is_remote;
pub(crate) use files::existing_file as local_file;
// The Changes panel's `gitbox` reads refs and runs git with these.
pub(crate) use files::{links_refused, refused};
/// The text check of `fill`, for the command line to run before it creates a session.
pub use fill::check_text;
pub(crate) use ignores::{Ignores, walk_unignored};
pub(crate) use ignores::{MAX_POINTER_BYTES, common_dir, git_dir, read_capped};

use crate::profiles::detect::{Probe, detect_profiles};
use crate::registry::{Registry, Relaunch};
use crate::{auth, paths, private};
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderName, HeaderValue, Method, header};
use axum::routing::{get, patch, post, put};
use axum::{Json, Router};
use marshell_protocol::api::{Endpoint, Health, LayoutDoc, Platform, Profile, ProfilesDoc, Settings, ShellFamily};
use marshell_protocol::brand;
use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tower_http::cors::{AllowOrigin, CorsLayer};

/// Starts a session in the elevated helper: `(tab id, spec)` to the running session. Production finds the helper
/// next to the app's exe and starts it through UAC; tests inject one that runs on the local pty or fails.
pub type ElevatedSpawner =
    Arc<dyn Fn(String, crate::pty::SpawnSpec) -> anyhow::Result<Arc<crate::pty::Session>> + Send + Sync>;

/// The spawner a real app uses.
fn production_elevated_spawner() -> ElevatedSpawner {
    use crate::pty::elevated::ElevatedError;
    Arc::new(|id, spec| {
        #[cfg(windows)]
        {
            let exe = std::env::current_exe().map_err(|e| anyhow::Error::new(ElevatedError::Io(e)))?;
            let host = crate::bridge::source_next_to(&exe, brand::HOST_BIN)
                .ok_or_else(|| anyhow::Error::new(ElevatedError::Missing))?;
            crate::pty::Session::spawn_elevated(id, spec, &crate::pty::elevated::RunAs, &host)
        }
        #[cfg(not(windows))]
        {
            let _ = (id, spec);
            Err(anyhow::Error::new(ElevatedError::Failed(
                crate::pty::elevated::NON_WINDOWS_COPY.to_string(),
            )))
        }
    })
}

/// Asked to bring Marshell's window forward and select a session's tab.
pub type FocusSink = Arc<dyn Fn(String) + Send + Sync>;

/// Whether Marshell's window is the one in front, asked of the system at each read of the view. It must answer at once
/// from any thread, without waiting on the shell's event loop.
pub type InFront = Arc<dyn Fn() -> bool + Send + Sync>;

#[derive(Clone)]
pub struct CoreConfig {
    /// Usually `paths::home_dir()`; a temp dir in tests.
    pub home: PathBuf,
    /// Webview origins allowed to call the API, e.g. `http://tauri.localhost`.
    pub allowed_origins: Vec<String>,
    /// The folder holding marshell-hook and marshell, next to the app's exe. None in tests: set up then never
    /// copies them.
    pub programs_dir: Option<PathBuf>,
    /// Where the notifier hands what it decided (banners, sounds, flashes). None in tests that don't care:
    /// then no notifier runs.
    pub notify: Option<crate::notify::NotifySink>,
    /// Where `POST /v1/sessions/{tab}/focus` hands the tab. None in tests that don't care: the route then answers 503.
    pub focus: Option<FocusSink>,
    /// Shared by every core the supervisor starts; neither flag is saved to disk.
    pub notify_paused: Arc<AtomicBool>,
    pub window_hidden: Arc<AtomicBool>,
    /// The shell's word on whether the window is in front (`with_window_in_front`). None where there is no window to
    /// ask (the CLI, tests): the webview's report then decides alone.
    pub in_front: Option<InFront>,
    /// The folders of Claude Code's and Codex's conversations, for the importer. None in tests: then no importer runs,
    /// so nothing reads the real `~/.claude` or `~/.codex`.
    pub import: Option<crate::history::import::ImportRoots>,
    /// Whether the Doctor runs its checks once at startup. false in tests: then nothing reads the real CLI folders at
    /// startup, and no CLI is asked for its `--version`.
    pub doctor_on_start: bool,
    /// Marshell's own default folder (`paths::builtin_default_folder()`). None in tests: then this core has none,
    /// makes none, and a start with no folder falls back to the home folder.
    pub default_folder: Option<PathBuf>,
    /// The app is a dev build (`pnpm tauri dev`), so the config service never writes the real CLI configs
    /// (`AppState::with_dev_build`, #307). The app says so; the core never asks `cfg(debug_assertions)`, since every
    /// test is a debug build. false in tests unless a test is about it.
    pub dev_build: bool,
    /// With `dev_build`: `MARSHELL_HOME` names a scratch home (`paths::scratch_home`), as a live check sets it along
    /// with every CLI's home variable, so the fence opens the folders those variables name. false on a plain dev run:
    /// there they name the person's real configs, and the fence refuses them (the owner's ruling, 2026-12-05).
    pub dev_scratch_home: bool,
}

/// The view with a hidden window counted as unfocused: the shell's visibility wins over the webview's last report.
/// So does its word that another window is in front: a focused report the shell's blur overtook on its way in would
/// otherwise count every turn that finishes as seen while nobody looks. `in_front` is asked at each read, so the
/// order of that report and the blur no longer matters. `main_tab` stays as reported: hiding to the tray never
/// releases Mark unread's hold.
fn effective(
    reported: &marshell_protocol::api::UiView,
    hidden: bool,
    in_front: Option<&InFront>,
) -> marshell_protocol::api::UiView {
    let mut view = reported.clone();
    if hidden {
        view.window_focused = false;
        view.visible_tabs.clear();
    }
    // Asked only of a view that would count as focused, so an unfocused window never calls into the shell.
    if view.window_focused && in_front.is_some_and(|in_front| !in_front()) {
        view.window_focused = false;
    }
    view
}

/// `effective` of the channel's current view, for a reader that outlives the call: it holds the channel, the flag and
/// the shell's probe, not the state. Each read borrows the channel only to clone the view.
fn view_reader_of(
    view: tokio::sync::watch::Receiver<marshell_protocol::api::UiView>,
    hidden: Arc<AtomicBool>,
    in_front: Option<InFront>,
) -> impl Fn() -> marshell_protocol::api::UiView + Send + Sync + 'static {
    move || effective(&view.borrow(), hidden.load(Ordering::SeqCst), in_front.as_ref())
}

/// Points the registry's reader at the state's current channel, flag and probe: a builder that swaps one of them must
/// call this, or the registry goes on reading the one the state started with.
fn reread_view_source(inner: &Inner) {
    inner.registry.set_view_source(Arc::new(view_reader_of(
        inner.view.subscribe(),
        inner.window_hidden.clone(),
        inner.in_front.clone(),
    )));
}

/// Runs `<exe> <args>` and returns its exit code and output; `None` when it can't start or times out.
pub type StatusRunner = fn(&Path, &[&str]) -> Option<(i32, String)>;

/// Reads which harness runs in front of a session's shell now, from its processes, as the foreground watcher names one:
/// `Some(None)` none, `None` the processes couldn't be read. Blocking. Tests swap it (`with_foreground_reader`).
pub type ForegroundReader = fn(&crate::agents::manifest::Agents, &crate::pty::Session) -> Option<Option<String>>;

/// Shared server state. Cloning is cheap (one `Arc`).
#[derive(Clone)]
pub struct AppState(Arc<Inner>);

/// When `wsl.exe` last answered for an agent in a distro, and the version it printed (None when none could be read).
type WslVersion = (std::time::Instant, Option<String>);

/// Which of the words a WSL distro's own PATH has: the distro and the words asked for in, the words found out. None is a
/// distro that doesn't answer.
pub type DistroWhich = fn(&str, &[String]) -> Option<Vec<String>>;

/// Where Marshell's hooks go in a WSL distro: its home as a Windows (UNC) path the core can read and write, and the
/// bridge's path as the distro's Linux sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DistroTarget {
    pub home: PathBuf,
    pub bridge: String,
}

/// A WSL tab's distro and where it mounts the Windows drives, or the sentence that says why there is no root.
type MountRoot = (String, Result<String, String>);

/// One tab's mount-root cache. `epoch` counts the tab's removals (`remove_session`), so a read that began in an earlier
/// epoch is told apart when it finishes and stores nothing. Why a counter and not the session: a tab may be asked before
/// it has a session at all.
#[derive(Default)]
struct TabMountRoot {
    epoch: u64,
    remembered: Option<MountRoot>,
}

/// Reads a distro's `/etc/wsl.conf` through its share. Tests swap it, so none reads a real distro.
type WslConfReader = fn(&str) -> std::io::Result<String>;

/// The most of a `wsl.conf` that is read. The file is the distro's own, and it may be a link to something that never ends
/// (`/dev/zero`).
const WSL_CONF_CAP: u64 = 64 * 1024;

/// How long a distro's share may take to give its `wsl.conf`, as `wsl::LIST_TIMEOUT` bounds the other WSL calls.
const WSL_CONF_TIMEOUT: Duration = Duration::from_secs(8);

/// At most `WSL_CONF_CAP` bytes of `reader`, as text.
fn read_conf_capped(reader: impl std::io::Read) -> std::io::Result<String> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    reader.take(WSL_CONF_CAP).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// A distro's `/etc/wsl.conf`, through `\\wsl.localhost\<distro>\etc\wsl.conf`. It starts the distro if it is stopped.
fn read_wsl_conf(distro: &str) -> std::io::Result<String> {
    let path = crate::wsl::to_windows(distro, "/etc/wsl.conf")
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    read_conf_capped(std::fs::File::open(path)?)
}

/// `read(distro)` on a thread of its own, for up to `timeout`: a share that doesn't answer is `TimedOut`, and its thread is
/// left to finish by itself.
fn read_conf_within(read: WslConfReader, distro: &str, timeout: Duration) -> std::io::Result<String> {
    let (send, receive) = std::sync::mpsc::channel();
    let distro = distro.to_string();
    std::thread::spawn(move || drop(send.send(read(&distro))));
    receive
        .recv_timeout(timeout)
        .unwrap_or_else(|_| Err(std::io::ErrorKind::TimedOut.into()))
}

/// How long `wsl.exe --list --running` may take.
const RUNNING_LIST_TIMEOUT: Duration = Duration::from_secs(8);

fn running_distros_of_wsl() -> Vec<String> {
    crate::wsl::list_running(RUNNING_LIST_TIMEOUT)
}

/// The distros of the detected WSL profiles, each once (compared case-insensitively), spelt as the first profile
/// that names it spells it.
fn wsl_distros(doc: &ProfilesDoc) -> Vec<String> {
    let mut distros: Vec<String> = Vec::new();
    for distro in doc
        .profiles
        .iter()
        .filter(|p| matches!(p.family, marshell_protocol::api::ShellFamily::Wsl))
        .filter_map(|p| crate::wsl::distro_of_argv(&p.command))
    {
        if !distros.iter().any(|d| d.to_lowercase() == distro.to_lowercase()) {
            distros.push(distro);
        }
    }
    distros
}

struct Inner {
    token: String,
    host: String,
    allowed_origins: Vec<String>,
    /// Where `profiles.json` lives.
    home: PathBuf,
    /// Where the shell integration scripts were written. None when writing them failed,
    /// so shells start without integration.
    shell_dir: Option<PathBuf>,
    /// The shells found at startup. Detection runs once, not per request; only a second look at a WSL that was too slow
    /// to answer replaces it (`AppState::adopt_detected`).
    detected: RwLock<Vec<Profile>>,
    /// Detected profiles merged with `profiles.json`.
    profiles: Arc<Mutex<ProfilesDoc>>,
    /// The contents of `settings.json`, or the defaults.
    settings: Mutex<Settings>,
    /// The contents of `layout.json`, or the defaults.
    layout: Mutex<LayoutDoc>,
    /// Open and recently closed sessions. Shared with each session's exit callback.
    registry: Arc<Registry>,
    // Kept here so every handler reaches it through one State.
    sessions: Mutex<HashMap<String, Arc<crate::pty::Session>>>,
    /// Tabs a Resume or a Restart is starting a process for. One start per tab at a time, so two
    /// cannot both put a process in `sessions` and leave the first running unseen.
    starting: Mutex<HashSet<String>>,
    /// The sidebar's shell, while there is one. It is in `sessions` but has no registry row.
    shell_panel: Mutex<Option<shell_panel::PanelShell>>,
    /// Wakes the foreground watcher when a command starts, so it does not wait out its second.
    /// An `Arc` so a session's mark callback can hold it without holding the state.
    foreground_wake: Arc<tokio::sync::Notify>,
    /// Whether an agent's command (`claude`, `codex`, `agy`) runs from PATH. Tests swap it; without a swap it is looked up
    /// on the tab PATH (`AppState::agent_finder`).
    agent_on_path: Option<fn(&str) -> bool>,
    /// The file an agent's command runs from PATH, for its setup and version. Tests swap it; without a swap it is looked up
    /// on the tab PATH.
    agent_path: Option<fn(&str) -> Option<PathBuf>>,
    /// The PATH a session's program is looked up on (see `detect::tab_path`). Tests swap it.
    tab_path: fn() -> Option<std::ffi::OsString>,
    /// The program name the foreground watcher takes for `ssh`. Tests swap it for a stand-in's.
    ssh_program: String,
    /// The fresh reading a write to a shell tab is judged by right before it is made (`delivery::harness_read_now`).
    foreground_reader: ForegroundReader,
    /// A test's stand-in shell's program name, which the guarded write takes as a POSIX shell's beside
    /// `typing::POSIX_SHELLS`. `None` outside tests.
    test_shell: Option<String>,
    /// How long the shell has to answer each of Marshell's input keys (`typing::ANSWER_TIMEOUT`). Tests shorten it.
    answer_timeout: std::time::Duration,
    /// Asks a WSL distro (`None`: the default one) for its own host name. Tests swap it.
    wsl_host: fn(Option<&str>) -> Option<String>,
    /// Opens "Open in system terminal"'s console (`outside::open_console`). Tests swap it, so none opens a window.
    open_console: crate::outside::ConsoleOpener,
    /// The consoles that opener started and that still run, per conversation (see `outside::Consoles`).
    consoles: crate::outside::Consoles,
    /// `DEEPSEEK_API_KEY`, read when a DeepSeek session starts or the catalog is built. Tests swap it. The value goes
    /// only into that child's spawn environment.
    deepseek_key: fn() -> Option<String>,
    /// Runs an agent's status command (`claude auth status`, `codex login status`) and returns its exit code and output.
    /// Tests swap it, so none runs a real CLI.
    status_runner: StatusRunner,
    /// Runs one CLI doctor (`claude doctor`, `codex doctor --json`), on Windows or in a distro. Tests swap it, so none
    /// runs a real CLI or `wsl.exe`.
    doctor_runner: doctor::DoctorRunner,
    /// Starts one MCP server and lists its tools ("Measure MCP servers"). Tests swap it, so none starts a real server.
    probe: doctor_measure::Prober,
    /// `~/.marshell/agents.json`, read again when the file's modified time changes. `AppState::agents` adds the shipped
    /// manifests to the valid entries.
    own_agents: crate::agents::own::OwnCache,
    /// One save of `agents.json` at a time, so the changed-since-read check and the write are not interleaved.
    own_agents_write: Mutex<()>,
    /// `--version` of the manifest agents' programs, for telling a program from another with the same name.
    agent_versions: Arc<crate::agents::identify::VersionCache>,
    /// Claude Code's MCP servers' names, for an MCP tool's row; read again only when one of their files changes. Its
    /// lock is a leaf (see `McpNames`).
    mcp_names: crate::agents::claude::extensions::McpNames,
    /// The Changes panel's checks and reads, one slot per checkout.
    changes: Arc<crate::changes::ChangesCache>,
    /// What GitHub said about each checkout's branch, and the state the pull request bar keeps.
    github: Arc<crate::github::GithubState>,
    /// Extra `-c` settings for a push's git: empty outside tests (`with_push_config`).
    push_config: Vec<String>,
    /// The last events the bridge sent, per live tab.
    hook_log: crate::hooks::log::HookLog,
    /// The permission requests being held for a decision.
    holds: crate::hooks::holds::Holds,
    /// How long the core holds a permission request before it lets the agent ask.
    permission_hold: Duration,
    /// How long after a prompt arrived the hook route may still answer with a reference note.
    context_budget: Duration,
    /// How long a Working agent can go without a hook event before it reads Stuck.
    stuck_quiet: Duration,
    /// How long to wait for Claude to resume after its last background subagent stops.
    subagent_wait: Duration,
    /// How long a Stop is held before the row reads Done.
    done_settle: Duration,
    /// What `marshell open` asked for and the app has not answered yet.
    opens: opens::Opens,
    /// Each line Marshell typed into a tab (`typing::type_line`), for the tab's notice on `/v1/events`. A broadcast, so
    /// two writes close together each reach the window.
    typed: tokio::sync::broadcast::Sender<marshell_protocol::api::TypedNotice>,
    /// How long the open route waits for the app's answer.
    open_wait: Duration,
    /// Previews and applies changes to the CLIs' config files.
    config: crate::config::service::ConfigService,
    /// The sessions index and the transcript archive.
    history: Arc<crate::history::recorder::History>,
    /// Copies conversations run outside Marshell; started once, after the backfill.
    importer: std::sync::OnceLock<Arc<crate::history::import::Importer>>,
    /// Compresses finished recordings and keeps the history within its limits; started once, at startup.
    storage: std::sync::OnceLock<Arc<crate::history::storage::Storage>>,
    /// Claude Code's settings file when a test or a caller names one; None means
    /// `MARSHELL_CLAUDE_SETTINGS`, else `~/.claude/settings.json`.
    claude_settings: Option<PathBuf>,
    /// Codex's `hooks.json` when a test or a caller names one; None means `$CODEX_HOME`, else `~/.codex`.
    codex_hooks: Option<PathBuf>,
    /// The user home Antigravity's files are planned under when a test names one; None means the user's home.
    agy_home: Option<PathBuf>,
    /// The `%LOCALAPPDATA%` a recognised harness's own install folder is looked for under when a test names one, in
    /// place of the environment's.
    local_app_data: Option<PathBuf>,
    /// The user home the Doctor reads MCP servers and skills under when a test names one; every CLI folder is then at
    /// its default under it and the environment is not read. None means the user's home and the environment.
    ext_home: Option<PathBuf>,
    /// The user home the `marshell` skill files are planned under when a test names one; None means the user's
    /// home, and `CLAUDE_CONFIG_DIR` from the environment. A named home also stops the environment from being read.
    skill_home: Option<PathBuf>,
    /// Home and managed settings paths for reading Claude's compact window; tests supply scratch paths.
    claude_compact_paths: Option<(PathBuf, Vec<PathBuf>)>,
    /// Where the app's own programs sit, so setting up hooks can put a missing bridge back. None in tests.
    programs_dir: Option<PathBuf>,
    /// Marshell's own default folder, used when `settings.json` names none. None in tests that don't name one.
    default_folder: Option<PathBuf>,
    /// Set when Marshell's own default folder couldn't be made or written (at start, or when Settings went back to it).
    /// With Settings naming no folder and the question not yet answered, that is the window's cue to ask for one.
    default_folder_unusable: AtomicBool,
    /// How many times the Doctor's instruction-file read ran, so a test can tell that only a run reads them.
    #[cfg(test)]
    instr_reads: std::sync::atomic::AtomicUsize,
    /// `--version` of each agent executable with the stamp it was read at (the file's modified time). A different
    /// stamp asks again, and a version that could not be read is not kept.
    versions: Mutex<HashMap<PathBuf, (agents::VersionStamp, String)>>,
    /// A Claude Code version a test pins, in place of asking the executable. `Some(None)` is a
    /// version that cannot be read.
    claude_version: Option<Option<String>>,
    /// A Codex version a test pins, in place of asking the executable. `Some(None)` cannot be read.
    codex_version: Option<Option<String>>,
    /// An Antigravity version a test pins, in place of asking the executable. `Some(None)` cannot be read.
    agy_version: Option<Option<String>>,
    /// The version of an agent inside a WSL distro that a test pins, in place of asking `wsl.exe`. `Some(None)` cannot
    /// be read.
    wsl_version: Option<Option<String>>,
    /// What `wsl.exe` last said of each `(distro lowercased, agent)`, and when. A version that could not be read is
    /// kept too, so a distro without the CLI is not asked on every hook.
    wsl_versions: Mutex<HashMap<(String, String), WslVersion>>,
    /// The target of a distro that a test pins, in place of asking `wsl.exe`. `Some(None)` is a distro that can't be
    /// reached.
    distro_target: Option<Option<DistroTarget>>,
    /// Which of the words a WSL distro's own PATH has, as a test pins it, in place of asking `wsl.exe`. Returns None for
    /// a distro that doesn't answer.
    distro_which: Option<DistroWhich>,
    /// How a distro's `/etc/wsl.conf` is read. Tests swap it.
    wsl_conf: WslConfReader,
    /// How long that read may take. Tests shorten it.
    wsl_conf_timeout: Duration,
    /// Where each WSL tab's distro mounts the Windows drives, read once per tab: the tab, its distro and the mount root,
    /// or the sentence that says why there is none (a share that didn't answer is remembered too, so the next request
    /// doesn't wait again).
    wsl_mount_roots: Mutex<HashMap<String, TabMountRoot>>,
    /// The default WSL distro's name, for a tab whose profile names none. Tests swap it, so none asks `wsl.exe`.
    default_distro: fn() -> Option<String>,
    /// The distro a bare `wsl.exe` starts at this moment (`wsl::default_distro_now`), for a copied line, "Open in system
    /// terminal" and a WSL tab's start (`tab_distros`): read each time, with nothing started. Tests swap it, so none reads
    /// this PC's own.
    default_distro_now: fn() -> Option<String>,
    /// The distro each WSL tab's processes started in (#547). Not in the registry's row: the shell panel's shell has none
    /// yet when it starts, and a Restart moves the row on while the old process can still report.
    tab_distros: Mutex<crate::wsl::TabDistros>,
    /// Whether a drive letter names a mapped network drive (`GetDriveTypeW`). Tests swap it, so none needs a real one.
    drive_is_remote: fn(char) -> bool,
    /// How a hook-reported transcript path is checked and followed through a WSL distro's Linux links (#437). Tests
    /// swap it, so none asks a real distro.
    links: crate::history::follow::Links,
    /// The distros that are running now, which the Doctor asks only when a distro holds Marshell's hooks. Tests swap it,
    /// so none runs `wsl.exe`.
    running_distros: fn() -> Vec<String>,
    /// The running distros asked within a deadline (`follow::running_by`), for a check with a time budget (#437). None
    /// once a test pinned `running_distros`, which then answers in its place.
    running_by: Option<fn(std::time::Instant) -> Vec<String>>,
    /// The previous process readings, so each `/v1/perf` call can tell the CPU used since the last one.
    sampler: Mutex<crate::diagnostics::perf::Sampler>,
    /// The diagnostics export waiting to be read and saved.
    previews: crate::diagnostics::export::Previews,
    /// What the UI last reported it shows, for the notifier to read.
    view: tokio::sync::watch::Sender<marshell_protocol::api::UiView>,
    /// Taken by `report_view` across storing a report and applying it to the registry, so two reports that race are
    /// applied in the order they were stored. Lock order: this, then the registry's lock; nothing takes them the other
    /// way round.
    view_order: Mutex<()>,
    notify_paused: Arc<AtomicBool>,
    window_hidden: Arc<AtomicBool>,
    in_front: Option<InFront>,
    focus: Option<FocusSink>,
    /// Starts a session in the elevated helper. Tests swap it.
    elevated_spawner: ElevatedSpawner,
    /// The Doctor's last report, summary and pending fix.
    doctor: crate::doctor::DoctorState,
    /// The Doctor runs once when the router starts. Only the app's startup sets it; tests start runs themselves.
    doctor_on_start: bool,
    /// The one merge of a text tab that may run at a time (`server/merge.rs`).
    merge_slot: Arc<tokio::sync::Semaphore>,
}

/// How long a permission request is held when `MARSHELL_PERMISSION_HOLD_SECS` is not set.
pub const DEFAULT_PERMISSION_HOLD: Duration = Duration::from_secs(120);

/// How long a Working agent can go without a hook event before it reads Stuck, when `MARSHELL_STUCK_QUIET_SECS` is not set.
pub const DEFAULT_STUCK_QUIET: Duration = Duration::from_secs(600);

/// How long a look at the default folder may take before it reads as not there.
const DEFAULT_FOLDER_WAIT: Duration = Duration::from_secs(2);

/// Test hook: a test can make the look at one folder slow, as a dead mapped drive is.
#[cfg(test)]
static DEFAULT_FOLDER_LAG: std::sync::Mutex<Option<(PathBuf, Duration)>> = std::sync::Mutex::new(None);

/// `dir` as text when a folder is there now. Looked at off the async threads and for at most 2 seconds: a folder on a
/// dead mapped drive reads as not there.
async fn folder_there(dir: PathBuf) -> Option<String> {
    let looked = tokio::task::spawn_blocking(move || {
        before_default_folder_check(&dir);
        dir.is_dir().then(|| dir.to_string_lossy().into_owned())
    });
    match tokio::time::timeout(DEFAULT_FOLDER_WAIT, looked).await {
        Ok(Ok(found)) => found,
        _ => None,
    }
}

fn before_default_folder_check(_dir: &Path) {
    #[cfg(test)]
    {
        let lag = DEFAULT_FOLDER_LAG.lock().unwrap().clone();
        if let Some((slow, lag)) = lag
            && slow == _dir
        {
            std::thread::sleep(lag);
        }
    }
}

/// How long to wait for Claude to resume after its last background subagent stops.
pub const DEFAULT_SUBAGENT_WAIT: Duration = Duration::from_secs(30);

/// How long a Stop is held before the row reads Done, so a turn that resumes at once never shows it.
pub const DEFAULT_DONE_SETTLE: Duration = Duration::from_millis(1500);

impl AppState {
    pub fn new(token: String, port: u16, allowed_origins: Vec<String>, home: PathBuf, detected: Vec<Profile>) -> Self {
        let profiles = crate::profiles::store::load(&home, detected.clone());
        let settings = crate::settings::load(&home);
        let layout = crate::layout::load(&home);
        // The tabs of the last run come back as Ended rows. Nothing is started, and this runs before
        // the saver subscribes, so seeding never writes the file.
        let registry = Arc::new(Registry::new());
        // Read once here, for the own agents' names, and kept for `agents`.
        let own_agents = crate::agents::own::OwnCache::default();
        let agents = own_agents.get(&home).agents.clone();
        let again = registry.seed_ended_with_own(
            &layout.tabs,
            |tab| Relaunch {
                profile_id: tab.profile_id.clone(),
                agent: tab.agent.clone(),
                cwd: tab.cwd.clone(),
                mode: tab.mode,
                name: tab.name.clone(),
                preset: tab.preset.clone(),
                elevated: tab.elevated,
            },
            // The name a tab of the profile gets (`sessions::start_session_as`); a started argv's is "Shell".
            |tab| {
                profiles
                    .profiles
                    .iter()
                    .find(|p| p.id == tab.profile_id)
                    .map_or_else(|| "Shell".to_string(), |p| p.name.clone())
            },
            |agent| sessions::own_agent_name(&agents, agent),
        );
        // Restore never waits for WSL (#503): a tab whose checkout needed WSL's list of distros before WSL had given one
        // has its project found again beside the start, once WSL answers.
        if !again.is_empty() {
            let registry = registry.clone();
            drop(std::thread::spawn(move || {
                registry.refind_projects(again, crate::projects::project_of)
            }));
        }
        let (view, _) = tokio::sync::watch::channel(marshell_protocol::api::UiView {
            window_focused: false,
            visible_tabs: Vec::new(),
            main_tab: None,
        });
        let window_hidden: Arc<AtomicBool> = Arc::default();
        // A turn that finishes on a tab on screen is seen at once: the app reports a view only when it changes.
        registry.set_view_source(Arc::new(view_reader_of(view.subscribe(), window_hidden.clone(), None)));
        let shell_dir = match crate::shell::install(&home) {
            Ok(dir) => Some(dir),
            Err(err) => {
                tracing::warn!("shell integration scripts were not written: {err:#}");
                None
            }
        };
        // The config guard reads the same profiles to know which WSL distros are still detected.
        let shared_profiles = Arc::new(Mutex::new(profiles));
        let config = crate::config::service::ConfigService::with_distros(home.clone(), {
            let profiles = shared_profiles.clone();
            Arc::new(move || wsl_distros(&profiles.lock().unwrap_or_else(|e| e.into_inner())))
        });
        let history = Arc::new(crate::history::recorder::History::open(&home).with_registry(registry.clone()));
        Self(Arc::new(Inner {
            token,
            host: format!("127.0.0.1:{port}"),
            allowed_origins,
            home,
            shell_dir,
            detected: RwLock::new(detected),
            profiles: shared_profiles,
            settings: Mutex::new(settings),
            layout: Mutex::new(layout),
            registry,
            sessions: Mutex::new(HashMap::new()),
            starting: Mutex::new(HashSet::new()),
            shell_panel: Mutex::new(None),
            foreground_wake: Arc::new(tokio::sync::Notify::new()),
            agent_on_path: None,
            agent_path: None,
            tab_path: crate::profiles::detect::tab_path,
            ssh_program: "ssh".into(),
            foreground_reader: foreground::harness_in_front_now,
            test_shell: None,
            answer_timeout: typing::ANSWER_TIMEOUT,
            wsl_host: crate::wsl::distro_host,
            open_console: crate::outside::open_console,
            consoles: crate::outside::Consoles::default(),
            deepseek_key: || std::env::var(crate::agents::presets::DEEPSEEK_KEY_VAR).ok(),
            status_runner: |exe, args| crate::agents::run_capture(exe, args, std::time::Duration::from_secs(10)),
            doctor_runner: doctor::run_doctor_command,
            probe: crate::doctor::probe::probe,
            own_agents,
            own_agents_write: Mutex::new(()),
            agent_versions: Arc::new(crate::agents::identify::VersionCache::default()),
            mcp_names: crate::agents::claude::extensions::McpNames::default(),
            changes: Arc::new(crate::changes::ChangesCache::new()),
            github: Arc::new(crate::github::GithubState::default()),
            push_config: Vec::new(),
            hook_log: crate::hooks::log::HookLog::default(),
            holds: crate::hooks::holds::Holds::default(),
            permission_hold: DEFAULT_PERMISSION_HOLD,
            context_budget: hook::CONTEXT_BUDGET,
            stuck_quiet: DEFAULT_STUCK_QUIET,
            subagent_wait: DEFAULT_SUBAGENT_WAIT,
            done_settle: DEFAULT_DONE_SETTLE,
            opens: opens::Opens::default(),
            typed: tokio::sync::broadcast::channel(32).0,
            open_wait: opens::DEFAULT_WAIT,
            config,
            history,
            importer: std::sync::OnceLock::new(),
            storage: std::sync::OnceLock::new(),
            claude_settings: None,
            codex_hooks: None,
            agy_home: None,
            local_app_data: None,
            ext_home: None,
            skill_home: None,
            claude_compact_paths: None,
            programs_dir: None,
            default_folder: None,
            default_folder_unusable: AtomicBool::new(false),
            #[cfg(test)]
            instr_reads: std::sync::atomic::AtomicUsize::new(0),
            versions: Mutex::new(HashMap::new()),
            claude_version: None,
            codex_version: None,
            agy_version: None,
            wsl_version: None,
            wsl_versions: Mutex::new(HashMap::new()),
            distro_target: None,
            distro_which: None,
            wsl_conf: read_wsl_conf,
            wsl_conf_timeout: WSL_CONF_TIMEOUT,
            wsl_mount_roots: Mutex::new(HashMap::new()),
            default_distro: crate::wsl::default_distro,
            default_distro_now: crate::wsl::default_distro_now,
            tab_distros: Mutex::default(),
            drive_is_remote: attachments::drive_is_remote,
            links: crate::history::follow::Links::DEFAULT,
            running_distros: running_distros_of_wsl,
            running_by: Some(crate::history::follow::running_by),
            sampler: Mutex::new(crate::diagnostics::perf::Sampler::new()),
            previews: crate::diagnostics::export::Previews::default(),
            view,
            view_order: Mutex::new(()),
            notify_paused: Arc::default(),
            window_hidden,
            in_front: None,
            focus: None,
            elevated_spawner: production_elevated_spawner(),
            doctor: crate::doctor::DoctorState::default(),
            doctor_on_start: false,
            merge_slot: Arc::new(tokio::sync::Semaphore::new(1)),
        }))
    }
    /// Replaces how a session is started in the elevated helper, so a test needs no UAC prompt or helper. Call it
    /// before the state is cloned.
    pub fn with_elevated_spawner(mut self, spawner: ElevatedSpawner) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_elevated_spawner runs before the state is shared")
            .elevated_spawner = spawner;
        self
    }
    pub(crate) fn elevated_spawner(&self) -> ElevatedSpawner {
        self.0.elevated_spawner.clone()
    }
    /// The window's own door to administrator sessions (see `Trusted`). The supervisor hands it out; this is for
    /// tests, which have no supervisor.
    #[doc(hidden)]
    pub fn trusted_for_tests(&self) -> Trusted {
        Trusted(self.clone())
    }
    /// The window's own door to typing (see `Typist`). The supervisor hands it out; this is for tests.
    #[doc(hidden)]
    pub fn typist_for_tests(&self) -> Typist {
        Typist::new(self.clone())
    }
    /// `typing::type_line`, for tests of the gate on any line and feature. Production never calls this: the window's
    /// door (`Typist`) types only what the core builds.
    #[doc(hidden)]
    pub fn type_line_for_tests(
        &self,
        tab: &str,
        feature: marshell_protocol::api::InputFeature,
        line: &str,
    ) -> Result<(), TypingRefusal> {
        typing::type_line(self, tab, feature, line)
    }
    /// `typing::shell_check`: what the gate reads of `tab`'s shell and the programs in front of it, with nothing typed,
    /// for tests that wait until a prompt's own programs are gone (#588).
    #[doc(hidden)]
    pub fn shell_check_for_tests(&self, tab: &str) -> Result<(), TypingRefusal> {
        typing::shell_check(self, tab)
    }
    /// `typing::typed_line`: the line Resume (b) types for `profile`'s shell, built from its parts, for tests that run it
    /// in a real shell.
    #[doc(hidden)]
    pub fn typed_line_for_tests(
        profile: &marshell_protocol::api::Profile,
        dir: &str,
        program: &std::path::Path,
        words: &[String],
    ) -> Result<String, TypingRefusal> {
        let shell = typing::line_shell(profile.family, profile.command.first().map(String::as_str))?;
        Ok(typing::typed_line(shell, dir, program, words))
    }
    /// The line Resume (b) would type into `tab` (`Typist::resume_live`), without typing it, for tests of where it goes.
    #[doc(hidden)]
    pub async fn resume_line_for_tests(&self, tab: &str) -> Result<String, TypingRefusal> {
        let info = self.registry().row(tab).ok_or(TypingRefusal::NoTerminal)?;
        typing::resume_line(self, &info, sessions::Ask::Distro).await
    }
    /// The lines Marshell types into tabs from now on (`typing::type_line`), for `/v1/events`.
    pub fn typed_notices(&self) -> tokio::sync::broadcast::Receiver<marshell_protocol::api::TypedNotice> {
        self.0.typed.subscribe()
    }
    /// Names where the focus route sends a tab, in place of answering 503. Call it before the state is cloned.
    pub fn with_focus(mut self, sink: FocusSink) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_focus runs before the state is shared")
            .focus = Some(sink);
        self
    }
    pub(crate) fn focus_sink(&self) -> Option<FocusSink> {
        self.0.focus.clone()
    }
    /// Makes the router run the Doctor's checks once when it starts. Call it before the state is cloned.
    pub fn with_doctor_on_start(mut self, on: bool) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_doctor_on_start runs before the state is shared")
            .doctor_on_start = on;
        self
    }
    /// A dev build (`CoreConfig::dev_build`) fences the config service with this process's profile and variables, so
    /// it never writes the real CLI configs (#307); `scratch_home` (`CoreConfig::dev_scratch_home`) says whether the
    /// CLI home variables are a live check's scratch homes. A release build changes nothing. Call it before the state
    /// is cloned. With no profile to fence, a dev build refuses every write (`DevFence::profile`).
    pub fn with_dev_build(self, dev: bool, scratch_home: bool) -> Self {
        if dev {
            self.with_dev_fence(crate::config::guard::DevFence::from_env(scratch_home))
        } else {
            self
        }
    }
    /// `with_dev_build` with the fence passed in, so a test names the profile. Call it before the state is cloned.
    pub fn with_dev_fence(mut self, fence: crate::config::guard::DevFence) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_dev_fence runs before the state is shared")
            .config
            .fence_dev_build(fence);
        self
    }
    pub(crate) fn doctor(&self) -> &crate::doctor::DoctorState {
        &self.0.doctor
    }
    /// Shares the supervisor's flags with this core, before the state is cloned.
    pub(crate) fn with_notification_flags(mut self, paused: Arc<AtomicBool>, hidden: Arc<AtomicBool>) -> Self {
        let inner = Arc::get_mut(&mut self.0).expect("with_notification_flags runs before the state is shared");
        inner.notify_paused = paused;
        inner.window_hidden = hidden;
        // The registry's reader must follow the shared flag, not the one this state started with.
        reread_view_source(inner);
        self
    }
    /// Lets the shell's word on whether the window is in front win over the webview's last report, before the state
    /// is cloned. A focused report the shell's blur overtook on its way in then counts as unfocused.
    pub fn with_window_in_front(mut self, in_front: InFront) -> Self {
        let inner = Arc::get_mut(&mut self.0).expect("with_window_in_front runs before the state is shared");
        inner.in_front = Some(in_front);
        reread_view_source(inner);
        self
    }
    /// Names Claude Code's settings file, in place of the environment. Call it before the state is cloned.
    pub fn with_claude_settings(mut self, path: PathBuf) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_claude_settings runs before the state is shared")
            .claude_settings = Some(path);
        self
    }
    /// Names Codex's `hooks.json`, in place of the environment. Its `config.toml` is the file beside it. Call it
    /// before the state is cloned.
    pub fn with_codex_hooks(mut self, path: PathBuf) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_codex_hooks runs before the state is shared")
            .codex_hooks = Some(path);
        self
    }
    /// Names the user home under which Antigravity's `.gemini/config/hooks.json` and
    /// `.gemini/antigravity-cli/settings.json` are planned, in place of the environment. Call it before the state
    /// is cloned.
    pub fn with_agy_home(mut self, user_home: PathBuf) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_agy_home runs before the state is shared")
            .agy_home = Some(user_home);
        self
    }
    /// Names the `%LOCALAPPDATA%` a recognised harness's own install folder is looked for under, so a test never finds
    /// a program installed on this machine. Call it before the state is cloned.
    pub fn with_local_app_data(mut self, folder: PathBuf) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_local_app_data runs before the state is shared")
            .local_app_data = Some(folder);
        self
    }
    /// Names the user home the Doctor reads MCP servers and skills under, in place of the environment. Call it
    /// before the state is cloned.
    pub fn with_ext_home(mut self, home: PathBuf) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_ext_home runs before the state is shared")
            .ext_home = Some(home);
        self
    }

    /// Names the user home under which the `marshell` skill files of all three CLIs are planned, in place of the
    /// environment. The process environment is not read either, so a `CLAUDE_CONFIG_DIR` of the developer's cannot
    /// move Claude Code's skill out of it. Call it before the state is cloned.
    pub fn with_skill_home(mut self, user_home: PathBuf) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_skill_home runs before the state is shared")
            .skill_home = Some(user_home);
        self
    }
    /// Names the user home and managed files used for Claude's compact window, before state is shared.
    pub fn with_claude_compact_paths(mut self, user_home: PathBuf, managed: Vec<PathBuf>) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_claude_compact_paths runs before the state is shared")
            .claude_compact_paths = Some((user_home, managed));
        self
    }
    /// Names the program the foreground watcher takes for `ssh` (a stand-in's name, never a real CLI's). Call it before
    /// the state is cloned.
    pub fn with_ssh(mut self, program: &str) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_ssh runs before the state is shared")
            .ssh_program = program.to_string();
        self
    }
    /// Replaces the fresh reading of which harness runs in front of a tab, so a test names one without running it.
    /// Call it before the state is cloned.
    pub fn with_foreground_reader(mut self, read: ForegroundReader) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_foreground_reader runs before the state is shared")
            .foreground_reader = read;
        self
    }
    /// Names a test's stand-in shell (a stand-in's name, never a real shell's), which the guarded write then takes as a
    /// POSIX shell's program (`typing::POSIX_SHELLS`). For tests only. Call it before the state is cloned.
    #[doc(hidden)]
    pub fn with_test_shell(mut self, program: &str) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_test_shell runs before the state is shared")
            .test_shell = Some(program.to_string());
        self
    }
    /// Shortens how long the shell has to answer each of Marshell's input keys, so a test of a missing answer doesn't
    /// wait the full time. For tests only. Call it before the state is cloned.
    #[doc(hidden)]
    pub fn with_answer_timeout(mut self, timeout: std::time::Duration) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_answer_timeout runs before the state is shared")
            .answer_timeout = timeout;
        self
    }
    /// Swaps how a WSL distro is asked for its own host name. Call it before the state is cloned.
    pub fn with_wsl_host(mut self, lookup: fn(Option<&str>) -> Option<String>) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_wsl_host runs before the state is shared")
            .wsl_host = lookup;
        self
    }
    /// Names the folder holding the app's own programs. Call it before the state is cloned.
    pub fn with_programs_dir(mut self, dir: PathBuf) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_programs_dir runs before the state is shared")
            .programs_dir = Some(dir);
        self
    }
    /// Names Marshell's own default folder, the one used when Settings names none. Call it before the state is
    /// cloned.
    pub fn with_default_folder(mut self, dir: PathBuf) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_default_folder runs before the state is shared")
            .default_folder = Some(dir);
        self
    }
    /// Records whether Marshell's own default folder could be made and written, the last time it was tried.
    pub(crate) fn set_default_folder_usable(&self, usable: bool) {
        self.0.default_folder_unusable.store(!usable, Ordering::Relaxed);
    }
    /// Whether the window should ask for a folder now: Marshell's own couldn't be made or written, Settings names no
    /// folder, and the question wasn't answered before. Doesn't look at the disk.
    pub(crate) fn default_folder_needs_choice(&self) -> bool {
        let settings = self.0.settings.lock().unwrap();
        self.0.default_folder_unusable.load(Ordering::Relaxed)
            && settings.default_folder.is_none()
            && !settings.default_folder_asked
    }
    /// The folder Settings names, else Marshell's own: the folder the window shows and the question names, whether or
    /// not terminals can start in it. Doesn't look at the disk.
    pub(crate) fn default_folder_named(&self) -> Option<PathBuf> {
        let chosen = self.0.settings.lock().unwrap().default_folder.clone();
        chosen.map(PathBuf::from).or_else(|| self.0.default_folder.clone())
    }
    /// The folder new terminals start in: the folder Settings names, else Marshell's own, unless its last try failed
    /// (it isn't there, or can't be written to). Then none: terminals start in the home folder, as the question says.
    /// Doesn't look at the disk.
    pub(crate) fn default_folder_path(&self) -> Option<PathBuf> {
        let chosen = self.0.settings.lock().unwrap().default_folder.clone();
        match chosen {
            Some(dir) => Some(PathBuf::from(dir)),
            None if self.0.default_folder_unusable.load(Ordering::Relaxed) => None,
            None => self.0.default_folder.clone(),
        }
    }
    /// The default folder when a folder is there now. Looked at off the async threads and for at most 2 seconds: a
    /// folder on a dead mapped drive reads as not there.
    pub(crate) async fn default_folder_now(&self) -> Option<String> {
        folder_there(self.default_folder_path()?).await
    }
    /// Whether Marshell's own folder is there but couldn't be written to, and is the one in use (Settings names no
    /// other): the dialog and Settings then say it can't be written to, rather than that it couldn't be made or isn't
    /// there. Whether the question to the person was answered makes no difference.
    pub(crate) async fn default_folder_unwritable(&self) -> bool {
        let own = self.0.default_folder.clone();
        let own_in_use = self.0.settings.lock().unwrap().default_folder.is_none();
        if !own_in_use || !self.0.default_folder_unusable.load(Ordering::Relaxed) {
            return false;
        }
        match own {
            Some(dir) => folder_there(dir).await.is_some(),
            None => false,
        }
    }
    /// Tries Marshell's own folder again when its last try failed, so a folder an administrator fixed is used again
    /// without a restart. Only a try that works changes anything. Looked at off the async threads and for at most 2
    /// seconds, as every look at the folder is.
    pub(crate) async fn recheck_default_folder(&self) {
        let own_in_use = self.0.settings.lock().unwrap().default_folder.is_none();
        if !own_in_use || !self.0.default_folder_unusable.load(Ordering::Relaxed) {
            return;
        }
        let Some(own) = self.0.default_folder.clone() else {
            return;
        };
        let tried = tokio::task::spawn_blocking(move || {
            before_default_folder_check(&own);
            crate::folders::make_default_folder(&own)
        });
        if let Ok(Ok(Ok(()))) = tokio::time::timeout(DEFAULT_FOLDER_WAIT, tried).await {
            self.set_default_folder_usable(true);
        }
    }
    /// Pins the Claude Code version that the live status gate and the setup route see, so a test never runs a
    /// real `claude`. `None` is a version that cannot be read. Call it before the state is cloned.
    pub fn with_claude_version(mut self, version: Option<String>) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_claude_version runs before the state is shared")
            .claude_version = Some(version);
        self
    }
    /// Pins the Codex version the setup route sees, so a test never runs a real `codex`. `None` is a version that
    /// cannot be read. Call it before the state is cloned.
    pub fn with_codex_version(mut self, version: Option<String>) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_codex_version runs before the state is shared")
            .codex_version = Some(version);
        self
    }
    /// Pins the Antigravity version live status sees, so a test never runs a real `agy`. `None` is a version that
    /// cannot be read. Call it before the state is cloned.
    pub fn with_agy_version(mut self, version: Option<String>) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_agy_version runs before the state is shared")
            .agy_version = Some(version);
        self
    }
    /// Pins the version of an agent inside a WSL distro that live status sees, so a test never runs `wsl.exe`. `None` is
    /// a version that cannot be read. Call it before the state is cloned.
    pub fn with_wsl_version(mut self, version: Option<String>) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_wsl_version runs before the state is shared")
            .wsl_version = Some(version);
        self
    }
    /// Pins where hooks go in a WSL distro, so a test never runs `wsl.exe`. `None` is a distro that can't be reached.
    /// Call it before the state is cloned.
    pub fn with_distro_target(mut self, target: Option<DistroTarget>) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_distro_target runs before the state is shared")
            .distro_target = Some(target);
        self
    }
    /// Pins which agents a WSL distro's PATH has, so a test never runs `wsl.exe`. The function gets the distro and the words
    /// asked for and returns the ones found, or None for a distro that doesn't answer. Call it before the state is cloned.
    pub fn with_distro_which(mut self, which: DistroWhich) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_distro_which runs before the state is shared")
            .distro_which = Some(which);
        self
    }
    /// Swaps how a distro's `/etc/wsl.conf` is read, so a test never reads a real distro's share. Call it before the state
    /// is cloned.
    pub fn with_wsl_conf(mut self, read: fn(&str) -> std::io::Result<String>) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_wsl_conf runs before the state is shared")
            .wsl_conf = read;
        self
    }
    /// Shortens how long a distro's `wsl.conf` may take to read, so a test with a reader that hangs needn't wait the full
    /// time. Call it before the state is cloned.
    pub fn with_wsl_conf_timeout(mut self, timeout: Duration) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_wsl_conf_timeout runs before the state is shared")
            .wsl_conf_timeout = timeout;
        self
    }
    /// Swaps how a drive letter is told to be a network drive, so a test needs no real mapped drive. Call it before the
    /// state is cloned.
    pub fn with_drive_is_remote(mut self, is_remote: fn(char) -> bool) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_drive_is_remote runs before the state is shared")
            .drive_is_remote = is_remote;
        self
    }
    pub(crate) fn drive_is_remote_fn(&self) -> fn(char) -> bool {
        self.0.drive_is_remote
    }
    /// Swaps how a transcript path is walked and how a WSL distro is asked about a Linux link on it, so a test never
    /// runs `wsl.exe`. Call it before the state is cloned.
    #[cfg(test)]
    pub(crate) fn with_links(mut self, links: crate::history::follow::Links) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_links runs before the state is shared")
            .links = links;
        self
    }
    /// How a transcript path is checked and followed. A drive letter is told to be a network drive as
    /// `with_drive_is_remote` says, so one seam decides it.
    pub(crate) fn links(&self) -> crate::history::follow::Links {
        crate::history::follow::Links {
            drive_is_remote: self.0.drive_is_remote,
            ..self.0.links
        }
    }
    /// Swaps how the default WSL distro is named, so a test never asks `wsl.exe`. Call it before the state is cloned.
    pub fn with_default_distro(mut self, lookup: fn() -> Option<String>) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_default_distro runs before the state is shared")
            .default_distro = lookup;
        self
    }
    /// Swaps how the distro a bare `wsl.exe` starts now is read (`wsl::default_distro_now`), so a test never reads this
    /// PC's. Call it before the state is cloned.
    pub fn with_default_distro_now(mut self, lookup: fn() -> Option<String>) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_default_distro_now runs before the state is shared")
            .default_distro_now = lookup;
        self
    }
    /// Pins the list of running distros, so a test never runs `wsl.exe`. Call it before the state is cloned.
    pub fn with_running_distros(mut self, list: fn() -> Vec<String>) -> Self {
        let inner = Arc::get_mut(&mut self.0).expect("with_running_distros runs before the state is shared");
        inner.running_distros = list;
        inner.running_by = None;
        self
    }
    /// Pins the running distros as asked within a deadline (`running_until`), so a test sees the deadline each check is
    /// told. Call it before the state is cloned.
    #[cfg(test)]
    pub(crate) fn with_running_by(mut self, list: fn(std::time::Instant) -> Vec<String>) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_running_by runs before the state is shared")
            .running_by = Some(list);
        self
    }
    /// The distros that run now, asked within `deadline` (at most the running list's own wait), or what a test pinned.
    pub(crate) fn running_until(&self, deadline: std::time::Instant) -> Vec<String> {
        match self.0.running_by {
            Some(list) => list(deadline),
            None => (self.0.running_distros)(),
        }
    }
    /// Sets how long a permission request is held. Call it before the state is cloned.
    pub fn with_permission_hold(mut self, hold: Duration) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_permission_hold runs before the state is shared")
            .permission_hold = hold;
        self
    }
    pub fn permission_hold(&self) -> Duration {
        self.0.permission_hold
    }
    /// Sets how long after a prompt arrived the hook route may still answer with a reference note (350 ms by default,
    /// the bridge's own budget). Call it before the state is cloned.
    pub fn with_context_budget(mut self, budget: Duration) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_context_budget runs before the state is shared")
            .context_budget = budget;
        self
    }
    pub fn context_budget(&self) -> Duration {
        self.0.context_budget
    }
    /// Sets the hook silence threshold. Call it before the state is cloned.
    pub fn with_stuck_quiet(mut self, quiet: Duration) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_stuck_quiet runs before the state is shared")
            .stuck_quiet = quiet;
        self
    }
    pub fn stuck_quiet(&self) -> Duration {
        self.0.stuck_quiet
    }
    /// Sets how long to wait after the last subagent stops. Call it before the state is cloned.
    pub fn with_subagent_wait(mut self, d: Duration) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_subagent_wait runs before the state is shared")
            .subagent_wait = d;
        self
    }
    pub fn subagent_wait(&self) -> Duration {
        self.0.subagent_wait
    }
    /// Sets how long a Stop is held before the row reads Done. Call it before the state is cloned.
    pub fn with_done_settle(mut self, d: Duration) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_done_settle runs before the state is shared")
            .done_settle = d;
        self
    }
    pub fn done_settle(&self) -> Duration {
        self.0.done_settle
    }
    pub fn holds(&self) -> &crate::hooks::holds::Holds {
        &self.0.holds
    }
    /// The open requests waiting for the app.
    pub fn opens(&self) -> &opens::Opens {
        &self.0.opens
    }
    /// Sets how long the open route waits for the app's answer (5 s by default). Call it before the state is cloned.
    pub fn with_open_wait(mut self, wait: Duration) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_open_wait runs before the state is shared")
            .open_wait = wait;
        self
    }
    pub fn open_wait(&self) -> Duration {
        self.0.open_wait
    }
    /// The cards of the held requests, oldest first. Each was built when its hold opened.
    /// A card of an administrator session has no always-allow rule: Marshell can't keep one for it.
    pub fn permission_views(&self) -> Vec<marshell_protocol::hook::PermissionView> {
        let mut views = self.0.holds.views();
        for view in &mut views {
            if view.always_rule.is_some() && self.tab_is_elevated(&view.tab) {
                view.always_rule = None;
            }
        }
        views
    }
    /// Whether the tab's row runs as administrator.
    pub(crate) fn tab_is_elevated(&self, tab: &str) -> bool {
        self.0.registry.row(tab).is_some_and(|row| row.elevated)
    }
    /// Replaces the PATH check for agent commands. Call it before the state is cloned.
    pub fn with_agent_check(mut self, check: fn(&str) -> bool) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_agent_check runs before the state is shared")
            .agent_on_path = Some(check);
        self
    }
    /// Replaces the console "Open in system terminal" opens. Call it before the state is cloned.
    pub fn with_console(mut self, open: crate::outside::ConsoleOpener) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_console runs before the state is shared")
            .open_console = open;
        self
    }
    pub(crate) fn console_opener(&self) -> crate::outside::ConsoleOpener {
        self.0.open_console
    }
    /// Replaces the PATH lookup of an agent's file. Call it before the state is cloned.
    pub fn with_agent_path(mut self, find: fn(&str) -> Option<PathBuf>) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_agent_path runs before the state is shared")
            .agent_path = Some(find);
        self
    }
    /// How to find an agent's program: on the PATH a tab of that profile gets. Take one per request and use it for every
    /// command: the PATH is read once, and only when a lookup needs it. `profile_env` is the launching profile's own
    /// environment, whose PATH wins; the catalog has no profile and passes none.
    pub(crate) fn agent_finder(&self, profile_env: &[(String, String)]) -> AgentFinder {
        let own = |wanted: &str| {
            let mut set = profile_env.iter().rev();
            set.find(|(name, _)| name.eq_ignore_ascii_case(wanted))
                .map(|(_, value)| value.into())
        };
        AgentFinder {
            path_of: self.0.agent_path,
            on_path: self.0.agent_on_path,
            profile_path: own("PATH"),
            profile_pathext: own("PATHEXT"),
            read_tab_path: self.0.tab_path,
            tab_path: std::sync::OnceLock::new(),
            local_app_data: self.0.local_app_data.clone(),
            by_path: false,
        }
    }
    /// Replaces the PATH sessions are looked up on. Call it before the state is cloned.
    pub fn with_tab_path(mut self, read: fn() -> Option<std::ffi::OsString>) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_tab_path runs before the state is shared")
            .tab_path = read;
        self
    }
    /// Replaces the read of `DEEPSEEK_API_KEY`. Call it before the state is cloned.
    pub fn with_deepseek_key(mut self, read: fn() -> Option<String>) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_deepseek_key runs before the state is shared")
            .deepseek_key = read;
        self
    }
    /// Replaces the run of an agent's status command. Call it before the state is cloned.
    pub fn with_status_runner(mut self, run: StatusRunner) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_status_runner runs before the state is shared")
            .status_runner = run;
        self
    }
    /// Names the file gh runs from, so the PATH is not searched. Call it before the state is cloned. For tests, which
    /// give it a fake: none runs the real `gh`.
    pub fn with_gh(mut self, path: PathBuf) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_gh runs before the state is shared")
            .github = Arc::new(crate::github::GithubState::default().with_gh(path));
        self
    }
    /// Gives a push's git these `-c` settings, after Marshell's own, so a test's push lands in a local repository while
    /// the checkout still reads a GitHub address. Call it before the state is cloned. For tests: outside them there are
    /// none.
    pub fn with_push_config(mut self, settings: Vec<String>) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_push_config runs before the state is shared")
            .push_config = settings;
        self
    }
    /// Replaces the run of a CLI doctor. Call it before the state is cloned. Unit tests only: `DoctorRunner` is not part
    /// of the crate's public API.
    #[cfg(test)]
    pub(crate) fn with_doctor_runner(mut self, run: doctor::DoctorRunner) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_doctor_runner runs before the state is shared")
            .doctor_runner = run;
        self
    }
    /// Replaces the probe that starts one MCP server. Call it before the state is cloned. Unit tests only: no test
    /// starts a real server.
    #[cfg(test)]
    pub(crate) fn with_probe(mut self, probe: doctor_measure::Prober) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_probe runs before the state is shared")
            .probe = probe;
        self
    }
    /// Replaces the `--version` reader the manifest agents' programs are checked with. Call it before the state is cloned.
    pub fn with_agent_versions(mut self, versions: crate::agents::identify::VersionCache) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("with_agent_versions runs before the state is shared")
            .agent_versions = Arc::new(versions);
        self
    }
    /// The adapters' launch data, the shipped manifests and the valid own agents of `agents.json`. A saved or hand-edited
    /// file shows without a restart: the file's modified time is checked on each call.
    pub(crate) fn agents(&self) -> crate::agents::manifest::Agents {
        self.0.own_agents.get(&self.0.home).agents.clone()
    }
    /// The sessions index and the transcript archive.
    pub fn history(&self) -> Arc<crate::history::recorder::History> {
        self.0.history.clone()
    }
    /// The storage thread. None until `start_storage`, and when history is off for this run.
    pub fn storage(&self) -> Option<Arc<crate::history::storage::Storage>> {
        self.0.storage.get().cloned()
    }
    /// Starts the storage thread. Does nothing when history is off for this run, or when it is already running.
    pub fn start_storage(&self) {
        self.start_storage_with(crate::history::storage::StorageTiming::default());
    }

    /// Like `start_storage`, with the given timing (tests shorten it).
    pub fn start_storage_with(&self, timing: crate::history::storage::StorageTiming) {
        if !self.0.history.is_on() {
            return;
        }
        // Weak, so the thread's source of what is in use doesn't keep the state alive.
        let weak = Arc::downgrade(&self.0);
        let open: crate::history::storage::OpenNow = Arc::new(move || {
            weak.upgrade()
                .map(|inner| {
                    let state = AppState(inner);
                    // The sidebar's tabs, Ended ones restored from the last run included, and the sessions
                    // (the sidebar's shell has no registry row). Each lock is released before the next.
                    let mut tabs: HashSet<String> = state.0.sessions.lock().unwrap().keys().cloned().collect();
                    tabs.extend(state.registry().saved_tabs().into_iter().map(|tab| tab.tab_id));
                    crate::history::storage::Open {
                        recordings: state.open_recordings(),
                        tabs,
                    }
                })
                .unwrap_or_default()
        });
        self.0.storage.get_or_init(|| {
            let home = self.0.history.home().to_path_buf();
            crate::history::storage::Storage::start_with(home, self.0.history.clone(), open, timing)
        });
    }
    /// Starts the importer on `roots`, with the switch from the settings. Does nothing when history is off for
    /// this run, or when one is already running.
    pub fn start_importer(&self, roots: crate::history::import::ImportRoots) {
        self.start_importer_with(roots, crate::history::import::Timing::default());
    }

    /// Like `start_importer`, with the given timing (tests shorten it).
    pub fn start_importer_with(
        &self,
        roots: crate::history::import::ImportRoots,
        timing: crate::history::import::Timing,
    ) {
        if !self.0.history.is_on() {
            return;
        }
        let on = self.settings_snapshot().history_import;
        self.0
            .importer
            .get_or_init(|| crate::history::import::Importer::start_with(self.0.history.clone(), roots, on, timing));
    }

    /// What `GET /v1/history/import` says. Without an importer: the switch from the settings and no work.
    pub fn import_status(&self) -> marshell_protocol::history::ImportStatus {
        match self.0.importer.get() {
            Some(importer) => importer.status(),
            None => marshell_protocol::history::ImportStatus {
                on: self.settings_snapshot().history_import,
                copying: false,
                done: 0,
                total: 0,
            },
        }
    }

    /// The folder holding `profiles.json`, `tasks.json` and the other files Marshell keeps.
    pub fn home(&self) -> &std::path::Path {
        &self.0.home
    }
    /// The Changes panel's cache of checks and reads.
    pub fn changes(&self) -> &crate::changes::ChangesCache {
        &self.0.changes
    }
    /// The same cache, for work that outlives a request (the tree's background check).
    pub fn changes_arc(&self) -> Arc<crate::changes::ChangesCache> {
        self.0.changes.clone()
    }
    /// The extra `-c` settings a push's git gets (`with_push_config`).
    pub fn push_config(&self) -> &[String] {
        &self.0.push_config
    }
    /// What GitHub said about each checkout's branch.
    pub fn github(&self) -> &crate::github::GithubState {
        &self.0.github
    }
    /// The same state, for work that outlives a request (an ask of GitHub that others wait for).
    pub fn github_arc(&self) -> Arc<crate::github::GithubState> {
        self.0.github.clone()
    }
    /// What the UI last reported it shows. Starts as an unfocused window with no visible tab.
    pub fn view(&self) -> tokio::sync::watch::Receiver<marshell_protocol::api::UiView> {
        self.0.view.subscribe()
    }
    /// Records what the UI reports it shows.
    pub fn report_view(&self, view: marshell_protocol::api::UiView) {
        let _order = self.0.view_order.lock().unwrap();
        let applied = effective(
            &view,
            self.0.window_hidden.load(Ordering::SeqCst),
            self.0.in_front.as_ref(),
        );
        // Stored first: a turn that finishes before the registry applies this reads it, so the two agree.
        self.0.view.send_replace(view);
        // What the person is looking at in a focused window has been seen: its turns and its attention.
        self.registry().apply_view(&applied);
    }
    pub fn notify_paused(&self) -> bool {
        self.0.notify_paused.load(Ordering::SeqCst)
    }
    /// The shell's visibility wins over a hidden webview's last report.
    pub fn set_window_hidden(&self, hidden: bool) {
        self.0.window_hidden.store(hidden, Ordering::SeqCst);
    }
    pub(crate) fn effective_view(&self) -> marshell_protocol::api::UiView {
        effective(
            &self.0.view.borrow(),
            self.0.window_hidden.load(Ordering::SeqCst),
            self.0.in_front.as_ref(),
        )
    }
    /// `effective_view` for a callback that outlives the call. It holds the channel, the flag and the probe, not
    /// the state: the state owns the sessions that own the callback.
    pub(crate) fn view_reader(&self) -> impl Fn() -> marshell_protocol::api::UiView + Send + Sync + 'static {
        view_reader_of(
            self.0.view.subscribe(),
            self.0.window_hidden.clone(),
            self.0.in_front.clone(),
        )
    }
    /// The window lost focus, as the shell saw it. A webview that died or hung while focused can no longer say
    /// so, and its last report would otherwise keep every notification back.
    pub fn window_blurred(&self) {
        self.0
            .view
            .send_if_modified(|v| std::mem::replace(&mut v.window_focused, false));
    }
    /// The open and recently closed sessions.
    pub fn registry(&self) -> &Registry {
        &self.0.registry
    }
    pub fn config(&self) -> &crate::config::service::ConfigService {
        &self.0.config
    }
    pub fn hook_log(&self) -> &crate::hooks::log::HookLog {
        &self.0.hook_log
    }
    pub fn token(&self) -> &str {
        &self.0.token
    }
    pub fn host(&self) -> &str {
        &self.0.host
    }
    pub fn session(&self, tab: &str) -> Option<Arc<crate::pty::Session>> {
        self.0.sessions.lock().unwrap().get(tab).cloned()
    }
    /// Files still held by session recording writers. Release the map lock before asking each session.
    pub fn open_recordings(&self) -> HashSet<PathBuf> {
        let sessions: Vec<_> = self.0.sessions.lock().unwrap().values().cloned().collect();
        sessions.iter().filter_map(|s| s.open_recording()).collect()
    }
    /// How many sessions have a running process. Ended tabs have none.
    pub fn live_session_count(&self) -> usize {
        self.0.sessions.lock().unwrap().len()
    }
    /// (tab id, process id) of each session that has a process.
    pub(crate) fn session_pids(&self) -> Vec<(String, u32)> {
        let sessions = self.0.sessions.lock().unwrap();
        sessions
            .iter()
            .filter_map(|(tab, s)| s.pid().map(|pid| (tab.clone(), pid)))
            .collect()
    }
    pub(crate) fn sampler(&self) -> std::sync::MutexGuard<'_, crate::diagnostics::perf::Sampler> {
        self.0.sampler.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(crate) fn previews(&self) -> &crate::diagnostics::export::Previews {
        &self.0.previews
    }
    /// A copy of the notification settings, from memory: the notifier reads them every tick.
    pub(crate) fn notify_settings(&self) -> marshell_protocol::api::NotifySettings {
        self.0
            .settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .notifications
            .clone()
    }
    /// Whether an HTML file an agent wrote opens in the side pane, from memory and without copying the settings.
    pub(crate) fn open_agent_html(&self) -> bool {
        self.0
            .settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .browser
            .open_agent_html
    }
    /// A copy of the current settings.
    pub(crate) fn settings_snapshot(&self) -> Settings {
        self.0.settings.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    /// A copy of the current profiles: detected ones merged with `profiles.json`.
    pub(crate) fn profiles_snapshot(&self) -> ProfilesDoc {
        self.0.profiles.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    /// A copy of the shells detection found, as they were found.
    pub(crate) fn detected_snapshot(&self) -> Vec<Profile> {
        self.0.detected.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
    /// Takes a later detection as the detected shells and merges it with `profiles.json` again, so the shells it
    /// adds appear and the person's saved edits stay. The file is read before any lock is taken, and the two locks
    /// (the detected list, then the profiles document) are taken one after the other, never nested. A `PUT
    /// /v1/profiles` that lands between the file read and the second lock is the accepted race: its document is on
    /// disk, but the merge made from the older file is what the app shows until the next start.
    pub(crate) fn adopt_detected(&self, detected: Vec<Profile>) {
        let merged = crate::profiles::store::load(&self.0.home, detected.clone());
        *self.0.detected.write().unwrap_or_else(|e| e.into_inner()) = detected;
        *self.0.profiles.lock().unwrap_or_else(|e| e.into_inner()) = merged;
    }
    /// The WSL distro the tab's shell runs in. None for a tab of any other profile, or an unknown tab.
    pub fn wsl_distro_of_tab(&self, tab: &str) -> Option<String> {
        self.wsl_tab(tab).flatten()
    }
    /// None for a tab of any other profile, or an unknown tab. For a WSL tab, its distro from the profile, else the
    /// default one (`wsl_distro_of_tab`), which is None when WSL won't say. Never a shell's mark (#432).
    pub(crate) fn wsl_tab(&self, tab: &str) -> Option<Option<String>> {
        let profile = self.wsl_profile(tab)?;
        Some(self.wsl_distro_of(&profile))
    }
    /// The tab's profile when it is a WSL one, else None. Asks nothing of WSL.
    pub(crate) fn wsl_profile(&self, tab: &str) -> Option<Profile> {
        let profile_id = self.registry().profile_of_tab(tab)?;
        self.profiles_snapshot()
            .profiles
            .into_iter()
            .find(|p| p.id == profile_id)
            .filter(|p| matches!(p.family, marshell_protocol::api::ShellFamily::Wsl))
    }
    /// A WSL profile's distro: the one its command names, else the default one, which may ask `wsl.exe`. Never a
    /// shell's mark (#432).
    pub(crate) fn wsl_distro_of(&self, profile: &Profile) -> Option<String> {
        crate::wsl::distro_of_argv(&profile.command).or_else(self.0.default_distro)
    }
    /// The distro each WSL tab's processes started in (#547). Held for a moment, never across a read.
    pub(crate) fn tab_distros(&self) -> std::sync::MutexGuard<'_, crate::wsl::TabDistros> {
        self.0.tab_distros.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Where the WSL tab's distro mounts the Windows drives, from its `wsl.conf` (`attachments::automount_root`), read
    /// once per tab and distro, in at most 8 seconds. `/mnt` when the file is missing or sets no root. A file that can't
    /// be read (the share didn't answer in time, or failed) or sets a root that can't be typed is not "unset": the answer
    /// is the sentence that says so, remembered like a root so the next request doesn't wait again. Blocks on the share.
    pub(crate) fn wsl_mount_root(&self, tab: &str, distro: &str) -> Result<String, String> {
        let epoch = {
            let mut roots = self.0.wsl_mount_roots.lock().unwrap_or_else(|e| e.into_inner());
            // The entry is made before the read, so a `remove_session` during it finds it and moves its epoch on.
            let entry = roots.entry(tab.to_string()).or_default();
            if let Some((name, root)) = &entry.remembered
                && name == distro
            {
                return root.clone();
            }
            entry.epoch
        };
        let root = match read_conf_within(self.0.wsl_conf, distro, self.0.wsl_conf_timeout) {
            Ok(conf) => attachments::automount_root(&conf),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => attachments::automount_root(""),
            Err(_) => Err(format!(
                "Marshell couldn't read {distro}'s wsl.conf, so it can't tell where {distro} mounts the Windows drives."
            )),
        };
        // Stored only if the tab wasn't removed while the share was read: the answer belongs to the tab it was asked for,
        // and a restarted one reads again. The caller that asked still gets its own answer. No lock is held over the read.
        if let Some(entry) = self
            .0
            .wsl_mount_roots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(tab)
            && entry.epoch == epoch
        {
            entry.remembered = Some((distro.to_string(), root.clone()));
        }
        root
    }
    pub fn insert_session(&self, session: Arc<crate::pty::Session>) {
        self.0
            .sessions
            .lock()
            .unwrap()
            .insert(session.id().to_string(), session);
    }
    /// Whether a start (create, Reopen, Resume or Restart) holds a claim on the tab.
    pub fn is_starting(&self, tab: &str) -> bool {
        self.0.starting.lock().unwrap().contains(tab)
    }
    /// Claims the tab for one start: a create or Reopen (which reserve a new tab), a Resume or a Restart.
    /// None while another one is starting it. The claim ends when the returned value is dropped.
    pub fn claim_start(&self, tab: &str) -> Option<StartClaim> {
        if !self.0.starting.lock().unwrap().insert(tab.to_string()) {
            return None;
        }
        Some(StartClaim {
            state: self.clone(),
            tab: tab.to_string(),
        })
    }
    /// Forgets the session so no new socket can attach; the caller kills it. Its held permission
    /// requests and hook events go too.
    pub fn remove_session(&self, tab: &str) -> Option<Arc<crate::pty::Session>> {
        let removed = self.0.sessions.lock().unwrap().remove(tab);
        // Restart, Resume and a close all end here. A person who fixed `wsl.conf` meanwhile gets it read again, and a
        // read still waiting on the share stores nothing (its epoch is behind). The entry stays, only to count removals.
        if let Some(entry) = self
            .0
            .wsl_mount_roots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(tab)
        {
            entry.epoch += 1;
            entry.remembered = None;
        }
        self.holds().release_tab(tab);
        self.hook_log().forget_tab(tab);
        removed
    }
    pub fn origin_allowed(&self, origin: &str) -> bool {
        self.0.allowed_origins.iter().any(|o| o == origin)
    }
}

/// The window's own door to administrator sessions. The token-guarded API refuses their input, resize and
/// approvals, so the window sends them through Tauri commands that reach the in-process core here. Each call
/// refuses a session that does not run as administrator, so every other session keeps its one input path.
pub struct Trusted(AppState);

impl Trusted {
    pub(crate) fn new(state: AppState) -> Self {
        Self(state)
    }

    fn elevated_session(&self, tab: &str) -> Result<Arc<crate::pty::Session>, String> {
        let session = self.0.session(tab).ok_or_else(|| "No such terminal.".to_string())?;
        if session.is_elevated() {
            Ok(session)
        } else {
            Err(crate::pty::elevated::NOT_ELEVATED_COPY.to_string())
        }
    }

    /// Types `bytes` into an administrator session, as a key in the pane does.
    pub fn input(&self, tab: &str, bytes: Vec<u8>) -> Result<(), String> {
        let session = self.elevated_session(tab)?;
        // Typing means the person is answering in the terminal. Focus changes, mouse movement and replies to
        // queries come from the terminal itself.
        if !reports::is_passive_report(&bytes) {
            self.0.holds().release_tab(tab);
            self.0.registry().note_input(tab);
        }
        session.write_input(bytes);
        Ok(())
    }

    /// Sizes an administrator session's terminal.
    pub fn resize(&self, tab: &str, cols: u16, rows: u16) -> Result<(), String> {
        self.elevated_session(tab)?
            .resize(cols, rows)
            .map_err(|e| format!("{e:#}"))
    }

    /// Starts a session as administrator, which the token-guarded API refuses (slice 6j2 decision 10). The request
    /// must ask for it: an ordinary session starts through the API. An administrator agent starts in Manual.
    pub async fn create(
        &self,
        req: marshell_protocol::api::CreateSessionRequest,
    ) -> Result<marshell_protocol::api::CreateSessionResponse, String> {
        sessions::create_as(&self.0, req, true).await.map_err(|(_, text)| text)
    }

    /// Starts an administrator agent row again: the mode bar's Restart in `req.mode` (its Bypass bar), and Resume's
    /// Restart as the plan in `req.shown` says. The API refuses both. A request with neither starts nothing (the
    /// owner's rulings 37 and 45 on #410).
    pub async fn restart(
        &self,
        tab: &str,
        req: marshell_protocol::api::RestartRequest,
    ) -> Result<marshell_protocol::api::CreateSessionResponse, String> {
        // This catches only a Restart with neither a mode nor a plan, which the mode bar and the Doctor never send. One
        // that names a mode without `shown` is taken as the mode bar's (ruling 45), so a Resume's Restart that lost its
        // plan isn't caught: an administrator tab's plan names Manual, and the click sends that mode.
        if req.shown.is_none() && req.mode.is_none() {
            return Err(sessions::NO_PLAN.to_string());
        }
        sessions::restart_as(&self.0, tab.to_string(), req, true)
            .await
            .map_err(sessions::Refusal::into_text)
    }

    /// Resumes an ended administrator row, in Manual for an agent. `shown` is what its Resume bar showed: the click
    /// refuses when the plan changed since (the owner's ruling 17 on #410), and starts nothing without it (ruling 37).
    /// `terminal_background` is `RestartRequest`'s.
    pub async fn resume(
        &self,
        tab: &str,
        cols: u16,
        rows: u16,
        shown: Option<marshell_protocol::api::ResumePlan>,
        terminal_background: Option<String>,
    ) -> Result<marshell_protocol::api::CreateSessionResponse, String> {
        if shown.is_none() {
            return Err(sessions::NO_PLAN.to_string());
        }
        let req = sessions::ResumeRequest {
            cols,
            rows,
            shown,
            terminal_background,
        };
        sessions::resume_as(&self.0, tab.to_string(), req, true)
            .await
            .map_err(sessions::Refusal::into_text)
    }

    /// The Resume bar's "Check again" on an administrator tab (the owner's ruling 46 on #410, #443): the token's route
    /// refuses one, as its Restart does, so the window asks here. It drops what the tab's clicks found, checks the plan
    /// as a click does, and answers it, or the reason there is none, as the route does. It refuses a tab that is not an
    /// administrator's, as every call here does, and nothing else.
    pub async fn recheck(&self, tab: &str) -> Result<marshell_protocol::api::ResumePlan, String> {
        resume_plan::recheck_as(&self.0, tab, true)
            .await
            .map_err(sessions::Refusal::into_text)
    }

    /// Reopens a closed administrator session (the given one, else the most recently closed), in Manual for an agent.
    /// `terminal_background` is `ReopenRequest`'s.
    pub async fn reopen(
        &self,
        tab: Option<String>,
        terminal_background: Option<String>,
    ) -> Result<marshell_protocol::api::CreateSessionResponse, String> {
        let req = marshell_protocol::api::ReopenRequest {
            tab_id: tab,
            terminal_background,
        };
        sessions::reopen_as(&self.0, req, true).await.map_err(|(_, text)| text)
    }

    /// Answers a held permission request of an administrator tab.
    pub async fn decide(
        &self,
        rid: &str,
        decision: marshell_protocol::hook::PermissionDecision,
    ) -> Result<(), (u16, String)> {
        let pending = self.0.holds().get(rid);
        let Some(pending) = pending else {
            return Err((404, "no such request".to_string()));
        };
        let elevated = pending.tab.as_deref().is_some_and(|tab| self.0.tab_is_elevated(tab));
        if !elevated {
            return Err((409, crate::pty::elevated::NOT_ELEVATED_COPY.to_string()));
        }
        permissions::decide(&self.0, rid, decision).map_err(|(status, text)| (status.as_u16(), text))
    }
}

/// A tab's claim on starting its process, from `AppState::claim_start`. Dropping it ends the claim.
pub struct StartClaim {
    state: AppState,
    tab: String,
}

impl Drop for StartClaim {
    fn drop(&mut self) {
        self.state.0.starting.lock().unwrap().remove(&self.tab);
    }
}

/// Finds an agent's program on the PATH its tab will get. A test's swap (`with_agent_path`, `with_agent_check`) answers
/// instead when it is set.
pub(crate) struct AgentFinder {
    path_of: Option<fn(&str) -> Option<PathBuf>>,
    on_path: Option<fn(&str) -> bool>,
    profile_path: Option<std::ffi::OsString>,
    profile_pathext: Option<std::ffi::OsString>,
    read_tab_path: fn() -> Option<std::ffi::OsString>,
    tab_path: std::sync::OnceLock<Option<std::ffi::OsString>>,
    /// The `%LOCALAPPDATA%` a test named.
    local_app_data: Option<PathBuf>,
    /// Only files Command Prompt runs by their full path (`for_shell`).
    by_path: bool,
}

impl AgentFinder {
    /// The finder for a tab of a shell of `family`. Command Prompt starts a harness by the full path of its file, so
    /// there only a file it runs that way is found: one in a relative folder of the PATH, or with no ending, is passed
    /// over for the next (`passed_over`).
    pub(crate) fn for_shell(mut self, family: ShellFamily) -> Self {
        self.by_path = family == ShellFamily::Cmd;
        self
    }

    fn path_in_use(&self) -> Option<&std::ffi::OsStr> {
        self.profile_path
            .as_deref()
            .or_else(|| self.tab_path.get_or_init(self.read_tab_path).as_deref())
    }

    /// The file `command` runs from.
    pub(crate) fn path_of(&self, command: &str) -> Option<PathBuf> {
        self.paths_of(command).into_iter().next()
    }

    /// Every file `command` runs from, in PATH order. A test's swap gives its one answer.
    fn paths_of(&self, command: &str) -> Vec<PathBuf> {
        let mut paths = self.files_of(command);
        if self.by_path {
            paths.retain(|file| crate::profiles::detect::cmd_cant_run(file).is_none());
        }
        paths
    }

    /// `paths_of`, with the files Command Prompt passes over.
    fn files_of(&self, command: &str) -> Vec<PathBuf> {
        match self.path_of {
            Some(swap) => swap(command).into_iter().collect(),
            None => self
                .path_in_use()
                .map(|path| crate::profiles::detect::command_paths_in(path, command))
                .unwrap_or_default(),
        }
    }

    /// Where no command of `commands` was found for Command Prompt: the first file it passed over and why, to follow
    /// "{name} was found only as ". None when there is no such file, and for any other shell, which passes over none.
    pub(crate) fn passed_over(&self, commands: &[&str]) -> Option<String> {
        // A test's `on_path` answers for the PATH, so no file of this machine is named.
        if !self.by_path || self.on_path.is_some() {
            return None;
        }
        commands
            .iter()
            .flat_map(|command| self.files_of(command))
            .find_map(|file| crate::profiles::detect::cmd_cant_run(&file))
    }

    /// A recognised harness's own install files, under the `%LOCALAPPDATA%` a test named, else the environment's. None
    /// when a test swapped the PATH lookup and named none, so a test never finds a program installed on this machine.
    fn installs_of(&self, id: &str) -> Vec<PathBuf> {
        let Some(r) = crate::agents::recognised::get(id) else {
            return Vec::new();
        };
        let base = match (&self.local_app_data, self.path_of) {
            (Some(named), _) => Some(named.clone()),
            (None, Some(_)) => None,
            (None, None) => std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
        };
        base.map(|base| r.local_installs.iter().map(|file| base.join(file)).collect())
            .unwrap_or_default()
    }

    /// Where the manifest agent `m` runs from: each of its commands on this PATH, and then a recognised harness's own
    /// install files. Only a row that `looks_past_rejects` is looked for past a rejected folder; any other takes the
    /// first file each command resolves to, as before #359. Touches the disk, so async callers go through
    /// `spawn_blocking`.
    pub(crate) fn find(
        &self,
        m: &crate::agents::manifest::AgentManifest,
        version_of: &dyn Fn(&Path) -> Option<String>,
    ) -> Result<crate::agents::identify::Found, crate::agents::identify::Missing> {
        let looks_past = crate::agents::recognised::get(&m.id).is_some_and(|r| r.looks_past_rejects);
        let paths_of = |c: &str| {
            if looks_past {
                self.paths_of(c)
            } else {
                self.path_of(c).into_iter().collect()
            }
        };
        crate::agents::identify::find_in(m, &paths_of, &self.installs_of(&m.id), version_of)
    }

    /// What a found manifest agent starts by: its bare command when that runs the file found, else the file's path.
    /// A harness found past a rejected folder (VS Code's Copilot launcher) or in its own install folder starts by its
    /// path, since the bare command would run something else or nothing. In Command Prompt it is always the file's path.
    pub(crate) fn launch_word(&self, found: &crate::agents::identify::Found) -> String {
        if !self.by_path && self.path_of(&found.command).as_deref() == Some(found.path.as_path()) {
            found.command.clone()
        } else {
            found.path.to_string_lossy().into_owned()
        }
    }

    /// The file a tab's shell of `family` starts for the harness's word `word` (`launch_word`), on the PATH and with the
    /// endings that tab gets (`detect::shell_file`). A test's swaps answer for the PATH, so no other file of this
    /// machine is named.
    pub(crate) fn shell_file(&self, family: ShellFamily, word: &str) -> Option<PathBuf> {
        use crate::profiles::detect::{shell_file, tab_pathext};
        if !cfg!(windows) || family == ShellFamily::Wsl {
            return None;
        }
        // A path to one file, as `launch_word` gives it in Command Prompt, is that file, whatever a swap says.
        let named = Path::new(word);
        if named.is_absolute() && named.extension().is_some() && named.is_file() {
            return Some(named.to_path_buf());
        }
        match (self.path_of, self.on_path) {
            (Some(swap), _) => swap(word),
            (None, Some(_)) => None,
            (None, None) => {
                let pathext = self.profile_pathext.clone().unwrap_or_else(tab_pathext);
                shell_file(family, word, self.path_in_use().unwrap_or_default(), &pathext)
            }
        }
    }

    /// Whether `command` runs at all.
    pub(crate) fn on_path(&self, command: &str) -> bool {
        match self.on_path {
            Some(swap) => swap(command),
            // Not `path_of`, whose test swap never answered here.
            None => self.path_in_use().is_some_and(|path| {
                crate::profiles::detect::command_paths_in(path, command)
                    .iter()
                    .any(|file| !self.by_path || crate::profiles::detect::cmd_cant_run(file).is_none())
            }),
        }
    }
}

pub fn router(state: AppState) -> Router {
    // Here and not in `AppState::new`, which `with_agent_check` needs to be the only owner of.
    layout::spawn_layout_saver(&state);
    current_project::spawn_follower(&state);
    foreground::spawn_watcher(&state);
    ports::spawn_watcher(&state);
    activity::spawn_watcher(&state);
    if state.0.doctor_on_start {
        doctor::request_run(&state);
    }
    let origins: Vec<HeaderValue> = state.0.allowed_origins.iter().filter_map(|o| o.parse().ok()).collect();
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::DELETE])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE])
        // The webview is another origin and reads these from a content reply.
        .expose_headers([
            HeaderName::from_static("x-modified-ms"),
            HeaderName::from_static("x-content-hash"),
            HeaderName::from_static("x-base-hash"),
            HeaderName::from_static("x-edited-ms"),
        ]);
    Router::new()
        .route("/v1/health", get(health))
        .route("/v1/profiles", get(profiles::get).put(profiles::put))
        .route("/v1/profiles/detected", get(profiles::detected))
        .route("/v1/profiles/integration", post(profiles::integration))
        .route("/v1/profiles/{id}/agents", get(profiles::agents))
        .route("/v1/settings", get(settings::get).put(settings::put))
        .route("/v1/default-folder", get(settings::default_folder))
        .route("/v1/notify/paused", get(get_notify_paused).put(put_notify_paused))
        .route("/v1/layout", get(layout::get))
        .route(
            "/v1/layout/view",
            // Saved review drafts can fill this well past axum's 2 MiB default.
            put(layout::put_view).layer(DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route("/v1/import/windows-terminal", get(settings::windows_terminal))
        .route("/v1/projects", get(projects::get))
        .route("/v1/folders/check", get(folders::check))
        .route("/v1/references", get(references::get).put(references::put))
        .route("/v1/scripts", get(scripts::get))
        .route("/v1/scripts/allow", post(scripts::allow))
        .route("/v1/scripts/run", post(scripts::run))
        .route("/v1/tasks", get(tasks::list).post(tasks::create))
        .route("/v1/tasks/plan", post(tasks::plan))
        .route("/v1/tasks/{id}/changes", get(tasks::changes))
        .route("/v1/tasks/{id}/merge/plan", post(tasks::merge_plan))
        .route("/v1/tasks/{id}/merge", post(tasks::merge))
        .route("/v1/tasks/{id}/remove/plan", post(tasks::remove_plan))
        .route("/v1/tasks/{id}/remove", post(tasks::remove))
        .route("/v1/sessions", get(sessions::list).post(sessions::create))
        .route("/v1/sessions/reorder", post(sessions::reorder))
        .route("/v1/sessions/reopen", post(sessions::reopen))
        .route("/v1/sessions/read", post(sessions::mark_all_read))
        .route("/v1/sessions/{tab}/unread", post(sessions::mark_unread))
        .route("/v1/sessions/{tab}/read", post(sessions::mark_read))
        .route("/v1/sessions/{tab}/resume", post(sessions::resume))
        .route("/v1/sessions/{tab}/bookmark", post(history::bookmark_now))
        .route("/v1/sessions/{tab}/restart", post(sessions::restart))
        .route("/v1/sessions/{tab}/muted", put(sessions::muted))
        .route(
            "/v1/ui/view",
            put(view::put).layer(DefaultBodyLimit::max(view::MAX_BODY * 4)),
        )
        .route("/v1/sessions/{tab}/pause", post(sessions::pause))
        .route("/v1/sessions/{tab}/continue", post(sessions::cont))
        .route("/v1/sessions/{tab}/input", post(sessions::input))
        .route("/v1/sessions/{tab}/fill", post(fill::fill))
        .route("/v1/sessions/{tab}/send", post(fill::send))
        .route("/v1/sessions/{tab}/focus", post(sessions::focus))
        .route("/v1/sessions/{tab}/open", post(opens::open))
        .route("/v1/pane/opens/done", post(opens::done))
        .route("/v1/sessions/{tab}/resume-command", get(outside::tab_resume_command))
        .route("/v1/sessions/{tab}/resume-plan", get(resume_plan::resume_plan))
        .route("/v1/sessions/{tab}/resume-plan/recheck", post(resume_plan::recheck))
        .route("/v1/sessions/{tab}/open-outside", post(outside::tab_open_outside))
        .route("/v1/sessions/{tab}/recording", get(sessions::recording))
        .route("/v1/sessions/{tab}/peek", get(sessions::peek))
        .route("/v1/sessions/{tab}/resolve", post(files::resolve))
        .route("/v1/sessions/{tab}/files", get(files::list))
        .route("/v1/sessions/{tab}/tree", post(tree::tree))
        .route("/v1/sessions/{tab}/changes", post(changes::changes))
        .route("/v1/sessions/{tab}/github", post(github::github))
        .route("/v1/sessions/{tab}/github/plan", post(github::plan))
        .route("/v1/sessions/{tab}/github/create", post(github::create))
        .route("/v1/sessions/{tab}/github/merge", post(github::merge))
        .route("/v1/sessions/{tab}/github/pull", post(github::pull_action))
        .route("/v1/sessions/{tab}/github/ask", post(github::ask_agent))
        .route("/v1/sessions/{tab}/github/threads", post(github::threads))
        .route("/v1/sessions/{tab}/github/thread", post(github::thread_action))
        .route("/v1/sessions/{tab}/push", post(github::push))
        .route("/v1/pushes/stop", post(github::stop_pushes))
        .route("/v1/pushes/{id}", get(github::push_progress))
        .route("/v1/pushes/{id}/cancel", post(github::cancel_push))
        .route("/v1/sessions/{tab}/review", post(changes::review))
        .route("/v1/sessions/{tab}/comments", post(changes::comments))
        .route("/v1/sessions/{tab}/search", post(search::search))
        .route(
            "/v1/sessions/{tab}/attachments",
            post(attachments::save).layer(DefaultBodyLimit::max(files::IMAGE_CAP as usize + 1)),
        )
        .route(
            "/v1/screenshots",
            post(screenshots::save).layer(DefaultBodyLimit::max(screenshots::SHOT_CAP as usize + 1)),
        )
        .route("/v1/sessions/{tab}/paste", post(attachments::paste))
        .route("/v1/sessions/{tab}/paste-paths", post(attachments::paste_paths))
        .route("/v1/files/stat", get(files::stat))
        .route(
            "/v1/files/content",
            get(files::content)
                .put(save::save)
                .layer(DefaultBodyLimit::max(files::SAVE_PDF_CAP as usize)),
        )
        .route("/v1/files/unsave", post(save::unsave))
        .route(
            "/v1/files/merge",
            post(merge::merge).layer(DefaultBodyLimit::max(24 * 1024 * 1024)),
        )
        .route("/v1/drafts", get(drafts::list))
        .route(
            "/v1/drafts/pdf",
            get(drafts::get_pdf)
                .put(drafts::put_pdf)
                .layer(DefaultBodyLimit::max(files::SAVE_PDF_CAP as usize)),
        )
        .route(
            "/v1/drafts/one",
            get(drafts::get)
                .put(drafts::put)
                .delete(drafts::delete)
                .layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/v1/sessions/{tab}", patch(sessions::rename).delete(sessions::close))
        .route("/v1/shell-panel", post(shell_panel::open))
        .route("/v1/shell-panel/adopt", post(shell_panel::adopt))
        .route(
            "/v1/hook",
            post(hook::post).layer(DefaultBodyLimit::max(marshell_protocol::hook::HOOK_BODY_LIMIT)),
        )
        .route(
            "/v1/diagnostics/logging",
            get(diagnostics::get_logging).put(diagnostics::put_logging),
        )
        .route("/v1/diagnostics/export", post(diagnostics::post_export))
        .route("/v1/diagnostics/export/{id}/file", get(diagnostics::get_export_file))
        .route("/v1/diagnostics/export/{id}/zip", get(diagnostics::get_export_zip))
        .route("/v1/perf", get(diagnostics::get_perf))
        .route("/v1/hook/events", get(hook::events))
        .route("/v1/permissions", get(permissions::list))
        .route("/v1/permissions/{rid}/decision", post(permissions::decision))
        .route("/v1/permissions/{rid}/release", post(permissions::release))
        .route("/v1/config/file", get(config::file))
        .route("/v1/config/preview", post(config::preview))
        .route("/v1/config/preview/{id}", get(config::get_preview))
        .route("/v1/config/apply", post(config::apply))
        .route("/v1/snapshots", get(config::snapshots))
        .route("/v1/snapshots/{id}/restore", post(config::restore))
        .route("/v1/snapshots/{id}/undo", post(config::undo))
        .route("/v1/agents", get(agents::found))
        .route("/v1/agents/wsl-distros", get(agents::wsl_distros))
        .route("/v1/agents/catalog", get(catalog::catalog))
        .route("/v1/agents/own", get(catalog::get_own).put(catalog::put_own))
        .route("/v1/agents/{agent}/setup", get(agents::setup))
        .route("/v1/agents/{agent}/install", get(agents::install))
        .route("/v1/agents/{agent}/account", get(agents::account))
        .route("/v1/agents/{agent}/settings-view", get(agents::settings_view))
        .route("/v1/agents/{agent}/settings/plan", post(agents::settings_plan))
        .route("/v1/agents/{agent}/settings/undo", post(agents::settings_undo))
        .route("/v1/agents/{agent}/hooks/plan", post(agents::plan))
        .route("/v1/agents/{agent}/hooks/remove-plan", post(agents::remove_plan))
        .route("/v1/agents/{agent}/skill/plan", post(agents::skill_plan))
        .route("/v1/agents/{agent}/skill/remove-plan", post(agents::skill_remove_plan))
        .route("/v1/doctor/run", post(doctor::run))
        .route("/v1/doctor/cli", post(doctor::cli_run))
        .route("/v1/doctor/measure", post(doctor::measure_run))
        .route("/v1/doctor/report", get(doctor::report))
        .route("/v1/doctor/fix", post(doctor::fix))
        .route("/v1/doctor/fix/apply", post(doctor::fix_apply))
        .route("/v1/doctor/undo", get(doctor::last_fix).post(doctor::undo))
        .route("/v1/instructions", get(instructions::library))
        .route("/v1/instructions/save", post(instructions::save))
        .route("/v1/instructions/review", post(instructions::review))
        .route("/v1/instructions/delete", post(instructions::delete))
        .route("/v1/instructions/copy", post(instructions::copy))
        .route("/v1/history", get(history::list))
        .route("/v1/history/import", get(history::import_status))
        .route("/v1/history/storage", get(history::storage_report))
        .route("/v1/history/storage/preview", post(history::storage_preview))
        .route("/v1/history/search", get(history::search))
        .route("/v1/history/bookmarks", get(history::bookmarks))
        .route(
            "/v1/history/{agent}/{session_id}",
            get(history::conversation)
                .patch(history::patch)
                .delete(history::delete_copy),
        )
        .route(
            "/v1/history/{agent}/{session_id}/bookmarks/{turn}",
            put(history::bookmark_turn).delete(history::unbookmark_turn),
        )
        .route("/v1/history/{agent}/{session_id}/resume", post(history::resume))
        .route("/v1/history/{agent}/{session_id}/fork", post(history::fork))
        .route(
            "/v1/history/{agent}/{session_id}/resume-command",
            get(outside::history_resume_command),
        )
        .route(
            "/v1/history/{agent}/{session_id}/open-outside",
            post(outside::history_open_outside),
        )
        .route("/v1/history/{agent}/{session_id}/export", get(history::export))
        .route("/v1/history/{agent}/{session_id}/recordings", get(history::recordings))
        .route(
            "/v1/history/{agent}/{session_id}/recordings/{part}/frames",
            get(history::recording_frames),
        )
        .route("/v1/events", get(events::handler))
        .route("/v1/pty/{tab}", get(pty_ws::handler))
        .layer(axum::middleware::from_fn_with_state(state.clone(), guard::auth_guard))
        .layer(cors)
        // Host is checked before CORS can answer a preflight.
        .layer(axum::middleware::from_fn_with_state(state.clone(), guard::host_guard))
        // Outside both guards and CORS, so even rejected requests have their final status logged.
        .layer(axum::middleware::from_fn(log_request))
        .with_state(state)
}

async fn log_request(req: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    let method = req.method().clone();
    // Never retain the full URI, headers or body: they can contain tokens and user content.
    let path = req.uri().path().to_owned();
    let started = std::time::Instant::now();
    let response = next.run(req).await;
    tracing::debug!(
        %method,
        %path,
        status = response.status().as_u16(),
        duration_ms = started.elapsed().as_secs_f64() * 1000.0,
        "API request"
    );
    response
}

#[derive(serde::Deserialize, serde::Serialize)]
struct NotifyPaused {
    paused: bool,
}

async fn get_notify_paused(axum::extract::State(st): axum::extract::State<AppState>) -> Json<NotifyPaused> {
    Json(NotifyPaused {
        paused: st.notify_paused(),
    })
}

async fn put_notify_paused(
    axum::extract::State(st): axum::extract::State<AppState>,
    Json(body): Json<NotifyPaused>,
) -> axum::http::StatusCode {
    st.0.notify_paused.store(body.paused, Ordering::SeqCst);
    axum::http::StatusCode::NO_CONTENT
}

async fn health() -> Json<Health> {
    Json(Health {
        app: brand::APP_NAME.into(),
        version: env!("CARGO_PKG_VERSION").into(),
    })
}

pub struct RunningCore {
    pub endpoint: Endpoint,
    pub state: AppState,
    /// Where `start` wrote the endpoint file, so `shutdown` can delete it.
    endpoint_file: PathBuf,
    shutdown: tokio::sync::oneshot::Sender<()>,
    serve: tokio::task::JoinHandle<()>,
    /// The notifier's task, when the config named a sink. Ended with the core.
    notifier: Option<tokio::task::JoinHandle<()>>,
    /// The stuck check's tick task. Ended with the core.
    stuck_tick: tokio::task::JoinHandle<()>,
}

impl RunningCore {
    /// False once the server task has stopped, or when a panic left the sessions lock poisoned.
    pub fn is_healthy(&self) -> bool {
        !self.serve.is_finished() && !self.state.0.sessions.is_poisoned()
    }

    /// Kills every session's process tree, deletes the endpoint file (unless a newer core has replaced it),
    /// then stops the server. Works on a poisoned lock too. Done here and not in a task, because the
    /// process exits right after this returns.
    pub fn shutdown(self) {
        // First: the sessions' exits that follow are not their programs stopping, and the notifier would tell each
        // recognised harness's as a stop.
        if let Some(notifier) = &self.notifier {
            notifier.abort();
        }
        // Before the sessions end: no exit leaves a push running unseen.
        self.state.github().stop_pushes(Duration::from_secs(2));
        let sessions: Vec<_> = self
            .state
            .0
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        for s in sessions {
            s.force_kill();
        }
        // First, so it starts no new file. It is not waited for: the file it is copying is registered with
        // History, so the flush below waits for that copy, for 3 s at most; the flush's hurry also makes that copy skip its reindex.
        if let Some(importer) = self.state.0.importer.get() {
            importer.halt();
        }
        if let Some(storage) = self.state.0.storage.get() {
            storage.halt();
        }
        // After the kill, so Claude has stopped writing: a copy still waiting to settle runs now, and a reply
        // given just before closing is kept. It returns at once when nothing is pending.
        self.state.history().flush(Duration::from_secs(3));
        auth::remove_endpoint_file_if_ours(&self.endpoint_file, &self.endpoint.token);
        self.stuck_tick.abort();
        let _ = self.shutdown.send(());
    }

    /// Panics in another thread while it holds the sessions lock, so the lock is poisoned.
    #[cfg(test)]
    pub(crate) fn poison_for_test(&self) {
        std::thread::scope(|s| {
            let _ = s
                .spawn(|| {
                    let _held = self.state.0.sessions.lock();
                    panic!("poisoning the sessions lock for a test");
                })
                .join();
        });
    }

    /// Stops the server task as a crash would; the sessions keep running.
    #[cfg(test)]
    pub(crate) fn stop_server_for_test(&self) {
        self.serve.abort();
    }
}

/// `MARSHELL_PERMISSION_HOLD_SECS` clamped to 1..=580 s, or the default when unset or not a number. The cap sits
/// below the bridge's 590 s `Permission` budget (`crates/hook/src/post.rs`), so the core's answer, a deny for
/// Antigravity, always arrives before the bridge gives up and prints nothing.
fn permission_hold_from_env(value: Option<&str>) -> Duration {
    match value.and_then(|v| v.trim().parse::<u64>().ok()) {
        Some(secs) => Duration::from_secs(secs.clamp(1, 580)),
        None => DEFAULT_PERMISSION_HOLD,
    }
}

/// `MARSHELL_STUCK_QUIET_SECS` clamped to 5..=3600 s, or the default when unset or not a number.
fn stuck_quiet_from_env(value: Option<&str>) -> Duration {
    match value.and_then(|v| v.trim().parse::<u64>().ok()) {
        Some(secs) => Duration::from_secs(secs.clamp(5, 3600)),
        None => DEFAULT_STUCK_QUIET,
    }
}

/// When the first detection found no WSL profile (a cold WSL service can take longer than its 2 s limit), asks again
/// in the background with a 30 s limit and, when distros answer, adopts the new detection. It holds only a `Weak` of
/// the state, so a core that stopped meanwhile is simply gone, and it never delays start.
#[cfg(windows)]
fn spawn_second_look(state: &AppState) {
    let weak = Arc::downgrade(&state.0);
    let first = state.detected_snapshot();
    // A thread of its own, not `spawn_blocking`: a runtime that shuts down waits for its blocking tasks, and this one
    // can sit in `wsl.exe` for 30 s. Nothing joins it, so it never holds up the core's stop.
    let look = std::thread::Builder::new()
        .name("wsl-second-look".into())
        .spawn(move || {
            let Some(again) = crate::profiles::detect::second_look(
                &first,
                &|| crate::wsl::list_distros(Duration::from_secs(30)),
                &|| detect_profiles(&Probe::patient()),
            ) else {
                return;
            };
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let added = again.len().saturating_sub(first.len());
            AppState(inner).adopt_detected(again);
            tracing::info!("WSL answered after start: {added} more shell profile(s) detected");
        });
    if let Err(e) = look {
        tracing::warn!("the second look at WSL could not start: {e}");
    }
}

/// Binds 127.0.0.1 on a random port, writes `run/endpoint.json`, serves in the background.
pub async fn start(cfg: CoreConfig) -> anyhow::Result<RunningCore> {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let port = listener.local_addr()?.port();
    let endpoint = Endpoint {
        port,
        token: auth::new_token(),
        platform: Platform::current(),
    };
    // So no log line, export or error message can carry this launch's token.
    crate::diagnostics::redact::global().remember_token(&endpoint.token);
    // Looking for shells runs programs (wsl.exe can take up to 2 s): keep it off the async threads.
    let detected = tokio::task::spawn_blocking(|| detect_profiles(&Probe::system())).await?;
    // Before anything is written under the home. A failure is not fatal: the default home sits under the
    // user's profile, which is already private to the user. The first fix may walk the whole home, so it
    // runs off the async threads.
    let home = cfg.home.clone();
    match tokio::task::spawn_blocking(move || private::secure_home(&home)).await? {
        Ok(private::HomeAcl::Fixed) => tracing::info!("made the Marshell home owner-only"),
        Ok(private::HomeAcl::AlreadyPrivate) => {}
        Err(e) => tracing::warn!("could not make the Marshell home owner-only: {e:#}"),
    }
    let endpoint_file = paths::endpoint_file(&cfg.home);
    let mut state = AppState::new(endpoint.token.clone(), port, cfg.allowed_origins, cfg.home, detected)
        .with_notification_flags(cfg.notify_paused, cfg.window_hidden)
        .with_dev_build(cfg.dev_build, cfg.dev_scratch_home)
        .with_doctor_on_start(cfg.doctor_on_start)
        .with_permission_hold(permission_hold_from_env(
            std::env::var("MARSHELL_PERMISSION_HOLD_SECS").ok().as_deref(),
        ))
        .with_stuck_quiet(stuck_quiet_from_env(
            std::env::var("MARSHELL_STUCK_QUIET_SECS").ok().as_deref(),
        ));
    if let Some(in_front) = cfg.in_front {
        state = state.with_window_in_front(in_front);
    }
    if let Some(dir) = cfg.programs_dir {
        state = state.with_programs_dir(dir);
    }
    if let Some(dir) = cfg.default_folder {
        // Marshell's own folder is made here, before the endpoint is advertised, so the first shell the window asks
        // for already finds it. Only when Settings names no folder: a chosen folder lies where the person put it,
        // possibly on a drive that isn't there now, and is never made.
        let makes = state.0.settings.lock().unwrap().default_folder.is_none();
        let made = if makes {
            let own = dir.clone();
            Some(tokio::task::spawn_blocking(move || crate::folders::make_default_folder(&own)).await)
        } else {
            None
        };
        // A folder that can't be made or written is not made up for: new terminals start in the home folder, and the
        // window asks the person once for a folder (`DefaultFolder::needs_choice`).
        match made {
            Some(Ok(Err(e))) => {
                tracing::warn!("could not make the default folder: {e}");
                state.set_default_folder_usable(false);
            }
            Some(Err(e)) => {
                tracing::warn!("could not make the default folder: {e}");
                state.set_default_folder_usable(false);
            }
            _ => {}
        }
        state = state.with_default_folder(dir);
    }
    if let Some(sink) = cfg.focus {
        state = state.with_focus(sink);
    }
    // Last, so the endpoint is only advertised once the state is ready to serve.
    auth::write_endpoint_file(&endpoint_file, &endpoint)?;
    let app = router(state.clone());
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let serve = tokio::spawn(async move {
        let serve = axum::serve(listener, app).with_graceful_shutdown(async {
            let _ = rx.await;
        });
        if let Err(e) = serve.await {
            tracing::error!("core server stopped: {e}");
        }
    });
    // The server is listening: index the conversations archived before search existed, and copy the tab
    // conversations that have none, one at a time off the async threads. Dropping the handle lets it run on its own.
    let running = state.clone();
    drop(
        state
            .history()
            .catch_up(move |deadline| running.running_until(deadline)),
    );
    if let Some(roots) = cfg.import {
        state.start_importer(roots);
    }
    state.start_storage();
    #[cfg(windows)]
    spawn_second_look(&state);
    crate::gitbox::sweep::spawn(state.home().to_path_buf());
    let notifier = cfg.notify.map(|sink| crate::notify::spawn(state.clone(), sink));
    let stuck_state = state.clone();
    let stuck_tick = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        let quiet_ms = stuck_state.stuck_quiet().as_millis() as u64;
        loop {
            interval.tick().await;
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64);
            stuck_state.registry().check_stuck(now_ms, quiet_ms);
        }
    });
    tracing::info!(app_version = env!("CARGO_PKG_VERSION"), port, "core started");
    Ok(RunningCore {
        endpoint,
        state,
        endpoint_file,
        shutdown: tx,
        serve,
        notifier,
        stuck_tick,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder on a dead mapped drive can hang the look at it: it reads as not there after 2 seconds, and the look
    /// is off the async threads, so the runtime keeps answering meanwhile.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_slow_folder_reads_as_not_there() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("Marshell");
        std::fs::create_dir_all(&folder).unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new())
            .with_default_folder(folder.clone());
        assert!(st.default_folder_now().await.is_some());

        *DEFAULT_FOLDER_LAG.lock().unwrap() = Some((folder.clone(), Duration::from_secs(4)));
        let began = std::time::Instant::now();
        let found = st.default_folder_now().await;
        *DEFAULT_FOLDER_LAG.lock().unwrap() = None;
        // The folder is there, so only the wait running out reads it as not there. No upper bound on the time: a
        // busy machine may be late, and `None` already shows the look wasn't waited for.
        assert_eq!(found, None);
        let took = began.elapsed();
        assert!(took >= Duration::from_secs(2), "{took:?}");
    }

    /// #503, marshell-reviewer's round 3: the start never waits for WSL, and a restored tab whose checkout needed WSL's
    /// list of distros has its project found again beside the start, which waits for WSL. The fake WSL answers with no
    /// distro, so no share is read, and runs no ask beside the readers, so only that second look asks it.
    #[test]
    fn a_restored_tabs_project_is_found_again_beside_the_start() {
        use std::sync::Mutex;
        static ASKED_FROM: Mutex<Vec<std::thread::ThreadId>> = Mutex::new(Vec::new());
        fn fetch(_: Duration) -> files::Listing {
            ASKED_FROM.lock().unwrap().push(std::thread::current().id());
            Some(Vec::new())
        }
        let home = tempfile::tempdir().unwrap();
        let work = crate::projects::wsl_worktree_for_tests(home.path());
        let tab = marshell_protocol::api::SavedTab {
            tab_id: "w".into(),
            name: "Worktree".into(),
            agent: None,
            profile_id: "pwsh".into(),
            cwd: work.to_string_lossy().into_owned(),
            current_dir: None,
            mode: None,
            muted: false,
            elevated: false,
            preset: None,
            harness: None,
            named: None,
            terminal_background: None,
        };
        let doc = marshell_protocol::api::LayoutDoc {
            tabs: vec![tab],
            ..Default::default()
        };
        crate::layout::save(home.path(), &doc).unwrap();
        let here = std::thread::current().id();
        files::fake_wsl::with(fetch, || {
            let _st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new());
            assert!(!ASKED_FROM.lock().unwrap().contains(&here), "the start waited for WSL");
            let began = std::time::Instant::now();
            while ASKED_FROM.lock().unwrap().is_empty() && began.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        let asked = ASKED_FROM.lock().unwrap().clone();
        assert!(!asked.is_empty(), "the project was not found again");
        assert!(!asked.contains(&here), "{asked:?}");
    }

    /// Marshell's own folder that is there but can't be written to is not a place terminals start in: the home folder
    /// is, as the question to the person says, until Settings names a folder.
    #[tokio::test]
    async fn an_unusable_own_folder_is_not_started_in_unless_settings_names_a_folder() {
        let home = tempfile::tempdir().unwrap();
        let own = home.path().join("Marshell");
        std::fs::create_dir_all(&own).unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new())
            .with_default_folder(own.clone());
        assert_eq!(st.default_folder_path(), Some(own.clone()));
        assert!(st.default_folder_now().await.is_some());

        st.set_default_folder_usable(false);
        assert_eq!(st.default_folder_path(), None);
        assert_eq!(st.default_folder_now().await, None);
        // The folder is still named, for the question that says which one it is.
        assert_eq!(st.default_folder_named(), Some(own.clone()));

        let chosen = home.path().join("chosen");
        std::fs::create_dir_all(&chosen).unwrap();
        st.0.settings.lock().unwrap().default_folder = Some(chosen.to_string_lossy().into_owned());
        assert_eq!(st.default_folder_path(), Some(chosen.clone()));
        assert_eq!(
            st.default_folder_now().await,
            Some(chosen.to_string_lossy().into_owned())
        );
    }

    /// The question to the person says whether the folder is missing or there and can't be written to.
    #[tokio::test]
    async fn the_default_folder_answer_says_a_folder_that_is_there_cannot_be_written_to() {
        let home = tempfile::tempdir().unwrap();
        let blocker = home.path().join("blocker");
        std::fs::write(&blocker, "a file").unwrap();
        let own = blocker.join("Marshell");
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new())
            .with_default_folder(own.clone());
        st.set_default_folder_usable(false);
        st.0.settings.lock().unwrap().default_folder_asked = false;

        // Not there, and it still can't be made: it couldn't be made.
        let a = settings::default_folder(axum::extract::State(st.clone())).await.0;
        assert!(a.needs_choice && !a.exists && !a.unwritable);

        // There, but the probe fails: it can't be written to.
        let locked = home.path().join("Locked");
        std::fs::create_dir_all(&locked).unwrap();
        crate::folders::UNWRITABLE.lock().unwrap().push(locked.clone());
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new())
            .with_default_folder(locked.clone());
        st.set_default_folder_usable(false);
        st.0.settings.lock().unwrap().default_folder_asked = false;
        let a = settings::default_folder(axum::extract::State(st.clone())).await.0;
        assert_eq!(a.path.as_deref(), Some(locked.to_string_lossy().as_ref()));
        assert!(a.needs_choice && !a.exists && a.unwritable);

        // Usable again: neither.
        crate::folders::UNWRITABLE.lock().unwrap().retain(|p| p != &locked);
        let a = settings::default_folder(axum::extract::State(st)).await.0;
        assert!(!a.needs_choice && a.exists && !a.unwritable);
    }

    /// Settings shows the folder that is there but can't be written to as that, even when the question to the person was
    /// answered (Esc, or skipped): `unwritable` doesn't wait for `needs_choice` (#330 review).
    #[tokio::test]
    async fn an_unwritable_own_folder_is_reported_after_the_question_was_answered() {
        let home = tempfile::tempdir().unwrap();
        let locked = home.path().join("LockedAnswered");
        std::fs::create_dir_all(&locked).unwrap();
        crate::folders::UNWRITABLE.lock().unwrap().push(locked.clone());
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new())
            .with_default_folder(locked.clone());
        st.set_default_folder_usable(false);
        st.0.settings.lock().unwrap().default_folder_asked = true;
        let a = settings::default_folder(axum::extract::State(st.clone())).await.0;
        assert!(!a.needs_choice && !a.exists && a.unwritable && !a.chosen);

        // A folder Settings names says nothing of Marshell's own.
        let chosen = home.path().join("chosen");
        std::fs::create_dir_all(&chosen).unwrap();
        st.0.settings.lock().unwrap().default_folder = Some(chosen.to_string_lossy().into_owned());
        let a = settings::default_folder(axum::extract::State(st)).await.0;
        assert!(a.exists && a.chosen && !a.unwritable);
        crate::folders::UNWRITABLE.lock().unwrap().retain(|p| p != &locked);
    }

    /// A folder an administrator fixed is used again without a restart: the answer tries it again (#330 review).
    #[tokio::test]
    async fn a_fixed_own_folder_is_used_again_without_a_restart() {
        let home = tempfile::tempdir().unwrap();
        let own = home.path().join("FixedLater");
        std::fs::create_dir_all(&own).unwrap();
        crate::folders::UNWRITABLE.lock().unwrap().push(own.clone());
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().to_path_buf(), Vec::new())
            .with_default_folder(own.clone());
        st.set_default_folder_usable(false);
        let a = settings::default_folder(axum::extract::State(st.clone())).await.0;
        assert!(a.unwritable);
        assert_eq!(st.default_folder_path(), None);

        crate::folders::UNWRITABLE.lock().unwrap().retain(|p| p != &own);
        let a = settings::default_folder(axum::extract::State(st.clone())).await.0;
        assert!(a.exists && !a.unwritable && !a.needs_choice);
        assert_eq!(st.default_folder_path(), Some(own));
    }

    #[test]
    fn stuck_quiet_env_is_clamped() {
        assert_eq!(stuck_quiet_from_env(None), Duration::from_secs(600));
        assert_eq!(stuck_quiet_from_env(Some("60")), Duration::from_secs(60));
        assert_eq!(stuck_quiet_from_env(Some("1")), Duration::from_secs(5));
        assert_eq!(stuck_quiet_from_env(Some("99999")), Duration::from_secs(3600));
        assert_eq!(stuck_quiet_from_env(Some("x")), Duration::from_secs(600));
    }

    #[test]
    fn permission_hold_env_is_clamped() {
        assert_eq!(permission_hold_from_env(None), DEFAULT_PERMISSION_HOLD);
        assert_eq!(permission_hold_from_env(Some("abc")), DEFAULT_PERMISSION_HOLD);
        assert_eq!(permission_hold_from_env(Some("0")), Duration::from_secs(1));
        assert_eq!(permission_hold_from_env(Some("45")), Duration::from_secs(45));
        assert_eq!(permission_hold_from_env(Some("9999")), Duration::from_secs(580));
    }

    #[test]
    fn the_hold_clamp_ends_before_the_bridge_budget() {
        // The bridge's `Permission` budget (`crates/hook/src/post.rs`, `budget`). The core can't import the
        // hook crate, so it is written out here; change both together.
        const BRIDGE_PERMISSION_BUDGET: Duration = Duration::from_secs(590);
        let longest = permission_hold_from_env(Some("9999"));
        assert_eq!(longest, Duration::from_secs(580));
        assert!(longest < BRIDGE_PERMISSION_BUDGET);
        assert!(DEFAULT_PERMISSION_HOLD < longest);
    }

    #[test]
    fn wsl_distros_lists_each_distro_once_in_the_first_spelling() {
        use marshell_protocol::api::{Profile, ShellFamily};
        let profile = |id: &str, command: &[&str]| Profile {
            id: id.into(),
            name: id.into(),
            command: command.iter().map(|s| s.to_string()).collect(),
            family: ShellFamily::Wsl,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        };
        let doc = ProfilesDoc {
            profiles: vec![
                profile("a", &["wsl", "-d", "Ubuntu"]),
                profile("b", &["wsl", "-d", "ubuntu"]),
                profile("c", &["wsl.exe"]),
                profile("d", &["wsl", "--distribution=Debian"]),
            ],
            default_id: "a".into(),
        };
        assert_eq!(wsl_distros(&doc), ["Ubuntu", "Debian"]);
    }

    #[test]
    fn a_wsl_tab_names_its_distro_and_no_other_tab_does() {
        use marshell_protocol::api::{Profile, ShellFamily};
        let profile = |id: &str, command: &[&str], family| Profile {
            id: id.into(),
            name: id.into(),
            command: command.iter().map(|s| s.to_string()).collect(),
            family,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        };
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new(
            "t".into(),
            1,
            Vec::new(),
            home.path().into(),
            vec![
                profile("wsl-my", &["wsl.exe", "-d", "My Distro"], ShellFamily::Wsl),
                profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell),
            ],
        );
        for (tab, profile_id) in [("a", "wsl-my"), ("b", "pwsh"), ("c", "gone")] {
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
        assert_eq!(st.wsl_distro_of_tab("a").as_deref(), Some("My Distro"));
        assert_eq!(st.wsl_distro_of_tab("b"), None);
        assert_eq!(st.wsl_distro_of_tab("c"), None);
        assert_eq!(st.wsl_distro_of_tab("missing"), None);
    }

    /// A `wsl.conf` that is a link to `/dev/zero` never ends: only the first 64 KiB is read.
    #[test]
    fn a_wsl_conf_is_read_up_to_its_cap() {
        let text = read_conf_capped(std::io::repeat(b'a')).unwrap();
        assert_eq!(text.len() as u64, WSL_CONF_CAP);
        assert_eq!(
            read_conf_capped(&b"[automount]\nroot = /w\n"[..]).unwrap(),
            "[automount]\nroot = /w\n"
        );
    }

    /// A person who fixes `wsl.conf` and restarts the tab (Restart, Resume and close all go through `remove_session`)
    /// gets the new file read, whether the old answer was a root or a refusal.
    #[test]
    fn a_tabs_mount_root_is_read_again_once_its_session_is_removed() {
        static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, vec![], home.path().into(), vec![]).with_wsl_conf(|_| {
            match READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                0 => Err(std::io::ErrorKind::PermissionDenied.into()),
                _ => Ok("[automount]\nroot = /windir\n".into()),
            }
        });
        assert!(st.wsl_mount_root("a", "Ubuntu").is_err());
        assert!(st.wsl_mount_root("a", "Ubuntu").is_err());
        assert_eq!(READS.load(std::sync::atomic::Ordering::SeqCst), 1);
        // Another tab's answer is its own and stays.
        assert_eq!(st.wsl_mount_root("b", "Ubuntu").unwrap(), "/windir");
        assert!(st.remove_session("a").is_none());
        assert_eq!(st.wsl_mount_root("a", "Ubuntu").unwrap(), "/windir");
        assert_eq!(st.wsl_mount_root("b", "Ubuntu").unwrap(), "/windir");
        assert_eq!(READS.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    /// A read that started before the session was removed must not refill the cache with its old answer: a hung share,
    /// a Restart during the wait, and the restarted tab would be refused from the old timeout.
    #[test]
    fn a_read_that_began_before_the_session_was_removed_does_not_refill_the_cache() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Barrier};
        static READS: AtomicUsize = AtomicUsize::new(0);
        static STARTED: Barrier = Barrier::new(2);
        static RELEASE: Barrier = Barrier::new(2);
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, vec![], home.path().into(), vec![]).with_wsl_conf(|_| {
            match READS.fetch_add(1, Ordering::SeqCst) {
                0 => {
                    STARTED.wait();
                    RELEASE.wait();
                    Err(std::io::ErrorKind::PermissionDenied.into())
                }
                _ => Ok("[automount]\nroot = /windir\n".into()),
            }
        });
        let st = Arc::new(st);
        let first = {
            let st = st.clone();
            std::thread::spawn(move || st.wsl_mount_root("a", "Ubuntu"))
        };
        STARTED.wait();
        assert!(st.remove_session("a").is_none());
        RELEASE.wait();
        // The caller that asked before the removal still gets the answer its read gave.
        assert!(first.join().unwrap().is_err());
        assert_eq!(st.wsl_mount_root("a", "Ubuntu").unwrap(), "/windir");
        assert_eq!(READS.load(Ordering::SeqCst), 2);
    }

    /// The wait on a share is the state's own, so a test can shorten it: a reader that hangs is refused at that time.
    #[test]
    fn the_wait_on_a_share_is_the_states_timeout() {
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, vec![], home.path().into(), vec![])
            .with_wsl_conf(|_| {
                std::thread::sleep(Duration::from_secs(30));
                Ok(String::new())
            })
            .with_wsl_conf_timeout(Duration::from_millis(50));
        let started = std::time::Instant::now();
        assert!(st.wsl_mount_root("a", "Ubuntu").is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// A share that doesn't answer is `TimedOut` after the timeout, not a wait for the share.
    #[test]
    fn a_share_that_does_not_answer_times_out() {
        let hangs: WslConfReader = |_| {
            std::thread::sleep(Duration::from_secs(30));
            Ok(String::new())
        };
        let started = std::time::Instant::now();
        let err = read_conf_within(hangs, "Ubuntu", Duration::from_millis(50)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(5));
        let quick: WslConfReader = |distro| Ok(format!("{distro}'s conf"));
        assert_eq!(
            read_conf_within(quick, "Ubuntu", Duration::from_secs(5)).unwrap(),
            "Ubuntu's conf"
        );
    }
}
