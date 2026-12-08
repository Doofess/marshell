//! Which machine an `ssh` running in a tab connects to. The foreground watcher finds the first `ssh` in front of a
//! shell (`first_ssh`); its target is resolved once per process (`resolve`): with `ssh -G`, when nothing in the person's
//! SSH config would run a command for it, else from its own command line.
//!
//! Marshell never reads keys, credentials or `known_hosts`: a config file named like one is never opened, and only
//! `user`, `hostname` and `port` are kept from what `ssh -G` prints.

use marshell_protocol::api::SshTarget;

/// OpenSSH's options that take a value (`ssh.c`'s getopt string), attached (`-p22`) or as the next word.
const WITH_VALUE: &str = "BbcDEeFIiJLlmOoPpQRSWw";
/// Its options that take none. Any other letter is an option ssh refuses, so the line is not read further.
const FLAGS: &str = "46AaCfGgKkMNnqsTtVvXxYy";

/// What an `ssh` command line says, read as ssh reads it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Command {
    /// The destination's user, host and port, with `-l` and `-p`: the first of each that ssh takes. None when no
    /// destination can be read.
    pub target: Option<SshTarget>,
    /// Whether it opens a shell on the other machine: no remote command, no tunnel, subsystem, control or query mode
    /// (`-N`, `-W`, `-s`, `-O`, `-G`, `-V`, `-Q`), unless `-t` asks for a terminal anyway. `git push`, `scp` and
    /// `rsync` run an `ssh` with a command, which is not one.
    pub interactive: bool,
    /// The last `-F` (the one ssh reads), when one is given.
    pub config: Option<String>,
    /// The words `ssh -G` needs to resolve the same target: each `-l`, `-p`, `-o` and `-J` with its value, and the
    /// destination (after `--` when it came after one), in the order given, since ssh keeps the first user and port it
    /// reads. Never `-F`, a key or a log file.
    pub resolve: Vec<String>,
}

/// Reads an `ssh` command line, its program first. Options may come after the destination, as ssh reads them; `--`
/// ends them, and the first word after the destination that is not an option starts the remote command.
pub(crate) fn command_of(argv: &[String]) -> Command {
    let mut out = Command::default();
    // ssh keeps the first user and port it reads, in the order it reads them: an `-l` or `-p`, or the destination's own.
    let (mut user, mut port, mut host): (Option<String>, Option<u16>, Option<String>) = (None, None, None);
    let (mut has_command, mut forced_tty, mut no_shell, mut destination) = (false, false, false, false);
    let mut words = argv.iter().skip(1);
    let mut options_done = false;
    while let Some(word) = words.next() {
        if !options_done && word == "--" {
            options_done = true;
            continue;
        }
        let Some(letters) = word.strip_prefix('-').filter(|l| !options_done && !l.is_empty()) else {
            if destination {
                has_command = true;
                break;
            }
            destination = true;
            if options_done {
                out.resolve.push("--".into());
            }
            out.resolve.push(word.clone());
            let (dest_user, dest_host, dest_port) = split_destination(word);
            user = user.or(dest_user);
            port = port.or(dest_port);
            host = dest_host;
            continue;
        };
        for (at, letter) in letters.char_indices() {
            if WITH_VALUE.contains(letter) {
                let attached = &letters[at + letter.len_utf8()..];
                let value = if attached.is_empty() {
                    match words.next() {
                        Some(next) => next.clone(),
                        None => break,
                    }
                } else {
                    attached.to_string()
                };
                match letter {
                    'l' if user.is_none() => user = Some(value.clone()),
                    'p' if port.is_none() => port = value.parse().ok(),
                    'F' => out.config = Some(value.clone()),
                    'W' | 'O' | 'Q' => no_shell = true,
                    _ => {}
                }
                if matches!(letter, 'l' | 'p' | 'o' | 'J') {
                    out.resolve.push(format!("-{letter}"));
                    out.resolve.push(value);
                }
                break;
            }
            if !FLAGS.contains(letter) {
                return out;
            }
            match letter {
                't' => forced_tty = true,
                'N' | 's' | 'G' | 'V' => no_shell = true,
                _ => {}
            }
        }
    }
    out.interactive = destination && !no_shell && (!has_command || forced_tty);
    out.target = host.filter(|h| !h.is_empty()).map(|host| SshTarget {
        user: user.filter(|u| !u.is_empty()),
        host,
        port,
    });
    out
}

/// The `ssh` a tab's shell runs in front of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SshProcess {
    /// The process: `ssh` itself, or the `wsl.exe` that runs it in a distro.
    pub pid: u32,
    /// The `ssh` words, its program first: the process's own, or the ones after `wsl.exe`'s options.
    pub argv: Vec<String>,
    /// What they say.
    pub command: Command,
    /// Started by `wsl.exe`: the `ssh` runs in a distro, out of the Windows process list's sight.
    pub wsl: bool,
}

/// The first `ssh` in a shell's foreground chain (`(pid, program name)`, outermost first), read from its own command
/// line (`argv(at)`): an `ssh` program (`is_ssh`), or a `wsl.exe` whose command is `ssh`. Only the first counts: with
/// `-J` the `ssh` below it is the jump host's helper. None when there is none, when the first one's command line can't be
/// read, and when it opens no remote shell (`Command::interactive`): `git push`'s `ssh` is not a remote tab.
pub(crate) fn first_ssh(
    chain: &[(u32, String)],
    is_ssh: &dyn Fn(&str) -> bool,
    mut argv: impl FnMut(usize) -> Option<Vec<String>>,
) -> Option<SshProcess> {
    for (at, (pid, name)) in chain.iter().enumerate() {
        let (words, wsl) = if is_ssh(name) {
            (argv(at)?, false)
        } else if name == "wsl" {
            let Some(words) = argv(at).and_then(|line| wsl_command(&line)) else {
                continue;
            };
            let program = words.first()?.rsplit('/').next().unwrap_or_default().to_string();
            if !is_ssh(&program) {
                continue;
            }
            (words, true)
        } else {
            continue;
        };
        let command = command_of(&words);
        return command.interactive.then_some(SshProcess {
            pid: *pid,
            argv: words,
            command,
            wsl,
        });
    }
    None
}

/// The Linux command a `wsl.exe` command line runs: the words after its options, `--`, `-e` or `--exec`. None for one
/// that runs the distro's shell, and for an option this doesn't know (it could take a value).
fn wsl_command(argv: &[String]) -> Option<Vec<String>> {
    let mut words = argv.iter().skip(1);
    while let Some(word) = words.next() {
        match word.as_str() {
            "--" | "-e" | "--exec" => break,
            "-d" | "--distribution" | "-u" | "--user" | "--cd" | "--shell-type" => {
                words.next()?;
            }
            "--system" => {}
            option if option.starts_with('-') => {
                let known = ["--distribution=", "--user=", "--cd=", "--shell-type="];
                if !known.iter().any(|k| option.starts_with(k)) {
                    return None;
                }
            }
            _ => return Some(std::iter::once(word).chain(words).cloned().collect()),
        }
    }
    let command: Vec<String> = words.cloned().collect();
    (!command.is_empty()).then_some(command)
}

/// How long `ssh -G` may take. It reads files and may look a name up; it never connects.
const RESOLVE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);
/// More than `ssh -G` ever prints.
const MAX_G_BYTES: usize = 64 * 1024;

/// How a target is resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Plan {
    /// Ask `ssh -G`: with `-F` and the config the command named (`Some`: one Marshell read and found clean, or `none`),
    /// else (`None`) reading the configs ssh reads by itself, the person's and the system-wide one, which Marshell read
    /// and found clean, so it shows the user, host and port the login really gets.
    Ask(Option<std::ffi::OsString>),
    /// Read the command line: `ssh -G` could run a command, or read something Marshell couldn't check.
    CommandLine,
}

/// Whether `ssh -G` may resolve `command`'s target, and how. It may only when Marshell has read every file it would read
/// and none would run a command (`scan_config`): the config of the command's last `-F`, given in full; else `home`'s
/// `.ssh/config` and `system`, the system-wide config the running ssh reads (`system_config`; None when that isn't
/// known), each with what it includes, either of them absent. An `ssh` in a WSL distro is read from its command line:
/// its config is the distro's, which Marshell doesn't read.
pub(crate) fn plan(
    command: &Command,
    wsl: bool,
    home: Option<&std::path::Path>,
    system: Option<&std::path::Path>,
) -> Plan {
    let Some(home) = home.filter(|_| !wsl) else {
        return Plan::CommandLine;
    };
    // ssh refuses these on its command line, but never let one through to a config it reads.
    let options = command.resolve.windows(2).filter(|pair| pair[0] == "-o");
    if options.map(|pair| &pair[1]).any(|value| {
        may_match_exec(value) || keyword_of(value).is_none_or(|(keyword, _)| keyword.eq_ignore_ascii_case("include"))
    }) {
        return Plan::CommandLine;
    }
    match command.config.as_deref() {
        Some("none") => Plan::Ask(Some("none".into())),
        // ssh reads that file alone, as a user config.
        Some(given) if std::path::Path::new(given).is_absolute() => {
            let config = std::path::PathBuf::from(given);
            match scan_config(&config, Origin::User(home)) {
                Scan::Clean => Plan::Ask(Some(config.into_os_string())),
                Scan::Absent | Scan::Unsure => Plan::CommandLine,
            }
        }
        Some(_) => Plan::CommandLine,
        None => {
            let Some(system) = system else {
                return Plan::CommandLine;
            };
            let read = |scan| matches!(scan, Scan::Clean | Scan::Absent);
            let user = home.join(".ssh").join("config");
            let folder = system.parent().unwrap_or(system);
            if read(scan_config(&user, Origin::User(home))) && read(scan_config(system, Origin::System(folder))) {
                Plan::Ask(None)
            } else {
                Plan::CommandLine
            }
        }
    }
}

/// The system-wide config the `ssh` at `image` reads when no `-F` is given. Windows OpenSSH reads
/// `%ProgramData%\ssh\ssh_config` (`program_data`; Microsoft Learn, "OpenSSH Server configuration for Windows Server
/// and Windows"). An MSYS2 build (Git for Windows' `usr\bin\ssh.exe`, beside `msys-2.0.dll`) or a Cygwin one (beside
/// `cygwin1.dll`) reads OpenSSH's `/etc/ssh/ssh_config`, which is `etc\ssh\ssh_config` under the installation folder,
/// the root of its file system (MSYS2's "MSYS2 introduction"). Elsewhere, `/etc/ssh/ssh_config`. None when the folder
/// can't be placed: then ssh may read a file Marshell doesn't know.
pub(crate) fn system_config(
    image: &std::path::Path,
    program_data: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    if !cfg!(windows) {
        return Some(std::path::PathBuf::from("/etc/ssh/ssh_config"));
    }
    let dir = image.parent()?;
    if ["msys-2.0.dll", "cygwin1.dll"]
        .iter()
        .any(|dll| dir.join(dll).is_file())
    {
        // `<root>\usr\bin` or `<root>\bin`.
        let is = |path: &std::path::Path, name: &str| path.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name));
        if !is(dir, "bin") {
            return None;
        }
        let mut root = dir.parent()?;
        if is(root, "usr") {
            root = root.parent()?;
        }
        return Some(root.join("etc").join("ssh").join("ssh_config"));
    }
    Some(program_data?.join("ssh").join("ssh_config"))
}

/// The target `ssh -G` printed: its `user`, `hostname` and `port` lines, and nothing else of what it printed. None
/// without a host that can be shown (`osc133::is_clean`); a user that can't be shown is left out.
fn target_of_g(printed: &str) -> Option<SshTarget> {
    let value = |key: &str| {
        printed.lines().find_map(|line| {
            let (k, v) = line.trim_end_matches('\r').split_once(' ')?;
            (k == key).then(|| v.to_string())
        })
    };
    clean_target(SshTarget {
        user: value("user"),
        host: value("hostname")?,
        port: value("port").and_then(|p| p.parse().ok()),
    })
}

/// The target with a user and host that can be shown: a host that can't is no target, a user that can't is left out.
fn clean_target(target: SshTarget) -> Option<SshTarget> {
    let shown = |text: &str| !text.is_empty() && crate::pty::osc133::is_clean(text);
    shown(&target.host).then(|| SshTarget {
        user: target.user.filter(|u| shown(u)),
        ..target
    })
}

/// `found`'s target, once per process: what `ssh -G` resolves when `plan` lets it run (from `image`, the running ssh's
/// own program, with `home` as its home, so it reads what Marshell read; `program_data` places Windows OpenSSH's
/// system-wide config), else the command line's. Blocking, for up to `RESOLVE_TIMEOUT`.
pub(crate) fn resolve(
    found: &SshProcess,
    image: Option<&std::path::Path>,
    home: Option<&std::path::Path>,
    program_data: Option<&std::path::Path>,
) -> Option<SshTarget> {
    let from_line = || found.command.target.clone().and_then(clean_target);
    let Some(image) = image else {
        return from_line();
    };
    let system = system_config(image, program_data);
    let (Plan::Ask(config), Some(home)) = (plan(&found.command, found.wsl, home, system.as_deref()), home) else {
        return from_line();
    };
    let mut cmd = std::process::Command::new(image);
    cmd.arg("-G");
    if let Some(config) = config {
        cmd.arg("-F").arg(config);
    }
    cmd.args(&found.command.resolve);
    // Its home is the one Marshell read the config in: a `~` or relative Include resolves there (both Windows
    // OpenSSH and Git's ssh follow these).
    cmd.env("HOME", home).env("USERPROFILE", home);
    match crate::agents::run_bounded_with(cmd, RESOLVE_TIMEOUT, None, MAX_G_BYTES) {
        crate::agents::Bounded::Done(0, stdout, _) => target_of_g(&String::from_utf8_lossy(&stdout)).or_else(from_line),
        _ => from_line(),
    }
}

/// What a config file and the files it includes hold, as far as `ssh -G` is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scan {
    /// There is no such file.
    Absent,
    /// Nothing in it would run a command, and every file it includes was read.
    Clean,
    /// A `Match exec` (which `ssh -G` runs), or something Marshell can't follow exactly as ssh would: an Include it can't
    /// resolve, one that reaches a key, a directory or too many files, a file too large or one it can't read.
    Unsure,
}

/// OpenSSH's deepest Include (`READCONF_MAX_DEPTH`).
const MAX_DEPTH: usize = 16;
/// More files than any real config has.
const MAX_FILES: usize = 64;
/// Larger than any real config file.
const MAX_FILE_BYTES: u64 = 256 * 1024;

/// Where the Include paths of a config, and of every file it includes, resolve, as ssh's `readconf` resolves them.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Origin<'a> {
    /// A user config (`~/.ssh/config`, or the one `-F` names): `~/` and relative paths in this home's `.ssh` folder
    /// (the run of `ssh -G` is given that home, `resolve`).
    User(&'a std::path::Path),
    /// The system-wide config: relative paths in this folder, its own (ssh's `SSHDIR`). ssh refuses a `~` path there.
    System(&'a std::path::Path),
}

/// Reads `file`, a config as ssh reads it from `origin`, and every file it includes, for a `Match exec`. Never opens a
/// file named like a key or `known_hosts`.
pub(crate) fn scan_config(file: &std::path::Path, origin: Origin) -> Scan {
    match std::fs::metadata(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Scan::Absent,
        _ => {}
    }
    let mut files = 0;
    match scan_file(file, origin, 0, &mut files) {
        Ok(()) => Scan::Clean,
        Err(()) => Scan::Unsure,
    }
}

/// One file of a config, then each it includes. `Err` is unsure.
fn scan_file(file: &std::path::Path, origin: Origin, depth: usize, files: &mut usize) -> Result<(), ()> {
    *files += 1;
    if depth > MAX_DEPTH || *files > MAX_FILES || like_a_key(file) {
        return Err(());
    }
    let meta = match std::fs::metadata(file) {
        Ok(meta) => meta,
        // An Include of a file that isn't there is skipped, by ssh too.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && depth > 0 => return Ok(()),
        Err(_) => return Err(()),
    };
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return Err(());
    }
    let text = std::fs::read(file).map_err(|_| ())?;
    for line in String::from_utf8_lossy(&text).lines() {
        if may_match_exec(line) {
            return Err(());
        }
        let Some((keyword, rest)) = keyword_of(line) else {
            continue;
        };
        if keyword.eq_ignore_ascii_case("include") {
            for pattern in include_words(rest)? {
                for path in include_paths(&pattern, origin)? {
                    scan_file(&path, origin, depth + 1, files)?;
                }
            }
        }
    }
    Ok(())
}

/// The white space `strdelim` skips.
const CONFIG_SPACE: [char; 4] = [' ', '\t', '\r', '\n'];

/// Whether a config line may be a `Match` with an `exec`, however its words are quoted or escaped: with every quote and
/// backslash taken out, it starts with `match` (past white space and `=`) and holds `exec` anywhere. More than ssh
/// would read as one (a host named `exec-box` too, which only costs `ssh -G`), never less: each word ssh makes of the
/// line is a run of its characters with only quotes and backslashes taken out.
fn may_match_exec(line: &str) -> bool {
    let bare: String = line
        .chars()
        .filter(|c| !matches!(c, '"' | '\'' | '\\'))
        .collect::<String>()
        .to_ascii_lowercase();
    let bare = bare.trim_start_matches(|c: char| CONFIG_SPACE.contains(&c) || c == '=');
    bare.starts_with("match") && bare.contains("exec")
}

/// A config line's keyword and the rest of the line, as ssh's `readconf` takes them: the first word by `strdelim` (a
/// second one when the first is empty). None for a comment, an empty line, and a line ssh skips (an unclosed quote in
/// its keyword).
fn keyword_of(line: &str) -> Option<(String, &str)> {
    let (mut keyword, mut rest) = strdelim(line)?;
    if keyword.is_empty() {
        (keyword, rest) = strdelim(rest)?;
    }
    (!keyword.is_empty() && !keyword.starts_with('#')).then_some((keyword, rest))
}

/// OpenSSH's `strdelim`: the next word, ended by white space, a double quote or one `=` (which may have white space
/// around it), and the text after it. A word that starts a double quote runs to the next one, with both removed.
/// None for a quote that isn't closed.
fn strdelim(text: &str) -> Option<(String, &str)> {
    let Some(at) = text.find(|c: char| CONFIG_SPACE.contains(&c) || c == '"' || c == '=') else {
        return Some((text.to_string(), ""));
    };
    fn trim(s: &str) -> &str {
        s.trim_start_matches(CONFIG_SPACE)
    }
    let after = &text[at + 1..];
    if text[at..].starts_with('"') {
        let close = after.find('"')?;
        return Some((format!("{}{}", &text[..at], &after[..close]), trim(&after[close + 1..])));
    }
    let mut rest = trim(after);
    // One `=` may follow white space, unless the word already ended at one.
    if !text[at..].starts_with('=')
        && let Some(past) = rest.strip_prefix('=')
    {
        rest = trim(past);
    }
    Some((text[..at].to_string(), rest))
}

/// The paths an Include line's arguments name, split both ways an OpenSSH may split them: by `argv_split` (8.7 on:
/// single and double quotes; `\'`, `\"`, `\\` and, outside quotes, `\ ` escapes; any other backslash kept; a `#` that
/// starts a word ends the line), and by `strdelim` (before 8.7, still Windows 10's). Both sets are scanned: whichever
/// ssh runs, it reads no file Marshell didn't. `Err` for a quote `argv_split` can't close, which ssh refuses.
fn include_words(rest: &str) -> Result<Vec<String>, ()> {
    let mut words = argv_split(rest)?;
    let mut text = rest;
    while let Some((word, next)) = strdelim(text) {
        if word.is_empty() {
            break;
        }
        if !words.contains(&word) {
            words.push(word);
        }
        text = next;
    }
    Ok(words)
}

/// OpenSSH's `argv_split` with `terminate_on_comment`. `Err` for an unclosed quote.
fn argv_split(text: &str) -> Result<Vec<String>, ()> {
    let mut words = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        while chars.next_if(|c| matches!(c, ' ' | '\t')).is_some() {}
        match chars.peek() {
            None | Some('#') => return Ok(words),
            Some(_) => {}
        }
        let (mut word, mut quote) = (String::new(), None);
        while let Some(&c) = chars.peek() {
            if quote.is_none() && matches!(c, ' ' | '\t') {
                break;
            }
            chars.next();
            match c {
                '\\' => match chars.peek() {
                    Some(&next @ ('\'' | '"' | '\\')) => {
                        chars.next();
                        word.push(next);
                    }
                    Some(' ') if quote.is_none() => {
                        chars.next();
                        word.push(' ');
                    }
                    _ => word.push('\\'),
                },
                '"' | '\'' if quote.is_none() => quote = Some(c),
                c if quote == Some(c) => quote = None,
                c => word.push(c),
            }
        }
        if quote.is_some() {
            return Err(());
        }
        words.push(word);
    }
}

/// The files an Include pattern names, as ssh resolves it in a config from `origin`: `~/` in a user config's home, a
/// relative path in its origin's folder, an absolute drive path as it is, a glob in any part expanded. `Err` for what
/// ssh may resolve otherwise, or refuses: an environment variable or a `%` token, another user's `~`, a `~` in the
/// system-wide config, a network path and a path from the root of no drive (an MSYS2 ssh's `/etc/...` among them).
fn include_paths(pattern: &str, origin: Origin) -> Result<Vec<std::path::PathBuf>, ()> {
    if pattern.contains(['$', '%']) {
        return Err(());
    }
    let (home, folder) = match origin {
        Origin::User(home) => (Some(home), home.join(".ssh")),
        Origin::System(folder) => (None, folder.to_path_buf()),
    };
    let path = if let Some(rest) = pattern.strip_prefix("~/").or_else(|| pattern.strip_prefix("~\\")) {
        home.ok_or(())?.join(rest)
    } else if pattern.starts_with('~') || (cfg!(windows) && pattern.starts_with(['/', '\\'])) {
        return Err(());
    } else {
        let path = std::path::PathBuf::from(pattern);
        if path.is_absolute() {
            path
        } else if path.has_root()
            || path
                .components()
                .next()
                .is_some_and(|c| matches!(c, std::path::Component::Prefix(_)))
        {
            // `C:x` or a root with no drive: not one place.
            return Err(());
        } else {
            folder.join(path)
        }
    };
    expand(&path)
}

/// `path` with each part holding `*`, `?` or `[` matched against the folder above it: every match (a superset of what
/// ssh's glob finds, never less). A folder that isn't there matches nothing; one that can't be listed is `Err`.
fn expand(path: &std::path::Path) -> Result<Vec<std::path::PathBuf>, ()> {
    let mut found = vec![std::path::PathBuf::new()];
    for part in path.components() {
        let text = part.as_os_str().to_string_lossy();
        if !text.contains(['*', '?', '[']) {
            found.iter_mut().for_each(|p| p.push(part.as_os_str()));
            continue;
        }
        let glob = globset::GlobBuilder::new(&text)
            .case_insensitive(cfg!(windows))
            .literal_separator(true)
            .build()
            .map_err(|_| ())?
            .compile_matcher();
        let mut next = Vec::new();
        for dir in &found {
            let entries = match std::fs::read_dir(dir) {
                Ok(entries) => entries,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Err(()),
            };
            for entry in entries {
                let name = entry.map_err(|_| ())?.file_name();
                if glob.is_match(&name) {
                    next.push(dir.join(name));
                }
            }
        }
        found = next;
    }
    Ok(found)
}

/// A file name a key, a certificate or `known_hosts` goes by: never opened.
fn like_a_key(path: &std::path::Path) -> bool {
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_lowercase()) else {
        return true;
    };
    name.starts_with("id_")
        || name.starts_with("known_hosts")
        || name.starts_with("authorized_keys")
        || [".pem", ".key", ".ppk", ".pub", ".p12", ".pfx"]
            .iter()
            .any(|end| name.ends_with(end))
}

/// A destination's user, host and port: `ssh://[user@]host[:port]` (an IPv6 host in brackets), or `[user@]host`. The
/// last `@` ends the user.
fn split_destination(destination: &str) -> (Option<String>, Option<String>, Option<u16>) {
    let Some(rest) = destination.strip_prefix("ssh://") else {
        return match destination.rsplit_once('@') {
            Some((user, host)) => (Some(user.to_string()), Some(host.to_string()), None),
            None => (None, Some(destination.to_string()), None),
        };
    };
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let (user, hostport) = match rest.rsplit_once('@') {
        Some((user, hostport)) => (Some(user.to_string()), hostport),
        None => (None, rest),
    };
    let (host, port) = if let Some(bracketed) = hostport.strip_prefix('[') {
        match bracketed.split_once(']') {
            Some((host, tail)) => (host, tail.strip_prefix(':')),
            None => return (user, None, None),
        }
    } else {
        match hostport.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (hostport, None),
        }
    };
    let port = match port {
        Some(text) => match text.parse() {
            Ok(port) => Some(port),
            Err(_) => return (user, None, None),
        },
        None => None,
    };
    (user, Some(host.to_string()), port)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    /// A scratch home with `.ssh/config` holding `config`, and the other files in `.ssh` given as (name, text).
    fn home_with(config: Option<&str>, others: &[(&str, &str)]) -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        let ssh = home.path().join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        if let Some(config) = config {
            std::fs::write(ssh.join("config"), config).unwrap();
        }
        for (name, text) in others {
            let path = ssh.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        home
    }

    fn scan_of(home: &tempfile::TempDir) -> Scan {
        scan_config(&home.path().join(".ssh").join("config"), Origin::User(home.path()))
    }

    #[test]
    fn a_config_with_no_match_exec_anywhere_is_clean_and_a_missing_one_is_absent() {
        let home = home_with(
            Some("Host box\n  HostName 192.0.2.20\n  User rotem\nInclude conf.d/*.conf\nInclude ~/.ssh/extra\n"),
            &[
                (
                    "conf.d/a.conf",
                    "Host a\n  Port 2222\n# Match exec \"x\" in a comment\n",
                ),
                ("conf.d/b.conf", "Match host *.lan user bob\n  User alice\n"),
                ("extra", "Host *\n  ServerAliveInterval 30\n"),
            ],
        );
        assert_eq!(scan_of(&home), Scan::Clean);
        assert_eq!(scan_of(&home_with(None, &[])), Scan::Absent);
        // An Include that matches nothing is fine: ssh skips it too.
        let home = home_with(Some("Include nothing-here/*\nInclude gone.conf\n"), &[]);
        assert_eq!(scan_of(&home), Scan::Clean);
    }

    /// Story 30: a `Match exec` anywhere ssh would read, in any spelling, means `ssh -G` is never run.
    #[test]
    fn a_match_exec_in_the_config_or_any_file_it_includes_is_found() {
        for line in [
            "Match exec \"cmd /c whoami\"",
            "match EXEC true",
            "Match !exec \"test -f x\"",
            "Match host box exec=\"true\"",
            "Match=exec true",
            "  Match \"exec\" true",
            "Match canonical all exec true",
            // ssh (8.7 on) also takes single quotes and backslash escapes in a Match line's words.
            "Match !'exec' \"true\"",
            "Match host box 'exec' true",
            "Match \"ex\"ec true",
            "\"Match\" exec true",
            "=Match exec true",
            "Match ex'ec' true",
        ] {
            assert_eq!(scan_of(&home_with(Some(line), &[])), Scan::Unsure, "{line}");
            // In an included file, at any depth, by a relative path, a ~ path or a glob.
            let nested = home_with(
                Some("Include one.conf\n"),
                &[("one.conf", "Include ~/.ssh/deep/*\n"), ("deep/two.conf", line)],
            );
            assert_eq!(scan_of(&nested), Scan::Unsure, "{line} nested");
        }
    }

    /// An Include path is read as ssh (8.7 on) splits it (`argv_split`): single and double quotes, `\ `, `\\`, `\'` and
    /// `\"` escapes, and any other backslash kept, as a Windows path needs. Each spelling still reaches the file.
    #[test]
    fn an_include_is_followed_however_its_path_is_quoted_or_escaped() {
        let exec = "Match exec \"cmd /c whoami\"\n";
        for include in [
            "Include 'conf.d/*'",
            "Include \"conf.d/*\"",
            "Include conf.d/'a.conf'",
            r"Include ~/.ssh/Home\ Office/x.conf",
            "Include 'Home Office/x.conf'",
            "Include=\"Home Office/x.conf\"",
        ] {
            let home = home_with(Some(include), &[("conf.d/a.conf", exec), ("Home Office/x.conf", exec)]);
            assert_eq!(scan_of(&home), Scan::Unsure, "{include}");
        }
        // A Windows path, whose backslashes ssh keeps unless one escapes a space, a quote or another backslash. (A
        // temporary folder's path may hold a space, as this PC's does.)
        let home = home_with(None, &[("Home Office/x.conf", exec)]);
        let target = home.path().join(".ssh").join("Home Office").join("x.conf");
        let plain = target.display().to_string();
        for include in [
            format!("Include {}", plain.replace(' ', r"\ ")),
            format!("Include \"{plain}\""),
            format!("Include '{plain}'"),
            format!("Include \"{}\"", plain.replace('\\', r"\\")),
        ] {
            std::fs::write(home.path().join(".ssh").join("config"), &include).unwrap();
            assert_eq!(scan_of(&home), Scan::Unsure, "{include}");
        }
        // A quote ssh can't close is a line it refuses: nothing says what it would read.
        let home = home_with(Some("Include \"conf.d/a.conf\n"), &[("conf.d/a.conf", "Host a\n")]);
        assert_eq!(scan_of(&home), Scan::Unsure);
    }

    /// What Marshell can't be sure ssh reads the same way counts as unsure, so `ssh -G` is not run.
    #[test]
    fn an_include_marshell_cannot_follow_exactly_is_unsure() {
        for include in [
            "Include $HOME/x.conf",
            "Include ${HOME}/x.conf",
            "Include %d/.ssh/x.conf",
            "Include ~root/x.conf",
            r"Include \\server\share\x.conf",
            "Include //server/share/x.conf",
            "Include /etc/ssh/x.conf",
        ] {
            assert_eq!(scan_of(&home_with(Some(include), &[])), Scan::Unsure, "{include}");
        }
        // A file that includes itself goes deeper than ssh allows.
        assert_eq!(scan_of(&home_with(Some("Include config\n"), &[])), Scan::Unsure);
        // A directory is not a config file.
        let home = home_with(Some("Include conf.d\n"), &[("conf.d/a.conf", "Host a\n")]);
        assert_eq!(scan_of(&home), Scan::Unsure);
        // A file larger than any config is not read.
        let big = format!("Host a\n{}", "# padding\n".repeat(40_000));
        assert_eq!(scan_of(&home_with(Some(&big), &[])), Scan::Unsure);
    }

    /// An Include whose glob reaches a key or `known_hosts` would have Marshell open it: it never does, and runs no
    /// `ssh -G` either.
    #[test]
    fn an_include_that_reaches_a_key_or_known_hosts_opens_nothing() {
        for name in [
            "id_ed25519",
            "id_rsa.pub",
            "work.pem",
            "deploy.key",
            "putty.ppk",
            "known_hosts",
            "known_hosts.old",
            "authorized_keys",
        ] {
            let key = format!("keys/{name}");
            let home = home_with(Some("Include ~/.ssh/keys/*\n"), &[(&key, "secret")]);
            assert_eq!(scan_of(&home), Scan::Unsure, "{name}");
            let home = home_with(Some(&format!("Include keys/{name}\n")), &[(&key, "secret")]);
            assert_eq!(scan_of(&home), Scan::Unsure, "{name}");
        }
        // The same glob over config files only is clean.
        let home = home_with(Some("Include ~/.ssh/keys/*\n"), &[("keys/hosts.conf", "Host a\n")]);
        assert_eq!(scan_of(&home), Scan::Clean);
    }

    fn target(user: Option<&str>, host: &str, port: Option<u16>) -> SshTarget {
        SshTarget {
            user: user.map(str::to_string),
            host: host.into(),
            port,
        }
    }

    #[test]
    fn the_command_line_names_its_destination_past_every_option() {
        for (line, expected) in [
            ("ssh box", target(None, "box", None)),
            ("ssh me@box", target(Some("me"), "box", None)),
            ("ssh -p 2222 me@box", target(Some("me"), "box", Some(2222))),
            ("ssh -p2222 -l alice box", target(Some("alice"), "box", Some(2222))),
            // An option that takes a value never names the destination, attached or not.
            (
                "ssh -i key -o User=x -J jumper@bastion -L 8080:localhost:80 -F cfg box",
                target(None, "box", None),
            ),
            ("ssh -4vA -ikey box", target(None, "box", None)),
            (
                "ssh ssh://bob@host.lan:2200",
                target(Some("bob"), "host.lan", Some(2200)),
            ),
            ("ssh ssh://[::1]:22", target(None, "::1", Some(22))),
            // Options may follow the destination, as ssh reads them.
            ("ssh box -p 99 -l carol", target(Some("carol"), "box", Some(99))),
            // ssh takes the first user and port it reads, in the order they come: a destination's before a later
            // `-l` or `-p`, an earlier `-l` or `-p` before the destination's.
            ("ssh me@box -l carol", target(Some("me"), "box", None)),
            ("ssh -l carol me@box", target(Some("carol"), "box", None)),
            ("ssh -l carol -l dave box", target(Some("carol"), "box", None)),
            (
                "ssh ssh://me@box:2200 -p 22 -l carol",
                target(Some("me"), "box", Some(2200)),
            ),
            ("ssh -p 22 ssh://me@box:2200", target(Some("me"), "box", Some(22))),
            ("ssh -- me@box", target(Some("me"), "box", None)),
            // The last @ separates the user.
            ("ssh first@last@box", target(Some("first@last"), "box", None)),
            ("ssh.exe box", target(None, "box", None)),
        ] {
            assert_eq!(command_of(&words(line)).target, Some(expected), "{line}");
        }
        for line in ["ssh", "ssh -p 22", "ssh -l", "ssh @", "ssh me@", "ssh ssh://"] {
            assert_eq!(command_of(&words(line)).target, None, "{line}");
        }
    }

    /// Only an `ssh` that opens a shell on the other machine makes the tab remote. `git push`, `scp`, `rsync` and a
    /// one-off command run one with a command, and a tunnel or a control command has no shell.
    #[test]
    fn only_an_ssh_that_opens_a_remote_shell_is_interactive() {
        for line in [
            "ssh box",
            "ssh -p 22 -i key me@box",
            "ssh -t box htop",
            "ssh -tt box tmux attach",
            "ssh box -t top",
            "ssh -J jumper@bastion me@box",
        ] {
            assert!(command_of(&words(line)).interactive, "{line}");
        }
        for line in [
            // git's own shape, and scp's and sftp's.
            "ssh -o SendEnv=GIT_PROTOCOL git@github.com git-upload-pack 'x'",
            "ssh -x -oPermitLocalCommand=no -oClearAllForwardings=yes -oRemoteCommand=none -oRequestTTY=no -oForwardAgent=no -l me -s -- box sftp",
            "ssh box rsync --server -vlogDtpre.iLsfxCIvu . /srv",
            "ssh box ls",
            "ssh -N -L 8080:localhost:80 box",
            "ssh -W box:22 bastion",
            "ssh -O check box",
            "ssh -G box",
            "ssh -V",
            "ssh -Q cipher",
            "ssh",
            // An option ssh doesn't know ends the reading.
            "ssh -% box",
        ] {
            assert!(!command_of(&words(line)).interactive, "{line}");
        }
    }

    fn chain(items: &[(u32, &str)]) -> Vec<(u32, String)> {
        items.iter().map(|(pid, name)| (*pid, name.to_string())).collect()
    }

    /// The process lines a test chain's processes were started with, by pid.
    fn lines<'a>(
        chain: &'a [(u32, String)],
        lines: &'a [(u32, &'a str)],
    ) -> impl FnMut(usize) -> Option<Vec<String>> + 'a {
        move |at| {
            let pid = chain.get(at)?.0;
            lines.iter().find(|(p, _)| *p == pid).map(|(_, line)| words(line))
        }
    }

    #[test]
    fn the_first_ssh_in_front_of_the_shell_is_the_tabs() {
        let is_ssh = |name: &str| name == "ssh";
        // With -J, ssh starts a `-W` helper below itself that names the jump host: the first ssh is the target's.
        let jump = chain(&[(10, "ssh"), (11, "ssh")]);
        let found = first_ssh(
            &jump,
            &is_ssh,
            lines(
                &jump,
                &[
                    (10, "ssh -J jumper@bastion me@box"),
                    (11, "ssh -l jumper -W [box]:22 bastion"),
                ],
            ),
        )
        .unwrap();
        assert_eq!(found.pid, 10);
        assert!(!found.wsl);
        assert_eq!(found.command.target, Some(target(Some("me"), "box", None)));
        // Below another program, as typed into a nested shell.
        let nested = chain(&[(5, "pwsh"), (6, "ssh")]);
        let found = first_ssh(&nested, &is_ssh, lines(&nested, &[(5, "pwsh"), (6, "ssh box")])).unwrap();
        assert_eq!(found.pid, 6);
        // `git push` runs an ssh with a command: no ssh tab, and its own children are not looked at.
        let push = chain(&[(20, "git"), (21, "ssh")]);
        let git_ssh = "ssh -o SendEnv=GIT_PROTOCOL git@github.com git-receive-pack 'x'";
        assert_eq!(first_ssh(&push, &is_ssh, lines(&push, &[(21, git_ssh)])), None);
        // An ssh whose command line can't be read is not taken for one: nothing says what it runs.
        let hidden = chain(&[(30, "ssh")]);
        assert_eq!(first_ssh(&hidden, &is_ssh, |_| None), None);
        // No ssh at all, and a name that only starts like it.
        let other = chain(&[(40, "ssh-agent"), (41, "node")]);
        assert_eq!(first_ssh(&other, &is_ssh, lines(&other, &[(40, "ssh-agent -s")])), None);
    }

    #[test]
    fn an_ssh_that_wsl_starts_is_read_from_wsls_own_command_line() {
        let is_ssh = |name: &str| name == "ssh";
        for line in [
            "wsl.exe -d Ubuntu -- ssh -p 2200 me@box",
            "wsl --exec ssh me@box",
            "wsl -e /usr/bin/ssh me@box",
            "wsl -u root --cd ~ ssh me@box",
            "wsl --distribution=Ubuntu ssh me@box",
        ] {
            // wsl.exe starts a second wsl.exe with the same words.
            let pair = chain(&[(50, "wsl"), (51, "wsl")]);
            let found =
                first_ssh(&pair, &is_ssh, lines(&pair, &[(50, line), (51, line)])).unwrap_or_else(|| panic!("{line}"));
            assert_eq!(found.pid, 50, "{line}");
            assert!(found.wsl, "{line}");
            assert_eq!(found.command.target.map(|t| t.host), Some("box".to_string()), "{line}");
        }
        // A wsl that runs a shell, an ssh with a command, or a word that isn't ssh is no ssh tab.
        for line in [
            "wsl",
            "wsl -d Ubuntu",
            "wsl -- ssh box ls",
            "wsl -- sshd",
            "wsl --bogus ssh box",
        ] {
            let one = chain(&[(60, "wsl")]);
            assert_eq!(first_ssh(&one, &is_ssh, lines(&one, &[(60, line)])), None, "{line}");
        }
    }

    #[test]
    fn what_ssh_g_is_given_resolves_the_same_target_and_nothing_else() {
        let command = command_of(&words(
            "ssh -v -E log.txt -i id_key -F first -F second -p 2222 -o User=x -J bastion -L 1:h:2 me@box uptime",
        ));
        assert_eq!(command.config.as_deref(), Some("second"));
        assert_eq!(
            command.resolve,
            words("-p 2222 -o User=x -J bastion me@box"),
            "no key, log file, config or forward reaches ssh -G"
        );
        assert_eq!(
            command_of(&words("ssh -luser -p22 box")).resolve,
            words("-l user -p 22 box")
        );
        // In the order given, so ssh -G takes the same first user and port.
        assert_eq!(
            command_of(&words("ssh me@box -l carol -p 22 ls")).resolve,
            words("me@box -l carol -p 22")
        );
        assert_eq!(
            command_of(&words("ssh -l carol -- me@box")).resolve,
            words("-l carol -- me@box")
        );
    }

    #[test]
    fn ssh_g_gives_only_the_user_host_and_port() {
        let printed = "user rotem\nhostname 192.0.2.20\nport 2222\nidentityfile ~/.ssh/id_rsa\nproxyjump jumper@bastion\n\
                       userknownhostsfile ~/.ssh/known_hosts\n";
        assert_eq!(
            target_of_g(printed),
            Some(target(Some("rotem"), "192.0.2.20", Some(2222)))
        );
        // Windows line ends, and no port.
        assert_eq!(
            target_of_g("user me\r\nhostname box\r\n"),
            Some(target(Some("me"), "box", None))
        );
        // No host, or one that can't be shown, is no target; a user that can't be shown is left out.
        assert_eq!(target_of_g("user me\nport 22\n"), None);
        assert_eq!(target_of_g("hostname bo\u{1b}x\n"), None);
        assert_eq!(target_of_g("hostname bo\u{202e}x\n"), None);
        assert_eq!(
            target_of_g("user m\u{7}e\nhostname box\n"),
            Some(target(None, "box", None))
        );
    }

    /// A system-wide config, `ssh_config` in a folder of its own, holding `config` (none: no file), with the other files
    /// in that folder given as (name, text).
    fn system_with(config: Option<&str>, others: &[(&str, &str)]) -> (tempfile::TempDir, std::path::PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("ssh_config");
        if let Some(config) = config {
            std::fs::write(&file, config).unwrap();
        }
        for (name, text) in others {
            let path = folder.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        (folder, file)
    }

    fn plan_in(home: &tempfile::TempDir, line: &str) -> Plan {
        let (_folder, system) = system_with(None, &[]);
        plan(&command_of(&words(line)), false, Some(home.path()), Some(&system))
    }

    #[test]
    fn ssh_g_reads_only_the_config_marshell_read_and_found_clean() {
        // With no -F, ssh reads the person's config and the system-wide one: both clean, ssh -G reads them itself.
        let clean = home_with(Some("Host box\n  User rotem\n"), &[]);
        assert_eq!(plan_in(&clean, "ssh box"), Plan::Ask(None));
        let none = home_with(None, &[]);
        assert_eq!(plan_in(&none, "ssh box"), Plan::Ask(None));
        assert_eq!(plan_in(&clean, "ssh -F none box"), Plan::Ask(Some("none".into())));
        // A Match exec anywhere in it, and ssh reads the command line instead.
        let exec = home_with(Some("Include x.conf\n"), &[("x.conf", "Match exec true\n")]);
        assert_eq!(plan_in(&exec, "ssh box"), Plan::CommandLine);
        // A config of its own, given in full, is read the same way.
        // (A temporary folder's path may hold a space, so these lines are words already.)
        let with_config = |path: &std::path::Path| {
            let argv = ["ssh".into(), "-F".into(), path.display().to_string(), "box".into()];
            command_of(&argv)
        };
        // ssh reads that file alone: a system-wide config with a Match exec doesn't count then.
        let (_folder, system) = system_with(Some("Match exec true\n"), &[]);
        let own = exec.path().join("own.conf");
        std::fs::write(&own, "Host box\n  Port 2200\n").unwrap();
        assert_eq!(
            plan(&with_config(&own), false, Some(exec.path()), Some(&system)),
            Plan::Ask(Some(own.clone().into_os_string()))
        );
        std::fs::write(&own, "Match exec true\n").unwrap();
        assert_eq!(
            plan(&with_config(&own), false, Some(exec.path()), Some(&system)),
            Plan::CommandLine
        );
        // One relative to where ssh runs, or one that isn't there, Marshell can't read as ssh does.
        assert_eq!(plan_in(&clean, "ssh -F own.conf box"), Plan::CommandLine);
        let gone = clean.path().join("gone.conf");
        assert_eq!(
            plan(&with_config(&gone), false, Some(clean.path()), Some(&system)),
            Plan::CommandLine
        );
        // An -o that tries to include a file or add a Match, which ssh refuses anyway.
        assert_eq!(plan_in(&clean, "ssh -o Include=x.conf box"), Plan::CommandLine);
        assert_eq!(plan_in(&clean, "ssh -oMatch=exec box"), Plan::CommandLine);
        // No home to read, or an ssh in a WSL distro, whose config Marshell doesn't read: the command line.
        assert_eq!(
            plan(&command_of(&words("ssh box")), false, None, Some(&system)),
            Plan::CommandLine
        );
        assert_eq!(
            plan(&command_of(&words("ssh box")), true, Some(clean.path()), Some(&system)),
            Plan::CommandLine
        );
    }

    /// The owner's ruling of 2026-12-08: with no `-F`, ssh -G runs as the login does, reading the system-wide config
    /// too, only when that config and all it includes are clean as well. A relative Include there is in its own folder,
    /// not `~/.ssh`. Where the system config can't be placed, or holds what Marshell can't read, the command line.
    #[test]
    fn with_no_f_the_system_wide_config_is_scanned_too() {
        let clean = home_with(Some("Host box\n  User rotem\n"), &[]);
        let line = command_of(&words("ssh box"));
        let ask = |system: &std::path::Path| plan(&line, false, Some(clean.path()), Some(system));
        let (_a, system) = system_with(Some("Host *\n  ServerAliveInterval 30\nInclude conf.d/*.conf\n"), &[]);
        assert_eq!(ask(&system), Plan::Ask(None));
        for (config, others) in [
            ("Match exec \"cmd /c whoami\"\n", &[][..]),
            ("Include conf.d/*.conf\n", &[("conf.d/a.conf", "Match exec true\n")][..]),
            (
                "Include 'conf.d/a.conf'\n",
                &[("conf.d/a.conf", "Match exec true\n")][..],
            ),
            // ssh refuses a `~` Include in the system-wide config.
            ("Include ~/.ssh/x.conf\n", &[][..]),
            ("Include \"unclosed\n", &[][..]),
        ] {
            let (_folder, system) = system_with(Some(config), others);
            assert_eq!(ask(&system), Plan::CommandLine, "{config}");
        }
        // A relative Include there is never read from ~/.ssh: the same file beside the user config is not it.
        let home = home_with(Some("Host box\n"), &[("conf.d/a.conf", "Match exec true\n")]);
        let (_b, system) = system_with(Some("Include conf.d/a.conf\n"), &[("conf.d/a.conf", "Host a\n")]);
        assert_eq!(plan(&line, false, Some(home.path()), Some(&system)), Plan::Ask(None));
        // No system config known for this ssh.
        assert_eq!(plan(&line, false, Some(clean.path()), None), Plan::CommandLine);
    }

    /// Which system-wide config the running ssh reads: Windows OpenSSH's in ProgramData, an MSYS2 or Cygwin one's under
    /// its installation folder.
    #[cfg(windows)]
    #[test]
    fn the_system_wide_config_is_the_one_that_ssh_reads() {
        let scratch = tempfile::tempdir().unwrap();
        let program_data = scratch.path().join("ProgramData");
        let native = scratch.path().join("OpenSSH").join("ssh.exe");
        assert_eq!(
            system_config(&native, Some(&program_data)),
            Some(program_data.join("ssh").join("ssh_config"))
        );
        assert_eq!(system_config(&native, None), None);
        // Git for Windows: <root>\usr\bin\ssh.exe beside msys-2.0.dll.
        let git = scratch.path().join("Git");
        std::fs::create_dir_all(git.join("usr").join("bin")).unwrap();
        std::fs::write(git.join("usr").join("bin").join("msys-2.0.dll"), "").unwrap();
        assert_eq!(
            system_config(&git.join("usr").join("bin").join("ssh.exe"), Some(&program_data)),
            Some(git.join("etc").join("ssh").join("ssh_config"))
        );
        // Cygwin: <root>\bin\ssh.exe beside cygwin1.dll.
        let cygwin = scratch.path().join("cygwin64");
        std::fs::create_dir_all(cygwin.join("bin")).unwrap();
        std::fs::write(cygwin.join("bin").join("cygwin1.dll"), "").unwrap();
        assert_eq!(
            system_config(&cygwin.join("bin").join("ssh.exe"), None),
            Some(cygwin.join("etc").join("ssh").join("ssh_config"))
        );
        // An MSYS2 ssh in a folder that isn't `bin`: its root can't be placed.
        let odd = scratch.path().join("odd");
        std::fs::create_dir_all(&odd).unwrap();
        std::fs::write(odd.join("msys-2.0.dll"), "").unwrap();
        assert_eq!(system_config(&odd.join("ssh.exe"), Some(&program_data)), None);
    }
}
