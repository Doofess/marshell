use super::buffer::{MAX_UNACKED, OutputBuffer, SCROLLBACK_BYTES, peek_rows, snapshot};
use super::dsr::{self, Answer, DsrFilter, Piece, Sent};
use super::elevated::{self, HostLauncher, PtyControl};
use super::freeze::{self, FreezeError, Frozen};
use super::osc133::{Mark, Osc133Scanner, ShellState};
use super::reflow::ReflowScreen;
use super::status;
use crate::crash;
use crate::secrets;
use crate::watch::Watch;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use stackade_protocol::api::Resize;
use stackade_protocol::host::SpawnRequest;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// Called with the exit code when the process ends, and once more when that ran into a fault.
pub type ExitCallback = Box<dyn Fn(i32) + Send>;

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
    /// StackADE's own and from the registry's `Environment` values, so a list of StackADE's own names would miss a
    /// variable that only the registry holds. Decided at spawn, before `env` is applied.
    pub env_strip: Option<fn(&str) -> bool>,
    pub cols: u16,
    pub rows: u16,
    /// Called once, from the wait thread, with the exit code. Runs outside every session lock.
    pub on_exit: Option<ExitCallback>,
    /// Called for each OSC 133 prompt or command mark in the output.
    pub on_mark: Option<MarkCallback>,
    /// Classifies each command line the shell reports. Without it the session watches nothing.
    pub classify: Option<Classifier>,
    /// A command the shell was started with, classified at spawn and dropped at the first prompt mark.
    pub initial_command: Option<String>,
    /// The nonce the shell's integration script attests its own marks with (#434), when it was given one: then, from
    /// the shell's first mark that carries it, only those marks say what the shell is doing and where it is
    /// (`Osc133Scanner::with_nonce`).
    pub nonce: Option<SpawnNonce>,
    /// For a WSL tab, the child's variables its distro gets too (`TERMINAL_BACKGROUND`, #344, `HYPERLINKS`, `REPORTS` and
    /// `REPORT_WORDS`): `WSLENV` names them after the person's own entries. Apart from the nonce's, since a tab whose shell runs no script of StackADE's has none.
    /// Empty for any other tab.
    pub wslenv: Vec<String>,
}

/// A start's nonce (`SpawnSpec::nonce`), and what carries it into a WSL distro.
#[derive(Clone, PartialEq, Eq)]
pub struct SpawnNonce {
    pub value: String,
    /// For a WSL tab, the entry (`STACKADE_NONCE/u`) that goes at the end of the `WSLENV` the child really gets, after
    /// every other step (`apply_env`): portable-pty lays the registry's `Environment` values over StackADE's own at each
    /// spawn, so a value the person set with `setx` while StackADE runs is only known there.
    pub wslenv: Option<String>,
}

impl std::fmt::Debug for SpawnNonce {
    // Never in a log or a panic message: the value is the whole of the check.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SpawnNonce(..)")
    }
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
        if let Some(master) = lock(&self.master).as_ref() {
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
        let master = lock(&self.master).take();
        drop(master);
    }

    #[cfg(unix)]
    fn foreground_group(&self) -> Option<u32> {
        let group = lock(&self.master).as_ref()?.process_group_leader()?;
        u32::try_from(group).ok()
    }
}

/// The names Windows Terminal gives the programs it starts. StackADE inherits them when it is started from a shell in
/// Windows Terminal, and a session must not: a tab is not a Windows Terminal session, and a program that reads them
/// takes it for one (Copilot CLI then offers to set Windows Terminal up).
pub const HOST_TERMINAL_MARKERS: &[&str] = &["WT_SESSION", "WT_PROFILE_ID"];

/// Tells every program in a tab that its terminal opens links (OSC 8), `1` unless the person has a value of their own:
/// Claude Code and others don't know StackADE, and without it write a link's whole address after its label (#704).
pub const HYPERLINKS: &str = "FORCE_HYPERLINK";

/// Antigravity's own switch for its status reports (OSC 7501, `status`), and how much of its words it puts in them: it
/// writes none unless one says `on`, and StackADE has no use for the words (#795; the owner's word of 2026-12-31, #785).
/// Claude Code and Codex CLI need none: they ask the terminal.
pub const REPORTS: &str = "AGY_CLI_OSC7501";
pub const REPORT_WORDS: &str = "AGY_CLI_OSC7501_MESSAGES";

/// What each tab's programs are told by a variable, unless the person has a value of their own for it.
const TOLD: [(&str, &str); 3] = [(HYPERLINKS, "1"), (REPORTS, "on"), (REPORT_WORDS, "brief")];

/// Applies the spec's environment steps to `cmd`, in this order: `HOST_TERMINAL_MARKERS` and `env_remove`, then the
/// inherited names `env_strip` accepts, then `env` (so a profile that sets one of those names itself keeps it), then
/// `TOLD`, then a WSL tab's entries at the end of `WSLENV`: `SpawnSpec::wslenv`'s, and its nonce's last
/// (`SpawnNonce::wslenv`).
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
    // The person's own, the profile's or else their Windows environment's as portable-pty reads it at each spawn, is set
    // again under this spelling: Windows takes every case for one variable, but a WSL distro and Git Bash don't.
    for (name, value) in TOLD {
        let own = cmd.get_env(name).map(OsString::from);
        cmd.env(name, own.unwrap_or_else(|| value.into()));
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

/// Why no terminal gets this size, or None. The core keeps a screen of its own for each terminal, 32 bytes a cell with some of its
/// history, and a size without a limit can ask for more memory than there is, which ends the app with every terminal in it (#748).
pub fn size_refusal(cols: u16, rows: u16) -> Option<&'static str> {
    (cols > 2000 || rows > 1000).then_some("A terminal can have at most 2000 columns and 1000 rows.")
}

fn check_size(cols: u16, rows: u16) -> anyhow::Result<()> {
    size_refusal(cols, rows).map_or(Ok(()), |refusal| Err(anyhow::Error::msg(refusal)))
}

/// The whole environment the child gets: StackADE's own, with `apply_env`'s steps. The elevated helper starts with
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
    check_size(spec.cols, spec.rows)?;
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
    screen: ReflowScreen,
    dsr: DsrFilter,
    marks: Osc133Scanner,
    attached: bool,
    generation: u64,
    acked: u64,
    /// Where live output starts for the window that attached last.
    live_from: u64,
    /// The questions where the cursor is (dsr.rs) that were left to the window and that it hasn't answered.
    asked: usize,
    /// The questions the core answered in the window's place, whose late answers the same window can still send (`goes_on`)...
    taken_over: usize,
    /// ...until it has drawn everything before this offset (`drawn`).
    taken_until: u64,
    exit: Option<(i32, Instant)>,
    reader_done: bool,
    /// Windows: ConPTY's startup cursor query has been answered by the core.
    startup_dsr_answered: bool,
    faults: Faults,
    /// The next use of the screen panics.
    #[cfg(test)]
    fails: bool,
}

/// The panics that were contained in one terminal, each part of it told once: output that panics can come without end.
#[derive(Default)]
struct Faults {
    known: Vec<&'static str>,
    /// For the log, once the output's lock is let go (`Session::with_output`): the part, and the place in the code.
    untold: Vec<(&'static str, String)>,
}

impl Faults {
    fn note(&mut self, part: &'static str, place: String) {
        if !self.known.contains(&part) {
            self.known.push(part);
            self.untold.push((part, place));
        }
    }
}

/// Also after a panic that came while it was held. The panic is in the log already, what the session's locks hold is whole again at
/// each step, and a caller that panicked for it would take other terminals along (#748).
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Output {
    /// Whether the window's terminal is to answer a question that comes now. It has drawn all output from before it attached,
    /// so it reads the question as it comes; until then the question would wait behind that output (#750). ConPTY holds back all
    /// output until its first one is answered, so the core answers that one at once.
    fn window_answers(&self) -> bool {
        let started = !cfg!(windows) || self.startup_dsr_answered;
        started && self.attached && self.acked >= self.live_from
    }

    /// All that draws on the core's screen or reads its text goes through here, but for a reset that ran into a fault here
    /// (`Session::pull_sized`): it reads the new screen, which is empty. vt100 can panic on what a program prints (#748), and that is
    /// this screen's end and nothing else's: an empty one takes its place, and `act` gives None.
    fn on_screen<T>(&mut self, act: impl FnOnce(&mut ReflowScreen) -> T) -> Option<T> {
        #[cfg(test)]
        let fails = std::mem::take(&mut self.fails);
        let done = crash::contain(|| {
            #[cfg(test)]
            assert!(!fails, "a fault of a test's own");
            act(&mut self.screen)
        });
        match done {
            Ok(done) => Some(done),
            Err(place) => {
                self.faults.note("screen", place);
                let Resize { cols, rows } = self.buf.size();
                self.screen = self.screen.renewed(rows, cols);
                None
            }
        }
    }

    /// Draws what one read of the terminal has. After a fault the new screen takes the read again bit by bit, and goes on behind the
    /// one with the fault: a mode set there is set, and a sequence that the read cuts goes on in the next. Two things are lost. What
    /// comes behind the last of a few faults isn't drawn, since a read can be one fault after another. And where the read began in the
    /// middle of a sequence, the new screen has the end of that as text.
    fn draw(&mut self, bytes: &[u8]) {
        const TRIES: usize = 8;
        if self.on_screen(|screen| screen.process(bytes)).is_some() {
            return;
        }
        // An escape and the byte after it stay together, as `ReflowScreen::process` asks for.
        let mut bits = bytes.split_inclusive(|&byte| byte != 0x1b);
        for _ in 0..TRIES {
            if self
                .on_screen(|screen| bits.by_ref().for_each(|bit| screen.process(bit)))
                .is_some()
            {
                return;
            }
        }
    }

    /// The core's answer: where the cursor stands on its own screen after the output so far, at the size it has now.
    fn answer(&self) -> Answer {
        let screen = self.screen.screen();
        Answer::new(screen.cursor_position(), screen.size().1)
    }

    /// The core's answers to the questions the window didn't get to. The answer is where the cursor is now: ConPTY goes on from
    /// there, and a program that still waits has moved it no further.
    fn answers_left(&mut self) -> Vec<Answer> {
        let left = std::mem::take(&mut self.asked);
        if left > 0 {
            self.taken_over += left;
            self.taken_until = self.buf.end();
        }
        vec![self.answer(); left]
    }

    /// The window has drawn everything before `upto`. It sends an answer before it says how far it has drawn, so once a new
    /// connection says that of a question, no answer to it comes any more.
    fn drawn(&mut self, upto: u64) {
        self.acked = upto;
        if upto >= self.taken_until {
            self.taken_over = 0;
        }
    }

    /// Whether `generation` is the connection of the window that is there.
    fn is_window(&self, generation: u64) -> bool {
        self.attached && self.generation == generation
    }

    /// Whether what reads like an answer goes on to the terminal. A program takes a second answer for typing, and ConPTY takes it
    /// for the answer to its next question.
    ///
    /// `from` is the window's connection. The window of an administrator terminal writes past it, and None says so.
    fn goes_on(&mut self, sent: &Sent, from: Option<u64>) -> bool {
        // The core answers what a window that was replaced or is gone was asked, and the window that is there what it is asked.
        if from.is_some_and(|generation| !self.is_window(generation)) {
            return false;
        }
        if self.asked > 0 {
            self.asked -= 1;
            return true;
        }
        if self.taken_over > 0 {
            self.taken_over -= 1;
            return false;
        }
        *sent == Sent::AnswerOrKey
    }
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
}

impl CommandTrack {
    /// Whether a status query asked now gets no answer: the shell says it is at its prompt, or a command ended, past
    /// which the prompt is on its way though its mark hasn't come.
    fn past_the_program(&self) -> bool {
        self.state == ShellState::Prompt || (self.ever_executed && !self.running)
    }

    fn starting(classify: Option<&Classifier>, initial_command: Option<&str>) -> Self {
        let mut track = CommandTrack::default();
        if let (Some(classify), Some(line)) = (classify, initial_command) {
            track.watch = classify(line);
            track.line_watch_epoch = Some(track.epoch);
        }
        track
    }
}

/// Lets the resizes run one at a time, in the order they came. No lock is held during one, so nothing but a later resize waits for it.
#[derive(Default)]
struct Turns {
    queue: Mutex<Queue>,
    next: Condvar,
}

#[derive(Default)]
struct Queue {
    /// How many have come, and how many are over.
    came: u64,
    over: u64,
    /// The last one that ran failed.
    failed: bool,
}

/// One resize's turn, over when it is dropped, also by a panic: without that no size would ever be taken again.
struct Turn<'a> {
    turns: &'a Turns,
    failed: bool,
}

impl Turns {
    /// Waits until all that came before are over. None when the last of them failed and a newer one waits behind this one: an
    /// administrator's helper that stopped reading holds each up for a second, and a window being dragged sends many.
    fn wait(&self) -> Option<Turn<'_>> {
        let mut queue = lock(&self.queue);
        let place = queue.came;
        queue.came += 1;
        while queue.over < place {
            queue = self.next.wait(queue).unwrap_or_else(|e| e.into_inner());
        }
        let failed = queue.failed;
        let newer = queue.came > place + 1;
        drop(queue);
        let turn = Turn { turns: self, failed };
        // Dropped here, a turn that isn't taken passes the failure on to the next.
        (!(failed && newer)).then_some(turn)
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut queue = lock(&self.turns.queue);
        queue.over += 1;
        queue.failed = self.failed;
        drop(queue);
        self.turns.next.notify_all();
    }
}

/// The most answers to status queries that wait for a program to read them (`Session::answer_queries`). A harness asks
/// once.
const MAX_UNWRITTEN: usize = 64;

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

/// The number (generation) of the next process a tab starts. No two processes share one, whichever tab they run in: every core
/// of this app counts on from the one before, and another run of the app starts anywhere below 2^52. So a number the window or a hook
/// still holds from an earlier core is no process of this one (#771). It stays below 2^53, which a JavaScript number holds exactly.
pub(crate) fn next_generation() -> u64 {
    static LAST: LazyLock<AtomicU64> = LazyLock::new(|| {
        let mut seed = [0; 8];
        getrandom::fill(&mut seed).expect("the OS random number generator failed");
        AtomicU64::new(u64::from_le_bytes(seed) >> 12)
    });
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

pub struct Session {
    id: String,
    /// Which process this is, by the number its start was given (`start_is`). Kept with the session, so whoever holds the session
    /// has its own number, whatever the tab has started since.
    process: OnceLock<u64>,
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
    /// The answers to status queries that wait for the writer thread (`answer_queries`).
    unwritten: Arc<AtomicUsize>,
    /// The pty's control, local or through the elevated helper. Taken out when the session ends.
    control: Mutex<Option<Arc<dyn PtyControl>>>,
    resizes: Turns,
    pid: Option<u32>,
    /// The session runs through the elevated helper: it takes no input from the API, cannot be paused, and is
    /// ended by closing its pipes, never by `taskkill`.
    elevated: bool,
    /// Set when the child has exited, so a late kill cannot hit a reused pid.
    exited: Arc<AtomicBool>,
    /// Taken and called once when the child exits.
    exit_callback: Mutex<Option<ExitCallback>>,
    mark_callback: Option<MarkCallback>,
    classify: Option<Classifier>,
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
        check_size(spec.cols, spec.rows)?;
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

    /// Runs the session over a pty of a test's own, so the test says what is printed and hears what is written, in every ConPTY.
    /// Production never calls this.
    #[doc(hidden)]
    pub fn over_for_tests(id: String, spec: SpawnSpec, parts: PtyParts) -> anyhow::Result<Arc<Session>> {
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
        let nonce = spec.nonce.take().map(|nonce| nonce.value);

        let session = Arc::new(Session {
            id: id.clone(),
            process: OnceLock::new(),
            command: Mutex::new(CommandTrack::starting(
                spec.classify.as_ref(),
                spec.initial_command.as_deref(),
            )),
            cwd: Mutex::new(None),
            output: Mutex::new(Output {
                buf: OutputBuffer::new(
                    SCROLLBACK_BYTES,
                    Resize {
                        cols: size.cols,
                        rows: size.rows,
                    },
                ),
                screen: ReflowScreen::new(size.rows, size.cols),
                dsr: DsrFilter::default(),
                marks: Osc133Scanner::with_nonce(nonce),
                attached: false,
                generation: 0,
                acked: 0,
                live_from: 0,
                asked: 0,
                taken_over: 0,
                taken_until: 0,
                exit: None,
                reader_done: false,
                startup_dsr_answered: false,
                faults: Faults::default(),
                #[cfg(test)]
                fails: false,
            }),
            space: Condvar::new(),
            notify: tokio::sync::Notify::new(),
            input: input_tx,
            unwritten: Arc::default(),
            control: Mutex::new(Some(Arc::from(control))),
            resizes: Turns::default(),
            pid,
            elevated,
            exited: Arc::new(AtomicBool::new(false)),
            exit_callback: Mutex::new(spec.on_exit.take()),
            mark_callback: spec.on_mark.take(),
            classify: spec.classify.take(),
            frozen: Mutex::new(None),
        });

        let unwritten = session.unwritten.clone();
        std::thread::Builder::new()
            .name(format!("pty-write-{id}"))
            .spawn(move || {
                for bytes in input_rx {
                    if writer.write_all(&bytes).and_then(|_| writer.flush()).is_err() {
                        break;
                    }
                    if bytes == status::ANSWER {
                        // Never below none: whoever else writes these bytes counted nothing up.
                        let _ = unwritten.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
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
                // Of a program it can't wait for no exit code is known, as where the wait itself fails.
                let mut code = -1;
                s.contained("exit", || code = wait());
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

    /// This session is the start `generation`. For the one who starts it, before anyone can find it by its tab.
    pub(crate) fn start_is(&self, generation: u64) {
        let first = self.process.set(generation).is_ok();
        debug_assert!(first, "the session has a number already");
    }

    /// The number of this process, which no other has. One that was started for no tab (a test's) gets one here.
    pub fn process(&self) -> u64 {
        *self.process.get_or_init(next_generation)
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
        lock(&self.output).exit.map(|(code, _)| code)
    }

    fn read_loop(&self, mut reader: Box<dyn Read + Send>) {
        let mut chunk = vec![0u8; 16 * 1024];
        loop {
            let n = match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            self.read(&chunk[..n]);
            self.wait_for_space();
        }
        let mut out = lock(&self.output);
        let carry = out.dsr.take_carry();
        out.buf.push(&carry);
        out.reader_done = true;
        drop(out);
        self.notify.notify_one();
    }

    /// For what can run into a fault: the log hears of it once the output's lock is let go.
    fn with_output<T>(&self, act: impl FnOnce(&mut Output) -> T) -> T {
        let mut out = lock(&self.output);
        let done = act(&mut out);
        let untold = std::mem::take(&mut out.faults.untold);
        drop(out);
        for (part, place) in untold {
            // Never the panic's own words, which can hold the terminal's text.
            tracing::warn!(tab_id = %self.id, "a fault in a terminal's {part} at {place}; the terminal goes on, and later ones there aren't logged");
        }
        done
    }

    /// Takes one read of the pty, and answers what is the core's to answer.
    fn read(&self, bytes: &[u8]) {
        let answers = self.ingest(bytes);
        self.answer(answers);
    }

    /// Appends output to the ring and the screen. Returns the core's answers to the questions in it where the cursor is.
    ///
    /// Each question has one answer. One that is left to the window stays in the stream, and any other is taken out of it.
    fn ingest(&self, bytes: &[u8]) -> Vec<Answer> {
        let (answers, marks) = self.with_output(|out| {
            let mut answers = Vec::new();
            for piece in out.dsr.split(bytes) {
                match piece {
                    Piece::Output(bytes) => {
                        out.draw(&bytes);
                        out.buf.push(&bytes);
                    }
                    Piece::Question if out.window_answers() => {
                        out.buf.push(dsr::DSR);
                        out.asked += 1;
                    }
                    Piece::Question => {
                        out.startup_dsr_answered = true;
                        answers.push(out.answer());
                    }
                }
            }
            // Scan the raw bytes: the DSR filter may hold some back, but marks never contain ESC[6n. The scanner keeps its state after
            // a fault, since the tab's nonce and whether its shell attests are in it.
            let marks = crash::contain(|| out.marks.scan(bytes)).unwrap_or_else(|place| {
                out.faults.note("marks", place);
                vec![]
            });
            (answers, marks)
        });
        // Ahead of the caller's answers: a program may ask where the cursor is just to learn that this one doesn't come.
        self.contained("marks", || self.answer_queries(self.track_command(&marks)));
        self.notify.notify_one();
        // No session lock is held now: the callback takes the registry's lock.
        if let Some(cb) = &self.mark_callback {
            for mark in marks {
                self.contained("marks", || cb(mark));
            }
        }
        answers
    }

    /// What a terminal's own threads do outside its locks. A fault in it must not end the thread: with the one that reads, the
    /// output would stop, and with the one that waits, nobody would hear of the exit. False after a fault, which is logged as `part`.
    fn contained(&self, part: &'static str, act: impl FnOnce()) -> bool {
        crash::contain(act)
            .map_err(|place| self.with_output(|out| out.faults.note(part, place)))
            .is_ok()
    }

    /// Writes the core's answers to questions where the cursor is.
    fn answer(&self, answers: Vec<Answer>) {
        for answer in answers {
            let _ = self.input.send(answer.bytes());
        }
    }

    /// Answers `count` status queries (OSC 7501, `status::ANSWER`), a window attached or not: xterm.js knows none, so no
    /// window answers one a second time. They wait in memory until the program reads them, so one that asks without end
    /// and reads nothing gets no more once `MAX_UNWRITTEN` wait.
    fn answer_queries(&self, count: usize) {
        for _ in 0..count {
            if self.unwritten.load(Ordering::SeqCst) >= MAX_UNWRITTEN {
                return;
            }
            self.unwritten.fetch_add(1, Ordering::SeqCst);
            let _ = self.input.send(status::ANSWER.to_vec());
        }
    }

    /// True while the watched command prints secrets. Nothing keeps a terminal's output since the recordings went (#699),
    /// so only the tests ask. Whatever keeps output next can't rely on asking this after a chunk: one read can hold the
    /// end of a secret's output and the mark that ends the command, or a whole secret command, and the watch is off again
    /// by then. The recorder dropped such a chunk whole: one the watch was on before, or that turned it on. `ingest` has
    /// to do the same, asking before `track_command` folds the chunk's marks and hearing from it of a watch they started.
    pub fn secret_now(&self) -> bool {
        lock(&self.command).watch.secret
    }

    /// Folds the shell's marks into the command tracking, before the mark callback sees them. Returns how many status
    /// queries came that get an answer: those that came while the shell, by its marks, wasn't at its prompt, and after which
    /// `marks` don't say that the prompt is back. There the answer would be text on the person's command line, or the next
    /// command's input. A prompt that only the next read tells of can't be known in time.
    fn track_command(&self, marks: &[Mark]) -> usize {
        if marks.is_empty() {
            return 0;
        }
        let mut queries = 0;
        // The classifier runs before the lock is taken.
        let watches: Vec<Option<Watch>> = marks
            .iter()
            .map(|mark| match (mark, &self.classify) {
                (Mark::CommandLine(text), Some(classify)) => Some(classify(text)),
                _ => None,
            })
            .collect();
        let mut track = lock(&self.command);
        for (mark, watch) in marks.iter().zip(watches) {
            match mark {
                Mark::CommandLine(text) => {
                    track.line = shown_command_line(text);
                    if let Some(watch) = watch {
                        track.watch = watch;
                        track.line_watch_epoch = Some(track.epoch);
                    }
                }
                Mark::Executed => {
                    track.running = true;
                    track.ever_executed = true;
                    track.epoch += 1;
                    track.line_watch_epoch = track.line_watch_epoch.map(|_| track.epoch);
                    track.state = ShellState::Run;
                }
                Mark::Finished(_) | Mark::PromptStart => {
                    track.running = false;
                    track.line = None;
                    track.epoch += 1;
                    track.watch = Watch::default();
                    track.line_watch_epoch = None;
                    if *mark == Mark::PromptStart {
                        track.state = ShellState::Prompt;
                    }
                    // Whoever asked in this read is gone.
                    if track.past_the_program() {
                        queries = 0;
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
                }
                // `server::sessions` reads the launched harness's end.
                Mark::HarnessEnd(_) => {}
                // A remote shell's directory is not this PC's: it never becomes the current one.
                Mark::Notify(_) | Mark::Progress(_) | Mark::Bell | Mark::Remote(_) => {}
                Mark::StatusQuery => queries += usize::from(!track.past_the_program()),
                // The registry's.
                Mark::Status(_) | Mark::FullReset => {}
                Mark::Cwd(path) => *lock(&self.cwd) = Some(PathBuf::from(path)),
            }
        }
        queries
    }

    /// Sets the watch from the foreground process of the command that `epoch` was read at. Refused when a C, D or A
    /// mark came since. True when the watch changed.
    ///
    /// The command's own line is the better source of what the command is, so a watch it set stays. The process can
    /// still tell more: an alias hides `gh auth token` or `vercel login` from the line, so a reading may turn `secret`
    /// or `quiet_ports` on (it never turns either off).
    pub fn set_watch(&self, epoch: u64, watch: Watch) -> bool {
        let mut track = lock(&self.command);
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

    /// Whether the watched command is a login (`vercel login`'s callback): the port watcher makes no chip for a
    /// listener while it is set.
    pub fn quiet_ports(&self) -> bool {
        lock(&self.command).watch.quiet_ports
    }

    /// The last folder the shell reported, or `None` if it never reported one.
    pub fn current_cwd(&self) -> Option<PathBuf> {
        lock(&self.cwd).clone()
    }

    /// True between the shell's C mark and the next D or A mark.
    pub fn command_running(&self) -> bool {
        lock(&self.command).running
    }

    /// What the shell's attested marks say it is doing (#434), once it has sent one with the tab's nonce (`Mark::Attested`);
    /// `None` before that and for any other tab (cmd, a shell whose integration didn't load, a harness's tab), whose
    /// marks anyone can print.
    pub fn shell_state(&self) -> Option<ShellState> {
        let track = lock(&self.command);
        track.attested.then_some(track.state)
    }

    /// True once the shell has sent a C mark. A shell that never does has no integration. Once the shell attests its
    /// marks (`shell_state`), only an attested C counts.
    pub fn ever_executed(&self) -> bool {
        lock(&self.command).ever_executed
    }

    /// Whether a shell that attests its marks can be believed at its attested prompt: it has sent a C (`ever_executed`), or
    /// it said at this prompt that it sends one for each command and no command's end has belied it yet
    /// (`Osc133Scanner::marks_runs`, #538). One that does neither (pwsh without PSReadLine, bash whose DEBUG trap is the
    /// person's) stays at that prompt while a program runs.
    pub fn marks_commands(&self) -> bool {
        self.ever_executed() || lock(&self.output).marks.marks_runs()
    }

    /// How many C, D and A marks the shell has sent. A reading taken at one value is stale at another.
    pub fn command_epoch(&self) -> u64 {
        lock(&self.command).epoch
    }

    /// The command line the shell reported for the running command, as shown: its first line,
    /// trimmed and capped at 200 chars. `None` when none was reported or the command has finished.
    pub fn command_line(&self) -> Option<String> {
        lock(&self.command).line.clone()
    }

    fn wait_for_space(&self) {
        let mut out = lock(&self.output);
        while out.attached && out.exit.is_none() && out.buf.end().saturating_sub(out.acked) > MAX_UNACKED {
            out = self.space.wait(out).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn on_exit(self: &Arc<Self>, code: i32) {
        self.exited.store(true, Ordering::SeqCst);
        // The root's own threads are gone, but a descendant it left behind stays suspended unless
        // it is resumed through the held handles. (On Unix the kernel continues an orphaned
        // stopped group itself.)
        let frozen = lock(&self.frozen).take();
        #[cfg(windows)]
        if let Some(frozen) = frozen {
            self.contained("exit", || freeze::thaw_tree(&frozen));
        }
        #[cfg(not(windows))]
        drop(frozen);
        lock(&self.output).exit = Some((code, Instant::now()));
        self.space.notify_all();
        // Windows: the reader only gets EOF once the pseudoconsole is closed.
        // Take it out of the mutex first: closing can block, and `resize` must not wait on it.
        let control = lock(&self.control).take();
        if let Some(control) = control {
            self.contained("exit", || control.close());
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
        let callback = lock(&self.exit_callback).take();
        // Nothing else says that the program ended, and the tab's row runs until it hears it. So a fault gets it one more try.
        if let Some(callback) = callback
            && !self.contained("exit", || callback(code))
        {
            self.contained("exit", || callback(code));
        }
    }

    /// Every write to the terminal comes here, but for the core's own answers to a cursor query (`answer`) and to a status query
    /// (`answer_queries`): keys from the window and the token routes. Nothing of StackADE's own is a command line with an Enter: `SCOPE.md` and ADR 0009 say why, and
    /// `tests/no_typed_lines.rs` lists the callers.
    pub fn write_input(&self, bytes: Vec<u8>) {
        self.write(None, bytes);
    }

    /// `write_input` from the window whose connection `generation` names (`attach`; 0 before it attached).
    pub fn write_input_from(&self, generation: u64, bytes: Vec<u8>) {
        self.write(Some(generation), bytes);
    }

    /// Whether `bytes` from the window go on to the terminal. A paused one takes no keys, only the answer to a question the window
    /// has: the program or ConPTY asked it before the pause, and nobody else answers it.
    pub fn takes_input(&self, generation: u64, bytes: &[u8]) -> bool {
        if !self.is_frozen() {
            return true;
        }
        let out = lock(&self.output);
        dsr::sent(bytes).is_some() && out.is_window(generation) && out.asked > 0
    }

    fn write(&self, from: Option<u64>, bytes: Vec<u8>) {
        if let Some(sent) = dsr::sent(&bytes)
            && !lock(&self.output).goes_on(&sent, from)
        {
            return;
        }
        let _ = self.input.send(bytes);
    }

    /// Whether the program in the session asked for bracketed paste (DECSET 2004).
    pub fn bracketed_paste(&self) -> bool {
        lock(&self.output).screen.screen().bracketed_paste()
    }

    /// Copies the last rendered rows as plain text while holding the output lock.
    pub fn peek(&self, lines: usize) -> Vec<String> {
        self.with_output(|out| out.on_screen(|screen| peek_rows(screen.screen(), lines)))
            .unwrap_or_default()
    }

    /// Ignores 0x0 (a minimized window reports it). Calls at once run one after the other, so that the core's screen ends at the
    /// size the pty took last, also when one of them fails. One that is left out for a newer one (`Turns::wait`) is no error, and
    /// one that is too large (`size_refusal`) is one before anything takes it.
    pub fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        if cols == 0 || rows == 0 {
            return Ok(());
        }
        check_size(cols, rows)?;
        let Some(mut turn) = self.resizes.wait() else {
            return Ok(());
        };
        let result = self.resize_in_turn(cols, rows);
        turn.failed = result.is_err();
        result
    }

    fn resize_in_turn(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        // The lock is let go before the call: through the administrator helper it can wait on a pipe write, and
        // Close needs this lock to end the session.
        let control = lock(&self.control).clone();
        // The size holds from here for a replay (#745) and for the core's screen: the pty can draw for it, and ask where the
        // cursor is (#750), before the call is back, and the window's terminal, which asks for the size, has it already.
        let before = self.take_size(Resize { cols, rows });
        if let Some(control) = control {
            control.resize(cols, rows).inspect_err(|_| _ = self.take_size(before))?;
        }
        Ok(())
    }

    /// Gives the core's screen and the output from here on a size. Returns the one before it.
    fn take_size(&self, size: Resize) -> Resize {
        self.with_output(|out| {
            // Not the screen's, which has two columns where the terminal has one.
            let before = out.buf.size();
            let at = out.buf.end();
            out.buf.resized(at, size);
            out.on_screen(|screen| screen.resize(size.rows, size.cols));
            before
        })
    }

    /// A renderer connected. Returns a generation number for `detach`, and the offset where live
    /// output starts. From that exact byte the renderer (xterm) answers queries itself. Where the cursor is it is asked only
    /// once it has drawn everything before that byte (`Output::window_answers`).
    pub fn attach(&self) -> (u64, u64) {
        let mut out = lock(&self.output);
        // To this window what the last one left is old output, whose questions it doesn't answer.
        let answers = out.answers_left();
        out.attached = true;
        out.generation += 1;
        out.live_from = out.buf.end();
        // The last window's, until `resume` says what this one has.
        out.acked = 0;
        let attached = (out.generation, out.live_from);
        drop(out);
        self.answer(answers);
        attached
    }

    /// Only the latest connection may detach (a reconnect replaces the old socket).
    pub fn detach(&self, generation: u64) {
        // Nothing here may panic: a socket's guard detaches while a panic unwinds, and a second one would end the app with every
        // terminal in it.
        let mut out = lock(&self.output);
        let mut answers = Vec::new();
        if out.generation == generation {
            out.attached = false;
            answers = out.answers_left();
        }
        drop(out);
        self.answer(answers);
        self.space.notify_all();
    }

    /// The client has everything before `from`.
    pub fn resume(&self, from: u64) {
        let mut out = lock(&self.output);
        let from = from.min(out.buf.end());
        out.drawn(from);
        drop(out);
        self.space.notify_all();
        self.notify.notify_one();
    }

    /// The window that attached last has drawn everything before `upto`.
    pub fn ack(&self, upto: u64) {
        let generation = lock(&self.output).generation;
        self.ack_from(generation, upto);
    }

    /// `ack` from the connection `generation` names. One that was replaced says nothing of how far the new one has drawn.
    pub fn ack_from(&self, generation: u64, upto: u64) {
        let mut out = lock(&self.output);
        if out.generation != generation {
            return;
        }
        let upto = upto.min(out.buf.end());
        if upto > out.acked {
            out.drawn(upto);
        }
        drop(out);
        self.space.notify_all();
    }

    pub fn pull(&self, cursor: u64, max: usize) -> Pull {
        self.pull_sized(cursor, max, false).0
    }

    /// The sizes a terminal made anew takes before the output from offset `at` on (`OutputBuffer::sizes_at`).
    pub fn sizes_at(&self, at: u64) -> Vec<Resize> {
        lock(&self.output).buf.sizes_at(at)
    }

    /// `pull`, with the sizes the terminal has to take, in turn, before it draws what comes (#745): those of a piece of a
    /// `replay`, which never runs past a change of size, or the one a reset's screen has. None for live output, whose size
    /// the terminal gave itself.
    pub fn pull_sized(&self, cursor: u64, max: usize, replay: bool) -> (Pull, Vec<Resize>) {
        self.with_output(|out| {
            let read = if replay {
                out.buf.read_sized(cursor, max)
            } else {
                out.buf.read_from(cursor, max).map(|bytes| (bytes, vec![]))
            };
            match read {
                None => {
                    let drawn = out.on_screen(|screen| snapshot(screen.screen()));
                    let reset = Pull::Reset {
                        seq: out.buf.end(),
                        // After a fault it is a new screen's, which is empty.
                        screen: drawn.unwrap_or_else(|| snapshot(out.screen.screen())),
                    };
                    (reset, vec![out.buf.size()])
                }
                Some((bytes, sizes)) if !bytes.is_empty() => (Pull::Data { seq: cursor, bytes }, sizes),
                Some(_) => match out.exit {
                    // All output is out once the reader is done; on Windows EOF can be late, so give up after 500 ms.
                    Some((code, at)) if out.reader_done || at.elapsed() > Duration::from_millis(500) => {
                        (Pull::Exit(code), vec![])
                    }
                    _ => (Pull::Idle, vec![]),
                },
            }
        })
    }

    /// Bytes waiting after `cursor` (used for the 64 KiB flush rule).
    pub fn available(&self, cursor: u64) -> u64 {
        lock(&self.output).buf.end().saturating_sub(cursor)
    }

    pub fn notified(&self) -> tokio::sync::futures::Notified<'_> {
        self.notify.notified()
    }

    /// (end of stream, acked). For tests and the perf panel.
    pub fn counters(&self) -> (u64, u64) {
        let out = lock(&self.output);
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
        let control = lock(&self.control).take();
        if let Some(control) = control {
            control.close();
        }
    }

    /// Freezes the whole process tree, or none of it. Freezing a frozen session does nothing.
    pub fn freeze(&self) -> Result<(), FreezeError> {
        if self.elevated {
            return Err(FreezeError::Elevated);
        }
        let mut frozen = lock(&self.frozen);
        if frozen.is_some() {
            return Ok(());
        }
        let Some(pid) = self.pid.filter(|_| !self.exited.load(Ordering::SeqCst)) else {
            return Err(FreezeError::NotRunning);
        };
        #[cfg(unix)]
        let foreground = lock(&self.control).as_ref().and_then(|c| c.foreground_group());
        #[cfg(not(unix))]
        let foreground = None;
        *frozen = Some(freeze::freeze_tree(pid, foreground).map_err(|()| FreezeError::Partial)?);
        Ok(())
    }

    /// Thaws a frozen session. Does nothing if it is not frozen.
    pub fn thaw(&self) {
        let frozen = lock(&self.frozen).take();
        if let Some(frozen) = frozen {
            freeze::thaw_tree(&frozen);
        }
    }

    pub fn is_frozen(&self) -> bool {
        lock(&self.frozen).is_some()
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

/// How many of the first programs of `chain` (the names in front of the shell, outermost first) are the shell's own start,
/// where the shell runs `root_image`: what the person's shell is, never what it runs (#538). `image_of` reads the program
/// file of a place in the chain and `argv_of` its words.
///
/// Git Bash's launcher: the same install's `usr\bin\bash.exe` it starts (`starts_git_bash`), and, only where that runs a
/// launched harness's `-c` line (`runs_a_line`), the launcher and the shell that line leaves under it. The places alone
/// tell them, with no `--init-file`: the row is read before the first attested mark, and with the integration off, too.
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
        cmd.env("STACKADE_6Y_KEEP", "z");
        apply_env(&mut cmd, &env_spec(vec![], vec![], None));
        assert_eq!(cmd.get_env("WT_SESSION"), None);
        assert_eq!(cmd.get_env("WT_PROFILE_ID"), None);
        assert_eq!(cmd.get_env("STACKADE_6Y_KEEP").and_then(|v| v.to_str()), Some("z"));
    }

    /// Review finding 3 of #434: a WSL tab's nonce reaches the distro only through `WSLENV`, and portable-pty lays the
    /// registry's `Environment` values over StackADE's own at each spawn. So the entry joins the value the child really
    /// gets: one the person set with `setx` after StackADE started (set on the command here, as portable-pty does), or
    /// the profile's own, which wins over both. The elevated helper gets the same (`child_env`).
    #[test]
    fn a_wsl_tabs_nonce_joins_the_wslenv_the_child_really_gets() {
        let wsl = |env: Vec<(String, String)>| {
            let mut spec = env_spec(env, vec![], None);
            spec.nonce = Some(SpawnNonce {
                value: "0123".into(),
                wslenv: Some("STACKADE_NONCE/u".into()),
            });
            spec
        };
        let wslenv = |cmd: &CommandBuilder| cmd.get_env("WSLENV").and_then(|v| v.to_str()).map(str::to_string);
        let mut cmd = CommandBuilder::new("");
        cmd.env("WSLENV", "FROM_SETX/p:");
        apply_env(&mut cmd, &wsl(vec![]));
        assert_eq!(wslenv(&cmd).as_deref(), Some("FROM_SETX/p:STACKADE_NONCE/u"));

        let mut cmd = CommandBuilder::new("");
        cmd.env("WSLENV", "FROM_SETX/p");
        apply_env(&mut cmd, &wsl(vec![("WSLENV".into(), "MINE/u".into())]));
        assert_eq!(wslenv(&cmd).as_deref(), Some("MINE/u:STACKADE_NONCE/u"));

        let mut cmd = CommandBuilder::new("");
        cmd.env_remove("WSLENV");
        apply_env(&mut cmd, &wsl(vec![]));
        assert_eq!(wslenv(&cmd).as_deref(), Some("STACKADE_NONCE/u"));

        let env = child_env(&wsl(vec![("WSLENV".into(), "MINE/u".into())]));
        let got = env
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("WSLENV"))
            .map(|(_, v)| v.as_str());
        assert_eq!(got, Some("MINE/u:STACKADE_NONCE/u"));

        // A tab that isn't WSL keeps WSLENV as it is.
        let mut cmd = CommandBuilder::new("");
        cmd.env("WSLENV", "FROM_SETX/p");
        let mut spec = env_spec(vec![], vec![], None);
        spec.nonce = Some(SpawnNonce {
            value: "0123".into(),
            wslenv: None,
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
            wslenv: Some("STACKADE_NONCE/u".into()),
        });
        let env = child_env(&spec);
        let get = |name: &str| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
        assert_eq!(get("TERMINAL_BACKGROUND"), Some("#242424"));
        assert_eq!(get("WSLENV"), Some("MINE/u:TERMINAL_BACKGROUND/u:STACKADE_NONCE/u"));
    }

    /// #704: the person's own value, in whichever case they wrote its name. Their Windows environment's is set on the
    /// command here, as portable-pty does it, the registry's included. The child gets the name as programs look for it:
    /// Windows takes every case for one variable, but a WSL distro and Git Bash don't.
    #[test]
    fn a_persons_own_hyperlink_value_wins_over_stackades() {
        let spellings: &[&str] = if cfg!(windows) {
            &["FORCE_HYPERLINK", "Force_Hyperlink", "force_hyperlink"]
        } else {
            &["FORCE_HYPERLINK"]
        };
        let child = |inherited: Option<(&str, &str)>, profile: Option<(&str, &str)>| {
            let mut cmd = CommandBuilder::new("");
            cmd.env_remove("FORCE_HYPERLINK");
            if let Some((name, value)) = inherited {
                cmd.env(name, value);
            }
            let env = profile.map(|(k, v)| (k.to_string(), v.to_string()));
            apply_env(&mut cmd, &env_spec(env.into_iter().collect(), vec![], None));
            cmd.iter_full_env_as_str()
                .filter(|(k, _)| k.eq_ignore_ascii_case("FORCE_HYPERLINK"))
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
        };
        assert_eq!(child(None, None), ["FORCE_HYPERLINK=1"]);
        for &name in spellings {
            // An empty value is the person's too.
            for value in ["0", "", "2"] {
                let theirs = [format!("FORCE_HYPERLINK={value}")];
                assert_eq!(child(Some((name, value)), None), theirs, "Windows environment, {name}");
                assert_eq!(child(None, Some((name, value))), theirs, "profile, {name}");
            }
            // The profile's wins over the Windows environment's, as each of its variables does.
            assert_eq!(
                child(Some(("FORCE_HYPERLINK", "1")), Some((name, "0"))),
                ["FORCE_HYPERLINK=0"]
            );
        }
    }

    /// #795: Antigravity reports in its output only where this says so, and can send its words cut short. Both go to every
    /// tab, as the person can start it in any, and the person's own value of either wins.
    #[test]
    fn antigravitys_reports_are_on_unless_the_person_says_otherwise() {
        let child = |inherited: &[(&str, &str)], profile: &[(&str, &str)]| {
            let mut cmd = CommandBuilder::new("");
            for name in ["AGY_CLI_OSC7501", "AGY_CLI_OSC7501_MESSAGES"] {
                cmd.env_remove(name);
            }
            for (name, value) in inherited {
                cmd.env(name, value);
            }
            let env = profile.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            apply_env(&mut cmd, &env_spec(env, vec![], None));
            let mut set: Vec<String> = cmd
                .iter_full_env_as_str()
                .filter(|(k, _)| k.to_ascii_uppercase().starts_with("AGY_CLI_"))
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            set.sort();
            set
        };
        let (on, brief) = ("AGY_CLI_OSC7501=on", "AGY_CLI_OSC7501_MESSAGES=brief");
        assert_eq!(child(&[], &[]), [on, brief]);
        for value in ["off", "auto", ""] {
            let theirs = format!("AGY_CLI_OSC7501={value}");
            let set = [("AGY_CLI_OSC7501", value)];
            assert_eq!(child(&set, &[]), [&theirs, brief], "Windows environment");
            assert_eq!(child(&[], &set), [&theirs, brief], "profile");
        }
        let full = [("AGY_CLI_OSC7501_MESSAGES", "full")];
        assert_eq!(child(&full, &[]), [on, "AGY_CLI_OSC7501_MESSAGES=full"]);
        assert_eq!(child(&[], &full), [on, "AGY_CLI_OSC7501_MESSAGES=full"]);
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
            env: vec![("STACKADE_TEST_LIVE_CHILD".into(), "1".into())],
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
        if std::env::var_os("STACKADE_TEST_LIVE_CHILD").is_some() {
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
    fn bare(classify: Option<Classifier>, initial: Option<&str>) -> Session {
        bare_with(classify, initial, None)
    }

    /// `bare`, for a tab whose shell attests its marks with `nonce`.
    fn bare_with(classify: Option<Classifier>, initial: Option<&str>, nonce: Option<&str>) -> Session {
        Session {
            id: "t-bare".into(),
            process: OnceLock::new(),
            command: Mutex::new(CommandTrack::starting(classify.as_ref(), initial)),
            cwd: Mutex::new(None),
            output: Mutex::new(Output {
                buf: OutputBuffer::new(SCROLLBACK_BYTES, Resize { cols: 80, rows: 24 }),
                screen: ReflowScreen::new(24, 80),
                dsr: DsrFilter::default(),
                marks: Osc133Scanner::with_nonce(nonce.map(str::to_string)),
                attached: false,
                generation: 0,
                acked: 0,
                live_from: 0,
                asked: 0,
                taken_over: 0,
                taken_until: 0,
                exit: None,
                reader_done: false,
                startup_dsr_answered: true,
                faults: Faults::default(),
                fails: false,
            }),
            space: Condvar::new(),
            notify: tokio::sync::Notify::new(),
            input: mpsc::channel().0,
            unwritten: Arc::default(),
            control: Mutex::new(None),
            resizes: Turns::default(),
            pid: None,
            elevated: false,
            exited: Arc::new(AtomicBool::new(false)),
            exit_callback: Mutex::new(None),
            mark_callback: None,
            classify,
            frozen: Mutex::new(None),
        }
    }

    fn gh_classifier() -> Classifier {
        Arc::new(crate::watch::watch_for)
    }

    /// #434: in a tab with a nonce, only the shell's own attested marks move what it is doing and where it is. A remote
    /// shell's plain prompt marks, a directory report and a mark with another nonce leave it running where it was.
    #[test]
    fn a_nonce_tab_follows_only_its_shells_attested_marks() {
        const NONCE: &str = "0123456789abcdef0123456789abcdef";
        let s = bare_with(None, None, Some(NONCE));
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
        let plain = bare(None, None);
        assert_eq!(plain.shell_state(), None);
    }

    /// #607: what a development build's shell script said of its input keys (`StackadeInput`, `Q;<seq>;<state>`), which no
    /// script of StackADE's has since #608, moves nothing: the tab's state is its marks' alone, and nothing goes back to the shell.
    #[test]
    fn a_scripts_answer_to_an_input_key_moves_nothing_and_gets_no_key() {
        const NONCE: &str = "0123456789abcdef0123456789abcdef";
        let mut s = bare_with(None, None, Some(NONCE));
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        s.input = tx;
        let attested = |body: &str| format!("\x1b]633;{body};{NONCE}\x1b\\");
        s.ingest(
            format!(
                "{}{}{}",
                attested("P;StackadeInput=1"),
                attested("P;StackadeInputSeq=4"),
                attested("A")
            )
            .as_bytes(),
        );
        let at = (s.shell_state(), s.command_epoch());
        assert_eq!(at.0, Some(ShellState::Prompt));
        for state in ["ready", "inserted", "accepted"] {
            s.read(attested(&format!("Q;5;{state}")).as_bytes());
        }
        assert_eq!((s.shell_state(), s.command_epoch()), at);
        assert!(rx.try_recv().is_err(), "a key went to the shell");
        // What the person types goes on as it came, in order, a half-typed key and a focus report too.
        let typed = [&b"\x1b"[..], b"\x1b[I", b"\x1b[1;2R", b"ls\r"];
        for bytes in typed {
            s.write_input(bytes.to_vec());
        }
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), typed);
    }

    /// Review finding 1 of #434: a tab given a nonce whose shell never attests (its integration didn't load) keeps
    /// today's rules: any prompt mark moves it and any folder report is its directory, and it has no attested state.
    /// The shell's first attested mark ends that: what plain marks did before it counts for nothing after, and only an
    /// attested C counts as having run a command.
    #[test]
    fn a_nonce_tab_keeps_todays_rules_until_its_shell_attests() {
        const NONCE: &str = "0123456789abcdef0123456789abcdef";
        let s = bare_with(None, None, Some(NONCE));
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

    /// The watch is on from the command's line to its end, in whatever chunks they come, and the terminal shows
    /// everything meanwhile.
    #[test]
    fn a_secret_command_is_watched_from_its_line_to_its_end() {
        let s = bare(Some(gh_classifier()), None);
        s.ingest(b"$ ");
        assert!(!s.secret_now());
        s.ingest(&cat(&[E_GH_AUTH_TOKEN, C, b"gho_SECRET\r\n"]));
        assert!(s.secret_now());
        s.ingest(b"gho_MORE_SECRET\r\n");
        assert!(s.secret_now());
        s.ingest(&cat(&[b"gho_LAST\r\n", D_A, b"PS> "]));
        assert!(!s.secret_now());
        s.ingest(b"visible\r\n");
        assert!(!s.secret_now());
        let screen = s.peek(24).join("\n");
        for text in ["gho_SECRET", "gho_MORE_SECRET", "gho_LAST", "visible"] {
            assert!(screen.contains(text), "{screen}");
        }
    }

    /// The screen draws nothing of a 633, whole or cut between two reads, and the ring, which feeds the terminal, holds
    /// it whole.
    #[test]
    fn osc633_reaches_the_terminal_and_shows_nothing() {
        let s = bare(None, None);
        s.ingest(b"one \x1b]633;E;docker login -p hunter2\x1b");
        s.ingest(b"\\ two\r\n");
        assert_eq!(s.peek(24).join("\n").trim(), "one  two");
        let Pull::Data { bytes, .. } = s.pull(0, 4096) else {
            panic!("the ring is empty")
        };
        assert!(String::from_utf8_lossy(&bytes).contains("\x1b]633;E;docker login -p hunter2"));
    }

    const fn size(cols: u16, rows: u16) -> Resize {
        Resize { cols, rows }
    }

    /// What a terminal made anew is given, up to `live_from`: the pieces of the replay, each with the sizes before it.
    fn replayed(s: &Session, live_from: u64) -> Vec<(String, Vec<Resize>)> {
        let (mut at, mut all) = (0, vec![]);
        while at < live_from {
            let (Pull::Data { seq, bytes }, sizes) = s.pull_sized(at, 4096, true) else {
                panic!("the ring ends at {at}")
            };
            at = seq + bytes.len() as u64;
            all.push((String::from_utf8(bytes).unwrap(), sizes));
        }
        all
    }

    /// #745: a shell of the Sidebar Shell that grew there and then became a tab.
    #[test]
    fn a_replay_says_the_size_each_piece_was_written_for() {
        let s = bare(None, None);
        s.resize(36, 8).unwrap();
        s.ingest(b"small ");
        s.resize(36, 14).unwrap();
        s.resize(0, 0).unwrap();
        s.ingest(b"taller ");
        let (_, live_from) = s.attach();
        s.resize(183, 49).unwrap();
        s.ingest(b"tab");
        assert_eq!(
            replayed(&s, live_from),
            [
                ("small ".into(), vec![size(36, 8)]),
                ("taller ".into(), vec![size(36, 14)])
            ]
        );
        // Live output has the size the terminal gave itself, and comes whole, as every plain pull does.
        let (Pull::Data { bytes, .. }, sizes) = s.pull_sized(live_from, 4096, false) else {
            panic!("no live output")
        };
        assert_eq!((bytes.as_slice(), sizes), (&b"tab"[..], vec![]));
        let Pull::Data { bytes, .. } = s.pull(0, 4096) else {
            panic!("the ring is empty")
        };
        assert_eq!(bytes, b"small taller tab");
        let (pull, sizes) = s.pull_sized(16, 4096, true);
        assert!(matches!(pull, Pull::Idle) && sizes.is_empty());
    }

    /// #751: the panel was shorter for a moment, in the middle of its output and again after the last of it.
    #[test]
    fn a_size_that_no_output_was_written_for_is_told_when_it_was_shorter() {
        let s = bare(None, None);
        s.ingest(b"before ");
        s.resize(80, 9).unwrap();
        s.resize(80, 24).unwrap();
        s.ingest(b"after");
        for rows in [20, 12, 15, 36] {
            s.resize(60, rows).unwrap();
        }
        let (_, live_from) = s.attach();
        assert_eq!(
            replayed(&s, live_from),
            [
                ("before ".into(), vec![size(80, 24)]),
                ("after".into(), vec![size(80, 9), size(80, 24)])
            ]
        );
        assert_eq!(s.sizes_at(live_from), [size(60, 12), size(60, 36)]);
        // An administrator's terminal gives its size past the socket, so that can come first. It is one more size like the rest.
        s.resize(183, 49).unwrap();
        assert_eq!(s.sizes_at(live_from), [size(60, 12), size(183, 49)]);
    }

    /// The panel grew after its last output: no piece of the replay has that size, and live output starts with it.
    #[test]
    fn a_size_with_no_output_after_it_is_where_live_output_starts() {
        let s = bare(None, None);
        s.ingest(b"output");
        s.resize(36, 14).unwrap();
        let (_, live_from) = s.attach();
        assert_eq!(replayed(&s, live_from), [("output".into(), vec![size(80, 24)])]);
        assert_eq!(s.sizes_at(live_from), [size(36, 14)]);
        assert_eq!(s.sizes_at(live_from - 1), [size(80, 24)]);
    }

    #[test]
    fn a_reset_says_the_size_of_its_screen() {
        let s = bare(None, None);
        s.output.lock().unwrap().buf = OutputBuffer::new(4, size(80, 24));
        s.ingest(b"more than the ring holds");
        // The screen it is drawn from was as short as that already, so only the size it has now is told.
        s.resize(60, 9).unwrap();
        s.resize(60, 20).unwrap();
        for replay in [true, false] {
            let (Pull::Reset { seq, .. }, told) = s.pull_sized(0, 4096, replay) else {
                panic!("offset 0 is still in the ring")
            };
            assert_eq!((seq, told), (24, vec![size(60, 20)]));
        }
    }

    /// A session whose pty prints what `print` hands it, and what is written back to that pty.
    fn listened(cols: u16, rows: u16) -> (Session, mpsc::Receiver<Vec<u8>>) {
        let mut s = bare(None, None);
        let (tx, rx) = mpsc::channel();
        s.input = tx;
        s.resize(cols, rows).unwrap();
        (s, rx)
    }

    fn written(rx: &mpsc::Receiver<Vec<u8>>) -> Vec<String> {
        rx.try_iter().map(|b| String::from_utf8(b).unwrap()).collect()
    }

    /// #750: the Sidebar Shell grew while a command ran and was folded before it printed. ConPTY asks together with the
    /// output, and places what follows by the answer.
    #[test]
    fn a_question_with_no_window_is_answered_with_the_cursors_place() {
        let (s, rx) = listened(36, 8);
        for line in 1..=20 {
            s.read(format!("old {line}\r\n").as_bytes());
        }
        s.read(b"PS>");
        let (window, live) = s.attach();
        s.resume(live);
        s.resize(36, 14).unwrap();
        s.detach(window);
        // It stands in the middle of a chunk: what came before it moved the cursor, what comes after it doesn't count yet.
        s.read(b"late\r\n\x1b[6nmore\r\n\r\n");
        assert_eq!(written(&rx), ["\x1b[9;1R"]);
    }

    /// #750: the Sidebar Shell opened as a tab before it had filled its panel. Its long lines take fewer rows there, and the
    /// window's terminal has the prompt that much higher.
    #[test]
    fn a_question_after_a_new_width_is_answered_with_the_row_the_lines_leave() {
        let (s, rx) = listened(36, 14);
        s.read(format!("{}PS>", format!("{}\r\n", "x".repeat(100)).repeat(3)).as_bytes());
        s.resize(183, 49).unwrap();
        s.read(b"\x1b[6n");
        assert_eq!(written(&rx), ["\x1b[4;4R"]);
    }

    /// Lines `old 1` to `old {count}`, as a shell prints them.
    fn old(count: usize) -> String {
        (1..=count).map(|line| format!("old {line}\r\n")).collect()
    }

    /// vt100 can't wrap a line on a screen of one row: it panicked with the output's lock held, and took the app with it.
    #[test]
    fn no_size_stops_a_terminal() {
        let sizes = [(60, 1), (0, 1), (0, 0), (1, 1), (1, 14), (30, 1), (300, 100), (60, 14)];
        for enter in ["", "\x1b[?1049h\x1b[Hdrawing"] {
            let (s, rx) = listened(60, 14);
            s.read(format!("{}\r\n漢PS>{enter}", "x".repeat(100)).as_bytes());
            for (cols, rows) in sizes {
                s.resize(cols, rows).unwrap();
            }
            s.read(b"\x1b[?1049l\x1b[2;1H\x1b[J\x1b[6n");
            assert_eq!(written(&rx), ["\x1b[2;1R"]);
        }
        let (s, rx) = listened(60, 14);
        s.read(format!("{}\r\nPS>", "x".repeat(100)).as_bytes());
        for rows in [1, 14] {
            s.resize(60, rows).unwrap();
            s.read(b"\x1b[6n");
            assert_eq!(written(&rx), ["\x1b[1;4R"]);
        }
    }

    /// #748, as a person meets it: the window gets narrower over an emoji, or as low as one row, while a program prints. Nothing of
    /// it is a fault, so no screen starts again.
    #[test]
    fn wide_characters_at_the_edge_are_no_fault() {
        for text in ["漢", "👩‍👧", "🙂"] {
            for over in ["\x1b[K", "x", "漢", "\x1b[2J"] {
                let (s, rx) = listened(10, 4);
                s.read(format!("\x1b[9G{text}").as_bytes());
                for (cols, rows) in [(9, 4), (9, 1), (2, 1), (1, 1), (1, 4), (30, 1)] {
                    s.resize(cols, rows).unwrap();
                    s.read(
                        format!("\x1b[{cols}G{over}\x1b[{}G{over}{}\r", cols.max(2) - 1, text.repeat(40)).as_bytes(),
                    );
                }
                s.read(b"\x1b[2J\x1b[Hend\x1b[6n");
                assert_eq!(
                    (s.peek(30), written(&rx)),
                    (vec!["end".into()], vec!["\x1b[1;4R".into()])
                );
                assert!(lock(&s.output).faults.known.is_empty(), "{text}, {over:?}");
            }
        }
    }

    /// The same through the real pty. The program is this test's own binary. The ConPTY that StackADE ships passes a line that wraps
    /// on one row through as it is, which vt100 panics at, and Windows' own never does: with `target\debug` on the PATH, where the
    /// app's build puts `conpty.dll`, this runs with StackADE's.
    #[test]
    fn a_program_that_prints_wide_characters_survives_every_size() {
        const NAME: &str = "a_program_that_prints_wide_characters_survives_every_size";
        if std::env::var_os("STACKADE_TEST_WIDE_CHILD").is_some() {
            let mut out = std::io::stdout();
            for at in 0..60 {
                let text = ["漢字🙂", "👩‍👧a", "\x1b[K", "\r漢", "\r\n", "\x1b[1;9Hx"][at % 6];
                write!(out, "{}", text.repeat(20)).unwrap();
                out.flush().unwrap();
                std::thread::sleep(Duration::from_millis(10));
            }
            std::io::stdin().read_line(&mut String::new()).unwrap();
            println!("\x1b[2J\x1b[Hthe end");
            return;
        }
        let mut spec = env_spec(vec![("STACKADE_TEST_WIDE_CHILD".into(), "1".into())], vec![], None);
        spec.argv = vec![
            std::env::current_exe().unwrap().to_string_lossy().into_owned(),
            "--exact".into(),
            format!("pty::session::tests::{NAME}"),
            "--nocapture".into(),
        ];
        (spec.cols, spec.rows) = (20, 1);
        let s = Session::spawn("t-wide".into(), spec).unwrap();
        let wait = |what: &str, is: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(20);
            while !is() {
                assert!(Instant::now() < deadline, "{what}: {:?}", s.peek(30));
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait("no output", &|| s.counters().0 > 200);
        for (cols, rows) in [(9, 1), (2, 1), (1, 1), (1, 5), (17, 2), (8, 1), (80, 24)] {
            s.resize(cols, rows).unwrap();
            std::thread::sleep(Duration::from_millis(60));
        }
        s.write_input(b"\r".to_vec());
        wait("no end", &|| s.peek(30).iter().any(|row| row.starts_with("the end")));
        wait("no exit", &|| s.exit_code() == Some(0));
        assert!(lock(&s.output).faults.known.is_empty());
    }

    /// The socket's task panics, and the guard that detaches runs as it unwinds: a second panic there ends the whole app.
    #[test]
    fn a_window_can_go_after_a_panic() {
        let (s, rx) = listened(80, 24);
        let (window, _) = s.attach();
        std::thread::scope(|scope| {
            let holder = scope.spawn(|| {
                let _out = s.output.lock().unwrap();
                let _command = s.command.lock().unwrap();
                panic!("a panic of this test's own");
            });
            assert!(holder.join().is_err());
        });
        s.detach(window);
        // And come back: the terminal goes on.
        let (_, live) = s.attach();
        s.resume(live);
        s.read(b"\x1b]133;C\x07text");
        s.resize(60, 20).unwrap();
        s.write_input(b"x".to_vec());
        assert_eq!((s.peek(30), written(&rx)), (vec!["text".into()], vec!["x".into()]));
        assert!(s.command_running() && s.exit_code().is_none());
    }

    /// A terminal with its own threads over pipes of the test's, which is its program.
    struct Piped {
        session: Arc<Session>,
        prints: std::io::PipeWriter,
        typed: std::io::PipeReader,
        sizes: Arc<Mutex<Vec<Resize>>>,
        exits: mpsc::Sender<i32>,
        exited: mpsc::Receiver<i32>,
        /// What it printed so far, and where the window has read to.
        printed: Vec<u8>,
        read: u64,
    }

    struct Told(Arc<Mutex<Vec<Resize>>>);

    impl PtyControl for Told {
        fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
            self.0.lock().unwrap().push(size(cols, rows));
            Ok(())
        }
        fn close(&self) {}
    }

    fn piped(id: &str, on_mark: Option<MarkCallback>) -> Piped {
        let (reader, prints) = std::io::pipe().unwrap();
        let (typed, writer) = std::io::pipe().unwrap();
        let (exits, code) = mpsc::channel();
        let (ended, exited) = mpsc::channel();
        let sizes: Arc<Mutex<Vec<Resize>>> = Arc::default();
        let parts = PtyParts {
            reader: Box::new(reader),
            writer: Box::new(writer),
            control: Box::new(Told(sizes.clone())),
            wait: Box::new(move || code.recv().unwrap_or(-1)),
            pid: None,
            elevated: false,
        };
        let mut spec = env_spec(vec![], vec![], None);
        spec.on_mark = on_mark;
        spec.on_exit = Some(Box::new(move |code| _ = ended.send(code)));
        Piped {
            session: Session::over_for_tests(id.into(), spec, parts).unwrap(),
            prints,
            typed,
            sizes,
            exits,
            exited,
            printed: vec![],
            read: 0,
        }
    }

    impl Piped {
        /// Prints `text`, and waits until the window has it, byte for byte.
        fn prints(&mut self, text: &str) {
            self.prints.write_all(text.as_bytes()).unwrap();
            self.printed.extend(text.as_bytes());
            let mut got = vec![];
            let deadline = Instant::now() + Duration::from_secs(5);
            while got.len() < text.len() {
                assert!(Instant::now() < deadline, "{text:?} didn't come: {got:?}");
                match self.session.pull(self.read, 4096) {
                    Pull::Data { seq, bytes } => {
                        self.read = seq + bytes.len() as u64;
                        got.extend(bytes);
                    }
                    _ => std::thread::sleep(Duration::from_millis(2)),
                }
            }
            assert_eq!(String::from_utf8_lossy(&got), text);
        }

        /// The next `count` bytes that were typed into it.
        fn typed(&mut self, count: usize) -> String {
            let mut got = vec![0; count];
            self.typed.read_exact(&mut got).unwrap();
            String::from_utf8(got).unwrap()
        }

        fn fails_next(&self) {
            self.session.output.lock().unwrap().fails = true;
        }

        fn exits_with(self, code: i32) {
            drop(self.prints);
            self.exits.send(code).unwrap();
            assert_eq!(self.exited.recv_timeout(Duration::from_secs(5)), Ok(code));
            let deadline = Instant::now() + Duration::from_secs(5);
            while !matches!(self.session.pull(self.read, 4096), Pull::Exit(is) if is == code) {
                assert!(Instant::now() < deadline, "the window wasn't told of the exit");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }

    /// #748: a panic in the core's screen of a terminal ended the thread that reads it, and then the app with every terminal.
    #[test]
    fn a_fault_in_one_terminals_screen_ends_neither_it_nor_another() {
        type Fault = fn(&mut Piped);
        // What the new screen has of it, and in how many columns.
        let faults: [(&str, &str, usize, Fault); 4] = [
            ("output", "漢 in it ", 9, |one| one.prints("漢 in it ")),
            ("resize", "", 0, |one| one.session.resize(70, 20).unwrap()),
            ("peek", "", 0, |one| assert!(one.session.peek(30).is_empty())),
            ("reset", "", 0, |one| {
                // Its ring holds no more than that, so the window has to have the screen, and gets an empty one.
                {
                    let mut out = one.session.output.lock().unwrap();
                    out.buf = OutputBuffer::new(5, size(80, 24));
                    out.fails = false;
                }
                one.prints.write_all(b"longer").unwrap();
                while one.session.counters().0 < 6 {
                    std::thread::yield_now();
                }
                one.fails_next();
                let (Pull::Reset { seq, screen }, sizes) = one.session.pull_sized(0, 4096, true) else {
                    panic!("no reset")
                };
                assert_eq!((seq, sizes), (6, vec![size(80, 24)]));
                assert!(!String::from_utf8_lossy(&screen).contains("longer"));
                one.read = seq;
            }),
        ];
        for (name, left, width, fault) in faults {
            let (mut one, mut other) = (piped("t-one", None), piped("t-other", None));
            let (window, live) = one.session.attach();
            one.session.resume(live);
            one.prints("\x1b[?2004hbefore\r\n");
            other.prints("other ");
            one.fails_next();
            fault(&mut one);
            assert!(!one.session.output.lock().unwrap().fails, "{name}: no fault");

            // A new screen of the right size, which goes on with what comes, and what the program had set.
            one.prints("after");
            assert_eq!(one.session.peek(30), [format!("{left}after")], "{name}");
            assert!(one.session.bracketed_paste(), "{name}");
            one.session.resize(60, 20).unwrap();
            assert_eq!(size_of(&one.session), size(60, 20), "{name}");
            assert_eq!(one.sizes.lock().unwrap().last(), Some(&size(60, 20)), "{name}");
            one.session.write_input(b"ls\r".to_vec());
            assert_eq!(one.typed(3), "ls\r", "{name}");
            // The window goes, and the core answers where the cursor is.
            one.session.detach(window);
            one.prints.write_all(b"\x1b[6n").unwrap();
            let answer = format!("\x1b[1;{}R", width + 6);
            assert_eq!(one.typed(answer.len()), answer, "{name}");
            one.session.attach();
            one.exits_with(3);

            other.prints("goes on");
            assert_eq!(other.session.peek(30), ["other goes on"], "{name}");
            other.exits_with(0);
        }
    }

    /// What a read says behind the character with the fault holds: a mode is set only once, and the next read goes on with a
    /// sequence that this one cuts. The fault is vt100's own, which has no room for the Khmer sign U+17D8 on two columns.
    #[test]
    fn a_fault_takes_no_more_of_a_read_than_its_character() {
        let s = bare(None, None);
        s.resize(2, 5).unwrap();
        for _ in 0..3 {
            s.ingest("ab\u{17d8}\x1b[?2004h\u{17d8}c\x1b[3".as_bytes());
            assert!(!s.output.lock().unwrap().faults.known.is_empty(), "no fault");
            s.ingest(b"1md\x1b[?25l");
            assert_eq!(s.peek(5), ["cd"]);
            assert!(s.bracketed_paste());
            assert!(s.output.lock().unwrap().screen.screen().hide_cursor());
            s.ingest(b"\x1b[?2004l\x1b[?25h");
        }
        // Faults without end cost no more than a few tries, and what comes next is drawn.
        s.ingest("\u{17d8}".repeat(5000).as_bytes());
        s.ingest(b"\x1b[H\x1b[Jok");
        assert_eq!(s.peek(5), ["ok"]);
    }

    /// A program sets the rows it scrolls in once, so without them the answer stayed wrong however much it drew after a fault.
    #[test]
    fn after_a_fault_the_answer_is_right_once_the_program_draws_again() {
        for fault in ["", "\u{17d8}"] {
            let s = bare(None, None);
            s.resize(2, 6).unwrap();
            s.ingest(b"\x1b[2;4r\x1b[?6h");
            s.ingest(fault.as_bytes());
            assert_eq!(s.output.lock().unwrap().faults.known.is_empty(), fault.is_empty());
            // The last row it scrolls is the fourth.
            let answers = s.ingest(b"\x1b[9;1Ha\r\nb\x1b[6n");
            let answers: Vec<_> = answers.into_iter().map(Answer::bytes).collect();
            assert_eq!(answers, [b"\x1b[4;2R"], "{fault:?}");
        }
    }

    /// The marks go to the registry, whose lock every terminal's marks take: once a panic poisoned it, each of them panics there.
    #[test]
    fn a_fault_in_what_takes_the_marks_stops_no_terminals_output() {
        let registry = Arc::new(Mutex::new(()));
        let mark = |fails: bool| -> Option<MarkCallback> {
            let registry = registry.clone();
            Some(Box::new(move |_| {
                let _state = registry.lock().unwrap();
                assert!(!fails, "a fault of this test's own");
            }))
        };
        let (mut one, mut other) = (piped("t-one", mark(true)), piped("t-other", mark(false)));
        for terminal in [&mut one, &mut other] {
            for text in ["\x1b]133;A\x07PS>", "dir\x1b]133;C\x07\r\n", "\x1b]133;D;0\x07"] {
                terminal.prints(text);
            }
            assert_eq!(terminal.session.peek(30), ["PS>dir"]);
            // The session's own reading of them goes on too.
            let deadline = Instant::now() + Duration::from_secs(5);
            while terminal.session.command_epoch() < 3 {
                assert!(Instant::now() < deadline, "the marks stopped");
                std::thread::yield_now();
            }
        }
        one.exits_with(0);
        other.exits_with(1);
    }

    /// The resize to a size no window has is refused before the pty, the replay or the core's screen hear of it.
    #[test]
    fn a_size_larger_than_a_terminal_can_be_is_refused_and_changes_nothing() {
        let mut one = piped("t-one", None);
        one.prints("here");
        let too_large = [(2001, 24), (80, 1001), (u16::MAX, u16::MAX)];
        for (cols, rows) in too_large {
            let refused = one.session.resize(cols, rows).unwrap_err().to_string();
            assert_eq!(refused, "A terminal can have at most 2000 columns and 1000 rows.");
        }
        assert_eq!(size_of(&one.session), size(80, 24));
        assert_eq!(one.session.sizes_at(one.session.counters().0), [size(80, 24)]);
        assert!(one.sizes.lock().unwrap().is_empty());
        assert_eq!(one.session.peek(30), ["here"]);
        one.session.resize(2000, 1000).unwrap();
        assert_eq!(size_of(&one.session), size(2000, 1000));
        one.session.resize(80, 24).unwrap();
        one.exits_with(0);
        for (cols, rows) in too_large {
            let spec = SpawnSpec {
                argv: vec!["stackade-no-such-program".into()],
                cols,
                rows,
                ..env_spec(vec![], vec![], None)
            };
            let refused = Session::spawn("t-new".into(), spec).err().unwrap().to_string();
            assert_eq!(refused, "A terminal can have at most 2000 columns and 1000 rows.");
        }
    }

    /// #748: the row of a terminal whose program ended said Running for good after a fault anywhere on the exit's way to it.
    #[test]
    fn an_exit_reaches_the_row_past_a_fault() {
        use crate::registry::{Registry, Relaunch};
        use stackade_protocol::api::SessionState;
        struct Closes(bool);
        impl PtyControl for Closes {
            fn resize(&self, _: u16, _: u16) -> anyhow::Result<()> {
                Ok(())
            }
            fn close(&self) {
                assert!(!self.0, "a fault of this test's own");
            }
        }
        let relaunch = Relaunch {
            elevated: false,
            profile_id: "custom".into(),
            agent: None,
            cwd: "C:/work".into(),
            mode: None,
            name: "one".into(),
            preset: None,
        };
        // A wait that failed says -1.
        for (part, code) in [("wait", -1), ("close", 3), ("row", 3)] {
            let registry = Arc::new(Registry::new());
            let generation = registry.reserve("t-one", relaunch.clone());
            let mut spec = env_spec(vec![], vec![], None);
            let (row, again) = (registry.clone(), relaunch.clone());
            let faulty = AtomicBool::new(part == "row");
            spec.on_exit = Some(Box::new(move |code| {
                if faulty.swap(false, Ordering::SeqCst) {
                    // What `adopt` is handed runs under the registry's lock.
                    let fault = || panic!("a fault of this test's own");
                    row.adopt("t-one", again.clone(), "C:/work".into(), generation, fault);
                }
                row.mark_exited("t-one", generation, code);
            }));
            let parts = PtyParts {
                reader: Box::new(std::io::empty()),
                writer: Box::new(std::io::sink()),
                control: Box::new(Closes(part == "close")),
                wait: Box::new(move || {
                    assert!(part != "wait", "a fault of this test's own");
                    3
                }),
                pid: None,
                elevated: false,
            };
            let session = Session::over_for_tests("t-one".into(), spec, parts).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while registry.row("t-one").unwrap().state != (SessionState::Exited { code }) {
                assert!(Instant::now() < deadline, "{part}: the row still runs");
                std::thread::sleep(Duration::from_millis(5));
            }
            while !matches!(session.pull(0, 4096), Pull::Exit(told) if told == code) {
                assert!(Instant::now() < deadline, "{part}: no exit");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    /// The window's answer from the first row reads like F3 with a modifier, as from a cleared shell with a short prompt.
    #[test]
    fn an_answer_from_the_first_row_is_the_answer() {
        let (s, rx) = listened(60, 20);
        let (window, live) = s.attach();
        s.resume(live);
        s.read(b"> \x1b[6n");
        s.write_input(b"\x1b[1;3R".to_vec());
        assert_eq!(written(&rx), ["\x1b[1;3R"]);
        // With no question open it is the key.
        s.write_input(b"\x1b[1;3R".to_vec());
        assert_eq!(written(&rx), ["\x1b[1;3R"]);
        s.detach(window);
        s.attach();
        assert!(written(&rx).is_empty(), "the program was typed an answer to nothing");
    }

    /// The rows are those of the installed xterm 6.0.0 with `windowsPty` and topAnchor.ts, given the same text and sizes.
    #[test]
    fn a_question_after_a_full_screen_program_is_answered_for_the_shell_it_leaves() {
        const IN: &str = "\x1b[?1049h\x1b[Hdrawing";
        const OUT: &str = "\x1b[?1049l";
        let long = format!("{}\r\n", "x".repeat(100)).repeat(3);
        type Size = (u16, u16);
        let cases: [(Size, String, &[Size], &str, &str); 6] = [
            ((60, 20), old(30), &[(60, 8), (60, 22)], "", "\x1b[20;1R"),
            ((60, 20), old(30), &[(60, 8), (60, 18)], "", "\x1b[18;1R"),
            ((60, 14), long.clone(), &[(36, 14)], "", "\x1b[10;1R"),
            ((36, 14), long, &[(60, 14)], "", "\x1b[7;1R"),
            // Only the rows that went under this program come back.
            ((60, 20), old(30), &[(60, 8), (60, 20)], "again", "\x1b[20;1R"),
            ((60, 20), old(30), &[(60, 8)], "again", "\x1b[8;1R"),
        ];
        for (size, text, sizes, again, want) in cases {
            let (s, rx) = listened(size.0, size.1);
            s.read(format!("{text}{IN}").as_bytes());
            for &(cols, rows) in sizes {
                s.resize(cols, rows).unwrap();
            }
            assert_eq!(s.peek(100), ["drawing"]);
            if !again.is_empty() {
                s.read(format!("{OUT}{IN}").as_bytes());
                s.resize(60, 22).unwrap();
            }
            s.read(format!("{OUT}\x1b[6n").as_bytes());
            assert_eq!(written(&rx), [want], "{size:?} to {sizes:?} {again}");
        }
    }

    /// xterm takes each of these for the question, so the core counts them too: a window's answer to one goes through.
    #[test]
    fn a_question_in_another_spelling_is_one() {
        for asked in ["\x1b[06n", "\x1b[6;1n", "\u{9b}6n"] {
            let (s, rx) = listened(60, 20);
            s.read(format!("PS>{asked}").as_bytes());
            assert_eq!(written(&rx), ["\x1b[1;4R"], "{asked:?}");
            let (_, live) = s.attach();
            s.resume(live);
            s.read(format!("\r\n{asked}").as_bytes());
            assert!(written(&rx).is_empty());
            s.write_input(b"\x1b[2;1R".to_vec());
            assert_eq!(written(&rx), ["\x1b[2;1R"], "{asked:?}");
        }
    }

    /// `clear` empties the history. A program that prints it without end mustn't hold the output's lock for seconds.
    #[test]
    fn a_stream_of_cleared_histories_is_read_at_once() {
        let (s, rx) = listened(200, 50);
        s.read("x".repeat(20_000).as_bytes());
        let start = Instant::now();
        s.read(&b"\x1b[3J".repeat(4096));
        s.read(&b"\n\x1b[3J".repeat(1000));
        s.read(b"\r\x1b[6n");
        assert_eq!(written(&rx), ["\x1b[50;1R"]);
        assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    }

    /// What the window attached last is sent from `at` on, as one text.
    fn sent(s: &Session, at: u64) -> String {
        let Pull::Data { bytes, .. } = s.pull(at, 1 << 20) else {
            return String::new();
        };
        String::from_utf8(bytes).unwrap()
    }

    /// #750: a terminal made anew has old output to draw, and a question would wait behind it. The core answers until the window
    /// has drawn that much, and the window from there on. A question the core answered never reaches the window.
    #[test]
    fn a_question_while_the_window_replays_is_the_cores_and_the_next_one_the_windows() {
        let (s, rx) = listened(36, 8);
        s.read(b"one\r\ntwo\r\nPS>");
        let (window, live) = s.attach();
        s.resume(0);
        s.resize(36, 14).unwrap();
        s.read(b"\x1b[6necho");
        assert_eq!(written(&rx), ["\x1b[3;4R"]);
        // Most of it isn't all of it, and what a window that was replaced has drawn says nothing of this one.
        s.ack(live - 1);
        s.ack_from(window - 1, live);
        s.read(b"\x1b[6n");
        assert_eq!(written(&rx), ["\x1b[3;8R"]);

        s.ack(live);
        s.read(b"\x1b[6");
        s.read(b"n.");
        assert!(written(&rx).is_empty());
        assert_eq!(sent(&s, live), "echo\x1b[6n.");
        s.write_input(b"\x1b[3;8R".to_vec());
        assert_eq!(written(&rx), ["\x1b[3;8R"]);
        // The same answer from another window. The keys that look like one still go through.
        s.write_input(b"\x1b[3;8R".to_vec());
        s.write_input(b"\x1b[1;2R".to_vec());
        assert_eq!(written(&rx), ["\x1b[1;2R"]);
        s.detach(window);
        assert!(written(&rx).is_empty(), "nothing was left unanswered");
    }

    /// A window with nothing old to draw answers from the start, as it did.
    #[test]
    fn a_window_that_has_everything_answers_at_once() {
        let (s, rx) = listened(80, 24);
        for old in ["", "PS>"] {
            s.read(old.as_bytes());
            let (_, live) = s.attach();
            s.resume(live);
            s.read(b"\x1b[6n");
            assert!(written(&rx).is_empty());
            s.write_input(b"\x1b[24;1R".to_vec());
            assert_eq!(written(&rx).len(), 1);
        }
    }

    /// The socket drops, or another window attaches, before the window has answered: the core does, once, and an answer that
    /// still comes is a second one.
    #[test]
    fn a_question_the_window_never_answered_is_the_cores_again() {
        for replaced in [false, true] {
            let (s, rx) = listened(80, 24);
            let (window, live) = s.attach();
            s.resume(live);
            s.read(b"PS>\x1b[6n\x1b[6n");
            assert!(written(&rx).is_empty());
            s.write_input(b"\x1b[7;7R".to_vec());
            let answered = if replaced {
                s.attach().0
            } else {
                s.detach(window);
                window
            };
            assert_eq!(written(&rx), ["\x1b[7;7R", "\x1b[1;4R"]);
            s.write_input(b"\x1b[7;7R".to_vec());
            s.detach(window);
            s.detach(answered);
            assert!(written(&rx).is_empty());
        }
    }

    /// The tab is paused while the window has a question. ConPTY isn't stopped and waits for the answer, and one that never came would
    /// be typed into whatever runs when the window goes.
    #[test]
    fn a_paused_terminal_takes_the_answer_and_no_key() {
        let (s, rx) = listened(80, 24);
        let (window, live) = s.attach();
        s.resume(live);
        // As the socket passes input on (pty_ws.rs).
        let send = |from: u64, bytes: &str| {
            if s.takes_input(from, bytes.as_bytes()) {
                s.write_input_from(from, bytes.into());
            }
        };
        s.read(b"PS>\x1b[6n");
        *s.frozen.lock().unwrap() = Some(Frozen::nothing());
        for key in ["x", "\r", "\x1b[A", "\x1b[I"] {
            send(window, key);
        }
        send(window - 1, "\x1b[1;4R");
        assert!(written(&rx).is_empty(), "a paused terminal took a key");
        send(window, "\x1b[1;4R");
        assert_eq!(written(&rx), ["\x1b[1;4R"]);
        // F3 with a modifier, and an answer to nothing.
        send(window, "\x1b[1;4R");
        send(window, "\x1b[9;4R");
        assert!(written(&rx).is_empty());
        s.frozen.lock().unwrap().take();
        s.detach(window);
        s.attach();
        assert!(written(&rx).is_empty(), "the program was typed an answer to nothing");
    }

    /// The window's answer from the first row reads like F3 with a modifier. When it comes after the core has answered in the
    /// window's place, whichever way it comes, it is a second answer.
    #[test]
    fn a_late_answer_from_the_first_row_is_no_key() {
        const CORES: &str = "\x1b[1;3R";
        const LATE: &[u8] = b"\x1b[1;5R";
        let asked = || {
            let (s, rx) = listened(80, 24);
            let (window, live) = s.attach();
            s.resume(live);
            s.read(b"> \x1b[6n");
            (s, rx, window)
        };
        // From the connection that was replaced or is gone.
        for replaced in [true, false] {
            let (s, rx, window) = asked();
            if replaced {
                let (_, live) = s.attach();
                s.resume(live);
            } else {
                s.detach(window);
            }
            s.write_input_from(window, LATE.to_vec());
            assert_eq!(written(&rx), [CORES], "replaced: {replaced}");
        }
        // An administrator terminal's window writes past its socket, so nothing says which connection had the question.
        for replaced in [true, false] {
            let (s, rx, window) = asked();
            if replaced {
                s.attach();
            } else {
                s.detach(window);
            }
            s.write_input(LATE.to_vec());
            assert_eq!(written(&rx), [CORES], "administrator, replaced: {replaced}");
            // One question, one late answer: the next is the key.
            s.write_input(LATE.to_vec());
            assert_eq!(written(&rx).len(), 1, "administrator, replaced: {replaced}");
        }
        // The same window has reconnected, and only now gets to the question.
        let (s, rx, window) = asked();
        s.detach(window);
        let (window, _) = s.attach();
        s.write_input_from(window, LATE.to_vec());
        assert_eq!(written(&rx), [CORES]);
    }

    /// A key the person presses in the window that is there arrives, whatever the core answered before.
    #[test]
    fn f3_with_a_modifier_arrives_from_the_window_that_is_there() {
        const KEY: &str = "\x1b[1;2R";
        for administrator in [true, false] {
            let (s, rx) = listened(80, 24);
            let press = |from: u64| {
                if administrator {
                    s.write_input(KEY.into());
                } else {
                    s.write_input_from(from, KEY.into());
                }
            };
            let (window, live) = s.attach();
            s.resume(live);
            press(window);
            assert_eq!(written(&rx), [KEY]);
            // It goes with a question open, which it never answers: it has drawn everything when it is back.
            s.read(b"> \x1b[6n\x1b[6n");
            s.detach(window);
            assert_eq!(written(&rx).len(), 2);
            let (window, live) = s.attach();
            s.resume(0);
            s.ack_from(window, live);
            press(window);
            assert_eq!(written(&rx), [KEY], "administrator: {administrator}");
            s.detach(window);
            let (window, live) = s.attach();
            s.resume(live);
            press(window);
            assert_eq!(written(&rx), [KEY], "administrator: {administrator}");
        }
    }

    /// Two windows are connected and both draw the question. It is the last one's, whose answer is right for it.
    #[test]
    fn a_replaced_window_doesnt_answer_for_the_one_that_is_there() {
        let (s, rx) = listened(80, 24);
        let (old, live) = s.attach();
        s.resume(live);
        let (new, live) = s.attach();
        s.resume(live);
        s.read(b"> \x1b[6n");
        s.write_input_from(old, b"\x1b[7;3R".to_vec());
        assert!(written(&rx).is_empty());
        s.write_input_from(new, b"\x1b[1;3R".to_vec());
        s.write_input_from(old, b"x".to_vec());
        assert_eq!(written(&rx), ["\x1b[1;3R", "x"]);
    }

    /// ConPTY prints nothing before its first question is answered, whether a window is there or not.
    #[test]
    fn the_first_question_of_a_terminal_is_answered_with_its_first_place() {
        for window in [false, true] {
            let (s, rx) = listened(80, 24);
            s.output.lock().unwrap().startup_dsr_answered = false;
            if window {
                s.attach();
                s.resume(0);
            }
            s.read(b"\x1b[6n\x1b[c");
            if cfg!(windows) || !window {
                assert_eq!(written(&rx), ["\x1b[1;1R"], "window: {window}");
            }
        }
    }

    /// vim, or a harness, asks by itself. It gets what the window's terminal would say: the place on the screen it draws on, also
    /// where its scroll region begins lower and in origin mode.
    #[test]
    fn a_programs_own_question_is_answered_for_the_screen_it_draws_on() {
        let (s, rx) = listened(80, 24);
        s.read(b"one\r\ntwo\r\n\x1b[?1049h\x1b[H\x1b[5;9H\x1b[6n");
        assert_eq!(written(&rx), ["\x1b[5;9R"]);
        s.read(b"\x1b[3;12r\x1b[?6h\x1b[2;5H\x1b[6n");
        assert_eq!(written(&rx), ["\x1b[4;5R"]);
        s.read(b"\x1b[?6l\x1b[r\x1b[?1049l\x1b[6n");
        assert_eq!(written(&rx), ["\x1b[3;1R"]);
    }

    /// A pty that asks as it is resized, before the call is back.
    struct Asks(std::sync::Weak<Session>);

    impl PtyControl for Asks {
        fn resize(&self, _: u16, _: u16) -> anyhow::Result<()> {
            self.0.upgrade().unwrap().read(b"\x1b[6n");
            Ok(())
        }
        fn close(&self) {}
    }

    #[test]
    fn a_question_that_comes_with_the_resize_is_answered_for_the_new_size() {
        let (tx, rx) = mpsc::channel();
        let s = Arc::new_cyclic(|s| {
            let mut session = bare(None, None);
            session.control = Mutex::new(Some(Arc::new(Asks(s.clone()))));
            session.input = tx;
            session
        });
        s.read(&b"\r\n".repeat(30));
        s.resize(80, 9).unwrap();
        assert_eq!(written(&rx), ["\x1b[9;1R"]);
    }

    /// A pty that prints as it is resized, as ConPTY draws its screen again.
    struct Repaints(std::sync::Weak<Session>, bool);

    impl PtyControl for Repaints {
        fn resize(&self, _: u16, _: u16) -> anyhow::Result<()> {
            anyhow::ensure!(self.1, "the pty is gone");
            self.0.upgrade().unwrap().ingest(b"repaint");
            Ok(())
        }
        fn close(&self) {}
    }

    #[test]
    fn what_a_resize_prints_is_written_for_the_new_size() {
        for works in [true, false] {
            let s = Arc::new_cyclic(|s| {
                let mut session = bare(None, None);
                session.control = Mutex::new(Some(Arc::new(Repaints(s.clone(), works))));
                session
            });
            s.ingest(b"before ");
            assert_eq!(s.resize(100, 30).is_ok(), works);
            s.ingest(b" after");
            let live_from = s.attach().1;
            let pieces = replayed(&s, live_from);
            if works {
                let want = [
                    ("before ".into(), vec![size(80, 24)]),
                    ("repaint after".into(), vec![size(100, 30)]),
                ];
                assert_eq!(pieces, want);
            } else {
                // The program still has the size it had.
                assert_eq!(pieces, [("before  after".into(), vec![size(80, 24)])]);
            }
        }
    }

    /// A pty that takes each size only once the test says whether it can, as an administrator's helper that stopped reading.
    struct Slow {
        reached: mpsc::Sender<Resize>,
        works: Mutex<mpsc::Receiver<bool>>,
        has: Mutex<Vec<Resize>>,
    }

    impl PtyControl for Arc<Slow> {
        fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
            self.reached.send(size(cols, rows)).unwrap();
            anyhow::ensure!(self.works.lock().unwrap().recv().unwrap(), "the helper isn't reading");
            self.has.lock().unwrap().push(size(cols, rows));
            Ok(())
        }
        fn close(&self) {}
    }

    /// A session of 80 by 24 over a `Slow` pty, what it was asked for, and where to say whether it can.
    fn slow() -> (Session, Arc<Slow>, mpsc::Receiver<Resize>, mpsc::Sender<bool>) {
        let (reached, asked) = mpsc::channel();
        let (say, works) = mpsc::channel();
        let pty = Arc::new(Slow {
            reached,
            works: Mutex::new(works),
            has: Mutex::default(),
        });
        let mut s = bare(None, None);
        s.control = Mutex::new(Some(Arc::new(pty.clone())));
        (s, pty, asked, say)
    }

    fn size_of(s: &Session) -> Resize {
        let (rows, cols) = s.output.lock().unwrap().screen.screen().size();
        size(cols, rows)
    }

    /// Long enough for a call to get to where it waits.
    const A_MOMENT: Duration = Duration::from_millis(100);

    #[test]
    fn a_resize_that_fails_undoes_no_later_one() {
        for (first, second) in [(false, true), (true, false), (false, false), (true, true)] {
            let (s, pty, asked, say) = slow();
            std::thread::scope(|scope| {
                let one = scope.spawn(|| s.resize(100, 30));
                assert_eq!(asked.recv().unwrap(), size(100, 30));
                let two = scope.spawn(|| s.resize(120, 40));
                std::thread::sleep(A_MOMENT);
                // The program goes on printing meanwhile, and what the person types goes on.
                s.read(b"output");
                say.send(first).unwrap();
                assert_eq!(one.join().unwrap().is_ok(), first);
                say.send(second).unwrap();
                assert_eq!(two.join().unwrap().is_ok(), second);
            });
            let has = pty.has.lock().unwrap().last().copied().unwrap_or(size(80, 24));
            assert_eq!(size_of(&s), has, "{first}, {second}");
        }
    }

    /// Each waits a second for a helper that stopped reading, and a window being dragged sends one after the other.
    #[test]
    fn resizes_that_waited_behind_a_failed_one_leave_it_to_the_newest() {
        let (s, pty, asked, say) = slow();
        std::thread::scope(|scope| {
            let first = scope.spawn(|| s.resize(100, 30));
            asked.recv().unwrap();
            for cols in 101..=110 {
                let s = &s;
                scope.spawn(move || s.resize(cols, 30));
                std::thread::sleep(A_MOMENT / 5);
            }
            say.send(false).unwrap();
            assert!(first.join().unwrap().is_err());
            for _ in 0..10 {
                say.send(true).unwrap();
            }
        });
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), [size(110, 30)]);
        assert_eq!(*pty.has.lock().unwrap(), [size(110, 30)]);
        assert_eq!(size_of(&s), size(110, 30));
    }

    /// While the pty takes them, it gets every size: ConPTY's rows go by each one, as the window's terminal's do (#751).
    #[test]
    fn resizes_at_once_reach_the_pty_all_and_in_order() {
        let (s, pty, asked, say) = slow();
        std::thread::scope(|scope| {
            for cols in 100..=105 {
                let s = &s;
                scope.spawn(move || s.resize(cols, 30));
                std::thread::sleep(A_MOMENT / 5);
            }
            for _ in 0..6 {
                say.send(true).unwrap();
            }
        });
        let all: Vec<_> = (100..=105).map(|cols| size(cols, 30)).collect();
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), all);
        assert_eq!(*pty.has.lock().unwrap(), all);
        assert_eq!(size_of(&s), size(105, 30));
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
        let s = bare(Some(gh_classifier()), None);
        s.ingest(&cat(&[b"\x1b]633;E;docker login -u me -p hunter2\x1b\\", C]));
        assert_eq!(s.command_line().as_deref(), Some("docker login …"));
        assert!(s.quiet_ports(), "docker login is a login");
    }

    /// A shell that reports no command line has its watch from the foreground alone, which turns it on and off.
    #[test]
    fn a_foreground_reading_turns_a_secret_watch_on_and_off() {
        let s = bare(None, None);
        let secret = crate::watch::watch_for("gh auth token");
        assert!(s.set_watch(s.command_epoch(), secret));
        s.ingest(b"gho_SECRET\r\n");
        assert!(s.secret_now());
        assert!(s.set_watch(s.command_epoch(), Watch::default()));
        assert!(!s.secret_now());
    }

    #[test]
    fn a_watch_from_the_foreground_follows_the_epoch_and_yields_to_the_command_line() {
        let s = bare(Some(gh_classifier()), None);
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
        let argv = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        // An alias the line does not name: the line watch is plain, and the process is `gh auth token`.
        let s = bare(Some(gh_classifier()), None);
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
        let s = bare(Some(gh_classifier()), Some("gh auth token"));
        assert!(s.secret_now());
        s.ingest(b"gho_SECRET\r\n\x1b]133;A\x1b\\");
        assert!(!s.secret_now());
    }

    /// What a program that asks for the cursor gets with nothing on the screen: no output, so what was typed before it is
    /// all there was.
    const CURSOR: &str = "\x1b[1;1R";
    const QUERY: &str = "\x1b]7501;?\x07";

    /// The owner's word of 2026-12-31 (#785, #795): the second answer StackADE gives a program by itself.
    const STATUS_ANSWER: &str =
        "\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\";

    impl Piped {
        /// Prints `text`, and gives everything that was typed for it.
        fn typed_for(&mut self, text: &str) -> String {
            self.prints.write_all(text.as_bytes()).unwrap();
            self.prints.write_all(b"\x1b[6n").unwrap();
            let mut got = String::new();
            while !got.ends_with(CURSOR) {
                got += &self.typed(1);
            }
            got.truncate(got.len() - CURSOR.len());
            got
        }
    }

    /// #795. No window is attached here at all, as with a tab that isn't on screen.
    #[test]
    fn the_status_query_gets_one_fixed_answer_each_time() {
        let marks: Arc<Mutex<Vec<Mark>>> = Arc::default();
        let seen = marks.clone();
        let mut one = piped("t-asks", Some(Box::new(move |mark| seen.lock().unwrap().push(mark))));
        assert_eq!(one.typed_for(QUERY), STATUS_ANSWER);
        assert_eq!(one.typed_for("\x1b]7501;?\x1b\\"), STATUS_ANSWER);
        assert_eq!(one.typed_for(&QUERY.repeat(3)), STATUS_ANSWER.repeat(3));
        assert_eq!(
            one.typed_for(&format!("\x1b]7501;state=blocked:msg=aGk=\x07{QUERY}")),
            STATUS_ANSWER
        );
        for not in [
            "\x1b]7501;state=blocked:app=codex\x07",
            "\x1b]7501;??\x07",
            "\x1b]0;7501;?\x07",
        ] {
            assert_eq!(one.typed_for(not), "", "{not:?}");
        }
        // A program that prints whatever it is given asks nothing by it, so the two never go round.
        assert_eq!(one.typed_for(STATUS_ANSWER), "");
        assert!(!STATUS_ANSWER.contains(['\r', '\n']));
        assert!(marks.lock().unwrap().contains(&Mark::StatusQuery));
    }

    /// The window leaves the query to the core, also when it draws the saved output again: xterm.js knows no OSC 7501.
    #[test]
    fn a_window_changes_nothing_about_the_status_answer() {
        let mut one = piped("t-window", None);
        assert_eq!(one.typed_for(""), "", "ConPTY's first question is the core's");
        let (window, live) = one.session.attach();
        one.session.resume(live);
        one.prints(QUERY);
        assert_eq!(one.typed(STATUS_ANSWER.len()), STATUS_ANSWER);
        one.session.detach(window);
        assert_eq!(one.typed_for(""), "");
        one.session.attach();
        one.session.detach(window + 1);
        assert_eq!(one.typed_for(""), "", "drawing it again asks nothing");
    }

    /// A program asks and is gone, or a file is printed: what comes back then would stand on the shell's command line.
    #[test]
    fn a_shell_at_its_prompt_gets_no_status_answer() {
        let mut plain = piped("t-plain", None);
        assert_eq!(plain.typed_for(&format!("\x1b]133;A\x07{QUERY}")), "");
        assert_eq!(plain.typed_for(QUERY), "");
        assert_eq!(plain.typed_for(&format!("\x1b]133;C\x07{QUERY}")), STATUS_ANSWER);
        // In one read: the program that asked is gone by its end, though a next one runs.
        for gone in [
            format!("{QUERY}\x1b]133;D;0\x07{QUERY}\x1b]133;A\x07{QUERY}"),
            format!("\x1b]133;C\x07{QUERY}\x1b]133;D;0\x07"),
            format!("\x1b]133;C\x07{QUERY}\x1b]133;A\x07"),
            format!("\x1b]133;C\x07{QUERY}\x1b]133;D;0\x07\x1b]133;A\x07{QUERY}\x1b]133;C\x07"),
        ] {
            assert_eq!(plain.typed_for(&gone), "", "{gone:?}");
        }
        let next = format!("{QUERY}\x1b]133;D;0\x07\x1b]133;A\x07\x1b]133;C\x07{QUERY}");
        assert_eq!(plain.typed_for(&next), STATUS_ANSWER, "the next one's own");

        let (reader, prints) = std::io::pipe().unwrap();
        let (typed, writer) = std::io::pipe().unwrap();
        let (exits, code) = mpsc::channel::<i32>();
        let parts = PtyParts {
            reader: Box::new(reader),
            writer: Box::new(writer),
            control: Box::new(Told(Arc::default())),
            wait: Box::new(move || code.recv().unwrap_or(-1)),
            pid: None,
            elevated: false,
        };
        let mut spec = env_spec(vec![], vec![], None);
        spec.nonce = Some(SpawnNonce {
            value: "n0".into(),
            wslenv: None,
        });
        let mut attested = Piped {
            session: Session::over_for_tests("t-attests".into(), spec, parts).unwrap(),
            prints,
            typed,
            sizes: Arc::default(),
            exits,
            exited: mpsc::channel().1,
            printed: vec![],
            read: 0,
        };
        assert_eq!(attested.typed_for(&format!("\x1b]633;A;n0\x07{QUERY}")), "");
        // Another program's mark opens nothing.
        assert_eq!(attested.typed_for(&format!("\x1b]133;C\x07{QUERY}")), "");
        assert_eq!(attested.typed_for(&format!("\x1b]633;C;n0\x07{QUERY}")), STATUS_ANSWER);
        assert_eq!(attested.typed_for(&format!("\x1b]133;A\x07{QUERY}")), STATUS_ANSWER);
    }

    /// The answers wait in memory until the program reads them. One that asks without end and reads nothing gets no more
    /// than a few.
    #[test]
    fn a_program_that_never_reads_its_status_answers_gets_no_more() {
        let mut one = piped("t-flood", None);
        let queries = 50_000;
        let mut prints = one.prints.try_clone().unwrap();
        prints.write_all(QUERY.repeat(queries).as_bytes()).unwrap();
        let printed = (QUERY.len() * queries) as u64;
        while one.session.counters().0 < printed {
            std::thread::yield_now();
        }
        let got = one.typed_for("");
        let answers = got.matches(STATUS_ANSWER).count();
        assert_eq!(got, STATUS_ANSWER.repeat(answers), "whole answers only");
        // What the pipe itself holds, and a few that wait for it.
        assert!((1..5_000).contains(&answers), "{answers}");
        assert_eq!(
            one.typed_for(QUERY),
            STATUS_ANSWER,
            "it reads again, so it gets one again"
        );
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
