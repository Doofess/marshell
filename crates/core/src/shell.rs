//! Shell integration: Marshell's own init scripts, which mark prompts and commands with OSC 133.
//! The scripts live in `~/.marshell/shell` and are loaded through the shell's command line or
//! environment. No user profile or rc file is ever written: each script loads the user's own
//! startup files itself, or runs after the shell has loaded them.

use crate::profiles::detect::{line_argv, posix_quote, powershell_quote};
use marshell_protocol::api::{IntegrationInfo, Profile};
use std::path::{Path, PathBuf};

/// Every file in the script folder, as (path under the folder, text). Built into the binary.
const FILES: [(&str, &str); 9] = [
    ("marshell.ps1", include_str!("../shell/marshell.ps1")),
    ("marshell.bash", include_str!("../shell/marshell.bash")),
    ("marshell.zsh", include_str!("../shell/marshell.zsh")),
    ("marshell.fish", include_str!("../shell/marshell.fish")),
    ("zsh/.zshenv", include_str!("../shell/zsh/.zshenv")),
    ("zsh/.zprofile", include_str!("../shell/zsh/.zprofile")),
    ("zsh/.zshrc", include_str!("../shell/zsh/.zshrc")),
    ("zsh/.zlogin", include_str!("../shell/zsh/.zlogin")),
    ("marshell-open", include_str!("../shell/marshell-open")),
];

const OFF: &str = "Shell integration is off for this profile.";
const OWN_ARGS: &str = "This command has its own arguments, so Marshell runs it as written.";
const NOT_WRITTEN: &str = "The integration scripts could not be written.";
const WSL_BASH: &str =
    "This bash may be WSL's launcher, which can't read Marshell's script. Use a WSL profile, or Git Bash's full path.";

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
    /// `MARSHELL_NONCE`, which the script reads and clears before anything else runs, and for WSL the `WSLENV` that
    /// lets it into the distro. Set after every other variable of the start.
    pub env: Vec<(String, String)>,
}

impl std::fmt::Debug for Nonce {
    // Never in a log or a panic message: the value is the whole of the check.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Nonce(..)")
    }
}

/// A new nonce, and the variables that carry it into a shell of `kind` (WSL's through `WSLENV`, after the person's own
/// entries). None for cmd.
fn nonce_for(kind: Kind, profile: &Profile, outer_env: &dyn Fn(&str) -> Option<String>) -> Option<Nonce> {
    if kind == Kind::Cmd {
        return None;
    }
    let name = marshell_protocol::brand::env_var("NONCE");
    let value = crate::auth::random_hex(16);
    let mut env = vec![(name.clone(), value.clone())];
    if kind == Kind::Wsl {
        // `/u`: only from Windows into the distro, never back out to a Windows program it starts.
        let own = env_or_outer(profile, "WSLENV", true, outer_env).unwrap_or_default();
        let own = own.trim_end_matches(':');
        let entry = format!("{name}/u");
        env.push((
            "WSLENV".into(),
            if own.is_empty() {
                entry
            } else {
                format!("{own}:{entry}")
            },
        ));
    }
    Some(Nonce { value, env })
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

/// The shell a profile runs and whether Marshell can integrate it. Err is the reason it can't.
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
        _ => return Err(format!("Marshell has no integration script for {name}.")),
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
fn may_be_wsl_launcher(exe: &str) -> bool {
    let path = exe.replace('/', "\\").to_lowercase();
    let full = path.as_bytes().get(1..3) == Some(b":\\".as_slice()) || path.starts_with("\\\\");
    !full
        || ["\\windows\\system32\\", "\\windows\\sysnative\\", "\\windowsapps\\"]
            .iter()
            .any(|d| path.contains(d))
}

/// The value of `name` in the profile's env, else in Marshell's own environment.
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

/// A `/bin/sh` script, run inside the distro, that starts the user's shell with the matching script. Its first act
/// takes the tab's nonce out of its environment; the shell's script then gets it on fd 9 (`MARSHELL_NONCE_FD`), so it is
/// never in the shell's own environment, which `/proc/<pid>/environ` keeps after an `unset` (review 4.3, #434).
fn wsl_dispatcher(dir: &Path) -> String {
    let win_dir = posix_quote(&dir.to_string_lossy());
    [
        r#"n=${MARSHELL_NONCE-}; unset MARSHELL_NONCE"#.to_string(),
        r#"s=${SHELL:-$(getent passwd "$(id -un)" | cut -d: -f7)}; s=${s:-/bin/sh}"#.to_string(),
        format!("d=$(wslpath -u {win_dir} 2>/dev/null) || d="),
        r#"[ -n "$d" ] || exec "$s" -l"#.to_string(),
        // A bare distro can't open an agent's sign-in page: Marshell's opener stands in for the missing one.
        r#"[ -z "${BROWSER:-}" ] && ! command -v wslview >/dev/null 2>&1 && ! command -v xdg-open >/dev/null 2>&1 && export BROWSER="$d/marshell-open""#.to_string(),
        r#"case "${s##*/}" in"#.to_string(),
        r#"bash) MARSHELL_NONCE_FD=9 MARSHELL_BASH_LOGIN=1 exec "$s" --init-file "$d/marshell.bash" -i ;;"#.to_string(),
        r#"zsh) MARSHELL_NONCE_FD=9 MARSHELL_USER_ZDOTDIR="${ZDOTDIR:-}" ZDOTDIR="$d/zsh" exec "$s" -l ;;"#.to_string(),
        r#"fish) MARSHELL_NONCE_FD=9 MARSHELL_FISH_SCRIPT="$d/marshell.fish" exec "$s" -l -C 'source $MARSHELL_FISH_SCRIPT' ;;"#
            .to_string(),
        // A shell with no script of Marshell's would never read it: it gets no descriptor.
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
            let path = powershell_quote(&dir.join("marshell.ps1").to_string_lossy());
            argv.extend([
                "-NoExit".into(),
                "-Command".into(),
                format!(". ([scriptblock]::Create([IO.File]::ReadAllText({path})))"),
            ]);
        }
        Kind::Cmd => env.push(("PROMPT".into(), cmd_prompt(profile, outer_env))),
        Kind::Bash => {
            if command[1..].iter().any(|a| a == "-l" || a == "--login") {
                env.push(("MARSHELL_BASH_LOGIN".into(), "1".into()));
            }
            argv = vec![
                command[0].clone(),
                "--init-file".into(),
                format!("{}/marshell.bash", slashed(dir)),
                "-i".into(),
            ];
        }
        Kind::Zsh => {
            let user = env_or_outer(profile, "ZDOTDIR", false, outer_env).unwrap_or_default();
            env.push(("ZDOTDIR".into(), format!("{}/zsh", slashed(dir))));
            env.push(("MARSHELL_USER_ZDOTDIR".into(), user));
        }
        Kind::Fish => {
            let path = format!("{}/marshell.fish", slashed(dir));
            argv.extend(["-C".into(), format!("source {}", posix_quote(&path))]);
        }
        Kind::Wsl => argv.extend(["--exec".into(), "/bin/sh".into(), "-c".into(), wsl_dispatcher(dir)]),
    }
    Applied {
        argv,
        env,
        nonce: nonce_for(kind, profile, outer_env),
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
        Kind::PowerShell => file("marshell.ps1"),
        Kind::Bash => file("marshell.bash"),
        Kind::Zsh => file("marshell.zsh"),
        Kind::Fish => file("marshell.fish"),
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
    use marshell_protocol::api::{Profile, ShellFamily};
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

    const DIR: &str = r"C:\Users\O'Brien Home\.marshell\shell";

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
        assert!(last.contains(r"'C:\Users\O''Brien Home\.marshell\shell"), "{last}");
        assert!(last.contains("marshell.ps1'"), "{last}");
        assert!(applied.env.is_empty());
    }

    #[test]
    fn powershell_with_unknown_args_runs_as_written() {
        let p = profile(&["powershell.exe", "-File", "x.ps1"], ShellFamily::PowerShell);
        assert_eq!(
            integrate(&p, Path::new(DIR), &no_env).unwrap_err(),
            "This command has its own arguments, so Marshell runs it as written."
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
                "C:/Users/O'Brien Home/.marshell/shell/marshell.bash",
                "-i"
            ]
        );
        assert_eq!(env_value(&applied, "MARSHELL_BASH_LOGIN"), Some("1"));
        let p = profile(&["C:/Program Files/Git/bin/bash.exe"], ShellFamily::Posix);
        let applied = integrate(&p, Path::new(DIR), &no_env).unwrap();
        assert_eq!(env_value(&applied, "MARSHELL_BASH_LOGIN"), None);
    }

    #[test]
    fn zsh_sets_zdotdir_and_keeps_user_one() {
        let p = profile(&["/bin/zsh", "-l"], ShellFamily::Posix);
        let outer = |name: &str| (name == "ZDOTDIR").then(|| "/home/me/.config/zsh".to_string());
        let applied = integrate(&p, Path::new("/home/me/.marshell/shell"), &outer).unwrap();
        assert_eq!(applied.argv, ["/bin/zsh", "-l"]);
        assert_eq!(env_value(&applied, "ZDOTDIR"), Some("/home/me/.marshell/shell/zsh"));
        assert_eq!(
            env_value(&applied, "MARSHELL_USER_ZDOTDIR"),
            Some("/home/me/.config/zsh")
        );
        let applied = integrate(&p, Path::new("/home/me/.marshell/shell"), &no_env).unwrap();
        assert_eq!(env_value(&applied, "MARSHELL_USER_ZDOTDIR"), Some(""));
    }

    #[test]
    fn fish_sources_with_c() {
        let p = profile(&["/usr/bin/fish", "-l"], ShellFamily::Posix);
        let applied = integrate(&p, Path::new("/home/o'b/.marshell/shell"), &no_env).unwrap();
        assert_eq!(
            applied.argv,
            [
                "/usr/bin/fish",
                "-l",
                "-C",
                r"source '/home/o'\''b/.marshell/shell/marshell.fish'"
            ]
        );
    }

    #[test]
    fn wsl_dispatcher_quotes_space_path() {
        let p = profile(&["wsl.exe", "-d", "Ubuntu"], ShellFamily::Wsl);
        let dir = r"C:\Users\Home Office\.marshell\shell";
        let applied = integrate(&p, Path::new(dir), &no_env).unwrap();
        assert_eq!(
            applied.argv[..6],
            ["wsl.exe", "-d", "Ubuntu", "--exec", "/bin/sh", "-c"]
        );
        let dispatcher = &applied.argv[6];
        assert!(
            dispatcher.contains(r"wslpath -u 'C:\Users\Home Office\.marshell\shell'"),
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
            .find(r#"export BROWSER="$d/marshell-open""#)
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
        let (_, text) = FILES.iter().find(|(name, _)| *name == "marshell-open").unwrap();
        assert!(text.starts_with("#!/bin/sh\n"));
        assert!(text.contains(r#"case "$1" in http://*|https://*) ;; *) exit 1 ;; esac"#));
        assert!(!text.contains('\r'));
        let home = tempfile::tempdir().unwrap();
        let dir = install(home.path()).unwrap();
        assert!(!std::fs::read(dir.join("marshell-open")).unwrap().contains(&b'\r'));
    }

    /// Windows isn't always on C:, so the opener asks for `%SystemRoot%` before it falls back to `C:\Windows`.
    #[test]
    fn the_opener_finds_windows_through_systemroot() {
        let (_, text) = FILES.iter().find(|(name, _)| *name == "marshell-open").unwrap();
        assert!(text.contains("%SystemRoot%"));
        assert!(!text.contains(r"'C:\Windows\System32\rundll32.exe'"));
    }

    #[test]
    fn unknown_shell_reason() {
        let p = profile(&["nu"], ShellFamily::Posix);
        assert_eq!(
            integrate(&p, Path::new(DIR), &no_env).unwrap_err(),
            "Marshell has no integration script for nu."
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
        assert!(info.script_path.unwrap().ends_with("marshell.ps1"));
    }

    /// #434: every shell Marshell has a script for but cmd gets a nonce of its own at each start, 32 hex characters, in
    /// `MARSHELL_NONCE` and never on the command line. cmd has no script to read one.
    #[test]
    fn each_start_of_a_scripted_shell_gets_its_own_nonce_in_the_environment() {
        let name = marshell_protocol::brand::env_var("NONCE");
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
    /// distro and never back out to a Windows program the distro starts. The person's own entries come first.
    #[test]
    fn wsl_adds_its_nonce_to_the_persons_own_wslenv() {
        let wslenv = |p: &Profile, outer: &dyn Fn(&str) -> Option<String>| {
            let applied = integrate(p, Path::new(DIR), outer).unwrap();
            let nonce = applied.nonce.unwrap();
            nonce.env.iter().find(|(k, _)| k == "WSLENV").map(|(_, v)| v.clone())
        };
        let mut p = profile(&["wsl.exe"], ShellFamily::Wsl);
        assert_eq!(wslenv(&p, &no_env).as_deref(), Some("MARSHELL_NONCE/u"));
        let outer = |name: &str| (name == "WSLENV").then(|| "USERPROFILE/p:GOPATH/l:".to_string());
        assert_eq!(
            wslenv(&p, &outer).as_deref(),
            Some("USERPROFILE/p:GOPATH/l:MARSHELL_NONCE/u")
        );
        p.env.push(("WslEnv".into(), "TERM_X/u".into()));
        assert_eq!(wslenv(&p, &outer).as_deref(), Some("TERM_X/u:MARSHELL_NONCE/u"));
        // No other shell touches WSLENV.
        let bash = profile(&[r"C:\Program Files\Git\bin\bash.exe"], ShellFamily::Posix);
        assert_eq!(wslenv(&bash, &outer), None);
    }

    /// Review 4.3: the dispatcher takes the nonce out of its environment before it starts anything, and hands it to the
    /// shell's script on fd 9, so the shell's `/proc/<pid>/environ` never holds it. Its text never holds the value.
    #[test]
    fn the_wsl_dispatcher_hands_the_nonce_over_on_a_file_descriptor() {
        let d = wsl_dispatcher(Path::new(DIR));
        let take = d.find(r#"n=${MARSHELL_NONCE-}; unset MARSHELL_NONCE"#).expect(&d);
        assert_eq!(take, 0, "{d}");
        assert!(d.trim_end().ends_with("esac 9<<EOF\n$n\nEOF"), "{d}");
        for shell in ["bash) ", "zsh) ", "fish) "] {
            let arm = &d[d.find(shell).unwrap()..];
            let arm = &arm[..arm.find(";;").unwrap()];
            assert!(arm.starts_with(&format!("{shell}MARSHELL_NONCE_FD=9 ")), "{arm}");
        }
        // A shell Marshell has no script for gets neither the flag nor the descriptor.
        assert!(d.contains(r#"*) exec "$s" -l 9<&- ;;"#), "{d}");
    }

    #[test]
    fn ps1_reports_the_command_line_before_c() {
        let ps1 = FILES.iter().find(|(name, _)| *name == "marshell.ps1").unwrap().1;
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
