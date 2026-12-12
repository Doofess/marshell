//! The command line, parsed by hand: `marshell list [--json]`, `send <terminal> <text>`, `new [options]`,
//! `focus <terminal> [--start]`, `open [--terminal <terminal>] <address or file>...`, `uninstall [--yes]`, `--help`,
//! `--version`.

use marshell_protocol::api::SessionMode;
use std::path::{Path, PathBuf};

pub const USAGE: &str = "Usage: marshell <command>

Commands:
  list [--json]       List the open terminals of the running app: id, project, name, agent, state, mode and
                      folder. --json prints them as JSON, with each terminal's id (also as tab_id).
  send <terminal> <text>
                      Put <text> on the terminal's prompt line. Marshell never presses Enter. <terminal> is
                      a terminal's id, such as t3fa91c02b7de. Into Grok Build or Cursor's agent on Windows, the
                      text is copied to the clipboard instead, for you to paste. Run without a console
                      (as by an agent), nothing is copied and send fails, asking for the person to paste it.
  new [--agent <agent>] [--cwd <folder>] [--prompt <text>] [--mode <mode>] [--name <name>] [--start]
                      Start a terminal. --cwd defaults to the current folder. --prompt puts <text> on the
                      agent's prompt line once it is ready (or copies it, as send does); Marshell never
                      presses Enter. <mode> is one of
                      manual, plan, auto-edit, full-auto, bypass, dont-ask. --start starts Marshell first
                      when it is closed, without asking.
  focus <terminal> [--start]
                      Bring Marshell's window to the terminal. --start starts Marshell first when it is
                      closed, without asking.
  open [--terminal <terminal>] <address or file>...
                      Open a web address or a file as a tab in a terminal's side pane, in the background. An
                      address starts with http:// or https://; anything else is a file. --terminal defaults
                      to the terminal the command runs in.
  uninstall [--yes]   Take Marshell's hooks and its marshell skill out of each supported harness's files,
                      in Windows and in each WSL distro (which it may start), and remove the program
                      folder <home>/bin. Shows what changes first and asks; --yes skips the question.

Options:
  --help, -h          Show this text.
  --version, -V       Show the version.";

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    List {
        json: bool,
    },
    Send {
        terminal: String,
        text: String,
    },
    New {
        agent: Option<String>,
        /// Absolute. `None` when `--cwd` was not given: the command then uses the CLI's own folder.
        cwd: Option<String>,
        prompt: Option<String>,
        mode: Option<SessionMode>,
        name: Option<String>,
        start: bool,
    },
    Focus {
        terminal: String,
        start: bool,
    },
    Open {
        targets: Vec<String>,
        terminal: Option<String>,
    },
    Uninstall {
        yes: bool,
    },
    Help,
    Version,
}

/// `argv` is the arguments after the program name. An `Err` is a usage error: the message, then the usage.
/// A relative `--cwd` is made absolute from the CLI's own folder.
pub fn parse(argv: &[String]) -> Result<Command, String> {
    parse_in(argv, &std::env::current_dir)
}

/// `parse`, with the way to read the CLI's own folder given. It is read only for a relative `--cwd`, so a command
/// that has no use for it works in a folder that can't be read.
pub fn parse_in(argv: &[String], current_dir: &dyn Fn() -> std::io::Result<PathBuf>) -> Result<Command, String> {
    let Some((first, rest)) = argv.split_first() else {
        return Err(USAGE.to_string());
    };
    match first.as_str() {
        "--help" | "-h" => Ok(Command::Help),
        "--version" | "-V" => Ok(Command::Version),
        "list" => {
            let mut json = false;
            for arg in rest {
                match arg.as_str() {
                    "--json" => json = true,
                    other => {
                        return Err(format!(
                            "Unknown argument `{other}` for list.

{USAGE}"
                        ));
                    }
                }
            }
            Ok(Command::List { json })
        }
        "send" => match rest {
            [terminal, text] => Ok(Command::Send {
                terminal: terminal.clone(),
                text: text.clone(),
            }),
            _ => Err(format!(
                "send takes a terminal and the text to put on its prompt line.

{USAGE}"
            )),
        },
        "new" => parse_new(rest, current_dir),
        "focus" => {
            let mut terminal = None;
            let mut start = false;
            for arg in rest {
                match arg.as_str() {
                    "--start" => start = true,
                    flag if flag.starts_with("--") => {
                        return Err(format!(
                            "Unknown argument `{flag}` for focus.

{USAGE}"
                        ));
                    }
                    other if terminal.is_none() => terminal = Some(other.to_string()),
                    _ => {
                        return Err(format!(
                            "focus takes one terminal.

{USAGE}"
                        ));
                    }
                }
            }
            match terminal {
                Some(terminal) => Ok(Command::Focus { terminal, start }),
                None => Err(format!(
                    "focus takes a terminal id.

{USAGE}"
                )),
            }
        }
        "open" => {
            let mut targets = Vec::new();
            let mut terminal = None;
            let mut args = rest.iter();
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    // The flag's old name: every use of it says what it is now, whatever follows.
                    "--session" => {
                        return Err(format!(
                            "--session is now --terminal.

{USAGE}"
                        ));
                    }
                    "--terminal" => match args.next() {
                        Some(value) if terminal.is_none() => terminal = Some(value.clone()),
                        Some(_) => {
                            return Err(format!(
                                "--terminal can be given once.

{USAGE}"
                            ));
                        }
                        None => {
                            return Err(format!(
                                "--terminal takes a value.

{USAGE}"
                            ));
                        }
                    },
                    flag if flag.starts_with("--") => {
                        return Err(format!(
                            "Unknown argument `{flag}` for open.

{USAGE}"
                        ));
                    }
                    other => targets.push(other.to_string()),
                }
            }
            if targets.is_empty() {
                return Err(format!(
                    "open takes at least one address or file.

{USAGE}"
                ));
            }
            Ok(Command::Open { targets, terminal })
        }
        "uninstall" => {
            let mut yes = false;
            for arg in rest {
                match arg.as_str() {
                    "--yes" | "-y" => yes = true,
                    other => return Err(format!("Unknown argument `{other}` for uninstall.\n\n{USAGE}")),
                }
            }
            Ok(Command::Uninstall { yes })
        }
        other => Err(format!("Unknown command `{other}`.\n\n{USAGE}")),
    }
}

fn parse_new(rest: &[String], current_dir: &dyn Fn() -> std::io::Result<PathBuf>) -> Result<Command, String> {
    let (mut agent, mut cwd, mut prompt, mut mode, mut name, mut start) = (None, None, None, None, None, false);
    let mut args = rest.iter();
    while let Some(arg) = args.next() {
        let mut value = |flag: &str| {
            args.next().cloned().ok_or_else(|| {
                format!(
                    "{flag} takes a value.

{USAGE}"
                )
            })
        };
        match arg.as_str() {
            "--agent" => agent = Some(value("--agent")?),
            "--cwd" => {
                let given = value("--cwd")?;
                let joined = if Path::new(&given).is_absolute() {
                    PathBuf::from(&given)
                } else {
                    let here = current_dir().map_err(|e| format!("Could not read the current folder: {e}"))?;
                    here.join(&given)
                };
                let absolute = std::path::absolute(&joined).unwrap_or(joined);
                cwd = Some(absolute.to_string_lossy().into_owned());
            }
            "--prompt" => prompt = Some(value("--prompt")?),
            "--name" => name = Some(value("--name")?),
            "--mode" => {
                let word = value("--mode")?;
                mode = Some(
                    serde_json::from_value::<SessionMode>(serde_json::Value::String(word.clone())).map_err(|_| {
                        format!(
                            "Unknown mode `{word}`: use manual, plan, auto-edit, full-auto, bypass or dont-ask.

{USAGE}"
                        )
                    })?,
                );
            }
            "--start" => start = true,
            other => {
                return Err(format!(
                    "Unknown argument `{other}` for new.

{USAGE}"
                ));
            }
        }
    }
    Ok(Command::New {
        agent,
        cwd,
        prompt,
        mode,
        name,
        start,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn no_arguments_is_a_usage_error() {
        assert_eq!(parse(&args(&[])), Err(USAGE.to_string()));
    }

    /// Spec #353 story 19, slice #350 decision 12: the help says "harness" where it said "agent CLI" or a bare "CLI".
    #[test]
    fn the_help_says_harness() {
        assert!(!USAGE.contains("CLI"), "{USAGE}");
        assert!(USAGE.contains("each supported harness's files"), "{USAGE}");
    }

    #[test]
    fn uninstall_asks_unless_told_not_to() {
        assert_eq!(parse(&args(&["uninstall"])), Ok(Command::Uninstall { yes: false }));
        assert_eq!(
            parse(&args(&["uninstall", "--yes"])),
            Ok(Command::Uninstall { yes: true })
        );
    }

    #[test]
    fn args_parse_list_and_send() {
        assert_eq!(parse(&args(&["list"])), Ok(Command::List { json: false }));
        assert_eq!(parse(&args(&["list", "--json"])), Ok(Command::List { json: true }));
        assert!(parse(&args(&["list", "--bogus"])).is_err());
        assert_eq!(
            parse(&args(&["send", "t6", "hi"])),
            Ok(Command::Send {
                terminal: "t6".into(),
                text: "hi".into()
            })
        );
        // The text is whatever follows the terminal, even when it looks like a flag.
        assert_eq!(
            parse(&args(&["send", "t6", "--json"])),
            Ok(Command::Send {
                terminal: "t6".into(),
                text: "--json".into()
            })
        );
        let e = parse(&args(&["send", "t6"])).unwrap_err();
        assert!(
            e.starts_with("send takes a terminal and the text to put on its prompt line.") && e.contains("Usage:"),
            "{e}"
        );
        assert!(parse(&args(&["send"])).is_err());
        assert!(parse(&args(&["send", "6", "a", "b"])).is_err());
    }

    #[test]
    fn args_parse_new_and_focus() {
        let here = std::env::temp_dir().join("app");
        let p = |list: &[&str]| parse_in(&args(list), &|| Ok(here.clone()));
        let abs = std::path::absolute(here.join("."))
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            p(&[
                "new", "--agent", "claude", "--cwd", ".", "--prompt", "x", "--mode", "plan", "--name", "n", "--start"
            ]),
            Ok(Command::New {
                agent: Some("claude".into()),
                cwd: Some(abs.clone()),
                prompt: Some("x".into()),
                mode: Some(SessionMode::Plan),
                name: Some("n".into()),
                start: true,
            })
        );
        assert_eq!(
            p(&["new"]),
            Ok(Command::New {
                agent: None,
                cwd: None,
                prompt: None,
                mode: None,
                name: None,
                start: false
            })
        );
        // An absolute folder is kept as it is, and a relative one is joined to the CLI's own folder.
        let other = std::env::temp_dir().join("other").to_string_lossy().into_owned();
        let Ok(Command::New { cwd, .. }) = p(&["new", "--cwd", &other]) else {
            panic!()
        };
        assert_eq!(cwd, Some(other));
        let Ok(Command::New { cwd, .. }) = p(&["new", "--cwd", "sub"]) else {
            panic!()
        };
        assert_eq!(
            cwd.map(std::path::PathBuf::from),
            Some(here.join("sub")).map(|p| std::path::absolute(&p).unwrap())
        );
        // Every mode by its protocol name.
        for (word, mode) in [
            ("manual", SessionMode::Manual),
            ("auto-edit", SessionMode::AutoEdit),
            ("full-auto", SessionMode::FullAuto),
            ("bypass", SessionMode::Bypass),
            ("dont-ask", SessionMode::DontAsk),
        ] {
            let Ok(Command::New { mode: got, .. }) = p(&["new", "--mode", word]) else {
                panic!("{word}")
            };
            assert_eq!(got, Some(mode));
        }
        assert_eq!(
            p(&["focus", "t3", "--start"]),
            Ok(Command::Focus {
                terminal: "t3".into(),
                start: true
            })
        );
        assert_eq!(
            p(&["focus", "tab-a"]),
            Ok(Command::Focus {
                terminal: "tab-a".into(),
                start: false
            })
        );
    }

    #[test]
    fn new_and_focus_usage_errors() {
        let here = std::env::temp_dir().join("app");
        for list in [
            &["new", "--mode", "sideways"][..],
            &["new", "--agent"],
            &["new", "--bogus"],
            &["new", "stray"],
            &["focus"],
            &["focus", "t1", "t2"],
            &["focus", "t1", "--bogus"],
        ] {
            let e = parse_in(&args(list), &|| Ok(here.clone())).unwrap_err();
            assert!(e.contains("Usage:"), "{list:?}: {e}");
        }
        let line = |list: &[&str]| parse_in(&args(list), &|| Ok(here.clone())).unwrap_err();
        assert!(line(&["focus"]).starts_with("focus takes a terminal id."));
        assert!(line(&["focus", "t1", "t2"]).starts_with("focus takes one terminal."));
        let e = parse_in(&args(&["new", "--mode", "sideways"]), &|| Ok(here.clone())).unwrap_err();
        assert!(e.contains("sideways") && e.contains("plan"), "{e}");
    }

    #[test]
    fn the_current_folder_is_read_only_for_a_relative_cwd() {
        let unreadable = || Err(std::io::Error::other("gone"));
        for list in [
            &["list"][..],
            &["--version"],
            &["--help"],
            &["send", "t1", "hi"],
            &["new", "--agent", "codex"],
        ] {
            assert!(parse_in(&args(list), &unreadable).is_ok(), "{list:?}");
        }
        let absolute = std::env::temp_dir().to_string_lossy().into_owned();
        assert!(parse_in(&args(&["new", "--cwd", &absolute]), &unreadable).is_ok());
        let e = parse_in(&args(&["new", "--cwd", "sub"]), &unreadable).unwrap_err();
        assert_eq!(e, "Could not read the current folder: gone");
    }

    #[test]
    fn parse_open_one_target() {
        assert_eq!(
            parse(&args(&["open", "a.md"])),
            Ok(Command::Open {
                targets: vec!["a.md".into()],
                terminal: None
            })
        );
    }

    #[test]
    fn parse_open_several_targets() {
        assert_eq!(
            parse(&args(&["open", "a.md", "https://x.dev/"])),
            Ok(Command::Open {
                targets: vec!["a.md".into(), "https://x.dev/".into()],
                terminal: None
            })
        );
    }

    #[test]
    fn parse_open_with_terminal() {
        let want = Ok(Command::Open {
            targets: vec!["a.md".into(), "b.md".into()],
            terminal: Some("t3".into()),
        });
        assert_eq!(parse(&args(&["open", "--terminal", "t3", "a.md", "b.md"])), want);
        assert_eq!(parse(&args(&["open", "a.md", "b.md", "--terminal", "t3"])), want);
    }

    #[test]
    fn parse_open_without_a_target_is_a_usage_error() {
        for list in [&["open"][..], &["open", "--terminal", "t3"]] {
            let e = parse(&args(list)).unwrap_err();
            assert!(
                e.contains("open takes at least one address or file.") && e.contains("Usage:"),
                "{e}"
            );
        }
    }

    #[test]
    fn parse_open_terminal_twice_is_a_usage_error() {
        let e = parse(&args(&["open", "--terminal", "t1", "--terminal", "t2", "a.md"])).unwrap_err();
        assert!(
            e.starts_with("--terminal can be given once.") && e.contains("Usage:"),
            "{e}"
        );
        let e = parse(&args(&["open", "a.md", "--terminal"])).unwrap_err();
        assert!(
            e.starts_with("--terminal takes a value.") && e.contains("Usage:"),
            "{e}"
        );
    }

    #[test]
    fn the_old_session_flag_points_at_terminal() {
        for list in [
            &["open", "--session", "t1", "a.md"][..],
            &["open", "a.md", "--session"],
            &["open", "--session", "1", "--session", "2", "a.md"],
        ] {
            let e = parse(&args(list)).unwrap_err();
            assert!(e.starts_with("--session is now --terminal."), "{list:?}: {e}");
        }
    }

    #[test]
    fn parse_open_unknown_flag_is_a_usage_error() {
        let e = parse(&args(&["open", "--bogus", "a.md"])).unwrap_err();
        assert!(e.contains("--bogus") && e.contains("Usage:"), "{e}");
    }

    #[test]
    fn help_and_version() {
        assert_eq!(parse(&args(&["--help"])), Ok(Command::Help));
        assert_eq!(parse(&args(&["--version"])), Ok(Command::Version));
    }

    #[test]
    fn unknown_arguments_are_usage_errors() {
        let e = parse(&args(&["uninstall", "--bogus"])).unwrap_err();
        assert!(e.contains("--bogus") && e.contains("Usage:"), "{e}");
        assert!(parse(&args(&["frobnicate"])).is_err());
    }
}
