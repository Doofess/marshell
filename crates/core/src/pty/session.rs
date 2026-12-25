use super::buffer::{MAX_UNACKED, OutputBuffer, SCROLLBACK_BYTES, peek_rows};
use super::dsr::{DSR_REPLY, DsrFilter};
use super::elevated::{self, HostLauncher, PtyControl};
use super::freeze::{self, FreezeError, Frozen};
use super::input::{self, InputRefusal, Spent};
use super::osc133::{Mark, Osc133Scanner, ShellState};
use super::record::{CastHeader, Osc633Strip, Recorder};
use crate::secrets;
use crate::watch::Watch;
use marshell_protocol::host::SpawnRequest;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// Runs once with the exit code when the process ends.
pub type ExitCallback = Box<dyn FnOnce(i32) + Send>;

/// Tells what a typed command line is. Called with the real words, from the reader thread, outside every session
/// lock; what it returns never holds the line.
pub type Classifier = Arc<dyn Fn(&str) -> Watch + Send + Sync>;

/// Called with each OSC 133 mark the shell prints, from the reader thread, outside every session lock.
pub type MarkCallback = Box<dyn Fn(Mark) + Send + Sync>;

pub struct SpawnSpec {
    pub argv: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    /// Variables the child must not inherit. Applied before `env`, so a name in both keeps its `env` value.
    pub env_remove: Vec<String>,
    /// Also drops every inherited variable whose name this accepts. portable-pty fills a child's environment from
    /// Marshell's own and from the registry's `Environment` values, so a list of Marshell's own names would miss a
    /// variable that only the registry holds. Decided at spawn, before `env` is applied.
    pub env_strip: Option<fn(&str) -> bool>,
    pub cols: u16,
    pub rows: u16,
    /// Called once, from the wait thread, with the exit code. Runs outside every session lock.
    pub on_exit: Option<ExitCallback>,
    /// Called for each OSC 133 prompt or command mark in the output.
    pub on_mark: Option<MarkCallback>,
    /// Where to write the asciicast recording, and the SHELL value for its header. A path that cannot
    /// be written leaves the session running without a recording.
    pub record: Option<(PathBuf, Option<String>)>,
    /// Classifies each command line the shell reports. Without it the session watches nothing.
    pub classify: Option<Classifier>,
    /// A command the shell was started with, classified at spawn and dropped at the first prompt mark.
    pub initial_command: Option<String>,
    /// The nonce the shell's integration script attests its own marks with (#434), when it was given one: then, from
    /// the shell's first mark that carries it, only those marks say what the shell is doing and where it is
    /// (`Osc133Scanner::with_nonce`).
    pub nonce: Option<SpawnNonce>,
    /// For a WSL tab, the variables of `env` its distro gets too (`TERMINAL_BACKGROUND`, #344): `WSLENV` names them after
    /// the person's own entries. Apart from the nonce's, since a tab whose shell runs no script of Marshell's has none.
    /// Empty for any other tab.
    pub wslenv: Vec<String>,
}

/// A start's nonce (`SpawnSpec::nonce`), and what carries it into a WSL distro.
#[derive(Clone, PartialEq, Eq)]
pub struct SpawnNonce {
    pub value: String,
    /// For a WSL tab, the entry (`MARSHELL_NONCE/u`) that goes at the end of the `WSLENV` the child really gets, after
    /// every other step (`apply_env`): portable-pty lays the registry's `Environment` values over Marshell's own at each
    /// spawn, so a value the person set with `setx` while Marshell runs is only known there.
    pub wslenv: Option<String>,
    /// The one-shot file Marshell's line reaches the shell in (#450, `MARSHELL_INPUT_FILE`), when the start gave the
    /// shell one: the guarded write (`Session::type_at_prompt`) writes it, the shell's insert key reads and deletes it.
    /// Only a shell that runs Marshell's script, which reads the nonce, has the keys that read it.
    pub input_file: Option<PathBuf>,
}

impl std::fmt::Debug for SpawnNonce {
    // Never in a log or a panic message: the value is the whole of the check.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SpawnNonce(..)")
    }
}

/// What the guarded write (`Session::type_at_prompt`) reads of a session, under the lock the shell's marks are folded
/// under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptReading {
    /// The last change of what the shell is doing was an attested A (#434's nonce). False for any other state, and for
    /// a tab whose shell has never attested its marks (the old rules).
    pub at_prompt: bool,
    /// The shell's own start, pinned when the core read its first attested mark (`OwnStart`), if it has one.
    pub own_start: Option<OwnStart>,
    pub exited: bool,
    pub frozen: bool,
    /// A WSL tab, whose Linux processes Windows can't see.
    pub wsl: bool,
}

/// The one process of the shell's tree that is the shell's own start (#411, pinned by #450): Git Bash's `bin\bash.exe`
/// starts the real shell, `usr\bin\bash.exe`, a moment before its first prompt. Read once, when the core reads the
/// shell's first attested mark, which comes before any line the shell runs from a prompt: the launcher's only direct
/// child that runs its own install's `usr\bin\bash.exe`. No other shell has one. Matched later by its pid and its
/// creation time together, so a program started since, a reused pid or a clock set since can't pass for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnStart {
    pub pid: u32,
    pub started: SystemTime,
    /// Where the own start is a launched harness's line (`usr\bin\bash.exe -c …`, `shell::integrate_after`), the two
    /// processes its `exec` of the leftover shell left under it, each the only child of the one before, by pid and
    /// creation time: `bin\bash.exe --init-file … -i`, then `usr\bin\bash.exe --init-file … -i`, the shell at the prompt
    /// (the owner's ruling 1 of 2026-12-11; `own_start_in`).
    pub leftover: Option<[(u32, SystemTime); 2]>,
}

/// The shell's processes as the guarded write reads them (`Session::shell_tree`, #411).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellTree {
    /// The shell's own program file name: the session's root process.
    pub root_exe: String,
    /// When the shell's own process started, `None` where that can't be read.
    pub root_started: Option<SystemTime>,
    /// Every process the shell started and every process those started, the shell left out.
    pub processes: Vec<TreeProcess>,
    /// How many processes on the shell's console aren't in `processes` (one whose parent exited drops out of the tree,
    /// and still reads the console), or `None` when the shell's console can't be told. Processes that can't be opened
    /// can't be placed and aren't counted.
    pub others_on_console: Option<usize>,
}

/// One process of a `ShellTree`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeProcess {
    pub pid: u32,
    /// The process that started it, in the tree or the shell itself.
    pub parent: u32,
    /// Its program file name.
    pub exe: String,
    /// When it started, `None` where that can't be read.
    pub started: Option<SystemTime>,
}

/// One answer to Marshell's input keys (`Mark::InputReply`), with the epoch the shell's marks were at when it came.
#[derive(Debug, Clone)]
struct InputAnswer {
    seq: u64,
    state: String,
    epoch: u64,
}

/// What `Session::start` needs of a pty, wherever it lives: the local ConPTY or the elevated helper's pipes.
pub struct PtyParts {
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub control: Box<dyn PtyControl>,
    /// Blocks until the child ends and gives its exit code.
    pub wait: Box<dyn FnOnce() -> i32 + Send>,
    pub pid: Option<u32>,
    pub elevated: bool,
}

/// The local pty's control: the portable-pty master. Closing it drops the master.
struct LocalControl {
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
}

impl PtyControl for LocalControl {
    fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        if let Some(master) = self.master.lock().unwrap().as_ref() {
            master.resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })?;
        }
        Ok(())
    }

    fn close(&self) {
        // Take it out of the mutex first: closing can block, and `resize` must not wait on it.
        let master = self.master.lock().unwrap().take();
        drop(master);
    }

    #[cfg(unix)]
    fn foreground_group(&self) -> Option<u32> {
        let group = self.master.lock().unwrap().as_ref()?.process_group_leader()?;
        u32::try_from(group).ok()
    }
}

/// The names Windows Terminal gives the programs it starts. Marshell inherits them when it is started from a shell in
/// Windows Terminal, and a session must not: a tab is not a Windows Terminal session, and a program that reads them
/// takes it for one (Copilot CLI then offers to set Windows Terminal up).
pub const HOST_TERMINAL_MARKERS: &[&str] = &["WT_SESSION", "WT_PROFILE_ID"];

/// Applies the spec's environment steps to `cmd`, in this order: `HOST_TERMINAL_MARKERS` and `env_remove`, then the
/// inherited names `env_strip` accepts, then `env` (so a profile that sets one of those names itself keeps it), then a
/// WSL tab's entries at the end of `WSLENV`: `SpawnSpec::wslenv`'s, and its nonce's last (`SpawnNonce::wslenv`).
fn apply_env(cmd: &mut CommandBuilder, spec: &SpawnSpec) {
    for k in HOST_TERMINAL_MARKERS {
        cmd.env_remove(k);
    }
    for k in &spec.env_remove {
        cmd.env_remove(k);
    }
    if let Some(strip) = spec.env_strip {
        // The names only: a value is never read here.
        let inherited: Vec<String> = cmd
            .iter_full_env_as_str()
            .filter(|(name, _)| strip(name))
            .map(|(name, _)| name.to_string())
            .collect();
        for name in inherited {
            cmd.env_remove(name);
        }
    }
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    for name in &spec.wslenv {
        // A name that isn't set would reach the distro as an empty variable, and one the person passes in is theirs.
        if cmd.get_env(name).is_some() && !passed_into_wsl(&wslenv_of(cmd), name) {
            join_wslenv(cmd, &format!("{name}/u"));
        }
    }
    if let Some(entry) = spec.nonce.as_ref().and_then(|nonce| nonce.wslenv.as_deref()) {
        join_wslenv(cmd, entry);
    }
}

/// The `WSLENV` the child gets so far, whichever layer brought it.
fn wslenv_of(cmd: &CommandBuilder) -> String {
    cmd.get_env("WSLENV")
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Puts `entry` at the end of the child's `WSLENV`, after the person's own entries.
fn join_wslenv(cmd: &mut CommandBuilder, entry: &str) {
    let own = wslenv_of(cmd);
    let own = own.trim_end_matches(':');
    let joined = if own.is_empty() {
        entry.to_string()
    } else {
        format!("{own}:{entry}")
    };
    cmd.env("WSLENV", joined);
}

/// Whether `wslenv` hands the variable `name` to a distro already. The distro matches a name by its exact case, and `/w`
/// is only for the way out of it.
fn passed_into_wsl(wslenv: &str, name: &str) -> bool {
    wslenv.split(':').any(|entry| {
        let (named, flags) = entry.split_once('/').unwrap_or((entry, ""));
        named == name && !flags.contains('w')
    })
}

/// The whole environment the child gets: Marshell's own, with `apply_env`'s steps. The elevated helper starts with
/// a fresh environment block, so the core sends it this.
pub(crate) fn child_env(spec: &SpawnSpec) -> Vec<(String, String)> {
    let mut cmd = CommandBuilder::new("");
    apply_env(&mut cmd, spec);
    cmd.iter_full_env_as_str()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

/// Opens a local pty and starts the spec's program in it.
fn local_parts(spec: &SpawnSpec) -> anyhow::Result<PtyParts> {
    let size = PtySize {
        rows: spec.rows.max(1),
        cols: spec.cols.max(1),
        pixel_width: 0,
        pixel_height: 0,
    };
    let pair = native_pty_system().openpty(size)?;
    let mut cmd = CommandBuilder::from_argv(spec.argv.iter().map(OsString::from).collect());
    if let Some(cwd) = &spec.cwd {
        cmd.cwd(cwd);
    }
    apply_env(&mut cmd, spec);
    let mut child = pair.slave.spawn_command(cmd)?;
    // Our copy of the slave must close, or the reader never sees EOF on Unix.
    drop(pair.slave);
    let pid = child.process_id();
    let reader = pair.master.try_clone_reader()?;
    let writer = pair.master.take_writer()?;
    Ok(PtyParts {
        reader,
        writer,
        control: Box::new(LocalControl {
            master: Mutex::new(Some(pair.master)),
        }),
        wait: Box::new(move || child.wait().map(|st| st.exit_code() as i32).unwrap_or(-1)),
        pid,
        elevated: false,
    })
}

/// What the WebSocket task should send next.
pub enum Pull {
    Data {
        seq: u64,
        bytes: Vec<u8>,
    },
    /// The cursor fell out of the ring: send the screen, then continue from `seq`.
    Reset {
        seq: u64,
        screen: Vec<u8>,
    },
    Exit(i32),
    Idle,
}

/// Everything about the output stream, behind one std Mutex.
/// Rule: lock, change, drop. Never hold it across `.await` or I/O.
struct Output {
    buf: OutputBuffer,
    screen: vt100::Parser,
    dsr: DsrFilter,
    marks: Osc133Scanner,
    attached: bool,
    generation: u64,
    acked: u64,
    exit: Option<(i32, Instant)>,
    reader_done: bool,
    /// Windows: ConPTY's startup cursor query has been answered by the core.
    startup_dsr_answered: bool,
}

/// What the shell's marks say about the command it is running.
#[derive(Default)]
struct CommandTrack {
    running: bool,
    ever_executed: bool,
    line: Option<String>,
    /// Counts the C, D and A marks, so a reading taken before one can tell it is stale.
    epoch: u64,
    /// What the running command is: set from its command line, or from the foreground (`Session::set_watch`).
    watch: Watch,
    /// The epoch the command line set `watch` at. A C mark moves it up with the epoch, so the foreground's later
    /// reading of the same command does not replace it.
    line_watch_epoch: Option<u64>,
    /// What the marks say the shell is doing: an A puts it at its prompt, a C runs a command. Only a tab whose marks
    /// are attested (`Session::shell_state`) reads it.
    state: ShellState,
    /// The shell has sent its first mark with the tab's nonce (`Mark::Attested`, #434): from then on its marks are
    /// attested. Until then a tab with a nonce keeps the rules of one without.
    attested: bool,
    /// The shell's own start, pinned once at its first attested mark (`OwnStart`).
    own_start: Option<OwnStart>,
    /// The tree was read for `own_start`, at the first attested mark: it is never read for it again.
    own_start_read: bool,
    /// The epoch at which a guarded write spent the prompt's offer of the input keys (#450), and why: it went past its
    /// query, or got no answer. Until the next attested A or C moves the epoch on, no write tries again.
    input_spent: Option<(u64, Spent)>,
}

impl CommandTrack {
    fn starting(classify: Option<&Classifier>, initial_command: Option<&str>) -> Self {
        let mut track = CommandTrack::default();
        if let (Some(classify), Some(line)) = (classify, initial_command) {
            track.watch = classify(line);
            track.line_watch_epoch = Some(track.epoch);
        }
        track
    }
}

/// Where the person's typing stopped (`input::KeyTail`), and whether a supported or recognised harness runs in front of
/// the shell, reading the person's keys itself (#516, the owner's ruling of 2026-12-12, question 14). While one does, a
/// key is that harness's: it neither feeds the tail nor counts as typed since the prompt.
#[derive(Default)]
struct Typing {
    tail: input::KeyTail,
    /// The tab was launched as such a harness (`Session::set_launched_harness`), and no mark that ends it has come.
    launched: bool,
    /// A mark that ends the launched harness's turn in front has come: from then on, `launched` is never set.
    launch_over: bool,
    /// The watcher named such a harness in front, at the epoch there is now (`Session::set_harness_in_front`).
    watched: bool,
}

impl Typing {
    fn harness_in_front(&self) -> bool {
        self.launched || self.watched
    }

    /// Takes every harness out of the front: the launch's turn is over, and what the watcher read is stale. When that
    /// takes the last one out, the tail starts closed: what was open, the harness read.
    fn harness_left(&mut self) {
        let was = self.harness_in_front();
        self.launched = false;
        self.launch_over = true;
        self.watched = false;
        if was {
            self.tail = input::KeyTail::default();
        }
    }
}

/// What the recording has been told about hiding output. Only the reader thread uses it.
#[derive(Default)]
struct RecState {
    strip: Osc633Strip,
    /// A "hidden" marker is the last of its kind written.
    hiding: bool,
}

/// The longest command line that leaves the core, in chars.
const MAX_COMMAND_LINE: usize = 200;

/// The first line of `text`, trimmed, scrubbed of secret flags and arguments, and capped at 200 chars on a char
/// boundary. `None` if empty.
fn shown_command_line(text: &str) -> Option<String> {
    let first = text.lines().next().unwrap_or("").trim();
    let first = secrets::scrub(first);
    let first = first.as_ref();
    let capped = match first.char_indices().nth(MAX_COMMAND_LINE) {
        Some((end, _)) => &first[..end],
        None => first,
    };
    (!capped.is_empty()).then(|| capped.to_string())
}

pub struct Session {
    id: String,
    command: Mutex<CommandTrack>,
    /// The folder the shell last reported on this PC (OSC 9;9, or OSC 7 with this PC's host; once the shell attests its
    /// marks, only its attested `633;P;Cwd`).
    cwd: Mutex<Option<PathBuf>>,
    output: Mutex<Output>,
    /// The reader thread waits here while the client is more than MAX_UNACKED behind.
    space: Condvar,
    /// Wakes the async WebSocket task when there is something new to pull.
    notify: tokio::sync::Notify,
    /// Input goes through a channel to a writer thread, so async code never blocks on the pty.
    input: mpsc::Sender<Vec<u8>>,
    /// While the guarded write runs (#450), the person's input waits here, in order, and goes once it ends, so nothing of
    /// theirs lands between Marshell's keys. `None` otherwise. Taken after `command`, never before.
    held: Mutex<Option<Vec<Vec<u8>>>>,
    /// The person typed into the tab since the shell's last attested A (`write_input`, `typed_part`): the owner's ruling 2
    /// of 2026-12-12 refuses a guarded write then. Set under `held` and `typed_tail`; cleared under `command` and
    /// `typed_tail` by an attested A, unless the typing is open there (#513).
    typed_since_prompt: AtomicBool,
    /// Where the person's typing stopped, over every write that is typing, and whether a harness in front reads it
    /// (`Typing`, #516). Taken last, after `held` or `command`, and nothing is taken under it, so a write's key, the mark
    /// that takes the harness out of the front and the A that would clear the key are read in one order.
    typed_tail: Mutex<Typing>,
    /// One guarded write at a time.
    typing: Mutex<()>,
    /// Where a test makes the next guarded write panic (`fail_typing_for_tests`). `None` outside a test.
    fault: Mutex<Option<input::TypingFault>>,
    /// The shell's answers to the input keys since the running write sent its first (`Mark::InputReply`), `None` while no
    /// write runs, and the condition the write waits on for the next. Taken after `command`, never before.
    answers: Mutex<Option<Vec<InputAnswer>>>,
    answered: Condvar,
    /// The seq of an accept key's answer that never came in time (`InputRefusal::AcceptUnanswered`), still listened for:
    /// when it comes, it is logged. Taken after `command`, never before.
    late_accept: Mutex<Option<u64>>,
    /// The one-shot file the shell's insert key reads (`SpawnNonce::input_file`).
    input_file: Option<PathBuf>,
    /// The pty's control, local or through the elevated helper. Taken out when the session ends.
    control: Mutex<Option<Arc<dyn PtyControl>>>,
    pid: Option<u32>,
    /// The session runs through the elevated helper: it takes no input from the API, cannot be paused, and is
    /// ended by closing its pipes, never by `taskkill`.
    elevated: bool,
    /// A WSL tab (its nonce goes in through `WSLENV`): Windows sees `wsl.exe`, never the Linux processes behind it.
    wsl: bool,
    /// Set when the child has exited, so a late kill cannot hit a reused pid.
    exited: Arc<AtomicBool>,
    /// Taken and called once when the child exits.
    exit_callback: Mutex<Option<ExitCallback>>,
    mark_callback: Option<MarkCallback>,
    recorder: Option<Recorder>,
    classify: Option<Classifier>,
    rec: Mutex<RecState>,
    /// Set while the process tree is frozen. Held for the whole freeze, so `on_exit` waits for it.
    frozen: Mutex<Option<Frozen>>,
}

impl Session {
    pub fn spawn(id: String, spec: SpawnSpec) -> anyhow::Result<Arc<Session>> {
        let parts = local_parts(&spec)?;
        Session::start(id, spec, parts)
    }

    /// Starts the session in the elevated helper (`launcher` starts `host_exe`). The returned error is an
    /// `ElevatedError` underneath, so a caller can tell a declined prompt from the rest.
    pub fn spawn_elevated(
        id: String,
        spec: SpawnSpec,
        launcher: &dyn HostLauncher,
        host_exe: &Path,
    ) -> anyhow::Result<Arc<Session>> {
        let request = SpawnRequest {
            argv: spec.argv.clone(),
            cwd: spec.cwd.as_ref().map(|c| c.to_string_lossy().into_owned()),
            env: child_env(&spec),
            cols: spec.cols.max(1),
            rows: spec.rows.max(1),
        };
        let remote = elevated::connect(launcher, host_exe, request).map_err(anyhow::Error::new)?;
        let parts = PtyParts {
            reader: remote.reader,
            writer: remote.writer,
            control: remote.control,
            wait: remote.wait,
            pid: Some(remote.pid),
            elevated: true,
        };
        Session::start(id, spec, parts)
    }

    /// Runs the session on the local backend but marks it elevated, so the API's guards can be tested without the
    /// helper binary. Production never calls this.
    #[doc(hidden)]
    pub fn spawn_marked_elevated_for_tests(id: String, spec: SpawnSpec) -> anyhow::Result<Arc<Session>> {
        let mut parts = local_parts(&spec)?;
        parts.elevated = true;
        Session::start(id, spec, parts)
    }

    /// The part of starting a session that does not depend on where its pty lives.
    fn start(id: String, mut spec: SpawnSpec, parts: PtyParts) -> anyhow::Result<Arc<Session>> {
        let size = PtySize {
            rows: spec.rows.max(1),
            cols: spec.cols.max(1),
            pixel_width: 0,
            pixel_height: 0,
        };
        let PtyParts {
            reader,
            mut writer,
            control,
            wait,
            pid,
            elevated,
        } = parts;
        let (input_tx, input_rx) = mpsc::channel::<Vec<u8>>();
        let wsl = spec.nonce.as_ref().is_some_and(|nonce| nonce.wslenv.is_some());
        let (nonce, input_file) = spec
            .nonce
            .take()
            .map_or((None, None), |nonce| (Some(nonce.value), nonce.input_file));
        let recorder = spec.record.take().and_then(|(path, shell)| {
            let header = CastHeader {
                cols: size.cols,
                rows: size.rows,
                started_unix: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs()),
                shell,
            };
            Recorder::start(path.clone(), header)
                .inspect_err(|e| tracing::warn!("session {id} is not recorded to {}: {e}", path.display()))
                .ok()
        });

        let session = Arc::new(Session {
            id: id.clone(),
            command: Mutex::new(CommandTrack::starting(
                spec.classify.as_ref(),
                spec.initial_command.as_deref(),
            )),
            cwd: Mutex::new(None),
            output: Mutex::new(Output {
                buf: OutputBuffer::new(SCROLLBACK_BYTES),
                screen: vt100::Parser::new(size.rows, size.cols, 0),
                dsr: DsrFilter::default(),
                marks: Osc133Scanner::with_nonce(nonce),
                attached: false,
                generation: 0,
                acked: 0,
                exit: None,
                reader_done: false,
                startup_dsr_answered: false,
            }),
            space: Condvar::new(),
            notify: tokio::sync::Notify::new(),
            input: input_tx,
            held: Mutex::new(None),
            typed_since_prompt: AtomicBool::new(false),
            typed_tail: Mutex::new(Typing::default()),
            typing: Mutex::new(()),
            fault: Mutex::new(None),
            answers: Mutex::new(None),
            answered: Condvar::new(),
            late_accept: Mutex::new(None),
            input_file,
            control: Mutex::new(Some(Arc::from(control))),
            pid,
            elevated,
            wsl,
            exited: Arc::new(AtomicBool::new(false)),
            exit_callback: Mutex::new(spec.on_exit.take()),
            mark_callback: spec.on_mark.take(),
            recorder,
            classify: spec.classify.take(),
            rec: Mutex::new(RecState::default()),
            frozen: Mutex::new(None),
        });

        std::thread::Builder::new()
            .name(format!("pty-write-{id}"))
            .spawn(move || {
                for bytes in input_rx {
                    if writer.write_all(&bytes).and_then(|_| writer.flush()).is_err() {
                        break;
                    }
                }
            })?;

        let s = session.clone();
        std::thread::Builder::new()
            .name(format!("pty-read-{id}"))
            .spawn(move || s.read_loop(reader))?;

        let s = session.clone();
        std::thread::Builder::new()
            .name(format!("pty-wait-{id}"))
            .spawn(move || {
                let code = wait();
                s.on_exit(code);
            })?;

        Ok(session)
    }

    /// True when the session runs as administrator through the helper.
    pub fn is_elevated(&self) -> bool {
        self.elevated
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// The child's process id, if it had one.
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// True once the child process has exited.
    pub fn has_exited(&self) -> bool {
        self.exited.load(Ordering::SeqCst)
    }

    /// The exit code once the child has exited. It is set before the exit callback runs,
    /// so `None` means the callback has not run yet.
    pub fn exit_code(&self) -> Option<i32> {
        self.output.lock().unwrap().exit.map(|(code, _)| code)
    }

    fn read_loop(&self, mut reader: Box<dyn Read + Send>) {
        let mut chunk = vec![0u8; 16 * 1024];
        loop {
            let n = match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            let answered = self.ingest(&chunk[..n]);
            for _ in 0..answered {
                self.write_input(DSR_REPLY.to_vec());
            }
            self.wait_for_space();
        }
        if let Some(rec) = &self.recorder {
            rec.close();
        }
        self.output.lock().unwrap().reader_done = true;
        self.notify.notify_one();
    }

    /// Appends output to the ring and the screen. Returns how many ESC[6n queries we must answer.
    fn ingest(&self, bytes: &[u8]) -> usize {
        let mut out = self.output.lock().unwrap();
        // ConPTY holds back all output until its startup query is answered, and a client can attach
        // before that query arrives, so the core answers the first one even when attached.
        let startup_pending = cfg!(windows) && !out.startup_dsr_answered;
        let (mut pass, answered) = if out.attached && !startup_pending {
            (bytes.to_vec(), 0)
        } else {
            out.dsr.filter(bytes)
        };
        if answered > 0 && !out.startup_dsr_answered {
            out.startup_dsr_answered = true;
            if out.attached {
                // The filter stops here, so release any bytes it was holding back.
                let carry = out.dsr.take_carry();
                pass.extend(carry);
            }
        }
        // Scan the raw bytes: the DSR filter may hold some back, but marks never contain ESC[6n.
        let marks = out.marks.scan(bytes);
        out.screen.process(&pass);
        out.buf.push(&pass);
        drop(out);
        // The marks are folded before the chunk is recorded: a command line in this chunk can make the rest of it
        // secret, and the foreground may already have said so before it.
        let secret_before = self.secret_label();
        // The shell's own start is pinned before its first attested marks are folded: reading the process list takes a
        // while, and nothing reads the shell as at its attested prompt until then, while the row, which the callback
        // below moves, never lags the session's own state by that long (a launched harness's leftover shell read as at
        // its prompt with its row still unknown).
        if marks.contains(&Mark::Attested) {
            self.pin_own_start();
        }
        let secret_started = self.track_command(&marks);
        let hide = secret_before.or(secret_started);
        self.notify.notify_one();
        // The recording gets what the terminal got, after the lock is dropped, but never a secret command's output.
        if let Some(rec) = &self.recorder {
            self.record_chunk(rec, &pass, &marks, hide);
        }
        // No session lock is held now: the callback takes the registry's lock.
        if let Some(cb) = &self.mark_callback {
            for mark in marks {
                cb(mark);
            }
        }
        answered
    }

    /// Writes one chunk to the recording. `hide` names the secret command whose output the chunk may hold: the watch
    /// was on before its marks were folded, or a command line in it turned the watch on. The chunk is then not
    /// recorded, even when the watch is off again by its end.
    fn record_chunk(&self, rec: &Recorder, pass: &[u8], marks: &[Mark], hide: Option<String>) {
        let mut state = self.rec.lock().unwrap();
        // The filter sees every chunk, hidden or not, to follow a sequence cut between two reads.
        let clean = state.strip.filter(pass);
        match &hide {
            Some(label) => {
                if !state.hiding {
                    state.hiding = true;
                    rec.marker(&format!("Output hidden: {label} prints secrets"));
                }
            }
            None => {
                // The watch ended between chunks (the foreground said so): the marker goes before this output.
                if state.hiding {
                    state.hiding = false;
                    rec.marker("Output recorded again");
                }
                if !clean.is_empty() {
                    rec.output(&clean);
                }
            }
        }
        for mark in marks {
            if *mark == Mark::PromptStart {
                rec.marker("prompt");
            }
        }
        if state.hiding && !self.secret_now() {
            state.hiding = false;
            rec.marker("Output recorded again");
        }
    }

    /// The label of the running command if it prints secrets.
    fn secret_label(&self) -> Option<String> {
        let track = self.command.lock().unwrap();
        track.watch.secret.then(|| track.watch.label.clone())
    }

    /// True while the watched command prints secrets.
    fn secret_now(&self) -> bool {
        self.command.lock().unwrap().watch.secret
    }

    /// Folds the shell's marks into the command tracking, before the mark callback sees them. Returns the label of
    /// a secret command that a command line among them put on watch, even if a later mark dropped it again.
    fn track_command(&self, marks: &[Mark]) -> Option<String> {
        if marks.is_empty() {
            return None;
        }
        // The classifier runs before the lock is taken.
        let watches: Vec<Option<Watch>> = marks
            .iter()
            .map(|mark| match (mark, &self.classify) {
                (Mark::CommandLine(text), Some(classify)) => Some(classify(text)),
                _ => None,
            })
            .collect();
        let mut started = None;
        // The states of late accept answers, logged after the locks drop.
        let mut late_answers = Vec::new();
        let mut track = self.command.lock().unwrap();
        for (mark, watch) in marks.iter().zip(watches) {
            match mark {
                Mark::CommandLine(text) => {
                    track.line = shown_command_line(text);
                    if let Some(watch) = watch {
                        if watch.secret {
                            started = Some(watch.label.clone());
                        }
                        track.watch = watch;
                        track.line_watch_epoch = Some(track.epoch);
                    }
                }
                // Every mark that moves the epoch on takes a harness out of the front (`Typing::harness_left`, #516), in
                // the critical section a key reads it in: a key that comes as it leaves counts.
                Mark::Executed => {
                    track.running = true;
                    track.ever_executed = true;
                    track.epoch += 1;
                    track.line_watch_epoch = track.line_watch_epoch.map(|_| track.epoch);
                    track.state = ShellState::Run;
                    self.typed_tail.lock().unwrap().harness_left();
                }
                Mark::Finished(_) | Mark::PromptStart => {
                    track.running = false;
                    track.line = None;
                    track.epoch += 1;
                    track.watch = Watch::default();
                    track.line_watch_epoch = None;
                    let mut typing = self.typed_tail.lock().unwrap();
                    typing.harness_left();
                    if *mark == Mark::PromptStart {
                        track.state = ShellState::Prompt;
                        // Only the shell's own prompt starts afresh what was typed at it: once it attests, a plain A
                        // anyone can print never reaches here (`Osc133Scanner::with_nonce`). A key left half-typed
                        // (#513) still waits in the shell's editor at this prompt, so the tab stays typed in until
                        // Ctrl+C closes it and a fresh prompt comes. A harness in front until this A read its own keys.
                        if track.attested && !typing.tail.open() {
                            self.typed_since_prompt.store(false, Ordering::SeqCst);
                        }
                    }
                }
                Mark::CommandStart => {}
                // From the shell's first attested mark, only its attested marks count: what plain ones said before is
                // forgotten, a reading taken before is stale, and only an attested C counts as a command run.
                Mark::Attested => {
                    track.attested = true;
                    track.state = ShellState::Unknown;
                    track.ever_executed = false;
                    track.epoch += 1;
                    self.typed_tail.lock().unwrap().harness_left();
                }
                // The launched harness has returned to its shell. Not checked against the launch's secret
                // (`server::sessions` does that): an end mark the harness printed only makes keys count sooner.
                Mark::HarnessEnd(_) => self.typed_tail.lock().unwrap().harness_left(),
                // The shell's answer to an input key (#450), for the guarded write waiting on it, with the epoch it came
                // at: one that comes after an attested A or C than the write began at is no answer of this prompt's.
                // Kept only while a write waits: an answer no write asked for goes nowhere, but the late answer to an
                // accept key whose write gave up waiting (the owner's ruling 5) is logged, so the log tells whether the
                // line ran. It is logged once every lock is dropped: the log's writer does file I/O.
                Mark::InputReply { seq, state } => {
                    // The answers' lock first, then the late one's, as `answer` takes them. A write that panicked holding
                    // either (#443) leaves no reason to end the tab's reader: both are taken all the same.
                    let mut answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
                    let mut late = self.late_accept.lock().unwrap_or_else(PoisonError::into_inner);
                    if *late == Some(*seq) {
                        *late = None;
                        late_answers.push(state.clone());
                    }
                    drop(late);
                    if let Some(answers) = answers.as_mut() {
                        answers.push(InputAnswer {
                            seq: *seq,
                            state: state.clone(),
                            epoch: track.epoch,
                        });
                        self.answered.notify_all();
                    }
                }
                // A remote shell's directory is not this PC's: it never becomes the current one.
                Mark::Notify(_) | Mark::Progress(_) | Mark::Bell | Mark::Remote(_) => {}
                Mark::Cwd(path) => *self.cwd.lock().unwrap() = Some(PathBuf::from(path)),
            }
        }
        drop(track);
        for state in late_answers {
            tracing::info!(
                tab = self.id.as_str(),
                state = state.as_str(),
                "The shell answered Marshell's accept key late (Allow Marshell to Input)"
            );
        }
        started
    }

    /// Sets the watch from the foreground process of the command that `epoch` was read at. Refused when a C, D or A
    /// mark came since. True when the watch changed.
    ///
    /// The command's own line is the better source of what the command is, so a watch it set stays. The process can
    /// still tell more: an alias hides `gh auth token` or `vercel login` from the line, so a reading may turn `secret`
    /// or `quiet_ports` on (it never turns either off).
    pub fn set_watch(&self, epoch: u64, watch: Watch) -> bool {
        let mut track = self.command.lock().unwrap();
        if track.epoch != epoch {
            return false;
        }
        let next = if track.line_watch_epoch == Some(epoch) {
            let mut next = track.watch.clone();
            if watch.secret && !next.secret {
                next.secret = true;
                next.label = watch.label;
            }
            next.quiet_ports |= watch.quiet_ports;
            next
        } else {
            watch
        };
        let changed = track.watch.differs(&next);
        if changed {
            track.watch = next;
        }
        changed
    }

    /// Whether a supported or recognised harness runs in front of the shell, by the watcher's reading of the command that
    /// `epoch` was read at (#516): while one does, the person's keys are its own (`write_input`). Refused when a C, D or A
    /// mark came since: that mark took any harness out of the front already (`Typing::harness_left`). A reading that
    /// names none takes the one it named out; the harness the tab was launched as stays until its own end. At the shell's
    /// attested prompt nothing is put in front (review finding 3): the person types at the shell there, and a harness the
    /// watcher reads then is one the shell started beside its prompt (`claude &`), as before it has run a command.
    pub fn set_harness_in_front(&self, epoch: u64, in_front: bool) {
        let track = self.command.lock().unwrap();
        if track.epoch != epoch {
            return;
        }
        let at_prompt = track.attested && track.state == ShellState::Prompt;
        let mut typing = self.typed_tail.lock().unwrap();
        if in_front && !at_prompt {
            typing.watched = true;
        } else if typing.watched {
            typing.watched = false;
            if !typing.harness_in_front() {
                typing.tail = input::KeyTail::default();
            }
        }
    }

    /// The tab was launched as a supported or recognised harness (#516): it runs in front, reading the person's keys
    /// itself, until its launch line's end mark or any mark that moves the epoch on. Ignored once such a mark came (a
    /// harness that exited before this was called): the keys since are the shell's. A key before this call counts.
    pub fn set_launched_harness(&self) {
        let mut typing = self.typed_tail.lock().unwrap();
        if !typing.launch_over {
            typing.launched = true;
        }
    }

    /// Whether the watched command is a login (`vercel login`'s callback): the port watcher makes no chip for a
    /// listener while it is set.
    pub fn quiet_ports(&self) -> bool {
        self.command.lock().unwrap().watch.quiet_ports
    }

    /// The last folder the shell reported, or `None` if it never reported one.
    pub fn current_cwd(&self) -> Option<PathBuf> {
        self.cwd.lock().unwrap().clone()
    }

    /// True between the shell's C mark and the next D or A mark.
    pub fn command_running(&self) -> bool {
        self.command.lock().unwrap().running
    }

    /// What the shell's attested marks say it is doing (#434), once it has sent one with the tab's nonce (`Mark::Attested`);
    /// `None` before that and for any other tab (cmd, a shell whose integration didn't load, a harness's tab), whose
    /// marks anyone can print.
    pub fn shell_state(&self) -> Option<ShellState> {
        let track = self.command.lock().unwrap();
        track.attested.then_some(track.state)
    }

    /// True once the shell has sent a C mark. A shell that never does has no integration. Once the shell attests its
    /// marks (`shell_state`), only an attested C counts.
    pub fn ever_executed(&self) -> bool {
        self.command.lock().unwrap().ever_executed
    }

    /// Whether a shell that attests its marks can be believed at its attested prompt: it has sent a C (`ever_executed`), or
    /// it said at this prompt that it sends one for each command and no command's end has belied it yet
    /// (`Osc133Scanner::marks_runs`, #538). One that does neither (pwsh without PSReadLine, bash whose DEBUG trap is the
    /// person's) stays at that prompt while a program runs.
    pub fn marks_commands(&self) -> bool {
        self.ever_executed() || self.output.lock().unwrap().marks.marks_runs()
    }

    /// How many C, D and A marks the shell has sent. A reading taken at one value is stale at another.
    pub fn command_epoch(&self) -> u64 {
        self.command.lock().unwrap().epoch
    }

    /// The command line the shell reported for the running command, as shown: its first line,
    /// trimmed and capped at 200 chars. `None` when none was reported or the command has finished.
    pub fn command_line(&self) -> Option<String> {
        self.command.lock().unwrap().line.clone()
    }

    fn wait_for_space(&self) {
        let mut out = self.output.lock().unwrap();
        while out.attached && out.exit.is_none() && out.buf.end().saturating_sub(out.acked) > MAX_UNACKED {
            out = self.space.wait(out).unwrap();
        }
    }

    fn on_exit(self: &Arc<Self>, code: i32) {
        self.exited.store(true, Ordering::SeqCst);
        // The root's own threads are gone, but a descendant it left behind stays suspended unless
        // it is resumed through the held handles. (On Unix the kernel continues an orphaned
        // stopped group itself.)
        let frozen = self.frozen.lock().unwrap().take();
        #[cfg(windows)]
        if let Some(frozen) = frozen {
            freeze::thaw_tree(&frozen);
        }
        #[cfg(not(windows))]
        drop(frozen);
        self.output.lock().unwrap().exit = Some((code, Instant::now()));
        self.space.notify_all();
        // Windows: the reader only gets EOF once the pseudoconsole is closed.
        // Take it out of the mutex first: closing can block, and `resize` must not wait on it.
        let control = self.control.lock().unwrap().take();
        if let Some(control) = control {
            control.close();
        }
        self.notify.notify_one();
        // `pull` gives up waiting for EOF after 500 ms; wake the async task so it re-pulls then.
        let s = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(550));
            s.notify.notify_one();
        });
        // Take the callback out of its mutex, then call it with no session lock held:
        // the registry's callback takes its own lock.
        let callback = self.exit_callback.lock().unwrap().take();
        if let Some(callback) = callback {
            callback(code);
        }
    }

    /// Every write to the terminal comes here: keys from the window, the token routes. While the guarded write runs
    /// (`type_at_prompt`, #450) the person's input waits, in order, and goes once it ends. A reply to a query the shell or
    /// ConPTY sent (`reports::is_query_reply`: a cursor position or status report, device attributes, the core's own
    /// answer to ConPTY's cursor query) goes at once: it answers whoever asked, which may be the shell drawing Marshell's
    /// line, and is no key at its prompt. Off Windows, a cursor report at row 1 the hold keeps as a key can only make the
    /// write wait for an answer that doesn't come, and refuse.
    ///
    /// Anything but a reply or a focus report is typing (`typed_part`), noted until the shell's next attested A, and past
    /// it while the typing ends in a key left half-typed (`input::KeyTail`, #513). Typing while a supported or recognised
    /// harness runs in front is that harness's to read (#516): it is noted nowhere.
    pub fn write_input(&self, bytes: Vec<u8>) {
        let mut held = self.held.lock().unwrap();
        // A reply that reads the same as a modified F3 key (`reports::may_be_a_key`) waits as a key does: let through, it
        // would reach the shell ahead of the person's earlier keys and between Marshell's.
        let key = !crate::server::reports::is_query_reply(&bytes) || crate::server::reports::may_be_a_key(&bytes);
        let typed = if key { typed_part(&bytes) } else { &[][..] };
        if !typed.is_empty() {
            // Read in the critical section the marks that take a harness out of the front write it in: a key that comes
            // as it leaves is the shell's.
            let mut typing = self.typed_tail.lock().unwrap();
            if !typing.harness_in_front() {
                typing.tail.feed(typed);
                self.typed_since_prompt.store(true, Ordering::SeqCst);
            }
        }
        if let Some(queue) = held.as_mut()
            && key
        {
            queue.push(bytes);
            return;
        }
        let _ = self.input.send(bytes);
    }

    /// Makes the next guarded write (`type_at_prompt`) panic at `at`, once, so a test can show how the tab recovers. No
    /// caller but a test's: nothing in Marshell sets it.
    #[doc(hidden)]
    pub fn fail_typing_for_tests(&self, at: input::TypingFault) {
        *self.fault.lock().unwrap_or_else(PoisonError::into_inner) = Some(at);
    }

    /// Panics if a test asked the write to fail at `at` (`fail_typing_for_tests`), with the fault's own lock let go.
    fn fault_at(&self, at: input::TypingFault) {
        let hit = {
            let mut fault = self.fault.lock().unwrap_or_else(PoisonError::into_inner);
            fault.take_if(|fault| *fault == at).is_some()
        };
        assert!(!hit, "a test's fault in the guarded write: {at:?}");
    }

    /// The shell's prompt as `track` says now.
    fn reading(&self, track: &CommandTrack) -> PromptReading {
        PromptReading {
            at_prompt: track.attested && track.state == ShellState::Prompt,
            own_start: track.own_start,
            exited: self.exited.load(Ordering::SeqCst),
            frozen: self.is_frozen(),
            wsl: self.wsl,
        }
    }

    /// The shell's prompt as the guarded write (`type_at_prompt`) would read it now, for a plan that types nothing (#540),
    /// with what that write would refuse of an attested prompt that a new one clears: Marshell's own line there, or
    /// typing since. In any other tab no prompt clears the typing noted, so it says nothing there; nor was the shell's
    /// own start pinned, so it is looked for now. Blocking then: it reads the process list, under no lock.
    pub fn prompt_reading(&self) -> (PromptReading, Option<InputRefusal>) {
        let (mut reading, refused, attested) = {
            let track = self.command.lock().unwrap();
            let refused = match track.input_spent {
                Some((at, why)) if at == track.epoch => Some(InputRefusal::Spent(why)),
                _ => (track.attested && self.typed_since_prompt.load(Ordering::SeqCst))
                    .then_some(InputRefusal::TypedSince),
            };
            (self.reading(&track), refused, track.attested)
        };
        if !attested {
            reading.own_start = self.find_own_start();
        }
        (reading, refused)
    }

    /// Why the shell's latest attested prompt said Marshell's input keys aren't there (`Osc133Scanner::input_refused`),
    /// while it is at that prompt (#540). None from a shell that offers them, or that gave no reason.
    pub fn input_refused(&self) -> Option<String> {
        self.output.lock().unwrap().marks.input_refused().map(str::to_string)
    }

    /// Types `line` at the shell's prompt and runs it, only if `check` passes on the shell's prompt as read now and the
    /// shell itself says its line is ready (#450, ADR 0007). Blocking: it waits for the shell's answers.
    ///
    /// 1. Under the lock the shell's marks are folded under, the reading is taken and `check` runs; the shell's latest
    ///    attested A must have offered Marshell's input keys (`Osc133Scanner::input_offer`), no write may have spent
    ///    that offer, and nothing may have been typed into the tab since that A (`typed_since_prompt`). From here the
    ///    person's input is held (`write_input`), and the query key goes.
    /// 2. The shell answers `ready` with the next seq, at the same epoch: its line is empty and primary, and every key
    ///    typed before the query (type-ahead, a focus report) was read first, since the key comes after them.
    /// 3. The one-shot file gets the line, and the insert key goes: `inserted`, from the shell's own editor API.
    /// 4. The accept key goes: `accepted`, from a handler that runs only the line it armed, unchanged.
    ///
    /// Any other answer, a late one (an older seq), a query's or insert's after an attested A or C, or none within
    /// `timeout` refuses; after a refused or unanswered insert the abort key follows and the file is removed, but never
    /// after the accept key, whose answer counts after a prompt drawn again (`insert_and_accept`). The person's held
    /// input then goes, in order. Once the query goes unanswered or the insert key went, the offer is spent until the
    /// shell's next attested A (`Spent`), so a second write never joins the first; why it is spent says whether
    /// Marshell's line ran, or may have, and so whether its next prompt follows.
    ///
    /// `check` may read the process list (`shell_tree`), which takes no lock of this session's, and must not take any
    /// other lock or wait: the reader thread waits for it. `line` must hold no control character (the caller checks).
    pub fn type_at_prompt<E>(
        &self,
        check: impl FnOnce(&PromptReading) -> Result<(), E>,
        refuse: impl Fn(InputRefusal) -> E,
        line: &str,
        timeout: Duration,
    ) -> Result<(), E> {
        // A write that panicked before its first key (#443) left this lock poisoned, and guards nothing but one write at a
        // time: the next write takes it all the same. The panic itself reached that write's caller, nothing typed.
        let _one = self.typing.lock().unwrap_or_else(PoisonError::into_inner);
        self.fault_at(input::TypingFault::BeforeKeys);
        let track = self.command.lock().unwrap();
        // The output lock after the command lock: nothing takes them the other way round (`ingest` drops the output
        // lock before it folds the marks).
        let (offer, why) = {
            let out = self.output.lock().unwrap();
            (out.marks.input_offer(), out.marks.input_refused().map(str::to_string))
        };
        check(&self.reading(&track))?;
        // First: a shell started with no file never offers the keys, and the reason is the start, not the shell.
        let Some(file) = self.input_file.clone() else {
            return Err(refuse(InputRefusal::NoFile));
        };
        let Some(seq) = offer else {
            return Err(refuse(InputRefusal::NotOffered(why)));
        };
        if let Some((at, why)) = track.input_spent
            && at == track.epoch
        {
            return Err(refuse(InputRefusal::Spent(why)));
        }
        let epoch = track.epoch;
        // Read under the lock the person's keys come in under, as the hold begins: a key typed after this waits.
        let mut held = self.held.lock().unwrap();
        if self.typed_since_prompt.load(Ordering::SeqCst) {
            return Err(refuse(InputRefusal::TypedSince));
        }
        *held = Some(Vec::new());
        drop(held);
        *self.answers.lock().unwrap_or_else(PoisonError::into_inner) = Some(Vec::new());
        let _ = self.input.send(input::KEY_QUERY.to_vec());
        drop(track);
        // From the query key on, a panic is caught here rather than left to the caller (#443, review round 2): Marshell's
        // keys may have reached the shell, so the line may have run, and what follows must still run, or the person's
        // keys stay held for good.
        let (result, spent) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.transact(seq, epoch, &file, line, timeout)
        }))
        .unwrap_or_else(|_| self.interrupted(&file));
        *self.answers.lock().unwrap_or_else(PoisonError::into_inner) = None;
        if let Some(spent) = spent {
            self.command.lock().unwrap_or_else(PoisonError::into_inner).input_spent = Some(spent);
        }
        // The person's input, in order, under the lock every write is sent under.
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        for bytes in held.take().unwrap_or_default() {
            let _ = self.input.send(bytes);
        }
        drop(held);
        result.map_err(refuse)
    }

    /// What `type_at_prompt` answers when its steps after the query key panicked (#443): the line may have run, and the
    /// offer is spent as by a line that ran (`Spent::Used`), at the epoch there is now, so no second write joins it before
    /// the shell's next attested prompt. No key of Marshell's follows: an abort could reach whatever the line started.
    /// The one-shot file is removed, and the locks those steps take are freed of the panic's poison, so the reader
    /// thread, which takes them for every answer and mark, and the tab's next write go on as before.
    fn interrupted(&self, file: &Path) -> (Result<(), InputRefusal>, Option<(u64, Spent)>) {
        self.answers.clear_poison();
        self.late_accept.clear_poison();
        self.command.clear_poison();
        input::remove_one_shot(file);
        tracing::error!(
            "session {}: Marshell's write panicked after its first key, so its line may have run (Allow Marshell to \
             Input)",
            self.id
        );
        (
            Err(InputRefusal::Interrupted),
            Some((self.command_epoch(), Spent::Used)),
        )
    }

    /// Steps 2 to 4 of `type_at_prompt`, once the query key went with the shell's last seq `seq` at `epoch`. With it, why
    /// the prompt's offer is spent, if it is: the query got no answer, or another than its own, so the shell's seq is no
    /// longer known (`Spent::Unanswered`); or the insert key went, and the line ran or may have (`Spent::Used`) or didn't
    /// (`Spent::NotRun`: the insert refused or unanswered, or the accept refused). A query the shell answered with a
    /// refusal spends nothing: its answer moved the seq on (`Osc133Scanner::input_offer`), and the person may clear the
    /// line and try again at the same prompt. The offer is spent at the epoch of the last answer the write took: a prompt
    /// drawn again before the accept's answer (`Spent` at its own epoch) is the one the line ran from, or may have. Where
    /// a key went unanswered, or the abort key followed, it is spent at the epoch when the write ended (stage 1's review,
    /// Minor 1): that key may still wait in the queue at a prompt drawn again meanwhile.
    fn transact(
        &self,
        seq: u64,
        epoch: u64,
        file: &Path,
        line: &str,
        timeout: Duration,
    ) -> (Result<(), InputRefusal>, Option<(u64, Spent)>) {
        match self.answer(seq + 1, epoch, input::READY, timeout) {
            Ok(()) => {}
            Err(InputRefusal::Answer(state)) => return (Err(InputRefusal::Answer(state)), None),
            // No answer: the key may still wait in the queue, at whatever prompt the shell drew since (stage 1's review,
            // Minor 1), so the prompt spent is the one there is now.
            Err(InputRefusal::Timeout) => {
                return (
                    Err(InputRefusal::Timeout),
                    Some((self.command_epoch(), Spent::Unanswered)),
                );
            }
            Err(other) => return (Err(other), Some((epoch, Spent::Unanswered))),
        }
        // Nothing typed, and the shell's seq is known: a file Marshell couldn't write spends nothing.
        if let Err(e) = input::write_one_shot(file, seq + 2, line) {
            return (Err(InputRefusal::Write(e.to_string())), None);
        }
        let (result, at) = self.insert_and_accept(seq, epoch, file, timeout);
        let why = match result {
            Ok(()) | Err(InputRefusal::AcceptUnanswered | InputRefusal::AcceptMoved(_)) => Spent::Used,
            Err(_) => Spent::NotRun,
        };
        (result, Some((at, why)))
    }

    /// Steps 3 and 4 of `type_at_prompt`, once the file holds the line, with the epoch of the last answer taken.
    ///
    /// The abort key follows only a refused or unanswered insert: it takes Marshell's line out again if the shell armed
    /// it late and it is still unchanged, and otherwise does nothing. Once the accept key went, no abort follows (the
    /// owner's ruling 5, 2026-12-10): an accept the shell refused cleaned its own line, and one it didn't answer may
    /// still be in the console's queue and run the line, so an abort would go to whatever that line starts.
    ///
    /// The accept's answer counts at whatever epoch it comes (review round 3, Minor 1). Inside one line editor, with
    /// the person's keys held, only a prompt drawn again (`InvokePrompt`) moves the epoch, and the script keeps the
    /// armed line across it: `accepted` is the handler's word that it ran the armed line unchanged, and `no-changed`
    /// that it took the line out. Any other answer after the epoch moved can't say where the line went, so it may have
    /// run (`AcceptMoved`), logged with its notice as an unanswered accept is.
    fn insert_and_accept(
        &self,
        seq: u64,
        epoch: u64,
        file: &Path,
        timeout: Duration,
    ) -> (Result<(), InputRefusal>, u64) {
        let _ = self.input.send(input::KEY_INSERT.to_vec());
        if let Err(refused) = self.answer(seq + 2, epoch, input::INSERTED, timeout) {
            // The shell reads and deletes it first, whatever it answers; one it never read stays unless removed here.
            input::remove_one_shot(file);
            let _ = self.input.send(input::KEY_ABORT.to_vec());
            // Spent at the epoch there is now, not the query's (stage 1's review, Minor 1): a prompt drawn again since
            // is where the abort key, and its answer, still go.
            return (Err(refused), self.command_epoch());
        }
        // Review Minor 4 of stage 2: the shell's `rm` should have deleted it, but its answer can't say so.
        input::remove_one_shot(file);
        let _ = self.input.send(input::KEY_ACCEPT.to_vec());
        self.fault_at(input::TypingFault::AfterAccept);
        let Some(answer) = self.wait_answer(seq + 3, timeout, true) else {
            // The same: the accept key may still wait in the queue at a prompt drawn again since. Its answer comes ahead
            // of anything the line it runs prints, so no prompt that line leads to is folded yet.
            return (Err(InputRefusal::AcceptUnanswered), self.command_epoch());
        };
        let result = match answer.state.as_str() {
            input::ACCEPTED => Ok(()),
            _ if answer.epoch == epoch || answer.state == input::CHANGED => Err(InputRefusal::Answer(answer.state)),
            _ => Err(InputRefusal::AcceptMoved(answer.state)),
        };
        (result, answer.epoch)
    }

    /// Waits for the shell's answer numbered `seq`: `want` at `epoch` lets the write go on, and an answer after an
    /// attested A or C is `Moved`. No answer refuses (`wait_answer`).
    fn answer(&self, seq: u64, epoch: u64, want: &str, timeout: Duration) -> Result<(), InputRefusal> {
        let answer = self.wait_answer(seq, timeout, false).ok_or(InputRefusal::Timeout)?;
        if answer.epoch != epoch {
            return Err(InputRefusal::Moved);
        }
        if answer.state != want {
            return Err(InputRefusal::Answer(answer.state));
        }
        Ok(())
    }

    /// The shell's answer numbered `seq`, or `None` when none came. An answer with another seq is a late one, from a
    /// write that gave up waiting, and is passed over. No answer within `timeout` of time awake (`input::awake`: a wait
    /// the PC slept through counts as one slice) is `None`; an accept key's (`accept`) is still listened for
    /// (`late_accept`), decided under the lock the answers come in under, so it is heard however soon it comes.
    fn wait_answer(&self, seq: u64, timeout: Duration, accept: bool) -> Option<InputAnswer> {
        let mut left = timeout;
        let mut answers = self.answers.lock().unwrap();
        loop {
            if let Some(answer) = answers.iter().flatten().find(|a| a.seq == seq) {
                return Some(answer.clone());
            }
            if left.is_zero() || self.exited.load(Ordering::SeqCst) {
                if accept {
                    *self.late_accept.lock().unwrap() = Some(seq);
                }
                return None;
            }
            let slice = left.min(input::ANSWER_SLICE);
            let before = Instant::now();
            answers = self.answered.wait_timeout(answers, slice).unwrap().0;
            left = left.saturating_sub(input::awake(before.elapsed(), slice));
        }
    }

    /// Pins the shell's own start (`OwnStart`) when the core reads the shell's first attested mark: where the shell is
    /// Git Bash's launcher, its only direct child that runs the same install's `usr\bin\bash.exe` (`own_start_in`), read
    /// now, before any line the shell runs from a prompt. Nothing is pinned for any other shell, nor where the tree or
    /// its creation times can't be read, so nothing is exempt there.
    /// Blocking: it reads the process list, under no lock of this session's.
    fn pin_own_start(&self) {
        self.pin_own_start_with(|| self.find_own_start());
    }

    /// `pin_own_start` with the tree read by `find`, which runs at the first attested mark alone: a later one finds
    /// the shell's own children (a background `bash` started from a prompt), never its start. A
    /// write that reads the tab between the two steps finds nothing pinned, and refuses.
    fn pin_own_start_with(&self, find: impl FnOnce() -> Option<OwnStart>) {
        {
            let mut track = self.command.lock().unwrap();
            if track.own_start_read {
                return;
            }
            track.own_start_read = true;
        }
        if let Some(own) = find() {
            self.command.lock().unwrap().own_start = Some(own);
        }
    }

    fn find_own_start(&self) -> Option<OwnStart> {
        let root = self.pid?;
        own_start_of(
            root,
            super::image_path(root),
            || self.shell_tree(),
            super::image_path,
            super::process_argv,
        )
    }

    /// The shell's program and every process it started, and every process those started, each with its parent and when
    /// it started (`None` where that can't be read). `None` when the tree can't be read whole (a process that can't be
    /// queried, the shell gone, or off Windows). Blocking; takes no lock of this session's.
    pub fn shell_tree(&self) -> Option<ShellTree> {
        #[cfg(windows)]
        {
            let pid = self.pid.filter(|_| !self.exited.load(Ordering::SeqCst))?;
            super::proctree::shell_tree(pid)
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    /// Whether the program in the session asked for bracketed paste (DECSET 2004).
    pub fn bracketed_paste(&self) -> bool {
        self.output.lock().unwrap().screen.screen().bracketed_paste()
    }

    /// Copies the last rendered rows as plain text while holding the output lock.
    pub fn peek(&self, lines: usize) -> Vec<String> {
        let out = self.output.lock().unwrap();
        peek_rows(out.screen.screen(), lines)
    }

    /// Ignores 0x0 (a minimized window reports it).
    pub fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        if cols == 0 || rows == 0 {
            return Ok(());
        }
        // The lock is let go before the call: through the administrator helper it can wait on a pipe write, and
        // Close needs this lock to end the session.
        let control = self.control.lock().unwrap().clone();
        if let Some(control) = control {
            control.resize(cols, rows)?;
        }
        // vt100 0.16; on 0.15 this is `parser.set_size(rows, cols)`.
        let changed = {
            let mut out = self.output.lock().unwrap();
            let changed = out.screen.screen().size() != (rows, cols);
            out.screen.screen_mut().set_size(rows, cols);
            changed
        };
        if changed && let Some(rec) = &self.recorder {
            rec.resize(cols, rows);
        }
        Ok(())
    }

    /// The file this session is recorded to. `None` when recording never started or a disk error stopped it.
    pub fn recording_path(&self) -> Option<PathBuf> {
        self.recorder
            .as_ref()
            .filter(|r| r.is_recording())
            .map(|r| r.path().to_path_buf())
    }

    /// The recording while its writer still holds the file, including a pending close.
    pub fn open_recording(&self) -> Option<PathBuf> {
        self.recorder
            .as_ref()
            .filter(|r| r.is_recording() && !r.is_closed())
            .map(|r| r.path().to_path_buf())
    }

    /// A renderer connected. Returns a generation number for `detach`, and the offset where live
    /// output starts. From that exact byte the renderer (xterm) answers queries itself and the core
    /// stops answering cursor queries, so no query falls between the two.
    pub fn attach(&self) -> (u64, u64) {
        let mut out = self.output.lock().unwrap();
        let carry = out.dsr.take_carry();
        out.screen.process(&carry);
        out.buf.push(&carry);
        out.attached = true;
        out.generation += 1;
        (out.generation, out.buf.end())
    }

    /// Only the latest connection may detach (a reconnect replaces the old socket).
    pub fn detach(&self, generation: u64) {
        let mut out = self.output.lock().unwrap();
        if out.generation == generation {
            out.attached = false;
        }
        drop(out);
        self.space.notify_all();
    }

    /// The client has everything before `from`.
    pub fn resume(&self, from: u64) {
        let mut out = self.output.lock().unwrap();
        out.acked = from.min(out.buf.end());
        drop(out);
        self.space.notify_all();
        self.notify.notify_one();
    }

    pub fn ack(&self, upto: u64) {
        let mut out = self.output.lock().unwrap();
        let upto = upto.min(out.buf.end());
        if upto > out.acked {
            out.acked = upto;
        }
        drop(out);
        self.space.notify_all();
    }

    pub fn pull(&self, cursor: u64, max: usize) -> Pull {
        let out = self.output.lock().unwrap();
        match out.buf.read_from(cursor, max) {
            None => Pull::Reset {
                seq: out.buf.end(),
                screen: out.screen.screen().state_formatted(),
            },
            Some(bytes) if !bytes.is_empty() => Pull::Data { seq: cursor, bytes },
            Some(_) => match out.exit {
                // All output is out once the reader is done; on Windows EOF can be late, so give up after 500 ms.
                Some((code, at)) if out.reader_done || at.elapsed() > Duration::from_millis(500) => Pull::Exit(code),
                _ => Pull::Idle,
            },
        }
    }

    /// Bytes waiting after `cursor` (used for the 64 KiB flush rule).
    pub fn available(&self, cursor: u64) -> u64 {
        self.output.lock().unwrap().buf.end().saturating_sub(cursor)
    }

    pub fn notified(&self) -> tokio::sync::futures::Notified<'_> {
        self.notify.notified()
    }

    /// (end of stream, acked). For tests and the perf panel.
    pub fn counters(&self) -> (u64, u64) {
        let out = self.output.lock().unwrap();
        (out.buf.end(), out.acked)
    }

    /// Politely kills the whole process tree. Never blocks the caller.
    /// Unix: SIGHUP now, SIGKILL after 2 s if the child has not exited by then.
    /// Windows: taskkill /T /F on a helper thread.
    pub fn kill(&self) {
        if self.exited.load(Ordering::SeqCst) {
            return;
        }
        self.thaw();
        if self.elevated {
            self.close_control();
        } else if let Some(pid) = self.pid {
            kill_tree(pid, self.exited.clone());
        }
    }

    /// Kills the whole process tree right now and waits for it. Use when the process is about to exit.
    pub fn force_kill(&self) {
        if self.exited.load(Ordering::SeqCst) {
            return;
        }
        self.thaw();
        if self.elevated {
            self.close_control();
        } else if let Some(pid) = self.pid {
            force_kill_tree(pid);
        }
    }

    /// Closes the pipes to the helper, which ends the shell and its tree. A core that is not elevated could not
    /// `taskkill` an elevated process anyway.
    fn close_control(&self) {
        let control = self.control.lock().unwrap().take();
        if let Some(control) = control {
            control.close();
        }
    }

    /// Freezes the whole process tree, or none of it. Freezing a frozen session does nothing.
    pub fn freeze(&self) -> Result<(), FreezeError> {
        if self.elevated {
            return Err(FreezeError::Elevated);
        }
        let mut frozen = self.frozen.lock().unwrap();
        if frozen.is_some() {
            return Ok(());
        }
        let Some(pid) = self.pid.filter(|_| !self.exited.load(Ordering::SeqCst)) else {
            return Err(FreezeError::NotRunning);
        };
        #[cfg(unix)]
        let foreground = self.control.lock().unwrap().as_ref().and_then(|c| c.foreground_group());
        #[cfg(not(unix))]
        let foreground = None;
        *frozen = Some(freeze::freeze_tree(pid, foreground).map_err(|()| FreezeError::Partial)?);
        Ok(())
    }

    /// Thaws a frozen session. Does nothing if it is not frozen.
    pub fn thaw(&self) {
        let frozen = self.frozen.lock().unwrap().take();
        if let Some(frozen) = frozen {
            freeze::thaw_tree(&frozen);
        }
    }

    pub fn is_frozen(&self) -> bool {
        self.frozen.lock().unwrap().is_some()
    }

    /// The programs running in front of the shell as `(pid, name)`, outermost first, the names as
    /// `detect::program_name` gives them. Empty when the shell has no child. `None` when this cannot be read.
    /// Blocking.
    pub fn foreground_chain_pids(&self) -> Option<Vec<(u32, String)>> {
        let pid = self.pid.filter(|_| !self.exited.load(Ordering::SeqCst))?;
        #[cfg(windows)]
        {
            super::proctree::foreground_chain_pids(pid)
        }
        #[cfg(target_os = "linux")]
        {
            let group = self
                .control
                .lock()
                .unwrap()
                .as_ref()
                .and_then(|c| c.foreground_group())?;
            if group == pid {
                return Some(Vec::new());
            }
            let comm = std::fs::read_to_string(format!("/proc/{group}/comm")).ok()?;
            Some(vec![(group, crate::profiles::detect::program_name(comm.trim()))])
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = pid;
            None
        }
    }

    /// `foreground_chain_pids`, each process with when it started, read with the chain itself (`None` where that isn't
    /// read: off Windows). Blocking.
    pub fn foreground_chain_started(&self) -> Option<Vec<(u32, String, Option<std::time::SystemTime>)>> {
        #[cfg(windows)]
        {
            let pid = self.pid.filter(|_| !self.exited.load(Ordering::SeqCst))?;
            super::proctree::foreground_chain_started(pid)
        }
        #[cfg(not(windows))]
        {
            let chain = self.foreground_chain_pids()?;
            Some(chain.into_iter().map(|(pid, name)| (pid, name, None)).collect())
        }
    }

    /// The programs running in front of the shell, outermost first, as `detect::program_name` names them.
    /// Empty when the shell has no child. `None` when this cannot be read.
    pub fn foreground_chain(&self) -> Option<Vec<String>> {
        Some(names_of(&self.foreground_chain_pids()?))
    }

    /// The words of the deepest foreground process's command line. `None` when nothing runs or it cannot be read.
    /// Blocking.
    pub fn foreground_argv(&self) -> Option<Vec<String>> {
        argv_of(&self.foreground_chain_pids()?)
    }
}

/// The shell's own start (`own_start_in`), where the shell `root` runs `root_image`: the tree is read (`read_tree`, every
/// process on the PC) only when that is Git Bash's launcher, the one shell that has an own start (stage 1's review,
/// Minor 2).
fn own_start_of(
    root: u32,
    root_image: Option<PathBuf>,
    read_tree: impl FnOnce() -> Option<ShellTree>,
    image_of: impl Fn(u32) -> Option<PathBuf>,
    argv_of: impl Fn(u32) -> Option<Vec<String>>,
) -> Option<OwnStart> {
    let root_image = root_image?;
    git_bash_install(&root_image)?;
    own_start_in(root, &root_image, &read_tree()?, image_of, argv_of)
}

/// The shell's own start in `tree` (`OwnStart`), where the shell `root` runs `root_image`, with each process's program
/// file read by `image_of` and its command line by `argv_of`: Git Bash's launcher alone has one (review Minor 1 of
/// #450's stage 1 fix round), so any other shell, PowerShell among them, pins nothing and a child of its own name still
/// refuses (the owner's ruling 16). It is the only direct child that runs `usr\bin\bash.exe` of the launcher's own
/// install (`starts_git_bash`), with the chain a launched harness's line leaves under it, if it is exactly that
/// (`leftover_chain`).
fn own_start_in(
    root: u32,
    root_image: &Path,
    tree: &ShellTree,
    image_of: impl Fn(u32) -> Option<PathBuf>,
    argv_of: impl Fn(u32) -> Option<Vec<String>>,
) -> Option<OwnStart> {
    git_bash_install(root_image)?;
    let program = crate::profiles::detect::program_name;
    let mut own = tree.processes.iter().filter(|p| {
        p.parent == root
            && program(&p.exe) == "bash"
            && image_of(p.pid).is_some_and(|image| starts_git_bash(root_image, &image))
    });
    let found = own.next()?;
    if own.next().is_some() {
        return None;
    }
    Some(OwnStart {
        pid: found.pid,
        started: found.started?,
        leftover: leftover_chain(found.pid, root_image, tree, &image_of, &argv_of),
    })
}

/// The owner's ruling 1 of 2026-12-11: below the own start `own`, the chain a launched harness's line leaves when it
/// `exec`s the leftover shell (`shell::integrate_after`), which Cygwin's exec keeps as one waiting process under the
/// next. Only exactly this, each step the only child of the one before and its image of the launcher's install:
/// - `own` runs a `-c` line, after only Git Bash's login and interactive flags: a plain tab's own start runs
///   `--init-file … -i`, so a Git Bash its rc started before the first prompt is never pinned;
/// - then the launcher `bin\bash.exe --init-file … -i`;
/// - then `usr\bin\bash.exe --init-file … -i`, the shell at the prompt.
///
/// `None` for anything else, a command line that can't be read included: what runs below the own start then refuses.
fn leftover_chain(
    own: u32,
    root_image: &Path,
    tree: &ShellTree,
    image_of: &dyn Fn(u32) -> Option<PathBuf>,
    argv_of: &dyn Fn(u32) -> Option<Vec<String>>,
) -> Option<[(u32, SystemTime); 2]> {
    let install = git_bash_install(root_image)?;
    let only_child = |parent: u32| {
        let mut children = tree.processes.iter().filter(|p| p.parent == parent);
        let child = children.next()?;
        children.next().is_none().then_some(child)
    };
    let shell_at_prompt =
        |pid: u32| argv_of(pid).is_some_and(|argv| argv.len() == 4 && argv[1] == "--init-file" && argv[3] == "-i");
    if !argv_of(own).is_some_and(|argv| runs_a_line(&argv)) {
        return None;
    }
    let launcher = only_child(own)?;
    let launcher_install = image_of(launcher.pid).and_then(|image| git_bash_install(&image));
    if launcher_install.as_deref() != Some(install.as_str()) || !shell_at_prompt(launcher.pid) {
        return None;
    }
    let shell = only_child(launcher.pid)?;
    if !image_of(shell.pid).is_some_and(|image| starts_git_bash(root_image, &image)) || !shell_at_prompt(shell.pid) {
        return None;
    }
    Some([(launcher.pid, launcher.started?), (shell.pid, shell.started?)])
}

/// How many of the first programs of `chain` (the names in front of the shell, outermost first) are the shell's own start,
/// where the shell runs `root_image`: what the person's shell is, never what it runs (#538). `image_of` reads the program
/// file of a place in the chain and `argv_of` its words.
///
/// Git Bash's launcher: the same install's `usr\bin\bash.exe` it starts (`starts_git_bash`), and, only where that runs a
/// launched harness's `-c` line (`runs_a_line`), the launcher and the shell that line leaves under it. The places alone
/// tell them, with no pin (`OwnStart`) and no `--init-file`: the row is read before the first attested mark, and with the
/// integration off, too. So this is for what the row shows, and the guarded write keeps its own, stricter rule
/// (`own_start_in`).
///
/// `wsl.exe`: Windows's own only starts the installed one, which starts a `wslhost.exe` with every interactive shell, for
/// the Windows programs that shell runs. Those are the installed one's later children, so the chain, which takes the
/// newest child, goes past `wslhost` to them. Nothing for any other shell.
pub(crate) fn own_start_len(
    root_image: &Path,
    chain: &[String],
    image_of: impl Fn(usize) -> Option<PathBuf>,
    mut argv_of: impl FnMut(usize) -> Option<Vec<String>>,
) -> usize {
    let named = |at: usize, name: &str| chain.get(at).is_some_and(|n| n == name);
    if crate::profiles::detect::program_name(&root_image.to_string_lossy()) == "wsl" {
        // A `wsl` the person runs from inside is Windows's own again, so it is never taken for the installed one.
        let installed =
            windows_own_wsl(root_image) && named(0, "wsl") && image_of(0).is_some_and(|image| !windows_own_wsl(&image));
        let own = usize::from(installed);
        return own + usize::from(named(own, "wslhost"));
    }
    let Some(install) = git_bash_install(root_image) else {
        return 0;
    };
    let bash = |at: usize| named(at, "bash").then(|| image_of(at)).flatten();
    let real = |at: usize| bash(at).is_some_and(|image| starts_git_bash(root_image, &image));
    let launcher = |at: usize| bash(at).and_then(|image| git_bash_install(&image)).as_ref() == Some(&install);
    if !real(0) {
        0
    } else if launcher(1) && argv_of(0).is_some_and(|argv| runs_a_line(&argv)) {
        if real(2) { 3 } else { 2 }
    } else {
        1
    }
}

/// How many programs from place `own` of a chain of `len`, right under Git Bash's own start (`own_start_len`, which ends
/// there), are that install's own, where the shell runs `root_image`: while a command runs, none of them says what the
/// person ran (#542). Read on Git for Windows: each command begins as a copy of the shell, which waits under it while a
/// subshell or a Windows program runs. A tool of `usr\bin` (`sleep`) leaves the shell's process tree within a moment of
/// its start, but stays for as long as it runs where the person has the shell `exec` it (`exec vim`): it goes unnamed
/// both ways, by the owner's ruling on Git Bash's own tools. A Windows program stays below that copy, and is named.
///
/// Git's own is a program in `usr\bin` that runs on Git's runtime (`on_git_runtime`): a native one a person put there
/// (`make`) is named, and so is one whose file can't be read. A process that ended before its file could be read
/// (`gone`), as the shell's copy often has, is passed over: what is past it is judged by itself. Nothing for any other
/// shell.
pub(crate) fn own_tools_len(
    root_image: &Path,
    own: usize,
    len: usize,
    image_of: impl Fn(usize) -> Option<PathBuf>,
    gone: impl Fn(usize) -> bool,
    on_git_runtime: impl Fn(&Path) -> bool,
) -> usize {
    let Some(install) = git_bash_install(root_image).filter(|_| own > 0) else {
        return 0;
    };
    let tools = format!(r"{install}\usr\bin\");
    (own..len)
        .take_while(|at| {
            let Some(image) = image_of(*at) else {
                return gone(*at);
            };
            let path = image.to_string_lossy().replace('/', "\\").to_lowercase();
            path.starts_with(&tools) && on_git_runtime(&image)
        })
        .count()
}

/// Whether `image` is the `wsl.exe` in Windows's own folder, not the one WSL installs.
fn windows_own_wsl(image: &Path) -> bool {
    let image = image.to_string_lossy().replace('/', "\\").to_lowercase();
    image.ends_with(r"\system32\wsl.exe")
}

/// Whether Git Bash's own start, whose words are `argv`, runs a `-c` line after only Git Bash's login and interactive
/// flags, as a launched harness's does (`shell::integrate_after`).
fn runs_a_line(argv: &[String]) -> bool {
    argv.iter().skip(1).position(|a| a == "-c").is_some_and(|at| {
        argv[1..=at]
            .iter()
            .all(|a| matches!(a.as_str(), "-l" | "--login" | "-i"))
    })
}

/// The install folder of Git Bash's launcher, `<install>\bin\bash.exe`, lowercased, or `None` for any other program.
fn git_bash_install(image: &Path) -> Option<String> {
    let image = image.to_string_lossy().replace('/', "\\").to_lowercase();
    image
        .strip_suffix(r"\bin\bash.exe")
        .filter(|install| !install.is_empty())
        .map(String::from)
}

/// Whether `child` is the shell Git Bash's launcher `root` starts: `usr\bin\bash.exe` of the same install, case aside.
fn starts_git_bash(root: &Path, child: &Path) -> bool {
    let child = child.to_string_lossy().replace('/', "\\").to_lowercase();
    git_bash_install(root).is_some_and(|install| child == format!(r"{install}\usr\bin\bash.exe"))
}

/// What of the input the window sent is typing (the owner's ruling 2 of 2026-12-12): all of it but the focus reports
/// (`ESC [ I`, `ESC [ O`) xterm.js sends whenever the window gains or loses focus, at its start. Empty when it is no
/// typing. A focus report sent after a key left open (#513) is no typing, so the key stays open, on the side of refusing.
fn typed_part(bytes: &[u8]) -> &[u8] {
    let mut rest = bytes;
    while let Some(after) = rest.strip_prefix(b"\x1b[I").or_else(|| rest.strip_prefix(b"\x1b[O")) {
        rest = after;
    }
    rest
}

fn names_of(chain: &[(u32, String)]) -> Vec<String> {
    chain.iter().map(|(_, name)| name.clone()).collect()
}

fn argv_of(chain: &[(u32, String)]) -> Option<Vec<String>> {
    let (pid, _) = chain.last()?;
    super::process_argv(*pid)
}

#[cfg(windows)]
fn taskkill(pid: u32) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
}

#[cfg(windows)]
fn kill_tree(pid: u32, _exited: Arc<AtomicBool>) {
    std::thread::spawn(move || taskkill(pid));
}

#[cfg(windows)]
pub(crate) fn force_kill_tree(pid: u32) {
    taskkill(pid);
}

#[cfg(unix)]
fn kill_tree(pid: u32, exited: Arc<AtomicBool>) {
    // portable-pty starts the child in its own session, so its pid is the process group id.
    unsafe {
        libc::killpg(pid as i32, libc::SIGHUP);
        // A stopped process acts on the hang-up only once it continues.
        libc::killpg(pid as i32, libc::SIGCONT);
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        // After the child exits its pid may be reused, so only escalate while it is still ours.
        if !exited.load(Ordering::SeqCst) {
            unsafe {
                libc::killpg(pid as i32, libc::SIGKILL);
            }
        }
    });
}

#[cfg(unix)]
pub(crate) fn force_kill_tree(pid: u32) {
    unsafe {
        libc::killpg(pid as i32, libc::SIGKILL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_spec(env: Vec<(String, String)>, env_remove: Vec<String>, env_strip: Option<fn(&str) -> bool>) -> SpawnSpec {
        SpawnSpec {
            argv: vec![],
            cwd: None,
            env,
            env_remove,
            env_strip,
            cols: 80,
            rows: 24,
            on_exit: None,
            on_mark: None,
            record: None,
            classify: None,
            initial_command: None,
            nonce: None,
            wslenv: vec![],
        }
    }

    /// The test process's variables are never changed, so the strip step is tried on names the process already has
    /// (`SystemRoot` or `HOME`) and on a prefix no inherited name has.
    #[test]
    fn child_env_applies_remove_strip_and_env_in_order() {
        fn strip(name: &str) -> bool {
            name.starts_with("ZZ_STRIP_") || name.eq_ignore_ascii_case("SystemRoot") || name == "HOME"
        }
        let inherited = |name: &str| std::env::vars_os().any(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case(name));
        let spec = env_spec(
            vec![
                ("PATH".into(), "/set-by-env".into()),
                ("ZZ_STRIP_AFTER".into(), "kept".into()),
            ],
            vec!["PATH".into()],
            Some(strip),
        );
        let env = child_env(&spec);
        let get = |name: &str| {
            env.iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        };
        // Removed, then set again by `env`.
        assert_eq!(get("PATH"), Some("/set-by-env"));
        // Stripped, though inherited.
        assert!(
            inherited("SystemRoot") || inherited("HOME"),
            "no inherited name to strip"
        );
        assert_eq!(get("SystemRoot"), None);
        assert_eq!(get("HOME"), None);
        // `env` comes after the strip, so a name the strip accepts still keeps the value `env` gives it.
        assert_eq!(get("ZZ_STRIP_AFTER"), Some("kept"));
        // Everything else is inherited as it is.
        assert!(env.len() > 3);
        // Without a remove or strip, an inherited name stays.
        let plain = child_env(&env_spec(vec![], vec![], None));
        assert!(plain.iter().any(|(k, _)| k.eq_ignore_ascii_case("PATH")));
    }

    /// The two names are given to the command itself, as an inherited name is: the test process's variables stay as
    /// they are.
    #[test]
    fn a_session_never_inherits_windows_terminals_marks() {
        let mut cmd = CommandBuilder::new("");
        cmd.env("WT_SESSION", "x");
        cmd.env("WT_PROFILE_ID", "y");
        cmd.env("MARSHELL_6Y_KEEP", "z");
        apply_env(&mut cmd, &env_spec(vec![], vec![], None));
        assert_eq!(cmd.get_env("WT_SESSION"), None);
        assert_eq!(cmd.get_env("WT_PROFILE_ID"), None);
        assert_eq!(cmd.get_env("MARSHELL_6Y_KEEP").and_then(|v| v.to_str()), Some("z"));
    }

    /// Review finding 3 of #434: a WSL tab's nonce reaches the distro only through `WSLENV`, and portable-pty lays the
    /// registry's `Environment` values over Marshell's own at each spawn. So the entry joins the value the child really
    /// gets: one the person set with `setx` after Marshell started (set on the command here, as portable-pty does), or
    /// the profile's own, which wins over both. The elevated helper gets the same (`child_env`).
    #[test]
    fn a_wsl_tabs_nonce_joins_the_wslenv_the_child_really_gets() {
        let wsl = |env: Vec<(String, String)>| {
            let mut spec = env_spec(env, vec![], None);
            spec.nonce = Some(SpawnNonce {
                value: "0123".into(),
                wslenv: Some("MARSHELL_NONCE/u".into()),
                input_file: None,
            });
            spec
        };
        let wslenv = |cmd: &CommandBuilder| cmd.get_env("WSLENV").and_then(|v| v.to_str()).map(str::to_string);
        let mut cmd = CommandBuilder::new("");
        cmd.env("WSLENV", "FROM_SETX/p:");
        apply_env(&mut cmd, &wsl(vec![]));
        assert_eq!(wslenv(&cmd).as_deref(), Some("FROM_SETX/p:MARSHELL_NONCE/u"));

        let mut cmd = CommandBuilder::new("");
        cmd.env("WSLENV", "FROM_SETX/p");
        apply_env(&mut cmd, &wsl(vec![("WSLENV".into(), "MINE/u".into())]));
        assert_eq!(wslenv(&cmd).as_deref(), Some("MINE/u:MARSHELL_NONCE/u"));

        let mut cmd = CommandBuilder::new("");
        cmd.env_remove("WSLENV");
        apply_env(&mut cmd, &wsl(vec![]));
        assert_eq!(wslenv(&cmd).as_deref(), Some("MARSHELL_NONCE/u"));

        let env = child_env(&wsl(vec![("WSLENV".into(), "MINE/u".into())]));
        let got = env
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("WSLENV"))
            .map(|(_, v)| v.as_str());
        assert_eq!(got, Some("MINE/u:MARSHELL_NONCE/u"));

        // A tab that isn't WSL keeps WSLENV as it is.
        let mut cmd = CommandBuilder::new("");
        cmd.env("WSLENV", "FROM_SETX/p");
        let mut spec = env_spec(vec![], vec![], None);
        spec.nonce = Some(SpawnNonce {
            value: "0123".into(),
            wslenv: None,
            input_file: None,
        });
        apply_env(&mut cmd, &spec);
        assert_eq!(wslenv(&cmd).as_deref(), Some("FROM_SETX/p"));
        assert!(!format!("{:?}", spec.nonce).contains("0123"));
    }

    /// #344: the elevated helper starts from an empty environment and gets exactly `child_env`'s, so an administrator WSL
    /// tab's distro is told of the variable there too, between the person's entries and the nonce's.
    #[test]
    fn a_wsl_tabs_variable_is_named_between_the_persons_entries_and_the_nonce() {
        let mut spec = env_spec(
            vec![
                ("WSLENV".into(), "MINE/u".into()),
                ("TERMINAL_BACKGROUND".into(), "#242424".into()),
            ],
            vec![],
            None,
        );
        spec.wslenv = vec!["TERMINAL_BACKGROUND".into()];
        spec.nonce = Some(SpawnNonce {
            value: "0123".into(),
            wslenv: Some("MARSHELL_NONCE/u".into()),
            input_file: None,
        });
        let env = child_env(&spec);
        let get = |name: &str| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
        assert_eq!(get("TERMINAL_BACKGROUND"), Some("#242424"));
        assert_eq!(get("WSLENV"), Some("MINE/u:TERMINAL_BACKGROUND/u:MARSHELL_NONCE/u"));
    }

    #[test]
    fn a_profile_can_still_set_windows_terminals_marks() {
        let mut cmd = CommandBuilder::new("");
        cmd.env("WT_SESSION", "inherited");
        apply_env(
            &mut cmd,
            &env_spec(vec![("WT_SESSION".into(), "mine".into())], vec![], None),
        );
        assert_eq!(cmd.get_env("WT_SESSION").and_then(|v| v.to_str()), Some("mine"));
    }

    #[test]
    fn the_recording_closes_when_the_output_ends() {
        // Run this test executable as the fake program, as the session integration tests do
        // for their child-process probes. Only the child receives this variable.
        const CHILD: &str = "MARSHELL_TEST_RECORDING_CHILD";
        if std::env::var_os(CHILD).is_some() {
            println!("last recording output");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t-end.cast");
        let spec = SpawnSpec {
            argv: vec![
                std::env::current_exe().unwrap().to_string_lossy().into_owned(),
                "--exact".into(),
                "pty::session::tests::the_recording_closes_when_the_output_ends".into(),
                "--nocapture".into(),
            ],
            cwd: Some(dir.path().to_path_buf()),
            env: vec![(CHILD.into(), "1".into())],
            env_remove: vec![],
            env_strip: None,
            cols: 80,
            rows: 24,
            on_exit: None,
            on_mark: None,
            record: Some((path.clone(), None)),
            classify: None,
            initial_command: None,
            nonce: None,
            wslenv: vec![],
        };
        let session = Session::spawn("t-end".into(), spec).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !session.output.lock().unwrap().reader_done && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let reader_done = session.output.lock().unwrap().reader_done;
        if !reader_done {
            session.force_kill();
        }
        assert!(reader_done, "the fake program's output did not end");
        let deadline = Instant::now() + Duration::from_secs(2);
        while session.open_recording().is_some() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(session.open_recording(), None);
        assert_eq!(session.recording_path(), Some(path.clone()));
        assert!(std::fs::read_to_string(path).unwrap().contains("last recording output"));
    }

    #[test]
    fn attach_returns_the_buffer_end_as_the_live_offset() {
        let dir = tempfile::tempdir().unwrap();
        let spec = SpawnSpec {
            argv: vec![
                std::env::current_exe().unwrap().to_string_lossy().into_owned(),
                "--exact".into(),
                "pty::session::tests::attach_returns_the_buffer_end_as_the_live_offset".into(),
                "--nocapture".into(),
            ],
            cwd: Some(dir.path().to_path_buf()),
            env: vec![("MARSHELL_TEST_LIVE_CHILD".into(), "1".into())],
            env_remove: vec![],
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
        };
        if std::env::var_os("MARSHELL_TEST_LIVE_CHILD").is_some() {
            // The child: output, then a query cut short, which the filter holds as its carry.
            print!("some output\x1b[6");
            std::io::Write::flush(&mut std::io::stdout()).unwrap();
            return;
        }
        let session = Session::spawn("t-live".into(), spec).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !session.output.lock().unwrap().reader_done && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let before = session.counters().0;
        assert!(before > 0, "the child printed nothing");
        let (_generation, live_from) = session.attach();
        assert_eq!(live_from, session.counters().0);
        assert!(live_from >= before);
    }

    /// A session over no pty, so a test can hand `ingest` chunks of its own choosing.
    fn bare(path: &std::path::Path, classify: Option<Classifier>, initial: Option<&str>) -> Session {
        bare_with(path, classify, initial, None)
    }

    /// `bare`, for a tab whose shell attests its marks with `nonce`.
    fn bare_with(
        path: &std::path::Path,
        classify: Option<Classifier>,
        initial: Option<&str>,
        nonce: Option<&str>,
    ) -> Session {
        let header = CastHeader {
            cols: 80,
            rows: 24,
            started_unix: 0,
            shell: None,
        };
        Session {
            id: "t-bare".into(),
            command: Mutex::new(CommandTrack::starting(classify.as_ref(), initial)),
            cwd: Mutex::new(None),
            output: Mutex::new(Output {
                buf: OutputBuffer::new(SCROLLBACK_BYTES),
                screen: vt100::Parser::new(24, 80, 0),
                dsr: DsrFilter::default(),
                marks: Osc133Scanner::with_nonce(nonce.map(str::to_string)),
                attached: false,
                generation: 0,
                acked: 0,
                exit: None,
                reader_done: false,
                startup_dsr_answered: true,
            }),
            space: Condvar::new(),
            notify: tokio::sync::Notify::new(),
            input: mpsc::channel().0,
            held: Mutex::new(None),
            typed_since_prompt: AtomicBool::new(false),
            typed_tail: Mutex::new(Typing::default()),
            typing: Mutex::new(()),
            fault: Mutex::new(None),
            answers: Mutex::new(None),
            answered: Condvar::new(),
            late_accept: Mutex::new(None),
            input_file: None,
            control: Mutex::new(None),
            pid: None,
            elevated: false,
            wsl: false,
            exited: Arc::new(AtomicBool::new(false)),
            exit_callback: Mutex::new(None),
            mark_callback: None,
            recorder: Some(Recorder::start(path.to_path_buf(), header).unwrap()),
            classify,
            rec: Mutex::new(RecState::default()),
            frozen: Mutex::new(None),
        }
    }

    fn gh_classifier() -> Classifier {
        Arc::new(crate::watch::watch_for)
    }

    /// The recording's output text and marker labels, once the writer has closed the file.
    fn cast_of(s: &Session) -> (String, Vec<String>) {
        let rec = s.recorder.as_ref().unwrap();
        rec.close();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !rec.is_closed() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(rec.is_closed(), "the recording did not close");
        let text = std::fs::read_to_string(rec.path()).unwrap();
        let (mut output, mut markers) = (String::new(), Vec::new());
        for line in text.lines().skip(1) {
            let v: serde_json::Value = serde_json::from_str(line).unwrap();
            match v[1].as_str() {
                Some("o") => output.push_str(v[2].as_str().unwrap()),
                Some("m") => markers.push(v[2].as_str().unwrap().to_owned()),
                _ => {}
            }
        }
        (output, markers)
    }

    /// #434: in a tab with a nonce, only the shell's own attested marks move what it is doing and where it is. A remote
    /// shell's plain prompt marks, a directory report and a mark with another nonce leave it running where it was.
    #[test]
    fn a_nonce_tab_follows_only_its_shells_attested_marks() {
        const NONCE: &str = "0123456789abcdef0123456789abcdef";
        let dir = tempfile::tempdir().unwrap();
        let s = bare_with(&dir.path().join("n.cast"), None, None, Some(NONCE));
        assert_eq!(s.shell_state(), None);
        assert!(!s.command_running());
        s.ingest(format!("\x1b]633;C;{NONCE}\x1b\\").as_bytes());
        assert!(s.ever_executed());
        assert!(s.command_running());
        assert_eq!(s.shell_state(), Some(ShellState::Run));
        s.ingest(
            b"\x1b]133;D;0\x1b\\\x1b]133;A\x1b\\\x1b]7;file://localhost/home/gee\x07\x1b]9;9;C:\\gee\x07\
              \x1b]633;A;deadbeef\x1b\\remote$ ",
        );
        assert!(s.command_running());
        assert_eq!(s.shell_state(), Some(ShellState::Run));
        assert_eq!(s.current_cwd(), None);
        // The D alone ends nothing; the A after it does.
        s.ingest(format!("\x1b]633;D;0;{NONCE}\x1b\\\x1b]633;P;Cwd=/C:/work;{NONCE}\x1b\\").as_bytes());
        assert!(s.command_running());
        assert_eq!(s.current_cwd(), Some(std::path::PathBuf::from("C:/work")));
        s.ingest(format!("\x1b]633;A;{NONCE}\x1b\\").as_bytes());
        assert!(!s.command_running());
        assert_eq!(s.shell_state(), Some(ShellState::Prompt));
        // A tab without one has no attested state.
        let plain = bare(&dir.path().join("p.cast"), None, None);
        assert_eq!(plain.shell_state(), None);
    }

    const NONCE: &str = "0123456789abcdef0123456789abcdef";

    /// A shell's attested mark: `ESC ] 633 ; <body> ; <nonce> ST`.
    fn attested(body: &str) -> String {
        format!("\x1b]633;{body};{NONCE}\x1b\\")
    }

    /// An attested prompt that offers the input keys, the shell's last answer numbered `seq`.
    fn offering(seq: u64) -> String {
        format!(
            "{}{}{}{}$ ",
            attested("D;0"),
            attested("P;MarshellInput=1"),
            attested(&format!("P;MarshellInputSeq={seq}")),
            attested("A")
        )
    }

    /// How the stand-in shell (`Shell`) answers one key, given the seq of its answer.
    #[derive(Clone)]
    enum Answer {
        /// The real handler's answer for the step.
        Usual,
        /// This state instead.
        State(&'static str),
        /// Its answer carries this seq.
        Seq(u64),
        /// No answer.
        Silent,
        /// An attested C, D and A before its answer.
        RanFirst,
        /// The prompt drawn again inside the same line editor (`InvokePrompt`) before its answer, in this state: an
        /// attested D with no code and an offering A, with no C.
        RedrawFirst(&'static str),
        /// The prompt drawn again as `RedrawFirst` draws it, and no answer.
        RedrawSilent,
        /// The insert's usual answer, with the one-shot file read but left where it is: a shell whose `rm` failed.
        KeepsFile,
    }

    /// A bare session over a test thread that plays the shell's line editor: it reads the keys Marshell writes, logs
    /// every write, and answers each input key as `answers` says, attested, through `ingest`, as the shell's output.
    /// The insert key's answer reads and deletes the one-shot file first, and logs its text.
    struct Shell {
        session: Arc<Session>,
        log: Arc<Mutex<Vec<Vec<u8>>>>,
        _dir: tempfile::TempDir,
    }

    impl Shell {
        fn start(offer: Option<u64>, answers: Vec<(&'static [u8], Answer)>) -> Shell {
            Shell::start_after(|_| {}, offer, answers)
        }

        /// `start`, with `before` run on the session ahead of the shell's first prompt: what a launched harness does
        /// before the shell it leaves draws one.
        fn start_after(
            before: impl FnOnce(&Session),
            offer: Option<u64>,
            answers: Vec<(&'static [u8], Answer)>,
        ) -> Shell {
            let dir = tempfile::tempdir().unwrap();
            let mut s = bare_with(&dir.path().join("n.cast"), None, None, Some(NONCE));
            s.input_file = Some(dir.path().join("run").join("input-t"));
            let (tx, rx) = mpsc::channel::<Vec<u8>>();
            s.input = tx;
            let session = Arc::new(s);
            before(&session);
            match offer {
                Some(seq) => session.ingest(offering(seq).as_bytes()),
                None => session.ingest(format!("{}{}$ ", attested("D;0"), attested("A")).as_bytes()),
            };
            let log = Arc::new(Mutex::new(Vec::new()));
            let (shell, written) = (session.clone(), log.clone());
            let file = session.input_file.clone().unwrap();
            std::thread::spawn(move || {
                let mut seq = offer.unwrap_or(0);
                for bytes in rx {
                    written.lock().unwrap().push(bytes.clone());
                    let Some((_, how)) = answers.iter().find(|(key, _)| **key == bytes[..]) else {
                        continue;
                    };
                    seq += 1;
                    let usual = match &bytes[..] {
                        input::KEY_QUERY => "ready",
                        input::KEY_INSERT => {
                            if let Ok(text) = std::fs::read_to_string(&file) {
                                if !matches!(how, Answer::KeepsFile) {
                                    let _ = std::fs::remove_file(&file);
                                }
                                written.lock().unwrap().push(format!("file:{text}").into_bytes());
                            }
                            "inserted"
                        }
                        input::KEY_ACCEPT => "accepted",
                        _ => "aborted",
                    };
                    let reply = |seq: u64, state: &str| {
                        shell.ingest(attested(&format!("Q;{seq};{state}")).as_bytes());
                    };
                    let redraw = |seq: u64| {
                        shell.ingest(
                            format!(
                                "{}{}{}{}",
                                attested("D;"),
                                attested("P;MarshellInput=1"),
                                attested(&format!("P;MarshellInputSeq={}", seq - 1)),
                                attested("A")
                            )
                            .as_bytes(),
                        );
                    };
                    match how {
                        Answer::Usual | Answer::KeepsFile => reply(seq, usual),
                        Answer::State(state) => reply(seq, state),
                        Answer::Seq(other) => reply(*other, usual),
                        Answer::Silent => {}
                        Answer::RanFirst => {
                            shell.ingest(format!("{}{}{}", attested("C"), attested("D;0"), attested("A")).as_bytes());
                            reply(seq, usual)
                        }
                        Answer::RedrawFirst(state) => {
                            redraw(seq);
                            reply(seq, state)
                        }
                        Answer::RedrawSilent => redraw(seq),
                    }
                }
            });
            Shell {
                session,
                log,
                _dir: dir,
            }
        }

        /// Every key and write the shell got, in order, once `n` came.
        fn log(&self, n: usize) -> Vec<Vec<u8>> {
            let deadline = Instant::now() + Duration::from_secs(5);
            while self.log.lock().unwrap().len() < n && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            self.log.lock().unwrap().clone()
        }

        fn write(&self, line: &str) -> Result<(), InputRefusal> {
            self.session
                .type_at_prompt(|_: &PromptReading| Ok(()), |r| r, line, Duration::from_secs(1))
        }

        fn file_left(&self) -> bool {
            self.session.input_file.as_ref().unwrap().exists()
        }
    }

    fn usual() -> Vec<(&'static [u8], Answer)> {
        [input::KEY_QUERY, input::KEY_INSERT, input::KEY_ACCEPT, input::KEY_ABORT]
            .map(|key| (key, Answer::Usual))
            .to_vec()
    }

    fn with(key: &'static [u8], how: Answer) -> Vec<(&'static [u8], Answer)> {
        let mut answers = usual();
        answers.iter_mut().find(|(k, _)| *k == key).unwrap().1 = how;
        answers
    }

    /// #450: the shell says its line is ready, inserts Marshell's line from the one-shot file (the seq its answer will
    /// carry, then the line), and runs it on Marshell's accept key: query, insert, accept, each answered in turn.
    #[test]
    fn a_ready_shell_gets_the_query_then_the_insert_then_the_accept() {
        let sh = Shell::start(Some(4), usual());
        assert_eq!(sh.write("cd 'C:\\x'"), Ok(()));
        let keys = [
            input::KEY_QUERY.to_vec(),
            input::KEY_INSERT.to_vec(),
            b"file:6\ncd 'C:\\x'".to_vec(),
            input::KEY_ACCEPT.to_vec(),
        ];
        assert_eq!(sh.log(4), keys);
        assert!(!sh.file_left());
    }

    /// The owner's ruling 2 of 2026-12-12: anything the person typed into the tab since the shell's last attested prompt
    /// refuses before any key goes (a lone Esc, Ctrl+V, an open Ctrl+R search: what no shell can report), until the
    /// shell's next attested A. Focus reports, and replies to a query the shell or ConPTY sent, are not typing; a reply
    /// that reads the same as a modified F3 key is. A plain `133;A` anyone can print clears nothing. (A key left
    /// half-typed stays past the attested A too, #513: `a_half_typed_key_keeps_the_tab_typed_in_past_its_prompt_until_ctrl_c`.)
    #[test]
    fn a_tab_typed_in_since_its_prompt_is_refused_until_its_next_prompt() {
        for typed in [&b"a"[..], b"\x1bx", b"\x1b[1;2R", b"\x1b[I\x1b[O x"] {
            let sh = Shell::start(Some(4), usual());
            sh.session.write_input(typed.to_vec());
            assert_eq!(sh.write("cd x"), Err(InputRefusal::TypedSince), "{typed:?}");
            sh.session.ingest(b"\x1b]133;A\x1b\\$ ");
            assert_eq!(sh.write("cd x"), Err(InputRefusal::TypedSince), "{typed:?}");
            assert!(keys_sent(&sh, 0).iter().all(|k| k.as_slice() == typed), "no key went");
            sh.session.ingest(offering(4).as_bytes());
            assert_eq!(sh.write("cd x"), Ok(()), "{typed:?}");
        }
        let sh = Shell::start(Some(4), usual());
        for reply in [&b"\x1b[I"[..], b"\x1b[O", DSR_REPLY, b"\x1b[12;40R", b"\x1b[?1;2c"] {
            sh.session.write_input(reply.to_vec());
        }
        assert_eq!(sh.write("cd x"), Ok(()));
    }

    /// #513: a key left half-typed (a lone Esc, Ctrl+V, a CSI or SS3 with no final byte) waits in the shell's editor past
    /// its next prompt, and would take Marshell's query key into the person's line. So the tab stays typed in across that
    /// attested A, whether the key came in one write or split over two, until Ctrl+C, after which the next attested A
    /// clears it.
    #[test]
    fn a_half_typed_key_keeps_the_tab_typed_in_past_its_prompt_until_ctrl_c() {
        for typed in [
            &[&b"\x1b"[..]][..],
            &[b"\x16"],
            &[b"\x1b["],
            &[b"\x1b[1;5"],
            &[b"\x1bO"],
            &[b"a\x1b"],
            &[b"\x1b[A", b"\x1b"],
            &[b"\x1b[", b"1;"],
        ] {
            let sh = Shell::start(Some(4), usual());
            for bytes in typed {
                sh.session.write_input(bytes.to_vec());
            }
            sh.session.ingest(offering(4).as_bytes());
            assert_eq!(sh.write("cd x"), Err(InputRefusal::TypedSince), "{typed:?}");
            sh.session.write_input(b"\x03".to_vec());
            assert_eq!(
                sh.write("cd x"),
                Err(InputRefusal::TypedSince),
                "{typed:?}: Ctrl+C is typing too"
            );
            sh.session.ingest(offering(4).as_bytes());
            assert_eq!(sh.write("cd x"), Ok(()), "{typed:?}");
        }
    }

    /// #513: a complete key typed before the prompt, in one write or split over two, is cleared by the attested A as
    /// before; the shell's own answer judges what it left on the line.
    #[test]
    fn a_complete_key_typed_before_the_prompt_is_cleared_by_it() {
        for typed in [
            &[&b"\x1b[A"[..]][..],
            &[b"\x1b", b"[A"],
            &[b"\x1b[", b"1;5C"],
            &[b"\x1bOP"],
            &[b"\x1bx"],
            &[b"\x16", b"\x1b"],
            &[b"\x1b[200~text\x1b[201~"],
            &[b"\x1b[1;\x03"],
        ] {
            let sh = Shell::start(Some(4), usual());
            for bytes in typed {
                sh.session.write_input(bytes.to_vec());
            }
            sh.session.ingest(offering(4).as_bytes());
            assert_eq!(sh.write("cd x"), Ok(()), "{typed:?}");
        }
    }

    /// #516, the owner's ruling of 2026-12-12 (question 14): what the person types while a supported or recognised harness
    /// the watcher names runs in front (an Esc to interrupt it, a line for it) is that harness's to read. It leaves nothing
    /// typed and no key open at the prompt of the shell it returns to, so Marshell's line goes in there without Ctrl+C.
    /// The harness leaves the front at the first mark that moves the epoch on, and a key from then on is the shell's: in
    /// the same critical section as that mark, so one that comes as the harness leaves counts.
    #[test]
    fn keys_a_harness_the_watcher_names_reads_leave_its_shells_next_prompt_untyped() {
        for typed in [
            &[&b"\x1b"[..]][..],
            &[b"\x16"],
            &[b"\x1b[1;5"],
            &[b"x", b"\x1b"],
            &[b"hello\r"],
        ] {
            let sh = Shell::start(Some(4), usual());
            sh.session.ingest(attested("C").as_bytes());
            sh.session.set_harness_in_front(sh.session.command_epoch(), true);
            for bytes in typed {
                sh.session.write_input(bytes.to_vec());
            }
            sh.session.ingest(offering(4).as_bytes());
            assert_eq!(sh.write("cd x"), Ok(()), "{typed:?}");
        }
        // Each of these leaves the Esc the shell's, open past its prompt: a C for the next command (the harness has left
        // the front), a reading taken before a mark moved the epoch on (it read a command that has ended), and a reading
        // at the same epoch that names no harness (`claude; sleep 30` on one line, now in `sleep`).
        type Step = fn(&Session, u64);
        let cases: [(&str, Step); 3] = [
            ("a C since", |s, _| {
                s.ingest(attested("C").as_bytes());
            }),
            ("stale", |s, at| {
                s.ingest(attested("C").as_bytes());
                s.set_harness_in_front(at, true);
            }),
            ("none named", |s, _| {
                let now = s.command_epoch();
                s.set_harness_in_front(now, false);
            }),
        ];
        for (what, step) in cases {
            let sh = Shell::start(Some(4), usual());
            let before = sh.session.command_epoch();
            sh.session.ingest(attested("C").as_bytes());
            sh.session.set_harness_in_front(sh.session.command_epoch(), true);
            step(&sh.session, before);
            sh.session.write_input(b"\x1b".to_vec());
            sh.session.ingest(offering(4).as_bytes());
            assert_eq!(sh.write("cd x"), Err(InputRefusal::TypedSince), "{what}");
        }
    }

    /// #516, review finding 3: at the shell's attested prompt the person types at the shell itself, whatever the watcher
    /// reads there: a harness the shell started as its own child (`claude &`, `Start-Process -NoNewWindow`) runs beside
    /// the prompt, never in front of it. So a reading that names one there puts nothing in front, and a key typed at
    /// that prompt still refuses.
    #[test]
    fn a_harness_read_while_the_shell_is_at_its_attested_prompt_puts_nothing_in_front() {
        for typed in [&b"a"[..], b"\x1b"] {
            let sh = Shell::start(Some(4), usual());
            sh.session.set_harness_in_front(sh.session.command_epoch(), true);
            sh.session.write_input(typed.to_vec());
            assert_eq!(sh.write("cd x"), Err(InputRefusal::TypedSince), "{typed:?}");
        }
    }

    /// #516: the same for the supported or recognised harness the tab was launched as, until its launch line's end mark,
    /// which comes before the first prompt of the shell it leaves. Any end mark ends it, one the harness printed too: that
    /// only makes keys count sooner. A key after the end mark is the shell's, and a launch whose end mark came before it
    /// was marked launched (a harness that exits at once) is never put in front.
    #[test]
    fn keys_a_launched_harness_reads_leave_the_prompt_of_the_shell_it_leaves_untyped() {
        const END: &[u8] = b"\x1b]633;P;MarshellEnd=0f3a\x07";
        let sh = Shell::start_after(
            |s| {
                s.set_launched_harness();
                s.write_input(b"\x1b".to_vec());
                s.ingest(END);
            },
            Some(4),
            usual(),
        );
        assert_eq!(sh.write("cd x"), Ok(()));
        type Step = fn(&Session);
        let cases: [(&str, Step); 2] = [
            ("after the end mark", |s| {
                s.set_launched_harness();
                s.ingest(END);
                s.write_input(b"\x1b".to_vec());
            }),
            ("ended before it was marked", |s| {
                s.ingest(END);
                s.set_launched_harness();
                s.write_input(b"\x1b".to_vec());
            }),
        ];
        for (what, step) in cases {
            let sh = Shell::start_after(step, Some(4), usual());
            assert_eq!(sh.write("cd x"), Err(InputRefusal::TypedSince), "{what}");
        }
    }

    /// Review Minor 4 of stage 2: Marshell removes the one-shot file once the shell answered `inserted` too, not only
    /// through the shell's own `rm`, so a shell whose `rm` failed leaves no line behind.
    #[test]
    fn an_inserted_line_leaves_no_file_even_where_the_shell_kept_it() {
        let sh = Shell::start(Some(4), with(input::KEY_INSERT, Answer::KeepsFile));
        assert_eq!(sh.write("cd x"), Ok(()));
        assert_eq!(keys_sent(&sh, 3).last().unwrap().as_slice(), input::KEY_ACCEPT);
        assert!(!sh.file_left());
    }

    /// The person's keys typed while the write runs wait, and go after it in order: nothing of theirs lands between
    /// Marshell's keys. A reply to the shell's own query goes at once.
    #[test]
    fn the_persons_input_is_held_for_the_whole_write_then_written_in_order() {
        let sh = Shell::start(Some(4), with(input::KEY_QUERY, Answer::Silent));
        let session = sh.session.clone();
        let writer = std::thread::spawn(move || {
            session.type_at_prompt(|_: &PromptReading| Ok(()), |r| r, "cd x", Duration::from_millis(800))
        });
        assert_eq!(sh.log(1), [input::KEY_QUERY.to_vec()]);
        sh.session.write_input(b"a".to_vec());
        sh.session.write_input(b"\x1b[1;1R".to_vec());
        // Review Minor 5: Shift+F3 as xterm.js sends it, which reads as a cursor report at row 1: a key, held in order.
        sh.session.write_input(b"\x1b[1;2R".to_vec());
        sh.session.write_input(b"b\r".to_vec());
        // The shell answers the query once the person has typed: their keys still wait.
        sh.session.ingest(attested("Q;5;ready").as_bytes());
        assert_eq!(writer.join().unwrap(), Ok(()));
        let log = sh.log(8);
        assert_eq!(log[0], input::KEY_QUERY.to_vec());
        assert_eq!(log[1], b"\x1b[1;1R".to_vec(), "a reply goes at once");
        let rest: Vec<&[u8]> = log[2..]
            .iter()
            .map(Vec::as_slice)
            .filter(|w| !w.starts_with(b"file:"))
            .collect();
        assert_eq!(
            rest,
            [input::KEY_INSERT, input::KEY_ACCEPT, b"a", b"\x1b[1;2R", b"b\r"],
            "{log:?}"
        );
        // Not held any more.
        sh.session.write_input(b"c".to_vec());
        assert_eq!(sh.log(log.len() + 1).last().unwrap(), b"c");
    }

    /// #443, review round 2, Important: a write that panics once its keys went (here just after the accept key) says
    /// the line may have run, never leaves the tab's lock poisoned or the person's keys held, and spends the prompt's
    /// offer as a line that ran does, so a second write at that prompt doesn't join it. The next prompt takes a line.
    #[test]
    fn a_write_that_panics_after_its_keys_went_may_have_run_and_leaves_the_tab_working() {
        let sh = Shell::start(Some(4), with(input::KEY_ACCEPT, Answer::Silent));
        sh.session.fail_typing_for_tests(input::TypingFault::AfterAccept);
        let session = sh.session.clone();
        let writer = std::thread::spawn(move || {
            session.type_at_prompt(|_: &PromptReading| Ok(()), |r| r, "cd x", Duration::from_secs(1))
        });
        // A key the person types while the write runs waits for it.
        assert_eq!(sh.log(1)[0], input::KEY_QUERY.to_vec());
        sh.session.write_input(b"a".to_vec());
        assert_eq!(writer.join().unwrap(), Err(InputRefusal::Interrupted));
        let keys = keys_sent(&sh, 3);
        assert_eq!(keys.last().unwrap().as_slice(), input::KEY_ACCEPT, "no abort: {keys:?}");
        assert!(!sh.file_left());
        // The held key went after Marshell's, and the person's next key goes at once.
        let sent = sh.log(0);
        assert_eq!(sent.last().unwrap(), b"a", "{sent:?}");
        sh.session.write_input(b"b".to_vec());
        assert_eq!(sh.log(sent.len() + 1).last().unwrap(), b"b");
        assert_eq!(sh.write("cd y"), Err(InputRefusal::Spent(Spent::Used)));
        sh.session.ingest(offering(9).as_bytes());
        assert!(
            !matches!(sh.write("cd y"), Err(InputRefusal::Spent(_))),
            "a new prompt offers again"
        );
    }

    /// #443, review round 2, Important: a write that panics before any key went sends none, and the tab recovers: the
    /// one-write lock it held isn't left poisoned, so the next write runs, and the person's keys were never held.
    #[test]
    fn a_write_that_panics_before_any_key_sends_none_and_the_next_write_runs() {
        let sh = Shell::start(Some(4), usual());
        sh.session.fail_typing_for_tests(input::TypingFault::BeforeKeys);
        let session = sh.session.clone();
        let panicked = std::thread::spawn(move || {
            session.type_at_prompt(|_: &PromptReading| Ok(()), |r| r, "cd x", Duration::from_secs(1))
        })
        .join();
        assert!(
            panicked.is_err(),
            "the panic reaches the caller, which says nothing was typed"
        );
        std::thread::sleep(Duration::from_millis(100));
        assert!(sh.log(0).is_empty(), "no key went: {:?}", sh.log(0));
        assert_eq!(sh.write("cd x"), Ok(()));
    }

    /// The tree is read for the shell's own start once, at its first attested mark: a later reading can't pin a
    /// child the shell started since.
    #[test]
    fn the_shells_own_start_is_pinned_from_the_first_reading_alone() {
        let dir = tempfile::tempdir().unwrap();
        let s = bare_with(&dir.path().join("o.cast"), None, None, Some(NONCE));
        let first = OwnStart {
            pid: 8,
            started: SystemTime::UNIX_EPOCH,
            leftover: None,
        };
        s.pin_own_start_with(|| None);
        s.pin_own_start_with(|| Some(first));
        assert_eq!(
            s.command.lock().unwrap().own_start,
            None,
            "nothing read at first, nothing later"
        );
        let s = bare_with(&dir.path().join("p.cast"), None, None, Some(NONCE));
        s.pin_own_start_with(|| Some(first));
        s.pin_own_start_with(|| panic!("read again"));
        assert_eq!(s.command.lock().unwrap().own_start, Some(first));
    }

    /// #450, review Minor 1 of the stage 1 fix round: only Git Bash's launcher has an own start, its `bin\bash.exe`
    /// starting `usr\bin\bash.exe` of the same install. A pwsh whose profile started a pwsh of another install, or a
    /// bash that started another install's bash, pins nothing, so that child refuses a write for as long as it runs
    /// (the owner's ruling 16).
    #[test]
    fn only_git_bashs_launcher_pins_its_own_start() {
        const ROOT: u32 = 1;
        let tree = |root_exe: &str, child_exe: &str| ShellTree {
            root_exe: root_exe.into(),
            root_started: None,
            processes: vec![TreeProcess {
                pid: 8,
                parent: ROOT,
                exe: child_exe.into(),
                started: Some(SystemTime::UNIX_EPOCH),
            }],
            others_on_console: Some(0),
        };
        let pin = |root: &str, child: &str| {
            let (root, child) = (PathBuf::from(root), PathBuf::from(child));
            let image = |pid| (pid == 8).then(|| child.clone());
            let names = tree(
                &root.file_name().unwrap().to_string_lossy(),
                &child.file_name().unwrap().to_string_lossy(),
            );
            own_start_in(ROOT, &root, &names, image, |_| None)
        };
        let own = Some(OwnStart {
            pid: 8,
            started: SystemTime::UNIX_EPOCH,
            leftover: None,
        });
        assert_eq!(
            pin(
                r"C:\Program Files\Git\bin\bash.exe",
                r"C:\Program Files\Git\usr\bin\bash.exe"
            ),
            own
        );
        assert_eq!(
            pin(r"D:\tools\git\BIN\Bash.EXE", r"d:\Tools\Git\usr\bin\bash.exe"),
            own,
            "case is no difference"
        );
        for (root, child) in [
            (
                r"C:\Program Files\PowerShell\7\pwsh.exe",
                r"C:\Program Files\WindowsApps\Microsoft.PowerShell_7.5.0.0_x64__8wekyb3d8bbwe\pwsh.exe",
            ),
            (
                r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
                r"C:\Windows\SysWOW64\WindowsPowerShell\v1.0\powershell.exe",
            ),
            (r"C:\msys64\usr\bin\bash.exe", r"C:\Program Files\Git\bin\bash.exe"),
            (r"C:\Program Files\Git\bin\bash.exe", r"D:\other\Git\usr\bin\bash.exe"),
            (
                r"C:\Program Files\Git\bin\bash.exe",
                r"C:\Program Files\Git\bin\bash.exe",
            ),
        ] {
            assert_eq!(pin(root, child), None, "{root} -> {child}");
        }
    }

    /// The owner's ruling 1 of 2026-12-11: the Git Bash a launched harness leaves is the launcher `bin\bash.exe`, then
    /// `usr\bin\bash.exe -c …` (the own start), then `bin\bash.exe --init-file … -i`, then `usr\bin\bash.exe --init-file
    /// … -i` at the prompt, Cygwin's exec leaving each one waiting under the next. That exact chain is pinned below the
    /// own start, only where every step's image is of the launcher's install and each step has exactly one child. The
    /// own start's `-c` tells it from a plain tab where something started a Git Bash of its own before the first prompt.
    #[test]
    fn git_bashs_leftover_chain_after_a_launch_is_pinned_only_as_ruled() {
        const GIT: &str = r"C:\Program Files\Git";
        let (bin, usr) = (format!(r"{GIT}\bin\bash.exe"), format!(r"{GIT}\usr\bin\bash.exe"));
        let at = |s: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(s);
        let leftover = |own: Vec<&str>| {
            let own: Vec<String> = own.into_iter().map(String::from).collect();
            vec![
                (8, 1, usr.clone(), Some(own)),
                (
                    9,
                    8,
                    bin.clone(),
                    Some(vec![
                        bin.clone(),
                        "--init-file".into(),
                        "/c/m/marshell.bash".into(),
                        "-i".into(),
                    ]),
                ),
                (
                    10,
                    9,
                    usr.clone(),
                    Some(vec![
                        usr.clone(),
                        "--init-file".into(),
                        "/c/m/marshell.bash".into(),
                        "-i".into(),
                    ]),
                ),
            ]
        };
        type Row = (u32, u32, String, Option<Vec<String>>);
        let pin = |rows: &[Row]| {
            let tree = ShellTree {
                root_exe: "bash.exe".into(),
                root_started: None,
                processes: rows
                    .iter()
                    .map(|(pid, parent, image, _)| TreeProcess {
                        pid: *pid,
                        parent: *parent,
                        exe: Path::new(image).file_name().unwrap().to_string_lossy().into_owned(),
                        started: Some(at(u64::from(*pid))),
                    })
                    .collect(),
                others_on_console: Some(0),
            };
            let row = |pid: u32| rows.iter().find(|r| r.0 == pid);
            own_start_in(
                1,
                Path::new(&bin),
                &tree,
                |pid| row(pid).map(|r| PathBuf::from(&r.2)),
                |pid| row(pid).and_then(|r| r.3.clone()),
            )
        };
        let launched = leftover(vec![&usr, "-l", "-c", "claude; exec bash"]);
        assert_eq!(
            pin(&launched),
            Some(OwnStart {
                pid: 8,
                started: at(8),
                leftover: Some([(9, at(9)), (10, at(10))]),
            })
        );
        let own_alone = Some(OwnStart {
            pid: 8,
            started: at(8),
            leftover: None,
        });
        // A plain tab: its own start alone, at its prompt.
        assert_eq!(pin(&launched[..1]), own_alone);
        let mut cases: Vec<(&str, Vec<Row>)> = Vec::new();
        cases.push((
            "a plain tab's own start, which something gave a Git Bash of its own",
            leftover(vec![&usr, "--init-file", "/c/m/marshell.bash", "-i"]),
        ));
        let mut other = launched.clone();
        other[1].2 = r"D:\other\Git\bin\bash.exe".into();
        cases.push(("the third step of another install", other));
        let mut other = launched.clone();
        other[2].2 = r"D:\other\Git\usr\bin\bash.exe".into();
        cases.push(("the fourth step of another install", other));
        let mut swapped = launched.clone();
        swapped[1].2 = usr.clone();
        cases.push(("the third step's usr\\bin bash", swapped));
        let mut two = launched.clone();
        two.push((11, 8, usr.clone(), Some(vec![usr.clone()])));
        cases.push(("the own start with two children", two));
        let mut two = launched.clone();
        two.push((11, 9, usr.clone(), Some(vec![usr.clone()])));
        cases.push(("the third step with two children", two));
        let mut args = launched.clone();
        args[1].3 = Some(vec![bin.clone()]);
        cases.push(("the third step with no --init-file", args));
        let mut args = launched.clone();
        args[2].3 = Some(vec![usr.clone(), "--init-file".into(), "x".into(), "-c".into()]);
        cases.push(("the fourth step not interactive", args));
        let mut unread = launched.clone();
        unread[0].3 = None;
        cases.push(("the own start's argv unread", unread));
        let mut unread = launched.clone();
        unread[2].3 = None;
        cases.push(("the fourth step's argv unread", unread));
        cases.push(("the chain cut short", launched[..2].to_vec()));
        for (what, rows) in cases {
            assert_eq!(pin(&rows), own_alone, "{what}");
        }
    }

    /// A tab started while "Allow Marshell to Input" was off got no one-shot file: no key goes, and the refusal names the
    /// start, even where a shell offers anyway.
    #[test]
    fn a_shell_started_without_the_file_gets_no_key() {
        let sh = Shell::start(Some(4), usual());
        let mut s = bare_with(&sh._dir.path().join("m.cast"), None, None, Some(NONCE));
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        s.input = tx;
        s.ingest(offering(4).as_bytes());
        let refused = s.type_at_prompt(|_: &PromptReading| Ok(()), |r| r, "cd x", Duration::from_millis(200));
        assert_eq!(refused, Err(InputRefusal::NoFile));
        assert!(rx.try_recv().is_err(), "no key went");
    }

    /// Without the offer on the shell's latest attested prompt, Marshell sends no key at all: an unbound key would leave
    /// junk on the line (`~` in readline). Nor before the shell attests, nor while it runs a command.
    #[test]
    fn a_prompt_without_the_offer_gets_no_key() {
        let sh = Shell::start(None, usual());
        assert_eq!(sh.write("cd x"), Err(InputRefusal::NotOffered(None)));
        sh.session.ingest(attested("C").as_bytes());
        assert_eq!(sh.write("cd x"), Err(InputRefusal::NotOffered(None)));
        sh.session.ingest(
            format!(
                "{}{}{}",
                attested("P;MarshellInput=0"),
                attested("P;MarshellInputWhy=no-psreadline"),
                attested("A")
            )
            .as_bytes(),
        );
        assert_eq!(
            sh.write("cd x"),
            Err(InputRefusal::NotOffered(Some("no-psreadline".into())))
        );
        // An offer with another nonce, or none, is nobody's.
        sh.session.ingest(
            b"\x1b]633;P;MarshellInput=1;deadbeef\x1b\\\x1b]633;P;MarshellInputSeq=1\x1b\\\x1b]633;A;deadbeef\x1b\\",
        );
        assert!(matches!(sh.write("cd x"), Err(InputRefusal::NotOffered(_))));
        std::thread::sleep(Duration::from_millis(100));
        assert!(sh.log(0).is_empty(), "{:?}", sh.log(0));
    }

    /// The shell's refusal (`no-<reason>`) to the query refuses, with nothing inserted and no file written; the offer
    /// isn't spent, so once the person clears the line the next write goes at the same prompt, with the next seq.
    #[test]
    fn a_query_the_shell_refuses_inserts_nothing_and_spends_nothing() {
        let sh = Shell::start(Some(4), with(input::KEY_QUERY, Answer::State("no-buffer")));
        assert_eq!(sh.write("cd x"), Err(InputRefusal::Answer("no-buffer".into())));
        assert_eq!(sh.log(1), [input::KEY_QUERY.to_vec()]);
        assert!(!sh.file_left());
        // The shell answered 5; its next answer is 6.
        assert_eq!(sh.session.output.lock().unwrap().marks.input_offer(), Some(5));
    }

    /// A late answer, with an older seq, is never taken for the one the write waits on, and no answer within the time
    /// refuses. With no answer the shell's seq isn't known, so the offer is spent until its next attested A, and the
    /// refusal says it went unanswered (review Minor 6): nothing was typed.
    #[test]
    fn a_late_answer_or_none_refuses_and_spends_the_offer() {
        for how in [Answer::Seq(4), Answer::Seq(3), Answer::Silent] {
            let sh = Shell::start(Some(4), with(input::KEY_QUERY, how));
            assert_eq!(sh.write("cd x"), Err(InputRefusal::Timeout));
            assert_eq!(sh.write("cd x"), Err(InputRefusal::Spent(Spent::Unanswered)));
            sh.session.ingest(offering(9).as_bytes());
            // A new prompt offers the keys again (the stand-in answers with its own count, which is off now).
            assert!(!matches!(sh.write("cd x"), Err(InputRefusal::Spent(_))));
        }
    }

    /// An attested A or C between the query and its answer: the shell ran something meanwhile (a line typed ahead with
    /// its Enter), and its answer is about another prompt.
    #[test]
    fn an_answer_after_the_shell_ran_something_refuses() {
        let sh = Shell::start(Some(4), with(input::KEY_QUERY, Answer::RanFirst));
        assert_eq!(sh.write("cd x"), Err(InputRefusal::Moved));
        assert_eq!(sh.log(1), [input::KEY_QUERY.to_vec()]);
    }

    /// The keys alone of what the stand-in shell got, once `n` came or 5 s passed: it also logs the file it read, in its
    /// own time.
    fn keys_sent(sh: &Shell, n: usize) -> Vec<Vec<u8>> {
        let keys =
            |log: &[Vec<u8>]| -> Vec<Vec<u8>> { log.iter().filter(|k| k.starts_with(b"\x1b[")).cloned().collect() };
        let deadline = Instant::now() + Duration::from_secs(5);
        while keys(&sh.log(0)).len() < n && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        keys(&sh.log(0))
    }

    /// An insert the shell refuses, or doesn't answer, sends the abort key and leaves no file behind: a late insert
    /// queued ahead of the abort is taken out again. Either spends the offer, and says Marshell's line didn't run
    /// (review round 2, Minor 2): no next prompt comes on its own, so a second write isn't told to wait for one.
    #[test]
    fn a_refused_insert_aborts_and_leaves_no_file() {
        for how in [Answer::State("no-file"), Answer::Silent] {
            let sh = Shell::start(Some(4), with(input::KEY_INSERT, how.clone()));
            let refused = sh.write("cd x");
            assert!(refused.is_err(), "{refused:?}");
            let keys = keys_sent(&sh, 3);
            assert_eq!(keys.last().unwrap().as_slice(), input::KEY_ABORT, "{keys:?}");
            assert!(!sh.file_left());
            assert_eq!(sh.write("cd x"), Err(InputRefusal::Spent(Spent::NotRun)));
        }
    }

    /// The owner's ruling 5 of 2026-12-10 (review Important 1): once the accept key went, no abort key follows, whatever
    /// comes of it. An accept the shell refuses (its line changed since the insert armed it) cleans its own line; one it
    /// doesn't answer may still sit in the console's queue and run the line, and an abort after it would go to whatever
    /// that line starts. With no answer the write says the line may have run, and a late answer is still heard.
    #[test]
    fn after_the_accept_key_no_abort_follows() {
        let sh = Shell::start(Some(4), with(input::KEY_ACCEPT, Answer::State("no-changed")));
        assert_eq!(sh.write("cd x"), Err(InputRefusal::Answer("no-changed".into())));
        std::thread::sleep(Duration::from_millis(200));
        let keys = keys_sent(&sh, 3);
        assert_eq!(keys.last().unwrap().as_slice(), input::KEY_ACCEPT, "{keys:?}");
        // Review round 2, Minor 2: the script took the line out, so it didn't run and no next prompt comes on its own.
        assert_eq!(sh.write("cd x"), Err(InputRefusal::Spent(Spent::NotRun)));

        let sh = Shell::start(Some(4), with(input::KEY_ACCEPT, Answer::Silent));
        assert_eq!(sh.write("cd x"), Err(InputRefusal::AcceptUnanswered));
        std::thread::sleep(Duration::from_millis(200));
        let keys = keys_sent(&sh, 3);
        assert_eq!(keys.last().unwrap().as_slice(), input::KEY_ACCEPT, "{keys:?}");
        assert!(!sh.file_left());
        // The line may have run: its next prompt may still come.
        assert_eq!(sh.write("cd y"), Err(InputRefusal::Spent(Spent::Used)));
        // The late answer, numbered as the accept's (after the offer's 4: ready 5, inserted 6), is still heard.
        assert_eq!(*sh.session.late_accept.lock().unwrap(), Some(7));
        sh.session.ingest(attested("Q;7;accepted").as_bytes());
        assert_eq!(*sh.session.late_accept.lock().unwrap(), None, "heard");
    }

    /// Review round 3, Minor 1: a prompt drawn again between the insert and the accept (a clock prompt's `InvokePrompt`)
    /// moves the epoch, but the line is the same line, and the shell's attested `accepted` says it ran: the write is
    /// done, and its offer is spent at the prompt the redraw drew, so a second write waits for the next one.
    #[test]
    fn an_accept_after_the_prompt_was_drawn_again_ran_the_line() {
        let sh = Shell::start(Some(4), with(input::KEY_ACCEPT, Answer::RedrawFirst("accepted")));
        assert_eq!(sh.write("cd x"), Ok(()));
        let sent = sh.log(0).len();
        assert_eq!(sh.write("cd y"), Err(InputRefusal::Spent(Spent::Used)));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(sh.log(0).len(), sent, "no key went: {:?}", sh.log(0));
    }

    /// Review round 3, Minor 1: after the prompt was drawn again, an accept that says it took the changed line out
    /// still didn't run it; any other refusal can't say where Marshell's line went, so it may have run (never "the shell
    /// isn't at its prompt"), and the offer is spent as by a line that ran. No abort key follows either.
    #[test]
    fn a_refused_accept_after_the_prompt_was_drawn_again_may_have_run() {
        let sh = Shell::start(Some(4), with(input::KEY_ACCEPT, Answer::RedrawFirst("no-changed")));
        assert_eq!(sh.write("cd x"), Err(InputRefusal::Answer("no-changed".into())));
        assert_eq!(sh.write("cd y"), Err(InputRefusal::Spent(Spent::NotRun)));

        let sh = Shell::start(Some(4), with(input::KEY_ACCEPT, Answer::RedrawFirst("no-armed")));
        assert_eq!(sh.write("cd x"), Err(InputRefusal::AcceptMoved("no-armed".into())));
        assert_eq!(sh.write("cd y"), Err(InputRefusal::Spent(Spent::Used)));
        std::thread::sleep(Duration::from_millis(200));
        let keys = keys_sent(&sh, 3);
        assert_eq!(keys.last().unwrap().as_slice(), input::KEY_ACCEPT, "{keys:?}");
        assert_eq!(*sh.session.late_accept.lock().unwrap(), None, "it answered");
    }

    /// Stage 1's review, Minor 1 (2026-12-10): a prompt drawn again while the write waits moves the epoch, and the offer
    /// is spent at the epoch the write ended at, not the query's. An accept with no answer (it may still sit in the
    /// queue) and an insert answered after the redraw (`Moved`, the abort key followed) each leave the redrawn prompt
    /// spent: a second write sends no query behind the first one's keys. So does a query with no answer, whose key may
    /// still wait in the queue too.
    #[test]
    fn a_prompt_drawn_again_while_the_write_waits_is_the_one_spent() {
        for (key, how, first, spent) in [
            (
                input::KEY_QUERY,
                Answer::RedrawSilent,
                InputRefusal::Timeout,
                Spent::Unanswered,
            ),
            (
                input::KEY_ACCEPT,
                Answer::RedrawSilent,
                InputRefusal::AcceptUnanswered,
                Spent::Used,
            ),
            (
                input::KEY_INSERT,
                Answer::RedrawFirst("inserted"),
                InputRefusal::Moved,
                Spent::NotRun,
            ),
        ] {
            let sh = Shell::start(Some(4), with(key, how));
            assert_eq!(sh.write("cd x"), Err(first.clone()));
            let sent = keys_sent(&sh, if key == input::KEY_QUERY { 1 } else { 3 }).len();
            assert_eq!(sh.write("cd y"), Err(InputRefusal::Spent(spent)), "{first:?}");
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(keys_sent(&sh, 0).len(), sent, "{first:?}: no key went");
        }
    }

    /// Review round 2, Minor 3: the late accept's log line is written with none of the session's locks held, since the
    /// log's writer does file I/O (and may rotate the file), and the reader thread would hold the tab's output and
    /// every reading of its command state for that long.
    #[test]
    fn the_late_accept_is_logged_with_no_lock_held() {
        // A process-wide subscriber that drops everything, so a log call's cached "disabled" answer from another test's
        // thread can't hide the line from this thread's own (as `tests/diagnostics.rs` keeps them enabled).
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let global = tracing_subscriber::fmt()
                .with_max_level(tracing::Level::DEBUG)
                .with_writer(std::io::sink)
                .finish();
            let _ = tracing::subscriber::set_global_default(global);
        });
        let sh = Shell::start(Some(4), with(input::KEY_ACCEPT, Answer::Silent));
        assert_eq!(sh.write("cd x"), Err(InputRefusal::AcceptUnanswered));
        // Each line the log's writer got, and whether every lock of the session's was free as it was written.
        let writes: Arc<Mutex<Vec<bool>>> = Arc::default();
        let (session, seen) = (sh.session.clone(), writes.clone());
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(move || {
                let free = session.command.try_lock().is_ok()
                    && session.answers.try_lock().is_ok()
                    && session.late_accept.try_lock().is_ok()
                    && session.output.try_lock().is_ok();
                seen.lock().unwrap().push(free);
                std::io::sink()
            })
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            sh.session.ingest(attested("Q;7;accepted").as_bytes());
        });
        assert_eq!(*sh.session.late_accept.lock().unwrap(), None, "heard");
        assert_eq!(*writes.lock().unwrap(), [true], "one line, with no lock held");
    }

    /// Stage 1's review, Minor 2 (2026-12-10): the process list is read only for Git Bash's launcher. Every other tab, the
    /// toggle off or on, never pays for a read of every process on the PC at its first attested mark.
    #[test]
    fn only_git_bashs_launcher_reads_the_process_list_for_its_own_start() {
        let pwsh = PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe");
        let never = || -> Option<ShellTree> { panic!("the process list was read for pwsh") };
        assert_eq!(own_start_of(1, Some(pwsh), never, |_| None, |_| None), None);
        assert_eq!(own_start_of(1, None, never, |_| None, |_| None), None);
        let bash = PathBuf::from(r"C:\Program Files\Git\bin\bash.exe");
        let read = std::cell::Cell::new(false);
        let tree = || {
            read.set(true);
            None
        };
        assert_eq!(own_start_of(1, Some(bash), tree, |_| None, |_| None), None);
        assert!(read.get(), "Git Bash's launcher reads it");
    }

    /// Marshell's own line counts as the person's would: once it is in, a second write waits for the shell's next
    /// attested prompt, so it can't join the first.
    #[test]
    fn a_second_write_before_the_shell_runs_the_first_is_refused() {
        let sh = Shell::start(Some(4), usual());
        assert_eq!(sh.write("cd x"), Ok(()));
        assert_eq!(sh.write("cd y"), Err(InputRefusal::Spent(Spent::Used)));
        sh.session
            .ingest(format!("{}{}", attested("C"), offering(7)).as_bytes());
        assert_eq!(sh.write("cd y"), Ok(()));
    }

    /// #450, the lead's note on #411: focus reports, which ConPTY asks xterm.js for itself, never refuse a write; one the
    /// shell's editor did read would be on its line, and its query would say so.
    #[test]
    fn a_focus_report_before_the_write_refuses_nothing() {
        let sh = Shell::start(Some(4), usual());
        sh.session.write_input(b"\x1b[I".to_vec());
        sh.session.write_input(b"\x1b[O".to_vec());
        assert_eq!(sh.write("cd x"), Ok(()));
    }

    /// The one-shot file is readable by its user alone: 0600 on unix; on Windows it inherits the home's owner-only ACL
    /// (`private::secure_home`), as `endpoint.json` does.
    #[test]
    fn the_one_shot_file_is_private_to_its_user() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path().join("home");
        crate::private::secure_home(&home).unwrap();
        let file = home.join("run").join("input-t");
        input::write_one_shot(&file, 6, "cd x").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "6\ncd x");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        #[cfg(windows)]
        {
            let dacl = crate::private::dacl_of(&file).unwrap();
            let user = crate::private::current_user_sid().unwrap();
            let mut sids = dacl.allow_sids.clone();
            sids.sort();
            let mut owner_only = vec![user, "S-1-5-18".to_string()];
            owner_only.sort();
            assert_eq!(sids, owner_only);
            assert!(dacl.all_inherited, "inherits the home's ACL");
        }
        // A file left from an earlier write is replaced, never appended to.
        input::write_one_shot(&file, 9, "cd y").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "9\ncd y");
    }

    /// Review finding 1 of #434: a tab given a nonce whose shell never attests (its integration didn't load) keeps
    /// today's rules: any prompt mark moves it and any folder report is its directory, and it has no attested state.
    /// The shell's first attested mark ends that: what plain marks did before it counts for nothing after, and only an
    /// attested C counts as having run a command.
    #[test]
    fn a_nonce_tab_keeps_todays_rules_until_its_shell_attests() {
        const NONCE: &str = "0123456789abcdef0123456789abcdef";
        let dir = tempfile::tempdir().unwrap();
        let s = bare_with(&dir.path().join("n.cast"), None, None, Some(NONCE));
        s.ingest(b"\x1b]133;D\x1b\\\x1b]7;file://localhost/home/me\x1b\\\x1b]133;A\x1b\\$ ");
        assert_eq!(s.current_cwd(), Some(std::path::PathBuf::from("/home/me")));
        assert!(!s.command_running());
        s.ingest(b"\x1b]133;C\x1b\\");
        assert!(s.command_running());
        assert!(s.ever_executed());
        assert_eq!(s.shell_state(), None);
        let epoch = s.command_epoch();
        // The shell attests: a reading from before is stale, and nothing it ran before counts.
        s.ingest(format!("\x1b]633;D;0;{NONCE}\x1b\\").as_bytes());
        assert_ne!(s.command_epoch(), epoch);
        assert_eq!(s.shell_state(), Some(ShellState::Unknown));
        assert!(!s.ever_executed());
        s.ingest(format!("\x1b]633;A;{NONCE}\x1b\\\x1b]133;C\x1b\\\x1b]9;9;C:\\x\x07").as_bytes());
        assert_eq!(s.shell_state(), Some(ShellState::Prompt));
        assert!(!s.command_running());
        assert!(!s.ever_executed());
        assert_eq!(s.current_cwd(), Some(std::path::PathBuf::from("/home/me")));
    }

    const E_GH_AUTH_TOKEN: &[u8] = b"\x1b]633;E;gh auth token\x1b\\";
    const C: &[u8] = b"\x1b]133;C\x1b\\";
    const D_A: &[u8] = b"\x1b]133;D;0\x1b\\\x1b]133;A\x1b\\";

    fn cat(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    #[test]
    fn a_secret_command_line_in_the_same_chunk_hides_that_chunk() {
        let dir = tempfile::tempdir().unwrap();
        let s = bare(&dir.path().join("a.cast"), Some(gh_classifier()), None);
        s.ingest(b"$ ");
        s.ingest(&cat(&[E_GH_AUTH_TOKEN, C, b"gho_SECRET\r\n"]));
        assert!(s.secret_now());
        s.ingest(b"gho_MORE_SECRET\r\n");
        s.ingest(&cat(&[D_A, b"PS> "]));
        s.ingest(b"visible\r\n");
        let (output, markers) = cast_of(&s);
        assert!(!output.contains("gho_"), "{output}");
        assert!(output.contains("$ ") && output.contains("visible"), "{output}");
        let marks: Vec<&str> = markers.iter().map(String::as_str).filter(|m| *m != "prompt").collect();
        assert_eq!(
            marks,
            ["Output hidden: gh auth token … prints secrets", "Output recorded again"]
        );
        // The terminal still gets everything.
        let screen = s.peek(24).join("\n");
        assert!(screen.contains("gho_SECRET"), "{screen}");
    }

    #[test]
    fn the_chunk_that_ends_a_secret_command_is_hidden_whole() {
        let dir = tempfile::tempdir().unwrap();
        let s = bare(&dir.path().join("b.cast"), Some(gh_classifier()), None);
        let w = crate::watch::watch_for("gh auth token");
        assert!(w.secret);
        assert!(s.set_watch(s.command_epoch(), w));
        // The tail of the output, then D and A, in one read: the watch is off by the end of it.
        s.ingest(&cat(&[b"gho_SECRET\r\n", D_A]));
        assert!(!s.secret_now());
        s.ingest(b"after\r\n");
        let (output, markers) = cast_of(&s);
        assert!(!output.contains("gho_SECRET"), "{output}");
        assert!(output.contains("after"), "{output}");
        let hidden = markers.iter().filter(|m| m.starts_with("Output hidden")).count();
        let again = markers.iter().filter(|m| *m == "Output recorded again").count();
        assert_eq!((hidden, again), (1, 1), "{markers:?}");
    }

    #[test]
    fn osc633_is_stripped_from_the_recording_and_not_from_the_screen() {
        let dir = tempfile::tempdir().unwrap();
        let s = bare(&dir.path().join("c.cast"), None, None);
        s.ingest(b"one \x1b]633;E;docker login -p hunter2\x1b");
        s.ingest(b"\\ two\r\n");
        let (output, _) = cast_of(&s);
        assert_eq!(output, "one  two\r\n");
        // The ring, which feeds the terminal, still holds the sequence whole.
        let Pull::Data { bytes, .. } = s.pull(0, 4096) else {
            panic!("the ring is empty")
        };
        assert!(String::from_utf8_lossy(&bytes).contains("\x1b]633;E;docker login -p hunter2"));
    }

    #[test]
    fn the_foreground_phrase_is_scrubbed() {
        assert_eq!(
            shown_command_line("docker login -u me -p hunter2").as_deref(),
            Some("docker login …")
        );
        assert_eq!(shown_command_line("git status\nsecond").as_deref(), Some("git status"));
        assert_eq!(shown_command_line("   ").as_deref(), None);
        let long = format!("echo {}", "x".repeat(300));
        assert_eq!(shown_command_line(&long).unwrap().chars().count(), 200);
        // Through the marks: the session keeps the scrubbed line, and classifies the real one.
        let dir = tempfile::tempdir().unwrap();
        let s = bare(&dir.path().join("d.cast"), Some(gh_classifier()), None);
        s.ingest(&cat(&[b"\x1b]633;E;docker login -u me -p hunter2\x1b\\", C]));
        assert_eq!(s.command_line().as_deref(), Some("docker login …"));
        assert!(s.quiet_ports(), "docker login is a login");
    }

    #[test]
    fn a_watch_ended_between_chunks_writes_its_marker_before_the_next_output() {
        let dir = tempfile::tempdir().unwrap();
        let s = bare(&dir.path().join("g.cast"), None, None);
        let secret = crate::watch::watch_for("gh auth token");
        assert!(s.set_watch(s.command_epoch(), secret));
        s.ingest(b"gho_SECRET\r\n");
        assert!(s.set_watch(s.command_epoch(), Watch::default()));
        s.ingest(b"plain\r\n");
        let (output, markers) = cast_of(&s);
        assert_eq!(output, "plain\r\n");
        assert_eq!(
            markers,
            ["Output hidden: gh auth token … prints secrets", "Output recorded again"]
        );
    }

    #[test]
    fn a_watch_from_the_foreground_follows_the_epoch_and_yields_to_the_command_line() {
        let dir = tempfile::tempdir().unwrap();
        let s = bare(&dir.path().join("e.cast"), Some(gh_classifier()), None);
        let watch = crate::watch::watch_for;
        let epoch = s.command_epoch();
        // A reading taken at an older epoch is stale.
        s.ingest(C);
        assert!(!s.set_watch(epoch, watch("vercel login")));
        assert!(!s.quiet_ports());
        // At the current epoch, with no command line seen, it applies; the same watch again changes nothing.
        let epoch = s.command_epoch();
        assert!(s.set_watch(epoch, watch("vercel login")));
        assert!(s.quiet_ports());
        assert!(!s.set_watch(epoch, watch("vercel login")));
        // The next command's line sets its own watch, and a reading of that command that says the same changes nothing.
        s.ingest(&cat(&[D_A, b"\x1b]633;E;docker ps\x1b\\"]));
        assert!(!s.quiet_ports());
        s.ingest(C);
        assert!(!s.set_watch(s.command_epoch(), watch("docker ps")));
        // A reading that finds a login behind the line's alias turns the quiet watch on, and the command's end drops it.
        assert!(s.set_watch(s.command_epoch(), watch("vercel login")));
        assert!(s.quiet_ports());
        s.ingest(D_A);
        assert!(!s.quiet_ports());
        assert!(s.set_watch(s.command_epoch(), watch("vercel login")));
    }

    #[test]
    fn a_foreground_reading_can_turn_a_line_watch_secret() {
        let dir = tempfile::tempdir().unwrap();
        let argv = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        // An alias the line does not name: the line watch is plain, and the process is `gh auth token`.
        let s = bare(&dir.path().join("t10.cast"), Some(gh_classifier()), None);
        s.ingest(&cat(&[b"\x1b]633;E;tok\x1b\\", C]));
        assert!(!s.secret_now());
        let reading = crate::watch::watch_for_argv(&argv(&["gh.exe", "auth", "token"]));
        assert!(s.set_watch(s.command_epoch(), reading));
        assert!(s.secret_now());
        // The same reading again changes nothing.
        let reading = crate::watch::watch_for_argv(&argv(&["gh.exe", "auth", "token"]));
        assert!(!s.set_watch(s.command_epoch(), reading));
        // It never turns secret off.
        let reading = crate::watch::watch_for_argv(&argv(&["docker.exe", "ps"]));
        s.set_watch(s.command_epoch(), reading);
        assert!(s.secret_now());
    }

    #[test]
    fn an_initial_command_is_watched_until_the_first_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let s = bare(&dir.path().join("f.cast"), Some(gh_classifier()), Some("gh auth token"));
        assert!(s.secret_now());
        s.ingest(b"gho_SECRET\r\n\x1b]133;A\x1b\\");
        assert!(!s.secret_now());
        let (output, _) = cast_of(&s);
        assert!(!output.contains("gho_SECRET"), "{output}");
    }

    /// An administrator session whose helper stopped draining `-down` while a large input frame is being written: a
    /// resize cannot freeze its caller, and Close and the kill after it do not wait behind the frame.
    #[cfg(windows)]
    #[test]
    fn a_stuck_helper_does_not_hold_resize_or_kill() {
        use super::super::elevated::stuck::{stuck_remote, within_two_seconds};
        let (remote, _helper) = stuck_remote();
        let parts = PtyParts {
            reader: remote.reader,
            writer: remote.writer,
            control: remote.control,
            wait: remote.wait,
            pid: Some(remote.pid),
            elevated: true,
        };
        let session = Session::start("t-stuck".into(), env_spec(vec![], vec![], None), parts).unwrap();
        session.write_input(vec![b'x'; 60_000]);
        std::thread::sleep(Duration::from_millis(300));
        // The resize may fail (the frame never went out), but it returns.
        let s = Arc::clone(&session);
        assert!(
            within_two_seconds(move || {
                let _ = s.resize(100, 30);
            })
            .is_some(),
            "resize did not return"
        );
        // A second resize stuck behind the first would hold the control lock the kill needs.
        let s = Arc::clone(&session);
        let resizing = std::thread::spawn(move || {
            let _ = s.resize(90, 30);
        });
        std::thread::sleep(Duration::from_millis(100));
        let s = Arc::clone(&session);
        assert!(within_two_seconds(move || s.kill()).is_some(), "kill did not return");
        let s = Arc::clone(&session);
        assert!(
            within_two_seconds(move || s.force_kill()).is_some(),
            "force_kill did not return"
        );
        let _ = resizing.join();
    }
}
