use crate::agents::manifest::{Agents, PromptStyle};
use stackade_protocol::api::{Profile, SessionMode, ShellFamily};
use std::borrow::Cow;
use std::path::{Path, PathBuf};

/// The shell a new tab runs when the request names none.
/// Windows: PowerShell 7 if installed, else Windows PowerShell. Unix: `$SHELL -l`.
pub fn default_shell() -> Vec<String> {
    #[cfg(windows)]
    {
        let exe = if on_path("pwsh.exe") {
            "pwsh.exe"
        } else {
            "powershell.exe"
        };
        vec![exe.to_string(), "-NoLogo".to_string()]
    }
    #[cfg(unix)]
    {
        let sh = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
        vec![sh, "-l".to_string()]
    }
}

/// True when `exe` is a file in one of the PATH directories.
pub fn on_path(exe: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|dir| dir.join(exe).is_file()))
        .unwrap_or(false)
}

/// True when `name` runs from one of the PATH directories. On Windows that includes the
/// PATHEXT endings, so `claude` finds `claude.cmd` and `agy` finds `agy.exe`.
pub fn command_on_path(name: &str) -> bool {
    command_path(name).is_some()
}

/// The file `name` runs from StackADE's own PATH, as `command_on_path` finds it.
pub fn command_path(name: &str) -> Option<PathBuf> {
    command_path_in(&std::env::var_os("PATH")?, name)
}

/// The PATH a session's program is looked up on. It is not StackADE's own: portable-pty builds a child's environment from
/// the process plus the registry's `Environment` values (PATH merged), so a CLI installed while StackADE runs is on it, and
/// one that only StackADE's PATH holds is not. It is read from portable-pty itself, so the two cannot drift. Reads the
/// registry on Windows: take it once per request.
pub fn tab_path() -> Option<std::ffi::OsString> {
    portable_pty::CommandBuilder::new("x")
        .get_env("PATH")
        .map(std::ffi::OsStr::to_os_string)
}

/// The endings a session's program is looked up with (`tab_program`), read as `tab_path` is.
pub fn tab_pathext() -> std::ffi::OsString {
    portable_pty::CommandBuilder::new("x")
        .get_env("PATHEXT")
        .unwrap_or(std::ffi::OsStr::new(".EXE"))
        .to_os_string()
}

/// The file a session's start runs for its command word `word` on Windows, looked up along `path` with the endings
/// `pathext`. It copies portable-pty 0.9.0's `CommandBuilder::search_path`, which is private: each ending replaces the
/// word's own (`wsl.exe` finds a `wsl.cmd`), a full path is looked up the same way, and a relative folder of the PATH
/// counts. None when it finds nothing; portable-pty then hands Windows the word itself. Blocking: it touches the disk.
pub fn tab_program(word: &str, path: &std::ffi::OsStr, pathext: &std::ffi::OsStr) -> Option<PathBuf> {
    let exts: Vec<PathBuf> = std::env::split_paths(pathext).collect();
    std::env::split_paths(path).find_map(|dir| {
        let named = dir.join(word);
        if named.exists() {
            return Some(named);
        }
        exts.iter()
            // An empty ending, or one with a separator, is skipped, where portable-pty panics.
            .filter_map(|ext| ext.to_str()?.get(1..).filter(|ext| !ext.contains(['/', '\\'])))
            .map(|ext| named.with_extension(ext))
            .find(|file| file.exists())
    })
}

/// The environment a session's process starts from, before StackADE's own changes: the process's, plus the registry's
/// system and user variables on Windows (PATH merged). It is read from portable-pty itself, as `tab_path` is, so a
/// console opened outside gets what a session gets. A name or value that isn't valid Unicode is left out. Reads the
/// registry on Windows: take it once per request, off the async workers.
pub fn session_base_env() -> Vec<(String, String)> {
    portable_pty::CommandBuilder::new("x")
        .iter_full_env_as_str()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

/// The file `name` runs from the PATH `path`, with the PATHEXT endings on Windows.
pub fn command_path_in(path: &std::ffi::OsStr, name: &str) -> Option<PathBuf> {
    command_paths_in(path, name).into_iter().next()
}

/// Every file `name` runs from on the PATH `path`, one per folder, in PATH order: what `command_path_in` finds first,
/// then the ones a later folder holds.
pub fn command_paths_in(path: &std::ffi::OsStr, name: &str) -> Vec<PathBuf> {
    let dirs: Vec<PathBuf> = std::env::split_paths(path).collect();
    let pathext = pathext();
    let exts: Vec<&str> = if cfg!(windows) {
        pathext.split(';').filter(|e| !e.is_empty()).collect()
    } else {
        Vec::new()
    };
    dirs.iter()
        .filter_map(|dir| found_in(std::slice::from_ref(dir), name, &exts))
        .collect()
}

/// The endings Windows runs a program by, `;` between them.
fn pathext() -> String {
    std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
}

/// The first directory's `name` plus one of the endings, or else `name` itself.
fn found_in(dirs: &[PathBuf], name: &str, exts: &[&str]) -> Option<PathBuf> {
    dirs.iter().find_map(|dir| {
        exts.iter()
            .map(|ext| dir.join(format!("{name}{ext}")))
            .chain(std::iter::once(dir.join(name)))
            .find(|p| p.is_file())
    })
}

/// What detection asks the machine. Tests pass fakes; `Probe::system()` is the real thing.
pub struct Probe {
    pub on_path: fn(&str) -> bool,
    /// Raw stdout of `wsl.exe -l -q`. Empty when WSL is missing or fails.
    pub wsl_list: fn() -> Vec<u8>,
    /// Folders that may hold `Git\bin\bash.exe`.
    pub program_roots: Vec<PathBuf>,
    /// The unix login shell, for example `/bin/zsh`.
    pub login_shell: Option<String>,
}

impl Probe {
    pub fn system() -> Self {
        let mut program_roots = Vec::new();
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(dir) = std::env::var_os(var) {
                program_roots.push(PathBuf::from(dir));
            }
        }
        if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
            program_roots.push(PathBuf::from(dir).join("Programs"));
        }
        let login_shell = if cfg!(windows) {
            None
        } else {
            Some(std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string()))
        };
        Probe {
            on_path,
            wsl_list: system_wsl_list,
            program_roots,
            login_shell,
        }
    }
}

impl Probe {
    /// The real machine, with a WSL list that waits 30 seconds for a cold WSL service instead of 2. For the second
    /// look in the background, never for the one that start waits on.
    pub fn patient() -> Self {
        Probe {
            wsl_list: patient_wsl_list,
            ..Probe::system()
        }
    }
}

/// Runs `wsl.exe -l -q` on a thread and gives up after 2 seconds.
fn system_wsl_list() -> Vec<u8> {
    run_wsl(&["-l", "-q"], std::time::Duration::from_secs(2))
}

/// Runs `wsl.exe -l -q` on a thread and gives up after 30 seconds.
fn patient_wsl_list() -> Vec<u8> {
    run_wsl(&["-l", "-q"], std::time::Duration::from_secs(30))
}

/// The shells to use instead of `first` when a second look at WSL found distros that the first one missed. `None`
/// when `first` already holds a WSL profile (`list` is not asked then), when `list` names no distro, or when the new
/// detection still holds none. `list` asks WSL for its distros and `detect` runs detection again.
pub fn second_look(
    first: &[Profile],
    list: &dyn Fn() -> Vec<String>,
    detect: &dyn Fn() -> Vec<Profile>,
) -> Option<Vec<Profile>> {
    let has_wsl = |profiles: &[Profile]| profiles.iter().any(|p| p.family == ShellFamily::Wsl);
    if has_wsl(first) || list().is_empty() {
        return None;
    }
    let again = detect();
    has_wsl(&again).then_some(again)
}

/// Runs `wsl.exe` with the arguments, with no stdin and no console window, and gives up after `timeout`.
/// Its raw stdout when it exits with 0, or nothing when WSL is missing, fails or is too slow. When it is too slow,
/// `wsl.exe` and what it started are ended, so a hung WSL does not pile up one `wsl.exe` per call (#507).
pub(crate) fn run_wsl(args: &[&str], timeout: std::time::Duration) -> Vec<u8> {
    if !cfg!(windows) {
        return Vec::new();
    }
    run_wsl_from(Path::new("wsl.exe"), args, timeout)
}

/// `run_wsl` with `program` in place of `wsl.exe`, so a test can run a stand-in.
fn run_wsl_from(program: &Path, args: &[&str], timeout: std::time::Duration) -> Vec<u8> {
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    match crate::agents::run_bounded(cmd, timeout) {
        Some((0, stdout, _)) => stdout,
        _ => Vec::new(),
    }
}

/// Runs `wsl.exe` with the arguments, with no console window, and gives up after `timeout`. Unlike `run_wsl` it keeps
/// stdout whatever the exit code. `None` when it can't start, or isn't done in time; then `wsl.exe` and what it
/// started are ended, so a hung one does not pile up behind the next call.
pub(crate) fn run_wsl_capture(args: &[&str], timeout: std::time::Duration) -> Option<(i32, Vec<u8>)> {
    if !cfg!(windows) {
        return None;
    }
    let mut cmd = std::process::Command::new("wsl.exe");
    cmd.args(args);
    crate::agents::run_bounded(cmd, timeout).map(|(code, stdout, _)| (code, stdout))
}

/// The text of `wsl.exe` output. WSL prints UTF-16LE, usually with a BOM.
pub(crate) fn decode_wsl_output(stdout: &[u8]) -> String {
    let has_bom = stdout.starts_with(&[0xFF, 0xFE]);
    // ASCII text in UTF-16LE has a zero in every odd byte.
    let looks_utf16 =
        stdout.len() >= 2 && stdout.len().is_multiple_of(2) && stdout.iter().skip(1).step_by(2).all(|b| *b == 0);
    if has_bom || looks_utf16 {
        let units: Vec<u16> = stdout
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>()
    } else {
        String::from_utf8_lossy(stdout).into_owned()
    }
}

/// Distro names from `wsl.exe -l -q` output.
pub fn parse_wsl_list(stdout: &[u8]) -> Vec<String> {
    decode_wsl_output(stdout)
        .lines()
        .map(|line| line.trim_matches(|c: char| c == '\0' || c == '\u{feff}' || c.is_whitespace()))
        .filter(|line| !line.is_empty())
        .map(|line| line.to_string())
        .collect()
}

/// The first `<root>\Git\bin\bash.exe` that exists.
pub fn git_bash_path(roots: &[PathBuf]) -> Option<PathBuf> {
    roots
        .iter()
        .map(|root| root.join("Git").join("bin").join("bash.exe"))
        .find(|path| path.is_file())
}

fn detected(id: &str, name: &str, command: Vec<String>, family: ShellFamily) -> Profile {
    Profile {
        id: id.to_string(),
        name: name.to_string(),
        command,
        family,
        cwd: None,
        env: Vec::new(),
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    }
}

/// The shells found on this machine, in the order the launcher lists them.
pub fn detect_profiles(probe: &Probe) -> Vec<Profile> {
    let mut found = Vec::new();
    if cfg!(windows) {
        if (probe.on_path)("pwsh.exe") {
            found.push(detected(
                "pwsh",
                "PowerShell 7",
                vec!["pwsh.exe".into(), "-NoLogo".into()],
                ShellFamily::PowerShell,
            ));
        }
        if (probe.on_path)("powershell.exe") {
            found.push(detected(
                "powershell",
                "Windows PowerShell",
                vec!["powershell.exe".into(), "-NoLogo".into()],
                ShellFamily::PowerShell,
            ));
        }
        if (probe.on_path)("cmd.exe") {
            found.push(detected(
                "cmd",
                "Command Prompt",
                vec!["cmd.exe".into()],
                ShellFamily::Cmd,
            ));
        }
        if let Some(bash) = git_bash_path(&probe.program_roots) {
            found.push(detected(
                "git-bash",
                "Git Bash",
                vec![bash.to_string_lossy().into_owned(), "-l".into()],
                ShellFamily::Posix,
            ));
        }
        // Docker Desktop's internal distros are not shells to launch in.
        for distro in crate::wsl::user_distros(parse_wsl_list(&(probe.wsl_list)())) {
            found.push(detected(
                &format!("wsl-{}", distro.to_lowercase()),
                &distro,
                vec!["wsl.exe".into(), "-d".into(), distro.clone()],
                ShellFamily::Wsl,
            ));
        }
    } else if let Some(shell) = &probe.login_shell {
        let name = std::path::Path::new(shell)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| shell.clone());
        found.push(detected(
            "login-shell",
            &name,
            vec![shell.clone(), "-l".into()],
            ShellFamily::Posix,
        ));
    }
    found
}

/// The program an adapter agent id runs. Manifest agents are looked up through `Agents`.
pub fn agent_command(agent: &str) -> Option<&'static str> {
    match agent {
        "claude" => Some("claude"),
        "codex" => Some("codex"),
        "antigravity" => Some("agy"),
        _ => None,
    }
}

/// A program's name as the agent table knows it: the basename, lowercase, with one `.exe`, `.cmd`,
/// `.bat`, `.ps1` or `.com` removed.
pub fn program_name(exe: &str) -> String {
    let base = exe.rsplit(['/', '\\']).next().unwrap_or(exe).to_lowercase();
    for ending in [".exe", ".cmd", ".bat", ".ps1", ".com"] {
        if let Some(stem) = base.strip_suffix(ending) {
            return stem.to_string();
        }
    }
    base
}

/// The words of a command line, with single and double quotes removed.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut word, mut quote, mut open) = (String::new(), None, false);
    for c in line.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => word.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                open = true;
            }
            (None, c) if c.is_whitespace() => {
                if open || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                open = false;
            }
            (None, c) => word.push(c),
        }
    }
    if open || !word.is_empty() {
        out.push(word);
    }
    out
}

/// The program a command line runs, skipping launchers such as `npx`, `pnpm dlx` and `&`.
/// An npm package (`@scope/name`) is returned as written, without a version.
pub fn program_of(command_line: &str) -> Option<String> {
    let words = words(command_line);
    let mut rest = words.iter().map(String::as_str).peekable();
    while let Some(&word) = rest.peek() {
        let lower = word.to_lowercase();
        let skip = match lower.as_str() {
            "&" | "npx" | "bunx" | "winpty" => 1,
            "pnpm" | "yarn" => {
                let next = rest.clone().nth(1).map(str::to_lowercase);
                match (lower.as_str(), next.as_deref()) {
                    ("pnpm", Some("dlx" | "exec")) | ("yarn", Some("dlx")) => 2,
                    _ => 0,
                }
            }
            _ => 0,
        };
        if skip == 0 {
            break;
        }
        rest.nth(skip - 1);
    }
    let first = rest.next()?;
    if let Some(scoped) = first.strip_prefix('@') {
        let name = scoped.split('@').next().unwrap_or(scoped);
        return Some(format!("@{}", name.to_lowercase()));
    }
    Some(program_name(first))
}

/// The adapter agent an executable name belongs to.
pub(crate) fn adapter_of_exe(name: &str) -> Option<&'static str> {
    match name {
        "claude" => Some("claude"),
        "codex" => Some("codex"),
        "agy" => Some("antigravity"),
        _ if name.starts_with("codex-") => Some("codex"),
        _ => None,
    }
}

/// The program of the first profile that runs the adapter `agent`: its command's first word.
pub fn agent_exe(profiles: &[Profile], agent: &str) -> Option<PathBuf> {
    profiles.iter().find_map(|p| {
        let exe = p.command.first()?;
        (adapter_of_exe(&program_name(exe)) == Some(agent)).then(|| PathBuf::from(exe))
    })
}

/// The adapter agent an npm package belongs to.
pub(crate) fn adapter_of_package(name: &str) -> Option<&'static str> {
    match name {
        "@anthropic-ai/claude-code" => Some("claude"),
        "@openai/codex" => Some("codex"),
        _ => None,
    }
}

/// Node's options that take the next word as their value when written without `=` (`-r hook.js`), from `node --help`
/// (Node 26) and a few older releases' (`--experimental-policy`). Any other option is a switch, as node takes it.
const NODE_VALUE_OPTIONS: &[&str] = &[
    "-r",
    "--require",
    "--import",
    "--loader",
    "--experimental-loader",
    "-C",
    "--conditions",
    "--allow-fs-read",
    "--allow-fs-write",
    "--build-sea",
    "--build-snapshot-config",
    "--cpu-prof-dir",
    "--cpu-prof-interval",
    "--cpu-prof-name",
    "--debug-port",
    "--diagnostic-dir",
    "--disable-proto",
    "--disable-warning",
    "--dns-result-order",
    "--env-file",
    "--env-file-if-exists",
    "--es-module-specifier-resolution",
    "--experimental-config-file",
    "--experimental-default-type",
    "--experimental-package-map",
    "--experimental-policy",
    "--experimental-sea-config",
    "--experimental-specifier-resolution",
    "--experimental-test-isolation",
    "--experimental-test-tag-filter",
    "--heap-prof-dir",
    "--heap-prof-interval",
    "--heap-prof-name",
    "--heapsnapshot-near-heap-limit",
    "--heapsnapshot-signal",
    "--icu-data-dir",
    "--input-type",
    "--inspect-port",
    "--inspect-publish-uid",
    "--localstorage-file",
    "--max-http-header-size",
    "--max-old-space-size-percentage",
    "--network-family-autoselection-attempt-timeout",
    "--openssl-config",
    "--policy-integrity",
    "--redirect-warnings",
    "--report-dir",
    "--report-directory",
    "--report-filename",
    "--report-signal",
    "--secure-heap",
    "--secure-heap-min",
    "--security-revert",
    "--snapshot-blob",
    "--test-concurrency",
    "--test-coverage-branches",
    "--test-coverage-exclude",
    "--test-coverage-functions",
    "--test-coverage-include",
    "--test-coverage-lines",
    "--test-global-setup",
    "--test-isolation",
    "--test-name-pattern",
    "--test-random-seed",
    "--test-reporter",
    "--test-reporter-destination",
    "--test-rerun-failures",
    "--test-shard",
    "--test-skip-pattern",
    "--test-timeout",
    "--title",
    "--tls-cipher-list",
    "--tls-keylog",
    "--trace-event-categories",
    "--trace-event-file-pattern",
    "--trace-require-module",
    "--unhandled-rejections",
    "--use-largepages",
    "--v8-pool-size",
    "--watch-kill-signal",
    "--watch-path",
];

/// Node's options after which it runs no script file: code given on the line, a package.json script, a syntax check,
/// or the test runner, whose test files run in node processes of their own.
const NODE_NO_SCRIPT_OPTIONS: &[&str] = &[
    "-e", "--eval", "-p", "--print", "-pe", "--run", "-c", "--check", "--test",
];

/// The script a `node` command line (its words, quotes removed) runs: the first word after node's own options, where a
/// value-taking option written without `=` takes the next word along (`-r hook.js`), and `--` ends the options. None when
/// the program isn't node, or node runs no script file (`-e`, `-p`, `--run`, stdin's `-`). Words after the script are the
/// script's own arguments, never what runs.
fn node_script(argv: &[String]) -> Option<&str> {
    if program_name(argv.first()?) != "node" {
        return None;
    }
    let mut words = argv.iter().skip(1).map(String::as_str);
    while let Some(word) = words.next() {
        if word == "--" {
            return words.next();
        }
        if word == "-" || !word.starts_with('-') {
            return (word != "-").then_some(word);
        }
        // Node takes `_` for `-` inside an option's name (`--input_type`); the tables spell each with `-`.
        let (name, inline_value) = word.split_once('=').map_or((word, false), |(name, _)| (name, true));
        let name = name.replace('_', "-");
        if NODE_NO_SCRIPT_OPTIONS.contains(&name.as_str()) {
            return None;
        }
        if !inline_value && NODE_VALUE_OPTIONS.contains(&name.as_str()) {
            words.next();
        }
    }
    None
}

/// The agent a node-run command line (its words, quotes removed) starts: the program is `node` and the script it runs
/// (`node_script`) is Qwen Code's or Claude Code's npm package's. Detection only: Qwen Code is a recognised harness
/// (#360), and its node processes name no program the recognised table could match.
/// - Qwen Code: the npm package (`...\@qwen-code\qwen-code\...`) or the standalone install (`...\qwen-code\lib\cli-entry.js`
///   or `...\qwen-code\lib\cli.js`, where the launcher's path may hold `bin\..\`).
/// - Claude Code: the npm package's `...\@anthropic-ai\claude-code\cli.js`, which the `claude` shim runs in Git Bash or cmd.
///
/// A typed `qwen` or `claude` is named by the program itself; this is for the node processes below it. The watcher reads
/// it through `agent_of_runtime`.
#[cfg(test)]
pub(crate) fn agent_of_node_argv(argv: &[String]) -> Option<&'static str> {
    agent_of_script_path(node_script(argv)?)
}

/// `agent_of_node_argv`'s rule for the script a runtime runs.
fn agent_of_script_path(script: &str) -> Option<&'static str> {
    let parts = script_parts(script);
    if is_qwen_script(&parts) {
        Some("qwen")
    } else if is_claude_script(&parts) {
        Some("claude")
    } else {
        None
    }
}

/// A script path's parts, lowercased, with `.` dropped and `..` taken back: `bin\..\lib` is `lib`, as Qwen's launcher
/// spells its script.
fn script_parts(script: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    for part in script.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." {
            parts.pop();
        } else {
            parts.push(part.to_lowercase());
        }
    }
    parts
}

fn is_claude_script(parts: &[String]) -> bool {
    matches!(parts, [.., scope, package, file] if scope == "@anthropic-ai" && package == "claude-code" && file == "cli.js")
}

fn is_qwen_script(parts: &[String]) -> bool {
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let Some((file, folders)) = parts.split_last() else {
        return false;
    };
    // The npm package: its own folder under the scope.
    if folders.windows(2).any(|w| w == ["@qwen-code", "qwen-code"]) {
        return matches!(*file, "cli.js" | "cli-entry.js" | "index.js");
    }
    // The standalone install: `qwen-code\lib\cli.js` or `cli-entry.js`.
    matches!(*file, "cli.js" | "cli-entry.js") && folders.ends_with(&["qwen-code", "lib"])
}

/// The agent a `node` process runs, from the script its own command line (`argv`) runs (`node_script`): Qwen Code's or
/// Claude Code's (`agent_of_node_argv`), or a script inside an agent's npm package
/// (`…\node_modules\@github\copilot\index.js`), which an npm install runs as `node`. The watcher reads it through
/// `agent_of_runtime`.
#[cfg(test)]
pub(crate) fn agent_of_node(agents: &Agents, argv: &[String]) -> Option<String> {
    agent_of_script(agents, node_script(argv)?)
}

/// The agent a script file a runtime runs belongs to: Qwen Code's or Claude Code's (`agent_of_node_argv`), or a script
/// inside an agent's npm package.
fn agent_of_script(agents: &Agents, script: &str) -> Option<String> {
    if let Some(agent) = agent_of_script_path(script) {
        return Some(agent.to_string());
    }
    agents.agent_of_package(&package_of_script(script)?)
}

/// The programs whose own command line can name the harness they run, by the script or the npm package they run
/// (`agent_of_runtime`): node, bun and bunx (bun's `x`), deno and dx (deno's `x`).
const SCRIPT_RUNTIMES: &[&str] = &["node", "bun", "bunx", "deno", "dx"];

/// What a runtime's command line runs.
enum Runs<'a> {
    /// A script file, by its path: as the line spells it, or decoded from a `file:` URL (`local_file`).
    Script(Cow<'a, str>),
    /// An npm package, by its name (`@scope/name`).
    Package(String),
}

/// The npm package a package spec names: `@scope/name@1.2/bin` is `@scope/name`, with its version or tag and a bin path
/// after it dropped.
fn package_of_spec(spec: &str) -> Option<String> {
    let (scope, rest) = match spec.strip_prefix('@') {
        Some(scoped) => {
            let (scope, rest) = scoped.split_once('/')?;
            (Some(scope), rest)
        }
        None => (None, spec),
    };
    let name = rest.split(['@', '/']).next().filter(|name| !name.is_empty())?;
    Some(match scope {
        Some(scope) => format!("@{scope}/{name}"),
        None => name.to_string(),
    })
}

/// How a runtime's long option written without `=` takes its value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Takes {
    /// The next word, whatever it is (`--cwd dir`).
    Next,
    /// The next word unless it starts with `-`: deno's `--lock`, whose value is optional but needs no `=`.
    NextUnlessOption,
}

/// A runtime's options, as its own parser reads them, for finding the word it runs. An option none of these lists
/// names is a switch, or takes its value only after `=` (`--inspect=9229`); a runtime that rejects an unknown one runs
/// nothing anyway.
struct RuntimeOptions {
    /// The long options that take a value when written without `=`, and how.
    long: &'static [(&'static str, Takes)],
    /// The short letters that take a value: the rest of their word (`-rhook.js`, `-r=hook.js`), or the next word when
    /// they end it (`-Ac deno.json`).
    short: &'static [char],
    /// The short letters whose value is optional: they take the rest of their word when the letter after them is none
    /// of `letters`, and never the next word.
    short_optional: &'static [char],
    /// Every short letter the runtime knows, which may follow a `short_optional` letter in one word (deno). Empty for
    /// bun, where such a letter ends its word.
    letters: &'static [char],
    /// The options after which nothing runs from the line: code given on it (`-e`, `--eval`).
    no_script: &'static [&'static str],
}

/// Bun's options in `bun <file>` and `bun run`, from bun 1.4.2's `src/runtime/cli/Arguments.rs` (`AUTO_PARAMS`,
/// `RUN_PARAMS`), the hidden ones included, as `src/clap/streaming.rs` reads them. One declared with an optional value
/// (`-c, --config <PATH>?`, `--inspect <STR>?`, `--inspect-wait`, `--inspect-brk`) never takes the next word: its long
/// name takes a value only after `=` (`--config=x`), and the short `-c` none at all, `-c=x` included, the rest of its
/// word dropped.
const BUN_OPTIONS: RuntimeOptions = RuntimeOptions {
    long: &[
        ("--elide-lines", Takes::Next),
        ("--filter", Takes::Next),
        ("--shell", Takes::Next),
        ("--watch-kill-signal", Takes::Next),
        ("--preload", Takes::Next),
        ("--require", Takes::Next),
        ("--import", Takes::Next),
        ("--cpu-prof-name", Takes::Next),
        ("--cpu-prof-dir", Takes::Next),
        ("--cpu-prof-interval", Takes::Next),
        ("--heap-prof-name", Takes::Next),
        ("--heap-prof-dir", Takes::Next),
        ("--heap-prof-interval", Takes::Next),
        ("--install", Takes::Next),
        ("--port", Takes::Next),
        ("--origin", Takes::Next),
        ("--conditions", Takes::Next),
        ("--fetch-preconnect", Takes::Next),
        ("--max-http-header-size", Takes::Next),
        ("--dns-result-order", Takes::Next),
        ("--redirect-warnings", Takes::Next),
        ("--disable-warning", Takes::Next),
        ("--title", Takes::Next),
        ("--unhandled-rejections", Takes::Next),
        ("--console-depth", Takes::Next),
        ("--user-agent", Takes::Next),
        ("--cron-title", Takes::Next),
        ("--cron-period", Takes::Next),
        ("--trace-event-categories", Takes::Next),
        ("--trace-event-file-pattern", Takes::Next),
        ("--stack-trace-limit", Takes::Next),
        ("--main-fields", Takes::Next),
        ("--extension-order", Takes::Next),
        ("--tsconfig-override", Takes::Next),
        ("--define", Takes::Next),
        ("--drop", Takes::Next),
        ("--feature", Takes::Next),
        ("--loader", Takes::Next),
        ("--jsx-factory", Takes::Next),
        ("--jsx-fragment", Takes::Next),
        ("--jsx-import-source", Takes::Next),
        ("--jsx-runtime", Takes::Next),
        ("--env-file", Takes::Next),
        ("--cwd", Takes::Next),
    ],
    short: &['F', 'r', 'u', 'd', 'l', 'e', 'p'],
    short_optional: &['c'],
    letters: &[],
    no_script: &["-e", "--eval", "-p", "--print"],
};

/// Deno's short letters in `deno run`, its global ones included (`libs/cli_parser/src/defs.rs`): those a
/// `short_optional` letter may be followed by in one word (`parse_short_flag` looks in the subcommand's own args and the
/// root's global ones).
const DENO_RUN_LETTERS: &[char] = &['A', 'R', 'W', 'N', 'E', 'S', 'I', 'P', 'c', 'r', 'h', 'V', 'L', 'q'];

/// Deno's short letters in `deno x`: `deno run`'s with x's own `-y` and `-p`.
const DENO_X_LETTERS: &[char] = &[
    'A', 'R', 'W', 'N', 'E', 'S', 'I', 'P', 'c', 'r', 'h', 'V', 'L', 'q', 'y', 'p',
];

/// Deno's short letters whose value is optional: the permission flags, `-P`, `-r` and `-h`.
const DENO_OPTIONAL_LETTERS: &[char] = &['R', 'W', 'N', 'E', 'S', 'I', 'P', 'r', 'h'];

/// Deno's options in `deno run` and a bare `deno <specifier>`, from denoland/deno's `libs/cli_parser/src/defs.rs` at
/// `d196f635` (`RUN_SUBCOMMAND`'s args and groups, and `GLOBAL_ARGS`), as its `parse.rs` reads them: an option whose
/// value is required (`Exact(1)`, `OneOrMore`) takes the next word, `require_equals` or not; one whose value is optional
/// or may repeat takes it only after `=` (`--env-file`, `--reload`, `--allow-read`, `--v8-flags`, `--watch-exclude`),
/// except `--lock`, which has no `require_equals`.
const DENO_RUN_OPTIONS: RuntimeOptions = RuntimeOptions {
    long: &[
        ("--ext", Takes::Next),
        ("--import-map", Takes::Next),
        ("--importmap", Takes::Next),
        ("--node-modules-linker", Takes::Next),
        ("--linker", Takes::Next),
        ("--config", Takes::Next),
        ("--lock", Takes::NextUnlessOption),
        ("--cert", Takes::Next),
        ("--min-dep-age", Takes::Next),
        ("--minimum-dependency-age", Takes::Next),
        ("--inspect-publish-uid", Takes::Next),
        ("--location", Takes::Next),
        ("--seed", Takes::Next),
        ("--preload", Takes::Next),
        ("--import", Takes::Next),
        ("--require", Takes::Next),
        ("--conditions", Takes::Next),
        ("--cpu-prof-dir", Takes::Next),
        ("--cpu-prof-name", Takes::Next),
        ("--cpu-prof-interval", Takes::Next),
        ("--log-level", Takes::Next),
    ],
    short: &['c', 'L'],
    short_optional: DENO_OPTIONAL_LETTERS,
    letters: DENO_RUN_LETTERS,
    no_script: &[],
};

/// Deno's options in `deno x` (`X_SUBCOMMAND` in the same `defs.rs`): `deno run`'s but `--ext` and the CPU profile's,
/// with `-p`/`--package` and `--install-alias`, whose value is optional but needs no `=`.
const DENO_X_OPTIONS: RuntimeOptions = RuntimeOptions {
    long: &[
        ("--package", Takes::Next),
        ("--install-alias", Takes::NextUnlessOption),
        ("--import-map", Takes::Next),
        ("--importmap", Takes::Next),
        ("--node-modules-linker", Takes::Next),
        ("--linker", Takes::Next),
        ("--config", Takes::Next),
        ("--lock", Takes::NextUnlessOption),
        ("--cert", Takes::Next),
        ("--min-dep-age", Takes::Next),
        ("--minimum-dependency-age", Takes::Next),
        ("--inspect-publish-uid", Takes::Next),
        ("--location", Takes::Next),
        ("--seed", Takes::Next),
        ("--preload", Takes::Next),
        ("--import", Takes::Next),
        ("--require", Takes::Next),
        ("--conditions", Takes::Next),
        ("--log-level", Takes::Next),
    ],
    short: &['p', 'c', 'L'],
    short_optional: DENO_OPTIONAL_LETTERS,
    letters: DENO_X_LETTERS,
    no_script: &[],
};

/// The first word of `words` that is no option of the runtime's (`options`), or None when there is none or the line
/// runs code given on it. Each option's value goes to `value` with the option's name (`--cwd`, `-r`) as written. `--`
/// ends the options, and stdin's `-` runs nothing from the line.
fn operand<'a>(
    words: &mut std::slice::Iter<'a, String>,
    options: &RuntimeOptions,
    value: impl FnMut(&str, &'a str),
) -> Option<&'a str> {
    operand_after_dashes(words, options, value).map(|(word, _)| word)
}

/// `operand`, with whether the word came after `--`, where deno reads no subcommand's name.
fn operand_after_dashes<'a>(
    words: &mut std::slice::Iter<'a, String>,
    options: &RuntimeOptions,
    mut value: impl FnMut(&str, &'a str),
) -> Option<(&'a str, bool)> {
    while let Some(word) = words.next() {
        let word = word.as_str();
        if word == "--" {
            return words.next().map(|word| (word.as_str(), true));
        }
        if word == "-" || !word.starts_with('-') {
            return (word != "-").then_some((word, false));
        }
        if word.starts_with("--") {
            let (name, inline) = word
                .split_once('=')
                .map_or((word, None), |(name, given)| (name, Some(given)));
            if options.no_script.contains(&name) {
                return None;
            }
            let takes = options
                .long
                .iter()
                .find(|(long, _)| *long == name)
                .map(|(_, takes)| *takes);
            let given = match (inline, takes) {
                (Some(given), _) => Some(given),
                (None, Some(Takes::Next)) => words.next().map(String::as_str),
                (None, Some(Takes::NextUnlessOption)) => {
                    if words.as_slice().first().is_some_and(|next| !next.starts_with('-')) {
                        words.next().map(String::as_str)
                    } else {
                        None
                    }
                }
                (None, None) => None,
            };
            if let Some(given) = given {
                value(name, given);
            }
        } else if !short_options(word, words, options, &mut value) {
            return None;
        }
    }
    None
}

/// Reads one word of short options (`-Ac`, `-rhook.js`) letter by letter, as bun's and deno's parsers do: a letter in
/// `options.short` takes the rest of the word as its value (after an `=`, if one follows it), or the next word when it
/// is the last letter; one in `options.short_optional` takes the rest of the word when the letter after it is none of
/// `options.letters`, and never the next word. False when the letter that takes a value runs code given on the line
/// (`-e`).
fn short_options<'a>(
    word: &'a str,
    words: &mut std::slice::Iter<'a, String>,
    options: &RuntimeOptions,
    value: &mut impl FnMut(&str, &'a str),
) -> bool {
    let letters = &word[1..];
    for (at, letter) in letters.char_indices() {
        let rest = &letters[at + letter.len_utf8()..];
        if options.short.contains(&letter) {
            let name = format!("-{letter}");
            if options.no_script.contains(&name.as_str()) {
                return false;
            }
            let given = match rest {
                "" => words.next().map(String::as_str),
                rest => Some(rest.strip_prefix('=').unwrap_or(rest)),
            };
            if let Some(given) = given {
                value(&name, given);
            }
            return true;
        }
        let ends_word = rest.chars().next().is_some_and(|next| !options.letters.contains(&next));
        if options.short_optional.contains(&letter) && ends_word {
            return true;
        }
    }
    true
}

/// What `dx` runs from its words after the program, which deno reads as `deno x`'s after the `x`: the package its first
/// word that is no option names (`spec`), or the one `-p`/`--package` names, whose first word is then the package's bin.
fn package_runs(words: &[String], options: &RuntimeOptions, spec: fn(&str) -> Option<String>) -> Option<Runs<'static>> {
    let mut package = None;
    let first = operand(&mut words.iter(), options, |name, given| {
        if matches!(name, "-p" | "--package") {
            package = Some(given);
        }
    })?;
    spec(package.unwrap_or(first)).map(Runs::Package)
}

/// What `bunx` runs, as bun 1.4.2's `src/runtime/cli/bunx_command.rs` (`parse`) reads `words`: `bunx`'s whole command
/// line, its program included, or `bun x`'s words after `bun`. Each word that starts with `-` is a flag, read whole:
/// `-p`/`--package` takes the next word as the package and `-p=`/`--package=` the rest of its word, and any other
/// (`-`, `--`, `-p@scope/name`) is ignored. Of the other words, the first is the subcommand's own (the program, or the
/// `x`) and the next is the package spec, or the bin when `-p` named the package.
fn bunx_runs(words: &[String]) -> Option<Runs<'static>> {
    let mut words = words.iter();
    let mut package = None;
    let mut subcommand = false;
    let first = loop {
        let word = words.next()?.as_str();
        if word.starts_with('-') {
            if matches!(word, "-p" | "--package") {
                package = Some(words.next()?.as_str());
            } else if let Some(given) = word.strip_prefix("--package=").or_else(|| word.strip_prefix("-p=")) {
                package = Some(given);
            }
        } else if subcommand {
            break word;
        } else {
            subcommand = true;
        }
    };
    if first.is_empty() {
        return None;
    }
    package_of_spec(package.unwrap_or(first)).map(Runs::Package)
}

/// Bun's subcommands but `run` and `x`, their short names included, from bun 1.4.2's `which` (`src/runtime/cli/mod.rs`): none
/// runs a script file from the line.
const BUN_SUBCOMMANDS: &[&str] = &[
    "init",
    "build",
    "bun",
    "discord",
    "upgrade",
    "completions",
    "getcompletes",
    "link",
    "unlink",
    "repl",
    "i",
    "install",
    "ci",
    "c",
    "create",
    "test",
    "pm",
    "add",
    "a",
    "update",
    "up",
    "patch",
    "patch-commit",
    "r",
    "remove",
    "rm",
    "uninstall",
    "help",
    "exec",
    "outdated",
    "publish",
    "audit",
    "info",
    "dedupe",
    "prune",
    "deploy",
    "cloud",
    "config",
    "use",
    "auth",
    "login",
    "logout",
    "whoami",
    "list",
    "why",
];

/// What a `bun` command line (its words after the program) runs, as bun 1.4.2 reads it. Its subcommand is the first
/// word that doesn't start with `-`, no option's value skipped, or one that starts with `-e`, which runs code given on
/// the line (`which` in `src/runtime/cli/mod.rs`):
/// - `x`: the package `bunx` reads from the same words.
/// - `run`: the script path of `bun run <path>`, the line's first word that is no option, or its second when the first
///   is `run` itself (`Arguments.rs` and `exec_with_cfg` drop that `run`).
/// - Another subcommand (`test`, `install`): nothing.
/// - Any other word: the script path of `bun <path>`, the line's first word that is no option.
fn bun_runs(all: &[String]) -> Option<Runs<'_>> {
    let subcommand = all
        .iter()
        .map(String::as_str)
        .find(|word| word.is_empty() || !word.starts_with('-') || word.starts_with("-e"));
    let mut words = all.iter();
    match subcommand {
        Some("x") => bunx_runs(all),
        Some("run") => {
            let script = match operand(&mut words, &BUN_OPTIONS, |_, _| {})? {
                "run" => operand(&mut words, &BUN_OPTIONS, |_, _| {})?,
                script => script,
            };
            Some(Runs::Script(Cow::Borrowed(script)))
        }
        Some(subcommand) if BUN_SUBCOMMANDS.contains(&subcommand) => None,
        // A `run` or an `x` here is a file name, as is any other word, which no script path matches unless it is one.
        _ => operand(&mut words, &BUN_OPTIONS, |_, _| {}).map(|script| Runs::Script(Cow::Borrowed(script))),
    }
}

/// The npm package a deno specifier names: `npm:@scope/name@1.2/bin` is `@scope/name`. Another scheme (`jsr:`, a URL)
/// names none. `deno x` also takes a spec without `npm:`.
fn package_of_deno_spec(spec: &str) -> Option<String> {
    let spec = spec.strip_prefix("npm:").unwrap_or(spec);
    if spec.contains(':') {
        return None;
    }
    package_of_spec(spec)
}

/// Deno's global options, long and short, each with whether `resolve_subcommand` skips the word after it when it is
/// written without `=` (long) or alone in its word (short): all but the switches, `--env-file` and `--help` included,
/// though `deno run` itself gives them a value only after `=` (`GLOBAL_ARGS` in `libs/cli_parser/src/defs.rs` at
/// `d196f635`). Their aliases (`--env`, `-v`) aren't read there.
const DENO_GLOBAL_OPTIONS: &[(&str, char, bool)] = &[
    ("env-file", '\0', true),
    ("help", 'h', true),
    ("version", 'V', false),
    ("log-level", 'L', true),
    ("quiet", 'q', false),
];

/// Deno's subcommands and their aliases (`DENO_ROOT` in the same `defs.rs`).
const DENO_SUBCOMMANDS: &[&str] = &[
    "run",
    "watch",
    "serve",
    "eval",
    "fmt",
    "lint",
    "test",
    "upgrade",
    "cache",
    "check",
    "info",
    "doc",
    "task",
    "bench",
    "compile",
    "coverage",
    "repl",
    "install",
    "i",
    "uninstall",
    "types",
    "completions",
    "init",
    "create",
    "jupyter",
    "publish",
    "add",
    "remove",
    "rm",
    "outdated",
    "update",
    "deploy",
    "sandbox",
    "clean",
    "list",
    "link",
    "unlink",
    "approve-scripts",
    "approve-builds",
    "lsp",
    "vendor",
    "bundle",
    "audit",
    "why",
    "transpile",
    "bump-version",
    "ci",
    "desktop",
    "pack",
    "x",
    "json_reference",
    "help",
];

/// The subcommand a `deno` command line (its words after the program) names, as deno's `resolve_subcommand`
/// (`libs/cli_parser/src/parse.rs` at `d196f635`) finds it: the first word past deno's global options
/// (`DENO_GLOBAL_OPTIONS`), when it is a subcommand's name. Any other option, `--`, or a word that is none leaves the
/// line to `deno run`, its default (None).
fn deno_subcommand(words: &[String]) -> Option<&str> {
    let mut words = words.iter().map(String::as_str);
    while let Some(word) = words.next() {
        let global = if word == "--" {
            None
        } else if word.starts_with("--") {
            let name = word.trim_start_matches('-');
            let name = name.split('=').next().unwrap_or(name);
            DENO_GLOBAL_OPTIONS
                .iter()
                .find(|(long, ..)| *long == name)
                .map(|(.., value)| *value && !word.contains('='))
        } else if let Some(letter) = word.strip_prefix('-').and_then(|letters| letters.chars().next()) {
            DENO_GLOBAL_OPTIONS
                .iter()
                .find(|(_, short, _)| *short == letter)
                .map(|(.., value)| *value && word.len() == 2)
        } else {
            return DENO_SUBCOMMANDS.contains(&word).then_some(word);
        };
        match global {
            Some(true) => _ = words.next(),
            Some(false) => {}
            None => return None,
        }
    }
    None
}

/// What a `deno` command line (its words after the program) runs, read as deno's own parser reads it
/// (`libs/cli_parser/src/parse.rs` at `d196f635`): it finds the subcommand (`deno_subcommand`), then reads every word
/// with that subcommand's options, its name dropped where it is the first word that is no option. `deno run`, and a
/// line with no subcommand, runs the `npm:` package or the script its first such word names; `deno x` runs the package
/// its spec names, or the one `-p`/`--package` names; any other subcommand (`task`, `test`) runs nothing from the line.
fn deno_runs<'a>(all: &'a [String]) -> Option<Runs<'a>> {
    let (subcommand, options) = match deno_subcommand(all) {
        None => (None, &DENO_RUN_OPTIONS),
        Some("run") => (Some("run"), &DENO_RUN_OPTIONS),
        Some("x") => (Some("x"), &DENO_X_OPTIONS),
        Some(_) => return None,
    };
    let mut words = all.iter();
    let mut package = None;
    let mut value = |name: &str, given: &'a str| {
        if matches!(name, "-p" | "--package") {
            package = Some(given);
        }
    };
    let (mut first, after_dashes) = operand_after_dashes(&mut words, options, &mut value)?;
    if !after_dashes && subcommand == Some(first) {
        first = operand(&mut words, options, &mut value)?;
    }
    if subcommand == Some("x") {
        return package_of_deno_spec(package.unwrap_or(first)).map(Runs::Package);
    }
    if first.starts_with("npm:") {
        return package_of_deno_spec(first).map(Runs::Package);
    }
    let path = local_file(first)?;
    // A script in a `node_modules` (`--node-modules-dir`) is named as a node's is. One in deno's npm cache is named by its
    // folder there, unless a `node_modules` package holds the file: a package's own cache-shaped folders (its fixtures)
    // are the package's. The folder after a `node_modules` is no package's when it starts with `.` or `_`
    // (`DENO_DIR=/w/node_modules/.cache/deno`): npm names and scopes can't (npm/cli's `package-json.md`, "name": "The
    // names of scoped packages can begin with a dot or an underscore. This is not permitted without a scope", and
    // `scope.md`: a scope has "no leading dots or underscores").
    let parts = script_parts(&path);
    let in_package = node_modules_package(&parts).is_some_and(|package| !package.starts_with(['.', '_']));
    match deno_cache_package(&parts) {
        Some(package) if !in_package => Some(Runs::Package(package)),
        _ => Some(Runs::Script(path)),
    }
}

/// The path of the file a deno specifier names on this PC: a plain path as it is, `%` included, or a `file:` URL's path
/// (`///C:/w`, `///home/u`, whose parts `script_parts` reads), its `%XX` decoded as deno's URL parser decodes them
/// (`%2e%2e` is `..`, `jos%C3%A9` is `josé`). None for a URL of any other scheme (`https:`, `jsr:`, `data:`), a module
/// deno fetches or builds, and for a `file:` URL whose decoded folder holds a separator (`%2F`), which is no folder of
/// the file's. A drive letter (`C:`) is no scheme.
fn local_file(specifier: &str) -> Option<Cow<'_, str>> {
    match specifier.split_once(':') {
        Some((scheme, path)) if scheme.eq_ignore_ascii_case("file") => file_url_path(path),
        Some((scheme, _))
            if scheme.len() > 1
                && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) =>
        {
            None
        }
        _ => Some(Cow::Borrowed(specifier)),
    }
}

/// A `file:` URL's path with each `%XX` decoded, as the WHATWG URL parser deno uses does: lossy to UTF-8, and a `%` not
/// followed by two hex digits kept as it is. None when a decoded folder holds `/` or `\`.
fn file_url_path(path: &str) -> Option<Cow<'_, str>> {
    if !path.contains('%') {
        return Some(Cow::Borrowed(path));
    }
    let mut decoded = Vec::with_capacity(path.len());
    for (at, folder) in path.split(['/', '\\']).enumerate() {
        if at > 0 {
            decoded.push(b'/');
        }
        let bytes = folder.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let hex = |b: u8| char::from(b).to_digit(16);
            match (
                bytes[i],
                bytes.get(i + 1).and_then(|b| hex(*b)),
                bytes.get(i + 2).and_then(|b| hex(*b)),
            ) {
                (b'%', Some(high), Some(low)) => {
                    let byte = (high * 16 + low) as u8;
                    if matches!(byte, b'/' | b'\\') {
                        return None;
                    }
                    decoded.push(byte);
                    i += 3;
                }
                (byte, ..) => {
                    decoded.push(byte);
                    i += 1;
                }
            }
        }
    }
    Some(Cow::Owned(String::from_utf8_lossy(&decoded).into_owned()))
}

/// The npm package a file in deno's npm cache belongs to, from its path's parts (`script_parts`):
/// `<DENO_DIR>/npm/<registry host>/[@scope/]<name>/<version>/<file…>` (`deno_cache_dir`'s `npm.rs`), whose version
/// folder starts with a digit (`1.2.0`, `1.2.0_1`). `deno x` runs a package's bin from there, on Linux and macOS in
/// place of itself (`cli/tools/x.rs`, `run_js_file`). The first `npm` folder that fits is the cache's.
fn deno_cache_package(parts: &[String]) -> Option<String> {
    parts
        .iter()
        .enumerate()
        .filter(|(_, part)| *part == "npm")
        .find_map(|(at, _)| {
            let (package, rest) = match parts.get(at + 2..)? {
                [scope, name, rest @ ..] if scope.starts_with('@') => (format!("{scope}/{name}"), rest),
                [name, rest @ ..] => (name.clone(), rest),
                [] => return None,
            };
            match rest {
                [version, _, ..] if version.starts_with(|c: char| c.is_ascii_digit()) => Some(package),
                _ => None,
            }
        })
}

/// What a runtime's command line (its words, quotes removed) runs, by its program (`SCRIPT_RUNTIMES`).
fn runtime_runs(argv: &[String]) -> Option<Runs<'_>> {
    match program_name(argv.first()?).as_str() {
        "node" => node_script(argv).map(|script| Runs::Script(Cow::Borrowed(script))),
        "bun" => bun_runs(&argv[1..]),
        "bunx" => bunx_runs(argv),
        "deno" => deno_runs(&argv[1..]),
        "dx" => package_runs(&argv[1..], &DENO_X_OPTIONS, package_of_deno_spec),
        _ => None,
    }
}

/// The agent a runtime process runs (`SCRIPT_RUNTIMES`), from what its own command line (`argv`) runs: a script, named
/// as a node's is (`agent_of_node`). Only that names it: a runtime option's value and the words after it never do.
pub(crate) fn agent_of_runtime(agents: &Agents, argv: &[String]) -> Option<String> {
    match runtime_runs(argv)? {
        Runs::Script(script) => agent_of_script(agents, &script),
        Runs::Package(package) => agents.agent_of_package(&package),
    }
}

/// The npm package a script is a file of: the folder after the path's last `node_modules`, with its scope
/// (`@scope/name`) when it has one.
fn package_of_script(script: &str) -> Option<String> {
    node_modules_package(&script_parts(script))
}

/// `package_of_script`'s package, from a script's parts (`script_parts`).
fn node_modules_package(parts: &[String]) -> Option<String> {
    let at = parts.iter().rposition(|part| part == "node_modules")?;
    let name = parts.get(at + 1)?;
    if name.starts_with('@') {
        Some(format!("{name}/{}", parts.get(at + 2)?))
    } else {
        Some(name.clone())
    }
}

/// The agent a foreground process chain (outermost first) runs, if any: the outermost process that is one, the first
/// agent the shell started, since an agent below it is its child (a `codex exec` its Bash tool runs). A process is an
/// agent by its program's name, or a runtime (`node`, `bun`, `deno`, `SCRIPT_RUNTIMES`) by the script or package its own
/// command line runs (`agent_of_runtime`), which `argv` reads for the process at that place in the chain: an npm install
/// runs as `node`, and bun or deno run one in themselves. Only what runs names an agent, never the command line a shell
/// reports (OSC 633;E), which is text any program can print.
pub fn agent_in(agents: &Agents, chain: &[String], argv: impl FnMut(usize) -> Option<Vec<String>>) -> Option<String> {
    agent_in_files(agents, chain, argv, |_| None)
}

/// `agent_in`, where a process whose program name only an install folder tells apart (`agent`) is named by its program
/// file, which `file` reads for the process at that place in the chain (`Agents::agent_of_process`): Grok Build's or
/// Cursor CLI's `agent.exe` where either installs it, and no harness's anywhere else.
pub fn agent_in_files(
    agents: &Agents,
    chain: &[String],
    argv: impl FnMut(usize) -> Option<Vec<String>>,
    file: impl FnMut(usize) -> Option<std::path::PathBuf>,
) -> Option<String> {
    agent_place(agents, chain, argv, file).map(|(_, agent)| agent)
}

/// `agent_in_files`, with the place in the chain of the process that names the agent.
pub(crate) fn agent_place(
    agents: &Agents,
    chain: &[String],
    mut argv: impl FnMut(usize) -> Option<Vec<String>>,
    mut file: impl FnMut(usize) -> Option<std::path::PathBuf>,
) -> Option<(usize, String)> {
    chain.iter().enumerate().find_map(|(at, name)| {
        agents
            .agent_of_process(name, || file(at))
            .or_else(|| runtime_agent(agents, name, || argv(at)))
            .map(|agent| (at, agent))
    })
}

/// `agent_in_files` for the typing check (#509, the lead's ruling): a process whose program name only an install folder
/// tells apart (`agent`) is the harness of the folder it is installed in, and where none placed it (its file is elsewhere
/// or can't be read) it is `recognised::unplaced`'s id, whatever an own agent's `exe_names` claim: it may be Grok
/// Build's or Cursor CLI's, so nothing is typed into it. Never a row's naming, which shows no guess.
pub fn agent_in_for_typing(
    agents: &Agents,
    chain: &[String],
    mut argv: impl FnMut(usize) -> Option<Vec<String>>,
    mut file: impl FnMut(usize) -> Option<std::path::PathBuf>,
) -> Option<String> {
    use crate::agents::recognised::{installed_as, named_by_install, unplaced};
    chain.iter().enumerate().find_map(|(at, name)| {
        if adapter_of_exe(name).is_none() && named_by_install(name) {
            return Some(
                file(at)
                    .as_deref()
                    .and_then(installed_as)
                    .map_or_else(|| unplaced(name), |r| r.id.to_string()),
            );
        }
        agents
            .agent_of_exe(name)
            .or_else(|| runtime_agent(agents, name, || argv(at)))
    })
}

/// The agent a runtime process (`SCRIPT_RUNTIMES`) named `name` runs, from its own words, which `argv` reads only for a
/// runtime (`agent_of_runtime`).
fn runtime_agent(agents: &Agents, name: &str, argv: impl FnOnce() -> Option<Vec<String>>) -> Option<String> {
    SCRIPT_RUNTIMES
        .contains(&name)
        .then(argv)
        .flatten()
        .and_then(|words| agent_of_runtime(agents, &words))
}

/// Which conversation a resumed agent should pick up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResumeTarget<'a> {
    /// The CLI's own "last conversation in this folder".
    Last,
    /// One conversation by the CLI's session id. Claude Code, Codex and Antigravity take one.
    Session(&'a str),
    /// `Session`, in the folder the conversation is its own (the history recorder's, the owner's ruling 48), as the
    /// profile's shell names it. Codex is told it with `-C`, so its "Working directory" picker never appears (ruling
    /// 49); the others find the conversation by its id.
    SessionIn(&'a str, &'a str),
    /// A new conversation that starts from one by the CLI's session id, leaving the original as it is.
    /// Only Claude Code can fork; every other agent continues its last conversation as `Last` does.
    Fork(&'a str),
}

/// The arguments that make an agent continue a conversation: the one named by `target` when the CLI
/// can name it, otherwise its last conversation in the current folder.
/// A manifest agent continues its last conversation for every target; one without `continue` starts fresh.
pub fn resume_args(agents: &Agents, agent: &str, target: ResumeTarget) -> Vec<String> {
    if let Some(m) = agents.manifest(agent) {
        return m.continue_args.clone().unwrap_or_default();
    }
    let args: Vec<&str> = match (agent, target) {
        ("claude", ResumeTarget::Session(id) | ResumeTarget::SessionIn(id, _)) => vec!["--resume", id],
        ("claude", ResumeTarget::Fork(id)) => vec!["--resume", id, "--fork-session"],
        ("claude", ResumeTarget::Last) => vec!["--continue"],
        ("codex", ResumeTarget::Session(id)) => vec!["resume", id],
        ("codex", ResumeTarget::SessionIn(id, dir)) => vec!["resume", "-C", dir, id],
        ("codex", _) => vec!["resume", "--last"],
        ("antigravity", ResumeTarget::Session(id) | ResumeTarget::SessionIn(id, _)) => vec!["--conversation", id],
        ("antigravity", _) => vec!["--continue"],
        _ => Vec::new(),
    };
    args.into_iter().map(String::from).collect()
}

/// `target` with its folder as a shell of `family` names it: a WSL distro's harness reads a Linux path, so a folder on
/// the distro's share, or on a drive, is the distro's own path (`held` keeps that text). A folder the distro can't
/// name drops to the conversation by id alone, never a wrong folder. Command Prompt can't pass a folder that needs
/// quoting, so its target is the conversation by id alone too: its process already starts in the folder (#410). Any
/// other shell's target is as it was.
pub fn in_shell<'a>(
    family: ShellFamily,
    target: Option<ResumeTarget<'a>>,
    held: &'a mut Option<String>,
) -> Option<ResumeTarget<'a>> {
    match target {
        Some(ResumeTarget::SessionIn(id, _)) if family == ShellFamily::Cmd => Some(ResumeTarget::Session(id)),
        Some(ResumeTarget::SessionIn(id, dir)) if family == ShellFamily::Wsl => {
            let dir = Path::new(dir);
            *held = crate::wsl::share_to_linux(dir).or_else(|| crate::wsl::to_linux("", dir));
            Some(match held.as_deref() {
                Some(linux) => ResumeTarget::SessionIn(id, linux),
                None => ResumeTarget::Session(id),
            })
        }
        other => other,
    }
}

/// What to type into `agent`'s prompt so it reads the image at `path`: the absolute path in quotes.
pub fn attachment_ref(agent: Option<&str>, path: &Path) -> String {
    match agent {
        Some("claude") => format!("\"{}\"", path.display()),
        // Codex attaches an image from a path pasted alone, so the reference is the path and nothing else.
        Some("codex") => format!("\"{}\"", path.display()),
        Some("antigravity") => format!("\"{}\"", path.display()),
        _ => format!("\"{}\"", path.display()),
    }
}

/// The command that asks `agent` to review the changes: its own, where it has one. The table in
/// `src/features/changes/review.ts` must hold the same pairs; a test pins the two.
pub fn review_command(agent: Option<&str>) -> Option<&'static str> {
    match agent {
        Some("claude") => Some("/code-review"),
        Some("codex") => Some("/review"),
        _ => None,
    }
}

/// The request typed for an agent with no review command: the changes against `base`, or the uncommitted ones.
pub fn review_request(base: Option<&str>) -> String {
    match base {
        Some(base) => format!(
            "Review the changes in this checkout against {base}, file by file, and list each problem with its file and line."
        ),
        None => "Review the uncommitted changes in this checkout, file by file, and list each problem with its file and line."
            .to_string(),
    }
}

/// How review comments reach an agent: pasted into its prompt, or written to a file it is told to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentsDelivery {
    Paste,
    File,
}

/// The most characters of comments that are pasted. S16 (`docs/spikes/S16-multiline-paste.md`) found no smaller limit.
pub const PASTE_MAX: usize = 16_000;

/// How `agent` takes multi-line comments, from S16: every CLI it tried takes a bracketed paste of several lines as one
/// entry; any other program gets a file.
pub fn comments_delivery(agent: Option<&str>) -> CommentsDelivery {
    match agent {
        Some("claude") => CommentsDelivery::Paste,
        Some("codex") => CommentsDelivery::Paste,
        Some("antigravity") => CommentsDelivery::Paste,
        _ => CommentsDelivery::File,
    }
}

/// What to type for a path dropped on a session whose shell is `family`: the agent's reference, unless
/// the name holds a character the shell would act on inside double quotes. Then it is the shell's own
/// single quoting, since the agent may have exited and left the shell's prompt behind.
pub fn dropped_path_ref(agent: Option<&str>, family: ShellFamily, path: &Path) -> String {
    let text = path.to_string_lossy();
    match family {
        ShellFamily::PowerShell if text.contains(['$', '`', '\u{201C}', '\u{201D}', '\u{201E}']) => {
            powershell_quote(&text)
        }
        ShellFamily::Posix | ShellFamily::Wsl if text.contains(['$', '`', '!']) => posix_quote(&text),
        // cmd runs nothing from inside "…".
        _ => attachment_ref(agent, path),
    }
}

/// The CLI's own flags for starting `agent` in `mode`. Hooks are off, so these are the native column of
/// PLAN "Session modes". `sessionModes.ts` (`launchArgs` with hooks off) must show the same flags.
/// Codex has no plan flag, so Plan starts like Manual.
/// An adapter always has an answer, possibly no flags. A manifest agent has one only for a mode it maps,
/// and an unknown agent has none.
pub fn mode_args(agents: &Agents, agent: &str, mode: SessionMode) -> Option<Vec<String>> {
    use SessionMode::*;
    let adapter: Option<&[&str]> = match (agent, mode) {
        ("claude", Manual) => Some(&["--permission-mode", "manual"]),
        ("claude", Plan) => Some(&["--permission-mode", "plan"]),
        ("claude", AutoEdit) => Some(&["--permission-mode", "acceptEdits"]),
        ("claude", FullAuto) => Some(&["--permission-mode", "auto"]),
        ("claude", Bypass) => Some(&["--permission-mode", "bypassPermissions"]),
        ("claude", DontAsk) => Some(&["--permission-mode", "dontAsk"]),
        ("codex", Manual | Plan) => Some(&["--sandbox", "read-only", "--ask-for-approval", "on-request"]),
        ("codex", AutoEdit) => Some(&["--sandbox", "workspace-write", "--ask-for-approval", "on-request"]),
        ("codex", FullAuto) => Some(&["--approve-for-me"]),
        ("codex", Bypass) => Some(&["--dangerously-bypass-approvals-and-sandbox"]),
        ("antigravity", Plan) => Some(&["--mode", "plan"]),
        ("antigravity", AutoEdit) => Some(&["--mode", "accept-edits"]),
        ("antigravity", FullAuto) => Some(&["--mode", "auto"]),
        ("antigravity", Bypass) => Some(&["--dangerously-skip-permissions"]),
        ("codex" | "antigravity", _) => Some(&[]),
        _ => None,
    };
    if let Some(flags) = adapter {
        return Some(flags.iter().map(|f| f.to_string()).collect());
    }
    agents.manifest(agent)?.modes.get(&mode).cloned()
}

/// `'text'` for PowerShell, where a quote inside is doubled. PowerShell also treats the
/// curly single quotes (U+2018 to U+201B) as quotes, so those are doubled too.
pub(crate) fn powershell_quote(text: &str) -> String {
    let mut quoted = String::from("'");
    for c in text.chars() {
        quoted.push(c);
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            quoted.push(c);
        }
    }
    quoted.push('\'');
    quoted
}

/// `'text'` for POSIX shells, where a quote inside becomes `'\''`.
pub(crate) fn posix_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// True when the profile runs `powershell.exe` (Windows PowerShell 5, not `pwsh.exe`).
fn is_windows_powershell_5(profile: &Profile) -> bool {
    profile
        .command
        .first()
        .is_some_and(|exe| program_name(exe) == "powershell")
}

/// What `build_argv` puts first: a name the shell looks up, or a path to one file.
#[derive(Clone, Copy, Debug)]
pub enum Program<'a> {
    Name(&'a str),
    Path(&'a Path),
    /// A batch file by its full path, in the line a tab starts its harness with (`start_line`). Whichever shell runs that
    /// line, a cmd reads it again, so it is written for both, and it runs in the batch file's scope (`batch_scope`).
    Batch(&'a Path),
}

impl<'a> Program<'a> {
    /// A command holding a path separator is a path; any other is a name.
    pub fn of_command(command: &'a str) -> Self {
        if command.contains(['/', '\\']) {
            Program::Path(Path::new(command))
        } else {
            Program::Name(command)
        }
    }
}

/// True when `word` can go into a command line as it is: `[A-Za-z0-9._:/\\=-]` and not empty.
pub(crate) fn is_plain_word(word: &str) -> bool {
    !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '/' | '\\' | '=' | '-'))
}

/// Whether PowerShell would hand on the plain word `word` as anything but one argument, were it bare. It ends a word that
/// starts with one `-` at a `.`; a script gets the two sides of a `:` in one apart, and no `--` at all. Measured in Windows
/// PowerShell 5.1 and PowerShell 7 (#563).
fn powershell_splits(word: &str) -> bool {
    word == "--" || (word.starts_with('-') && !word.starts_with("--") && word.contains(['.', ':']))
}

/// Whether `path`, written with `\`, names one file wherever a shell is: it starts at a drive's root or at a share.
/// Reads the text only.
fn is_full_windows_path(path: &str) -> bool {
    let on_drive = matches!(path.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic());
    let on_share = path
        .strip_prefix(r"\\")
        .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('\\'));
    on_drive || on_share
}

/// Why Command Prompt can't start `file` by its path, to follow "{name} was found only as "; None when it can. The path
/// is a full one, and the file has an ending: a program's, or one Windows opens with another program, such as `.py`. A
/// file with no ending, such as the shell script npm puts beside its `.cmd`, isn't run.
pub(crate) fn cmd_cant_run(file: &Path) -> Option<String> {
    let shown = file.display();
    let Some(text) = file.to_str().map(|text| text.replace('/', "\\")) else {
        return Some(format!(
            "{shown}, and that path has a character Command Prompt can't be given"
        ));
    };
    if !is_full_windows_path(&text) {
        return Some(format!(
            "{shown}, through a relative folder on PATH, and Command Prompt starts a harness by its full path"
        ));
    }
    file.extension()
        .is_none()
        .then(|| format!("{shown}, and Command Prompt doesn't run a file with no ending such as .exe or .cmd"))
}

/// `program`, a full path, as Command Prompt's line names it: one word that runs that file, or why no line can. A path
/// with a space is in quotes: cmd hands the program the word as it is written, and only quotes keep the space from ending
/// the program's own path and shifting its arguments (`cmd_words` brings the quotes to cmd). So is one with a `!` and
/// another character cmd acts on, which only quotes keep whole whether the person's cmd has delayed expansion on or not.
/// Any other is escaped (`cmd_escaped`).
fn cmd_program(program: &str) -> Result<String, String> {
    let path = program.replace('/', "\\");
    // A guard: a line in Command Prompt always says which file it runs, so a name or a relative path gets none.
    if !is_full_windows_path(&path) {
        return Err(format!(
            "Command Prompt starts a harness by its full path, and \"{program}\" isn't one. Use PowerShell."
        ));
    }
    // No Windows file name holds these, and `^` escapes none of them.
    if path.contains(|c: char| c == '"' || c.is_control()) {
        return Err("Command Prompt can't start a program whose path has a quote or a control character.".into());
    }
    let (space, bang) = (path.contains(' '), path.contains('!'));
    let percents = path.matches('%').count() > 1;
    // A guard: no line keeps such a path whole. Inside quotes nothing escapes a `%`, so the text between two could be read
    // as a variable's name, and beside a `!` neither quotes nor an escape keeps one, a `^` or another `!`, under every
    // option of cmd.
    let refused = match (space, bang) {
        _ if path.matches('!').count() > 1 => Some("more than one !"),
        (true, _) if percents => Some("a space and more than one %"),
        (_, true) if percents => Some("a ! and more than one %"),
        (_, true) if path.contains('^') => Some("a ! and a ^"),
        _ => None,
    };
    if let Some(refused) = refused {
        // PowerShell hands a batch file's path to a cmd that reads the `%` too, and starts none from a folder with `;;`. A
        // program it looks up by its word, and it finds none in a folder of PATH with a `;`.
        let powershell_cant = if is_batch(Path::new(&path)) {
            percents || path.contains(";;")
        } else {
            path.contains(';')
        };
        let instead = if powershell_cant { "" } else { " Use PowerShell." };
        return Err(format!(
            "Command Prompt can't start a program whose path has {refused}.{instead}"
        ));
    }
    if space || (bang && path.contains(['&', '(', ')', ',', ';', '='])) {
        return Ok(format!("\"{path}\""));
    }
    Ok(cmd_escaped(&path))
}

/// `path`, which has no space, as one word outside quotes in cmd: every character cmd could act on after a `^`, and a
/// character after a `%` too, so the text between two of them is no variable's name.
fn cmd_escaped(path: &str) -> String {
    let mut word = String::with_capacity(path.len());
    let mut after_percent = false;
    for c in path.chars() {
        let plain = c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '\\' | '-');
        if !plain || after_percent {
            word.push('^');
        }
        word.push(c);
        after_percent = c == '%';
    }
    word
}

/// Windows' own cmd by its full path, and the one a Command Prompt line runs a harness in (`line_with_end` says why). A
/// harness's own line starts with a drive, a share or a quote, never with this.
const CMD: &str = r"%SystemRoot%\System32\cmd.exe";
const CMD_INNER: &str = r"%SystemRoot%\System32\cmd.exe /d /c";

/// `line` as an argument of the `cmd /c` that a Command Prompt line runs: the outer cmd reads it first and takes one `^`
/// from each pair outside quotes, and the inner one gets `line`. A `@` goes before a quote that starts it (`CMD_KEEPS`).
fn cmd_nested(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    if line.starts_with('"') {
        out.push_str(CMD_KEEPS);
        out.push(' ');
    }
    let mut quoted = false;
    for c in line.chars() {
        quoted ^= c == '"';
        if !quoted && matches!(c, '^' | '&' | '|' | '<' | '>' | '(' | ')') {
            out.push('^');
        }
        out.push(c);
    }
    out
}

/// The variable that keeps cmd from looking for a program in its current folder: with it set, whatever its value, a bare
/// word is looked for on PATH only.
const LOOKUP_VAR: &str = "NoDefaultCurrentDirectoryInExePath";

/// The file a shell of `family` starts for the harness's word `word`, looked for along `path` with the endings `pathext`,
/// as that shell looks, folder by folder:
///
/// - PowerShell: the word itself when it has an ending, then `.ps1`, then `pathext`'s, then the word with none.
/// - Git Bash: the word as it is, or with `.exe`, passing over a file bash can't run while a later folder has one it can.
///   Bash finds no batch file by a word with no ending: one is taken where there is nothing else.
///
/// A word with a folder is looked for in the same way, the whole path or below a folder of `path`. (Of a whole path with
/// no ending PowerShell takes the file with none first, which it can't start: here it is still last.) None where nothing is
/// found, off Windows, and for a WSL distro, whose PATH StackADE can't read. In Command Prompt a harness's word is its
/// file's full path already (`AgentFinder::launch_word`). Known limit: what a shell's own startup files change (its PATH, a
/// function or an alias of that name) isn't seen. Blocking: it touches the disk.
pub(crate) fn shell_file(
    family: ShellFamily,
    word: &str,
    path: &std::ffi::OsStr,
    pathext: &std::ffi::OsStr,
) -> Option<PathBuf> {
    let full = |path: &Path| is_full_windows_path(&path.to_string_lossy().replace('/', "\\"));
    if !cfg!(windows) || word.is_empty() || family == ShellFamily::Wsl {
        return None;
    }
    let dirs: Vec<PathBuf> = if full(Path::new(word)) {
        vec![PathBuf::new()]
    } else {
        // A guard: a relative folder of PATH is another one in each terminal, so no file in one is named.
        std::env::split_paths(path).filter(|dir| full(dir)).collect()
    };
    let files = |names: &[String]| -> Vec<PathBuf> {
        dirs.iter()
            .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
            .filter(|file| file.is_file())
            .collect()
    };
    let pathext = pathext.to_string_lossy();
    let mut with_endings: Vec<String> = pathext
        .split(';')
        .filter(|ending| ending.starts_with('.'))
        .map(|ending| format!("{word}{ending}"))
        .collect();
    if family == ShellFamily::Posix {
        let own = files(&[word.to_string(), format!("{word}.exe")]);
        with_endings.retain(|name| is_batch(Path::new(name)));
        return own
            .iter()
            .find(|file| bash_can_run(file))
            .or(own.first())
            .cloned()
            .or_else(|| files(&with_endings).into_iter().next());
    }
    let own_ending = Path::new(word).extension().is_some();
    let names: Vec<String> = std::iter::empty()
        .chain(own_ending.then(|| word.to_string()))
        .chain((family == ShellFamily::PowerShell).then(|| format!("{word}.ps1")))
        .chain(with_endings)
        .chain((!own_ending).then(|| word.to_string()))
        .collect();
    files(&names).into_iter().next()
}

/// Whether Git Bash takes `file` for a program: it reads its first bytes, as MSYS2 does where Windows keeps no such mark
/// (`#!`, `:` alone on a line, or a Windows program's `MZ`).
fn bash_can_run(file: &Path) -> bool {
    use std::io::Read;
    let mut start = Vec::new();
    let read = std::fs::File::open(file).and_then(|file| file.take(2).read_to_end(&mut start));
    read.is_ok() && matches!(start.as_slice(), b"#!" | b":\n" | b"MZ")
}

/// Whether `file` has one of `endings`, in any case.
fn ends_in(file: &Path, endings: &[&str]) -> bool {
    file.extension()
        .is_some_and(|own| endings.iter().any(|ending| own.eq_ignore_ascii_case(ending)))
}

/// Whether `file` is a batch file, which runs in a cmd whichever shell starts it.
pub(crate) fn is_batch(file: &Path) -> bool {
    ends_in(file, &["cmd", "bat"])
}

/// `line`, which starts a batch file in a shell of `family`, with `LOOKUP_VAR` set for that batch file and what it starts,
/// and for nothing else: a launcher that names a program by a bare word gets the one on PATH, whichever folder the
/// terminal is in, and the shell it is started from keeps the variable as it was, however the line ends. Never set for the
/// whole terminal: a person's own commands there find a program in the current folder as they always did.
pub(crate) fn batch_scope(family: ShellFamily, line: &str) -> String {
    match family {
        // `$null` takes the variable away again where there was none. `Legacy` is how PowerShell 7 starts a batch file by
        // default; a person can set another way, which would escape an argument's own quotes (`batch_argument`). It is
        // this block's alone.
        ShellFamily::PowerShell => {
            let own_quotes = if line.contains('"') {
                "$PSNativeCommandArgumentPassing = 'Legacy'; "
            } else {
                ""
            };
            format!(
                "& {{ $was = $env:{LOOKUP_VAR}; $env:{LOOKUP_VAR} = '1'; {own_quotes}try {{ {line} }} finally {{ $env:{LOOKUP_VAR} = $was }} }}"
            )
        }
        // In a cmd of its own (`CMD_INNER`), which `line_with_end` doesn't put in another. No space before the `&&`: it
        // would be part of the value.
        ShellFamily::Cmd => format!("{CMD_INNER} {}", cmd_nested(&format!("set {LOOKUP_VAR}=1&& {line}"))),
        // An assignment before a command is that command's alone.
        ShellFamily::Posix | ShellFamily::Wsl => format!("{LOOKUP_VAR}=1 {line}"),
    }
}

/// What cmd reads as nothing at all, inside quotes too: no characters of the current folder's path.
const CMD_NOTHING: &str = "%cd:~,%";

/// `text` for the cmd that runs a batch file, with each `%` a plain one: what follows it ends no variable's name. It is
/// how Rust's own library writes one for a batch file, and it holds inside quotes, where a `^` escapes nothing.
fn cmd_percents(text: &str) -> String {
    text.replace('%', &format!("%{CMD_NOTHING}"))
}

/// `text` as one argument of a batch file, in quotes of its own, for PowerShell to hand on as it is. PowerShell puts an
/// argument in quotes only where it has a space, and escapes no quote in it, so cmd would act on the rest. Here cmd is
/// inside quotes from end to end (a quote is two, and a `\` before it is doubled, which the program reads as one of each).
/// PowerShell counts no quote that follows a `\`, and would then add quotes of its own: `CMD_NOTHING` stands between.
/// Measured in Windows PowerShell 5.1 and PowerShell 7 (#563).
fn batch_argument(text: &str) -> String {
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in text.chars() {
        if c == '"' {
            if slashes > 0 {
                out.push_str(&"\\".repeat(slashes));
                out.push_str(CMD_NOTHING);
            }
            out.push('"');
        }
        out.push(c);
        if c == '%' {
            out.push_str(CMD_NOTHING);
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
    }
    out.push_str(&"\\".repeat(slashes));
    out.push('"');
    out
}

/// How a shell of Git Bash's kind starts a batch file: by Windows' own cmd, named here. MSYS2 starts one for a batch file by
/// itself, but where the path has a space and an argument is in quotes, cmd takes the path's first word for the program.
/// `./d/c` is cmd's `/d /c`, which it takes from anywhere in a word: MSYS2 makes a path of a word that starts with `/`,
/// and `//c`, its way round that, fails where the person turned that off (`MSYS_NO_PATHCONV`).
const POSIX_CMD: &str = r#""$SYSTEMROOT"/System32/cmd.exe ./d/c"#;

/// The batch file `path` as an argument of `POSIX_CMD`: MSYS2 puts one with a space in quotes, and only that one.
fn posix_batch_path(path: &str) -> String {
    let path = path.replace('/', "\\");
    // MSYS2 makes one `\` of two, which would leave a share's path with one.
    let share = if path.starts_with(r"\\") { "\\" } else { "" };
    if path.contains(' ') {
        format!(
            "{CMD_KEEPS} {}",
            posix_quote(&format!("{share}{}", cmd_percents(&path)))
        )
    } else {
        posix_quote(&format!("{share}{}", cmd_escaped(&path)))
    }
}

/// What cmd reads as nothing, as it does `CMD_NOTHING`, with a space in it: MSYS2 puts an argument that has one in quotes,
/// and so does what starts a Command Prompt (`cmd_words`).
const CMD_NOTHING_SPACED: &str = "%cd:~, 0%";

/// Whether a shell of Git Bash's kind can give `text` to a batch file as it is: neither cmd nor MSYS2 reads anything in it
/// for itself. MSYS2 makes another path of some words with a `/`, and one `\` of two.
fn posix_batch_plain(text: &str) -> bool {
    is_plain_word(text) && !text.contains(['/', '\\'])
}

/// `text` as one argument of a batch file, for a shell of Git Bash's kind: in quotes for cmd as well, which MSYS2 writes
/// (`CMD_NOTHING_SPACED`), and no path MSYS2 knows. `CMD_NOTHING` stands between two `\`, so MSYS2 sees no two together.
/// Before a quote, and at the end, each is two, as MSYS2 would write it where it saw them all. Measured on Git for Windows
/// 2.55 (#563).
fn posix_batch_argument(text: &str) -> String {
    if posix_batch_plain(text) {
        return text.to_string();
    }
    let mut out = String::from(CMD_NOTHING_SPACED);
    let mut slashes = 0;
    for c in text.chars().map(Some).chain([None]) {
        if c == Some('\\') {
            slashes += 1;
            continue;
        }
        let before_quote = matches!(c, None | Some('"'));
        let written = if before_quote { slashes * 2 } else { slashes };
        out.push_str(&vec!["\\"; written].join(CMD_NOTHING));
        if before_quote && slashes > 0 {
            out.push_str(CMD_NOTHING);
        }
        slashes = 0;
        out.extend(c);
        if c == Some('%') {
            out.push_str(CMD_NOTHING);
        }
    }
    posix_quote(&out)
}

/// The first character of `args` that cmd would act on when a shell of Git Bash's kind hands them to a batch file
/// (`posix_batch_argument`), and the place of its argument; None when they arrive as they are written. Only a text with a
/// quote of its own leaves one: MSYS2 writes that quote as `\"`, which cmd reads as the end of its quotes or the start of
/// others.
fn posix_leaves_to_cmd(args: &[&str]) -> Option<(usize, char)> {
    let mut quoted = false;
    for (at, arg) in args.iter().enumerate() {
        let in_quotes = !posix_batch_plain(arg);
        quoted ^= in_quotes;
        for c in arg.chars() {
            quoted ^= c == '"';
            if !quoted && matches!(c, '&' | '|' | '<' | '>' | '^' | ')') {
                return Some((at, c));
            }
        }
        quoted ^= in_quotes;
    }
    None
}

/// `profile`'s shell, as a sentence starts with it.
fn shell_name(profile: &Profile) -> &'static str {
    let gits = |exe: &String| exe.split(['/', '\\']).any(|folder| folder.eq_ignore_ascii_case("git"));
    match profile.family {
        ShellFamily::PowerShell => "PowerShell",
        ShellFamily::Cmd => "Command Prompt",
        ShellFamily::Posix if profile.id == "git-bash" || profile.command.first().is_some_and(gits) => "Git Bash",
        ShellFamily::Posix | ShellFamily::Wsl => "This shell",
    }
}

/// Whether `profile`'s shell starts a file by its Windows path. A profile of the PowerShell or the POSIX family can run any
/// program: `docker`, `ssh` or WSL's `bash.exe`, whose shell has files of its own. So only a shell known by its name does,
/// and a `bash` that may be WSL's isn't one. A Command Prompt profile always does: its harness's word is a Windows path
/// already (`AgentFinder::launch_word`).
fn starts_windows_files(profile: &Profile) -> bool {
    const SHELLS: [&str; 7] = ["bash", "sh", "zsh", "fish", "dash", "ksh", "mksh"];
    let Some(exe) = profile.command.first() else {
        return false;
    };
    let name = program_name(exe);
    match profile.family {
        ShellFamily::PowerShell => ["powershell", "pwsh"].contains(&name.as_str()),
        ShellFamily::Cmd => true,
        ShellFamily::Wsl => false,
        ShellFamily::Posix => {
            SHELLS.contains(&name.as_str()) && !(name == "bash" && crate::shell::may_be_wsl_launcher(exe))
        }
    }
}

/// The line that starts a harness whose word is `word` and whose file in `profile`'s shell is `file` (`shell_file`; None
/// where none was found). `write` writes the shell's line for the program it is given (`build_line`).
///
/// - A program's line has the word as it is, a name or a full path.
/// - Any other file is named by its full path, and so is a program whose word is a relative path: no shell looks for that
///   on PATH, where StackADE found it.
/// - A shell that starts no file by its Windows path gets the word (`starts_windows_files`).
///
/// Err is the reason there is no line.
pub(crate) fn start_line(
    profile: &Profile,
    word: &str,
    file: Option<&Path>,
    write: impl Fn(Program) -> Result<String, String>,
) -> Result<String, String> {
    if !starts_windows_files(profile) {
        return write(Program::of_command(word));
    }
    let relative = word.contains(['/', '\\']) && !is_full_windows_path(&word.replace('/', "\\"));
    match file {
        Some(file) if is_batch(file) => write(Program::Batch(file)),
        Some(file) if relative || !ends_in(file, &["exe", "com"]) => match profile.family {
            // Git Bash reads `C:/x` as the Windows path it is.
            ShellFamily::Posix => write(Program::Path(Path::new(&file.to_string_lossy().replace('\\', "/")))),
            _ => write(Program::Path(file)),
        },
        // A guard: no shell looks for such a word on PATH, so the word alone would never be the harness found there.
        None if relative && cfg!(windows) => Err(format!(
            "StackADE found no file for \"{word}\" that it can start by its full path. Give the agent's command as a \
             program name on PATH, or a full path."
        )),
        _ => write(Program::of_command(word)),
    }
}

/// What goes before a line that starts with a quote, for `cmd /c` and `cmd /k`: they drop a quote that comes first. A `@`
/// changes nothing else on a line.
const CMD_KEEPS: &str = "@";

/// A harness's `line` as the arguments of `cmd /k`: only `cmd_program` puts quotes in one, round the whole path, and no
/// other word holds a space. A line with no quote is one argument. The quotes `cmd_program` put round a path can't be
/// inside an argument, since they would reach cmd as `\"`, so there each word is an argument of its own, and the path one
/// with a space: what starts the shell (the pty, the console opened outside) puts it in quotes again. A path with no space
/// of its own gets one in what cmd reads as nothing (`CMD_NOTHING_SPACED`).
pub(crate) fn cmd_words(line: &str) -> Vec<String> {
    if !line.contains('"') {
        return vec![line.to_string()];
    }
    let mut words = Vec::new();
    if line.starts_with('"') {
        words.push(CMD_KEEPS.to_string());
    }
    for (at, part) in line.split('"').enumerate() {
        if at % 2 == 1 {
            let nothing = if part.contains(' ') { "" } else { CMD_NOTHING_SPACED };
            words.push(format!("{nothing}{part}"));
        } else {
            words.extend(part.split_whitespace().map(String::from));
        }
    }
    words
}

/// The argv that starts `agent` (with an optional first prompt and mode) inside `profile`'s shell.
/// With no agent it is the profile's own command. `no_daemon` adds Codex's `--no-daemon`, and only for
/// Codex: the caller says so when the detected version accepts it (slice 6a decision 14).
pub fn launch_argv(
    profile: &Profile,
    agents: &Agents,
    agent: Option<(&str, Program)>,
    prompt: Option<&str>,
    mode: Option<SessionMode>,
    no_daemon: bool,
) -> Result<Vec<String>, String> {
    build_argv(profile, agents, agent, prompt, &[], mode, no_daemon)
}

/// Like `launch_argv` with no prompt, but the agent is told to continue the conversation `target` names.
/// With no agent it is the profile's own command. A session id is only ever letters, digits, `_` and `-`,
/// so it is safe as its own word in a shell command line.
pub fn launch_argv_resume(
    profile: &Profile,
    agents: &Agents,
    agent: Option<(&str, Program)>,
    mode: Option<SessionMode>,
    target: ResumeTarget,
    no_daemon: bool,
) -> Result<Vec<String>, String> {
    let extra = agent.map_or_else(Vec::new, |(id, _)| resume_args(agents, id, target));
    build_argv(profile, agents, agent, None, &extra, mode, no_daemon)
}

/// `extra` goes right after the agent's program, then the mode flags, then any prompt.
/// A mode the manifest does not map adds no flags here; the server refuses it before it gets this far.
fn build_argv(
    profile: &Profile,
    agents: &Agents,
    agent: Option<(&str, Program)>,
    prompt: Option<&str>,
    extra: &[String],
    mode: Option<SessionMode>,
    no_daemon: bool,
) -> Result<Vec<String>, String> {
    let Some((agent, program)) = agent else {
        return Ok(profile.command.clone());
    };
    Ok(harness_argv(
        profile,
        build_line(profile, agents, agent, program, prompt, extra, mode, no_daemon)?,
    ))
}

/// The line that starts `agent` in a shell of `profile`'s family, before the shell's own wrapper (`line_argv`).
/// The one place an agent's command line is written: a session runs it, and "Copy resume command" copies it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_line(
    profile: &Profile,
    agents: &Agents,
    agent: &str,
    program: Program,
    prompt: Option<&str>,
    extra: &[String],
    mode: Option<SessionMode>,
    no_daemon: bool,
) -> Result<String, String> {
    if !agents.is_known(agent) {
        return Err(format!("Unknown agent: {agent}."));
    }
    let manifest = agents.manifest(agent);
    let prompt = prompt.filter(|p| !p.is_empty());
    // The flag before the first prompt: agy's and a manifest's own, else none (a positional argument).
    let prompt_flag: Option<&str> = match manifest.map(|m| &m.prompt) {
        None if agent == "antigravity" => Some("-i"),
        None | Some(PromptStyle::Positional) => None,
        Some(PromptStyle::Flag { flag }) => Some(flag),
        Some(PromptStyle::None) => {
            if prompt.is_some() {
                let cli = manifest.map_or(agent, |m| m.cli.as_str());
                return Err(format!("{cli} can't take a first prompt. Start it, then type it."));
            }
            None
        }
    };
    let mode_flags = mode.and_then(|m| mode_args(agents, agent, m)).unwrap_or_default();
    let program_word = match program {
        Program::Name(name) => name.to_string(),
        Program::Path(path) | Program::Batch(path) => path.to_string_lossy().into_owned(),
    };
    let batch = matches!(program, Program::Batch(_));
    // Codex's shared daemon runs every session's hooks with the first tab's id (slice 6a decision 12), so Codex gets
    // `--no-daemon`, and so does an own agent whose program is Codex's (the lead's ruling on #526): keyed on the
    // program, never the id. Only a version that accepts the flag gets it (decision 14).
    let codex = agent == "codex" || adapter_of_exe(&program_name(&program_word)) == Some("codex");
    let own_server: &[&str] = if codex && no_daemon { &["--no-daemon"] } else { &[] };
    let args: Vec<&str> = extra
        .iter()
        .map(String::as_str)
        .chain(own_server.iter().copied())
        .chain(mode_flags.iter().map(String::as_str))
        .chain(prompt.and(prompt_flag))
        .collect();
    // A guard: cmd reads a line up to its first line break and drops the rest, whichever shell writes it and however it is
    // quoted, so the batch file would get a part of the text.
    if batch && args.iter().chain(&prompt).any(|text| text.contains(['\n', '\r'])) {
        return Err(format!(
            "{} can't pass a line break to a batch file (.cmd or .bat).",
            shell_name(profile)
        ));
    }
    // Plain words go in as they are; anything else is quoted for the shell, or refused where it can't be.
    // A POSIX shell eats a backslash outside quotes, so there it is not plain.
    let posix = matches!(profile.family, ShellFamily::Posix | ShellFamily::Wsl);
    let word = |text: &str, quote: fn(&str) -> String| {
        if is_plain_word(text) && !(posix && text.contains('\\')) {
            text.to_string()
        } else {
            quote(text)
        }
    };
    let line = match profile.family {
        ShellFamily::PowerShell => {
            let ps5 = is_windows_powershell_5(profile);
            // Windows PowerShell 5 reads brackets in a path as a pattern, quoted or not, and could start the file of
            // another folder that it matches. PowerShell 7 reads the path as it is, and a backtick as a part of it.
            let named = match program {
                Program::Path(_) | Program::Batch(_) if ps5 => program_word.replace('[', "`[").replace(']', "`]"),
                _ => program_word,
            };
            let quote: fn(&str) -> String = if batch {
                |text: &str| powershell_quote(&batch_argument(text))
            } else {
                powershell_quote
            };
            let mut line = format!("& {}", word(&named, powershell_quote));
            for arg in &args {
                line.push(' ');
                line.push_str(&if powershell_splits(arg) {
                    quote(arg)
                } else {
                    word(arg, quote)
                });
            }
            if let Some(p) = prompt {
                // Windows PowerShell 5 mangles double quotes when it calls a native command. A batch file's are its
                // argument's own (`batch_argument`).
                if p.contains('"') && ps5 && !batch {
                    return Err(
                        "Windows PowerShell 5 can't pass double quotes to the agent. Use PowerShell 7 or remove the quotes."
                            .into(),
                    );
                }
                line.push_str(&format!(" {}", quote(p)));
            }
            if batch {
                line = batch_scope(profile.family, &line);
            }
            line
        }
        ShellFamily::Cmd => {
            // The `/k` string gets quoted on its way to cmd, which splits a prompt into
            // broken arguments. So cmd starts agents only without a prompt.
            if prompt.is_some() {
                return Err(
                    "Command Prompt can't pass a prompt safely. Use PowerShell or start without a prompt.".into(),
                );
            }
            let mut line = cmd_program(&program_word)?;
            if args.iter().any(|a| !is_plain_word(a)) {
                return Err("Command Prompt can't pass an argument that needs quoting. Use PowerShell.".into());
            }
            for arg in &args {
                line.push(' ');
                line.push_str(arg);
            }
            if batch {
                line = batch_scope(profile.family, &line);
            }
            line
        }
        ShellFamily::Posix | ShellFamily::Wsl if batch => {
            // A guard: cmd would act on a part of the text, and the batch file would get another.
            let texts: Vec<&str> = args.iter().copied().chain(prompt).collect();
            if let Some((at, c)) = posix_leaves_to_cmd(&texts) {
                let text = args
                    .get(at)
                    .map_or("the first prompt".to_string(), |arg| format!("\"{arg}\""));
                return Err(format!(
                    "{} can't pass the \"{c}\" in {text} to a batch file (.cmd or .bat). Use PowerShell.",
                    shell_name(profile)
                ));
            }
            // `\builtin command` is bash's: no function or alias of a person's stands before the program.
            let bash = profile.command.first().is_some_and(|exe| program_name(exe) == "bash");
            let mut line = format!(
                "{}{POSIX_CMD} {}",
                if bash { r"\builtin command " } else { "" },
                posix_batch_path(&program_word)
            );
            for text in texts {
                line.push(' ');
                line.push_str(&posix_batch_argument(text));
            }
            batch_scope(profile.family, &line)
        }
        ShellFamily::Posix | ShellFamily::Wsl => {
            let mut line = word(&program_word, posix_quote);
            for arg in &args {
                line.push(' ');
                line.push_str(&word(arg, posix_quote));
            }
            if let Some(p) = prompt {
                line.push_str(&format!(" {}", posix_quote(p)));
            }
            line
        }
    };
    Ok(line)
}

/// The line that starts `agent` again for a person to paste into a terminal: its own command with the resume
/// arguments for `target` (None starts a new conversation) and the flags of `mode`. Never `--no-daemon`: that is for
/// the sessions StackADE starts. Refused where the shell can't quote a word (Command Prompt).
pub fn resume_line(
    profile: &Profile,
    agents: &Agents,
    agent: &str,
    program: Program,
    mode: Option<SessionMode>,
    target: Option<ResumeTarget>,
) -> Result<String, String> {
    let mut held = None;
    let target = in_shell(profile.family, target, &mut held);
    let extra = target.map_or_else(Vec::new, |t| resume_args(agents, agent, t));
    build_line(profile, agents, agent, program, None, &extra, mode, false)
}

/// What a harness's line begins with in bash: a bash that runs a `-c` line ends with a program that Ctrl+C stops, and one
/// that traps the Ctrl+C stays (#648). Guard: `:`, never `''`, which the harness would inherit and get no Ctrl+C.
const BASH_STAYS: &str = "trap : INT; ";

/// A harness's line for `profile`'s shell, after `BASH_STAYS` where a bash runs it (#767): in every profile of the WSL
/// family, and in a POSIX one whose program is bash or `wsl`, whose line runs in WSL's bash. By the program too, since a
/// copied profile keeps its family whatever command the person gives it, and `shell::integrate_after` goes by the
/// program. Both launch paths ask here: `harness_argv` and `shell::integrate_after`. A POSIX profile's zsh, fish or `sh`
/// gets the line as it is.
pub(crate) fn outliving_ctrl_c(profile: &Profile, line: &str) -> String {
    let in_bash = |exe: &String| matches!(program_name(exe).as_str(), "bash" | "wsl");
    let stays = match profile.family {
        ShellFamily::Wsl => true,
        // The built-in Git Bash by its id too, whatever program the person gave it.
        ShellFamily::Posix => profile.id == "git-bash" || profile.command.first().is_some_and(in_bash),
        ShellFamily::PowerShell | ShellFamily::Cmd => false,
    };
    format!("{}{line}", if stays { BASH_STAYS } else { "" })
}

/// `line_argv` for a harness's line, one `build_line` wrote: Command Prompt's goes as `cmd_words`, and a bash's outlives
/// Ctrl+C (`outliving_ctrl_c`).
pub(crate) fn harness_argv(profile: &Profile, line: String) -> Vec<String> {
    if profile.family != ShellFamily::Cmd {
        return line_argv(profile, outliving_ctrl_c(profile, &line));
    }
    let mut argv = profile.command.clone();
    argv.push("/k".into());
    argv.extend(cmd_words(&line));
    argv
}

/// The argv that runs `line` in `profile`'s shell, the way an agent session does: PowerShell stays open after it,
/// `cmd /k` stays open, and a POSIX shell runs it and then replaces itself with a login shell. No integration. In bash
/// only a harness's line keeps the shell after a Ctrl+C (`harness_argv`).
pub(crate) fn line_argv(profile: &Profile, mut line: String) -> Vec<String> {
    let mut argv = profile.command.clone();
    match profile.family {
        ShellFamily::PowerShell => argv.extend(["-NoExit".into(), "-Command".into(), line]),
        ShellFamily::Cmd => argv.extend(["/k".into(), line]),
        ShellFamily::Wsl => {
            line.push_str("; exec bash -l");
            // --exec starts bash directly; plain `--` would run the line through the
            // distro's default shell first, which expands $(...) inside the prompt.
            argv.extend(["--exec".into(), "bash".into(), "-lc".into(), line]);
        }
        ShellFamily::Posix => {
            // Git Bash returns to itself by path; other login shells use $SHELL.
            if profile.id == "git-bash" {
                let bash = profile.command.first().map(String::as_str).unwrap_or("bash");
                line.push_str(&format!("; exec {} -l", posix_quote(bash)));
            } else {
                line.push_str("; exec \"$SHELL\" -l");
            }
            argv.extend(["-c".into(), line]);
        }
    }
    argv
}

/// `line_argv` for a harness StackADE hosts: once the line's program returns, the shell writes the end mark with
/// `secret` (`Mark::HarnessEnd`) before it takes over. PowerShell writes it in a `finally`, so a Ctrl+C that stops the
/// line writes it too; cmd after `&`, whatever the exit code; a POSIX shell (WSL too) before its `exec`. The mark is an
/// OSC the terminal ignores, so nothing shows. `secret` is hex, so no shell needs it quoted. Each shell makes the escape
/// itself at run time, so the argv holds no control byte: a program that prints its shell's command line (a process
/// listing) prints no working mark.
/// A launch whose shell has integration runs `shell::integrate_after` instead; one without runs this, as `harness_argv`
/// of `line_with_end`.
#[cfg(test)]
pub(crate) fn line_argv_with_end(profile: &Profile, line: String, secret: &str) -> Vec<String> {
    harness_argv(profile, line_with_end(profile, line, secret))
}

/// `line`, then the end mark with `secret`, as one line of `profile`'s shell: what `line_argv_with_end` runs, and what a
/// launch whose shell has integration runs before that shell takes over (`shell::integrate_after`).
pub(crate) fn line_with_end(profile: &Profile, line: String, secret: &str) -> String {
    debug_assert!(secret.chars().all(|c| c.is_ascii_hexdigit()), "the secret is hex");
    let mark = format!("{}{secret}", crate::pty::osc133::HARNESS_END_PREFIX);
    match profile.family {
        // `[char]27`: Windows PowerShell 5 has no `e escape. Single quotes only, so nothing needs escaping in the argv.
        ShellFamily::PowerShell => {
            format!("try {{ {line} }} finally {{ [Console]::Write([char]27 + ']{mark}' + [char]7) }}")
        }
        // The harness runs in a cmd of its own: Ctrl+C under a batch file (a `.cmd` shim) asks "Terminate batch job
        // (Y/N)?", and Y ends the rest of that cmd's line, here only the inner one's. Only `prompt` makes an escape
        // (`$E`), so a second cmd, reading nothing, draws the mark as its prompt once and ends. The mark ends in ST
        // (`$E\`), since `prompt` has no bell; `$E[A` takes back the line break cmd draws before a prompt, so the screen
        // is as it was. Not `\` last: the argv's quoting would double a trailing backslash. Known limit: `%ERRORLEVEL%`
        // then reads the second cmd's 0, not the harness's code; keeping it needs `/v:on` in the person's shell. The
        // limit is recorded in #353. Both cmds by their full path under `%SystemRoot%`: COMSPEC can name another
        // program, under a folder with a space the line can't quote, and a bare `cmd.exe` is looked for in the project
        // folder first.
        // A batch file's line has that inner cmd already (`batch_scope`).
        ShellFamily::Cmd => {
            let inner = if line.starts_with(CMD_INNER) {
                line
            } else {
                format!("{CMD_INNER} {}", cmd_nested(&line))
            };
            format!("{inner} & {CMD} /d /k prompt $E]{mark}$E\\$E[A<nul")
        }
        ShellFamily::Posix | ShellFamily::Wsl => format!(r"{line}; printf '\033]{mark}\007'"),
    }
}

/// One argument of a launch preset, as it goes into the command line.
#[derive(Clone, PartialEq, Eq)]
pub enum PresetArg {
    /// Written in the preset itself.
    Literal(String),
    /// A value the person typed: always one argument, and never read as a flag where the shell can't quote it.
    Field(String),
}

/// What cmd takes as it is inside a `/k` string: no character it treats as an operator, quote, expansion or space.
fn is_cmd_safe(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '/' | '=' | '@' | ',' | '+' | '-'))
}

/// The line that runs `program` with `args` in a shell of `family`. The program comes from the preset only. Each argument
/// is exactly one argument of the program: quoted per shell, and refused where the shell can't quote it (cmd).
pub fn preset_line(family: ShellFamily, program: &str, args: &[PresetArg]) -> Result<String, String> {
    const CMD_REFUSED: &str = "Command Prompt can't pass an argument that needs quoting. Use PowerShell.";
    let posix = matches!(family, ShellFamily::Posix | ShellFamily::Wsl);
    let word = |text: &str, quote: fn(&str) -> String| {
        if is_plain_word(text) && !(posix && text.contains('\\')) {
            text.to_string()
        } else {
            quote(text)
        }
    };
    let mut line = String::new();
    match family {
        ShellFamily::PowerShell => {
            line.push_str(&format!("& {}", word(program, powershell_quote)));
            for arg in args {
                let (PresetArg::Literal(text) | PresetArg::Field(text)) = arg;
                line.push(' ');
                line.push_str(&word(text, powershell_quote));
            }
        }
        ShellFamily::Cmd => {
            if !is_plain_word(program) {
                return Err("Command Prompt can't start a program whose path has a space. Use PowerShell.".into());
            }
            line.push_str(program);
            for arg in args {
                let ok = match arg {
                    PresetArg::Literal(text) => is_plain_word(text) || is_cmd_safe(text),
                    PresetArg::Field(text) => is_cmd_safe(text) && !text.starts_with('-'),
                };
                if !ok {
                    return Err(CMD_REFUSED.into());
                }
                let (PresetArg::Literal(text) | PresetArg::Field(text)) = arg;
                line.push(' ');
                line.push_str(text);
            }
        }
        ShellFamily::Posix | ShellFamily::Wsl => {
            line.push_str(&word(program, posix_quote));
            for arg in args {
                let (PresetArg::Literal(text) | PresetArg::Field(text)) = arg;
                line.push(' ');
                line.push_str(&word(text, posix_quote));
            }
        }
    }
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::manifest::{AgentManifest, PromptStyle};

    /// The program a test launches for `agent`: an adapter's command, else the recognised harness's first command.
    fn program_of_agent(agent: &str) -> Program<'static> {
        if let Some(command) = agent_command(agent) {
            return Program::Name(command);
        }
        match crate::agents::recognised::get(agent) {
            Some(r) => Program::Name(r.commands[0]),
            None => Program::Name("nope"),
        }
    }

    /// `launch_argv` without Codex's `--no-daemon`; the tests that want the flag call `launch_argv_nd` with `true`.
    fn launch_argv(
        profile: &Profile,
        agent: Option<&str>,
        prompt: Option<&str>,
        mode: Option<SessionMode>,
    ) -> Result<Vec<String>, String> {
        launch_argv_nd(profile, agent, prompt, mode, false)
    }

    fn launch_argv_nd(
        profile: &Profile,
        agent: Option<&str>,
        prompt: Option<&str>,
        mode: Option<SessionMode>,
        no_daemon: bool,
    ) -> Result<Vec<String>, String> {
        super::launch_argv(
            profile,
            &Agents::shipped(),
            agent.map(|a| (a, program_of_agent(a))),
            prompt,
            mode,
            no_daemon,
        )
    }

    /// `launch_argv_resume` without Codex's `--no-daemon`.
    fn launch_argv_resume(
        profile: &Profile,
        agent: Option<&str>,
        mode: Option<SessionMode>,
        target: ResumeTarget,
    ) -> Result<Vec<String>, String> {
        launch_argv_resume_nd(profile, agent, mode, target, false)
    }

    fn launch_argv_resume_nd(
        profile: &Profile,
        agent: Option<&str>,
        mode: Option<SessionMode>,
        target: ResumeTarget,
        no_daemon: bool,
    ) -> Result<Vec<String>, String> {
        super::launch_argv_resume(
            profile,
            &Agents::shipped(),
            agent.map(|a| (a, program_of_agent(a))),
            mode,
            target,
            no_daemon,
        )
    }

    fn resume_args(agent: &str, target: ResumeTarget) -> Vec<String> {
        super::resume_args(&Agents::shipped(), agent, target)
    }

    fn mode_args(agent: &str, mode: SessionMode) -> Option<Vec<String>> {
        super::mode_args(&Agents::shipped(), agent, mode)
    }

    /// `super::agent_in` with the shipped agents, where `node` is the own command line of each `node` in the chain.
    fn agent_in(chain: &[String], node: Option<&str>) -> Option<String> {
        super::agent_in(&Agents::shipped(), chain, |_| node.map(words))
    }

    #[test]
    fn found_in_tries_the_endings() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("claude.cmd"), "").unwrap();
        std::fs::write(dir.path().join("plain"), "").unwrap();
        let dirs = vec![dir.path().to_path_buf()];
        assert!(found_in(&dirs, "claude", &[".EXE", ".cmd"]).is_some());
        assert!(found_in(&dirs, "plain", &[]).is_some());
        assert!(found_in(&dirs, "claude", &[".EXE"]).is_none());
        assert!(found_in(&dirs, "agy", &[".EXE", ".cmd"]).is_none());
    }

    #[test]
    fn command_paths_in_lists_each_folders_file_in_path_order() {
        let (first, empty, second) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let ending = if cfg!(windows) { ".cmd" } else { "" };
        for dir in [&first, &second] {
            std::fs::write(dir.path().join(format!("tool{ending}")), "").unwrap();
        }
        let path = std::env::join_paths([first.path(), empty.path(), second.path()]).unwrap();
        // PATHEXT's case names the file (`tool.CMD`), and Windows paths compare without case.
        let lower = |p: &PathBuf| p.to_string_lossy().to_lowercase();
        let file = |dir: &tempfile::TempDir| lower(&dir.path().join(format!("tool{ending}")));
        assert_eq!(
            command_paths_in(&path, "tool").iter().map(lower).collect::<Vec<_>>(),
            [file(&first), file(&second)]
        );
        assert_eq!(command_path_in(&path, "tool").as_ref().map(lower), Some(file(&first)));
        assert!(command_paths_in(&path, "nothing").is_empty());
    }

    #[test]
    fn found_in_prefers_an_ending_to_the_bare_name() {
        // npm puts a sh script named `claude` next to `claude.cmd`; Windows can only run the second.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("claude"), "").unwrap();
        std::fs::write(dir.path().join("claude.cmd"), "").unwrap();
        let dirs = vec![dir.path().to_path_buf()];
        assert_eq!(
            found_in(&dirs, "claude", &[".EXE", ".cmd"]),
            Some(dir.path().join("claude.cmd"))
        );
    }

    fn utf16le(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
    }

    fn profile(id: &str, command: &[&str], family: ShellFamily) -> Profile {
        Profile {
            id: id.into(),
            name: id.into(),
            command: command.iter().map(|s| s.to_string()).collect(),
            family,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        }
    }

    #[test]
    fn agent_exe_finds_the_claude_profile() {
        let profiles = vec![
            profile("pwsh", &["pwsh.exe", "-NoLogo"], ShellFamily::PowerShell),
            profile(
                "claude",
                &["C:\\Tools\\claude.exe", "--verbose"],
                ShellFamily::PowerShell,
            ),
        ];
        assert_eq!(
            agent_exe(&profiles, "claude"),
            Some(PathBuf::from("C:\\Tools\\claude.exe"))
        );
        assert_eq!(agent_exe(&profiles, "codex"), None);
        assert_eq!(agent_exe(&profiles[..1], "claude"), None);
    }

    #[test]
    fn parses_utf16_wsl_list_with_bom() {
        let bytes = utf16le("\u{feff}Ubuntu\r\nDebian\r\n");
        assert_eq!(parse_wsl_list(&bytes), ["Ubuntu", "Debian"]);
    }

    #[test]
    fn parses_empty_and_utf8_wsl_list() {
        assert!(parse_wsl_list(b"").is_empty());
        assert_eq!(parse_wsl_list(b"Ubuntu\n"), ["Ubuntu"]);
    }

    #[test]
    fn parses_utf16_wsl_list_without_bom() {
        assert_eq!(
            parse_wsl_list(&utf16le("Ubuntu\r\n\r\nDebian\r\n")),
            ["Ubuntu", "Debian"]
        );
    }

    fn a_cmd() -> Profile {
        detected("cmd", "Command Prompt", vec!["cmd.exe".into()], ShellFamily::Cmd)
    }

    fn a_distro() -> Profile {
        detected(
            "wsl-ubuntu",
            "Ubuntu",
            vec!["wsl.exe".into(), "-d".into(), "Ubuntu".into()],
            ShellFamily::Wsl,
        )
    }

    #[test]
    fn second_look_is_skipped_when_wsl_was_found() {
        let asked = std::cell::Cell::new(0);
        let first = vec![a_cmd(), a_distro()];
        let list = || {
            asked.set(asked.get() + 1);
            vec!["Ubuntu".to_string()]
        };
        let detect = || {
            asked.set(asked.get() + 1);
            vec![a_cmd(), a_distro()]
        };
        assert!(second_look(&first, &list, &detect).is_none());
        assert_eq!(asked.get(), 0, "neither the list nor the detection was asked");
    }

    #[test]
    fn second_look_gives_nothing_when_the_list_stays_empty() {
        let detected_again = std::cell::Cell::new(false);
        let detect = || {
            detected_again.set(true);
            vec![a_cmd(), a_distro()]
        };
        assert!(second_look(&[a_cmd()], &Vec::new, &detect).is_none());
        assert!(
            !detected_again.get(),
            "no distro answered, so nothing was detected again"
        );
    }

    #[test]
    fn second_look_gives_nothing_when_the_new_detection_has_no_wsl() {
        let list = || vec!["Ubuntu".to_string()];
        let detect = || vec![a_cmd()];
        assert!(second_look(&[a_cmd()], &list, &detect).is_none());
    }

    #[test]
    fn second_look_gives_the_new_detection_when_distros_answer() {
        let list = || vec!["Ubuntu".to_string()];
        let detect = || vec![a_cmd(), a_distro()];
        let ids: Vec<String> = second_look(&[a_cmd()], &list, &detect)
            .expect("distros answered")
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(ids, ["cmd", "wsl-ubuntu"]);
    }

    #[cfg(windows)]
    fn all_on_path(_: &str) -> bool {
        true
    }

    #[cfg(windows)]
    fn ubuntu_only() -> Vec<u8> {
        utf16le("\u{feff}Ubuntu\r\n")
    }

    #[cfg(windows)]
    #[test]
    fn detects_windows_set() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("Git").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("bash.exe"), b"").unwrap();
        let probe = Probe {
            on_path: all_on_path,
            wsl_list: ubuntu_only,
            program_roots: vec![root.path().to_path_buf()],
            login_shell: None,
        };
        let found = detect_profiles(&probe);
        let ids: Vec<&str> = found.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["pwsh", "powershell", "cmd", "git-bash", "wsl-ubuntu"]);
        assert!(found.iter().all(|p| p.detected));
        assert_eq!(found[4].name, "Ubuntu");
        assert_eq!(found[4].command, ["wsl.exe", "-d", "Ubuntu"]);
    }

    #[cfg(windows)]
    #[test]
    fn missing_pwsh_is_skipped() {
        fn no_pwsh(exe: &str) -> bool {
            exe != "pwsh.exe"
        }
        let probe = Probe {
            on_path: no_pwsh,
            wsl_list: Vec::new,
            program_roots: Vec::new(),
            login_shell: None,
        };
        let ids: Vec<String> = detect_profiles(&probe).into_iter().map(|p| p.id).collect();
        assert_eq!(ids, ["powershell", "cmd"]);
    }

    #[cfg(not(windows))]
    #[test]
    fn unix_detects_only_the_login_shell() {
        let probe = Probe {
            on_path: |_| true,
            wsl_list: Vec::new,
            program_roots: Vec::new(),
            login_shell: Some("/bin/zsh".into()),
        };
        let found = detect_profiles(&probe);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "login-shell");
        assert_eq!(found[0].name, "zsh");
        assert_eq!(found[0].command, ["/bin/zsh", "-l"]);
    }

    #[test]
    fn git_bash_path_finds_the_first_existing_root() {
        let empty = tempfile::tempdir().unwrap();
        let with_git = tempfile::tempdir().unwrap();
        let bin = with_git.path().join("Git").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("bash.exe"), b"").unwrap();
        let roots = [empty.path().to_path_buf(), with_git.path().to_path_buf()];
        assert_eq!(git_bash_path(&roots), Some(bin.join("bash.exe")));
        assert_eq!(git_bash_path(&roots[..1]), None);
    }

    #[test]
    fn powershell_agent_argv_quotes_prompt() {
        let ps = profile("pwsh", &["pwsh.exe", "-NoLogo"], ShellFamily::PowerShell);
        let argv = launch_argv(&ps, Some("claude"), Some("it's"), None).unwrap();
        assert_eq!(&argv[..3], ["pwsh.exe", "-NoLogo", "-NoExit"]);
        assert_eq!(argv[3], "-Command");
        assert_eq!(argv.last().unwrap(), "& claude 'it''s'");
    }

    #[test]
    fn agy_prompt_uses_dash_i() {
        let ps = profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell);
        let argv = launch_argv(&ps, Some("antigravity"), Some("hi"), None).unwrap();
        assert_eq!(argv.last().unwrap(), "& agy -i 'hi'");
        let sh = profile("login-shell", &["/bin/zsh", "-l"], ShellFamily::Posix);
        let argv = launch_argv(&sh, Some("antigravity"), Some("hi"), None).unwrap();
        assert!(argv.last().unwrap().starts_with("agy -i 'hi';"));
    }

    #[test]
    fn cmd_without_prompt_builds_k_line() {
        let cmd = profile("cmd", &["cmd.exe"], ShellFamily::Cmd);
        let codex = Some(("codex", Program::of_command(r"C:\tools\codex.cmd")));
        assert_eq!(
            super::launch_argv(&cmd, &Agents::shipped(), codex, None, None, true).unwrap(),
            ["cmd.exe", "/k", r"C:\tools\codex.cmd --no-daemon"]
        );
    }

    /// #543: whatever the folders of a harness are named, Command Prompt's line names its file as one word. The real cmd
    /// runs such lines in `tests/command_prompt.rs`.
    #[test]
    fn a_command_prompt_line_names_its_harness_by_its_full_path() {
        let cmd = profile("cmd", &["cmd.exe"], ShellFamily::Cmd);
        let line = |program: &str| {
            let claude = Program::of_command(program);
            super::build_line(&cmd, &Agents::shipped(), "claude", claude, None, &[], None, false)
        };
        for (program, word) in [
            (r"C:\tools\claude.exe", r"C:\tools\claude.exe"),
            ("C:/tools/claude.exe", r"C:\tools\claude.exe"),
            // With a space it is in quotes, where nothing needs an escape.
            (r"C:\A B\claude.cmd", r#""C:\A B\claude.cmd""#),
            (r"C:\a&b (x86) 100%\c^d.exe", r#""C:\a&b (x86) 100%\c^d.exe""#),
            (r"C:\a&b(x86)\c^d.exe", r"C:\a^&b^(x86^)\c^^d.exe"),
            // Every character after a `%` is escaped, so no two of them hold a variable's name.
            (r"C:\%PATH%\claude.exe", r"C:\^%^PATH^%^\claude.exe"),
            (r"C:\a=b,c;d\claude.exe", r"C:\a^=b^,c^;d\claude.exe"),
            (r"\\server\share\claude.exe", r"\\server\share\claude.exe"),
            (r"C:\a!b\claude.exe", r"C:\a^!b\claude.exe"),
            // A `!` with what cmd acts on: quotes hold whether the person's cmd has delayed expansion on or not.
            (r"C:\a!&b\claude.exe", r#""C:\a!&b\claude.exe""#),
            (r"C:\100%(!)\claude.exe", r#""C:\100%(!)\claude.exe""#),
        ] {
            assert_eq!(line(program).as_deref(), Ok(word), "{program}");
        }
        for program in [
            "claude",
            "claude.exe",
            r"tools\claude.exe",
            r".\claude.exe",
            r"\claude.exe",
            "C:claude.exe",
        ] {
            assert_eq!(
                line(program).unwrap_err(),
                format!(
                    "Command Prompt starts a harness by its full path, and \"{program}\" isn't one. Use PowerShell."
                )
            );
        }
        for program in ["C:\\a\"b\\claude.exe", "C:\\a\nb\\claude.exe"] {
            assert!(line(program).is_err(), "{program:?}");
        }
        assert_eq!(
            line(r"C:\%A B%\claude.exe").unwrap_err(),
            "Command Prompt can't start a program whose path has a space and more than one %. Use PowerShell."
        );
        // PowerShell can't start such a batch file either.
        assert_eq!(
            line(r"C:\%A B%\claude.cmd").unwrap_err(),
            "Command Prompt can't start a program whose path has a space and more than one %."
        );
        // No quotes or escapes hold for these whichever options cmd has.
        for (program, sentence) in [
            (r"C:\%a%!\claude.exe", "a ! and more than one %. Use PowerShell."),
            (r"C:\%a%!\claude.cmd", "a ! and more than one %."),
            (r"C:\a^b!\claude.exe", "a ! and a ^. Use PowerShell."),
            (r"C:\a^b !\claude.cmd", "a ! and a ^. Use PowerShell."),
            (r"C:\a!b!c\claude.exe", "more than one !. Use PowerShell."),
            (r"C:\a!b!c\claude.cmd", "more than one !. Use PowerShell."),
            (r"C:\a!\b!\claude.cmd", "more than one !. Use PowerShell."),
            (r"C:\a & b!!\claude.exe", "more than one !. Use PowerShell."),
            (r"C:\a^b;c!!\claude.cmd", "more than one !. Use PowerShell."),
            (r"C:\%a%!!\claude.exe", "more than one !. Use PowerShell."),
            // PowerShell starts none of these: it finds no program in a folder of PATH with a `;`, and the cmd that runs a
            // batch file for it starts none from a folder with `;;`.
            (r"C:\%a%!!\claude.cmd", "more than one !."),
            (r"C:\a;b!!\claude.exe", "more than one !."),
            (r"C:\a;;b!!\claude.cmd", "more than one !."),
        ] {
            assert_eq!(
                line(program).unwrap_err(),
                format!("Command Prompt can't start a program whose path has {sentence}")
            );
        }
    }

    /// The line that starts Codex's conversation `ID` in `profile` for the word `word` and the file `file`.
    fn started(profile: &Profile, word: &str, file: Option<&str>) -> Result<String, String> {
        let agents = Agents::shipped();
        let extra = ["resume".to_string(), "ID".to_string()];
        start_line(profile, word, file.map(Path::new), |program| {
            super::build_line(profile, &agents, "codex", program, None, &extra, None, false)
        })
    }

    fn one_of_each_shell() -> [Profile; 4] {
        [
            profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell),
            profile("cmd", &["cmd.exe"], ShellFamily::Cmd),
            profile("git-bash", &["C:/Git/bin/bash.exe", "-l"], ShellFamily::Posix),
            profile("zsh", &["C:/msys64/usr/bin/zsh.exe", "-l"], ShellFamily::Posix),
        ]
    }

    #[test]
    fn a_programs_line_is_the_one_its_word_gives() {
        let [pwsh, cmd, bash, zsh] = one_of_each_shell();
        for file in [r"C:\tools\codex.exe", r"C:\tools\codex.EXE", r"C:\tools\codex.com"] {
            assert_eq!(started(&pwsh, "codex", Some(file)).as_deref(), Ok("& codex resume ID"));
            for posix in [&bash, &zsh] {
                assert_eq!(started(posix, "codex", Some(file)).as_deref(), Ok("codex resume ID"));
            }
            assert_eq!(started(&cmd, file, Some(file)), Ok(format!("{file} resume ID")));
        }
        // An own agent named by its whole path keeps it as it is written, and a word with no file found is the word.
        let whole = r"C:\A B\codex.exe";
        assert_eq!(
            started(&pwsh, whole, Some(whole)).as_deref(),
            Ok(r"& 'C:\A B\codex.exe' resume ID")
        );
        assert_eq!(
            started(&bash, whole, Some(whole)).as_deref(),
            Ok(r"'C:\A B\codex.exe' resume ID")
        );
        assert_eq!(started(&pwsh, "codex", None).as_deref(), Ok("& codex resume ID"));
        assert_eq!(started(&bash, "codex", None).as_deref(), Ok("codex resume ID"));
    }

    /// No shell looks for a word with a folder on PATH, so the line has the file StackADE found there.
    #[cfg(windows)]
    #[test]
    fn a_word_with_a_folder_gives_way_to_its_file() {
        let [pwsh, _, bash, _] = one_of_each_shell();
        let file = Some(r"C:\on path\tools\codex.exe");
        for word in [
            r"tools\codex",
            "tools/codex",
            r".\codex",
            r"\tools\codex",
            r"C:tools\codex",
        ] {
            assert_eq!(
                started(&pwsh, word, file).as_deref(),
                Ok(r"& 'C:\on path\tools\codex.exe' resume ID")
            );
            assert_eq!(
                started(&bash, word, file).as_deref(),
                Ok("'C:/on path/tools/codex.exe' resume ID")
            );
            for shell in [&pwsh, &bash] {
                assert_eq!(
                    started(shell, word, None),
                    Err(format!(
                        "StackADE found no file for \"{word}\" that it can start by its full path. Give the agent's \
                         command as a program name on PATH, or a full path."
                    ))
                );
            }
        }
    }

    /// WSL's bash, a container's shell and one on another PC know no Windows path. A bare `bash` may be WSL's.
    #[test]
    fn a_shell_that_isnt_windows_own_gets_the_word() {
        use ShellFamily::{Posix, PowerShell};
        for (family, command) in [
            (Posix, &[r"C:\Windows\System32\bash.exe", "-l"][..]),
            (Posix, &["bash"]),
            (Posix, &["docker", "exec", "-it", "box", "bash"]),
            (Posix, &["ssh.exe", "box"]),
            (PowerShell, &["docker", "exec", "-it", "box", "pwsh"]),
            (
                PowerShell,
                &[r"C:\Windows\System32\OpenSSH\ssh.exe", "box", "powershell"],
            ),
            (PowerShell, &["wsl.exe", "pwsh"]),
        ] {
            let shell = profile("own", command, family);
            let call = if family == PowerShell { "& " } else { "" };
            for file in [
                r"C:\npm\codex",
                r"C:\npm\codex.ps1",
                r"C:\npm\codex.cmd",
                r"C:\npm\codex.exe",
            ] {
                assert_eq!(
                    started(&shell, "codex", Some(file)),
                    Ok(format!("{call}codex resume ID")),
                    "{command:?}"
                );
            }
            assert_eq!(
                started(&shell, "tools/codex", None),
                Ok(format!("{call}tools/codex resume ID"))
            );
        }
    }

    /// PowerShell splits a bare word that starts with one `-` at a `.`, and a script gets a `:` in one apart too and no
    /// bare `--` at all. In quotes each is one argument. A word it reads as it is stays bare.
    #[test]
    fn a_word_powershell_would_split_is_quoted() {
        let agents = Agents::shipped();
        let line = |program: Program, arg: &str| {
            let pwsh = profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell);
            let extra = [arg.to_string()];
            super::build_line(&pwsh, &agents, "codex", program, None, &extra, None, false).unwrap()
        };
        for split in ["-m.x", "-m=gpt-5.1", "-c:v", "--"] {
            assert_eq!(line(Program::Name("codex"), split), format!("& codex '{split}'"));
            let batch = line(Program::Batch(Path::new(r"C:\npm\codex.cmd")), split);
            assert!(batch.contains(&format!(r#"codex.cmd '"{split}"' }}"#)), "{batch}");
        }
        for whole in ["--name=x.y", "--a:b", "-", "-m", "--no-daemon", "gpt-5.1", r"C:\x.y"] {
            assert_eq!(line(Program::Name("codex"), whole), format!("& codex {whole}"));
        }
    }

    /// Windows PowerShell 5 reads brackets in a path as a pattern. PowerShell 7 reads the path as it is.
    #[test]
    fn brackets_in_a_path_are_escaped_for_windows_powershell_5_alone() {
        let v5 = |exe| profile("powershell", &[exe, "-NoLogo"], ShellFamily::PowerShell);
        let v7 = profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell);
        for file in [r"C:\n[1]m\codex.ps1", r"C:\n[1]m\codex.exe"] {
            for exe in ["powershell.exe", "powershell", r"C:\Windows\POWERSHELL.EXE"] {
                let line = started(&v5(exe), file, Some(file)).unwrap();
                assert_eq!(line, format!("& '{}' resume ID", file.replace("[1]", "`[1`]")), "{exe}");
            }
            assert_eq!(started(&v7, file, Some(file)), Ok(format!("& '{file}' resume ID")));
        }
    }

    /// The sentence for a folder of Codex's `-C`, and who it says can't: a shell of the POSIX family isn't always Git's.
    #[test]
    fn a_refusal_names_the_text_and_the_shell() {
        let agents = Agents::shipped();
        let file = Path::new(r"C:\npm\codex.cmd");
        let resumed = |shell: &Profile, extra: &[&str]| {
            let extra: Vec<String> = extra.iter().map(|arg| arg.to_string()).collect();
            super::build_line(shell, &agents, "codex", Program::Batch(file), None, &extra, None, false)
        };
        for (id, exe, name) in [
            ("git-bash", r"D:\tools\bash.exe", "Git Bash"),
            ("own", r"C:\Program Files\Git\bin\bash.exe", "Git Bash"),
            ("own", r"C:\msys64\usr\bin\bash.exe", "This shell"),
            ("zsh", r"C:\msys64\usr\bin\zsh.exe", "This shell"),
        ] {
            let shell = profile(id, &[exe], ShellFamily::Posix);
            for (text, has) in [("say \"x & y\"", '&'), ("fix \"foo()\"", ')')] {
                assert_eq!(
                    resumed(&shell, &["resume", text, "ID"]).unwrap_err(),
                    format!(
                        "{name} can't pass the \"{has}\" in \"{text}\" to a batch file (.cmd or .bat). Use PowerShell."
                    )
                );
            }
            assert_eq!(
                resumed(&shell, &["a\nb"]).unwrap_err(),
                format!("{name} can't pass a line break to a batch file (.cmd or .bat).")
            );
        }
    }

    /// Git Bash's line for a batch file: a word that needs it starts with what cmd reads as nothing, whose space has MSYS2
    /// put the word in quotes. Any other is as it was.
    #[test]
    fn git_bash_keeps_a_batch_files_words_in_quotes() {
        let [_, _, bash, _] = one_of_each_shell();
        let line = |arg: &str, prompt: Option<&str>| {
            let file = Program::Batch(Path::new(r"C:\npm\codex.cmd"));
            let extra = [
                "resume".to_string(),
                "-C".to_string(),
                arg.to_string(),
                "ID".to_string(),
            ];
            super::build_line(&bash, &Agents::shipped(), "codex", file, prompt, &extra, None, false).unwrap()
        };
        let start = "NoDefaultCurrentDirectoryInExePath=1 \\builtin command \"$SYSTEMROOT\"/System32/cmd.exe ./d/c \
                     'C:\\npm\\codex.cmd' resume -C";
        for (arg, word) in [
            (r"C:\src\a&b", r"'%cd:~, 0%C:\src\a&b'"),
            (r"C:\src\x", r"'%cd:~, 0%C:\src\x'"),
            (r"\\s\x", r"'%cd:~, 0%\%cd:~,%\s\x'"),
            (r"C:\", r"'%cd:~, 0%C:\%cd:~,%\%cd:~,%'"),
            ("/init", "'%cd:~, 0%/init'"),
            ("50%", "'%cd:~, 0%50%%cd:~,%'"),
            ("it's", r"'%cd:~, 0%it'\''s'"),
            ("two words", "'%cd:~, 0%two words'"),
            ("", "'%cd:~, 0%'"),
            ("--name=x.y", "--name=x.y"),
        ] {
            assert_eq!(line(arg, None), format!("{start} {word} ID"));
        }
        assert_eq!(
            line("x", Some("/review it")),
            format!("{start} x ID '%cd:~, 0%/review it'")
        );
    }

    #[test]
    fn a_script_is_named_by_its_full_path() {
        let [pwsh, _, bash, zsh] = one_of_each_shell();
        assert_eq!(
            started(&pwsh, "codex", Some(r"C:\A B\codex.ps1")).as_deref(),
            Ok(r"& 'C:\A B\codex.ps1' resume ID")
        );
        for posix in [&bash, &zsh] {
            assert_eq!(
                started(posix, "codex", Some(r"C:\A B\codex")).as_deref(),
                Ok("'C:/A B/codex' resume ID")
            );
        }
    }

    #[test]
    fn a_batch_files_line_sets_the_variable_for_it_alone() {
        let [pwsh, cmd, bash, zsh] = one_of_each_shell();
        let file = r"C:\A B\codex.CMD";
        assert_eq!(
            started(&pwsh, "codex", Some(file)).unwrap(),
            "& { $was = $env:NoDefaultCurrentDirectoryInExePath; $env:NoDefaultCurrentDirectoryInExePath = '1'; \
             try { & 'C:\\A B\\codex.CMD' resume ID } finally { $env:NoDefaultCurrentDirectoryInExePath = $was } }"
        );
        let own_cmd = r#""$SYSTEMROOT"/System32/cmd.exe ./d/c"#;
        for (file, named) in [
            (file, r"@ 'C:\A B\codex.CMD'"),
            (r"C:\A %OS% B\codex.cmd", r"@ 'C:\A %%cd:~,%OS%%cd:~,% B\codex.cmd'"),
            (r"C:\a&b\%OS%\codex.cmd", r"'C:\a^&b\^%^OS^%^\codex.cmd'"),
            // One `\` more: MSYS2 makes one of two.
            (r"\\server\share\codex.cmd", r"'\\\server\share\codex.cmd'"),
            (r"\\server\A B\codex.cmd", r"@ '\\\server\A B\codex.cmd'"),
        ] {
            assert_eq!(
                started(&bash, "codex", Some(file)),
                Ok(format!(
                    r"NoDefaultCurrentDirectoryInExePath=1 \builtin command {own_cmd} {named} resume ID"
                ))
            );
            // `\builtin` is bash's.
            assert_eq!(
                started(&zsh, "codex", Some(file)),
                Ok(format!(
                    "NoDefaultCurrentDirectoryInExePath=1 {own_cmd} {named} resume ID"
                ))
            );
        }
        let inner = r"%SystemRoot%\System32\cmd.exe /d /c set NoDefaultCurrentDirectoryInExePath=1^&^& ";
        for (file, word) in [
            (r"C:\tools\codex.bat", r"C:\tools\codex.bat"),
            (file, r#""C:\A B\codex.CMD""#),
            // Each escape is read twice, by the shell's cmd and by the harness's own.
            (r"C:\a&b\codex.cmd", r"C:\a^^^&b\codex.cmd"),
        ] {
            let line = started(&cmd, file, Some(file)).unwrap();
            assert_eq!(line, format!("{inner}{word} resume ID"));
            // The end mark's line has one inner cmd, not two.
            assert_eq!(
                line_with_end(&cmd, line.clone(), "0f3a"),
                format!(r"{line} & %SystemRoot%\System32\cmd.exe /d /k prompt $E]633;P;StackadeEnd=0f3a$E\$E[A<nul")
            );
        }
    }

    /// The quotes of a path with a space reach cmd from the quoting of an argument, so the path is one by itself.
    #[test]
    fn a_quoted_path_is_an_argument_of_its_own_in_command_prompts_argv() {
        let cmd = profile("cmd", &["cmd.exe"], ShellFamily::Cmd);
        let line = r#""C:\A (B) & c\claude.exe" --resume abc-1"#;
        assert_eq!(
            harness_argv(&cmd, line.into()),
            ["cmd.exe", "/k", "@", r"C:\A (B) & c\claude.exe", "--resume", "abc-1"]
        );
        // An argument gets quotes only where it has a space, so a path with none starts with what cmd reads as nothing.
        assert_eq!(
            harness_argv(&cmd, r#""C:\a!&b\claude.exe" --resume abc-1"#.into()),
            [
                "cmd.exe",
                "/k",
                "@",
                r"%cd:~, 0%C:\a!&b\claude.exe",
                "--resume",
                "abc-1"
            ]
        );
        let inner = r"%SystemRoot%\System32\cmd.exe";
        assert_eq!(
            line_argv_with_end(&cmd, line.into(), "0f3a"),
            [
                "cmd.exe",
                "/k",
                inner,
                "/d",
                "/c",
                "@",
                r"C:\A (B) & c\claude.exe",
                "--resume",
                "abc-1",
                "&",
                inner,
                "/d",
                "/k",
                "prompt",
                r"$E]633;P;StackadeEnd=0f3a$E\$E[A<nul"
            ]
        );
    }

    #[test]
    fn command_prompt_runs_a_file_by_a_full_path_with_an_ending() {
        for file in [
            r"C:\tools\claude.exe",
            r"C:\A B\claude.cmd",
            "C:/tools/claude.CMD",
            r"\\s\share\x.bat",
            // Not a program's ending: Windows opens the file with the program its ending names.
            r"C:\tools\my-agent.py",
        ] {
            assert_eq!(cmd_cant_run(Path::new(file)), None, "{file}");
        }
        assert_eq!(
            cmd_cant_run(Path::new(r"C:\tools\claude")).as_deref(),
            Some(r"C:\tools\claude, and Command Prompt doesn't run a file with no ending such as .exe or .cmd")
        );
        for file in [
            r"tools\claude.exe",
            r".\claude.cmd",
            r"\claude.exe",
            "C:claude.exe",
            "claude",
        ] {
            assert_eq!(
                cmd_cant_run(Path::new(file)),
                Some(format!(
                    "{file}, through a relative folder on PATH, and Command Prompt starts a harness by its full path"
                ))
            );
        }
    }

    const PICK: &str = "pick-stackade-test";

    /// Folders of files named `PICK`, each folder named by what it holds (`sh+cmd`): the kinds of `picked_kind`. The
    /// files are never run.
    #[cfg(windows)]
    fn folders_of_picks(folders: &[&str]) -> tempfile::TempDir {
        let base = tempfile::tempdir().unwrap();
        for folder in folders {
            let dir = base.path().join(folder);
            std::fs::create_dir_all(&dir).unwrap();
            for kind in folder.split('+') {
                let (ending, text) = match kind {
                    "sh" => ("", "#!/bin/sh\n"),
                    "colon" => ("", ":\n"),
                    "text" => ("", "text\n"),
                    "exe" => (".exe", "MZ"),
                    "com" => (".com", "MZ"),
                    "cmd" => (".cmd", "@echo off\r\n"),
                    "bat" => (".bat", "@echo off\r\n"),
                    "ps1" => (".ps1", "exit\n"),
                    "vbs" => (".vbs", "'\n"),
                    _ => panic!("{kind}"),
                };
                std::fs::write(dir.join(format!("{PICK}{ending}")), text).unwrap();
            }
        }
        base
    }

    #[cfg(windows)]
    const PICK_PATHS: [&[&str]; 20] = [
        &["exe"],
        &["cmd"],
        &["bat"],
        &["ps1"],
        &["sh"],
        &["com"],
        &["vbs"],
        &["sh+cmd+ps1"],
        &["sh+cmd+ps1+exe"],
        &["cmd+bat"],
        &["cmd", "exe"],
        &["cmd", "ps1"],
        &["cmd", "sh"],
        &["ps1", "exe"],
        &["sh", "exe"],
        &["text", "exe"],
        &["text", "sh"],
        &["colon", "exe"],
        &["com", "exe"],
        &["vbs", "cmd"],
    ];

    /// The words each PATH is asked for: the harness's, one with an ending, and one that is the whole path of the first
    /// folder's.
    #[cfg(windows)]
    fn pick_words(base: &Path, path: &[&str]) -> [String; 3] {
        let whole = base.join(path[0]).join(PICK).to_string_lossy().into_owned();
        [PICK.to_string(), format!("{PICK}.cmd"), whole]
    }

    /// The output of `command`, a shell that runs no profile of the person's, by its lines.
    #[cfg(windows)]
    fn lines_of(command: &mut std::process::Command) -> Vec<String> {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = command
            .stdin(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{text}\n{}", String::from_utf8_lossy(&out.stderr));
        text.lines().map(|line| line.trim_end().to_string()).collect()
    }

    /// PowerShell itself says which file it starts for each word on each PATH.
    #[cfg(windows)]
    #[test]
    fn powershell_starts_the_file_stackade_names() {
        const PATHEXT: &str = ".COM;.EXE;.BAT;.CMD;.VBS";
        let folders: Vec<&str> = PICK_PATHS.concat();
        let base = folders_of_picks(&folders);
        let (mut script, mut expected) = (String::new(), Vec::new());
        for path in PICK_PATHS {
            let dirs: Vec<PathBuf> = path.iter().map(|dir| base.path().join(dir)).collect();
            let joined = std::env::join_paths(&dirs).unwrap();
            script += &format!("$env:PATH = {}\n", powershell_quote(&joined.to_string_lossy()));
            for word in pick_words(base.path(), path) {
                script += &format!(
                    "[Console]::Out.WriteLine((Get-Command {} -CommandType ExternalScript,Application \
                     -ErrorAction SilentlyContinue | Select-Object -First 1).Source)\n",
                    powershell_quote(&word)
                );
                let file = shell_file(ShellFamily::PowerShell, &word, &joined, PATHEXT.as_ref());
                expected.push((word, path, file.unwrap_or_default()));
            }
        }
        // The file itself, by the one path Windows has for it: PowerShell answers with the long name of a folder that the
        // test was given by its 8.3 name. None where nothing is named; a file that isn't there fails the test.
        let itself = |path: &Path| {
            (!path.as_os_str().is_empty())
                .then(|| std::fs::canonicalize(path).unwrap_or_else(|e| panic!("{path:?}: {e}")))
        };
        let v5 = PathBuf::from(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe");
        for shell in std::iter::once(v5).chain(command_path("pwsh.exe")) {
            let said = lines_of(
                std::process::Command::new(&shell)
                    .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &script])
                    .env("PATHEXT", PATHEXT),
            );
            assert_eq!(said.len(), expected.len(), "{shell:?}: {said:?}");
            for (said, (word, path, file)) in said.iter().zip(&expected) {
                let said = itself(Path::new(said));
                // The one exception of `shell_file`: a file with no ending, which PowerShell finds but can't start.
                if word.contains('\\') && path[0].starts_with("sh+") {
                    assert_eq!(said, itself(Path::new(word)), "{path:?} in {shell:?}");
                    assert!(ends_in(file, &["ps1"]), "{file:?}");
                    continue;
                }
                assert_eq!(said, itself(file), "{word} on {path:?} in {shell:?}");
            }
        }
    }

    /// Git Bash itself says which file it finds for each word on each PATH. It names a file with `.exe` by the word alone,
    /// so what the file starts with is compared too. Where it finds none, only a batch file is named.
    #[cfg(windows)]
    #[test]
    fn git_bash_starts_the_file_stackade_names() {
        const PATHEXT: &str = ".COM;.EXE;.BAT;.CMD;.VBS";
        let bash = Path::new(r"C:\Program Files\Git\bin\bash.exe");
        if !bash.is_file() {
            eprintln!("skipped Git Bash: not installed");
            return;
        }
        let folders: Vec<&str> = PICK_PATHS.concat();
        let base = folders_of_picks(&folders);
        let slashed = |path: &Path| path.to_string_lossy().replace('\\', "/");
        let (mut script, mut asked) = (String::new(), Vec::new());
        for path in PICK_PATHS {
            let dirs: Vec<PathBuf> = path.iter().map(|dir| base.path().join(dir)).collect();
            let search: Vec<String> = dirs
                .iter()
                .map(|dir| format!("$(cygpath -u {})", posix_quote(&slashed(dir))))
                .collect();
            script += &format!("p=\"{}\"\n", search.join(":"));
            for word in pick_words(base.path(), path) {
                let quoted = posix_quote(&word.replace('\\', "/"));
                script += &format!(
                    "f=$(PATH=\"$p\" type -P {quoted}); \
                     if [ -n \"$f\" ]; then echo \"$(cygpath -m \"$f\")|$(head -n 1 \"$f\")\"; else echo; fi\n"
                );
                let file = shell_file(
                    ShellFamily::Posix,
                    &word,
                    &std::env::join_paths(&dirs).unwrap(),
                    PATHEXT.as_ref(),
                );
                asked.push((word, path, file));
            }
        }
        // In a file: the launcher in `bin` cuts a line this long.
        let asks = base.path().join("asks.sh");
        std::fs::write(&asks, script).unwrap();
        let said = lines_of(std::process::Command::new(bash).arg(slashed(&asks)));
        assert_eq!(said.len(), asked.len(), "{said:?}");
        for (said, (word, path, file)) in said.iter().zip(&asked) {
            let what = format!("{word} on {path:?}");
            let Some((found, starts)) = said.split_once('|') else {
                // By a whole path bash names no file it can't run.
                let cant_run = |file: &Path| word.contains('\\') && !bash_can_run(file);
                assert!(
                    file.as_deref().is_none_or(|file| is_batch(file) || cant_run(file)),
                    "{what}: {file:?}"
                );
                let batch = path.iter().any(|dir| dir.contains("cmd") || dir.contains("bat"));
                assert!(
                    !batch || word != PICK || file.is_some(),
                    "{what}: a batch file is there"
                );
                continue;
            };
            let file = file.as_deref().unwrap_or_else(|| panic!("{what}: bash finds {found}"));
            let named = slashed(file).to_lowercase();
            assert_eq!(
                named.trim_end_matches(".exe"),
                found.to_lowercase().trim_end_matches(".exe"),
                "{what}"
            );
            let text = std::fs::read_to_string(file).unwrap();
            assert_eq!(text.lines().next(), Some(starts), "{what}: {file:?}");
        }
    }

    /// A relative folder of PATH is another folder in each terminal, so no file in one is named.
    #[test]
    fn no_file_of_a_relative_folder_on_path_is_named() {
        let here = tempfile::tempdir_in(".").unwrap();
        let below = Path::new(here.path().file_name().unwrap());
        for name in ["cmd", "exe", "ps1"] {
            std::fs::write(below.join(format!("{PICK}.{name}")), "MZ").unwrap();
        }
        for family in [ShellFamily::PowerShell, ShellFamily::Posix, ShellFamily::Wsl] {
            assert_eq!(shell_file(family, PICK, below.as_os_str(), ".CMD".as_ref()), None);
        }
    }

    #[test]
    fn cmd_rejects_any_prompt() {
        let cmd = profile("cmd", &["cmd.exe"], ShellFamily::Cmd);
        for prompt in ["fix the bug", "a\"b", "100%"] {
            let err = launch_argv(&cmd, Some("claude"), Some(prompt), None).unwrap_err();
            assert_eq!(
                err,
                "Command Prompt can't pass a prompt safely. Use PowerShell or start without a prompt."
            );
        }
    }

    #[test]
    fn powershell_doubles_curly_quotes() {
        let ps = profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell);
        let argv = launch_argv(
            &ps,
            Some("claude"),
            Some("x\u{2019}; Write-Output INJECTED; \u{2019}"),
            None,
        )
        .unwrap();
        assert_eq!(
            argv.last().unwrap(),
            "& claude 'x\u{2019}\u{2019}; Write-Output INJECTED; \u{2019}\u{2019}'"
        );
        for q in ['\u{2018}', '\u{201A}', '\u{201B}'] {
            let argv = launch_argv(&ps, Some("claude"), Some(&format!("a{q}b")), None).unwrap();
            assert_eq!(argv.last().unwrap(), &format!("& claude 'a{q}{q}b'"));
        }
    }

    #[test]
    fn windows_powershell_5_rejects_double_quotes() {
        let ps5 = profile("powershell", &["powershell.exe", "-NoLogo"], ShellFamily::PowerShell);
        let err = launch_argv(&ps5, Some("claude"), Some("say \"hi\""), None).unwrap_err();
        assert_eq!(
            err,
            "Windows PowerShell 5 can't pass double quotes to the agent. Use PowerShell 7 or remove the quotes."
        );
        // The file name is matched without regard to case; a prompt without quotes is fine.
        let shouting = profile("powershell", &["C:\\Windows\\POWERSHELL.EXE"], ShellFamily::PowerShell);
        assert!(launch_argv(&shouting, Some("claude"), Some("a\"b"), None).is_err());
        assert!(launch_argv(&ps5, Some("claude"), Some("hi"), None).is_ok());
        // PowerShell 7 is unaffected.
        let pwsh = profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell);
        assert!(launch_argv(&pwsh, Some("claude"), Some("say \"hi\""), None).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn docker_desktop_distros_are_not_profiles() {
        fn distros() -> Vec<u8> {
            utf16le("\u{feff}Ubuntu\r\ndocker-desktop\r\ndocker-desktop-data\r\nDebian\r\n")
        }
        let probe = Probe {
            on_path: |_| false,
            wsl_list: distros,
            program_roots: Vec::new(),
            login_shell: None,
        };
        let ids: Vec<String> = detect_profiles(&probe).into_iter().map(|p| p.id).collect();
        assert_eq!(ids, ["wsl-ubuntu", "wsl-debian"]);
    }

    #[test]
    fn posix_agent_argv_returns_to_shell() {
        let sh = profile("login-shell", &["/bin/zsh", "-l"], ShellFamily::Posix);
        let argv = launch_argv(&sh, Some("claude"), Some("it's"), None).unwrap();
        assert_eq!(argv, ["/bin/zsh", "-l", "-c", "claude 'it'\\''s'; exec \"$SHELL\" -l"]);
    }

    #[test]
    fn git_bash_returns_to_its_own_path() {
        let gb = profile("git-bash", &["C:\\Git\\bin\\bash.exe", "-l"], ShellFamily::Posix);
        let argv = launch_argv(&gb, Some("claude"), None, None).unwrap();
        assert_eq!(
            argv.last().unwrap(),
            "trap : INT; claude; exec 'C:\\Git\\bin\\bash.exe' -l"
        );
    }

    #[test]
    fn wsl_agent_argv_runs_bash_login() {
        let wsl = profile("wsl-ubuntu", &["wsl.exe", "-d", "Ubuntu"], ShellFamily::Wsl);
        let argv = launch_argv_nd(&wsl, Some("codex"), Some("hi"), None, true).unwrap();
        assert_eq!(
            argv,
            [
                "wsl.exe",
                "-d",
                "Ubuntu",
                "--exec",
                "bash",
                "-lc",
                "trap : INT; codex --no-daemon 'hi'; exec bash -l"
            ]
        );
    }

    #[test]
    fn no_agent_returns_profile_command() {
        let ps = profile("pwsh", &["pwsh.exe", "-NoLogo"], ShellFamily::PowerShell);
        assert_eq!(launch_argv(&ps, None, Some("ignored"), None).unwrap(), ps.command);
    }

    #[test]
    fn attachment_ref_quotes_the_absolute_path() {
        let p = Path::new(r"C:\Users\Home Office\.stackade\attachments\t1\1.png");
        let quoted = format!("\"{}\"", p.display());
        for agent in [Some("claude"), Some("codex"), Some("antigravity"), Some("other"), None] {
            assert_eq!(attachment_ref(agent, p), quoted);
        }
    }

    #[test]
    fn dropped_path_ref_keeps_double_quotes_for_a_plain_name() {
        let p = Path::new(r"C:\Users\Home Office\my notes.txt");
        let quoted = format!("\"{}\"", p.display());
        for family in [
            ShellFamily::PowerShell,
            ShellFamily::Cmd,
            ShellFamily::Posix,
            ShellFamily::Wsl,
        ] {
            for agent in [Some("claude"), Some("codex"), None] {
                assert_eq!(dropped_path_ref(agent, family, p), quoted, "{family:?} {agent:?}");
            }
        }
    }

    #[test]
    fn dropped_path_ref_single_quotes_what_powershell_expands_in_double_quotes() {
        // `$`, the backtick and the typographic double quotes all act inside "…" in PowerShell.
        for name in [
            "a$(calc).txt",
            "a$env:x.txt",
            "a`b.txt",
            "a\u{201C};calc;\u{201D}.txt",
            "a\u{201E}b.txt",
        ] {
            let path = format!(r"C:\d\{name}");
            let p = Path::new(&path);
            for agent in [Some("claude"), None] {
                assert_eq!(
                    dropped_path_ref(agent, ShellFamily::PowerShell, p),
                    powershell_quote(&path),
                    "{name:?} {agent:?}"
                );
            }
        }
        assert_eq!(
            dropped_path_ref(None, ShellFamily::PowerShell, Path::new("C:\\d\\it's $x\u{2019}.txt")),
            "'C:\\d\\it''s $x\u{2019}\u{2019}.txt'"
        );
    }

    #[test]
    fn dropped_path_ref_single_quotes_what_a_posix_shell_expands_in_double_quotes() {
        for family in [ShellFamily::Posix, ShellFamily::Wsl] {
            for name in ["a$(id).txt", "a`id`.txt", "a!!.txt"] {
                let path = format!("/home/u/{name}");
                assert_eq!(
                    dropped_path_ref(None, family, Path::new(&path)),
                    posix_quote(&path),
                    "{family:?} {name:?}"
                );
            }
        }
        assert_eq!(
            dropped_path_ref(Some("codex"), ShellFamily::Posix, Path::new("/u/it's $x")),
            r"'/u/it'\''s $x'"
        );
    }

    #[test]
    fn dropped_path_ref_keeps_double_quotes_in_cmd() {
        // cmd runs nothing from inside "…": `%x%` reads a variable, and `&` or `|` is plain text.
        let p = Path::new(r"C:\d\a$(calc) & b %x%.txt");
        assert_eq!(
            dropped_path_ref(None, ShellFamily::Cmd, p),
            format!("\"{}\"", p.display())
        );
    }

    #[test]
    fn codex_resumes_a_session_by_id() {
        assert_eq!(
            resume_args("codex", ResumeTarget::Session("abc-1")),
            ["resume", "abc-1"]
        );
    }

    /// The owner's ruling 49: Codex is told the conversation's folder, so its "Working directory" picker never appears.
    /// The other harnesses find their conversation by id alone.
    #[test]
    fn a_conversation_in_its_folder_tells_codex_the_folder() {
        assert_eq!(
            resume_args("codex", ResumeTarget::SessionIn("abc-1", r"C:\work dir")),
            ["resume", "-C", r"C:\work dir", "abc-1"]
        );
        assert_eq!(
            resume_args("claude", ResumeTarget::SessionIn("abc-1", r"C:\work")),
            ["--resume", "abc-1"]
        );
        let id = "00000000-0000-4000-8000-000000000001";
        assert_eq!(
            resume_args("antigravity", ResumeTarget::SessionIn(id, r"C:\work")),
            ["--conversation", id]
        );
    }

    /// stackade-reviewer's Important 1 on `d99cfc62` (#410): Command Prompt can't pass a folder that needs quoting, so
    /// Codex there is never told its folder with `-C`, as in a WSL distro that can't name it. The process already starts
    /// in that folder (the copied line `cd`s there first), so the conversation by id is all it needs.
    #[test]
    fn codex_on_command_prompt_is_never_told_its_folder() {
        let agents = Agents::shipped();
        let cmd = profile("cmd", &["cmd.exe"], ShellFamily::Cmd);
        let line = resume_line(
            &cmd,
            &agents,
            "codex",
            Program::of_command(r"C:\tools\codex.exe"),
            None,
            Some(ResumeTarget::SessionIn("abc-1", r"C:\my work")),
        );
        assert_eq!(line.as_deref(), Ok(r"C:\tools\codex.exe resume abc-1"));
        let mut held = None;
        assert_eq!(
            in_shell(
                ShellFamily::Cmd,
                Some(ResumeTarget::SessionIn("abc-1", r"C:\work")),
                &mut held
            ),
            Some(ResumeTarget::Session("abc-1"))
        );
    }

    #[test]
    fn antigravity_resumes_a_conversation_by_id() {
        let id = "00000000-0000-4000-8000-000000000001";
        assert_eq!(
            resume_args("antigravity", ResumeTarget::Session(id)),
            ["--conversation", id]
        );
    }

    #[test]
    fn resume_args_per_agent() {
        assert_eq!(resume_args("claude", ResumeTarget::Last), ["--continue"]);
        assert_eq!(resume_args("codex", ResumeTarget::Last), ["resume", "--last"]);
        assert_eq!(resume_args("antigravity", ResumeTarget::Last), ["--continue"]);
        assert_eq!(resume_args("antigravity", ResumeTarget::Fork("abc-1")), ["--continue"]);
        // A recognised harness has no continue.
        assert!(resume_args("aider", ResumeTarget::Last).is_empty());
        assert!(resume_args("nope", ResumeTarget::Last).is_empty());
    }

    #[test]
    fn resume_argv_adds_the_continue_flag_and_no_prompt() {
        let ps = profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell);
        let argv = launch_argv_resume(&ps, Some("claude"), None, ResumeTarget::Last).unwrap();
        assert_eq!(argv.last().unwrap(), "& claude --continue");
        let sh = profile("bash", &["bash"], ShellFamily::Posix);
        let argv = launch_argv_resume_nd(&sh, Some("codex"), None, ResumeTarget::Last, true).unwrap();
        assert!(
            argv.last()
                .unwrap()
                .starts_with("trap : INT; codex resume --last --no-daemon; exec")
        );
        let cmd = profile("cmd", &["cmd.exe"], ShellFamily::Cmd);
        let claude = Some(("claude", Program::of_command(r"C:\tools\claude.exe")));
        assert_eq!(
            super::launch_argv_resume(&cmd, &Agents::shipped(), claude, None, ResumeTarget::Last, false).unwrap(),
            ["cmd.exe", "/k", r"C:\tools\claude.exe --continue"]
        );
        let argv = launch_argv_resume(&ps, Some("antigravity"), None, ResumeTarget::Last).unwrap();
        assert_eq!(argv.last().unwrap(), "& agy --continue");
        // A plain shell is just its own command.
        assert_eq!(
            launch_argv_resume(&ps, None, None, ResumeTarget::Last).unwrap(),
            ps.command
        );
    }

    #[test]
    fn resume_by_session_id() {
        let ps = profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell);
        let by_id = ResumeTarget::Session("abc-1");
        let argv = launch_argv_resume(&ps, Some("claude"), None, by_id).unwrap();
        assert_eq!(argv.last().unwrap(), "& claude --resume abc-1");
        let argv = launch_argv_resume(&ps, Some("claude"), Some(SessionMode::Bypass), by_id).unwrap();
        assert_eq!(
            argv.last().unwrap(),
            "& claude --resume abc-1 --permission-mode bypassPermissions"
        );
        let argv = launch_argv_resume_nd(&ps, Some("codex"), None, by_id, true).unwrap();
        assert_eq!(argv.last().unwrap(), "& codex resume abc-1 --no-daemon");
    }

    #[test]
    fn resume_command_line_is_the_one_the_session_runs() {
        let agents = Agents::shipped();
        let target = Some(ResumeTarget::Session("abc-1"));
        for (family, command, claude) in [
            (ShellFamily::PowerShell, "pwsh.exe", "claude"),
            (ShellFamily::Cmd, "cmd.exe", r"C:\Program Files\claude.exe"),
            (ShellFamily::Posix, "bash", "claude"),
        ] {
            let p = profile("p", &[command], family);
            let claude = Program::of_command(claude);
            let line = resume_line(&p, &agents, "claude", claude, Some(SessionMode::Plan), target).unwrap();
            let argv = super::launch_argv_resume(
                &p,
                &agents,
                Some(("claude", claude)),
                Some(SessionMode::Plan),
                ResumeTarget::Session("abc-1"),
                false,
            )
            .unwrap();
            // The shell's own wrapper is all the argv adds to the line.
            assert_eq!(argv, harness_argv(&p, line.clone()));
            assert!(line.contains("--resume abc-1 --permission-mode plan"), "{line}");
            if family == ShellFamily::Cmd {
                assert!(line.starts_with(r#""C:\Program Files\claude.exe" --resume"#), "{line}");
            }
        }
        let ps = profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell);
        // No target: a new conversation, with the mode's flags.
        let fresh = resume_line(
            &ps,
            &agents,
            "claude",
            Program::Name("claude"),
            Some(SessionMode::Plan),
            None,
        )
        .unwrap();
        assert_eq!(fresh, "& claude --permission-mode plan");
        // Codex never gets `--no-daemon` in a line meant for a person's own terminal.
        let codex = resume_line(
            &ps,
            &agents,
            "codex",
            Program::Name("codex"),
            None,
            Some(ResumeTarget::Session("x1")),
        )
        .unwrap();
        assert_eq!(codex, "& codex resume x1");
    }

    #[test]
    fn fork_args_add_fork_session() {
        assert_eq!(
            resume_args("claude", ResumeTarget::Fork("abc-1")),
            ["--resume", "abc-1", "--fork-session"]
        );
        // Codex and Antigravity can't fork by id, so they take the same arguments as `Last`.
        assert_eq!(resume_args("codex", ResumeTarget::Fork("abc-1")), ["resume", "--last"]);
        let ps = profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell);
        let argv = launch_argv_resume(&ps, Some("claude"), None, ResumeTarget::Fork("abc-1")).unwrap();
        assert_eq!(argv.last().unwrap(), "& claude --resume abc-1 --fork-session");
        let argv = launch_argv_resume(
            &ps,
            Some("claude"),
            Some(SessionMode::Bypass),
            ResumeTarget::Fork("abc-1"),
        )
        .unwrap();
        assert_eq!(
            argv.last().unwrap(),
            "& claude --resume abc-1 --fork-session --permission-mode bypassPermissions"
        );
    }

    #[test]
    fn mode_args_match_the_plan_table() {
        use SessionMode::*;
        let mode_args = |agent: &str, mode| mode_args(agent, mode).unwrap();
        assert_eq!(mode_args("claude", Manual), ["--permission-mode", "manual"]);
        assert_eq!(mode_args("claude", Plan), ["--permission-mode", "plan"]);
        assert_eq!(mode_args("claude", AutoEdit), ["--permission-mode", "acceptEdits"]);
        assert_eq!(mode_args("claude", FullAuto), ["--permission-mode", "auto"]);
        assert_eq!(mode_args("claude", Bypass), ["--permission-mode", "bypassPermissions"]);
        assert_eq!(mode_args("claude", DontAsk), ["--permission-mode", "dontAsk"]);
        assert!(mode_args("codex", DontAsk).is_empty());
        assert!(mode_args("antigravity", DontAsk).is_empty());
        let manual = ["--sandbox", "read-only", "--ask-for-approval", "on-request"];
        assert_eq!(mode_args("codex", Manual), manual);
        assert_eq!(mode_args("codex", Plan), mode_args("codex", Manual));
        assert_eq!(
            mode_args("codex", AutoEdit),
            ["--sandbox", "workspace-write", "--ask-for-approval", "on-request"]
        );
        assert_eq!(mode_args("codex", FullAuto), ["--approve-for-me"]);
        assert_eq!(
            mode_args("codex", Bypass),
            ["--dangerously-bypass-approvals-and-sandbox"]
        );
        assert!(mode_args("antigravity", Manual).is_empty());
        assert_eq!(mode_args("antigravity", Plan), ["--mode", "plan"]);
        assert_eq!(mode_args("antigravity", AutoEdit), ["--mode", "accept-edits"]);
        assert_eq!(mode_args("antigravity", FullAuto), ["--mode", "auto"]);
        assert_eq!(mode_args("antigravity", Bypass), ["--dangerously-skip-permissions"]);
    }

    #[test]
    fn codex_starts_with_its_own_app_server() {
        // In Codex's shared daemon every session's hooks carry the first tab's id (slice 6a decision 12).
        let ps = profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell);
        let argv = launch_argv_nd(&ps, Some("codex"), Some("hi"), Some(SessionMode::Manual), true).unwrap();
        assert!(argv.last().unwrap().starts_with("& codex --no-daemon "), "{argv:?}");
        // The flag is Codex's own: no other agent gets it, whatever the caller says.
        let argv = launch_argv_nd(&ps, Some("claude"), None, None, true).unwrap();
        assert!(!argv.last().unwrap().contains("--no-daemon"));
    }

    #[test]
    fn codex_starts_without_no_daemon_when_the_version_does_not_take_it() {
        let ps = profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell);
        let argv = launch_argv_nd(&ps, Some("codex"), Some("hi"), None, false).unwrap();
        assert_eq!(argv.last().unwrap(), "& codex 'hi'");
        let argv = launch_argv_resume_nd(&ps, Some("codex"), None, ResumeTarget::Last, false).unwrap();
        assert_eq!(argv.last().unwrap(), "& codex resume --last");
    }

    #[test]
    fn resume_puts_the_mode_flags_after_the_resume_args() {
        let ps = profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell);
        let argv = launch_argv_resume(&ps, Some("claude"), Some(SessionMode::Bypass), ResumeTarget::Last).unwrap();
        assert_eq!(
            argv.last().unwrap(),
            "& claude --continue --permission-mode bypassPermissions"
        );
        let argv = launch_argv_resume_nd(
            &ps,
            Some("codex"),
            Some(SessionMode::FullAuto),
            ResumeTarget::Last,
            true,
        )
        .unwrap();
        assert_eq!(
            argv.last().unwrap(),
            "& codex resume --last --no-daemon --approve-for-me"
        );
    }

    #[test]
    fn a_new_agent_session_starts_with_its_mode_flags_before_the_prompt() {
        let ps = profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell);
        let argv = launch_argv(&ps, Some("claude"), Some("hi"), Some(SessionMode::Plan)).unwrap();
        assert_eq!(argv.last().unwrap(), "& claude --permission-mode plan 'hi'");
    }

    #[test]
    fn antigravity_launches_keep_their_native_mode_flags() {
        // With StackADE's hooks installed or not, agy starts with its own flags: a call the core passes goes
        // back to agy's mode, and in Bypass only the flag makes agy run what a card allowed.
        let ps = profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell);
        for (mode, flags) in [
            (SessionMode::Manual, ""),
            (SessionMode::AutoEdit, " --mode accept-edits"),
            (SessionMode::Bypass, " --dangerously-skip-permissions"),
        ] {
            let argv = launch_argv(&ps, Some("antigravity"), None, Some(mode)).unwrap();
            assert_eq!(argv.last().unwrap(), &format!("& agy{flags}"), "{mode:?}");
        }
        assert!(mode_args("antigravity", SessionMode::Manual).unwrap().is_empty());
        assert_eq!(
            mode_args("antigravity", SessionMode::AutoEdit).unwrap(),
            ["--mode", "accept-edits"]
        );
        assert_eq!(
            mode_args("antigravity", SessionMode::Bypass).unwrap(),
            ["--dangerously-skip-permissions"]
        );
    }

    #[test]
    fn a_plain_shell_ignores_the_mode() {
        let ps = profile("pwsh", &["pwsh.exe", "-NoLogo"], ShellFamily::PowerShell);
        assert_eq!(
            launch_argv(&ps, None, None, Some(SessionMode::Plan)).unwrap(),
            ps.command
        );
    }

    #[test]
    fn unknown_agent_is_an_error() {
        let ps = profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell);
        assert_eq!(
            launch_argv(&ps, Some("nope"), None, None).unwrap_err(),
            "Unknown agent: nope."
        );
        assert_eq!(agent_command("antigravity"), Some("agy"));
        assert_eq!(agent_command("aider"), None);
    }

    /// Copilot CLI is a recognised harness (#359): no adapter owns its program or package, and its recognised row finds
    /// both.
    #[test]
    fn copilot_cli_is_found_by_its_recognised_row_not_an_adapter() {
        assert_eq!(agent_command("copilot"), None);
        assert_eq!(adapter_of_exe("copilot"), None);
        assert_eq!(adapter_of_package("@github/copilot"), None);
        let agents = crate::agents::manifest::Agents::shipped();
        assert_eq!(agents.agent_of_exe("copilot").as_deref(), Some("copilot"));
        assert_eq!(agents.agent_of_package("@github/copilot").as_deref(), Some("copilot"));
    }

    #[test]
    fn program_name_is_the_lowercase_basename_without_one_ending() {
        assert_eq!(program_name("C:\\x\\Codex.EXE"), "codex");
        assert_eq!(program_name("/usr/bin/claude"), "claude");
        assert_eq!(program_name("run.cmd"), "run");
        assert_eq!(program_name("a.exe.exe"), "a.exe");
    }

    #[test]
    fn program_of_skips_wrappers_and_quotes() {
        assert_eq!(program_of("docker compose up").as_deref(), Some("docker"));
        assert_eq!(program_of("npx @openai/codex").as_deref(), Some("@openai/codex"));
        assert_eq!(program_of("pnpm dlx @openai/codex").as_deref(), Some("@openai/codex"));
        assert_eq!(program_of("pnpm exec codex").as_deref(), Some("codex"));
        assert_eq!(program_of("yarn dlx codex").as_deref(), Some("codex"));
        assert_eq!(program_of("bunx codex").as_deref(), Some("codex"));
        assert_eq!(program_of("winpty claude").as_deref(), Some("claude"));
        assert_eq!(program_of(".\\codex.exe").as_deref(), Some("codex"));
        assert_eq!(program_of("./codex").as_deref(), Some("codex"));
        assert_eq!(program_of("& 'C:\\a b\\claude.cmd' -c").as_deref(), Some("claude"));
        assert_eq!(program_of("pnpm test").as_deref(), Some("pnpm"));
        assert_eq!(program_of("   "), None);
    }

    #[test]
    fn agent_in_reads_the_processes_that_run() {
        let chain = |names: &[&str]| names.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let agent = |names: &[&str], node: Option<&str>| agent_in(&chain(names), node);
        assert_eq!(
            agent(&["cmd", "node", "codex-x86_64-pc-windows-msvc"], None).as_deref(),
            Some("codex")
        );
        assert_eq!(agent(&["claude"], None).as_deref(), Some("claude"));
        assert_eq!(agent(&["agy"], None).as_deref(), Some("antigravity"));
        // `npx @anthropic-ai/claude-code` runs node on the package's script.
        assert_eq!(
            agent(
                &["node", "cmd", "node"],
                Some(r"node C:\u\npm-cache\_npx\1f\node_modules\@anthropic-ai\claude-code\cli.js")
            )
            .as_deref(),
            Some("claude")
        );
        assert_eq!(agent(&["node"], Some("node server.js")), None);
        assert_eq!(agent(&["node"], None), None);
        assert_eq!(agent(&["claude-helper"], None), None);
        assert_eq!(agent(&["codex"], None).as_deref(), Some("codex"));
        assert_eq!(agent(&[], None), None);
    }

    fn pwsh() -> Profile {
        profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell)
    }

    #[test]
    fn a_recognised_harness_launches_as_its_plain_command() {
        for (agent, line) in [("grok", "& grok"), ("qwen", "& qwen"), ("copilot", "& copilot")] {
            let argv = launch_argv(&pwsh(), Some(agent), None, Some(SessionMode::Manual)).unwrap();
            assert_eq!(argv.last().unwrap(), line, "{agent}");
        }
    }

    /// Qwen Code and Copilot CLI are recognised harnesses: no mode flags, no resume, run by hand they are still
    /// detected, by their program or as their npm package's node.
    #[test]
    fn qwen_and_copilot_have_no_mode_or_resume_and_are_detected() {
        for (agent, node) in [
            ("qwen", r"node C:\u\npm\node_modules\@qwen-code\qwen-code\dist\index.js"),
            ("copilot", r"node C:\u\npm\node_modules\@github\copilot\index.js"),
        ] {
            for mode in [
                SessionMode::Manual,
                SessionMode::Plan,
                SessionMode::AutoEdit,
                SessionMode::FullAuto,
                SessionMode::Bypass,
                SessionMode::DontAsk,
            ] {
                assert_eq!(mode_args(agent, mode), None, "{agent} {mode:?}");
            }
            for target in [
                ResumeTarget::Last,
                ResumeTarget::Session("00000000-0000-4000-8000-000000000001"),
                ResumeTarget::Fork("abc-1"),
            ] {
                assert!(resume_args(agent, target).is_empty(), "{agent} {target:?}");
            }
            assert_eq!(agent_in(&["pwsh".into(), agent.into()], None).as_deref(), Some(agent));
            assert_eq!(agent_in(&["node".into()], Some(node)).as_deref(), Some(agent));
        }
    }

    /// No recognised harness has an adapter's command, program or package (#359, #360): the recognised table alone
    /// names them, and detection goes through its rows.
    #[test]
    fn no_recognised_harness_is_an_adapter() {
        for r in crate::agents::recognised::RECOGNISED {
            assert_eq!(agent_command(r.id), None, "{}", r.id);
            for name in r.commands.iter().chain(r.exe_names) {
                assert_eq!(adapter_of_exe(name), None, "{} {name}", r.id);
            }
            for package in r.packages {
                assert_eq!(adapter_of_package(package), None, "{} {package}", r.id);
            }
        }
    }

    #[test]
    fn a_standalone_qwen_node_is_recognised() {
        let lines = [
            // The launcher's node, then its two children (Q10).
            r#""C:\Users\u\AppData\Local\qwen-code\qwen-code\bin\..\node\node.exe"  "C:\Users\u\AppData\Local\qwen-code\qwen-code\bin\..\lib\cli-entry.js" --approval-mode default"#,
            r#""C:\Users\u\AppData\Local\qwen-code\qwen-code\node\node.exe" --expose-gc "C:\Users\u\AppData\Local\qwen-code\qwen-code\lib\cli.js" --resume x"#,
            // The npm package.
            r#"node C:\Users\u\AppData\Roaming\npm\node_modules\@qwen-code\qwen-code\cli.js"#,
        ];
        for line in lines {
            assert_eq!(
                agent_in(&["node".into()], Some(line)).as_deref(),
                Some("qwen"),
                "{line}"
            );
            assert_eq!(agent_of_node_argv(&words(line)), Some("qwen"), "{line}");
        }
        // Other node programs, and another project's qwen-code folder, are nobody's.
        for line in [
            "node server.js",
            r#"node C:\work\qwen-code\README.js"#,
            r#"node C:\work\qwen-code\cli.js"#,
            r#"python C:\work\qwen-code\lib\cli.js"#,
        ] {
            assert_eq!(agent_in(&["node".into()], Some(line)), None, "{line}");
            assert_eq!(agent_of_node_argv(&words(line)), None, "{line}");
        }
    }

    #[test]
    fn an_npm_claude_node_is_recognised() {
        // A `claude` typed in Git Bash or cmd runs the npm shim, whose deepest process is node on the package's script.
        for line in [
            r#"node C:\Users\u\AppData\Roaming\npm\node_modules\@anthropic-ai\claude-code\cli.js"#,
            r#""C:\Program Files\nodejs\node.exe" "C:\Users\u\AppData\Roaming\npm\node_modules\@anthropic-ai\claude-code\cli.js" --resume"#,
            "node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js",
        ] {
            assert_eq!(agent_of_node_argv(&words(line)), Some("claude"), "{line}");
        }
        // Another file of the package, or another package's cli.js, is nobody's.
        for line in [
            r#"node C:\Users\u\AppData\Roaming\npm\node_modules\@anthropic-ai\claude-code\scripts\preinstall.js"#,
            r#"node C:\work\claude-code\cli.js"#,
        ] {
            assert_eq!(agent_of_node_argv(&words(line)), None, "{line}");
        }
    }

    #[test]
    fn a_prompt_for_a_cli_without_one_is_refused() {
        // No recognised harness takes a first prompt.
        for (agent, cli) in [
            ("qwen", "Qwen Code"),
            ("copilot", "Copilot CLI"),
            ("cursor", "Cursor CLI"),
            ("opencode", "opencode"),
            ("grok", "Grok Build"),
            ("kimi", "Kimi Code CLI"),
            ("crush", "Crush"),
            ("amp", "Amp"),
            ("aider", "Aider"),
        ] {
            let err = launch_argv(&pwsh(), Some(agent), Some("hi"), None).unwrap_err();
            assert_eq!(err, format!("{cli} can't take a first prompt. Start it, then type it."));
            // No prompt, or an empty one, starts it.
            assert!(launch_argv(&pwsh(), Some(agent), None, None).is_ok());
            assert!(launch_argv(&pwsh(), Some(agent), Some(""), None).is_ok());
        }
    }

    #[test]
    fn a_recognised_harness_resumes_as_its_plain_command_for_every_target() {
        for target in [
            ResumeTarget::Last,
            ResumeTarget::Session("abc-1"),
            ResumeTarget::Fork("abc-1"),
        ] {
            let line = |agent| {
                launch_argv_resume(&pwsh(), Some(agent), None, target)
                    .unwrap()
                    .pop()
                    .unwrap()
            };
            assert_eq!(line("grok"), "& grok");
            assert_eq!(line("amp"), "& amp");
            assert_eq!(line("aider"), "& aider");
            assert_eq!(line("qwen"), "& qwen");
            assert_eq!(line("copilot"), "& copilot");
        }
    }

    #[test]
    fn an_unmapped_mode_adds_no_flags_and_is_refused_by_the_server() {
        // A recognised harness maps no mode at all.
        for agent in ["cursor", "opencode", "grok", "aider"] {
            for mode in [SessionMode::Manual, SessionMode::Plan, SessionMode::Bypass] {
                assert_eq!(mode_args(agent, mode), None, "{agent} {mode:?}");
            }
        }
        // The adapters keep `Some(&[])` where they had no flags.
        assert_eq!(mode_args("antigravity", SessionMode::Manual), Some(vec![]));
        assert_eq!(mode_args("codex", SessionMode::DontAsk), Some(vec![]));
        // build_argv itself adds nothing for it; the server's check is what refuses.
        let argv = launch_argv(&pwsh(), Some("cursor"), None, Some(SessionMode::AutoEdit)).unwrap();
        assert_eq!(argv.last().unwrap(), "& cursor-agent");
    }

    fn own_agent(command: &str) -> AgentManifest {
        AgentManifest {
            id: "mine".into(),
            name: "Mine".into(),
            cli: "Mine".into(),
            mark: "generic".into(),
            commands: vec![command.into()],
            reject_paths: vec![],
            version_shape: None,
            exe_names: vec!["my agent".into()],
            packages: vec![],
            prompt: PromptStyle::Positional,
            continue_args: None,
            modes: Default::default(),
        }
    }

    /// An own agent whose manifest puts its first prompt after a flag: the flag goes before the prompt, and the prompt
    /// is quoted for the shell (POSIX's `'\''` included).
    #[test]
    fn an_own_agents_prompt_flag_goes_before_its_quoted_prompt() {
        let mut agent = own_agent("mine");
        agent.prompt = PromptStyle::Flag {
            flag: "--prompt".into(),
        };
        let agents = Agents::with_own(vec![agent]);
        let launch = |profile: &Profile, prompt: &str| {
            super::launch_argv(
                profile,
                &agents,
                Some(("mine", Program::Name("mine"))),
                Some(prompt),
                None,
                false,
            )
            .unwrap()
        };
        assert_eq!(launch(&pwsh(), "x").last().unwrap(), "& mine --prompt 'x'");
        let sh = profile("login-shell", &["/bin/zsh", "-l"], ShellFamily::Posix);
        let line = launch(&sh, "it's").pop().unwrap();
        assert!(line.starts_with("mine --prompt 'it'\\''s'; exec"), "{line}");
    }

    /// An own agent with a positional prompt and mapped modes: the mode's flags come first, then the prompt.
    #[test]
    fn an_own_agents_mode_flags_go_before_its_positional_prompt() {
        let mut agent = own_agent("mine");
        agent.modes.insert(SessionMode::Manual, vec![]);
        agent
            .modes
            .insert(SessionMode::Plan, vec!["--permission-mode".into(), "plan".into()]);
        let agents = Agents::with_own(vec![agent]);
        let launch = |mode| {
            super::launch_argv(
                &pwsh(),
                &agents,
                Some(("mine", Program::Name("mine"))),
                Some("fix it"),
                Some(mode),
                false,
            )
            .unwrap()
            .pop()
            .unwrap()
        };
        assert_eq!(launch(SessionMode::Plan), "& mine --permission-mode plan 'fix it'");
        assert_eq!(launch(SessionMode::Manual), "& mine 'fix it'");
    }

    #[test]
    fn an_own_command_with_a_space_is_quoted_per_shell() {
        let path = Path::new("C:\\Users\\Home Office\\tools\\my agent.exe");
        let agents = Agents::with_own(vec![own_agent("x")]);
        let launch = |profile: &Profile, flags: &[&str]| {
            let mut agent = own_agent("x");
            agent
                .modes
                .insert(SessionMode::Bypass, flags.iter().map(|f| f.to_string()).collect());
            let agents = Agents::with_own(vec![agent]);
            super::launch_argv(
                profile,
                &agents,
                Some(("mine", Program::Path(path))),
                None,
                Some(SessionMode::Bypass),
                false,
            )
        };
        let argv = launch(&pwsh(), &[]).unwrap();
        assert_eq!(argv.last().unwrap(), "& 'C:\\Users\\Home Office\\tools\\my agent.exe'");
        // Own flags with a space or a quote are quoted the same way.
        let argv = launch(&pwsh(), &["--name", "it's mine", "--safe=1"]).unwrap();
        assert_eq!(
            argv.last().unwrap(),
            "& 'C:\\Users\\Home Office\\tools\\my agent.exe' --name 'it''s mine' --safe=1"
        );
        let sh = profile("login-shell", &["/bin/zsh", "-l"], ShellFamily::Posix);
        let argv = launch(&sh, &["--name", "it's mine"]).unwrap();
        assert!(
            argv.last()
                .unwrap()
                .starts_with("'C:\\Users\\Home Office\\tools\\my agent.exe' --name 'it'\\''s mine'; exec"),
            "{argv:?}"
        );
        let cmd = profile("cmd", &["cmd.exe"], ShellFamily::Cmd);
        assert_eq!(
            launch(&cmd, &[]).unwrap(),
            ["cmd.exe", "/k", "@", r"C:\Users\Home Office\tools\my agent.exe"]
        );
        // A safe program with an argument that needs quoting is refused in cmd too.
        let err = super::launch_argv(
            &cmd,
            &{
                let mut agent = own_agent("x");
                agent.modes.insert(SessionMode::Bypass, vec!["a b".into()]);
                Agents::with_own(vec![agent])
            },
            Some(("mine", Program::of_command(r"C:\tools\mine.exe"))),
            None,
            Some(SessionMode::Bypass),
            false,
        )
        .unwrap_err();
        assert_eq!(
            err,
            "Command Prompt can't pass an argument that needs quoting. Use PowerShell."
        );
        // The ids and the program names of the agents are known to the value.
        assert!(agents.is_known("mine"));
    }

    #[test]
    fn foreground_names_come_from_manifests() {
        let chain = |names: &[&str]| names.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let agents = Agents::with_own(vec![own_agent("my-agent-stackade-test")]);
        // `node` is the own command line of each `node` in the chain.
        let agent = |names: &[&str], node: Option<&str>| super::agent_in(&agents, &chain(names), |_| node.map(words));
        assert_eq!(agent(&["pwsh", "grok"], None).as_deref(), Some("grok"));
        // Grok installs an `agent.exe` too: a bare `agent` is nobody's.
        assert_eq!(agent(&["pwsh", "agent"], None), None);
        assert_eq!(agent(&["pwsh", "grok", "agent"], None).as_deref(), Some("grok"));
        assert_eq!(agent(&["pwsh", "cursor-agent"], None).as_deref(), Some("cursor"));
        // An npm package runs as node on a script of its own.
        for (script, id) in [
            (r"C:\u\npm\node_modules\@qwen-code\qwen-code\dist\index.js", "qwen"),
            (
                r"C:\u\npm-cache\_npx\9a\node_modules\opencode-ai\bin\opencode",
                "opencode",
            ),
            (r"C:\u\npm\node_modules\@ampcode\cli\dist\main.js", "amp"),
            (r"C:\u\npm\node_modules\@openai\codex\bin\codex.js", "codex"),
        ] {
            let node = format!("node {script}");
            assert_eq!(agent(&["node"], Some(&node)).as_deref(), Some(id), "{script}");
        }
        // A file beside a package, or of another package, is nobody's.
        for script in [
            r"C:\work\node_modules\.bin\vitest",
            r"C:\work\node_modules\pnpm\bin\pnpm.cjs",
            r"C:\work\claude-code\cli.js",
        ] {
            let node = format!("node {script}");
            assert_eq!(agent(&["node"], Some(&node)), None, "{script}");
        }
        assert_eq!(agent(&["my agent"], None).as_deref(), Some("mine"));
        // The outermost agent wins, adapter or not: the one the shell started. One deeper is its child (a `codex exec`
        // its Bash tool runs), never what the person typed.
        assert_eq!(agent(&["claude", "grok"], None).as_deref(), Some("claude"));
        assert_eq!(agent(&["grok", "claude"], None).as_deref(), Some("grok"));
        assert_eq!(
            agent(&["pwsh", "claude", "pwsh", "codex"], None).as_deref(),
            Some("claude")
        );
        // A node that names no agent is passed over.
        assert_eq!(agent(&["node", "codex"], None).as_deref(), Some("codex"));
        assert_eq!(
            agent(&["node", "codex"], Some(r"node C:\w\node_modules\vite\bin\vite.js")).as_deref(),
            Some("codex")
        );
        // An npm Claude runs as `node` on its script, the outermost agent: the `codex exec` its Bash tool runs is its
        // child, and Claude it stays (also once a `codex …;` typed before it has exited).
        let npm_claude = r"node C:\npm\node_modules\@anthropic-ai\claude-code\cli.js";
        assert_eq!(agent(&["node", "codex"], Some(npm_claude)).as_deref(), Some("claude"));
        assert_eq!(agent(&["node"], Some(npm_claude)).as_deref(), Some("claude"));
        // A native agent in front of a node is the outer one.
        assert_eq!(agent(&["codex", "node"], Some(npm_claude)).as_deref(), Some("codex"));
        // Shipped-only agents don't know the own one.
        assert_eq!(
            super::agent_in(&Agents::shipped(), &chain(&["my agent"]), |_| None),
            None
        );
    }

    /// A node names a harness only by the script it runs: the first word after node's own options. A harness's path
    /// later on the line (another program's argument) or as an option's value (a preload) is not what runs.
    #[test]
    fn a_node_names_its_harness_only_by_the_script_it_runs() {
        let agent = |line: &str| agent_in(&["node".into()], Some(line));
        let codex_js = r"C:\Users\u\AppData\Roaming\npm\node_modules\@openai\codex\bin\codex.js";
        let copilot_js = r"C:\u\npm\node_modules\@github\copilot\x.js";
        // Prettier runs; Codex's script is only the file it checks.
        assert_eq!(
            agent(&format!(
                r"node C:\w\node_modules\prettier\bin\prettier.cjs --check {codex_js}"
            )),
            None
        );
        // `server.js` runs; Copilot's file is only preloaded.
        assert_eq!(agent(&format!("node -r {copilot_js} server.js")), None);
    }

    /// Each option of node's that takes a value takes the next word when written without `=`: a harness's script there
    /// is preloaded or read, never run, for Claude Code's and Qwen Code's script checks and for an npm package's.
    #[test]
    fn a_harness_script_as_a_nodes_option_value_names_nothing() {
        let claude_js = r"C:\u\npm\node_modules\@anthropic-ai\claude-code\cli.js";
        let qwen_js = r"C:\u\npm\node_modules\@qwen-code\qwen-code\cli.js";
        let codex_js = r"C:\u\npm\node_modules\@openai\codex\bin\codex.js";
        let copilot_js = r"C:\u\npm\node_modules\@github\copilot\index.js";
        let shipped = Agents::shipped();
        // The preloads and the common ones by name, from `node --help`; then every one the table holds.
        let named = [
            "-r",
            "--require",
            "--import",
            "--loader",
            "--experimental-loader",
            "-C",
            "--conditions",
            "--env-file",
            "--env-file-if-exists",
            "--input-type",
            "--title",
            "--inspect-port",
            "--debug-port",
            "--watch-path",
            "--disable-warning",
            "--experimental-config-file",
            "--redirect-warnings",
            "--snapshot-blob",
            "--icu-data-dir",
            "--openssl-config",
        ];
        for option in named.iter().chain(NODE_VALUE_OPTIONS) {
            for script in [claude_js, qwen_js] {
                let line = format!("node {option} {script} server.js");
                assert_eq!(agent_of_node_argv(&words(&line)), None, "{line}");
            }
            for script in [codex_js, copilot_js] {
                let line = format!("node {option} {script} server.js");
                assert_eq!(agent_of_node(&shipped, &words(&line)), None, "{line}");
            }
        }
        // The same options written with `=` are one word, and the script after them runs.
        for (option, script, id) in [
            ("--require", claude_js, "claude"),
            ("--import", qwen_js, "qwen"),
            ("-C", codex_js, "codex"),
            ("--loader", copilot_js, "copilot"),
        ] {
            let line = format!("node {option}=x.js {script}");
            assert_eq!(agent_of_node(&shipped, &words(&line)).as_deref(), Some(id), "{line}");
            let line = format!("node {option}={script} server.js");
            assert_eq!(agent_of_node(&shipped, &words(&line)), None, "{line}");
        }
        // A preload or a switch before the script leaves the script what runs, and `--` ends node's options.
        for (line, id) in [
            (format!(r"node -r .\hook.js {claude_js}"), "claude"),
            (format!("node --expose-gc --inspect {qwen_js} --resume x"), "qwen"),
            (format!("node --inspect-port 9229 {copilot_js}"), "copilot"),
            (format!("node -- {codex_js}"), "codex"),
        ] {
            assert_eq!(agent_of_node(&shipped, &words(&line)).as_deref(), Some(id), "{line}");
        }
    }

    /// A node that runs no script file (code on the line, a package.json script, stdin, a syntax check, the test
    /// runner) names no harness, whatever path its words hold.
    #[test]
    fn a_node_that_runs_no_script_names_nothing() {
        let claude_js = r"C:\u\npm\node_modules\@anthropic-ai\claude-code\cli.js";
        let codex_js = r"C:\u\npm\node_modules\@openai\codex\bin\codex.js";
        let shipped = Agents::shipped();
        for option in [
            "-e", "--eval", "-p", "--print", "-pe", "--run", "-c", "--check", "--test",
        ] {
            for script in [claude_js, codex_js] {
                for line in [
                    format!("node {option} {script}"),
                    format!("node {option}={script} {script}"),
                ] {
                    assert_eq!(agent_of_node(&shipped, &words(&line)), None, "{line}");
                }
            }
        }
        // `-` reads the script from stdin.
        assert_eq!(agent_of_node(&shipped, &words(&format!("node - {claude_js}"))), None);
    }

    /// `super::agent_in` with the shipped agents, where `lines` holds the own command line of each process of the chain.
    fn agent_in_lines(chain: &[&str], lines: &[&str]) -> Option<String> {
        let chain: Vec<String> = chain.iter().map(|s| s.to_string()).collect();
        super::agent_in(&Agents::shipped(), &chain, |at| lines.get(at).map(|l| words(l)))
    }

    /// Bun runs an npm harness's script as node does when no node is on PATH: the global shim's or bunx's child is a
    /// `bun` with the script path after it (`docs/research/2026-12-08-bun-deno-launch-shapes.md`).
    #[test]
    fn a_bun_that_runs_a_harness_script_names_it() {
        let codex = r"C:\u\.bun\install\global\node_modules\@openai\codex\bin\codex.js";
        let copilot = r"C:\u\AppData\Local\Temp\bunx-1-@github\copilot@latest\node_modules\@github\copilot\index.js";
        let global = format!("bun \"{codex}\" --full-auto");
        let bunx = format!(r#""C:\l\bun.exe" "{copilot}""#);
        for (chain, lines, id) in [
            (["harness-shim", "bun"], ["harness-shim", global.as_str()], "codex"),
            (["shell", "bun"], ["shell", bunx.as_str()], "copilot"),
        ] {
            assert_eq!(agent_in_lines(&chain, &lines).as_deref(), Some(id), "{lines:?}");
        }
    }

    /// `bun run <file>` and `bun <file>` run the file in bun itself, one process with the script's path in its own words,
    /// after bun's options (`--bun`, `--cwd=dir`; `--cwd dir` before `run` makes `dir` the subcommand word, so
    /// `bun_finds_its_subcommand_as_bun_does`). With node on PATH, or bun's own node stand-in
    /// (`bun-node-<hash>\node.exe`), the child is a `node` with the script after it.
    #[test]
    fn a_bun_that_runs_a_harness_file_in_itself_names_it() {
        let copilot = r"C:\w\node_modules\@github\copilot\index.js";
        for line in [
            format!(r"bun run {copilot} --banner"),
            format!(r"bun {copilot}"),
            format!(r"bun --bun run {copilot}"),
            format!(r"bun run --bun {copilot}"),
            format!(r"bun --cwd=C:\w run -r .\hook.js {copilot}"),
            format!(r#""C:\l\bun.exe" run -- {copilot}"#),
        ] {
            assert_eq!(agent_in_lines(&["bun"], &[&line]).as_deref(), Some("copilot"), "{line}");
        }
        let shim = format!(r#"node "{copilot}" --banner"#);
        assert_eq!(
            agent_in_lines(&["bun", "node"], &["bun run serve", &shim]).as_deref(),
            Some("copilot")
        );
    }

    /// `bunx --bun <package>` runs the package in bunx itself, with no child and no script path: its spec names it, its
    /// version or tag dropped and its scope kept, or the package `-p`/`--package` names when the word after is its bin.
    /// `bun x` is the same.
    #[test]
    fn bunx_names_the_harness_package_it_runs() {
        for (line, id) in [
            ("bunx --bun @openai/codex", "codex"),
            ("bunx --bun @openai/codex@latest --full-auto", "codex"),
            (r#""C:\l\bunx.exe" --bun @github/copilot@1.2.3"#, "copilot"),
            ("bunx --bun opencode-ai@0.9", "opencode"),
            ("bunx --bun -p @github/copilot harness-bin", "copilot"),
            ("bunx --package=@openai/codex harness-bin --model x", "codex"),
            ("bunx --no-install -- @ampcode/cli", "amp"),
        ] {
            assert_eq!(agent_in_lines(&["bunx"], &[line]).as_deref(), Some(id), "{line}");
        }
        for (line, id) in [
            ("bun x --bun @openai/codex@latest", "codex"),
            ("bun --bun x @github/copilot", "copilot"),
            ("bun x -p opencode-ai harness-bin", "opencode"),
        ] {
            assert_eq!(agent_in_lines(&["bun"], &[line]).as_deref(), Some(id), "{line}");
        }
    }

    /// Deno runs an npm harness in its own one process, named by the `npm:` specifier it runs (version, tag and bin
    /// dropped), after deno's options: `deno run`, `deno x`, `dx` (deno x's alias), the bare `deno <specifier>`, and the
    /// `.cmd` shim `deno install -g` writes. With `--node-modules-dir` a script path in `node_modules` names it, as a
    /// node's does. Documented only: deno is not installed on the PC the note was written on.
    #[test]
    fn deno_names_the_harness_package_it_runs() {
        for (chain, line, id) in [
            (&["deno"][..], "deno run -A npm:@openai/codex --full-auto", "codex"),
            (&["deno"], "deno run -A npm:@openai/codex@1.2.0/codex", "codex"),
            (
                &["deno"],
                "deno run --allow-read=. --config deno.json -r npm:@github/copilot@latest",
                "copilot",
            ),
            // `--env-file` takes its file only after `=`: a bare word after it is what runs.
            (&["deno"], "deno run --env-file npm:opencode-ai", "opencode"),
            (&["deno"], "deno -L debug run npm:@ampcode/cli", "amp"),
            (&["deno"], "deno npm:@openai/codex", "codex"),
            (
                &["cmd", "deno"],
                r#""C:\u\.deno\bin\deno.exe" "run" "--allow-all" "--no-config" "npm:@github/copilot@1.0.1" --banner"#,
                "copilot",
            ),
            (&["deno"], "deno x npm:@openai/codex@latest", "codex"),
            (&["deno"], "deno x -A npm:@github/copilot/copilot", "copilot"),
            (&["deno"], "deno x -p @openai/codex harness-bin", "codex"),
            (&["deno"], "deno x --package=npm:opencode-ai harness-bin", "opencode"),
            (&["dx"], "dx npm:@ampcode/cli@2", "amp"),
            (
                &["deno"],
                r"deno run -A --node-modules-dir=auto C:\w\node_modules\@github\copilot\index.js",
                "copilot",
            ),
        ] {
            let lines = vec![line; chain.len()];
            assert_eq!(agent_in_lines(chain, &lines).as_deref(), Some(id), "{line}");
        }
    }

    /// Only the script or package a bun or deno runs names a harness: never a runtime option's value, a word after what
    /// runs, a subcommand's argument, code on the line, or a package that is no harness's.
    #[test]
    fn bun_or_deno_names_nothing_but_the_harness_it_runs() {
        let codex = r"C:\u\npm\node_modules\@openai\codex\bin\codex.js";
        let lines = [
            // An option's value.
            format!(r"bun --preload {codex} server.ts"),
            format!(r"bun run -r {codex} server.ts"),
            format!(r"bun --cwd {codex} run server.ts"),
            "deno run --preload npm:@openai/codex main.ts".into(),
            "deno run -c npm:@openai/codex main.ts".into(),
            "deno run --import-map npm:@openai/codex main.ts".into(),
            "deno x --config npm:@openai/codex npm:vite".into(),
            // A word after what runs.
            format!(r"bun run server.ts {codex}"),
            format!(r"bun run serve {codex}"),
            "bunx --bun vite --config @openai/codex".into(),
            "bunx -p vite @openai/codex".into(),
            "deno run main.ts npm:@openai/codex".into(),
            "deno x npm:vite @openai/codex".into(),
            "dx npm:vite npm:@openai/codex".into(),
            // A subcommand, code on the line, stdin.
            format!(r"bun test {codex}"),
            format!(r"bun -e {codex}"),
            format!(r"bun --print={codex} {codex}"),
            format!(r"bun run - {codex}"),
            "bun install -g @openai/codex".into(),
            "bun add @openai/codex".into(),
            "deno install -g npm:@openai/codex".into(),
            "deno task dev npm:@openai/codex".into(),
            "deno test npm:@openai/codex".into(),
            "deno eval npm:@openai/codex".into(),
            // Another scheme, or a package that is no harness's.
            "deno x jsr:@openai/codex".into(),
            "deno run jsr:@openai/codex".into(),
            "bunx --bun http-server".into(),
            "bunx --bun @antfu/ni@latest".into(),
            "bun x cowsay".into(),
            r"bun run C:\w\node_modules\http-server\bin\http-server".into(),
            "deno run -A npm:cowsay@1.5.0/cowthink".into(),
            "bun run dev".into(),
            "bun build".into(),
            "bunx".into(),
            "deno".into(),
        ];
        for line in &lines {
            let program = program_name(&words(line)[0]);
            assert_eq!(agent_in_lines(&[&program], &[line]), None, "{line}");
        }
    }

    /// The agent a bun or deno line names, with the program read from its first word.
    fn agent_of_line(line: &str) -> Option<String> {
        let program = program_name(&words(line)[0]);
        agent_in_lines(&[&program], &[line])
    }

    /// Bun's `-c`/`--config` and `--inspect`, `--inspect-wait` and `--inspect-brk` never take the next word (`<PATH>?`,
    /// `<STR>?` in bun 1.4.2's `src/runtime/cli/Arguments.rs`, read by `src/clap/streaming.rs` as `OneOptional`), so
    /// the word after them is what runs. A long one takes a value after `=`; the short `-c` takes none, `-c=x` included.
    #[test]
    fn a_buns_option_whose_value_is_optional_takes_no_next_word() {
        let codex = r"C:\w\node_modules\@openai\codex\bin\codex.js";
        let copilot = r"C:\w\node_modules\@github\copilot\index.js";
        for option in ["--inspect", "--inspect-wait", "--inspect-brk", "-c", "--config"] {
            for line in [
                format!("bun {option} server.ts {codex}"),
                format!("bun run {option} server.ts {codex}"),
            ] {
                assert_eq!(agent_of_line(&line), None, "{line}");
            }
            for line in [
                format!("bun {option} {copilot}"),
                format!("bun run {option} {copilot} server.ts"),
            ] {
                assert_eq!(agent_of_line(&line).as_deref(), Some("copilot"), "{line}");
            }
            let given = format!("bun {option}=server.ts {copilot}");
            assert_eq!(agent_of_line(&given).as_deref(), Some("copilot"), "{given}");
        }
    }

    /// Bun's value options that its help hides (`-u`/`--origin`, the Node.js trace options) still take the next word
    /// as their value: bun 1.4.2 declares them so that the value isn't read as what runs.
    #[test]
    fn a_buns_hidden_option_takes_its_value() {
        let codex = r"C:\w\node_modules\@openai\codex\bin\codex.js";
        for option in [
            "-u",
            "--origin",
            "--trace-event-categories",
            "--trace-event-file-pattern",
            "--stack-trace-limit",
        ] {
            for line in [
                format!("bun {option} {codex} server.ts"),
                format!("bun run {option} {codex} server.ts"),
            ] {
                assert_eq!(agent_of_line(&line), None, "{line}");
            }
        }
    }

    /// Bun reads a word of short options (`-br`) letter by letter (`src/clap/streaming.rs`, `chainging`): a letter that
    /// takes a value takes the rest of the word (`-rhook.js`, `-r=hook.js`), or the next word when it is the last
    /// letter; `-c`, whose value is optional, ends the word and takes nothing; `-e` and `-p` run code given on the line.
    #[test]
    fn a_buns_short_options_in_one_word_take_their_values() {
        let codex = r"C:\w\node_modules\@openai\codex\bin\codex.js";
        let copilot = r"C:\w\node_modules\@github\copilot\index.js";
        for line in [
            format!("bun -br {codex} server.ts"),
            format!("bun run -br {codex} server.ts"),
            format!("bun -bu {codex} server.ts"),
            format!("bun -be {copilot}"),
            format!("bun run -bp {copilot}"),
            // `-c` drops the `r` after it, so `server.ts` is what runs.
            format!("bun -cr server.ts {codex}"),
        ] {
            assert_eq!(agent_of_line(&line), None, "{line}");
        }
        for line in [
            format!("bun -rhook.js {copilot}"),
            format!("bun run -br=hook.js {copilot}"),
            format!("bun -bc {copilot}"),
            format!("bun -cr {copilot}"),
        ] {
            assert_eq!(agent_of_line(&line).as_deref(), Some("copilot"), "{line}");
        }
    }

    /// On Windows `deno x` runs the package's bin in a child `deno run … file:///…` whose path, in deno's npm cache, has
    /// no `node_modules` (`cli/tools/x.rs`, `run_js_file`): the parent's `npm:` spec names the harness.
    #[test]
    fn deno_xs_parent_names_the_harness_its_child_runs() {
        let child = "deno run --allow-all file:///C:/u/AppData/Local/deno/npm/registry.npmjs.org/@openai/codex/1.2.0/bin/codex.js --full-auto";
        assert_eq!(
            agent_in_lines(&["deno", "deno"], &["deno x npm:@openai/codex --full-auto", child]).as_deref(),
            Some("codex")
        );
        // The parent names it by itself, not only through the child's path in deno's npm cache.
        assert_eq!(
            agent_in_lines(
                &["deno", "deno"],
                &["deno x npm:@openai/codex --full-auto", "deno run main.ts"]
            )
            .as_deref(),
            Some("codex")
        );
    }

    /// On Linux and macOS `deno x` replaces itself with `deno run <permission and forwarded options> file:///…` (its
    /// `run_js_file` execs), so no process holds the `npm:` spec. The bin's path in deno's npm cache
    /// (`<DENO_DIR>/npm/<registry host>/[@scope/]<name>/<version>/…`, `deno_cache_dir`'s `npm.rs`) names the package,
    /// from a `file:///` URL or a plain path, either separator.
    #[test]
    fn a_deno_that_runs_a_file_in_its_npm_cache_names_its_package() {
        for (line, id) in [
            (
                "/home/u/.deno/bin/deno run --allow-all --config=/home/u/w/deno.json file:///home/u/.cache/deno/npm/registry.npmjs.org/@openai/codex/0.80.0/bin/codex.js --full-auto",
                "codex",
            ),
            (
                "/Users/u/.deno/bin/deno run -A file:///Users/u/Library/Caches/deno/npm/registry.npmjs.org/opencode-ai/1.0.3_1/bin/opencode",
                "opencode",
            ),
            (
                "deno run -A /srv/deno-dir/npm/registry.npmjs.org/@github/copilot/1.0.1/index.js",
                "copilot",
            ),
            (
                r"deno run -A file:///C:/Users/u/AppData/Local/deno/npm/registry.npmjs.org/@ampcode/cli/2.0.0/dist/main.js",
                "amp",
            ),
            (
                r"deno run -A C:\Users\u\AppData\Local\deno\npm\registry.npmjs.org\@openai\codex\0.80.0\bin\codex.js",
                "codex",
            ),
            (
                r"deno run -A C:\Users\u\AppData\Local\deno\npm\localhost_4873\@openai\codex\0.80.0\bin\codex.js",
                "codex",
            ),
        ] {
            assert_eq!(agent_of_line(line).as_deref(), Some(id), "{line}");
        }
        for line in [
            // A look-alike package, scoped or not.
            "deno run -A file:///home/u/.cache/deno/npm/registry.npmjs.org/@openai/codex-sdk/0.80.0/dist/index.js",
            "deno run -A file:///home/u/.cache/deno/npm/registry.npmjs.org/codex/0.80.0/bin/codex.js",
            "deno run -A file:///home/u/.cache/deno/npm/registry.npmjs.org/@openai-x/codex/0.80.0/bin/codex.js",
            // No version folder, or nothing in it.
            "deno run -A file:///home/u/.cache/deno/npm/registry.npmjs.org/@openai/codex/bin/codex.js",
            "deno run -A file:///home/u/.cache/deno/npm/registry.npmjs.org/@openai/codex/0.80.0",
            // A folder that isn't deno's npm cache.
            "deno run -A /home/u/pnpm/registry.npmjs.org/@openai/codex/0.80.0/bin/codex.js",
            "deno run -A /home/u/w/@openai/codex/0.80.0/bin/codex.js",
            // The cache path as an option's value or a later word.
            "deno run --preload /home/u/.cache/deno/npm/registry.npmjs.org/@openai/codex/0.80.0/bin/codex.js main.ts",
            "deno run main.ts file:///home/u/.cache/deno/npm/registry.npmjs.org/@openai/codex/0.80.0/bin/codex.js",
            // Another subcommand's argument.
            "deno task dev /home/u/.cache/deno/npm/registry.npmjs.org/@openai/codex/0.80.0/bin/codex.js",
        ] {
            assert_eq!(agent_of_line(line), None, "{line}");
        }
    }

    /// Deno's path rules (`node_modules`, its npm cache) read only a file on this PC: a plain path or a `file:` URL.
    /// A remote module's URL names nothing, whatever folders it holds. A `file:` URL's `%XX` are decoded before its
    /// folders are read, as deno's URL parser does, so `%2e%2e` is `..`; a plain path's `%` is a `%`, so its folders
    /// named `%2e%2e` are folders.
    #[test]
    fn deno_names_a_harness_only_from_a_local_file() {
        for line in [
            "deno run https://example.test/npm/r/@openai/codex/1.0/main.ts",
            "deno run -A https://example.test/w/node_modules/@openai/codex/bin/codex.js",
            "deno run -A http://localhost:8000/node_modules/@anthropic-ai/claude-code/cli.js",
            "deno run -A file:///w/npm/r/@openai/codex/1.0/%2e%2e/%2e%2e/%2e%2e/%2e%2e/%2e%2e/main.js",
            "deno run -A file:///w/node_modules/@openai/codex/%2e%2e/%2e%2e/%2e%2e/main.js",
            "deno run -A file:///w/node_modules/@openai/codex/%2E%2E/%2E%2E/main.js",
        ] {
            assert_eq!(agent_of_line(line), None, "{line}");
        }
        for (line, id) in [
            (
                "deno run -A FILE:///home/u/.cache/deno/npm/registry.npmjs.org/@openai/codex/0.80.0/bin/codex.js",
                "codex",
            ),
            ("deno run -A file:///w/node_modules/@openai/codex/bin/codex.js", "codex"),
            (r"deno run -A C:\w\node_modules\@openai\codex\bin\codex.js", "codex"),
            (
                "deno run -A file:///home/jos%C3%A9/.cache/deno/npm/registry.npmjs.org/@openai/codex/0.80.0/bin/codex.js",
                "codex",
            ),
            (
                "deno run -A file:///C:/Users/Home%20Office/AppData/Local/deno/npm/registry.npmjs.org/@openai/codex/0.80.0/bin/codex.js",
                "codex",
            ),
            (
                "deno run -A file:///w/node_modules/%40openai/codex/bin/codex.js",
                "codex",
            ),
            (
                "deno run -A /w/node_modules/@openai/codex/%2e%2e/%2e%2e/%2e%2e/main.js",
                "codex",
            ),
            (
                r"deno run -A C:\proj\100%\node_modules\@github\copilot\index.js",
                "copilot",
            ),
        ] {
            assert_eq!(agent_of_line(line).as_deref(), Some(id), "{line}");
        }
    }

    /// Deno's npm cache under a `node_modules` (`DENO_DIR=/w/node_modules/.cache/deno`) names the cached package: the
    /// folder after that `node_modules` starts with `.` or `_`, so no npm package's can be it. Any other `node_modules`
    /// folder is a package's, and names the file, cache-shaped folders inside it (a package's fixtures) included.
    #[test]
    fn deno_names_the_cached_package_only_where_no_node_modules_package_holds_the_file() {
        for line in [
            "deno run -A file:///w/node_modules/.cache/deno/npm/registry.npmjs.org/@openai/codex/0.80.0/bin/codex.js",
            r"deno run -A C:\w\node_modules\.cache\deno\npm\registry.npmjs.org\@openai\codex\0.80.0\bin\codex.js",
            "deno run -A /w/node_modules/_cache/deno/npm/registry.npmjs.org/@openai/codex/0.80.0/bin/codex.js",
            "deno run -A /c/npm/registry.npmjs.org/vite/1.0.0/node_modules/@openai/codex/bin/codex.js",
        ] {
            assert_eq!(agent_of_line(line).as_deref(), Some("codex"), "{line}");
        }
        for line in [
            "deno run -A /x/npm/h/@openai/codex/1.0/proj/node_modules/vite/bin/vite.js",
            "deno run -A /w/node_modules/vite/fixtures/npm/h/@openai/codex/1.0/x.js",
            "deno run -A /w/node_modules/@vitejs/plugin/fixtures/npm/h/@openai/codex/1.0/x.js",
        ] {
            assert_eq!(agent_of_line(line), None, "{line}");
        }
    }

    /// `bunx` and `bun x` read each option word whole (bun 1.4.2's `src/runtime/cli/bunx_command.rs`): only `-p`,
    /// `--package`, `-p=<package>` and `--package=<package>` give the package, and any other word that starts with `-`
    /// (`-p@openai/codex`) is a flag bunx ignores.
    #[test]
    fn bunx_reads_its_option_words_whole() {
        for line in ["bunx -p@openai/codex harness-bin", "bun x -p@openai/codex harness-bin"] {
            assert_eq!(agent_of_line(line), None, "{line}");
        }
        for line in [
            "bunx -pvite @openai/codex",
            "bun x -pvite @openai/codex",
            "bunx -p=@openai/codex harness-bin",
        ] {
            assert_eq!(agent_of_line(line).as_deref(), Some("codex"), "{line}");
        }
    }

    /// `bunx` takes `-` and `--` as flags it ignores, as it does any word that starts with `-` but `-p` and `--package`
    /// (bun 1.4.2's `src/runtime/cli/bunx_command.rs`, `parse`): neither ends its options or reads stdin, so the word after
    /// is still the package, or `-p`'s value.
    #[test]
    fn bunx_ignores_a_bare_dash_and_a_double_dash() {
        for line in [
            "bunx - @openai/codex",
            "bunx -- -p @openai/codex harness-bin",
            "bunx -- @openai/codex",
            "bun x - @openai/codex",
            "bun x -- -p @openai/codex harness-bin",
        ] {
            assert_eq!(agent_of_line(line).as_deref(), Some("codex"), "{line}");
        }
        // `--` doesn't make `-p`'s value the package spec: the word after it is still the bin.
        assert_eq!(agent_of_line("bunx -- -p vite @openai/codex"), None);
    }

    /// Bun finds its subcommand as bun 1.4.2's `which` (`src/runtime/cli/mod.rs`) does: the first word that doesn't start with
    /// `-`, no option's value skipped. `run` and `x` are bun's own only there, so a `run` or an `x` after an option's
    /// value is the file `bun <file>` runs, and any other subcommand there (`test`) runs none, whatever comes after.
    #[test]
    fn bun_finds_its_subcommand_as_bun_does() {
        let codex = r"C:\w\node_modules\@openai\codex\bin\codex.js";
        for line in [
            // `C:\w` is the subcommand word, so `run` and `x` are the files bun runs.
            format!(r"bun --cwd C:\w run {codex}"),
            r"bun --cwd C:\w x @openai/codex".to_string(),
            // `x` is the subcommand word, so `--package=vite` gives bunx its package.
            "bun --package=vite x @openai/codex".to_string(),
            // `test` is the subcommand word; `--cwd` takes it in the line's options all the same.
            format!(r"bun --cwd test {codex}"),
            format!(r"bun --cwd install run {codex}"),
            // bunx reads the same words, `--cwd` a flag it ignores: the first `x` is its subcommand and the second its
            // package.
            "bun --cwd x x @openai/codex".to_string(),
        ] {
            assert_eq!(agent_of_line(&line), None, "{line}");
        }
        for line in [
            // `-r` takes no `x` from `which`, which skips no option's value.
            "bun -r x @openai/codex".to_string(),
            // `run` is the subcommand word; `--cwd` takes it, so the file after is what runs.
            format!(r"bun --cwd run {codex}"),
            format!(r"bun --cwd run run {codex}"),
        ] {
            assert_eq!(agent_of_line(&line).as_deref(), Some("codex"), "{line}");
        }
    }

    /// Deno finds its subcommand as `resolve_subcommand` (denoland/deno's `libs/cli_parser/src/parse.rs` at `d196f635`)
    /// does: past its global options alone (`--env-file`, `--help`/`-h`, `--version`/`-V`, `--log-level`/`-L`,
    /// `--quiet`/`-q`), each of which but `-V` and `-q` skips the next word when written without `=`. Any other option, or
    /// `--`, leaves the line to `deno run`, which runs its first word that is no option, `run` or `x` included.
    #[test]
    fn deno_finds_its_subcommand_as_deno_does() {
        for line in [
            // `-A` is no global option, so this is `deno run` running a file named `run`.
            "deno -A run npm:@openai/codex",
            "deno --allow-all run npm:@openai/codex",
            "deno -A x npm:@openai/codex",
            // `--env-file` skips `run` in finding the subcommand and takes nothing in `deno run`, so `run` runs.
            "deno --env-file run npm:@openai/codex",
            "deno --env-file .env run npm:@openai/codex",
            // `--` ends the search: `deno run` runs `run`.
            "deno -- run npm:@openai/codex",
            "deno -q -- x npm:@openai/codex",
            // `--env-file` skips the harness's spec, so `task` is the subcommand.
            "deno --env-file npm:@openai/codex task",
            "deno -h npm:@openai/codex task",
            // The search reads `-qL` as `-q` alone, so `debug` ends it; `deno run`'s `-L` takes `debug` and `run` runs.
            "deno -qL debug run npm:@openai/codex",
        ] {
            assert_eq!(agent_of_line(line), None, "{line}");
        }
        for line in [
            "deno -q run npm:@openai/codex",
            "deno --quiet x npm:@openai/codex",
            "deno --log-level=debug run npm:@openai/codex",
            "deno --env-file=.env run npm:@openai/codex",
            "deno -L debug x npm:@openai/codex",
            // `-c` is no global option, so `deno run` reads the line and `-c` takes `task`.
            "deno -c task npm:@openai/codex",
        ] {
            assert_eq!(agent_of_line(line).as_deref(), Some("codex"), "{line}");
        }
    }

    /// Deno reads a word of short options (`-Ac`) letter by letter (`parse_short_flag` in deno's
    /// `libs/cli_parser/src/parse.rs` at `d196f635`): `-c` and `-L` take the rest of the word, or the next word when last;
    /// a letter whose value is optional (`-r`, `-R`, `-P`) takes the rest of the word only when the letter after it is no
    /// option of deno's, and never the next word. `deno x`'s `-p` is the same as `-c`.
    #[test]
    fn denos_short_options_in_one_word_take_their_values() {
        for line in [
            "deno run -Ac npm:@openai/codex main.ts",
            "deno run -Rc npm:@openai/codex main.ts",
            "deno run -rc npm:@openai/codex main.ts",
            "deno run -qL npm:@openai/codex main.ts",
            "deno -Ac npm:@openai/codex main.ts",
            "deno x -Ac npm:@openai/codex npm:vite",
            "dx -Ac npm:@openai/codex npm:vite",
            "deno x -yp vite @openai/codex",
            // `y` is no option of `deno run`'s, so `-r` takes `yc` as its value and `deno.json` is what runs.
            "deno run -ryc deno.json npm:@openai/codex",
        ] {
            assert_eq!(agent_of_line(line), None, "{line}");
        }
        for (line, id) in [
            ("deno run -Ac deno.json npm:@openai/codex", "codex"),
            ("deno run -Acdeno.json npm:@openai/codex", "codex"),
            ("deno run -Ac=deno.json npm:@openai/codex", "codex"),
            // `x` is no option of deno's, so `-r` takes `xc` as its value.
            ("deno run -rxc npm:@openai/codex", "codex"),
            ("deno run -Ar npm:@openai/codex", "codex"),
            ("deno x -Ac deno.json npm:@github/copilot", "copilot"),
            ("deno x -yp @openai/codex harness-bin", "codex"),
            ("deno x -Ap=@openai/codex harness-bin", "codex"),
        ] {
            assert_eq!(agent_of_line(line).as_deref(), Some(id), "{line}");
        }
    }

    /// Deno's long options take their value as deno's own definitions say (`libs/cli_parser/src/defs.rs` at
    /// `d196f635`, read by `parse_long_flag`): one whose value is required takes the next word, aliases included; one
    /// whose value must follow `=` (`--v8-flags`, `--watch-exclude`) takes none; `--lock`, whose value is optional,
    /// takes the next word unless it starts with `-`.
    #[test]
    fn denos_long_options_take_their_values_as_deno_does() {
        for option in [
            "--lock",
            "--inspect-publish-uid",
            "--cpu-prof-dir",
            "--cpu-prof-name",
            "--cpu-prof-interval",
            "--minimum-dependency-age",
            "--importmap",
            "--linker",
            "--node-modules-linker",
            "--conditions",
        ] {
            let line = format!("deno run {option} npm:@openai/codex main.ts");
            assert_eq!(agent_of_line(&line), None, "{line}");
        }
        for (line, id) in [
            ("deno run --v8-flags main.ts npm:@openai/codex", None),
            ("deno run --v8-flags npm:@openai/codex", Some("codex")),
            ("deno run --watch-exclude npm:@openai/codex", Some("codex")),
            ("deno run --lock deno.lock npm:@openai/codex", Some("codex")),
            ("deno run --lock -A npm:@openai/codex", Some("codex")),
            // `-c` is no value of `--lock`'s: it takes `npm:@openai/codex` itself.
            ("deno run --lock -c npm:@openai/codex main.ts", None),
            ("deno run --cpu-prof-interval 100 npm:@openai/codex", Some("codex")),
            ("deno x --lock deno.lock npm:@openai/codex", Some("codex")),
            ("deno x --install-alias npm:@openai/codex", None),
        ] {
            assert_eq!(agent_of_line(line).as_deref(), id, "{line}");
        }
    }

    /// Node takes `_` for `-` inside an option's name (`--input_type module`), so an option spelt with `_` takes its
    /// value as the `-` spelling does.
    #[test]
    fn a_nodes_option_spelt_with_underscores_takes_its_value() {
        let shipped = Agents::shipped();
        let agent = |line: &str| agent_of_node(&shipped, &words(line));
        // `server.js` runs; Copilot's file is only the loader.
        assert_eq!(
            agent(r"node --experimental_loader C:\u\npm\node_modules\@github\copilot\x.js server.js"),
            None
        );
        // Claude Code runs; `.env` is only the env file.
        assert_eq!(
            agent(r"node --env_file .env C:\u\npm\node_modules\@anthropic-ai\claude-code\cli.js").as_deref(),
            Some("claude")
        );
        assert_eq!(
            agent(r"node --env_file=.env C:\u\npm\node_modules\@anthropic-ai\claude-code\cli.js").as_deref(),
            Some("claude")
        );
    }

    #[test]
    fn adapters_launch_exactly_as_before() {
        let sh = profile("login-shell", &["/bin/zsh", "-l"], ShellFamily::Posix);
        let line = |profile: &Profile, agent: &str, mode| launch_argv(profile, Some(agent), Some("hi"), mode).unwrap();
        assert_eq!(
            line(&pwsh(), "claude", Some(SessionMode::Plan)).last().unwrap(),
            "& claude --permission-mode plan 'hi'"
        );
        assert_eq!(
            line(&pwsh(), "codex", Some(SessionMode::AutoEdit)).last().unwrap(),
            "& codex --sandbox workspace-write --ask-for-approval on-request 'hi'"
        );
        assert_eq!(line(&pwsh(), "antigravity", None).last().unwrap(), "& agy -i 'hi'");
        assert_eq!(
            line(&sh, "claude", None).last().unwrap(),
            "claude 'hi'; exec \"$SHELL\" -l"
        );
    }

    fn field(text: &str) -> PresetArg {
        PresetArg::Field(text.into())
    }

    fn literal(text: &str) -> PresetArg {
        PresetArg::Literal(text.into())
    }

    /// The text a PowerShell single-quoted string holds, or None if `quoted` is not exactly one such string.
    fn powershell_unquote(quoted: &str) -> Option<String> {
        let inner = quoted.strip_prefix('\'')?.strip_suffix('\'')?;
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
                // A quote inside must be doubled.
                if chars.next() != Some(c) {
                    return None;
                }
            }
            out.push(c);
        }
        Some(out)
    }

    /// The text a POSIX single-quoted word holds, or None if `quoted` is not exactly one such word.
    fn posix_unquote(quoted: &str) -> Option<String> {
        let mut rest = quoted;
        let mut out = String::new();
        loop {
            let body = rest.strip_prefix('\'')?;
            let end = body.find('\'')?;
            out.push_str(&body[..end]);
            rest = &body[end + 1..];
            if rest.is_empty() {
                return Some(out);
            }
            // The only thing between two quoted runs is an escaped quote.
            rest = rest.strip_prefix("\\'")?;
            out.push('\'');
        }
    }

    #[test]
    fn a_preset_line_quotes_per_shell() {
        let args = [literal("run"), field("my dir")];
        assert_eq!(
            preset_line(ShellFamily::PowerShell, "cargo", &args).unwrap(),
            "& cargo run 'my dir'"
        );
        assert_eq!(
            preset_line(ShellFamily::Posix, "cargo", &args).unwrap(),
            "cargo run 'my dir'"
        );
        assert_eq!(
            preset_line(ShellFamily::Wsl, "cargo", &args).unwrap(),
            "cargo run 'my dir'"
        );
        assert_eq!(
            preset_line(ShellFamily::Cmd, "npx", &[literal("vite"), field("web:3000")]).unwrap(),
            "npx vite web:3000"
        );
        assert_eq!(
            preset_line(ShellFamily::PowerShell, "npx", &[literal("vite")]).unwrap(),
            "& npx vite"
        );
    }

    #[test]
    fn cmd_refuses_what_needs_quoting() {
        let refused = "Command Prompt can't pass an argument that needs quoting. Use PowerShell.";
        assert_eq!(
            preset_line(ShellFamily::Cmd, "kubectl", &[field("my dir")]).unwrap_err(),
            refused
        );
        // A leading dash from a field would be read as a flag of the tool.
        assert_eq!(
            preset_line(ShellFamily::Cmd, "kubectl", &[field("-v")]).unwrap_err(),
            refused
        );
        // The preset's own flags are fine.
        assert_eq!(
            preset_line(ShellFamily::Cmd, "kubectl", &[literal("-v"), field("pod/x")]).unwrap(),
            "kubectl -v pod/x"
        );
        assert!(preset_line(ShellFamily::Cmd, "npx", &[field("")]).is_err());
    }

    #[test]
    fn a_field_value_cannot_break_out_of_its_argument() {
        let values = [
            "x'; calc; '",
            "$(calc)",
            "`calc`",
            "a b",
            "a\"b",
            "x & calc",
            "x | calc",
            "%PATH%",
            "x^y",
            "(a)",
            "<a>",
            "!a!",
            "a\\b",
            "\u{2019}; calc; \u{2018}",
            "a;b",
            "x\ty",
        ];
        for value in values {
            let ps = preset_line(ShellFamily::PowerShell, "tool", &[literal("go"), field(value)]).unwrap();
            let arg = ps.strip_prefix("& tool go ").unwrap();
            // A plain word (letters, digits and `._:/\=-`) is one argument as it is; anything else is one quoted string.
            let bare = is_plain_word(value) && arg == value;
            assert!(
                bare || powershell_unquote(arg).as_deref() == Some(value),
                "powershell {value:?}"
            );
            for family in [ShellFamily::Posix, ShellFamily::Wsl] {
                let sh = preset_line(family, "tool", &[literal("go"), field(value)]).unwrap();
                let arg = sh.strip_prefix("tool go ").unwrap();
                assert_eq!(posix_unquote(arg).as_deref(), Some(value), "posix {value:?}");
            }
            assert_eq!(
                preset_line(ShellFamily::Cmd, "tool", &[literal("go"), field(value)]).unwrap_err(),
                "Command Prompt can't pass an argument that needs quoting. Use PowerShell.",
                "cmd {value:?}"
            );
        }
        // A plain value goes in as it is, and the program is never quoted from a field.
        assert_eq!(
            preset_line(ShellFamily::Posix, "tool", &[field("web-1")]).unwrap(),
            "tool web-1"
        );
    }

    #[test]
    fn a_run_line_goes_after_the_shell_the_way_an_agent_does() {
        let line = |p: &Profile| line_argv(p, "tool go".into());
        let pwsh = profile("pwsh", &["pwsh.exe", "-NoLogo"], ShellFamily::PowerShell);
        assert_eq!(line(&pwsh), ["pwsh.exe", "-NoLogo", "-NoExit", "-Command", "tool go"]);
        let cmd = profile("cmd", &["cmd.exe"], ShellFamily::Cmd);
        assert_eq!(line(&cmd), ["cmd.exe", "/k", "tool go"]);
        // Only a harness's line is split into words (`harness_argv`): any other goes as it was written.
        assert_eq!(
            line_argv(&cmd, r#"tool x="a b""#.into()),
            ["cmd.exe", "/k", r#"tool x="a b""#]
        );
        let sh = profile("bash", &["bash", "-l"], ShellFamily::Posix);
        assert_eq!(line(&sh), ["bash", "-l", "-c", "tool go; exec \"$SHELL\" -l"]);
        // Only a harness's line outlives Ctrl+C (`harness_argv`, #648).
        let git_bash = profile("git-bash", &["C:/Git/bin/bash.exe"], ShellFamily::Posix);
        assert_eq!(
            line(&git_bash),
            ["C:/Git/bin/bash.exe", "-c", "tool go; exec 'C:/Git/bin/bash.exe' -l"]
        );
        let wsl = profile("wsl", &["wsl.exe"], ShellFamily::Wsl);
        assert_eq!(
            line(&wsl),
            ["wsl.exe", "--exec", "bash", "-lc", "tool go; exec bash -l"]
        );
    }

    #[test]
    fn no_launch_line_holds_a_control_byte() {
        // A program that prints its shell's command line (a process listing) must not print a working end mark: each
        // shell builds the escape at run time.
        for (id, command, family) in [
            ("pwsh", "pwsh.exe", ShellFamily::PowerShell),
            ("powershell", "powershell.exe", ShellFamily::PowerShell),
            ("cmd", "cmd.exe", ShellFamily::Cmd),
            ("bash", "bash", ShellFamily::Posix),
            ("git-bash", "C:/Git/bin/bash.exe", ShellFamily::Posix),
            ("wsl", "wsl.exe", ShellFamily::Wsl),
        ] {
            let argv = line_argv_with_end(&profile(id, &[command], family), "tool go".into(), "0f3a");
            for word in &argv {
                assert!(!word.chars().any(|c| c < ' '), "{id}: {word:?}");
            }
            assert!(
                argv.last().unwrap().contains("633;P;StackadeEnd=0f3a"),
                "{id}: {argv:?}"
            );
        }
    }

    #[test]
    fn a_launch_line_writes_its_end_mark_once_the_harness_returns() {
        let line = |p: &Profile| line_argv_with_end(p, "tool go".into(), "0f3a");
        // PowerShell (7 and Windows PowerShell 5 alike): in a `finally`, so a Ctrl+C that stops the line writes it too.
        // `[char]27`, since Windows PowerShell 5 has no `e escape.
        let ps_line = "try { tool go } finally { [Console]::Write([char]27 + ']633;P;StackadeEnd=0f3a' + [char]7) }";
        let pwsh = profile("pwsh", &["pwsh.exe", "-NoLogo"], ShellFamily::PowerShell);
        assert_eq!(line(&pwsh), ["pwsh.exe", "-NoLogo", "-NoExit", "-Command", ps_line]);
        let ps5 = profile("powershell", &["powershell.exe"], ShellFamily::PowerShell);
        assert_eq!(line(&ps5), ["powershell.exe", "-NoExit", "-Command", ps_line]);
        // cmd: the harness in a cmd of its own, then, after `&`, which runs whatever the harness's exit code, a second
        // cmd that draws the mark as its prompt and ends.
        let cmd = profile("cmd", &["cmd.exe", "/d"], ShellFamily::Cmd);
        assert_eq!(
            line(&cmd),
            [
                "cmd.exe",
                "/d",
                "/k",
                concat!(
                    r"%SystemRoot%\System32\cmd.exe /d /c tool go & ",
                    r"%SystemRoot%\System32\cmd.exe /d /k prompt $E]633;P;StackadeEnd=0f3a$E\$E[A<nul"
                )
            ]
        );
        // POSIX shells and WSL: before the shell replaces itself.
        let printf = r"printf '\033]633;P;StackadeEnd=0f3a\007'";
        let sh = profile("bash", &["bash", "-l"], ShellFamily::Posix);
        assert_eq!(
            line(&sh),
            [
                "bash",
                "-l",
                "-c",
                &format!("trap : INT; tool go; {printf}; exec \"$SHELL\" -l")
            ]
        );
        let git_bash = profile("git-bash", &["C:/Git/bin/bash.exe", "-l"], ShellFamily::Posix);
        assert_eq!(
            line(&git_bash),
            [
                "C:/Git/bin/bash.exe",
                "-l",
                "-c",
                // #648: the shell outlives a harness that Ctrl+C stops.
                &format!("trap : INT; tool go; {printf}; exec 'C:/Git/bin/bash.exe' -l")
            ]
        );
        let wsl = profile("wsl", &["wsl.exe", "-d", "Ubuntu"], ShellFamily::Wsl);
        assert_eq!(
            line(&wsl),
            [
                "wsl.exe",
                "-d",
                "Ubuntu",
                "--exec",
                "bash",
                "-lc",
                &format!("trap : INT; tool go; {printf}; exec bash -l")
            ]
        );
    }

    #[test]
    fn every_bash_outlives_a_harness_ctrl_c_stops_and_no_other_shells_line_changes() {
        let line = |id: &str, exe: &str, family| harness_argv(&profile(id, &[exe], family), "tool go".into()).pop();
        // A bash the person added keeps the family of the profile it was copied from, under an id of its own (#767).
        for exe in ["C:/msys64/usr/bin/bash.exe", r"D:\Git\bin\Bash.EXE", "/bin/bash"] {
            let ran = line("custom-1", exe, ShellFamily::Posix);
            assert_eq!(ran.as_deref(), Some("trap : INT; tool go; exec \"$SHELL\" -l"), "{exe}");
        }
        // WSL's line runs in bash, whatever the distro's own shell.
        let ran = line("wsl-ubuntu", "wsl.exe", ShellFamily::Wsl);
        assert_eq!(ran.as_deref(), Some("trap : INT; tool go; exec bash -l"));
        // So does the line of a Git Bash copy whose command is now WSL's: the copy keeps its family.
        for exe in ["wsl.exe", r"C:\Windows\System32\WSL.EXE", "wsl"] {
            let copy = profile("custom-1", &[exe, "-d", "Ubuntu"], ShellFamily::Posix);
            assert_eq!(outliving_ctrl_c(&copy, "tool go"), "trap : INT; tool go", "{exe}");
        }
        for exe in ["/bin/zsh", "/usr/bin/fish", "C:/msys64/usr/bin/sh.exe", "/bin/dash"] {
            let ran = line("custom-1", exe, ShellFamily::Posix);
            assert_eq!(ran.as_deref(), Some("tool go; exec \"$SHELL\" -l"), "{exe}");
        }
        for (exe, family) in [("pwsh.exe", ShellFamily::PowerShell), ("cmd.exe", ShellFamily::Cmd)] {
            let ran = harness_argv(&profile("custom-1", &[exe], family), "tool go".into()).join(" ");
            assert!(!ran.contains("trap"), "{ran}");
        }
    }

    #[test]
    fn review_commands_per_cli() {
        assert_eq!(review_command(Some("claude")), Some("/code-review"));
        assert_eq!(review_command(Some("codex")), Some("/review"));
        // Copilot CLI (#359) and Qwen Code (#360) are recognised harnesses: no review command of their own.
        assert_eq!(review_command(Some("copilot")), None);
        assert_eq!(review_command(Some("qwen")), None);
        assert_eq!(review_command(Some("antigravity")), None);
        assert_eq!(review_command(Some("crush")), None);
        assert_eq!(review_command(None), None);
    }

    #[test]
    fn review_request_names_the_base() {
        assert_eq!(
            review_request(Some("main")),
            "Review the changes in this checkout against main, file by file, and list each problem with its file and line."
        );
        assert_eq!(
            review_request(None),
            "Review the uncommitted changes in this checkout, file by file, and list each problem with its file and line."
        );
    }

    #[test]
    fn comments_delivery_per_cli() {
        for agent in ["claude", "codex", "antigravity"] {
            assert_eq!(comments_delivery(Some(agent)), CommentsDelivery::Paste, "{agent}");
        }
        // Copilot CLI (#359) and Qwen Code (#360) are recognised harnesses: they get a file, as any other program does.
        assert_eq!(comments_delivery(Some("copilot")), CommentsDelivery::File);
        assert_eq!(comments_delivery(Some("qwen")), CommentsDelivery::File);
        assert_eq!(comments_delivery(Some("crush")), CommentsDelivery::File);
        assert_eq!(comments_delivery(None), CommentsDelivery::File);
        assert_eq!(PASTE_MAX, 16_000);
    }

    /// `review_command` repeats the frontend's `REVIEW_COMMANDS` table, pair for pair.
    #[test]
    fn review_commands_match_the_frontend_table() {
        let file = format!("{}/../../src/features/changes/review.ts", env!("CARGO_MANIFEST_DIR"));
        let source = std::fs::read_to_string(file).unwrap().replace('\r', "");
        let start = source.find("REVIEW_COMMANDS: Record<string, string> = {").unwrap();
        let body = &source[start..];
        let body = &body[body.find('{').unwrap() + 1..];
        let body = &body[..body.find('}').unwrap()];
        let pairs: Vec<(String, String)> = body
            .lines()
            .filter_map(|line| {
                let (agent, command) = line.trim().trim_end_matches(',').split_once(':')?;
                Some((agent.trim().to_string(), command.trim().trim_matches('"').to_string()))
            })
            .collect();
        assert_eq!(pairs.len(), 2, "{pairs:?}");
        for (agent, command) in &pairs {
            assert_eq!(review_command(Some(agent)), Some(command.as_str()), "{agent}");
        }
        // And Rust has no row the table lacks.
        for agent in ["claude", "codex", "copilot", "qwen", "antigravity", "crush"] {
            let table = pairs.iter().find(|(a, _)| a == agent).map(|(_, c)| c.as_str());
            assert_eq!(review_command(Some(agent)), table, "{agent}");
        }
    }

    /// `run_wsl` against a stand-in for `wsl.exe`: a copy of Windows PowerShell named `wsl-stackade-test.exe`, run by its
    /// full path. A real `wsl.exe` is never run.
    #[cfg(windows)]
    mod wsl_stand_in {
        use std::path::{Path, PathBuf};
        use std::time::{Duration, Instant};

        /// Long enough for a cold PowerShell to start and write its PID on a loaded CI runner (as `agents`' tree tests).
        const COLD_START: Duration = Duration::from_secs(20);

        /// A copy of Windows PowerShell in `dir`, named so it is never taken for `wsl.exe`.
        fn stand_in(dir: &Path) -> PathBuf {
            let root = std::env::var_os("SystemRoot").expect("SystemRoot is set");
            let powershell = Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
            let copy = dir.join("wsl-stackade-test.exe");
            std::fs::copy(powershell, &copy).expect("copy Windows PowerShell");
            copy
        }

        /// Whether the stand-in still runs as `pid`: the PID and the stand-in's own image name both match, so a PID the
        /// system reused for another program doesn't count.
        fn stand_in_alive(pid: u32) -> bool {
            let out = std::process::Command::new("tasklist")
                .args([
                    "/FI",
                    &format!("PID eq {pid}"),
                    "/FI",
                    "IMAGENAME eq wsl-stackade-test.exe",
                    "/NH",
                    "/FO",
                    "CSV",
                ])
                .output()
                .expect("tasklist runs");
            String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
        }

        /// Whether the stand-in left the process list within 5 s. Ending a process returns before its PID is gone from
        /// the list.
        fn gone_soon(pid: u32) -> bool {
            let started = Instant::now();
            while stand_in_alive(pid) {
                if started.elapsed() > Duration::from_secs(5) {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            true
        }

        /// A `run_wsl` call that runs out of time ends the `wsl.exe` it started, so a hung WSL doesn't pile up one
        /// `wsl.exe` per bar refresh (#507).
        #[test]
        fn a_wsl_call_that_times_out_ends_the_program_it_started() {
            let dir = tempfile::tempdir().unwrap();
            let program = stand_in(dir.path());
            let pid_file = dir.path().join("pid.txt");
            // It sleeps 30 s, past the 20 s timeout and the 5 s look after it, so only the call can have ended it in
            // time; a failed run's stand-in ends itself soon after. Nothing is ended by PID here: a reused PID could be
            // another program's.
            let script = format!(
                "$PID | Set-Content -LiteralPath '{}'; Start-Sleep 30",
                pid_file.display()
            );
            let out = super::super::run_wsl_from(
                &program,
                &["-NoProfile", "-NonInteractive", "-Command", &script],
                COLD_START,
            );
            let pid: u32 = std::fs::read_to_string(&pid_file)
                .expect("the stand-in wrote its PID before the timeout")
                .trim()
                .parse()
                .expect("a PID");
            assert!(gone_soon(pid), "the stand-in {pid} outlived the timeout");
            assert!(out.is_empty(), "{out:?}");
        }

        /// A call that ends in time gives its stdout when it exits with 0, and nothing for any other exit code.
        #[test]
        fn a_wsl_call_in_time_gives_its_stdout_only_on_success() {
            let dir = tempfile::tempdir().unwrap();
            let program = stand_in(dir.path());
            let run = |code: u8| {
                let script = format!("[Console]::Out.Write('Ubuntu'); exit {code}");
                super::super::run_wsl_from(
                    &program,
                    &["-NoProfile", "-NonInteractive", "-Command", &script],
                    COLD_START,
                )
            };
            assert_eq!(run(0), b"Ubuntu");
            assert_eq!(run(3), b"");
        }
    }
}
