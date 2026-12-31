pub mod buffer;
pub mod dsr;
pub mod elevated;
mod freeze;
mod msys;
pub mod osc133;
#[cfg(windows)]
mod proctree;
mod reflow;
mod session;
pub mod status;
pub(crate) mod this_pc;

pub use buffer::{FLUSH_BYTES, MAX_UNACKED, SCROLLBACK_BYTES};
pub use freeze::FreezeError;
pub(crate) use msys::on_git_runtime;
pub use osc133::{Mark, RemoteReport, RemoteSource, ShellState};
pub use session::{
    Classifier, HOST_TERMINAL_MARKERS, HYPERLINKS, MarkCallback, PtyParts, Pull, REPORT_WORDS, REPORTS, Session,
    SpawnNonce, SpawnSpec, size_refusal,
};
pub(crate) use session::{force_kill_tree, next_generation, own_start_len, own_tools_len};
pub use status::{BlockedKind, ReportedState, StatusReport};

/// `root` and every process it started, for reading their memory and CPU. `None` where the platform has no way to
/// list them or `root` is gone.
pub(crate) fn process_tree(root: u32) -> Option<Vec<u32>> {
    #[cfg(windows)]
    {
        proctree::descendants(root)
    }
    #[cfg(target_os = "linux")]
    {
        linux_process_tree(root)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = root;
        None
    }
}

/// One read of the machine's process list, for asking about several sessions at once. Blocking to make.
pub(crate) struct ProcessList {
    #[cfg(windows)]
    inner: proctree::Processes,
    /// (pid, parent pid, name)
    #[cfg(target_os = "linux")]
    inner: Vec<(u32, u32, String)>,
}

impl ProcessList {
    /// `None` where the platform has no way to list processes or the list cannot be read.
    pub(crate) fn read() -> Option<ProcessList> {
        #[cfg(windows)]
        {
            proctree::Processes::read().map(|inner| ProcessList { inner })
        }
        #[cfg(target_os = "linux")]
        {
            let mut inner = Vec::new();
            for entry in std::fs::read_dir("/proc").ok()?.flatten() {
                let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
                    continue;
                };
                // A process that exits during the scan is skipped.
                let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
                    continue;
                };
                let Some(parent) = parent_pid(&stat) else { continue };
                let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
                inner.push((pid, parent, name.trim().to_string()));
            }
            Some(ProcessList { inner })
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            None
        }
    }

    /// `root` and every process it started as `(pid, name)`, the name as `detect::program_name` gives it. `None` when
    /// `root` is gone or cannot be queried.
    pub(crate) fn tree(&self, root: u32) -> Option<Vec<(u32, String)>> {
        #[cfg(windows)]
        {
            let mut tree = self.inner.tree(root)?;
            for (_, name) in &mut tree {
                *name = crate::profiles::detect::program_name(name);
            }
            Some(tree)
        }
        #[cfg(target_os = "linux")]
        {
            if !self.inner.iter().any(|(pid, _, _)| *pid == root) {
                return None;
            }
            let mut tree = vec![root];
            let mut next = 0;
            while next < tree.len() {
                let parent = tree[next];
                for (pid, ppid, _) in &self.inner {
                    if *ppid == parent && !tree.contains(pid) {
                        tree.push(*pid);
                    }
                }
                next += 1;
            }
            Some(
                tree.into_iter()
                    .filter_map(|pid| {
                        let (_, _, name) = self.inner.iter().find(|(p, _, _)| *p == pid)?;
                        Some((pid, crate::profiles::detect::program_name(name)))
                    })
                    .collect(),
            )
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = root;
            None
        }
    }

    /// The program `root` itself runs: its newest child that is not a console host. On Linux, its newest (highest pid)
    /// child. `None` when `root` has no child or cannot be queried.
    pub(crate) fn outermost(&self, root: u32) -> Option<u32> {
        #[cfg(windows)]
        {
            self.inner.outermost(root)
        }
        #[cfg(target_os = "linux")]
        {
            self.inner
                .iter()
                .filter(|(pid, ppid, _)| *ppid == root && *pid != root)
                .map(|(pid, _, _)| *pid)
                .max()
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = root;
            None
        }
    }
}

/// The command line of process `pid` as the OS keeps it, or `None` where it cannot be read (the process is gone, runs as
/// another user, or the platform keeps none). Blocking.
pub(crate) fn command_line(pid: u32) -> Option<String> {
    #[cfg(windows)]
    {
        proctree::command_line(pid)
    }
    #[cfg(target_os = "linux")]
    {
        let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        let text = String::from_utf8_lossy(&raw);
        let line = text.trim_end_matches('\0').replace('\0', " ");
        (!line.is_empty()).then_some(line)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = pid;
        None
    }
}

/// When process `pid` started, or `None` where it cannot be read (it is gone, runs as another user, or the platform's
/// start time isn't read here). Blocking.
pub(crate) fn started_at(pid: u32) -> Option<std::time::SystemTime> {
    #[cfg(windows)]
    {
        proctree::started_at(pid)
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        None
    }
}

/// Whether process `pid` runs on the same console as process `root` (a tab's shell), or `None` where that can't be told
/// (either is gone or can't be read). A process on no console shares none, so `Some(false)`. On Windows a program started
/// in another window (`Start-Process`, a PowerShell background job) is its shell's child on a console of its own, and on
/// no console yet while it starts. Elsewhere the chain read is the terminal's foreground process group, on the terminal
/// by definition: always the same. Blocking.
pub(crate) fn same_console(root: u32, pid: u32) -> Option<bool> {
    #[cfg(windows)]
    {
        proctree::same_console(root, pid)
    }
    #[cfg(not(windows))]
    {
        let _ = (root, pid);
        Some(true)
    }
}

/// `same_console`, for the tests that need a real GUI program (`tests/session.rs`), which a unit test has no path to.
#[doc(hidden)]
pub fn same_console_for_tests(root: u32, pid: u32) -> Option<bool> {
    same_console(root, pid)
}

/// Whether process `pid` has ended, asked where its program file couldn't be read (`image_path`): one that runs and can't
/// be opened hasn't. Always false off Windows. Blocking.
pub(crate) fn process_gone(pid: u32) -> bool {
    #[cfg(windows)]
    {
        proctree::gone(pid)
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        false
    }
}

/// The program file process `pid` runs, or `None` where it cannot be read (the process is gone, runs as another user,
/// or the platform keeps none). Blocking.
pub(crate) fn image_path(pid: u32) -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        proctree::image_path(pid)
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_link(format!("/proc/{pid}/exe")).ok()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = pid;
        None
    }
}

/// The words of process `pid`'s own command line (`command_line`, split by `split_args`), or `None` where it cannot be
/// read or is empty. Blocking.
pub(crate) fn process_argv(pid: u32) -> Option<Vec<String>> {
    let argv = split_args(&command_line(pid)?);
    (!argv.is_empty()).then_some(argv)
}

/// The words of a command line from `command_line`: the `CommandLineToArgvW` rules on Windows, whitespace elsewhere.
pub(crate) fn split_args(line: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        proctree::split_args(line)
    }
    #[cfg(not(windows))]
    {
        line.split_whitespace().map(str::to_string).collect()
    }
}

/// The parent pid in `/proc/<pid>/stat`: the second field after the last `)` (the state comes first).
#[cfg(target_os = "linux")]
fn parent_pid(stat: &str) -> Option<u32> {
    stat[stat.rfind(')')? + 1..].split_whitespace().nth(1)?.parse().ok()
}

#[cfg(target_os = "linux")]
fn linux_process_tree(root: u32) -> Option<Vec<u32>> {
    std::fs::metadata(format!("/proc/{root}")).ok()?;
    let mut children: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        // A process that exits during the scan is skipped.
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        if let Some(parent) = parent_pid(&stat) {
            children.entry(parent).or_default().push(pid);
        }
    }
    let mut tree = vec![root];
    let mut next = 0;
    while next < tree.len() {
        if let Some(kids) = children.get(&tree[next]) {
            for &kid in kids {
                if !tree.contains(&kid) {
                    tree.push(kid);
                }
            }
        }
        next += 1;
    }
    Some(tree)
}
