//! Which machine an `ssh` running in a tab connects to. The foreground watcher finds the first `ssh` in front of a
//! shell (`first_ssh`), and its target is the destination as typed on its command line (`command_of`), with the user
//! and port ssh itself takes from that line (the owner's ruling of 2026-12-09).
//!
//! Marshell never runs `ssh -G` and never reads an SSH config file, the person's or the system's: a host alias shows as
//! the alias. It never reads keys, credentials or `known_hosts` either.

use marshell_protocol::api::SshTarget;

/// OpenSSH's options that take a value, attached (`-p22`) or as the next word: `ssh.c`'s getopt string,
/// `"B:D:E:F:I:J:L:O:P:Q:R:S:W:b:c:e:i:l:m:o:p:w:"` (`V_10_6_P2`, line 705; master `0b7ebf77`, line 744).
const WITH_VALUE: &str = "BbcDEeFIiJLlmOoPpQRSWw";
/// Its options that take none, the same string's `"1246ACGKMNTVXYZafgknqstvxy"` but `1`: ssh takes `-1` only to exit
/// on it (master `ssh.c:746-747`, `fatal`), and ignores `-2` (`:749-751`). Any other letter is an option ssh refuses,
/// so the line is not read further.
const FLAGS: &str = "246AaCfGgKkMNnqsTtVvXxYyZ";

/// What an `ssh` command line says, read as ssh reads it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Command {
    /// The destination's host as typed, with the user and port ssh takes from the line. None when no destination can be
    /// read.
    pub target: Option<SshTarget>,
    /// Whether it opens a shell on the other machine: no remote command, no tunnel, subsystem, control or query mode
    /// (`-N`, `-W`, `-s`, `-O`, `-G`, `-V`, `-Q`, `-Z`), unless `-t` asks for a terminal anyway. `git push`, `scp` and
    /// `rsync` run an `ssh` with a command, which is not one.
    pub interactive: bool,
}

/// The user and the port ssh takes from its command line. ssh keeps the first of each it reads, in the order it reads
/// them (OpenSSH `ssh.c`, `main`: `-l` and `-p` set `options.user` and `options.port` only while they are unset, and
/// so does the destination, `user@host` or `ssh://user@host:port`, when it is read; readconf.c's `oUser` and `oPort`
/// the same for `-o User=` and `-o Port=`, which `-o` hands to `process_config_line` where it comes). A value that is
/// taken but can't be shown (`-p ssh`, a service name) still keeps a later one out.
#[derive(Default)]
struct Taken {
    user: Option<String>,
    port: Option<Option<u16>>,
}

impl Taken {
    fn user(&mut self, user: Option<String>) {
        if self.user.is_none() {
            self.user = user;
        }
    }

    fn port(&mut self, port: Option<&str>) {
        if self.port.is_none()
            && let Some(port) = port
        {
            self.port = Some(port.parse().ok().filter(|p| *p != 0));
        }
    }

    /// An `-o` option's value: only `User` and `Port` say who or where. Never `HostName`: the destination shows as
    /// typed.
    fn option(&mut self, value: &str) {
        let Some((keyword, value)) = option_of(value) else {
            return;
        };
        if keyword.eq_ignore_ascii_case("user") {
            self.user(Some(value));
        } else if keyword.eq_ignore_ascii_case("port") {
            self.port(Some(&value));
        }
    }
}

/// Reads an `ssh` command line, its program first. Options may come after the destination, as ssh reads them; `--`
/// ends them, and the first word after the destination that is not an option starts the remote command.
pub(crate) fn command_of(argv: &[String]) -> Command {
    let mut out = Command::default();
    let mut taken = Taken::default();
    let mut host: Option<String> = None;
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
            let Some((dest_user, dest_host, dest_port)) = split_destination(word) else {
                // ssh refuses it (`usage`).
                return Command::default();
            };
            taken.user(dest_user);
            if taken.port.is_none() && dest_port.is_some() {
                taken.port = Some(dest_port);
            }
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
                    'l' => taken.user(Some(value)),
                    'p' => taken.port(Some(&value)),
                    'o' => taken.option(&value),
                    'W' | 'O' | 'Q' => no_shell = true,
                    _ => {}
                }
                break;
            }
            if !FLAGS.contains(letter) {
                return out;
            }
            match letter {
                't' => forced_tty = true,
                // `-Z` lists the public keys and exits (master `ssh.c:784-786`, `:1714-1718`).
                'N' | 's' | 'G' | 'V' | 'Z' => no_shell = true,
                _ => {}
            }
        }
    }
    out.interactive = destination && !no_shell && (!has_command || forced_tty);
    out.target = host.filter(|h| !h.is_empty()).map(|host| SshTarget {
        user: taken.user.filter(|u| !u.is_empty()),
        host,
        port: taken.port.flatten(),
    });
    out
}

/// An `-o` option's keyword and its value, as readconf.c's `process_config_line` splits them: the keyword ends at white
/// space or an `=` (which may have white space around it), and the value is the next word, its quotes taken off. None
/// with no value.
fn option_of(text: &str) -> Option<(String, String)> {
    let text = text.trim_start();
    let end = text.find(|c: char| c.is_whitespace() || c == '=')?;
    let (keyword, rest) = text.split_at(end);
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    let mut value = String::new();
    let mut quote = None;
    for c in rest.chars() {
        match c {
            c if quote.is_none() && c.is_whitespace() => break,
            '"' | '\'' if quote.is_none() => quote = Some(c),
            c if quote == Some(c) => quote = None,
            c => value.push(c),
        }
    }
    (!keyword.is_empty() && !value.is_empty()).then(|| (keyword.to_string(), value))
}

/// The `ssh` a tab's shell runs in front of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SshProcess {
    /// The process: `ssh` itself, or the `wsl.exe` that runs it in a distro.
    pub pid: u32,
    /// The `ssh` words, its program first: the process's own, or the ones after `wsl.exe`'s options.
    pub argv: Vec<String>,
    /// Where it connects to, as its command line says (`command_of`), with a user and host that can be shown. None
    /// when it names no host that can be.
    pub target: Option<SshTarget>,
}

/// The first `ssh` in a shell's foreground chain (`(pid, program name)`, outermost first), read from its own command
/// line (`argv(at)`): an `ssh` program (`is_ssh`), or a `wsl.exe` whose command is `ssh`. Only the first counts: with
/// `-J` the `ssh` below it is the jump host's helper. None when there is none, when the first one's command line can't be
/// read, and when it opens no remote shell (`Command::interactive`): `git push`'s `ssh` is not a remote tab.
///
/// None too when that `ssh` doesn't run on the tab's own console (`on_tabs_console`, by pid): one started in another
/// window (`Start-Process ssh box`, or a PowerShell background job's `ssh box &`) is the shell's child, and the newest,
/// but the person types into another console, and its remote shell's reports never reach the tab.
pub(crate) fn first_ssh(
    chain: &[(u32, String)],
    is_ssh: &dyn Fn(&str) -> bool,
    on_tabs_console: &dyn Fn(u32) -> bool,
    mut argv: impl FnMut(usize) -> Option<Vec<String>>,
) -> Option<SshProcess> {
    for (at, (pid, name)) in chain.iter().enumerate() {
        let words = if is_ssh(name) {
            argv(at)?
        } else if name == "wsl" {
            let Some(words) = argv(at).and_then(|line| wsl_command(&line)) else {
                continue;
            };
            let program = words.first()?.rsplit('/').next().unwrap_or_default().to_string();
            if !is_ssh(&program) {
                continue;
            }
            words
        } else {
            continue;
        };
        // What runs below it shares its console: nothing further down is the tab's either.
        if !on_tabs_console(*pid) {
            return None;
        }
        let command = command_of(&words);
        return command.interactive.then(|| SshProcess {
            pid: *pid,
            argv: words,
            target: command.target.and_then(clean_target),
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

/// The target with a user and host that can be shown: a host that can't is no target, a user that can't is left out.
fn clean_target(target: SshTarget) -> Option<SshTarget> {
    let shown = |text: &str| !text.is_empty() && crate::pty::osc133::is_clean(text);
    shown(&target.host).then(|| SshTarget {
        user: target.user.filter(|u| shown(u)),
        ..target
    })
}

/// A destination's user, host and port: `ssh://[user@]host[:port]` (an IPv6 host in brackets), or `[user@]host`, whose
/// last `@` ends the user. None for one ssh refuses: an `@` that starts it (OpenSSH `ssh.c`, `cp == p`).
fn split_destination(destination: &str) -> Option<(Option<String>, Option<String>, Option<u16>)> {
    let Some(rest) = destination.strip_prefix("ssh://") else {
        return match destination.rsplit_once('@') {
            Some(("", _)) => None,
            Some((user, host)) => Some((Some(user.to_string()), Some(host.to_string()), None)),
            None => Some((None, Some(destination.to_string()), None)),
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
            None => return Some((user, None, None)),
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
            Err(_) => return Some((user, None, None)),
        },
        None => None,
    };
    Some((user, Some(host.to_string()), port))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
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
                "ssh -i key -o ServerAliveInterval=30 -J jumper@bastion -L 8080:localhost:80 -F cfg box",
                target(None, "box", None),
            ),
            ("ssh -4vA -ikey box", target(None, "box", None)),
            // `-2` is taken and ignored, and `-Z` is a flag too (ssh.c's getopt string): neither is the destination.
            ("ssh -2 box", target(None, "box", None)),
            ("ssh -Z box", target(None, "box", None)),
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
            // A port by a service name is taken, though it can't be shown: a later one doesn't count.
            ("ssh -p ssh -p 2200 box", target(None, "box", None)),
            ("ssh -- me@box", target(Some("me"), "box", None)),
            // The last @ separates the user.
            ("ssh first@last@box", target(Some("first@last"), "box", None)),
            ("ssh.exe box", target(None, "box", None)),
        ] {
            assert_eq!(command_of(&words(line)).target, Some(expected), "{line}");
        }
        for line in [
            "ssh",
            "ssh -p 22",
            "ssh -l",
            "ssh @",
            "ssh @box",
            "ssh me@",
            "ssh ssh://",
        ] {
            assert_eq!(command_of(&words(line)).target, None, "{line}");
        }
    }

    /// The owner's ruling of 2026-12-09: the destination shows as typed, and `-o User=` and `-o Port=` take part in the
    /// same first-wins order as `-l`, `-p` and the destination's own (ssh.c sets `options.user` and `options.port` only
    /// while unset; readconf.c's `oUser` and `oPort` the same).
    #[test]
    fn an_o_user_or_port_counts_where_it_comes_in_the_line() {
        for (line, expected) in [
            ("ssh -o User=carol box", target(Some("carol"), "box", None)),
            ("ssh -oPort=2200 box", target(None, "box", Some(2200))),
            (
                "ssh -o user=carol -o PORT=2200 box",
                target(Some("carol"), "box", Some(2200)),
            ),
            ("ssh -o User=carol me@box", target(Some("carol"), "box", None)),
            ("ssh me@box -o User=carol", target(Some("me"), "box", None)),
            ("ssh -l dave -o User=carol box", target(Some("dave"), "box", None)),
            ("ssh -o User=carol -l dave box", target(Some("carol"), "box", None)),
            ("ssh -o Port=2200 -p 22 box", target(None, "box", Some(2200))),
            ("ssh -p 22 -o Port=2200 box", target(None, "box", Some(22))),
            ("ssh -o Port=2200 ssh://box:22", target(None, "box", Some(2200))),
            // Another option names no one; a HostName is the config's, and the destination shows as typed.
            (
                "ssh -o HostName=192.0.2.9 -o ServerAliveInterval=30 box",
                target(None, "box", None),
            ),
        ] {
            assert_eq!(command_of(&words(line)).target, Some(expected), "{line}");
        }
        // The keyword's other spellings, each `-o` value one word as the process's command line gives it: a space, `=`
        // with spaces round it, and a quoted value.
        for value in ["User carol", "User = carol", "User=\"carol\"", "User 'carol'"] {
            let argv = ["ssh", "-o", value, "box"].map(String::from);
            assert_eq!(
                command_of(&argv).target,
                Some(target(Some("carol"), "box", None)),
                "{value}"
            );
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
            // Round 3's Important: ssh takes `-2` and ignores it.
            "ssh -2 box",
            "ssh -2v box",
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
            "ssh @box",
            // `-Z` lists the public keys and exits.
            "ssh -Z box",
            // An option ssh doesn't know ends the reading, and so does `-1`, which ssh takes only to exit on.
            "ssh -% box",
            "ssh -1 box",
        ] {
            assert!(!command_of(&words(line)).interactive, "{line}");
        }
    }

    /// Every process is on the tab's own console.
    fn tabs(_: u32) -> bool {
        true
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
            &tabs,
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
        assert_eq!(found.target, Some(target(Some("me"), "box", None)));
        // Below another program, as typed into a nested shell.
        let nested = chain(&[(5, "pwsh"), (6, "ssh")]);
        let found = first_ssh(&nested, &is_ssh, &tabs, lines(&nested, &[(5, "pwsh"), (6, "ssh box")])).unwrap();
        assert_eq!(found.pid, 6);
        // `git push` runs an ssh with a command: no ssh tab, and its own children are not looked at.
        let push = chain(&[(20, "git"), (21, "ssh")]);
        let git_ssh = "ssh -o SendEnv=GIT_PROTOCOL git@github.com git-receive-pack 'x'";
        assert_eq!(first_ssh(&push, &is_ssh, &tabs, lines(&push, &[(21, git_ssh)])), None);
        // An ssh whose command line can't be read is not taken for one: nothing says what it runs.
        let hidden = chain(&[(30, "ssh")]);
        assert_eq!(first_ssh(&hidden, &is_ssh, &tabs, |_| None), None);
        // No ssh at all, and a name that only starts like it.
        let other = chain(&[(40, "ssh-agent"), (41, "node")]);
        assert_eq!(
            first_ssh(&other, &is_ssh, &tabs, lines(&other, &[(40, "ssh-agent -s")])),
            None
        );
    }

    /// Round 2's Important 2: an `ssh` started in another window (`Start-Process ssh box`, or a PowerShell background
    /// job's, `ssh box &`) is the shell's child, but not the tab's: it runs on another console. Nor is anything below it.
    #[test]
    fn an_ssh_on_another_console_is_not_the_tabs() {
        let is_ssh = |name: &str| name == "ssh";
        let started = chain(&[(6, "ssh")]);
        let elsewhere = |pid: u32| pid != 6;
        assert_eq!(
            first_ssh(&started, &is_ssh, &elsewhere, lines(&started, &[(6, "ssh box")])),
            None
        );
        // A background job's own pwsh runs it, on its hidden console.
        let job = chain(&[(5, "pwsh"), (6, "ssh")]);
        let job_console = |pid: u32| pid != 5 && pid != 6;
        assert_eq!(
            first_ssh(&job, &is_ssh, &job_console, lines(&job, &[(6, "ssh box")])),
            None
        );
        // The same chain on the tab's console is its own.
        assert_eq!(
            first_ssh(&job, &is_ssh, &tabs, lines(&job, &[(6, "ssh box")])).map(|s| s.pid),
            Some(6)
        );
    }

    /// A host or user that can't be shown (a control or bidi override character) is no target, or is left out.
    #[test]
    fn a_target_that_cannot_be_shown_is_dropped() {
        let is_ssh = |name: &str| name == "ssh";
        let one = chain(&[(70, "ssh")]);
        let found = first_ssh(&one, &is_ssh, &tabs, lines(&one, &[(70, "ssh bo\u{202e}x")])).unwrap();
        assert_eq!(found.target, None);
        let found = first_ssh(&one, &is_ssh, &tabs, lines(&one, &[(70, "ssh m\u{7}e@box")])).unwrap();
        assert_eq!(found.target, Some(target(None, "box", None)));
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
            let found = first_ssh(&pair, &is_ssh, &tabs, lines(&pair, &[(50, line), (51, line)]))
                .unwrap_or_else(|| panic!("{line}"));
            assert_eq!(found.pid, 50, "{line}");
            assert_eq!(found.target.map(|t| t.host), Some("box".to_string()), "{line}");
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
            assert_eq!(
                first_ssh(&one, &is_ssh, &tabs, lines(&one, &[(60, line)])),
                None,
                "{line}"
            );
        }
    }
}
