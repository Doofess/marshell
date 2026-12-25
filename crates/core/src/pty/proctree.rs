//! Windows process tree helpers over Toolhelp: who a session's processes are, and what runs in front.

use super::{ShellTree, TreeProcess};
use crate::profiles::detect::program_name;
use std::collections::HashMap;
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

/// A chain longer than this is a loop made by reused pids, not a real tree.
const MAX_DEPTH: usize = 32;

/// A handle that closes itself.
pub(super) struct Owned(pub(super) HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle is valid and nothing else closes it.
        unsafe { CloseHandle(self.0) };
    }
}

// SAFETY: a kernel handle is only a number the kernel looks up; any thread may use or close it.
unsafe impl Send for Owned {}
// SAFETY: as above.
unsafe impl Sync for Owned {}

pub(super) fn snapshot(flags: u32) -> Option<Owned> {
    // SAFETY: process id 0 means every process; the result is checked.
    let handle = unsafe { CreateToolhelp32Snapshot(flags, 0) };
    (handle != INVALID_HANDLE_VALUE).then_some(Owned(handle))
}

/// (pid, parent pid, exe file name) of every process. `None` if the snapshot cannot be taken.
fn processes() -> Option<Vec<(u32, u32, String)>> {
    let snap = snapshot(TH32CS_SNAPPROCESS)?;
    // SAFETY: an all-zero PROCESSENTRY32W is valid (plain integers and arrays).
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: `snap` is a valid snapshot and `entry` has its size set.
    let mut more = unsafe { Process32FirstW(snap.0, &mut entry) } != 0;
    if !more {
        return None;
    }
    let mut out = Vec::new();
    while more {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        out.push((
            entry.th32ProcessID,
            entry.th32ParentProcessID,
            String::from_utf16_lossy(&entry.szExeFile[..len]),
        ));
        // SAFETY: as above.
        more = unsafe { Process32NextW(snap.0, &mut entry) } != 0;
    }
    Some(out)
}

/// When the process started. `Ok(None)` if it is gone. `Err` if it exists but cannot be queried,
/// such as a process running as administrator.
fn creation_time(pid: u32) -> Result<Option<u64>, ()> {
    // SAFETY: the result is checked; the handle is closed by `Owned`.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return match std::io::Error::last_os_error().raw_os_error() {
            Some(code) if code == ERROR_ACCESS_DENIED as i32 => Err(()),
            _ => Ok(None),
        };
    }
    let handle = Owned(handle);
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: `handle` is a valid process handle; the four pointers are valid FILETIMEs.
    let ok = unsafe { GetProcessTimes(handle.0, &mut created, &mut exited, &mut kernel, &mut user) } != 0;
    // The process exists but cannot be timed, so it cannot be told apart from a reused pid.
    if !ok {
        return Err(());
    }
    Ok(Some(
        (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime),
    ))
}

/// `root` and every process it started. A child counts only if it did not start before its parent (they can share a clock tick), so a
/// process whose recorded parent pid was reused by one of ours is left alone. A child that is gone
/// is skipped. `None` if `root` or a child cannot be queried, so the tree is never frozen in part.
pub(super) fn descendants(root: u32) -> Option<Vec<u32>> {
    descendants_in(&processes()?, root)
}

/// One read of the process list, to ask for several trees without listing the processes again.
pub(super) struct Processes(Vec<(u32, u32, String)>);

impl Processes {
    pub(super) fn read() -> Option<Processes> {
        processes().map(Processes)
    }

    /// `descendants` of `root` as `(pid, exe file name)`.
    pub(super) fn tree(&self, root: u32) -> Option<Vec<(u32, String)>> {
        let pids = descendants_in(&self.0, root)?;
        Some(
            pids.into_iter()
                .map(|pid| {
                    let name = self
                        .0
                        .iter()
                        .find(|(p, _, _)| *p == pid)
                        .map_or_else(String::new, |(_, _, n)| n.clone());
                    (pid, name)
                })
                .collect(),
        )
    }

    /// The first program of `foreground_chain_pids`: what `root` itself runs.
    pub(super) fn outermost(&self, root: u32) -> Option<u32> {
        chain_in(&self.0, root)?.first().map(|(pid, _, _)| *pid)
    }
}

/// `root`'s program and every process it started, and every process those started (`descendants`, `root` left out),
/// each with its parent and when it started, read in the same query that placed it in the tree. `None` when the tree
/// can't be read whole. Blocking.
pub(super) fn shell_tree(root: u32) -> Option<ShellTree> {
    let procs = processes()?;
    let tree = tree_in(&procs, root)?;
    let root_exe = procs.iter().find(|(pid, _, _)| *pid == root)?.2.clone();
    let root_started = tree.get(&root).and_then(|born| system_time(*born));
    // A process whose parent has exited (`cmd /c start /b ssh box`) drops out of the tree but still reads the console.
    // One that can't be opened can't be placed, and counts as on another console: a system process would otherwise
    // refuse every write. So does one that has joined no console: every GUI program would. That leaves out a program
    // still joining this one, if the tree lost it too: it can't be told from one that joins right after this read.
    let others_on_console = console_host(root).map(|host| {
        procs
            .iter()
            .filter(|(pid, _, _)| *pid != root && *pid != host && !tree.contains_key(pid))
            .filter(|(pid, _, _)| console_host(*pid) == Some(host))
            .count()
    });
    let processes = procs
        .into_iter()
        .filter(|(pid, _, _)| *pid != root)
        .filter_map(|(pid, parent, exe)| {
            tree.get(&pid).map(|born| TreeProcess {
                pid,
                parent,
                exe,
                started: system_time(*born),
            })
        })
        .collect();
    Some(ShellTree {
        root_exe,
        root_started,
        processes,
        others_on_console,
    })
}

fn descendants_in(procs: &[(u32, u32, String)], root: u32) -> Option<Vec<u32>> {
    Some(tree_in(procs, root)?.into_keys().collect())
}

/// `descendants_in`, each pid with its creation time.
fn tree_in(procs: &[(u32, u32, String)], root: u32) -> Option<HashMap<u32, u64>> {
    let mut tree: HashMap<u32, u64> = HashMap::from([(root, creation_time(root).ok()??)]);
    loop {
        let mut grew = false;
        for &(pid, parent, _) in procs {
            if pid == parent || tree.contains_key(&pid) {
                continue;
            }
            let Some(&parent_born) = tree.get(&parent) else {
                continue;
            };
            if let Some(born) = creation_time(pid).ok()?
                && born >= parent_born
            {
                tree.insert(pid, born);
                grew = true;
            }
        }
        if !grew {
            return Some(tree);
        }
    }
}

/// True for the console host a pseudoconsole starts beside its shell. It is never what a user runs.
fn is_console_host(exe: &str) -> bool {
    let name = exe.to_lowercase();
    name == "conhost.exe" || name == "openconsole.exe"
}

/// The programs running under `root` as `(pid, name)`, outermost first, root excluded: at each step the newest child
/// (by the same rule as `descendants`) that is not a console host. Empty when `root` has no child.
/// `None` if the snapshot cannot be taken or `root` is gone.
pub(super) fn foreground_chain_pids(root: u32) -> Option<Vec<(u32, String)>> {
    let chain = chain_in(&processes()?, root)?;
    Some(chain.into_iter().map(|(pid, name, _)| (pid, name)).collect())
}

/// `foreground_chain_pids`, each process with when it started (`started_at`), read in the same query that placed it in
/// the chain: a pid reused since can't lend it another process's start.
pub(super) fn foreground_chain_started(root: u32) -> Option<Vec<(u32, String, Option<std::time::SystemTime>)>> {
    let chain = chain_in(&processes()?, root)?;
    Some(
        chain
            .into_iter()
            .map(|(pid, name, born)| (pid, name, system_time(born)))
            .collect(),
    )
}

/// `(pid, name, creation time)` of each process of the chain.
fn chain_in(procs: &[(u32, u32, String)], root: u32) -> Option<Vec<(u32, String, u64)>> {
    let mut current = root;
    let mut born = creation_time(root).ok()??;
    let mut chain = Vec::new();
    while chain.len() < MAX_DEPTH {
        let newest = procs
            .iter()
            .filter(|(pid, parent, exe)| *parent == current && *pid != current && !is_console_host(exe))
            .filter_map(|(pid, _, exe)| match creation_time(*pid) {
                Ok(Some(t)) if t >= born => Some((t, *pid, exe)),
                _ => None,
            })
            .max_by_key(|(t, _, _)| *t);
        let Some((t, pid, exe)) = newest else {
            break;
        };
        chain.push((pid, program_name(exe), t));
        (current, born) = (pid, t);
    }
    Some(chain)
}

/// The command line of process `pid`, or `None` if it is gone, cannot be opened (another user's, or elevated) or the
/// query fails. `NtQueryInformationProcess` with `ProcessCommandLineInformation`, which needs only
/// `PROCESS_QUERY_LIMITED_INFORMATION`. Blocking: the watcher calls it inside its `spawn_blocking`.
pub(super) fn command_line(pid: u32) -> Option<String> {
    use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
    use windows_sys::Win32::Foundation::UNICODE_STRING;

    // SAFETY: the result is checked; the handle is closed by `Owned` on every path.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let handle = Owned(handle);
    // A first call with no room reports the length needed. Plain words, so the buffer is aligned for the
    // `UNICODE_STRING` at its start (it holds a pointer).
    let mut needed: u32 = 0;
    // SAFETY: a null buffer of length 0 is the documented way to ask for the length; `needed` is a valid u32.
    unsafe {
        NtQueryInformationProcess(
            handle.0,
            ProcessCommandLineInformation,
            std::ptr::null_mut(),
            0,
            &mut needed,
        )
    };
    let header = size_of::<UNICODE_STRING>();
    let bytes = (needed as usize).max(header);
    // The command line is at most about 32k wide chars; a larger answer is not a command line.
    if bytes > 1 << 20 {
        return None;
    }
    let mut buffer = vec![0usize; bytes.div_ceil(size_of::<usize>())];
    let capacity = buffer.len() * size_of::<usize>();
    let mut returned: u32 = 0;
    // SAFETY: `buffer` is writable for `capacity` bytes (at most 1 MiB, so it fits u32); `returned` is a valid u32.
    let status = unsafe {
        NtQueryInformationProcess(
            handle.0,
            ProcessCommandLineInformation,
            buffer.as_mut_ptr().cast(),
            capacity as u32,
            &mut returned,
        )
    };
    // A negative NTSTATUS is a failure, including a length mismatch if the process changed between the calls.
    if status < 0 {
        return None;
    }
    let base = buffer.as_ptr() as usize;
    // SAFETY: the buffer is aligned for a `UNICODE_STRING` and holds at least its size; the kernel filled it.
    let unicode = unsafe { std::ptr::read(buffer.as_ptr().cast::<UNICODE_STRING>()) };
    let length = usize::from(unicode.Length);
    let start = unicode.Buffer as usize;
    let end = start.checked_add(length)?;
    // The text lies inside this allocation, after the header, and is whole wide chars.
    if length == 0
        || length % 2 != 0
        || !start.is_multiple_of(2)
        || start < base + header
        || end > base + capacity
        || length > usize::from(unicode.MaximumLength)
    {
        return None;
    }
    // SAFETY: `start..end` was checked to lie inside `buffer`, is 2-aligned and a whole number of u16s.
    let wide = unsafe { std::slice::from_raw_parts(start as *const u16, length / 2) };
    Some(String::from_utf16_lossy(wide))
}

/// When process `pid` started, on the clock `SystemTime::now` reads, or `None` if it is gone or cannot be queried.
/// Windows may stamp a start at its timer's tick, so never after it really began. Blocking.
pub(super) fn started_at(pid: u32) -> Option<std::time::SystemTime> {
    system_time(creation_time(pid).ok()??)
}

/// A FILETIME (100 ns units since 1601-01-01) as a `SystemTime`.
fn system_time(filetime: u64) -> Option<std::time::SystemTime> {
    // 1970-01-01 in FILETIME's 100 ns units since 1601-01-01.
    const UNIX_EPOCH: u64 = 116_444_736_000_000_000;
    let since = filetime.checked_sub(UNIX_EPOCH)?;
    let span =
        std::time::Duration::from_secs(since / 10_000_000) + std::time::Duration::from_nanos(since % 10_000_000 * 100);
    std::time::SystemTime::UNIX_EPOCH.checked_add(span)
}

/// What Windows records of a process and its console (`console_of`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Console {
    /// On the console this process (conhost or OpenConsole) hosts, by its pid.
    Host(u32),
    /// On none: started detached, or it left the one it had (`FreeConsole`).
    Left,
    /// It has joined none, or none yet: a GUI program, or a console program still starting.
    NotJoined,
}

/// Reads the value of `ProcessConsoleHostProcess` (`console`): a pid, and two low bits of flags. The pid is a console
/// host's only with bit 0 set. With it clear, the pid is the process's creator's, which may have ended and its pid gone
/// to any process since, a tab's console host included. What bit 1 means isn't known, and it isn't read. `None` for a
/// number too large to be a pid. Read on Windows 11 build 26300 alone, and by the sources
/// `docs/research/2026-12-24-console-host-process.md` lists.
fn console_of(value: usize) -> Option<Console> {
    // Without this check an unrelated GUI program whose creator had the pid of a tab's console host counts as on that
    // tab's console, and every guarded write there is refused (#536).
    if value & 1 == 0 {
        return Some(Console::NotJoined);
    }
    Some(match u32::try_from(value & !3).ok()? {
        0 => Console::Left,
        host => Console::Host(host),
    })
}

/// The console host (conhost or OpenConsole) of the console process `pid` is attached to, by its pid: two processes on
/// one console have the same. `None` if it is gone, cannot be opened, or is on no console (`console_of`). Blocking.
pub(super) fn console_host(pid: u32) -> Option<u32> {
    match console(pid)? {
        Console::Host(host) => Some(host),
        Console::Left | Console::NotJoined => None,
    }
}

/// What Windows records of process `pid` and its console. `None` if it is gone or cannot be opened. Blocking.
///
/// `NtQueryInformationProcess` with `ProcessConsoleHostProcess` (class 49, a `ULONG_PTR`), which needs only
/// `PROCESS_QUERY_LIMITED_INFORMATION`. The class is not in the Windows SDK's headers nor in windows-sys: its number is
/// System Informer's `phnt` (`ntpsapi.h`). Windows 7 on.
fn console(pid: u32) -> Option<Console> {
    use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, PROCESSINFOCLASS};
    const PROCESS_CONSOLE_HOST_PROCESS: PROCESSINFOCLASS = 49;

    // SAFETY: the result is checked; the handle is closed by `Owned` on every path.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let handle = Owned(handle);
    let mut value: usize = 0;
    let mut returned: u32 = 0;
    // SAFETY: `value` is a writable `usize`, the size given; `returned` is a valid u32.
    let status = unsafe {
        NtQueryInformationProcess(
            handle.0,
            PROCESS_CONSOLE_HOST_PROCESS,
            (&raw mut value).cast(),
            size_of::<usize>() as u32,
            &mut returned,
        )
    };
    if status < 0 {
        return None;
    }
    console_of(value)
}

/// Whether process `pid` is on the console process `root` is on (`super::same_console`). `None` where that can't be
/// told: either is gone or can't be read. Blocking.
///
/// A process on no console shares none, whichever of the two it is: `Some(false)`, never `None`, which makes an `ssh`
/// the tab's while a command runs (`foreground::on_tabs_console`). So an `ssh` in a window of its own isn't the tab's
/// while it still starts, nor in a tab whose own program is a GUI one. One still joining the tab's own console reads
/// `Some(false)` too, and is found by the next reading.
pub(super) fn same_console(root: u32, pid: u32) -> Option<bool> {
    Some(match (console(root)?, console(pid)?) {
        (Console::Host(tabs), Console::Host(its)) => tabs == its,
        (Console::Left | Console::NotJoined, _) | (_, Console::Left | Console::NotJoined) => false,
    })
}

/// Whether process `pid` has ended: its pid opens nothing, or a process with an exit code, which someone still holds a
/// handle to. One that can't be opened or asked runs, for all that is known. Blocking.
pub(super) fn gone(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::STILL_ACTIVE;
    use windows_sys::Win32::System::Threading::GetExitCodeProcess;

    // SAFETY: the result is checked; the handle is closed by `Owned` on every path.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return std::io::Error::last_os_error().raw_os_error() != Some(ERROR_ACCESS_DENIED as i32);
    }
    let handle = Owned(handle);
    let mut code: u32 = 0;
    // SAFETY: `handle` is a valid process handle; `code` is a valid u32.
    let asked = unsafe { GetExitCodeProcess(handle.0, &mut code) } != 0;
    asked && code != STILL_ACTIVE as u32
}

/// The program file process `pid` runs, or `None` if it is gone or cannot be opened. Blocking.
pub(super) fn image_path(pid: u32) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Threading::{PROCESS_NAME_WIN32, QueryFullProcessImageNameW};

    // SAFETY: the result is checked; the handle is closed by `Owned` on every path.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let handle = Owned(handle);
    // A Win32 path is at most 32,767 wide chars.
    let mut buffer = vec![0u16; 32_768];
    let mut len = buffer.len() as u32;
    // SAFETY: `buffer` is writable for `len` wide chars, and the call writes at most that many and sets `len`.
    let ok = unsafe { QueryFullProcessImageNameW(handle.0, PROCESS_NAME_WIN32, buffer.as_mut_ptr(), &mut len) } != 0;
    (ok && len > 0 && (len as usize) <= buffer.len())
        .then(|| std::ffi::OsString::from_wide(&buffer[..len as usize]).into())
}

/// The words of a Windows command line, by the `CommandLineToArgvW` rules: whitespace separates words outside quotes;
/// backslashes are literal unless a quote follows them; `2n` backslashes and a quote give `n` backslashes and toggle
/// quoting, `2n+1` give `n` backslashes and a literal quote; inside quotes a doubled quote is a literal quote.
pub(super) fn split_args(line: &str) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut words = Vec::new();
    let mut i = 0;
    loop {
        while i < chars.len() && matches!(chars[i], ' ' | '\t') {
            i += 1;
        }
        if i >= chars.len() {
            return words;
        }
        let mut word = String::new();
        let mut quoted = false;
        while i < chars.len() {
            match chars[i] {
                ' ' | '\t' if !quoted => break,
                '\\' => {
                    let mut slashes = 0;
                    while i < chars.len() && chars[i] == '\\' {
                        slashes += 1;
                        i += 1;
                    }
                    if chars.get(i) == Some(&'"') {
                        word.extend(std::iter::repeat_n('\\', slashes / 2));
                        if slashes % 2 == 1 {
                            word.push('"');
                            i += 1;
                        }
                        // An even run leaves the quote to toggle on the next turn.
                    } else {
                        word.extend(std::iter::repeat_n('\\', slashes));
                    }
                }
                '"' => {
                    if quoted && chars.get(i + 1) == Some(&'"') {
                        word.push('"');
                        i += 2;
                    } else {
                        quoted = !quoted;
                        i += 1;
                    }
                }
                c => {
                    word.push(c);
                    i += 1;
                }
            }
        }
        words.push(word);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn command_line_of_this_process_names_the_test_binary() {
        let line = command_line(std::process::id()).expect("the command line of this process");
        let exe = std::env::current_exe().unwrap();
        let name = exe.file_stem().unwrap().to_string_lossy().to_lowercase();
        assert!(line.to_lowercase().contains(&name), "{line}");
        // And it splits into words that start with that binary.
        let argv = split_args(&line);
        assert!(
            argv[0].to_lowercase().contains(&name),
            "{argv:?} does not start with {name}"
        );
        assert_eq!(command_line(u32::MAX - 1), None);
    }

    /// A process that has ended is gone, though someone still holds a handle to it (as the shell that started it does),
    /// which keeps its pid openable. One that runs isn't, whether or not this process may read it (pid 4 is Windows' own).
    #[test]
    fn a_process_that_has_ended_is_gone_though_its_handle_is_held() {
        let mut ended = std::process::Command::new("cmd").args(["/c", "exit"]).spawn().unwrap();
        ended.wait().unwrap();
        assert_eq!(image_path(ended.id()), None);
        assert!(gone(ended.id()));
        assert!(gone(u32::MAX - 1));
        assert!(!gone(std::process::id()));
        assert!(!gone(4));
    }

    #[test]
    fn image_path_of_this_process_is_its_program() {
        let exe = std::env::current_exe().unwrap();
        let found = image_path(std::process::id()).expect("this process's program");
        assert_eq!(
            found.to_string_lossy().to_lowercase(),
            exe.to_string_lossy().to_lowercase()
        );
        assert_eq!(image_path(u32::MAX - 1), None);
    }

    #[test]
    fn started_at_reads_a_process_start_on_the_system_clock() {
        let started = started_at(std::process::id()).expect("this process's start");
        let now = std::time::SystemTime::now();
        assert!(started <= now, "{started:?} is after {now:?}");
        // This test run started within the hour.
        assert!(now.duration_since(started).unwrap() < std::time::Duration::from_secs(3600));
        assert_eq!(started_at(u32::MAX - 1), None);
    }

    /// #411: a process this one starts is among its descendants, with its parent and its start on the system clock; the
    /// root is not, but its program is named.
    #[test]
    fn shell_tree_lists_each_child_with_its_parent_and_start() {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let before = std::time::SystemTime::now();
        // A child that starts none of its own: killing it leaves no orphan whose parent pid a later process could reuse,
        // which `console_host_tells_a_process_on_another_console` would take for its own child's.
        let mut child = std::process::Command::new("ping.exe")
            .args(["-n", "4", "127.0.0.1"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let me = std::process::id();
        let tree = shell_tree(me).expect("this process's tree");
        let _ = child.kill();
        let _ = child.wait();
        let exe = std::env::current_exe().unwrap();
        assert!(
            tree.root_exe
                .eq_ignore_ascii_case(&exe.file_name().unwrap().to_string_lossy())
        );
        assert!(tree.processes.iter().all(|p| p.pid != me));
        let found = tree.processes.iter().find(|p| p.pid == child.id()).expect("the child");
        assert_eq!(found.exe.to_lowercase(), "ping.exe");
        assert_eq!(found.parent, me);
        // Windows may stamp a start at its timer's tick, a little before it really began.
        let started = found.started.expect("the child's start");
        assert!(started + std::time::Duration::from_millis(100) >= before);
    }

    /// A program started on a console of its own (here a hidden one, `CREATE_NO_WINDOW`, so no window opens; a
    /// `Start-Process` gets a visible one) is on another console than its parent's, and what it runs shares its console.
    #[test]
    fn console_host_tells_a_process_on_another_console() {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{PROCESS_TERMINATE, TerminateProcess};
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        /// Ends the process it holds a handle to when dropped, on an unwind too. While held, the handle keeps the
        /// process's pid from going to another one.
        struct Ends(Owned);
        impl Drop for Ends {
            fn drop(&mut self) {
                // SAFETY: the handle was opened with PROCESS_TERMINATE.
                unsafe { TerminateProcess(self.0.0, 1) };
            }
        }
        // A ping that runs until the test ends it, so it is still there for each read below (#438).
        let mut child = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "ping -n 30 127.0.0.1 >nul"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        // Its ping, once cmd has started it and it has joined the console (a process joins it while it starts up).
        // Found among the processes cmd started (`tree`), which leaves out one that only names cmd's pid as its parent
        // because an earlier process had it: an orphan of another test's, on another console (#438).
        let start = std::time::Instant::now();
        let (ping, ends) = loop {
            let found = Processes::read()
                .and_then(|p| p.tree(child.id()))
                .and_then(|tree| tree.into_iter().find(|(_, exe)| exe.eq_ignore_ascii_case("ping.exe")));
            if let Some((pid, _)) = found {
                // SAFETY: the result is checked; `Owned` closes it.
                let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, 0, pid) };
                if !handle.is_null() {
                    let held = Owned(handle);
                    if console_host(pid).is_some() {
                        break (pid, Ends(held));
                    }
                }
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(10), "no ping");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let own = console_host(child.id());
        let ping_host = console_host(ping);
        let mine = console_host(std::process::id());
        let shared = same_console(child.id(), ping);
        drop(ends);
        let _ = child.kill();
        let _ = child.wait();
        assert!(own.is_some());
        assert_eq!(ping_host, own, "a child shares its parent's console");
        assert_eq!(shared, Some(true));
        // This test's own console, if it has one, is another.
        assert_ne!(mine, own);
        assert_eq!(console_host(u32::MAX - 1), None);
    }

    /// #536: the number is a console host's only with bit 0 set. The values are the ones read on Windows 11 build 26300
    /// (`docs/research/2026-12-24-console-host-process.md`).
    #[test]
    fn a_console_hosts_pid_is_told_from_a_creators() {
        // On a console: a `cmd`, and a GUI program that attached to it, both read the pid of its conhost.
        assert_eq!(console_of(0x9039), Some(Console::Host(36920)));
        // Detached, or after `FreeConsole`.
        assert_eq!(console_of(0x1), Some(Console::Left));
        // With bit 0 clear, the creator's pid: a GUI program that never attached, a console program that had not joined,
        // and a conhost. Never seen, but no host's pid either: nothing at all.
        for creator in [0x996c, 0x85cc, 0x87b4, 0x87ee, 0] {
            assert_eq!(console_of(creator), Some(Console::NotJoined), "{creator:#x}");
        }
        // The case found under #535: an unrelated GUI program whose creator had the pid the tab's console host has now.
        assert_eq!(console_of(24828 | 1), Some(Console::Host(24828)));
        assert_eq!(console_of(24828), Some(Console::NotJoined));
        assert_eq!(console_of(24828 | 2), Some(Console::NotJoined));
        // Bit 1 takes no part (both bits together were never seen).
        assert_eq!(console_of(24828 | 3), Some(Console::Host(24828)));
        // No pid is that wide, so what it says can't be told.
        assert_eq!(console_of(0x1_0000_0001), None);
    }

    /// Starts `ping` with `flags` and ends it when dropped, on an unwind too.
    struct Ping(std::process::Child);
    impl Ping {
        fn start(flags: u32) -> Ping {
            use std::os::windows::process::CommandExt;
            Ping(
                std::process::Command::new("ping.exe")
                    .args(["-n", "30", "127.0.0.1"])
                    .creation_flags(flags)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .unwrap(),
            )
        }

        /// Waits until what Windows records of it is `want`.
        fn reaches(&self, want: impl Fn(Console) -> bool) {
            let start = std::time::Instant::now();
            while !console(self.0.id()).is_some_and(&want) {
                assert!(
                    start.elapsed() < std::time::Duration::from_secs(10),
                    "still {:?}",
                    console(self.0.id())
                );
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }
    impl Drop for Ping {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    const CREATE_SUSPENDED: u32 = 0x4;
    const DETACHED_PROCESS: u32 = 0x8;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// #536: a console program that has not joined its console yet (held suspended here) has no console host, never its
    /// creator, and a detached one has none.
    #[test]
    fn a_program_on_no_console_has_no_console_host() {
        let starting = Ping::start(CREATE_SUSPENDED | CREATE_NO_WINDOW);
        assert_eq!(console_host(starting.0.id()), None);
        // Who else is on the console of a shell that has not joined its own can't be told: the guarded write refuses.
        let tree = shell_tree(starting.0.id()).expect("its tree");
        assert_eq!(tree.others_on_console, None);

        let detached = Ping::start(DETACHED_PROCESS);
        detached.reaches(|c| c == Console::Left);
        assert_eq!(console_host(detached.0.id()), None);
    }

    /// #536's review: a process known to be on no console shares none, whichever of the two it is, so an `ssh` in a
    /// window of its own is never taken for that of a tab whose own program is a GUI one. Only a process that can't be
    /// read leaves it open. (Two processes on one console: `console_host_tells_a_process_on_another_console`.)
    #[test]
    fn same_console_is_told_for_every_pair() {
        let on_a_console = |ping: &Ping| ping.reaches(|c| matches!(c, Console::Host(_)));
        let on_none = |ping: &Ping| ping.reaches(|c| c == Console::Left);
        let (joined, elsewhere) = (Ping::start(CREATE_NO_WINDOW), Ping::start(CREATE_NO_WINDOW));
        on_a_console(&joined);
        on_a_console(&elsewhere);
        let (left, also_left) = (Ping::start(DETACHED_PROCESS), Ping::start(DETACHED_PROCESS));
        on_none(&left);
        on_none(&also_left);
        // Never resumed, so neither joins one.
        let suspended = || Ping::start(CREATE_SUSPENDED | CREATE_NO_WINDOW);
        let (unjoined, also_unjoined) = (suspended(), suspended());
        let pid = |ping: &Ping| ping.0.id();
        let gone = u32::MAX - 1;
        // (what, the tab's own program, the process asked about, the answer)
        let rows = [
            ("joined, elsewhere", pid(&joined), pid(&elsewhere), Some(false)),
            ("joined, unjoined", pid(&joined), pid(&unjoined), Some(false)),
            ("joined, left", pid(&joined), pid(&left), Some(false)),
            ("joined, gone", pid(&joined), gone, None),
            ("unjoined, joined", pid(&unjoined), pid(&joined), Some(false)),
            ("unjoined, unjoined", pid(&unjoined), pid(&also_unjoined), Some(false)),
            ("unjoined, left", pid(&unjoined), pid(&left), Some(false)),
            ("unjoined, gone", pid(&unjoined), gone, None),
            ("left, joined", pid(&left), pid(&joined), Some(false)),
            ("left, unjoined", pid(&left), pid(&unjoined), Some(false)),
            ("left, left", pid(&left), pid(&also_left), Some(false)),
            ("left, gone", pid(&left), gone, None),
            ("gone, joined", gone, pid(&joined), None),
            ("gone, unjoined", gone, pid(&unjoined), None),
            ("gone, left", gone, pid(&left), None),
        ];
        let wrong: Vec<_> = rows
            .iter()
            .map(|&(what, root, pid, want)| (what, same_console(root, pid), want))
            .filter(|(_, got, want)| got != want)
            .collect();
        assert!(wrong.is_empty(), "(pair, got, want): {wrong:#?}");
    }

    #[test]
    fn split_args_follows_the_windows_quoting_rules() {
        assert_eq!(split_args(""), Vec::<String>::new());
        assert_eq!(split_args("  a   b "), words(&["a", "b"]));
        // A quoted path with a space is one word.
        assert_eq!(
            split_args(r#""C:\Program Files\nodejs\node.exe" C:\x\main.js login"#),
            words(&[r"C:\Program Files\nodejs\node.exe", r"C:\x\main.js", "login"])
        );
        // Backslashes are literal unless they come before a quote.
        assert_eq!(split_args(r"a\b\\c d"), words(&[r"a\b\\c", "d"]));
        // 2n backslashes then a quote: n backslashes, and the quote toggles.
        assert_eq!(split_args(r#""a\\" b"#), words(&[r"a\", "b"]));
        // 2n+1 backslashes then a quote: n backslashes and a literal quote.
        assert_eq!(split_args(r#"a\"b c"#), words(&[r#"a"b"#, "c"]));
        assert_eq!(split_args(r#""say \"hi\" now" x"#), words(&[r#"say "hi" now"#, "x"]));
        assert_eq!(split_args(r#"a\\\"b"#), words(&[r#"a\"b"#]));
        // A doubled quote inside quotes is a literal quote.
        assert_eq!(split_args(r#""a ""b"" c" d"#), words(&[r#"a "b" c"#, "d"]));
        // An empty quoted word stays a word; a missing closing quote runs to the end.
        assert_eq!(split_args(r#"a "" b"#), words(&["a", "", "b"]));
        assert_eq!(split_args(r#"a "b c"#), words(&["a", "b c"]));
    }
}
