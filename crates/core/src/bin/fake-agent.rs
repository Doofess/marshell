//! A deterministic child process for tests. Not shipped to users.
//!   fake-agent print <text>        print text + newline, exit 0
//!   fake-agent echo                for each stdin line print "got:<line>"; "exit" quits
//!   fake-agent flood <bytes>       write <bytes> of 80-char lines, exit 0
//!   fake-agent full-screen <bytes> print "from before", then on the alternate screen flood <bytes> and draw; after one
//!                                  stdin line leave it and print "resume line", exit 0
//!   fake-agent cwd                 print the current directory, exit 0
//!   fake-agent spawn-child         start a sleeping grandchild, print "child:<pid>", sleep
//!   fake-agent sleep               sleep 60 s
//!   fake-agent auth|login ...      stand in for a CLI's sign-in command: sleep 60 s
//!   fake-agent sleep-then-exit <s> sleep <s> seconds, exit 0
//!   fake-agent exit <code>         exit with <code>
//!   fake-agent catch-ctrl-c <s>    print "catching", take Ctrl+C without dying (print "caught" at the first),
//!                                  exit 0 after <s> seconds
//!   fake-agent forge-end <s>       print launch end marks (633;P;StackadeEnd) with made-up secrets, then "forged",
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
//!   fake-agent capture-input <f>   read stdin raw, turn bracketed paste on (2004h), append every byte read to <f>
//!   fake-agent capture-input-plain <f>  like capture-input, but never turns bracketed paste on; prints "plain-ready"
//!   fake-agent follow <says> <f>   print whatever is written to <says> as it is, from its start on, for 60 s; read stdin
//!                                  raw meanwhile and append every byte read to <f>
//!   ssh-stackade-test <ssh args>   a copy under that name stands in for `ssh` (see `fake_ssh`)
//!   codex-versioned-stackade-test --version  a copy under that name prints "codex-cli 0.163.0", as a preset's own
//!                                  Codex program would; any other copy prints nothing for `--version`
//!   fake-agent --no-daemon <mode>  as <mode> alone: the flag StackADE starts a Codex with
//!   fake-agent hidden <program> <args>  run <program> on a console of its own with no window (Windows'
//!                                  CREATE_NO_WINDOW), as `Start-Process` runs one in another window; wait for it
use std::io::{BufRead, Read, Write};

/// Writes `total` bytes of 80-char lines, rounded up to whole lines.
fn flood(out: &mut impl Write, total: usize) {
    // Write whole 64 KiB chunks, not one line at a time: stdout is line-buffered, and
    // ~650k 80-byte console writes into ConPTY would measure this agent, not the pipeline.
    let mut line = [b'x'; 80];
    line[79] = b'\n';
    let lines_per_chunk = 64 * 1024 / line.len();
    let chunk = line.repeat(lines_per_chunk);
    let mut lines_left = total.div_ceil(line.len());
    while lines_left > 0 {
        let n = lines_left.min(lines_per_chunk);
        out.write_all(&chunk[..n * line.len()]).unwrap();
        lines_left -= n;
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

/// The `ssh` stand-in, when this program runs as a copy named `ssh-stackade-test`. Each run, whoever starts it, adds its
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
        .is_some_and(|stem| stem == "ssh-stackade-test")
    {
        return fake_ssh(&args, &mut out);
    }
    // A copy under this name stands in for a preset's own Codex program, which answers `--version` as Codex does. Every
    // other copy prints nothing for it, as tests of an unreadable version need.
    if args == ["--version"]
        && me
            .as_deref()
            .and_then(|p| p.file_stem())
            .is_some_and(|stem| stem == "codex-versioned-stackade-test")
    {
        writeln!(out, "codex-cli 0.163.0").unwrap();
        return;
    }
    // StackADE starts a Codex that takes it with `--no-daemon` before the mode's flags. A stand-in for Codex takes it
    // too: one that exited on it would leave its tab at the shell while a test posts the hooks of a running harness.
    let args = match args.split_first() {
        Some((first, rest)) if first == "--no-daemon" => rest,
        _ => &args[..],
    };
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
        Some("flood") => flood(&mut out, args[1].parse().unwrap()),
        Some("full-screen") => {
            write!(out, "from before\r\n\x1b[?1049h").unwrap();
            flood(&mut out, args[1].parse().unwrap());
            write!(out, "\x1b[2J\x1b[Hdrawn by the program").unwrap();
            out.flush().unwrap();
            std::io::stdin().lock().read_line(&mut String::new()).unwrap();
            write!(out, "\x1b[?1049lresume line\r\n").unwrap();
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
                write!(out, "\x1b]633;P;StackadeEnd={secret}\x07").unwrap();
            }
            write!(out, "\x1b]633;P;StackadeEnd=0f3a\x1b\\forged\r\n").unwrap();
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
        Some("follow") => {
            raw_stdin();
            let log = args[2].clone();
            std::thread::spawn(move || {
                let mut file = std::fs::OpenOptions::new().create(true).append(true).open(log).unwrap();
                let mut buf = [0u8; 256];
                let mut stdin = std::io::stdin().lock();
                while let Ok(n) = stdin.read(&mut buf)
                    && n > 0
                {
                    file.write_all(&buf[..n]).unwrap();
                    file.flush().unwrap();
                }
            });
            let mut told = 0;
            for _ in 0..6000 {
                let says = std::fs::read(&args[1]).unwrap_or_default();
                if says.len() > told {
                    out.write_all(&says[told..]).unwrap();
                    out.flush().unwrap();
                    told = says.len();
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        _ => eprintln!("unknown mode"),
    }
    out.flush().unwrap();
}
