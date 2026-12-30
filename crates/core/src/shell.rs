//! Shell integration: StackADE's own init scripts, which mark prompts and commands with OSC 133.
//! The scripts live in `~/.stackade/shell` and are loaded through the shell's command line or
//! environment. No user profile or rc file is ever written: each script loads the user's own
//! startup files itself, or runs after the shell has loaded them.

use crate::profiles::detect::{GIT_BASH_STAYS, cmd_words, line_argv, posix_quote, powershell_quote};
use stackade_protocol::api::{IntegrationInfo, Profile};
use std::path::{Path, PathBuf};

/// Every file in the script folder, as (path under the folder, text). Built into the binary.
const FILES: [(&str, &str); 9] = [
    ("stackade.ps1", include_str!("../shell/stackade.ps1")),
    ("stackade.bash", include_str!("../shell/stackade.bash")),
    ("stackade.zsh", include_str!("../shell/stackade.zsh")),
    ("stackade.fish", include_str!("../shell/stackade.fish")),
    ("zsh/.zshenv", include_str!("../shell/zsh/.zshenv")),
    ("zsh/.zprofile", include_str!("../shell/zsh/.zprofile")),
    ("zsh/.zshrc", include_str!("../shell/zsh/.zshrc")),
    ("zsh/.zlogin", include_str!("../shell/zsh/.zlogin")),
    ("stackade-open", include_str!("../shell/stackade-open")),
];

const OFF: &str = "Shell integration is off for this profile.";
const OWN_ARGS: &str = "This command has its own arguments, so StackADE runs it as written.";
const NOT_WRITTEN: &str = "The integration scripts could not be written.";
const WSL_BASH: &str =
    "This bash may be WSL's launcher, which can't read StackADE's script. Use a WSL profile, or Git Bash's full path.";

/// Writes the scripts to `<home>/shell`, touching only files whose text differs. Returns the folder.
pub fn install(home: &Path) -> anyhow::Result<PathBuf> {
    let dir = crate::paths::shell_dir(home);
    for (name, text) in FILES {
        let path = dir.join(name);
        if std::fs::read(&path).ok().as_deref() != Some(text.as_bytes()) {
            crate::store::write_bytes_atomic(&path, text.as_bytes())?;
        }
    }
    Ok(dir)
}

/// What to add to a plain shell session's launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// The full argv to run instead of the profile's command.
    pub argv: Vec<String>,
    /// Set after the profile's own env, so these win.
    pub env: Vec<(String, String)>,
    /// The nonce this start's script attests the shell's own marks with (#434), and the variables that carry it to the
    /// script. None for cmd, which has no script to read one. Kept apart from `env`: a start that runs no script (a
    /// script tab's shell) must not hand it on.
    pub nonce: Option<Nonce>,
}

/// A per-start random value only the shell's own marks carry (the owner's ruling of 2026-12-09, #434), so a remote
/// shell, a server's banner or a `cat`-ed file can't print a prompt mark that passes for the shell's. 128 bits as 32 hex
/// characters, one per start, as the harness end mark's secret is.
#[derive(Clone, PartialEq, Eq)]
pub struct Nonce {
    pub value: String,
    /// `STACKADE_NONCE`, which the script reads and clears before anything else runs. Set after every other variable
    /// of the start.
    pub env: Vec<(String, String)>,
    /// For WSL, the entry that lets the variable into the distro: `STACKADE_NONCE/u`, which the spawn puts at the end of
    /// the `WSLENV` the child really gets (`pty::SpawnNonce::wslenv`). Not a whole `WSLENV` value: the person's own is
    /// only known at the spawn, once portable-pty has laid the registry's over StackADE's.
    pub wslenv: Option<String>,
}

impl std::fmt::Debug for Nonce {
    // Never in a log or a panic message: the value is the whole of the check.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Nonce(..)")
    }
}

/// A new nonce, and what carries it into a shell of `kind` (WSL's through `WSLENV` too). None for cmd.
fn nonce_for(kind: Kind) -> Option<Nonce> {
    if kind == Kind::Cmd {
        return None;
    }
    let name = stackade_protocol::brand::env_var("NONCE");
    let value = crate::auth::random_hex(16);
    // `/u`: only from Windows into the distro; WSL doesn't hand it on to a Windows program the distro starts. That
    // program still sees it, in the Windows environment `wsl.exe` started with (spike S11): a known limit the owner
    // accepted on 2026-12-09 (#423), under "code running as the person can read the nonce".
    let wslenv = (kind == Kind::Wsl).then(|| format!("{name}/u"));
    Some(Nonce {
        env: vec![(name, value.clone())],
        value,
        wslenv,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    PowerShell,
    Cmd,
    Bash,
    Zsh,
    Fish,
    Wsl,
}

/// The shell a profile runs and whether StackADE can integrate it. Err is the reason it can't.
fn kind(profile: &Profile) -> Result<Kind, String> {
    if !profile.shell_integration {
        return Err(OFF.into());
    }
    let Some(exe) = profile.command.first() else {
        return Err("This profile has no command.".into());
    };
    let base = exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_lowercase();
    let name = base.strip_suffix(".exe").unwrap_or(&base);
    let kind = match name {
        "pwsh" | "powershell" => Kind::PowerShell,
        "cmd" => Kind::Cmd,
        "bash" => Kind::Bash,
        "zsh" => Kind::Zsh,
        "fish" => Kind::Fish,
        "wsl" => Kind::Wsl,
        _ => return Err(format!("StackADE has no integration script for {name}.")),
    };
    let args = &profile.command[1..];
    let known = match kind {
        Kind::PowerShell => args
            .iter()
            .all(|a| a.eq_ignore_ascii_case("-NoLogo") || a.eq_ignore_ascii_case("-NoProfile")),
        Kind::Bash | Kind::Zsh | Kind::Fish => args.iter().all(|a| matches!(a.as_str(), "-l" | "--login" | "-i")),
        Kind::Cmd => args.is_empty(),
        Kind::Wsl => args.is_empty() || (args.len() == 2 && args[0].eq_ignore_ascii_case("-d")),
    };
    if !known {
        return Err(OWN_ARGS.into());
    }
    if kind == Kind::Bash && cfg!(windows) && may_be_wsl_launcher(exe) {
        return Err(WSL_BASH.into());
    }
    Ok(kind)
}

/// On Windows, whether `exe` may be WSL's `bash.exe` launcher, which can't read a Windows script path.
/// A bare `bash` usually is: System32 comes early on PATH. Git Bash is detected by its full path.
pub(crate) fn may_be_wsl_launcher(exe: &str) -> bool {
    let path = exe.replace('/', "\\").to_lowercase();
    let full = path.as_bytes().get(1..3) == Some(b":\\".as_slice()) || path.starts_with("\\\\");
    !full
        || ["\\windows\\system32\\", "\\windows\\sysnative\\", "\\windowsapps\\"]
            .iter()
            .any(|d| path.contains(d))
}

/// The value of `name` in the profile's env, else in StackADE's own environment.
fn env_or_outer(
    profile: &Profile,
    name: &str,
    ignore_case: bool,
    outer_env: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    profile
        .env
        .iter()
        .rev()
        .find(|(k, _)| {
            if ignore_case {
                k.eq_ignore_ascii_case(name)
            } else {
                k == name
            }
        })
        .map(|(_, v)| v.clone())
        .or_else(|| outer_env(name))
}

/// `dir` with forward slashes, for POSIX shells (Git Bash reads `C:/...` paths).
fn slashed(dir: &Path) -> String {
    dir.to_string_lossy().replace('\\', "/")
}

/// The cmd `PROMPT`: marks before the user's own prompt, unless it already has them.
fn cmd_prompt(profile: &Profile, outer_env: &dyn Fn(&str) -> Option<String>) -> String {
    let inner = env_or_outer(profile, "PROMPT", true, outer_env).unwrap_or_else(|| "$P$G".into());
    if inner.contains("]133;") {
        return inner;
    }
    format!(r"$e]133;D$e\$e]133;A$e\$e]9;9;$P$e\{inner}")
}

/// The dispatcher's line that sets `BROWSER` to StackADE's opener when the distro has no opener of its own: a bare distro
/// can't open an agent's sign-in page. Reads `$d`, the script folder as the distro sees it.
const WSL_BROWSER: &str = r#"[ -z "${BROWSER:-}" ] && ! command -v wslview >/dev/null 2>&1 && ! command -v xdg-open >/dev/null 2>&1 && export BROWSER="$d/stackade-open""#;

/// A `/bin/sh` script, run inside the distro, that starts the user's shell with the matching script. Its first act
/// takes the tab's nonce out of its environment; the shell's script then gets it on fd 9 (`STACKADE_NONCE_FD`), so it is
/// never in the shell's own environment, which `/proc/<pid>/environ` keeps after an `unset` (review 4.3, #434).
fn wsl_dispatcher(dir: &Path) -> String {
    let win_dir = posix_quote(&dir.to_string_lossy());
    [
        r#"n=${STACKADE_NONCE-}; unset STACKADE_NONCE"#.to_string(),
        r#"s=${SHELL:-$(getent passwd "$(id -un)" | cut -d: -f7)}; s=${s:-/bin/sh}"#.to_string(),
        format!("d=$(wslpath -u {win_dir} 2>/dev/null) || d="),
        r#"[ -n "$d" ] || exec "$s" -l"#.to_string(),
        // A bare distro can't open an agent's sign-in page: StackADE's opener stands in for the missing one.
        WSL_BROWSER.to_string(),
        r#"case "${s##*/}" in"#.to_string(),
        r#"bash) STACKADE_NONCE_FD=9 STACKADE_BASH_LOGIN=1 exec "$s" --init-file "$d/stackade.bash" -i ;;"#.to_string(),
        r#"zsh) STACKADE_NONCE_FD=9 STACKADE_USER_ZDOTDIR="${ZDOTDIR:-}" ZDOTDIR="$d/zsh" exec "$s" -l ;;"#.to_string(),
        r#"fish) STACKADE_NONCE_FD=9 STACKADE_FISH_SCRIPT="$d/stackade.fish" exec "$s" -l -C 'source $STACKADE_FISH_SCRIPT' ;;"#
            .to_string(),
        // A shell with no script of StackADE's would never read it: it gets no descriptor.
        r#"*) exec "$s" -l 9<&- ;;"#.to_string(),
        // The nonce, as the here-document the case reads on fd 9.
        "esac 9<<EOF\n$n\nEOF".to_string(),
    ]
    .join("\n")
}

fn build(kind: Kind, profile: &Profile, dir: &Path, outer_env: &dyn Fn(&str) -> Option<String>) -> Applied {
    let command = &profile.command;
    let mut argv = command.clone();
    let mut env = Vec::new();
    match kind {
        Kind::PowerShell => {
            // Dot-sourcing a scriptblock made from the file's text works under a Restricted
            // ExecutionPolicy, which only blocks script files.
            let path = powershell_quote(&dir.join("stackade.ps1").to_string_lossy());
            argv.extend([
                "-NoExit".into(),
                "-Command".into(),
                format!(". ([scriptblock]::Create([IO.File]::ReadAllText({path})))"),
            ]);
        }
        Kind::Cmd => env.push(("PROMPT".into(), cmd_prompt(profile, outer_env))),
        Kind::Bash => {
            if command[1..].iter().any(|a| a == "-l" || a == "--login") {
                env.push(("STACKADE_BASH_LOGIN".into(), "1".into()));
            }
            argv = vec![
                command[0].clone(),
                "--init-file".into(),
                format!("{}/stackade.bash", slashed(dir)),
                "-i".into(),
            ];
        }
        Kind::Zsh => {
            let user = env_or_outer(profile, "ZDOTDIR", false, outer_env).unwrap_or_default();
            env.push(("ZDOTDIR".into(), format!("{}/zsh", slashed(dir))));
            env.push(("STACKADE_USER_ZDOTDIR".into(), user));
        }
        Kind::Fish => {
            let path = format!("{}/stackade.fish", slashed(dir));
            argv.extend(["-C".into(), format!("source {}", posix_quote(&path))]);
        }
        Kind::Wsl => argv.extend(["--exec".into(), "/bin/sh".into(), "-c".into(), wsl_dispatcher(dir)]),
    }
    Applied {
        argv,
        env,
        nonce: nonce_for(kind),
    }
}

/// The argv and env that start a plain shell session from `profile` with integration.
/// Err is the reason shown on the profile page; the session then runs the profile as written.
pub fn integrate(profile: &Profile, dir: &Path, outer_env: &dyn Fn(&str) -> Option<String>) -> Result<Applied, String> {
    Ok(build(kind(profile)?, profile, dir, outer_env))
}

/// Like `integrate`, and `line` runs first: PowerShell gets `; <line>` after the integration script, and cmd gets
/// `/k <line>` with its `PROMPT`. The other shells (and a profile whose integration is off or can't apply) run the line
/// the way an agent runs, with no integration. The bool says whether the shell has integration, so prompt marks come.
/// `line` is already quoted; it holds what the person typed, so nothing here logs or stores it.
pub fn integrate_with_command(
    profile: &Profile,
    dir: &Path,
    outer_env: &dyn Fn(&str) -> Option<String>,
    line: &str,
) -> (Applied, bool) {
    match kind(profile) {
        Ok(kind @ Kind::PowerShell) => {
            let mut applied = build(kind, profile, dir, outer_env);
            if let Some(command) = applied.argv.last_mut() {
                command.push_str("; ");
                command.push_str(line);
            }
            (applied, true)
        }
        Ok(kind @ Kind::Cmd) => {
            let mut applied = build(kind, profile, dir, outer_env);
            applied.argv.extend(["/k".into(), line.into()]);
            (applied, true)
        }
        _ => (
            Applied {
                argv: line_argv(profile, line.into()),
                env: Vec::new(),
                nonce: None,
            },
            false,
        ),
    }
}

/// The reason a launch in zsh or fish runs its harness without integration after it.
const NOT_AFTER: &str = "StackADE starts this shell with its integration only as a plain shell, not after a harness.";

/// The argv and env that run `line`, a launched harness's line that already ends in its end mark
/// (`detect::line_with_end`), in `profile`'s shell, and leave that shell with integration once the harness returns
/// (#423, the owner's ruling on #411's question 13): the shell left behind marks its own prompts, with the tab's nonce
/// where it has a script, as a plain shell tab's does. The harness never gets the nonce: each shell takes it out of the
/// environment before the line runs.
///
/// - PowerShell loads the script, then runs the line (as `integrate_with_command`); the script reads and clears the nonce
///   first. Known limit, as a plain tab's: the person's profile runs before it.
/// - cmd runs the line after `/k` with StackADE's `PROMPT`; it has no nonce.
/// - Bash moves the nonce into a variable no child gets, runs the line, then becomes the shell the launch left before
///   (Git Bash's own, else `$SHELL`) with StackADE's script when that is a bash. Git Bash stays after a harness that
///   Ctrl+C stops (`GIT_BASH_STAYS`). Known limit, as a plain tab's: a login bash's profile runs before the line, with
///   the nonce in the environment.
/// - WSL: `/bin/sh` takes the nonce out of the environment and hands it to the login bash that runs the line on fd 9,
///   which the line runs without; that bash then becomes bash with StackADE's script, which reads it there. The bash is
///   the one the launch left before, whatever the person's `$SHELL`. A failed `wslpath` leaves that bash unintegrated.
///   Known limit: the login bash's profile runs before the line with fd 9 open.
/// - zsh and fish: Err, and the launch runs as it did (`line_argv`).
///
/// Err is the reason it can't, as `integrate`'s.
pub fn integrate_after(
    profile: &Profile,
    dir: &Path,
    outer_env: &dyn Fn(&str) -> Option<String>,
    line: &str,
) -> Result<Applied, String> {
    let kind = kind(profile)?;
    let mut applied = build(kind, profile, dir, outer_env);
    match kind {
        Kind::PowerShell => {
            if let Some(command) = applied.argv.last_mut() {
                command.push_str("; ");
                command.push_str(line);
            }
        }
        Kind::Cmd => {
            applied.argv.push("/k".into());
            applied.argv.extend(cmd_words(line));
        }
        Kind::Bash => {
            let script = posix_quote(&format!("{}/stackade.bash", slashed(dir)));
            // The nonce leaves the environment before the line and comes back for the shell after it, so the harness
            // doesn't get it.
            let back = r#"export STACKADE_NONCE="$__stackade_n" STACKADE_BASH_LOGIN=1"#;
            let (stays, shell) = if profile.id == "git-bash" {
                let bash = profile.command.first().map(String::as_str).unwrap_or("bash");
                let shell = format!(r#"{back}; exec {} --init-file {script} -i"#, posix_quote(bash));
                (GIT_BASH_STAYS, shell)
            } else {
                let shell = format!(
                    r#"case "${{SHELL##*/}}" in bash) {back}; exec "$SHELL" --init-file {script} -i ;; *) exec "$SHELL" -l ;; esac"#
                );
                ("", shell)
            };
            applied.argv = profile.command.clone();
            applied.argv.extend([
                "-c".into(),
                // `export -n`: a login profile that leaves `set -a` on would export the variable to the harness.
                format!(
                    r#"__stackade_n=${{STACKADE_NONCE-}}; export -n __stackade_n; unset STACKADE_NONCE; {stays}{line}; {shell}"#
                ),
            ]);
            applied.env.clear();
        }
        Kind::Wsl => {
            let win_dir = posix_quote(&dir.to_string_lossy());
            let inner = [
                format!("{{ {line}; }} 9<&-"),
                format!("d=$(wslpath -u {win_dir} 2>/dev/null) || d="),
                r#"[ -n "$d" ] || exec bash -l 9<&-"#.to_string(),
                WSL_BROWSER.to_string(),
                r#"export STACKADE_NONCE_FD=9 STACKADE_BASH_LOGIN=1; exec bash --init-file "$d/stackade.bash" -i"#
                    .to_string(),
            ]
            .join("\n");
            let outer = format!(
                "n=${{STACKADE_NONCE-}}; unset STACKADE_NONCE\nexec bash -lc {} 9<<EOF\n$n\nEOF",
                posix_quote(&inner)
            );
            applied.argv = profile.command.clone();
            applied
                .argv
                .extend(["--exec".into(), "/bin/sh".into(), "-c".into(), outer]);
        }
        Kind::Zsh | Kind::Fish => return Err(NOT_AFTER.into()),
    }
    Ok(applied)
}

/// What integration does for `profile`, for the profile page. `dir` is None when install failed.
pub fn describe(profile: &Profile, dir: Option<&Path>, outer_env: &dyn Fn(&str) -> Option<String>) -> IntegrationInfo {
    let not_applied = |reason: &str| IntegrationInfo {
        applies: false,
        reason: Some(reason.into()),
        script_path: None,
        script: None,
    };
    let kind = match kind(profile) {
        Ok(kind) => kind,
        Err(reason) => return not_applied(&reason),
    };
    let Some(dir) = dir else {
        return not_applied(NOT_WRITTEN);
    };
    let file = |name: &str| {
        let text = FILES.iter().find(|(n, _)| *n == name).map(|(_, t)| t.to_string());
        (Some(dir.join(name).to_string_lossy().into_owned()), text)
    };
    let (script_path, script) = match kind {
        Kind::PowerShell => file("stackade.ps1"),
        Kind::Bash => file("stackade.bash"),
        Kind::Zsh => file("stackade.zsh"),
        Kind::Fish => file("stackade.fish"),
        Kind::Cmd => (None, Some(cmd_prompt(profile, outer_env))),
        Kind::Wsl => (None, Some(wsl_dispatcher(dir))),
    };
    IntegrationInfo {
        applies: true,
        reason: None,
        script_path,
        script,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stackade_protocol::api::{Profile, ShellFamily};
    use std::path::Path;

    fn profile(command: &[&str], family: ShellFamily) -> Profile {
        Profile {
            id: "p".into(),
            name: "P".into(),
            command: command.iter().map(|s| s.to_string()).collect(),
            family,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        }
    }

    fn no_env(_: &str) -> Option<String> {
        None
    }

    fn env_value<'a>(applied: &'a Applied, name: &str) -> Option<&'a str> {
        applied.env.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    const DIR: &str = r"C:\Users\O'Brien Home\.stackade\shell";

    #[test]
    fn windows_bash_that_may_be_wsl_launcher_is_refused() {
        for exe in [
            "bash",
            "bash.exe",
            r"C:\Windows\System32\bash.exe",
            r"C:\WINDOWS\system32\bash.exe",
            r"C:\Windows\Sysnative\bash.exe",
            r"C:\Users\me\AppData\Local\Microsoft\WindowsApps\bash.exe",
        ] {
            assert!(may_be_wsl_launcher(exe), "{exe}");
        }
        for exe in [
            r"C:\Program Files\Git\bin\bash.exe",
            "C:/msys64/usr/bin/bash.exe",
            r"D:\tools\Git\usr\bin\bash.exe",
        ] {
            assert!(!may_be_wsl_launcher(exe), "{exe}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_system32_bash_runs_as_written_with_a_reason() {
        let p = profile(&[r"C:\Windows\System32\bash.exe"], ShellFamily::Posix);
        let reason = integrate(&p, Path::new(DIR), &no_env).err().unwrap();
        assert!(reason.contains("WSL"), "{reason}");
        let git = profile(&[r"C:\Program Files\Git\bin\bash.exe"], ShellFamily::Posix);
        assert!(integrate(&git, Path::new(DIR), &no_env).is_ok());
    }

    #[test]
    fn a_preset_runs_inside_the_integrated_powershell() {
        let p = profile(&["pwsh.exe", "-NoLogo"], ShellFamily::PowerShell);
        let (applied, integrated) = integrate_with_command(&p, Path::new(DIR), &no_env, "& npx vite");
        assert!(integrated);
        assert_eq!(applied.argv[..4], ["pwsh.exe", "-NoLogo", "-NoExit", "-Command"]);
        let last = applied.argv.last().unwrap();
        assert!(last.starts_with(". ([scriptblock]::Create("), "{last}");
        assert!(last.ends_with("); & npx vite"), "{last}");
        assert_eq!(applied.argv.len(), 5);
    }

    #[test]
    fn cmd_runs_a_preset_after_k_with_its_prompt_env() {
        let p = profile(&["cmd.exe"], ShellFamily::Cmd);
        let (applied, integrated) = integrate_with_command(&p, Path::new(DIR), &no_env, "npx vite");
        assert!(integrated);
        assert_eq!(applied.argv, ["cmd.exe", "/k", "npx vite"]);
        assert!(env_value(&applied, "PROMPT").unwrap().contains("]133;"));
    }

    #[test]
    fn other_shells_run_a_preset_the_way_an_agent_runs() {
        let bash = profile(&["bash", "-l"], ShellFamily::Posix);
        let (applied, integrated) = integrate_with_command(&bash, Path::new(DIR), &no_env, "npx vite");
        assert!(!integrated);
        assert_eq!(applied.argv, ["bash", "-l", "-c", "npx vite; exec \"$SHELL\" -l"]);
        assert!(applied.env.is_empty());
        let wsl = profile(&["wsl.exe"], ShellFamily::Wsl);
        let (applied, integrated) = integrate_with_command(&wsl, Path::new(DIR), &no_env, "npx vite");
        assert!(!integrated);
        assert_eq!(
            applied.argv,
            ["wsl.exe", "--exec", "bash", "-lc", "npx vite; exec bash -l"]
        );
        // A profile with integration off runs the line without it too.
        let mut off = profile(&["pwsh.exe"], ShellFamily::PowerShell);
        off.shell_integration = false;
        let (applied, integrated) = integrate_with_command(&off, Path::new(DIR), &no_env, "& npx vite");
        assert!(!integrated);
        assert_eq!(applied.argv, ["pwsh.exe", "-NoExit", "-Command", "& npx vite"]);
    }

    #[test]
    fn pwsh_appends_scriptblock_load() {
        let p = profile(&["pwsh.exe", "-NoLogo"], ShellFamily::PowerShell);
        let applied = integrate(&p, Path::new(DIR), &no_env).unwrap();
        assert_eq!(applied.argv[..4], ["pwsh.exe", "-NoLogo", "-NoExit", "-Command"]);
        let last = applied.argv.last().unwrap();
        assert!(last.contains("ReadAllText("), "{last}");
        assert!(last.contains(r"'C:\Users\O''Brien Home\.stackade\shell"), "{last}");
        assert!(last.contains("stackade.ps1'"), "{last}");
        assert!(applied.env.is_empty());
    }

    #[test]
    fn powershell_with_unknown_args_runs_as_written() {
        let p = profile(&["powershell.exe", "-File", "x.ps1"], ShellFamily::PowerShell);
        assert_eq!(
            integrate(&p, Path::new(DIR), &no_env).unwrap_err(),
            "This command has its own arguments, so StackADE runs it as written."
        );
        let p = profile(&["PowerShell.EXE", "-noprofile", "-NOLOGO"], ShellFamily::PowerShell);
        assert!(integrate(&p, Path::new(DIR), &no_env).is_ok());
    }

    #[test]
    fn cmd_wraps_existing_prompt() {
        let p = profile(&["cmd.exe"], ShellFamily::Cmd);
        let outer = |name: &str| (name == "PROMPT").then(|| "$T $P$G".to_string());
        let applied = integrate(&p, Path::new(DIR), &outer).unwrap();
        assert_eq!(applied.argv, ["cmd.exe"]);
        assert_eq!(
            env_value(&applied, "PROMPT"),
            Some(r"$e]133;D$e\$e]133;A$e\$e]9;9;$P$e\$T $P$G")
        );
        // The profile's own PROMPT wins over the outer one.
        let mut p = p;
        p.env.push(("prompt".into(), "> ".into()));
        let applied = integrate(&p, Path::new(DIR), &outer).unwrap();
        assert_eq!(
            env_value(&applied, "PROMPT"),
            Some(r"$e]133;D$e\$e]133;A$e\$e]9;9;$P$e\> ")
        );
    }

    #[test]
    fn cmd_default_prompt() {
        let p = profile(&["cmd.exe"], ShellFamily::Cmd);
        let applied = integrate(&p, Path::new(DIR), &no_env).unwrap();
        assert_eq!(
            env_value(&applied, "PROMPT"),
            Some(r"$e]133;D$e\$e]133;A$e\$e]9;9;$P$e\$P$G")
        );
    }

    #[test]
    fn cmd_does_not_double_wrap() {
        let p = profile(&["cmd.exe"], ShellFamily::Cmd);
        let wrapped = r"$e]133;D$e\$e]133;A$e\$e]9;9;$P$e\$P$G".to_string();
        let outer = move |name: &str| (name == "PROMPT").then(|| wrapped.clone());
        let applied = integrate(&p, Path::new(DIR), &outer).unwrap();
        assert_eq!(
            env_value(&applied, "PROMPT"),
            Some(r"$e]133;D$e\$e]133;A$e\$e]9;9;$P$e\$P$G")
        );
    }

    #[test]
    fn bash_login_becomes_init_file() {
        let p = profile(&[r"C:\Program Files\Git\bin\bash.exe", "-l"], ShellFamily::Posix);
        let applied = integrate(&p, Path::new(DIR), &no_env).unwrap();
        assert_eq!(
            applied.argv,
            [
                r"C:\Program Files\Git\bin\bash.exe",
                "--init-file",
                "C:/Users/O'Brien Home/.stackade/shell/stackade.bash",
                "-i"
            ]
        );
        assert_eq!(env_value(&applied, "STACKADE_BASH_LOGIN"), Some("1"));
        let p = profile(&["C:/Program Files/Git/bin/bash.exe"], ShellFamily::Posix);
        let applied = integrate(&p, Path::new(DIR), &no_env).unwrap();
        assert_eq!(env_value(&applied, "STACKADE_BASH_LOGIN"), None);
    }

    #[test]
    fn zsh_sets_zdotdir_and_keeps_user_one() {
        let p = profile(&["/bin/zsh", "-l"], ShellFamily::Posix);
        let outer = |name: &str| (name == "ZDOTDIR").then(|| "/home/me/.config/zsh".to_string());
        let applied = integrate(&p, Path::new("/home/me/.stackade/shell"), &outer).unwrap();
        assert_eq!(applied.argv, ["/bin/zsh", "-l"]);
        assert_eq!(env_value(&applied, "ZDOTDIR"), Some("/home/me/.stackade/shell/zsh"));
        assert_eq!(
            env_value(&applied, "STACKADE_USER_ZDOTDIR"),
            Some("/home/me/.config/zsh")
        );
        let applied = integrate(&p, Path::new("/home/me/.stackade/shell"), &no_env).unwrap();
        assert_eq!(env_value(&applied, "STACKADE_USER_ZDOTDIR"), Some(""));
    }

    #[test]
    fn fish_sources_with_c() {
        let p = profile(&["/usr/bin/fish", "-l"], ShellFamily::Posix);
        let applied = integrate(&p, Path::new("/home/o'b/.stackade/shell"), &no_env).unwrap();
        assert_eq!(
            applied.argv,
            [
                "/usr/bin/fish",
                "-l",
                "-C",
                r"source '/home/o'\''b/.stackade/shell/stackade.fish'"
            ]
        );
    }

    #[test]
    fn wsl_dispatcher_quotes_space_path() {
        let p = profile(&["wsl.exe", "-d", "Ubuntu"], ShellFamily::Wsl);
        let dir = r"C:\Users\Home Office\.stackade\shell";
        let applied = integrate(&p, Path::new(dir), &no_env).unwrap();
        assert_eq!(
            applied.argv[..6],
            ["wsl.exe", "-d", "Ubuntu", "--exec", "/bin/sh", "-c"]
        );
        let dispatcher = &applied.argv[6];
        assert!(
            dispatcher.contains(r"wslpath -u 'C:\Users\Home Office\.stackade\shell'"),
            "{dispatcher}"
        );
        let p = profile(&["wsl.exe", "--cd", "~"], ShellFamily::Wsl);
        assert!(integrate(&p, Path::new(dir), &no_env).is_err());
    }

    #[test]
    fn wsl_dispatcher_sets_browser_only_without_an_opener() {
        let p = profile(&["wsl.exe", "-d", "Ubuntu"], ShellFamily::Wsl);
        let applied = integrate(&p, Path::new(DIR), &no_env).unwrap();
        let dispatcher = &applied.argv[6];
        let set = dispatcher
            .find(r#"export BROWSER="$d/stackade-open""#)
            .expect(dispatcher);
        let guard = dispatcher.find(r#"[ -z "${BROWSER:-}" ]"#).expect(dispatcher);
        assert!(guard < set);
        assert!(dispatcher[guard..set].contains("command -v wslview"));
        assert!(dispatcher[guard..set].contains("command -v xdg-open"));
        // After `d` is known (so it can name the script) and before any shell starts.
        assert!(dispatcher.find(r#"[ -n "$d" ] || exec"#).unwrap() < guard);
        assert!(set < dispatcher.find("case").unwrap());
    }

    #[test]
    fn the_opener_refuses_non_http_urls() {
        let (_, text) = FILES.iter().find(|(name, _)| *name == "stackade-open").unwrap();
        assert!(text.starts_with("#!/bin/sh\n"));
        assert!(text.contains(r#"case "$1" in http://*|https://*) ;; *) exit 1 ;; esac"#));
        assert!(!text.contains('\r'));
        let home = tempfile::tempdir().unwrap();
        let dir = install(home.path()).unwrap();
        assert!(!std::fs::read(dir.join("stackade-open")).unwrap().contains(&b'\r'));
    }

    /// Windows isn't always on C:, so the opener asks for `%SystemRoot%` before it falls back to `C:\Windows`.
    #[test]
    fn the_opener_finds_windows_through_systemroot() {
        let (_, text) = FILES.iter().find(|(name, _)| *name == "stackade-open").unwrap();
        assert!(text.contains("%SystemRoot%"));
        assert!(!text.contains(r"'C:\Windows\System32\rundll32.exe'"));
    }

    #[test]
    fn unknown_shell_reason() {
        let p = profile(&["nu"], ShellFamily::Posix);
        assert_eq!(
            integrate(&p, Path::new(DIR), &no_env).unwrap_err(),
            "StackADE has no integration script for nu."
        );
    }

    #[test]
    fn switch_off_reason() {
        let mut p = profile(&["pwsh.exe"], ShellFamily::PowerShell);
        p.shell_integration = false;
        assert_eq!(
            integrate(&p, Path::new(DIR), &no_env).unwrap_err(),
            "Shell integration is off for this profile."
        );
        let info = describe(&p, Some(Path::new(DIR)), &no_env);
        assert!(!info.applies);
        assert_eq!(
            info.reason.as_deref(),
            Some("Shell integration is off for this profile.")
        );
    }

    #[test]
    fn describe_without_dir_and_with_script() {
        let p = profile(&["pwsh.exe"], ShellFamily::PowerShell);
        let info = describe(&p, None, &no_env);
        assert_eq!(
            info.reason.as_deref(),
            Some("The integration scripts could not be written.")
        );
        let info = describe(&p, Some(Path::new(DIR)), &no_env);
        assert!(info.applies && info.reason.is_none());
        assert!(info.script.unwrap().contains("133;A"));
        assert!(info.script_path.unwrap().ends_with("stackade.ps1"));
    }

    /// #434: every shell StackADE has a script for but cmd gets a nonce of its own at each start, 32 hex characters, in
    /// `STACKADE_NONCE` and never on the command line. cmd has no script to read one.
    #[test]
    fn each_start_of_a_scripted_shell_gets_its_own_nonce_in_the_environment() {
        let name = stackade_protocol::brand::env_var("NONCE");
        for (command, family) in [
            (&["pwsh.exe", "-NoLogo"][..], ShellFamily::PowerShell),
            (&[r"C:\Program Files\Git\bin\bash.exe", "-l"], ShellFamily::Posix),
            (&["/bin/zsh", "-l"], ShellFamily::Posix),
            (&["/usr/bin/fish"], ShellFamily::Posix),
            (&["wsl.exe", "-d", "Ubuntu"], ShellFamily::Wsl),
        ] {
            let p = profile(command, family);
            let one = integrate(&p, Path::new(DIR), &no_env).unwrap();
            let two = integrate(&p, Path::new(DIR), &no_env).unwrap();
            let (a, b) = (one.nonce.clone().unwrap(), two.nonce.unwrap());
            assert_eq!(a.value.len(), 32, "{command:?}");
            assert!(a.value.bytes().all(|c| c.is_ascii_hexdigit()), "{command:?}");
            assert_ne!(a.value, b.value, "{command:?}");
            assert!(a.env.contains(&(name.clone(), a.value.clone())), "{command:?}");
            assert!(!one.argv.iter().any(|arg| arg.contains(&a.value)), "{command:?}");
            // Kept apart from the shell's own variables, which a start without integration reuses.
            assert!(!one.env.iter().any(|(k, _)| *k == name), "{command:?}");
            assert!(!format!("{a:?}").contains(&a.value), "{command:?}");
        }
        let cmd = integrate(&profile(&["cmd.exe"], ShellFamily::Cmd), Path::new(DIR), &no_env).unwrap();
        assert_eq!(cmd.nonce, None);
        // PowerShell running a preset after its script attests its marks too.
        let p = profile(&["pwsh.exe"], ShellFamily::PowerShell);
        let (applied, _) = integrate_with_command(&p, Path::new(DIR), &no_env, "& npx vite");
        assert!(applied.nonce.is_some());
    }

    /// Review amendment (b): WSL passes the nonce in only when `WSLENV` names it, `/u` so it goes from Windows into the
    /// distro and WSL doesn't hand it on to a Windows program the distro starts (which still sees it in `wsl.exe`'s own
    /// environment, a known limit the owner accepted on 2026-12-09, #423). Only the entry: the spawn puts it after the
    /// person's own (review finding 3; `pty::SpawnNonce::wslenv`), since StackADE's start-time environment isn't what the
    /// child gets. No start sets a whole `WSLENV` here.
    #[test]
    fn wsl_names_its_nonce_for_wslenv_and_sets_no_wslenv_itself() {
        let outer = |name: &str| (name == "WSLENV").then(|| "USERPROFILE/p:GOPATH/l:".to_string());
        let mut p = profile(&["wsl.exe"], ShellFamily::Wsl);
        p.env.push(("WslEnv".into(), "TERM_X/u".into()));
        let applied = integrate(&p, Path::new(DIR), &outer).unwrap();
        let nonce = applied.nonce.unwrap();
        assert_eq!(nonce.wslenv.as_deref(), Some("STACKADE_NONCE/u"));
        let sets_wslenv = |env: &[(String, String)]| env.iter().any(|(k, _)| k.eq_ignore_ascii_case("WSLENV"));
        assert!(!sets_wslenv(&nonce.env));
        assert!(!sets_wslenv(&applied.env));
        // No other shell touches WSLENV.
        let bash = profile(&[r"C:\Program Files\Git\bin\bash.exe"], ShellFamily::Posix);
        let applied = integrate(&bash, Path::new(DIR), &outer).unwrap();
        assert_eq!(applied.nonce.unwrap().wslenv, None);
    }

    /// Review 4.3: the dispatcher takes the nonce out of its environment before it starts anything, and hands it to the
    /// shell's script on fd 9, so the shell's `/proc/<pid>/environ` never holds it. Its text never holds the value.
    #[test]
    fn the_wsl_dispatcher_hands_the_nonce_over_on_a_file_descriptor() {
        let d = wsl_dispatcher(Path::new(DIR));
        let take = d.find(r#"n=${STACKADE_NONCE-}; unset STACKADE_NONCE"#).expect(&d);
        assert_eq!(take, 0, "{d}");
        assert!(d.trim_end().ends_with("esac 9<<EOF\n$n\nEOF"), "{d}");
        for shell in ["bash) ", "zsh) ", "fish) "] {
            let arm = &d[d.find(shell).unwrap()..];
            let arm = &arm[..arm.find(";;").unwrap()];
            assert!(arm.starts_with(&format!("{shell}STACKADE_NONCE_FD=9 ")), "{arm}");
        }
        // A shell StackADE has no script for gets neither the flag nor the descriptor.
        assert!(d.contains(r#"*) exec "$s" -l 9<&- ;;"#), "{d}");
    }

    /// #423: a launch in WSL runs its line in a login bash, as before, then that bash becomes bash with StackADE's script.
    /// The nonce never reaches the line: `/bin/sh` takes it out of the environment first and hands it over on fd 9, which
    /// the line runs without. A failed `wslpath` leaves today's plain `bash -l`.
    #[test]
    fn a_wsl_launch_hands_the_nonce_past_its_harness_to_the_shell_left_behind() {
        let p = profile(&["wsl.exe", "-d", "Ubuntu"], ShellFamily::Wsl);
        let applied = integrate_after(&p, Path::new(DIR), &no_env, "claude 'it'\\''s'; printf x").unwrap();
        assert_eq!(
            applied.argv[..6],
            ["wsl.exe", "-d", "Ubuntu", "--exec", "/bin/sh", "-c"]
        );
        assert_eq!(applied.argv.len(), 7);
        let outer = &applied.argv[6];
        assert!(
            outer.starts_with("n=${STACKADE_NONCE-}; unset STACKADE_NONCE\nexec bash -lc '"),
            "{outer}"
        );
        assert!(outer.ends_with(" 9<<EOF\n$n\nEOF"), "{outer}");
        assert!(applied.nonce.as_ref().is_some_and(|n| n.wslenv.is_some()));
        assert!(applied.env.is_empty());
        // The bash script, as `/bin/sh` passes it on.
        let quoted = &outer[outer.find("bash -lc ").unwrap() + 9..outer.rfind(" 9<<EOF").unwrap()];
        let inner = quoted[1..quoted.len() - 1].replace(r"'\''", "'");
        let lines: Vec<&str> = inner.lines().collect();
        assert_eq!(lines[0], "{ claude 'it'\\''s'; printf x; } 9<&-");
        assert!(
            lines[1].starts_with(r"d=$(wslpath -u 'C:\Users\O'\''Brien Home"),
            "{inner}"
        );
        assert_eq!(lines[2], r#"[ -n "$d" ] || exec bash -l 9<&-"#);
        assert_eq!(lines[3], WSL_BROWSER);
        assert_eq!(
            lines[4],
            r#"export STACKADE_NONCE_FD=9 STACKADE_BASH_LOGIN=1; exec bash --init-file "$d/stackade.bash" -i"#
        );
    }

    /// #423: Git Bash runs the line where it did, with the nonce out of the environment first, then becomes itself with
    /// StackADE's script; another bash becomes `$SHELL` as before, with the script only when that is a bash. PowerShell
    /// runs the line after its script, and cmd after `/k` with StackADE's `PROMPT`. zsh and fish run the line as before.
    #[test]
    fn each_shell_runs_a_launch_then_stays_with_its_integration() {
        let mut git = profile(&[r"C:\Program Files\Git\bin\bash.exe", "-l"], ShellFamily::Posix);
        git.id = "git-bash".into();
        let applied = integrate_after(&git, Path::new(DIR), &no_env, "tool go; printf x").unwrap();
        assert_eq!(applied.argv[..3], [r"C:\Program Files\Git\bin\bash.exe", "-l", "-c"]);
        assert_eq!(
            applied.argv[3],
            r#"__stackade_n=${STACKADE_NONCE-}; export -n __stackade_n; unset STACKADE_NONCE; trap : INT; tool go; printf x; export STACKADE_NONCE="$__stackade_n" STACKADE_BASH_LOGIN=1; exec 'C:\Program Files\Git\bin\bash.exe' --init-file 'C:/Users/O'\''Brien Home/.stackade/shell/stackade.bash' -i"#
        );
        assert!(applied.env.is_empty(), "nothing the harness would inherit");
        assert!(applied.nonce.is_some());
        let other = profile(&["C:/msys64/usr/bin/bash.exe"], ShellFamily::Posix);
        let applied = integrate_after(&other, Path::new("/s"), &no_env, "tool").unwrap();
        assert!(applied.argv[2].contains("; unset STACKADE_NONCE; tool; case "));
        assert!(
            applied.argv[2].ends_with(
                r#"case "${SHELL##*/}" in bash) export STACKADE_NONCE="$__stackade_n" STACKADE_BASH_LOGIN=1; exec "$SHELL" --init-file '/s/stackade.bash' -i ;; *) exec "$SHELL" -l ;; esac"#
            ),
            "{}",
            applied.argv[2]
        );

        let pwsh = profile(&["pwsh.exe", "-NoLogo"], ShellFamily::PowerShell);
        let applied = integrate_after(&pwsh, Path::new(DIR), &no_env, "try { & tool } finally { x }").unwrap();
        assert_eq!(applied.argv[..4], ["pwsh.exe", "-NoLogo", "-NoExit", "-Command"]);
        let last = applied.argv.last().unwrap();
        assert!(last.starts_with(". ([scriptblock]::Create("), "{last}");
        assert!(last.ends_with("); try { & tool } finally { x }"), "{last}");
        assert!(applied.nonce.is_some());

        let cmd = profile(&["cmd.exe"], ShellFamily::Cmd);
        let applied = integrate_after(&cmd, Path::new(DIR), &no_env, "tool & x").unwrap();
        assert_eq!(applied.argv, ["cmd.exe", "/k", "tool & x"]);
        // A harness's path in quotes is an argument of its own, as in a launch without integration (#543).
        let quoted = integrate_after(&cmd, Path::new(DIR), &no_env, r#"run "C:\A B\tool.exe" --x & y"#).unwrap();
        let words = ["cmd.exe", "/k", "run", r"C:\A B\tool.exe", "--x", "&", "y"];
        assert_eq!(quoted.argv, words);
        assert!(env_value(&applied, "PROMPT").unwrap().contains("]133;"));
        assert_eq!(applied.nonce, None);

        for p in [
            profile(&["/bin/zsh", "-l"], ShellFamily::Posix),
            profile(&["/usr/bin/fish"], ShellFamily::Posix),
        ] {
            assert!(integrate_after(&p, Path::new(DIR), &no_env, "tool").is_err());
        }
        // A profile StackADE integrates in no way runs the launch as before too.
        let mut off = profile(&["pwsh.exe"], ShellFamily::PowerShell);
        off.shell_integration = false;
        assert!(integrate_after(&off, Path::new(DIR), &no_env, "tool").is_err());
    }

    #[test]
    fn ps1_reports_the_command_line_before_c() {
        let ps1 = FILES.iter().find(|(name, _)| *name == "stackade.ps1").unwrap().1;
        let line = ps1.find("]633;E;").expect("ps1 reports the command line");
        let c = ps1.find("]133;C").expect("ps1 marks C");
        assert!(line < c);
    }

    #[test]
    fn posix_scripts_have_no_cr() {
        for (name, text) in FILES {
            if !name.ends_with(".ps1") {
                assert!(!text.contains('\r'), "{name} has a CR");
            }
        }
    }

    fn script(name: &str) -> &'static str {
        FILES.iter().find(|(file, _)| *file == name).unwrap().1
    }

    /// Each `printf '<format>'` in a fish script, by line number, as fish hands the format to printf: in fish's single
    /// quotes only `\\` and `\'` are escapes, and every other backslash stays (fish's documentation, "Quotes"). No fish
    /// is needed, so this runs where CI does.
    fn fish_printf_formats(text: &str) -> Vec<(usize, String)> {
        let mut found = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let Some(at) = line.find("printf '") else {
                continue;
            };
            let mut chars = line[at + "printf '".len()..].chars();
            let mut format = String::new();
            loop {
                match chars.next() {
                    Some('\'') => break,
                    Some('\\') => match chars.next() {
                        Some(c @ ('\\' | '\'')) => format.push(c),
                        Some(c) => {
                            format.push('\\');
                            format.push(c);
                        }
                        None => panic!("line {}: a backslash ends the line inside the quotes", i + 1),
                    },
                    Some(c) => format.push(c),
                    None => panic!("line {}: no closing quote", i + 1),
                }
            }
            found.push((i + 1, format));
        }
        found
    }

    /// What printf writes for `format`, each `%s` filled from `args` in turn. Only the escapes the scripts mean to use
    /// are read (`\e`, `\a`, `\\`, `%s`, `%%`): any other backslash, a lone one at the end included, is an error, so no
    /// format leans on what a printf does with an escape it doesn't know.
    fn printf(format: &str, args: &[&str]) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let mut args = args.iter();
        let mut chars = format.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => match chars.next() {
                    Some('e') => out.push(0x1b),
                    Some('a') => out.push(0x07),
                    Some('\\') => out.push(b'\\'),
                    Some(other) => return Err(format!("printf reads `\\{other}`, which no mark means")),
                    None => return Err("a lone backslash ends the format".into()),
                },
                '%' => match chars.next() {
                    Some('s') => out.extend(args.next().ok_or("more %s than arguments")?.as_bytes()),
                    Some('%') => out.push(b'%'),
                    other => return Err(format!("printf reads `%{}`", other.unwrap_or(' '))),
                },
                c => out.extend(c.to_string().as_bytes()),
            }
        }
        Ok(out)
    }

    /// `bytes` as whole OSC sequences (`ESC ] body ESC \`) one after another, or the first byte outside one: a byte
    /// there reaches the screen as text.
    fn whole_oscs(mut bytes: &[u8]) -> Result<(), String> {
        let mut at = 0;
        while !bytes.is_empty() {
            let body = bytes
                .strip_prefix(b"\x1b]")
                .ok_or_else(|| format!("text at byte {at}: {:?}", String::from_utf8_lossy(bytes)))?;
            let end = body
                .iter()
                .position(|&b| b == 0x1b || b == 0x07)
                .ok_or("an unended sequence")?;
            let rest = body[end..]
                .strip_prefix(b"\x1b\\")
                .ok_or_else(|| format!("a sequence ended without ST at byte {}", at + 2 + end))?;
            at += bytes.len() - rest.len();
            bytes = rest;
        }
        Ok(())
    }

    /// #458: every mark the fish script prints arrives as one whole OSC sequence, so nothing it carries (the nonce
    /// included) reaches the screen or the scrollback as text.
    #[test]
    fn fish_prints_each_mark_as_one_whole_sequence() {
        let formats = fish_printf_formats(script("stackade.fish"));
        assert!(formats.iter().any(|(_, f)| f.contains("]633;A;")), "{formats:?}");
        let broken: Vec<String> = formats
            .iter()
            .filter_map(|(line, format)| {
                let whole = printf(format, &["x"; 8]).and_then(|bytes| whole_oscs(&bytes));
                whole.err().map(|e| format!("stackade.fish:{line}: {e}"))
            })
            .collect();
        assert!(broken.is_empty(), "{broken:#?}");
    }

    /// #458: the attested marks fish prints at its prompt (D, the folder, A) carry the nonce where the scanner reads it,
    /// so a fish tab reaches its attested prompt with the last command's exit code and its folder. Between them it says
    /// that it will mark the next command (#538), in a printf of its own.
    #[test]
    fn fish_attests_its_prompt_with_the_nonce() {
        let nonce = "0123456789abcdef0123456789abcdef";
        let formats = fish_printf_formats(script("stackade.fish"));
        let print = |holds: &str, args: &[&str]| {
            let (line, format) = formats.iter().find(|(_, f)| f.contains(holds)).unwrap();
            printf(format, args).unwrap_or_else(|e| panic!("stackade.fish:{line}: {e}"))
        };
        let mut bytes = print("]633;D;", &["1", nonce, "/tmp/a%20b", nonce]);
        bytes.extend(print("]633;P;StackadeRuns=1;", &[nonce]));
        bytes.extend(print("]633;A;", &[nonce]));
        let mut scanner = crate::pty::osc133::Osc133Scanner::with_nonce(Some(nonce.into()));
        assert_eq!(
            scanner.scan(&bytes),
            [
                crate::pty::Mark::Attested,
                crate::pty::Mark::Cwd("/tmp/a b".into()),
                crate::pty::Mark::Finished(Some(1)),
                crate::pty::Mark::PromptStart,
            ],
            "{:?}",
            String::from_utf8_lossy(&bytes)
        );
        assert!(scanner.marks_runs());
    }

    #[test]
    fn install_writes_once() {
        let home = tempfile::tempdir().unwrap();
        let dir = install(home.path()).unwrap();
        assert_eq!(dir, crate::paths::shell_dir(home.path()));
        let mtimes = |dir: &Path| -> Vec<std::time::SystemTime> {
            FILES
                .iter()
                .map(|(name, _)| std::fs::metadata(dir.join(name)).unwrap().modified().unwrap())
                .collect()
        };
        let first = mtimes(&dir);
        std::thread::sleep(std::time::Duration::from_millis(50));
        install(home.path()).unwrap();
        assert_eq!(mtimes(&dir), first);
        let zshrc = FILES.iter().find(|(name, _)| *name == "zsh/.zshrc").unwrap().1;
        assert_eq!(std::fs::read_to_string(dir.join("zsh/.zshrc")).unwrap(), zshrc);
    }
}
