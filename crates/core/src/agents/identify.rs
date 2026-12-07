//! Finding a manifest agent on this machine: its command on PATH, minus the install folders and version shapes that belong to
//! another program with the same name.

pub use crate::agents::manifest::AgentManifest;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

/// How long `--version` may run before the cache gives up on it.
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

/// An agent's command and where it resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub command: String,
    pub path: PathBuf,
    /// Read only for a manifest with a `version_shape`.
    pub version: Option<String>,
}

/// Why no command of a manifest is usable. With several commands, the first refusal wins over "not on PATH".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Missing {
    NotOnPath,
    /// The command resolved inside an install folder that belongs to another program.
    Rejected {
        path: PathBuf,
    },
    /// The command's `--version` doesn't look like this agent's; `seen` is its first line.
    WrongVersion {
        path: PathBuf,
        seen: Option<String>,
    },
}

/// `/` and case don't matter: `C:/X/Copilot-Shim/` and `c:\x\copilot-shim\` are one folder.
fn normalised(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

/// The first of `m.commands` that resolves outside every `reject_paths` folder and, when the manifest has a version shape,
/// answers `--version` in that shape. `version_of` runs only for a manifest with a shape.
pub fn find(
    m: &AgentManifest,
    path_of: &dyn Fn(&str) -> Option<PathBuf>,
    version_of: &dyn Fn(&Path) -> Option<String>,
) -> Result<Found, Missing> {
    find_in(m, &|c| path_of(c).into_iter().collect(), &[], version_of)
}

/// `find`, where `paths_of` gives every file a command resolves to, in PATH order, so a rejected folder is looked past
/// to a later one. After every command, `installs` (a harness's own install files, such as Copilot CLI's winget
/// folder) are tried in order as its first command: a file there that exists and passes the same checks is found.
pub fn find_in(
    m: &AgentManifest,
    paths_of: &dyn Fn(&str) -> Vec<PathBuf>,
    installs: &[PathBuf],
    version_of: &dyn Fn(&Path) -> Option<String>,
) -> Result<Found, Missing> {
    // A shape that doesn't compile can never match, so the agent reads as the wrong program rather than as found.
    let shape = m.version_shape.as_deref().map(|s| regex::Regex::new(s).ok());
    let rejects: Vec<String> = m.reject_paths.iter().map(|r| normalised(r)).collect();
    let mut refusal = None;
    let installed = m
        .commands
        .first()
        .into_iter()
        .flat_map(|first| installs.iter().filter(|p| p.is_file()).map(move |p| (first, p.clone())));
    let candidates = m
        .commands
        .iter()
        .flat_map(|command| paths_of(command).into_iter().map(move |path| (command, path)))
        .chain(installed);
    for (command, path) in candidates {
        let resolved = normalised(&path.to_string_lossy());
        if rejects.iter().any(|r| resolved.contains(r.as_str())) {
            refusal.get_or_insert(Missing::Rejected { path });
            continue;
        }
        let Some(shape) = &shape else {
            return Ok(Found {
                command: command.clone(),
                path,
                version: None,
            });
        };
        let text = version_of(&path);
        let first = text
            .as_deref()
            .and_then(|t| t.lines().next())
            .map(|l| l.trim().to_string());
        match (shape, &first) {
            (Some(re), Some(line)) if re.is_match(line) => {
                return Ok(Found {
                    command: command.clone(),
                    version: super::parse_any_version(line),
                    path,
                });
            }
            _ => {
                refusal.get_or_insert(Missing::WrongVersion { path, seen: first });
            }
        }
    }
    Err(refusal.unwrap_or(Missing::NotOnPath))
}

type Reader = Box<dyn Fn(&Path) -> Option<String> + Send + Sync>;

/// `--version` output per program file, read again only when the file's modified time changes.
pub struct VersionCache {
    seen: Mutex<HashMap<(PathBuf, SystemTime), Option<String>>>,
    read: Reader,
}

impl Default for VersionCache {
    fn default() -> Self {
        Self::with_reader(|path| super::run_version_text(path, VERSION_TIMEOUT))
    }
}

impl VersionCache {
    pub fn with_reader(read: impl Fn(&Path) -> Option<String> + Send + Sync + 'static) -> Self {
        Self {
            seen: Mutex::new(HashMap::new()),
            read: Box::new(read),
        }
    }

    /// The program's `--version` text; None when it has no mtime (gone), fails or times out.
    pub fn get(&self, path: &Path) -> Option<String> {
        let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
        let key = (path.to_path_buf(), mtime);
        if let Some(hit) = self.seen.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return hit.clone();
        }
        // The lock is not held while the program runs: two misses at once may both read, and the second write wins.
        let text = (self.read)(path);
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        seen.retain(|(p, _), _| p != path);
        seen.insert(key, text.clone());
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn manifest(id: &str) -> AgentManifest {
        crate::agents::recognised::get(id)
            .expect("a recognised harness")
            .manifest()
    }

    fn no_version(_: &Path) -> Option<String> {
        panic!("version_of runs only when a shape is set")
    }

    #[test]
    fn cursor_is_not_found_through_groks_agent_exe() {
        let cursor = manifest("cursor");
        let grok_agent = |c: &str| (c == "agent").then(|| PathBuf::from(r"C:\Users\Home Office\.grok\bin\agent.exe"));
        match find(&cursor, &grok_agent, &no_version) {
            Err(Missing::Rejected { path }) => assert!(path.ends_with("agent.exe")),
            other => panic!("expected Rejected, got {other:?}"),
        }
        let real = |c: &str| {
            (c == "cursor-agent").then(|| PathBuf::from(r"C:\Users\x\AppData\Local\cursor-agent\cursor-agent.exe"))
        };
        let found = find(&cursor, &real, &no_version).expect("cursor-agent is found");
        assert_eq!(found.command, "cursor-agent");
        assert_eq!(found.version, None);
    }

    #[test]
    fn a_rejected_folder_matches_in_any_case_and_slash() {
        // The manifests' generic rule, shown on a stand-in.
        let mut other = manifest("cursor");
        other.commands = vec!["tool".into()];
        other.reject_paths = vec![r"\other-shim\".into()];
        for shim in [
            r"C:\Program Files\Microsoft VS Code\bin\other-shim\tool.cmd",
            "C:/Program Files/Microsoft VS Code/bin/other-shim/tool.cmd",
            r"C:\PROGRAM FILES\Microsoft VS Code\bin\Other-Shim\tool.cmd",
        ] {
            let path_of = |c: &str| (c == "tool").then(|| PathBuf::from(shim));
            assert!(
                matches!(find(&other, &path_of, &no_version), Err(Missing::Rejected { .. })),
                "{shim} is rejected"
            );
        }
        let none = |_: &str| None;
        assert!(matches!(find(&other, &none, &no_version), Err(Missing::NotOnPath)));
    }

    /// VS Code's `copilot-shim` folder holds a `copilot` that starts the real one as a child (decision 11 of 6n1): Copilot
    /// CLI's row rejects that folder, in any case or slash, and only a whole folder of that name.
    #[test]
    fn copilot_is_looked_for_past_vs_codes_shim() {
        let copilot = manifest("copilot");
        let paths = |list: &'static [&'static str]| move |_: &str| list.iter().map(PathBuf::from).collect::<Vec<_>>();
        let found = find_in(
            &copilot,
            &paths(&[r"C:\VS Code\bin\copilot-shim\copilot.exe", r"C:\npm\copilot.cmd"]),
            &[],
            &no_version,
        )
        .expect("the later PATH entry is found");
        assert_eq!(
            (found.command.as_str(), found.path),
            ("copilot", PathBuf::from(r"C:\npm\copilot.cmd"))
        );
        for shim in [
            r"C:\x\Copilot-Shim\copilot.exe",
            r"c:\x\COPILOT-SHIM\copilot.cmd",
            "C:/Program Files/VS Code/bin/copilot-shim/copilot.exe",
        ] {
            let only = move |_: &str| vec![PathBuf::from(shim)];
            assert_eq!(
                find_in(&copilot, &only, &[], &no_version),
                Err(Missing::Rejected { path: shim.into() }),
                "{shim}"
            );
        }
        for near in [
            r"C:\x\copilot-shim-not\copilot.exe",
            r"C:\x\my-copilot-shim\copilot.exe",
            r"C:\x\copilot-shims\copilot.exe",
        ] {
            let only = move |_: &str| vec![PathBuf::from(near)];
            assert!(find_in(&copilot, &only, &[], &no_version).is_ok(), "{near}");
        }
    }

    /// An install file is tried after the whole PATH, as the first command, and only when it exists.
    #[test]
    fn an_install_file_is_found_after_the_path() {
        let root = tempfile::tempdir().unwrap();
        let winget = root.path().join("GitHubCopilotCLI").join("copilot.exe");
        let copilot = manifest("copilot");
        let shim = |_: &str| vec![PathBuf::from(r"C:\VS Code\bin\copilot-shim\copilot.exe")];
        let none = |_: &str| Vec::new();
        assert_eq!(
            find_in(&copilot, &shim, std::slice::from_ref(&winget), &no_version),
            Err(Missing::Rejected {
                path: PathBuf::from(r"C:\VS Code\bin\copilot-shim\copilot.exe")
            }),
            "a missing install file is not a find"
        );
        assert_eq!(
            find_in(&copilot, &none, std::slice::from_ref(&winget), &no_version),
            Err(Missing::NotOnPath)
        );
        std::fs::create_dir_all(winget.parent().unwrap()).unwrap();
        std::fs::write(&winget, "").unwrap();
        let found = find_in(&copilot, &shim, std::slice::from_ref(&winget), &no_version).unwrap();
        assert_eq!((found.command.as_str(), found.path), ("copilot", winget.clone()));
        // A real program on PATH comes first.
        let real = |_: &str| vec![PathBuf::from(r"C:\npm\copilot.cmd")];
        let found = find_in(&copilot, &real, std::slice::from_ref(&winget), &no_version).unwrap();
        assert_eq!(found.path, PathBuf::from(r"C:\npm\copilot.cmd"));
    }

    #[test]
    fn grok_needs_its_version_shape() {
        let grok = manifest("grok");
        let path_of = |c: &str| (c == "grok").then(|| PathBuf::from(r"C:\Users\x\.grok\bin\grok.exe"));
        let calls = Cell::new(0);
        let real = |_: &Path| {
            calls.set(calls.get() + 1);
            Some("grok 1.0.50 (c58f321264ba) [stable]\n".to_string())
        };
        let found = find(&grok, &path_of, &real).expect("grok is found");
        assert_eq!(found.command, "grok");
        assert_eq!(found.version.as_deref(), Some("1.0.50"));
        assert_eq!(calls.get(), 1);

        let other = |_: &Path| Some("grok-dev 1.1.7\n".to_string());
        match find(&grok, &path_of, &other) {
            Err(Missing::WrongVersion { seen, .. }) => assert_eq!(seen.as_deref(), Some("grok-dev 1.1.7")),
            other => panic!("expected WrongVersion, got {other:?}"),
        }
        let silent = |_: &Path| None;
        assert!(matches!(
            find(&grok, &path_of, &silent),
            Err(Missing::WrongVersion { seen: None, .. })
        ));
    }

    #[test]
    fn version_cache_reads_once_per_mtime() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("tool.exe");
        std::fs::write(&exe, b"one").unwrap();
        let runs = Arc::new(AtomicUsize::new(0));
        let counter = runs.clone();
        let cache = VersionCache::with_reader(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            Some("tool 1.2.3".to_string())
        });
        assert_eq!(cache.get(&exe).as_deref(), Some("tool 1.2.3"));
        assert_eq!(cache.get(&exe).as_deref(), Some("tool 1.2.3"));
        assert_eq!(runs.load(Ordering::SeqCst), 1);

        // A new mtime (an update in place) reads again.
        let later = std::fs::metadata(&exe).unwrap().modified().unwrap() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&exe)
            .unwrap()
            .set_modified(later)
            .unwrap();
        cache.get(&exe);
        assert_eq!(runs.load(Ordering::SeqCst), 2);

        // A path that doesn't exist has no mtime and is never run.
        assert_eq!(cache.get(&dir.path().join("gone.exe")), None);
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }
}
