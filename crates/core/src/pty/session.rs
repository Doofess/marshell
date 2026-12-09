use super::buffer::{MAX_UNACKED, OutputBuffer, SCROLLBACK_BYTES, peek_rows};
use super::dsr::{DSR_REPLY, DsrFilter};
use super::elevated::{self, HostLauncher, PtyControl};
use super::freeze::{self, FreezeError, Frozen};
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
use std::sync::{Arc, Condvar, Mutex};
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
}

/// A start's nonce (`SpawnSpec::nonce`), and what carries it into a WSL distro.
#[derive(Clone, PartialEq, Eq)]
pub struct SpawnNonce {
    pub value: String,
    /// For a WSL tab, the entry (`MARSHELL_NONCE/u`) that goes at the end of the `WSLENV` the child really gets, after
    /// every other step (`apply_env`): portable-pty lays the registry's `Environment` values over Marshell's own at each
    /// spawn, so a value the person set with `setx` while Marshell runs is only known there.
    pub wslenv: Option<String>,
}

impl std::fmt::Debug for SpawnNonce {
    // Never in a log or a panic message: the value is the whole of the check.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SpawnNonce(..)")
    }
}

/// What the guarded write (`Session::write_at_prompt`) reads of a session, under the lock it writes under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptReading {
    /// The last change of what the shell is doing was an attested A (#434's nonce). False for any other state, and for
    /// a tab whose shell has never attested its marks (the old rules).
    pub at_prompt: bool,
    /// When the core read the shell's first attested mark (`Mark::Attested`). None before it.
    pub attested_at: Option<SystemTime>,
    /// When the core read the shell's latest attested A, or its first attested mark until one comes: the clocks are
    /// anchored anew at each (#411, fix round 3, finding 2). None before the first attested mark.
    pub anchored_at: Option<SystemTime>,
    /// The system clock when this reading was taken: with `since_anchored`, it tells whether the clock was set since
    /// `anchored_at`, which would move every start time against it.
    pub read_at: SystemTime,
    /// How long since `attested_at`, on the monotonic clock.
    pub since_attested: Option<Duration>,
    /// How long since `anchored_at`, on the monotonic clock.
    pub since_anchored: Option<Duration>,
    /// The earliest the first attested mark read on the clock as set at any attested A since (`attested_at` until one
    /// comes): a clock set back that an A saw keeps it early after the clock is set right (#411, fix round 3, review).
    pub first_earliest: Option<SystemTime>,
    /// The shell asked for bracketed paste (DECSET 2004) after its latest attested A, and the screen still has it on
    /// (`Osc133Scanner::paste_since_prompt`).
    pub bracketed: bool,
    pub exited: bool,
    pub frozen: bool,
    /// A WSL tab, whose Linux processes Windows can't see.
    pub wsl: bool,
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

/// Whether a line typed since the shell's last attested C may still be at its prompt or waiting in the console's input
/// (#411): the guarded write refuses while one may, since its Enter would run that text with its own, or its paste would
/// follow a typed-ahead line into whatever that line starts.
#[derive(Debug, Default)]
struct TypedSince {
    /// Lines typed and ended with Enter (`\r` or `\n` after other input), across writes, that the shell hasn't yet
    /// said it ran: each attested C takes one off. An Enter on an empty line counts nothing, as it runs nothing.
    lines: usize,
    /// Input that counts as typed (`Session::write_input`) came after the last Enter: a line still being typed.
    tail: bool,
}

impl TypedSince {
    /// Counts what a write puts on the line.
    fn add(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            if matches!(byte, b'\r' | b'\n') {
                if self.tail {
                    self.lines += 1;
                    self.tail = false;
                }
            } else {
                self.tail = true;
            }
        }
    }

    fn pending(&self) -> bool {
        self.lines > 0 || self.tail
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
/// WSL tab's nonce entry at the end of `WSLENV` (`SpawnNonce::wslenv`).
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
    if let Some(entry) = spec.nonce.as_ref().and_then(|nonce| nonce.wslenv.as_deref()) {
        // The person's entries first, whichever layer brought them.
        let own = cmd
            .get_env("WSLENV")
            .map(|v| v.to_string_lossy().into_owned())
            .unwrap_or_default();
        let own = own.trim_end_matches(':');
        let joined = if own.is_empty() {
            entry.to_string()
        } else {
            format!("{own}:{entry}")
        };
        cmd.env("WSLENV", joined);
    }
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
    /// When the core read the shell's first attested mark (#411): what started before it is the shell's own start.
    attested_at: Option<SystemTime>,
    /// `attested_at` on the monotonic clock, read with it.
    attested_mono: Option<Instant>,
    /// When the core read the shell's latest attested A, or its first attested mark until one comes, on both clocks
    /// (#411, fix round 3, finding 2): a clock set since an earlier one refuses only until the shell's next prompt.
    anchored_at: Option<(SystemTime, Instant)>,
    /// The earliest the first attested mark read on the clock as set at any attested A (`PromptReading::first_earliest`).
    first_earliest: Option<SystemTime>,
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
    /// What was typed since the shell last ran a command (#411). Held while a write is sent (`write_input`), so the
    /// guarded write's check and its paste can't fall either side of a keystroke. Taken after `command`, never before.
    typed: Mutex<TypedSince>,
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
                marks: Osc133Scanner::with_nonce(spec.nonce.take().map(|nonce| nonce.value)),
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
            typed: Mutex::new(TypedSince::default()),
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
                Mark::Executed => {
                    // An attested C: the shell took one line typed with Enter (#411), the oldest. Never a plain C, which
                    // anyone can print.
                    if track.attested {
                        let mut typed = self.typed.lock().unwrap();
                        typed.lines = typed.lines.saturating_sub(1);
                    }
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
                        // Only an attested A: a plain one comes before the shell attests, or from anyone after.
                        if track.attested {
                            let now = (SystemTime::now(), Instant::now());
                            track.anchored_at = Some(now);
                            // The first mark on the clock as it is set now; kept at its earliest, so a clock set back
                            // and right again still counts.
                            let first_now = track
                                .attested_mono
                                .and_then(|mono| now.0.checked_sub(now.1.saturating_duration_since(mono)));
                            track.first_earliest = match (track.first_earliest, first_now) {
                                (Some(kept), Some(now)) => Some(kept.min(now)),
                                (kept, now) => kept.or(now),
                            };
                        }
                    }
                }
                Mark::CommandStart => {}
                // From the shell's first attested mark, only its attested marks count: what plain ones said before is
                // forgotten, a reading taken before is stale, and only an attested C counts as a command run.
                Mark::Attested => {
                    track.attested = true;
                    let now = (SystemTime::now(), Instant::now());
                    track.attested_at = Some(now.0);
                    track.attested_mono = Some(now.1);
                    track.anchored_at = Some(now);
                    track.first_earliest = Some(now.0);
                    track.state = ShellState::Unknown;
                    track.ever_executed = false;
                    track.epoch += 1;
                }
                // A remote shell's directory is not this PC's: it never becomes the current one.
                Mark::Notify(_) | Mark::Progress(_) | Mark::Bell | Mark::HarnessEnd(_) | Mark::Remote(_) => {}
                Mark::Cwd(path) => *self.cwd.lock().unwrap() = Some(PathBuf::from(path)),
            }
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

    /// Every write to the terminal comes here: keys from the window, the token routes, the guarded write. Anything but a
    /// reply to a query the shell or ConPTY sent (`reports::is_query_reply`: a cursor position or status report, device
    /// attributes) counts as typed (`TypedSince`), set before the bytes go and under the lock the guarded write checks it
    /// under. A focus or mouse report counts too: readline never asks for one, and it lands on readline's line.
    pub fn write_input(&self, bytes: Vec<u8>) {
        let mut typed = self.typed.lock().unwrap();
        if !crate::server::reports::is_query_reply(&bytes) {
            typed.add(&bytes);
        }
        let _ = self.input.send(bytes);
        drop(typed);
    }

    /// Types `text` and presses Enter, only if `check` passes on the shell's prompt as read now (#411, ADR 0007): the
    /// text as one bracketed paste, then Enter (`\r`) as a write of its own. The reading, `check` and both writes run
    /// under the lock the shell's marks are folded under, so no mark that comes meanwhile is taken before the write.
    ///
    /// `check` may read the process list (`shell_tree`), which takes no lock of this session's, and must not
    /// take any other lock or wait: the reader thread waits for it. `text` must hold no control character (the caller
    /// checks), so it can't end the paste early.
    ///
    /// Once `check` passes, anything typed since the shell's last attested C (`TypedSince`, this write's own earlier
    /// line too) refuses with `typed()`: it may still be on the line. That is read under the lock every write is sent
    /// under, and the paste and Enter go before it is let go, so no keystroke lands between them.
    pub fn write_at_prompt<E>(
        &self,
        check: impl FnOnce(&PromptReading) -> Result<(), E>,
        typed: impl FnOnce() -> E,
        text: &str,
    ) -> Result<(), E> {
        let track = self.command.lock().unwrap();
        // The output lock after the command lock: nothing takes them the other way round (`ingest` drops the output
        // lock before it folds the marks).
        let mono = Instant::now();
        let reading = PromptReading {
            at_prompt: track.attested && track.state == ShellState::Prompt,
            attested_at: track.attested_at,
            anchored_at: track.anchored_at.map(|(at, _)| at),
            read_at: SystemTime::now(),
            // Both from one reading of the monotonic clock, so their difference is the time from the first mark to the
            // anchor exactly.
            since_attested: track.attested_mono.map(|at| mono.saturating_duration_since(at)),
            since_anchored: track.anchored_at.map(|(_, at)| mono.saturating_duration_since(at)),
            first_earliest: track.first_earliest,
            bracketed: self.paste_since_prompt(),
            exited: self.exited.load(Ordering::SeqCst),
            frozen: self.is_frozen(),
            wsl: self.wsl,
        };
        check(&reading)?;
        let mut since = self.typed.lock().unwrap();
        if since.pending() {
            return Err(typed());
        }
        let mut paste = b"\x1b[200~".to_vec();
        paste.extend_from_slice(text.as_bytes());
        paste.extend_from_slice(b"\x1b[201~");
        // Sent as `write_input` sends, under the lock it already holds: one line, typed until the shell's C.
        since.lines += 1;
        let _ = self.input.send(paste);
        let _ = self.input.send(b"\r".to_vec());
        drop(since);
        drop(track);
        Ok(())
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

    /// Whether the shell asked for bracketed paste since its latest attested A, in the order the bytes came
    /// (`Osc133Scanner::paste_since_prompt`), and the screen still has it on (#411). A mode left on from before the
    /// prompt is stale, and a form of the sequence the scanner doesn't read can only make this false.
    fn paste_since_prompt(&self) -> bool {
        let out = self.output.lock().unwrap();
        out.marks.paste_since_prompt() && out.screen.screen().bracketed_paste()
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
        });
        apply_env(&mut cmd, &spec);
        assert_eq!(wslenv(&cmd).as_deref(), Some("FROM_SETX/p"));
        assert!(!format!("{:?}", spec.nonce).contains("0123"));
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
            typed: Mutex::new(TypedSince::default()),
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

    /// #411: the guarded write sees the shell's prompt only when the last state change was an attested A, with when the
    /// core read the shell's first attested mark; it writes nothing when the check refuses, and otherwise the text as
    /// one bracketed paste and Enter as a write of its own.
    #[test]
    fn a_write_at_the_prompt_needs_an_attested_a_and_sends_a_paste_then_enter() {
        const NONCE: &str = "0123456789abcdef0123456789abcdef";
        let dir = tempfile::tempdir().unwrap();
        let mut s = bare_with(&dir.path().join("n.cast"), None, None, Some(NONCE));
        let (tx, rx) = mpsc::channel();
        s.input = tx;
        let seen = |s: &Session| {
            let mut reading = None;
            let _ = s.write_at_prompt(
                |r: &PromptReading| {
                    reading = Some(*r);
                    Err(())
                },
                || (),
                "x",
            );
            reading.unwrap()
        };
        // Plain marks: the old rules, no attested prompt.
        s.ingest(b"\x1b]133;D;0\x1b\\\x1b]133;A\x1b\\$ ");
        assert!(!seen(&s).at_prompt);
        let before = std::time::SystemTime::now();
        s.ingest(format!("\x1b]633;D;0;{NONCE}\x1b\\\x1b]633;A;{NONCE}\x1b\\\x1b[?2004h$ ").as_bytes());
        let reading = seen(&s);
        assert!(reading.at_prompt);
        assert!(reading.attested_at.is_some_and(|at| at >= before));
        assert!(reading.bracketed);
        assert!(rx.try_recv().is_err(), "a refused check wrote");
        // A D alone leaves the prompt; an attested C ends it, and only the next attested A brings it back.
        s.ingest(format!("\x1b]633;D;0;{NONCE}\x1b\\").as_bytes());
        assert!(seen(&s).at_prompt);
        s.ingest(format!("\x1b]633;C;{NONCE}\x1b\\").as_bytes());
        assert!(!seen(&s).at_prompt);
        // The first attested mark (the D) anchors the clocks, and the attested A after it anew; until the next attested
        // A they stay there.
        assert!(reading.anchored_at.is_some_and(|at| Some(at) >= reading.attested_at));
        std::thread::sleep(Duration::from_millis(30));
        s.ingest(b"\x1b]133;A\x1b\\remote$ ");
        assert!(!seen(&s).at_prompt);
        assert_eq!(seen(&s).anchored_at, reading.anchored_at, "a plain A anchors nothing");
        let before_a = std::time::SystemTime::now();
        s.ingest(format!("\x1b]633;D;0;{NONCE}\x1b\\\x1b]633;A;{NONCE}\x1b\\$ ").as_bytes());
        let again = seen(&s);
        assert!(again.at_prompt);
        // The first attested mark's time stays the one the core first read, and the clocks are anchored anew at each
        // attested A (fix round 3, finding 2): a clock set since is read against the latest prompt.
        assert_eq!(again.attested_at, reading.attested_at);
        assert!(again.anchored_at.is_some_and(|at| at >= before_a));
        assert!(again.since_anchored < again.since_attested);
        // With the clock not set, the first mark read at each attested A is the first reading, give or take a tick.
        let (first, earliest) = (again.attested_at.unwrap(), again.first_earliest.unwrap());
        let apart = first
            .duration_since(earliest)
            .or_else(|e| Ok::<_, ()>(e.duration()))
            .unwrap();
        assert!(apart < Duration::from_millis(100), "{apart:?}");
        s.write_at_prompt(|_: &PromptReading| Ok::<(), ()>(()), || (), "cd 'C:\\x'")
            .unwrap();
        assert_eq!(rx.try_recv().unwrap(), b"\x1b[200~cd 'C:\\x'\x1b[201~".to_vec());
        assert_eq!(rx.try_recv().unwrap(), b"\r".to_vec());
        assert!(rx.try_recv().is_err());
    }

    /// #411, fix round 2, finding 1: bracketed paste counts only when the shell asked for it after its latest attested
    /// A, as readline does each time it reads a line. A mode left on by a harness that was killed, or by a printed
    /// `ESC[?2004h`, before that A is stale: PSReadLine never asks for it, and would take the paste's keys as typed.
    #[test]
    fn bracketed_paste_counts_only_when_asked_for_since_the_latest_attested_prompt() {
        const NONCE: &str = "0123456789abcdef0123456789abcdef";
        let dir = tempfile::tempdir().unwrap();
        let s = bare_with(&dir.path().join("n.cast"), None, None, Some(NONCE));
        let bracketed = |s: &Session| {
            let mut seen = None;
            let _ = s.write_at_prompt(
                |r: &PromptReading| {
                    seen = Some(r.bracketed);
                    Err(())
                },
                || (),
                "x",
            );
            seen.unwrap()
        };
        let mark = |s: &Session, m: &str| s.ingest(format!("\x1b]633;{m};{NONCE}\x1b\\").as_bytes());
        // Asked for after the A, in the same chunk as it and in a later one.
        s.ingest(format!("\x1b]633;D;0;{NONCE}\x1b\\\x1b]633;A;{NONCE}\x1b\\\x1b[?2004h$ ").as_bytes());
        assert!(bracketed(&s));
        mark(&s, "C");
        mark(&s, "D;0");
        mark(&s, "A");
        s.ingest(b"\x1b[?1;2004h");
        assert!(bracketed(&s));
        // Left on from before the latest A: the screen still says so, the shell never asked again.
        s.ingest(b"\x1b[?2004h");
        mark(&s, "C");
        mark(&s, "D;0");
        mark(&s, "A");
        assert!(s.bracketed_paste(), "the screen keeps the mode");
        assert!(!bracketed(&s));
        // Before the A in the same chunk.
        s.ingest(format!("\x1b[?2004h\x1b]633;D;0;{NONCE}\x1b\\\x1b]633;A;{NONCE}\x1b\\$ ").as_bytes());
        assert!(!bracketed(&s));
        // Turned off since, split across two reads.
        s.ingest(b"\x1b[?2004h");
        assert!(bracketed(&s));
        s.ingest(b"\x1b[?20");
        s.ingest(b"04l");
        assert!(!bracketed(&s));
    }

    /// #411, review finding 1: whatever was typed since the shell's last attested C may still be on its line, where
    /// Marshell's Enter would run it, so the guarded write refuses until the shell runs a line again. Only an attested C
    /// after an Enter clears it: not a redraw (an A), not a plain C, and not a C read after more was typed past the
    /// Enter, which waits on the next prompt's line. A reply to the shell's or ConPTY's own query is no typing.
    #[test]
    fn text_typed_since_the_shells_last_command_holds_the_guarded_write() {
        const NONCE: &str = "0123456789abcdef0123456789abcdef";
        let dir = tempfile::tempdir().unwrap();
        let mut s = bare_with(&dir.path().join("n.cast"), None, None, Some(NONCE));
        let (tx, rx) = mpsc::channel();
        s.input = tx;
        let mark = |s: &Session, marks: &[&str]| {
            for m in marks {
                s.ingest(format!("\x1b]633;{m};{NONCE}\x1b\\").as_bytes());
            }
        };
        let write = |s: &Session| {
            let wrote = s.write_at_prompt(|_: &PromptReading| Ok::<(), &str>(()), || "typed", "cd x");
            while rx.try_recv().is_ok() {}
            wrote
        };
        s.ingest(b"\x1b[?2004h");
        mark(&s, &["D;0", "A"]);
        s.write_input(b"\x1b[1;1R\x1b[?1;2c\x1b[>0;276;0c\x1b[0n".to_vec());
        assert_eq!(write(&s), Ok(()));
        // Its own line, until the shell runs it.
        assert_eq!(write(&s), Err("typed"));
        mark(&s, &["C", "D;0", "A"]);
        assert_eq!(write(&s), Ok(()));
        mark(&s, &["C", "D;0", "A"]);
        // The person's half-typed line survives a redraw and a C anyone can print.
        s.write_input(b"rm -rf ".to_vec());
        assert_eq!(write(&s), Err("typed"));
        mark(&s, &["D;0", "A"]);
        s.ingest(b"\x1b]133;C\x1b\\");
        assert_eq!(write(&s), Err("typed"));
        s.write_input(b"\r".to_vec());
        mark(&s, &["C", "D;0", "A"]);
        assert_eq!(write(&s), Ok(()));
        mark(&s, &["C", "D;0", "A"]);
        // Typed ahead past the Enter before its C was read: on the next prompt's line.
        s.write_input(b"ls\r".to_vec());
        s.write_input(b"rm -rf ".to_vec());
        mark(&s, &["C", "D;0", "A"]);
        assert_eq!(write(&s), Err("typed"));
    }

    /// #411, fix round 2, finding 3: only a reply to a query the shell or ConPTY sent (a cursor position or status
    /// report, device attributes) leaves the line alone. Any other report the terminal sends (focus, the mouse, a colour
    /// or mode reply) reaches readline's line when readline never asked for it, so it counts as typed.
    #[test]
    fn a_report_nobody_at_the_prompt_asked_for_counts_as_typed() {
        const NONCE: &str = "0123456789abcdef0123456789abcdef";
        for report in [
            &b"\x1b[I"[..],
            b"\x1b[O",
            b"\x1b[<35;10;5M",
            b"\x1b[<64;10;5M",
            b"\x1b[<0;10;5m",
            b"\x1b]11;rgb:1e1e/1e1e/1e1e\x07",
            b"\x1b[?2004;1$y",
            b"\x1b[1;1R\x1b[I",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let s = bare_with(&dir.path().join("n.cast"), None, None, Some(NONCE));
            s.ingest(format!("\x1b]633;D;0;{NONCE}\x1b\\\x1b]633;A;{NONCE}\x1b\\").as_bytes());
            s.write_input(report.to_vec());
            assert_eq!(
                s.write_at_prompt(|_: &PromptReading| Ok::<(), &str>(()), || "typed", "cd x"),
                Err("typed"),
                "{report:?}"
            );
        }
    }

    /// #411, fix round 2, finding 2: each line typed waits for an attested C of its own. Two lines typed ahead, in one
    /// write or key by key, are not run by the first one's C: the second may still be waiting in the console's input,
    /// where Marshell's paste would follow it into whatever it starts.
    #[test]
    fn each_line_typed_ahead_waits_for_a_c_of_its_own() {
        const NONCE: &str = "0123456789abcdef0123456789abcdef";
        let dir = tempfile::tempdir().unwrap();
        let mut s = bare_with(&dir.path().join("n.cast"), None, None, Some(NONCE));
        let (tx, rx) = mpsc::channel();
        s.input = tx;
        let ran_one = |s: &Session| {
            for m in ["C", "D;0", "A"] {
                s.ingest(format!("\x1b]633;{m};{NONCE}\x1b\\").as_bytes());
            }
        };
        let write = |s: &Session| {
            let wrote = s.write_at_prompt(|_: &PromptReading| Ok::<(), &str>(()), || "typed", "cd x");
            while rx.try_recv().is_ok() {}
            wrote
        };
        s.ingest(format!("\x1b]633;D;0;{NONCE}\x1b\\\x1b]633;A;{NONCE}\x1b\\").as_bytes());
        assert_eq!(write(&s), Ok(()));
        ran_one(&s);
        // Two lines in one write.
        s.write_input(b"ls\rssh box\r".to_vec());
        ran_one(&s);
        assert_eq!(write(&s), Err("typed"));
        ran_one(&s);
        assert_eq!(write(&s), Ok(()));
        ran_one(&s);
        // Two lines key by key, an empty Enter and a line ending `\r\n` between them, which run nothing.
        for key in [&b"l"[..], b"s", b"\r", b"\r", b"s", b"sh box", b"\r\n"] {
            s.write_input(key.to_vec());
        }
        ran_one(&s);
        assert_eq!(write(&s), Err("typed"));
        ran_one(&s);
        assert_eq!(write(&s), Ok(()));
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
