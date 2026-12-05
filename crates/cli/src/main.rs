//! `marshell`: the command line program. `list`, `send`, `new`, `focus` and `open` drive the running app (and `new` and
//! `focus` can start it), `uninstall` takes Marshell out.

mod args;
mod client;
mod focus;
mod list;
mod new;
mod open;
mod send;
mod start;
mod uninstall;

use args::Command;
use std::io::{IsTerminal, stderr, stdin, stdout};
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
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
        Ok(Command::List { json }) => {
            let env = |name: &str| std::env::var(name).ok();
            exit(list::run(&env, json, &mut stdout(), &mut stderr()))
        }
        Ok(Command::Send { terminal, text }) => {
            let env = |name: &str| std::env::var(name).ok();
            exit(send::run(&env, &terminal, &text, &mut stdout(), &mut stderr()))
        }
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
            let env = |name: &str| std::env::var(name).ok();
            let tty = stdin().is_terminal();
            let code = new::run(
                &env,
                options,
                &current,
                tty,
                &mut stdin().lock(),
                &mut stdout(),
                &mut stderr(),
            );
            exit(code)
        }
        Ok(Command::Focus { terminal, start }) => {
            let env = |name: &str| std::env::var(name).ok();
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
            let env = |name: &str| std::env::var(name).ok();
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
            let home = match marshell_core::paths::home_dir() {
                Ok(home) => home,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::from(1);
                }
            };
            let Some(user_home) = user_home() else {
                eprintln!("Could not find your home folder.");
                return ExitCode::from(1);
            };
            let env = |name: &str| std::env::var(name).ok();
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
                dev_fence(),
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

fn exit(code: i32) -> ExitCode {
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

/// The fence a dev build puts round the real CLI configs, so a debug `marshell uninstall` (one a `pnpm tauri dev` run
/// copied into its home, run from a dev tab) never takes an installed Marshell's hooks out of them (#307). A release
/// build has none. Decided here, at the entry point, and passed down: the tests are debug builds too, and say
/// themselves whether a run is fenced.
fn dev_fence() -> Option<marshell_core::config::guard::DevFence> {
    if cfg!(debug_assertions) {
        marshell_core::config::guard::DevFence::from_env()
    } else {
        None
    }
}

/// The person's home folder: where `.claude` lives.
fn user_home() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}
