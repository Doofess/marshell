//! Where each CLI keeps its files, for one level (a user home, or a distro's).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Roots {
    pub claude: PathBuf,
    pub codex: PathBuf,
    pub gemini: PathBuf,
    /// The level's user home, which its paths are shown under as `~/…`.
    pub home: PathBuf,
}

impl Roots {
    /// Each CLI's default folder under `home`.
    pub fn under(home: &Path) -> Roots {
        Roots {
            claude: home.join(".claude"),
            codex: home.join(".codex"),
            gemini: home.join(".gemini"),
            home: home.to_path_buf(),
        }
    }

    pub fn from_env(env: &dyn Fn(&str) -> Option<String>, user_home: &Path) -> Roots {
        let set = |key: &str| env(key).filter(|v| !v.trim().is_empty()).map(PathBuf::from);
        let mut roots = Roots::under(user_home);
        if let Some(p) = set("CLAUDE_CONFIG_DIR") {
            roots.claude = p;
        }
        if let Some(p) = set("CODEX_HOME") {
            roots.codex = p;
        }
        roots
    }

    pub fn from_ext(r: &ExtRoots) -> Roots {
        Roots {
            claude: r.claude_dir.clone(),
            codex: r.codex_home.clone(),
            gemini: r.gemini_dir.clone(),

            home: r.home.clone(),
        }
    }
}

/// Where the CLI's files are, as the server resolved them. A reader never reads the environment.
pub struct ExtRoots {
    /// The user home (UNC in a distro).
    pub home: PathBuf,
    /// CLAUDE_CONFIG_DIR or `<home>/.claude`.
    pub claude_dir: PathBuf,
    /// `<CLAUDE_CONFIG_DIR>/.claude.json` or `<home>/.claude.json`.
    pub claude_json: PathBuf,
    /// AppState's claude_settings_path.
    pub claude_settings: PathBuf,
    /// CODEX_HOME or `<home>/.codex`.
    pub codex_home: PathBuf,
    /// `<home>/.gemini`.
    pub gemini_dir: PathBuf,
}

impl ExtRoots {
    /// Every CLI folder at its default under `home`, with no environment read.
    pub fn under(home: &Path) -> ExtRoots {
        ExtRoots {
            home: home.to_path_buf(),
            claude_dir: home.join(".claude"),
            claude_json: home.join(".claude.json"),
            claude_settings: home.join(".claude").join("settings.json"),
            codex_home: home.join(".codex"),
            gemini_dir: home.join(".gemini"),
        }
    }
}

/// A path as one comparable text: forward slashes, no trailing slash, ASCII-lowercased on Windows.
pub(crate) fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.trim_end_matches('/');
    if cfg!(windows) {
        text.to_ascii_lowercase()
    } else {
        text.to_string()
    }
}

/// `path` under `base` as a forward-slash text with the path's own case.
fn relative_to(path: &Path, base: &Path) -> Option<String> {
    let text = path.to_string_lossy().replace('\\', "/");
    let (key, base_key) = (path_key(path), path_key(base));
    // `path_key` only lowercases ASCII and trims a trailing slash, so byte offsets agree with `text`.
    let rest = key.strip_prefix(&base_key)?.strip_prefix('/')?;
    if rest.is_empty() {
        return None;
    }
    Some(text.get(text.len() - rest.len()..)?.to_string())
}

/// A path as the instruction library shows it: project-relative, `~/…` under the home, else in full.
pub fn display(path: &Path, project: Option<&Path>, home: &Path) -> String {
    if let Some(rel) = project.and_then(|p| relative_to(path, p)) {
        return rel;
    }
    if let Some(rel) = relative_to(path, home) {
        return format!("~/{rel}");
    }
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_shown_from_the_project_then_from_the_home_then_in_full() {
        let (home, project) = (Path::new("/h/me"), Path::new("/h/me/repo"));
        let shown = |path: &str, project: Option<&Path>| display(Path::new(path), project, home);
        assert_eq!(shown("/h/me/repo/docs/A.md", Some(project)), "docs/A.md");
        assert_eq!(shown("/h/me/repo/docs/A.md", None), "~/repo/docs/A.md");
        assert_eq!(shown("/h/me/Notes/A.md", Some(project)), "~/Notes/A.md");
        // A folder whose name only starts as the project's or the home's is not in it, and neither is in itself.
        assert_eq!(shown("/h/me/repo2/A.md", Some(project)), "~/repo2/A.md");
        assert_eq!(shown("/h/me2/A.md", Some(project)), "/h/me2/A.md");
        assert_eq!(shown("/h/me/repo", Some(project)), "~/repo");
        // Windows' two separators and its case are one path, shown in the path's own case.
        if cfg!(windows) {
            assert_eq!(shown(r"\H\Me\Repo\Docs\A.md", Some(project)), "Docs/A.md");
        }
    }

    #[test]
    fn roots_from_env() {
        let home = Path::new("/h");
        let none = Roots::from_env(&|_| None, home);
        assert_eq!(none, Roots::under(home));
        assert_eq!(none.gemini, home.join(".gemini"));
        let env = |k: &str| (k == "CODEX_HOME").then(|| "/elsewhere".to_string());
        let r = Roots::from_env(&env, home);
        assert_eq!(r.codex, PathBuf::from("/elsewhere"));
        assert_eq!(
            Roots {
                codex: home.join(".codex"),
                ..r
            },
            Roots::under(home)
        );
        let blank = Roots::from_env(&|_| Some("  ".into()), home);
        assert_eq!(blank, Roots::under(home));
        // A recognised harness's variable moves nothing: the library copies into no folder of its.
        let named = |k: &str| matches!(k, "QWEN_HOME" | "COPILOT_HOME").then(|| "/elsewhere".to_string());
        assert_eq!(Roots::from_env(&named, home), Roots::under(home));
    }
}
