//! Test helper for `tests/session.rs`: a GUI program (Windows subsystem, so it starts on no console) that opens no window
//! and can put itself on another process's console (#536).
//!
//!   gui-marshell-test sleep   does nothing for 60 s
//!   gui-marshell-test         reads one command per line from stdin and answers each with one line, until stdin ends:
//!                             "attach <pid>" joins the console process <pid> is on and "free" leaves it. The answer is
//!                             the pids on this program's console, as the console itself lists them ("" for none), or
//!                             "err <message>".
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use std::io::{BufRead, Write};

    unsafe extern "system" {
        fn AttachConsole(pid: u32) -> i32;
        fn FreeConsole() -> i32;
        fn GetConsoleProcessList(pids: *mut u32, len: u32) -> u32;
    }
    if std::env::args().nth(1).as_deref() == Some("sleep") {
        std::thread::sleep(std::time::Duration::from_secs(60));
        return;
    }
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { return };
        let done = match line.strip_prefix("attach ").map(|pid| pid.parse::<u32>()) {
            // SAFETY: the call takes a plain value, and its result is read.
            Some(pid) => unsafe { AttachConsole(pid.expect("a pid")) },
            // SAFETY: the call takes nothing, and its result is read.
            None => unsafe { FreeConsole() },
        };
        let answer = if done == 0 {
            format!("err {}", std::io::Error::last_os_error())
        } else {
            let mut pids = [0u32; 64];
            // SAFETY: `pids` is writable for the length given. A longer list writes nothing and returns its length.
            let count = unsafe { GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32) } as usize;
            let pids: Vec<String> = pids.iter().take(count).map(u32::to_string).collect();
            pids.join(" ")
        };
        writeln!(out, "{answer}").unwrap();
        out.flush().unwrap();
    }
}

#[cfg(not(windows))]
fn main() {}
