//! `marshell`: the command line program. `list`, `send`, `new`, `focus` and `open` drive the running app (and `new` and
//! `focus` can start it), `uninstall` takes Marshell out.

mod args;
mod client;
mod clipboard;
mod focus;
mod list;
mod new;
mod open;
mod send;
mod start;
mod uninstall;

use args::Command;
use marshell_core::config::guard::DevFence;
use marshell_protocol::brand;
use std::io::{IsTerminal, stderr, stdin, stdout};
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    // Decided here, at the entry point, and passed down: the tests are debug builds too, and say themselves whether a
    // run is a dev build's (#221, #307).
    let launch = Launch::of(
        cfg!(debug_assertions),
        &|name| std::env::var(name).ok(),
        marshell_core::paths::os_profile(),
    );
    // Every command reads Marshell's home through this: a dev build's own home unless a live check sets one.
    let env = |name: &str| launch.var(name, &|name| std::env::var(name).ok());
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match args::parse(&argv) {
        Ok(Command::Help) => {
            println!("{}", args::USAGE);
            ExitCode::SUCCESS
        }
        Ok(Command::Version) => {
            println!("marshell {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Ok(Command::List { json }) => exit(list::run(&env, json, &mut stdout(), &mut stderr())),
        Ok(Command::Send { terminal, text }) => exit(send::run(
            &env,
            &terminal,
            &text,
            person(),
            &clipboard::copy_text,
            &mut stdout(),
            &mut stderr(),
        )),
        Ok(Command::New {
            agent,
            cwd,
            prompt,
            mode,
            name,
            start,
        }) => {
            let current = match std::env::current_dir() {
                Ok(dir) => dir,
                Err(e) => {
                    eprintln!("Could not read the current folder: {e}");
                    return ExitCode::from(1);
                }
            };
            let options = new::Options {
                agent,
                cwd,
                prompt,
                mode,
                name,
                start,
            };
            let tty = stdin().is_terminal();
            let code = new::run(
                &env,
                options,
                &current,
                tty,
                person(),
                &mut stdin().lock(),
                &clipboard::copy_text,
                &mut stdout(),
                &mut stderr(),
            );
            exit(code)
        }
        Ok(Command::Focus { terminal, start }) => {
            let tty = stdin().is_terminal();
            let code = focus::run(
                &env,
                &terminal,
                start,
                tty,
                &mut stdin().lock(),
                &mut stdout(),
                &mut stderr(),
            );
            exit(code)
        }
        Ok(Command::Open { targets, terminal }) => {
            let client = client::Client::connect(&env).ok();
            let code = open::run(
                &env,
                &targets,
                terminal.as_deref(),
                &std::env::current_dir,
                client.as_ref().map(|c| c as &dyn open::Api),
                &mut stderr(),
            );
            exit(code)
        }
        Ok(Command::Uninstall { yes }) => {
            let Some(home) = launch.home() else {
                eprintln!("could not find the user's home directory");
                return ExitCode::from(1);
            };
            let Some(user_home) = user_home() else {
                eprintln!("Could not find your home folder.");
                return ExitCode::from(1);
            };
            // Each WSL call may start a stopped distro, so it gets a longer limit than the app's own lookups.
            let limit = std::time::Duration::from_secs(20);
            let distros = || marshell_core::wsl::list_distros(limit);
            let distro_home = |distro: &str| marshell_core::wsl::distro_home(distro, limit);
            let wsl = uninstall::Wsl {
                distros: &distros,
                home: &distro_home,
                pinned: false,
            };
            let code = uninstall::run(
                &home,
                &user_home,
                &env,
                &wsl,
                launch.fence.clone(),
                &mut stdin().lock(),
                &mut stdout(),
                yes,
            );
            exit(code)
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(2)
        }
    }
}

/// Whether a person runs this at their own console, as `send` and `new --prompt` copy only for one (#464).
fn person() -> bool {
    send::run_by_a_person(stdin().is_terminal(), stdout().is_terminal())
}

fn exit(code: i32) -> ExitCode {
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

/// How this run of `marshell` reads its Marshell home, and the fence a dev build puts round the real CLI configs.
struct Launch {
    /// `MARSHELL_HOME` as every command reads it: in a release build the set one; in a dev build its own
    /// `~/.marshell-dev`, as the app does (#221), unless a live check (`MARSHELL_LIVE_CHECK=1`) sets a scratch one
    /// (`paths::scratch_home_from`). So a dev `marshell uninstall` never takes out an installed Marshell's `bin`, even
    /// one a permanent `MARSHELL_HOME` names, or one a live check's `MARSHELL_HOME` names.
    home_var: Option<String>,
    /// The profile the OS reports, for `~/.marshell` when no home is set.
    os_profile: Option<PathBuf>,
    /// A dev build's (#307), `None` in a release build: a debug `marshell uninstall` (one a `pnpm tauri dev` run copied
    /// into its home, run from a dev tab) never takes an installed Marshell's hooks out of the real CLI configs. It
    /// writes only under the scratch roots the variables name, the same allow-list as the app's (`DevFence`), and
    /// there are roots only in a live check whose `MARSHELL_HOME` names a scratch home: a plain run writes nothing.
    /// With no profile it refuses every write.
    fence: Option<DevFence>,
}

impl Launch {
    fn of(dev: bool, env: &dyn Fn(&str) -> Option<String>, os_profile: Option<PathBuf>) -> Self {
        use marshell_core::paths;
        let set = env(&brand::env_var("HOME")).filter(|home| !home.is_empty());
        // A dev build is in scratch mode only in a live check (`MARSHELL_LIVE_CHECK=1`, the owner's ruling of
        // 2026-12-05) whose `MARSHELL_HOME` is a scratch home: otherwise, a set `MARSHELL_HOME` (`~/.marshell`
        // included) is ignored and the home is `~/.marshell-dev`, as the app's (#323's review, round 3).
        let live_check = paths::live_check_from(env(&paths::live_check_var()).as_deref());
        let scratch = paths::scratch_home_from(set.clone().map(Into::into), live_check, os_profile.as_deref());
        let dev_home =
            || paths::dev_home_from(None, false, os_profile.clone()).map(|home| home.to_string_lossy().into_owned());
        // With no profile there is no dev home: no home at all, rather than the one `MARSHELL_HOME` names.
        let home_var = if !dev || scratch { set } else { dev_home() };
        // Every dev build is fenced; with no profile the fence refuses every write (`DevFence::profile`).
        let fence = dev.then(|| DevFence::from_parts(env, os_profile.clone(), scratch));
        Self {
            home_var,
            os_profile,
            fence,
        }
    }

    /// The variable `name` as a command reads it: `MARSHELL_HOME` is this run's, the rest as `env` has them.
    fn var(&self, name: &str, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
        if name == brand::env_var("HOME") {
            self.home_var.clone()
        } else {
            env(name)
        }
    }

    /// This run's Marshell home: the one `MARSHELL_HOME` names as `var` reads it, else `~/.marshell`.
    fn home(&self) -> Option<PathBuf> {
        match &self.home_var {
            Some(home) => Some(PathBuf::from(home)),
            None => self
                .os_profile
                .as_ref()
                .map(|profile| profile.join(brand::HOME_DIR_NAME)),
        }
    }
}

/// The person's home folder: where `.claude` lives.
fn user_home() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, String)]) -> impl Fn(&str) -> Option<String> + use<> {
        let pairs: Vec<(String, String)> = pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        move |name: &str| pairs.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    }

    /// A dev `marshell` with no `MARSHELL_HOME` takes `~/.marshell-dev`, as the app does, for every command and for
    /// `uninstall`'s home, so it never touches an installed Marshell's `~/.marshell/bin`; and it is fenced. A release one
    /// keeps `~/.marshell` and has no fence.
    #[test]
    fn a_dev_cli_with_no_home_set_takes_the_dev_home_and_is_fenced() {
        let profile = PathBuf::from("profile");
        let none = vars(&[("CODEX_HOME", "codex".into())]);
        let dev = Launch::of(true, &none, Some(profile.clone()));
        let dev_home = profile.join(".marshell-dev");
        assert_eq!(dev.home(), Some(dev_home.clone()));
        assert_eq!(
            dev.var("MARSHELL_HOME", &none),
            Some(dev_home.to_string_lossy().into_owned())
        );
        assert_eq!(dev.var("CODEX_HOME", &none), Some("codex".to_string()));
        assert!(dev.fence.is_some());

        let release = Launch::of(false, &none, Some(profile.clone()));
        assert_eq!(release.home(), Some(profile.join(".marshell")));
        assert_eq!(release.var("MARSHELL_HOME", &none), None);
        assert!(release.fence.is_none());
    }

    /// A dev `marshell` that finds no profile (the OS reports none and `USERPROFILE` is unset) is still fenced, and
    /// the fence fails closed: a permanent `CODEX_HOME`, which the config guard opens, is refused, scratch
    /// `MARSHELL_HOME` or not.
    #[test]
    fn a_dev_cli_with_no_profile_is_fenced_shut() {
        use marshell_core::config::guard::{Guard, Refusal, agent_homes};
        let root = tempfile::tempdir().unwrap();
        let root = marshell_core::projects::canonical(root.path());
        let (codex, home) = (root.join("codex"), root.join("home"));
        let codex_text = codex.to_string_lossy().into_owned();
        let home_text = home.to_string_lossy().into_owned();
        for pairs in [
            vec![("CODEX_HOME", codex_text.clone())],
            vec![("CODEX_HOME", codex_text.clone()), ("MARSHELL_HOME", home_text.clone())],
        ] {
            let env = vars(&pairs);
            let fence = Launch::of(true, &env, None)
                .fence
                .expect("a dev CLI with no profile is fenced");
            let guard = Guard::new(agent_homes(&env, &home).open, vec![], home.clone());
            let file = codex.join("hooks.json");
            assert!(guard.check(&file).is_ok(), "{pairs:?}");
            assert_eq!(guard.fenced(fence).check(&file), Err(Refusal::DevBuild), "{pairs:?}");
        }
    }

    /// A set `MARSHELL_HOME` wins in a release build, and in a dev build only in a live check (`MARSHELL_LIVE_CHECK=1`,
    /// the owner's ruling of 2026-12-05). A release build ignores the marker.
    #[test]
    fn a_set_home_wins_in_a_release_build_and_a_live_check() {
        let profile = PathBuf::from("profile");
        let plain = vars(&[("MARSHELL_HOME", "scratch-home".into())]);
        let live = vars(&[
            ("MARSHELL_HOME", "scratch-home".into()),
            ("MARSHELL_LIVE_CHECK", "1".into()),
        ]);
        for (dev, env) in [(false, &plain), (false, &live), (true, &live)] {
            let launch = Launch::of(dev, env, Some(profile.clone()));
            assert_eq!(launch.home(), Some(PathBuf::from("scratch-home")), "{dev}");
            assert_eq!(launch.var("MARSHELL_HOME", env), Some("scratch-home".to_string()));
        }
        let release = Launch::of(false, &live, Some(profile.clone()));
        assert!(release.fence.is_none());
    }

    /// In a live check a dev `marshell` keeps a set `MARSHELL_HOME` only when it is a scratch home: set to the installed
    /// `~/.marshell` or to `~/.marshell-dev`, by any case or a trailing separator, its home (every command's, and the
    /// one `uninstall` empties, `Launch::home`) is `~/.marshell-dev`, never the installed one, so a dev uninstall never
    /// removes an installed Marshell's `bin` or git sandbox (#323's review, round 3). A scratch home is still kept.
    #[test]
    fn a_live_check_cli_keeps_only_a_scratch_home() {
        let profile = PathBuf::from("profile");
        let dev_home = profile.join(".marshell-dev");
        for name in [".marshell", ".marshell-dev"] {
            let own = profile.join(name).to_string_lossy().into_owned();
            let mut spellings = vec![own.clone(), format!("{own}{}", std::path::MAIN_SEPARATOR)];
            if cfg!(windows) {
                spellings.push(own.to_uppercase());
                spellings.push(format!("{}{}", own.to_uppercase(), std::path::MAIN_SEPARATOR));
            }
            for spelt in spellings {
                let env = vars(&[("MARSHELL_HOME", spelt.clone()), ("MARSHELL_LIVE_CHECK", "1".into())]);
                let launch = Launch::of(true, &env, Some(profile.clone()));
                assert_eq!(launch.home(), Some(dev_home.clone()), "{spelt}");
                assert_eq!(
                    launch.var("MARSHELL_HOME", &env),
                    Some(dev_home.to_string_lossy().into_owned()),
                    "{spelt}"
                );
                assert_ne!(launch.home(), Some(profile.join(".marshell")), "{spelt}");
            }
        }
        let env = vars(&[
            ("MARSHELL_HOME", "scratch-home".into()),
            ("MARSHELL_LIVE_CHECK", "1".into()),
        ]);
        let launch = Launch::of(true, &env, Some(profile.clone()));
        assert_eq!(launch.home(), Some(PathBuf::from("scratch-home")));
    }

    /// Without the live-check marker, a dev `marshell` ignores a permanently set `MARSHELL_HOME` and every CLI home
    /// variable: its home is `~/.marshell-dev`, it has no scratch roots, and what `CODEX_HOME` names is refused, so it
    /// never shares an installed Marshell's home or writes the real Codex config (#323's review). With the marker, the
    /// same variables are a live check's: its home and roots as before.
    #[test]
    fn a_dev_cli_is_in_scratch_mode_only_with_the_live_check_marker() {
        use marshell_core::config::guard::{Guard, Refusal};
        let root = tempfile::tempdir().unwrap();
        let root = marshell_core::projects::canonical(root.path());
        let profile = root.join("me");
        let (home, codex) = (root.join("data").join("home"), root.join("data").join("codex"));
        let text = |path: &PathBuf| path.to_string_lossy().into_owned();
        let mut pairs = vec![("MARSHELL_HOME", text(&home)), ("CODEX_HOME", text(&codex))];
        let file = codex.join("hooks.json");
        let release = Guard::new(vec![profile.clone(), codex.clone()], vec![], home.clone());

        let plain = Launch::of(true, &vars(&pairs), Some(profile.clone()));
        assert_eq!(plain.home(), Some(profile.join(".marshell-dev")));
        assert_eq!(
            plain.var("MARSHELL_HOME", &vars(&pairs)),
            Some(text(&profile.join(".marshell-dev")))
        );
        let fence = plain.fence.unwrap();
        assert!(fence.roots.is_empty(), "{fence:?}");
        assert_eq!(release.clone().fenced(fence).check(&file), Err(Refusal::DevBuild));

        pairs.push(("MARSHELL_LIVE_CHECK", "1".into()));
        let live = Launch::of(true, &vars(&pairs), Some(profile.clone()));
        assert_eq!(live.home(), Some(home.clone()));
        let fence = live.fence.unwrap();
        assert!(!fence.roots.is_empty(), "{fence:?}");
        assert!(release.fenced(fence).check(&file).is_ok());
    }

    /// The owner's ruling (2026-12-05): a dev CLI writes only under the scratch roots the variables name, the app's
    /// allow-list, and there are roots only when `MARSHELL_HOME` names a scratch home, as a live check sets it. On a
    /// plain run, and on the dev home a dev app hands its tabs, it writes nothing: not what `CODEX_HOME` names, and
    /// not a project.
    #[test]
    fn a_dev_cli_writes_only_under_scratch_roots_beside_a_scratch_home() {
        use marshell_core::config::guard::{Guard, Refusal};
        let root = tempfile::tempdir().unwrap();
        let root = marshell_core::projects::canonical(root.path());
        let profile = root.join("me");
        let (codex, project) = (root.join("lc").join("codex"), root.join("proj"));
        let settings = root.join("lc").join("claude").join("claude.json");
        let text = |path: &PathBuf| path.to_string_lossy().into_owned();
        let dev_home = text(&profile.join(".marshell-dev"));
        let scratch = text(&root.join("lc").join("home"));
        for (home, opens) in [(None, false), (Some(dev_home), false), (Some(scratch), true)] {
            let mut pairs = vec![
                ("MARSHELL_CLAUDE_SETTINGS", text(&settings)),
                ("CODEX_HOME", text(&codex)),
                ("MARSHELL_LIVE_CHECK", "1".to_string()),
            ];
            pairs.extend(home.clone().map(|home| ("MARSHELL_HOME", home)));
            let fence = Launch::of(true, &vars(&pairs), Some(profile.clone())).fence.unwrap();
            assert_eq!(fence.claude_settings.is_some(), opens, "{home:?}");
            assert_eq!(!fence.roots.is_empty(), opens, "{home:?}");
            let release = Guard::new(
                vec![profile.clone(), codex.clone(), project.clone()],
                vec![],
                root.join("lc").join("home"),
            );
            let dev = release.clone().fenced(fence);
            for file in [codex.join("hooks.json"), settings.clone()] {
                let expected = if opens { Ok(()) } else { Err(Refusal::DevBuild) };
                assert_eq!(dev.check(&file).map(|_| ()), expected, "{home:?} {}", file.display());
            }
            let file = project.join("AGENTS.md");
            assert!(release.check(&file).is_ok(), "{}", file.display());
            assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{home:?}");
        }
    }
}
