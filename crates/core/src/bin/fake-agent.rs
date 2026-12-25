//! A deterministic child process for tests. Not shipped to users.
//!   fake-agent print <text>        print text + newline, exit 0
//!   fake-agent echo                for each stdin line print "got:<line>"; "exit" quits
//!   fake-agent flood <bytes>       write <bytes> of 80-char lines, exit 0
//!   fake-agent cwd                 print the current directory, exit 0
//!   fake-agent spawn-child         start a sleeping grandchild, print "child:<pid>", sleep
//!   fake-agent sleep               sleep 60 s
//!   fake-agent auth|login ...      stand in for a CLI's sign-in command: sleep 60 s
//!   fake-agent sleep-then-exit <s> sleep <s> seconds, exit 0
//!   fake-agent exit <code>         exit with <code>
//!   fake-agent catch-ctrl-c <s>    print "catching", take Ctrl+C without dying (print "caught" at the first),
//!                                  exit 0 after <s> seconds
//!   fake-agent forge-end <s>       print launch end marks (633;P;MarshellEnd) with made-up secrets, then "forged",
//!                                  sleep <s> seconds, exit 0
//!   fake-agent osc133              print the OSC 133 marks A, C and D;7, exit 0
//!   fake-agent folder <path>       report <path> as the shell's folder (OSC 9;9), sleep 60 s
//!   fake-agent emit <text>         print <text> as it is (escape sequences included, no line break), sleep 60 s
//!   fake-agent cmdline <text>      report <text> as the command line (633;E), mark C, sleep 2 s, mark D;0
//!   fake-agent secret-run <line> <out>  report <line> (633;E), mark C, print <out>, mark D and A, print "visible after"
//!   fake-agent tool-prompt <line> <prompt>  report <line> (633;E), mark C, print <prompt> with no line break, then
//!                                  three rows of other text, mark D and A
//!   fake-agent env-present <names> print "NAME=present" or "NAME=absent" for each name (never a value), exit 0;
//!                                  the names end at a "-c" word, where a launch line starts
//!   fake-agent logged <f> <who> <args>  append one JSON line to <f>: <who>, each of <args>, the value of
//!                                  NoDefaultCurrentDirectoryInExePath, whether its input, output and errors are the
//!                                  terminal's, its own file and its folder; then sleep 60 s when the last one is "stay"
//!   fake-agent read-keys <s>       read stdin raw as a harness does, print "keys-ready", then "read:<n>" for each read of
//!                                  <n> bytes as it comes, exit 0 <s> seconds after it read an Esc
//!   fake-agent capture-input <f>   read stdin raw, turn bracketed paste on (2004h), append every byte read to <f>
//!   fake-agent capture-input-plain <f>  like capture-input, but never turns bracketed paste on; prints "plain-ready"
//!   fake-agent attested-prompt <f> <nonce> [before|after|loud <program> <args> | unoffered | no-run | accept-silent |
//!                                  accept-redrawn <state>]
//!                                  stand in for a
//!                                  shell at its own prompt (#411, #450): read stdin raw, print the attested D mark, the
//!                                  offer of Marshell's input keys and the attested A with <nonce>, print
//!                                  "prompt-ready", and answer the input keys as Marshell's script does, reading the
//!                                  one-shot file `MARSHELL_INPUT_FILE` names (`InputShell`). Every other byte read, and
//!                                  "ran:<line>" for each line run, is appended to <f>. With "before", first start
//!                                  <program> and wait 2 s; with "after", print a second prompt 1.5 s later and start
//!                                  it just after that A; with "loud", first run <program> with its output on the
//!                                  terminal and wait for it to end; with "unoffered", offer no keys; with "no-run",
//!                                  log an accepted line but print nothing after it; with "accept-silent", run the
//!                                  line on the accept key without answering it, and log an abort key as "abort"; with
//!                                  "accept-redrawn", draw the prompt again on the accept key, then answer <state>
//!                                  (running the line on "accepted"), and log an abort key as "abort"
//!   ssh-marshell-test <ssh args>   a copy under that name stands in for `ssh` (see `fake_ssh`)
//!   codex-versioned-marshell-test --version  a copy under that name prints "codex-cli 0.163.0", as a preset's own
//!                                  Codex program would; any other copy prints nothing for `--version`
//!   fake-agent hidden <program> <args>  run <program> on a console of its own with no window (Windows'
//!                                  CREATE_NO_WINDOW), as `Start-Process` runs one in another window; wait for it
//!   fake-agent mcp <mode>        an MCP server over stdio, as the Doctor's probe meets it: ok (a banner line, a
//!                                  request to the client, two pages of tools; with FAKE_MCP_ECHO set it reports its
//!                                  environment's names as its instructions), notools, silent, exit3, garbage,
//!                                  refuse, flood (20 MiB of non-JSON lines), grandchild (after `initialize`, starts
//!                                  a sleeping grandchild, writes its pid to the file FAKE_MCP_PIDFILE, never answers)
use std::io::{BufRead, Read, Write};

/// The `attested-prompt` stand-in's line editor (#450): it offers Marshell's input keys at each attested prompt, and
/// answers them as Marshell's script for PowerShell does. Any other byte is the person's: it is logged, and goes on the
/// line (an Enter runs the line), so the query answers `no-buffer` while text waits there.
#[derive(Default)]
struct InputShell {
    nonce: String,
    /// Whether its prompts offer the keys (`unoffered`: they don't).
    offered: bool,
    /// Whether an accepted line runs and a new prompt follows (`no-run`: neither, as a shell slow to report).
    runs: bool,
    /// `accept-silent`: the accept key runs the armed line without answering, as a shell whose answer is lost, and an
    /// abort key is logged as `abort`.
    silent_accept: bool,
    /// `accept-redrawn <state>`: the accept key first draws the prompt again (an attested D with no code and the A, as
    /// PowerShell's `InvokePrompt` does inside one line editor), then answers `<state>`: `accepted` runs the armed line,
    /// any other answer leaves the line as it is. An abort key is logged as `abort`.
    redrawn_accept: Option<String>,
    /// The one-shot file (`MARSHELL_INPUT_FILE`).
    file: Option<std::path::PathBuf>,
    /// The answers' seq, the last one sent.
    seq: u64,
    line: String,
    armed: Option<String>,
    /// Bytes of an escape sequence not yet whole.
    pending: Vec<u8>,
}

impl InputShell {
    const QUERY: &'static [u8] = b"\x1b[20;6~";
    const INSERT: &'static [u8] = b"\x1b[21;6~";
    const ACCEPT: &'static [u8] = b"\x1b[23;6~";
    const ABORT: &'static [u8] = b"\x1b[24;6~";

    /// The attested `end` mark (D), the offer, and the attested A.
    fn prompt(&self, out: &mut impl Write, end: &str) {
        let n = &self.nonce;
        let mut text = format!("\x1b]633;{end};{n}\x1b\\");
        if self.offered {
            text += &format!(
                "\x1b]633;P;MarshellInput=1;{n}\x1b\\\x1b]633;P;MarshellInputSeq={};{n}\x1b\\",
                self.seq
            );
        }
        text += &format!("\x1b]633;A;{n}\x1b\\$ ");
        write!(out, "{text}").unwrap();
        out.flush().unwrap();
    }

    fn reply(&mut self, out: &mut impl Write, state: &str) {
        self.seq += 1;
        write!(out, "\x1b]633;Q;{};{state};{}\x1b\\", self.seq, self.nonce).unwrap();
        out.flush().unwrap();
    }

    /// Runs the line: logs it, marks C, and comes back to a prompt.
    fn run(&mut self, out: &mut impl Write, log: &mut impl Write) {
        let line = std::mem::take(&mut self.line);
        self.armed = None;
        writeln!(log, "ran:{line}").unwrap();
        log.flush().unwrap();
        if !self.runs {
            return;
        }
        write!(out, "\x1b]633;C;{}\x1b\\", self.nonce).unwrap();
        self.prompt(out, "D;0");
    }

    fn key(&mut self, key: &[u8], out: &mut impl Write, log: &mut impl Write) {
        match key {
            Self::QUERY => {
                let state = if self.line.is_empty() { "ready" } else { "no-buffer" };
                self.reply(out, state);
            }
            Self::INSERT => {
                self.armed = None;
                // Read and deleted whatever happens next, as the script does.
                let text = self.file.as_ref().and_then(|file| {
                    let text = std::fs::read_to_string(file).ok();
                    let _ = std::fs::remove_file(file);
                    text
                });
                let want = (self.seq + 1).to_string();
                match text.as_deref().and_then(|t| t.split_once('\n')) {
                    Some((seq, line)) if seq == want && self.line.is_empty() => {
                        self.line = line.to_string();
                        self.armed = Some(line.to_string());
                        self.reply(out, "inserted");
                    }
                    Some(_) if !self.line.is_empty() => self.reply(out, "no-buffer"),
                    _ => self.reply(out, "no-file"),
                }
            }
            Self::ACCEPT if self.redrawn_accept.is_some() => {
                self.prompt(out, "D;");
                let state = self.redrawn_accept.clone().unwrap_or_default();
                let armed = self.armed.take();
                self.reply(out, &state);
                if state == "accepted" && armed.as_deref() == Some(self.line.as_str()) {
                    self.run(out, log);
                }
            }
            Self::ACCEPT => match self.armed.take() {
                Some(armed) if armed == self.line => {
                    if self.silent_accept {
                        // The answer's seq is used all the same: it was lost, not never sent.
                        self.seq += 1;
                    } else {
                        self.reply(out, "accepted");
                    }
                    self.run(out, log);
                }
                // Nothing of the person's is on the line (Marshell holds their keys): the changed line goes, as the
                // script's accept takes it out, since no abort follows an accept.
                Some(_) => {
                    self.line.clear();
                    self.reply(out, "no-changed");
                }
                None => self.reply(out, "no-armed"),
            },
            Self::ABORT if self.silent_accept || self.redrawn_accept.is_some() => {
                writeln!(log, "abort").unwrap();
                log.flush().unwrap();
            }
            Self::ABORT => match self.armed.take() {
                Some(armed) if armed == self.line => {
                    self.line.clear();
                    self.reply(out, "aborted");
                }
                Some(_) => self.reply(out, "no-changed"),
                None => self.reply(out, "no-armed"),
            },
            // Another sequence (a reply to a query of the terminal's): logged, never on the line.
            other => {
                log.write_all(other).unwrap();
                log.flush().unwrap();
            }
        }
    }

    fn read(&mut self, bytes: &[u8], out: &mut impl Write, log: &mut impl Write) {
        for &b in bytes {
            if !self.pending.is_empty() || b == 0x1b {
                self.pending.push(b);
                // A CSI sequence ends at its final byte; anything else after ESC is one key.
                let whole = match self.pending.as_slice() {
                    [0x1b] => false,
                    [0x1b, b'['] => false,
                    [0x1b, b'[', .., last] => (0x40..=0x7e).contains(last),
                    _ => true,
                };
                if whole {
                    let key = std::mem::take(&mut self.pending);
                    self.key(&key, out, log);
                }
                continue;
            }
            log.write_all(&[b]).unwrap();
            log.flush().unwrap();
            if b == b'\r' {
                self.run(out, log);
            } else {
                self.line.push(b as char);
            }
        }
    }
}

/// Raw, unechoed input, so what the core types arrives byte for byte.
#[cfg(windows)]
fn raw_stdin() {
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> isize;
        fn SetConsoleMode(handle: isize, mode: u32) -> i32;
    }
    const STD_INPUT_HANDLE: u32 = -10i32 as u32;
    const ENABLE_VIRTUAL_TERMINAL_INPUT: u32 = 0x200;
    // SAFETY: both calls take plain values; a failure only leaves the console in line mode.
    unsafe { SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), ENABLE_VIRTUAL_TERMINAL_INPUT) };
}

/// Takes Ctrl+C instead of dying of it, and sets `caught` when one comes.
#[cfg(windows)]
fn catch_ctrl_c(caught: &'static std::sync::atomic::AtomicBool) {
    use std::sync::atomic::{AtomicPtr, Ordering};
    static FLAG: AtomicPtr<std::sync::atomic::AtomicBool> = AtomicPtr::new(std::ptr::null_mut());
    unsafe extern "system" fn handler(_event: u32) -> i32 {
        let flag = FLAG.load(Ordering::SeqCst);
        if !flag.is_null() {
            // SAFETY: FLAG only ever holds a pointer to a 'static AtomicBool.
            unsafe { (*flag).store(true, Ordering::SeqCst) };
        }
        1
    }
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    }
    FLAG.store(std::ptr::from_ref(caught).cast_mut(), Ordering::SeqCst);
    // SAFETY: clearing an inherited ignore flag, then adding a handler that only stores to a 'static atomic.
    unsafe {
        SetConsoleCtrlHandler(None, 0);
        SetConsoleCtrlHandler(Some(handler), 1);
    }
}

#[cfg(not(windows))]
fn catch_ctrl_c(caught: &'static std::sync::atomic::AtomicBool) {
    use std::sync::atomic::{AtomicPtr, Ordering};
    static FLAG: AtomicPtr<std::sync::atomic::AtomicBool> = AtomicPtr::new(std::ptr::null_mut());
    extern "C" fn handler(_signal: i32) {
        let flag = FLAG.load(Ordering::SeqCst);
        if !flag.is_null() {
            // SAFETY: FLAG only ever holds a pointer to a 'static AtomicBool.
            unsafe { (*flag).store(true, Ordering::SeqCst) };
        }
    }
    unsafe extern "C" {
        fn signal(signal: i32, handler: extern "C" fn(i32)) -> usize;
    }
    FLAG.store(std::ptr::from_ref(caught).cast_mut(), Ordering::SeqCst);
    // SAFETY: SIGINT (2) gets a handler that only stores to a 'static atomic.
    unsafe { signal(2, handler) };
}

#[cfg(not(windows))]
fn raw_stdin() {
    let _ = std::process::Command::new("stty").args(["raw", "-echo"]).status();
}

/// `text` as the shell integration escapes a command line in OSC 633;E.
fn escape_633(text: &str) -> String {
    let mut esc = String::new();
    for c in text.chars() {
        match c {
            '\\' => esc.push_str("\\\\"),
            ';' => esc.push_str("\\x3b"),
            c if (c as u32) < 0x20 => esc.push_str(&format!("\\x{:02x}", c as u32)),
            c => esc.push(c),
        }
    }
    esc
}

fn mcp_send(out: &mut impl Write, value: serde_json::Value) {
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}

/// A tool of the fake MCP server.
fn mcp_tool(name: &str, description: &str, meta: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": {"q": {"type": "string"}}},
        "_meta": meta,
    })
}

fn mcp(mode: &str, out: &mut impl Write) {
    use serde_json::{Value, json};
    match mode {
        "exit3" => std::process::exit(3),
        "garbage" => {
            mcp_send_raw(out, "hello");
            return;
        }
        "flood" => {
            let chunk = "this is not json, only a line of text to fill the pipe\n".repeat(1024);
            for _ in 0..(20 * 1024 * 1024 / chunk.len()) {
                if out.write_all(chunk.as_bytes()).and_then(|()| out.flush()).is_err() {
                    break;
                }
            }
            std::process::exit(0);
        }
        "ok" => mcp_send_raw(out, "fake mcp ready"),
        _ => {}
    }
    let mut lines = std::io::stdin().lock().lines().map_while(Result::ok);
    let mut grandchild_started = false;
    while let Some(line) = lines.next() {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = msg["id"].clone();
        match msg["method"].as_str() {
            Some("initialize") => match mode {
                "refuse" => mcp_send(
                    out,
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": "no"}}),
                ),
                "grandchild" if !grandchild_started => {
                    grandchild_started = true;
                    let me = std::env::current_exe().unwrap();
                    #[allow(clippy::zombie_processes)] // the probe must end it with the rest of the tree
                    let child = std::process::Command::new(me).arg("sleep").spawn().unwrap();
                    std::fs::write(std::env::var("FAKE_MCP_PIDFILE").unwrap(), child.id().to_string()).unwrap();
                }
                "silent" | "grandchild" => {}
                _ => {
                    if mode == "ok" {
                        mcp_send(out, json!({"jsonrpc": "2.0", "id": "s1", "method": "roots/list"}));
                        // The probe must answer a request from the server with "Method not found".
                        let reply =
                            lines.find_map(|l| serde_json::from_str::<Value>(&l).ok().filter(|v| v["id"] == "s1"));
                        if reply.is_none_or(|r| r["error"]["code"] != -32601) {
                            std::process::exit(9);
                        }
                    }
                    let instructions = if std::env::var_os("FAKE_MCP_ECHO").is_some() {
                        std::env::vars_os()
                            .map(|(k, _)| k.to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                            .join(",")
                    } else {
                        "Use it.".to_string()
                    };
                    let capabilities = if mode == "notools" {
                        json!({})
                    } else {
                        json!({"tools": {}})
                    };
                    mcp_send(
                        out,
                        json!({"jsonrpc": "2.0", "id": id, "result": {
                            "protocolVersion": "2025-06-18",
                            "capabilities": capabilities,
                            "serverInfo": {"name": "fake-mcp", "version": "0"},
                            "instructions": instructions,
                        }}),
                    );
                }
            },
            Some("tools/list") => {
                let result = if msg["params"]["cursor"].is_null() {
                    let alpha = mcp_tool("alpha", "First tool.\nMore.", json!({"anthropic/alwaysLoad": true}));
                    json!({"tools": [alpha], "nextCursor": "page2"})
                } else {
                    json!({"tools": [mcp_tool("beta", "Second tool.", json!({"anthropic/alwaysLoad": false}))]})
                };
                mcp_send(out, json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            _ => {}
        }
    }
}

fn mcp_send_raw(out: &mut impl Write, text: &str) {
    let _ = writeln!(out, "{text}");
    let _ = out.flush();
}

/// The `ssh` stand-in, when this program runs as a copy named `ssh-marshell-test`. Each run, whoever starts it, adds its
/// arguments as a line to `ssh-runs` beside it, so a test sees that nothing but the tab ran it. Then it waits for the
/// file `FAKE_SSH_GO` and `FAKE_SSH_WAIT_MS`, prints `FAKE_SSH_EMIT` as it is (the remote shell's reports), and stays
/// `FAKE_SSH_FOR_MS` (60 s).
fn fake_ssh(args: &[String], out: &mut impl Write) {
    if let Some(dir) = std::env::current_exe()
        .ok()
        .as_deref()
        .and_then(std::path::Path::parent)
    {
        let mut runs = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("ssh-runs"))
            .unwrap();
        writeln!(runs, "{}", args.join(" ")).unwrap();
    }
    let ms = |name: &str, default: u64| {
        std::time::Duration::from_millis(std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default))
    };
    // A remote shell takes a moment to log in before it reports anything: until the file `FAKE_SSH_GO` names exists
    // (at most 30 s), else `FAKE_SSH_WAIT_MS`.
    if let Some(go) = std::env::var_os("FAKE_SSH_GO") {
        let start = std::time::Instant::now();
        while !std::path::Path::new(&go).exists() && start.elapsed() < std::time::Duration::from_secs(30) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    std::thread::sleep(ms("FAKE_SSH_WAIT_MS", 0));
    write!(out, "{}", std::env::var("FAKE_SSH_EMIT").unwrap_or_default()).unwrap();
    out.flush().unwrap();
    std::thread::sleep(ms("FAKE_SSH_FOR_MS", 60_000));
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = std::io::stdout().lock();
    let me = std::env::current_exe().ok();
    if me
        .as_deref()
        .and_then(|p| p.file_stem())
        .is_some_and(|stem| stem == "ssh-marshell-test")
    {
        return fake_ssh(&args, &mut out);
    }
    // A copy under this name stands in for a preset's own Codex program, which answers `--version` as Codex does. Every
    // other copy prints nothing for it, as tests of an unreadable version need.
    if args == ["--version"]
        && me
            .as_deref()
            .and_then(|p| p.file_stem())
            .is_some_and(|stem| stem == "codex-versioned-marshell-test")
    {
        writeln!(out, "codex-cli 0.163.0").unwrap();
        return;
    }
    match args.first().map(String::as_str) {
        Some("print") => writeln!(out, "{}", args[1..].join(" ")).unwrap(),
        Some("hidden") => {
            let mut program = std::process::Command::new(&args[1]);
            program
                .args(&args[2..])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                // No window ever opens on the desktop: the console it gets is hidden.
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                program.creation_flags(CREATE_NO_WINDOW);
            }
            program.status().unwrap();
        }
        Some("echo") => {
            for line in std::io::stdin().lock().lines() {
                let line = line.unwrap();
                let line = line.trim();
                if line == "exit" {
                    break;
                }
                writeln!(out, "got:{line}").unwrap();
                out.flush().unwrap();
            }
        }
        Some("flood") => {
            let total: usize = args[1].parse().unwrap();
            // Write whole 64 KiB chunks, not one line at a time: stdout is line-buffered, and
            // ~650k 80-byte console writes into ConPTY would measure this agent, not the pipeline.
            let mut line = [b'x'; 80];
            line[79] = b'\n';
            let lines_per_chunk = 64 * 1024 / line.len();
            let chunk = line.repeat(lines_per_chunk);
            // Same bytes as before: `total` rounded up to whole lines.
            let mut lines_left = total.div_ceil(line.len());
            while lines_left > 0 {
                let n = lines_left.min(lines_per_chunk);
                out.write_all(&chunk[..n * line.len()]).unwrap();
                lines_left -= n;
            }
        }
        Some("env-present") => {
            for name in args[1..].iter().take_while(|a| a.as_str() != "-c") {
                let state = if std::env::var_os(name).is_some() {
                    "present"
                } else {
                    "absent"
                };
                writeln!(out, "{name}={state}").unwrap();
            }
        }
        Some("logged") => {
            use std::io::IsTerminal;
            let on_terminal = [
                std::io::stdin().is_terminal(),
                std::io::stdout().is_terminal(),
                std::io::stderr().is_terminal(),
            ];
            let line = serde_json::json!({
                "who": args[2], "args": args[3..], "lookup": std::env::var("NoDefaultCurrentDirectoryInExePath").ok(),
                "terminal": on_terminal, "program": std::env::current_exe().unwrap(),
                "folder": std::env::current_dir().unwrap(),
            });
            let mut log = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&args[1])
                .unwrap();
            log.write_all(format!("{line}\n").as_bytes()).unwrap();
            if args.last().is_some_and(|last| last == "stay") {
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
        }
        // Prints each named variable's value, then stays alive like `sleep`.
        Some("env-value") => {
            for name in &args[1..] {
                writeln!(out, "{name}={}", std::env::var(name).unwrap_or_default()).unwrap();
            }
            out.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        // The folder it was started in, then on a line of its own whatever it was given after "cwd" (a launch line's
        // `-c <line>`), so a test reads both where a process started and what it was told to run.
        Some("cwd") => {
            writeln!(out, "{}", std::env::current_dir().unwrap().display()).unwrap();
            writeln!(out, "given:{}", args[1..].join(" ")).unwrap();
        }
        Some("spawn-child") => {
            let me = std::env::current_exe().unwrap();
            #[allow(clippy::zombie_processes)] // the grandchild is meant to outlive us
            let child = std::process::Command::new(me).arg("sleep").spawn().unwrap();
            writeln!(out, "child:{}", child.id()).unwrap();
            out.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        Some("sleep" | "auth" | "login") => std::thread::sleep(std::time::Duration::from_secs(60)),
        Some("sleep-then-exit") => std::thread::sleep(std::time::Duration::from_secs(args[1].parse().unwrap())),
        Some("exit") => std::process::exit(args[1].parse().unwrap()),
        Some("catch-ctrl-c") => {
            // As a harness does: Ctrl+C stops a turn, not the program. Prints "catching", then "caught" once one comes.
            static CAUGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            catch_ctrl_c(&CAUGHT);
            write!(out, "catching\r\n").unwrap();
            out.flush().unwrap();
            let end = std::time::Instant::now() + std::time::Duration::from_secs(args[1].parse().unwrap());
            let mut told = false;
            while std::time::Instant::now() < end {
                if !told && CAUGHT.load(std::sync::atomic::Ordering::SeqCst) {
                    told = true;
                    write!(out, "caught\r\n").unwrap();
                    out.flush().unwrap();
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        Some("forge-end") => {
            // End marks a program could print: secrets it made up, and none at all.
            for secret in ["00000000000000000000000000000000", "0f3a", ""] {
                write!(out, "\x1b]633;P;MarshellEnd={secret}\x07").unwrap();
            }
            write!(out, "\x1b]633;P;MarshellEnd=0f3a\x1b\\forged\r\n").unwrap();
            out.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_secs(args[1].parse().unwrap()));
        }
        Some("osc133") => write!(out, "\x1b]133;A\x07$ \x1b]133;C\x07out\r\n\x1b]133;D;7\x1b\\").unwrap(),
        Some("folder") => {
            write!(out, "\x1b]9;9;{}\x1b\\", args[1]).unwrap();
            out.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        Some("emit") => {
            write!(out, "{}", args[1]).unwrap();
            out.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        Some("cmdline") => {
            // Like the PowerShell integration: report the typed line, mark C, run 2 s, mark D.
            // A literal backslash-n in the text stands for a newline.
            let text = args[1..].join(" ").replace("\\n", "\n");
            let esc = escape_633(&text);
            write!(out, "\x1b]633;E;{esc}\x1b\\\x1b]133;C\x07").unwrap();
            out.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_secs(2));
            write!(out, "\x1b]133;D;0\x07").unwrap();
        }
        Some("secret-run") => {
            // A shell running a secret command: report the line, mark C, print the secret, mark D and A, then
            // plain output. The pauses make the pieces separate reads, though the core must not depend on that.
            let pause = || std::thread::sleep(std::time::Duration::from_millis(400));
            write!(out, "$ \x1b]633;E;{}\x1b\\\x1b]133;C\x07", escape_633(&args[1])).unwrap();
            out.flush().unwrap();
            pause();
            write!(out, "{}\r\n", args[2]).unwrap();
            out.flush().unwrap();
            pause();
            write!(out, "\x1b]133;D;0\x07\x1b]133;A\x07").unwrap();
            out.flush().unwrap();
            pause();
            write!(out, "visible after\r\n").unwrap();
            out.flush().unwrap();
            pause();
        }
        Some("tool-prompt") => {
            // A shell running a tool that asks something: report the line, mark C, print <prompt> with no line
            // break, then three rows of other text, then mark D and A.
            let pause = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
            write!(out, "$ \x1b]633;E;{}\x1b\\\x1b]133;C\x07", escape_633(&args[1])).unwrap();
            out.flush().unwrap();
            pause(400);
            write!(out, "{}", args[2]).unwrap();
            out.flush().unwrap();
            pause(800);
            write!(out, "\r\nrow one\r\nrow two\r\nrow three\r\n").unwrap();
            out.flush().unwrap();
            pause(400);
            write!(out, "\x1b]133;D;0\x07\x1b]133;A\x07").unwrap();
            out.flush().unwrap();
            pause(400);
        }
        Some("read-keys") => {
            // As a harness reads the person's keys: raw, every byte its own, an Esc too. Says how many bytes each read
            // took, as it takes them, and exits on its own <s> seconds after an Esc: the time counts from the Esc, so a
            // loaded PC can't use it up before the Esc comes (#535). On this one thread, since it holds stdout for good:
            // a second thread could print only as the process ended, or not at all.
            let life = std::time::Duration::from_secs(args[1].parse().unwrap());
            raw_stdin();
            write!(out, "keys-ready\r\n").unwrap();
            out.flush().unwrap();
            let mut buf = [0u8; 256];
            let mut stdin = std::io::stdin().lock();
            while let Ok(n) = stdin.read(&mut buf) {
                if n == 0 {
                    break;
                }
                write!(out, "read:{n}\r\n").unwrap();
                out.flush().unwrap();
                if buf[..n] == *b"\x1b" {
                    std::thread::sleep(life);
                    break;
                }
            }
        }
        Some(mode @ ("capture-input" | "capture-input-plain")) => {
            raw_stdin();
            // The plain mode never asks for bracketed paste; it says "plain-ready" once its input is raw.
            if mode == "capture-input-plain" {
                write!(out, "plain-ready").unwrap();
            } else {
                write!(out, "[?2004h").unwrap();
            }
            out.flush().unwrap();
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&args[1])
                .unwrap();
            let mut buf = [0u8; 256];
            let mut stdin = std::io::stdin().lock();
            while let Ok(n) = stdin.read(&mut buf) {
                if n == 0 {
                    break;
                }
                file.write_all(&buf[..n]).unwrap();
                file.flush().unwrap();
            }
        }
        Some("attested-prompt") => {
            raw_stdin();
            let nonce = &args[2];
            let how = args.get(3).map(String::as_str);
            let start = || {
                #[allow(clippy::zombie_processes)] // the test stops it by its pid, with the session's tree
                let child = std::process::Command::new(&args[4])
                    .args(&args[5..])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .unwrap();
                child.id()
            };
            if how == Some("before") {
                start();
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
            if how == Some("loud") {
                // Its output reaches the terminal, as a harness's does; it has ended before the prompt.
                std::process::Command::new(&args[4])
                    .args(&args[5..])
                    .stdin(std::process::Stdio::null())
                    .status()
                    .unwrap();
            }
            let mut shell = InputShell {
                nonce: nonce.clone(),
                offered: how != Some("unoffered"),
                runs: how != Some("no-run"),
                silent_accept: how == Some("accept-silent"),
                redrawn_accept: args.get(4).filter(|_| how == Some("accept-redrawn")).cloned(),
                file: std::env::var_os("MARSHELL_INPUT_FILE").map(std::path::PathBuf::from),
                ..InputShell::default()
            };
            shell.prompt(&mut out, "D;0");
            if how == Some("after") {
                // A later prompt, as after a command whose C mark was lost, then the program it left running.
                std::thread::sleep(std::time::Duration::from_millis(1500));
                shell.prompt(&mut out, "D;0");
                start();
            }
            write!(out, "prompt-ready").unwrap();
            out.flush().unwrap();
            let mut log = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&args[1])
                .unwrap();
            let mut buf = [0u8; 256];
            let mut stdin = std::io::stdin().lock();
            while let Ok(n) = stdin.read(&mut buf) {
                if n == 0 {
                    break;
                }
                shell.read(&buf[..n], &mut out, &mut log);
            }
        }
        Some("mcp") => mcp(args.get(1).map_or("ok", String::as_str), &mut out),
        _ => eprintln!("unknown mode"),
    }
    out.flush().unwrap();
}
