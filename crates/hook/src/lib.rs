//! The bridge between an agent CLI's hooks and the Marshell core. Every failure exits 0 with no
//! output and one line in `<home>/logs/bridge.log`; the token and the stdin body are never logged.

pub mod args;
mod codex_daemon;
mod context;
pub mod elevation;
pub mod endpoint;
pub use codex_daemon::ancestor_pids;
mod job;
pub mod log;
mod permission;
pub mod post;
pub mod record;
pub mod shell;
pub mod statusline;

use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use marshell_protocol::{brand, hook::HookRole};

use args::Args;
use post::PostError;

type Env<'a> = &'a dyn Fn(&str) -> Option<String>;
type Ancestors<'a> = &'a dyn Fn() -> Vec<String>;

/// Runs one bridge call and returns the bytes to print. `argv` is the arguments after the program
/// name. The caller prints the result and exits 0; nothing else sets the exit code.
pub fn run(argv: &[String], stdin: &mut dyn Read, env: Env) -> Vec<u8> {
    run_with(argv, stdin, env, &codex_daemon::ancestors)
}

/// `run`, with this process's ancestors' image paths (parent first) read by `ancestors`.
pub fn run_with(argv: &[String], stdin: &mut dyn Read, env: Env, ancestors: Ancestors) -> Vec<u8> {
    let home = endpoint::home(env);
    let args = match args::parse(argv) {
        Ok(a) => a,
        Err(e) => {
            if let Some(home) = &home {
                log::line(home, "-", &format!("bad arguments: {e}"));
            }
            return Vec::new();
        }
    };
    catch_unwind(AssertUnwindSafe(|| call(&args, stdin, env, ancestors, home.as_deref()))).unwrap_or_else(|_| {
        if let Some(home) = &home {
            log::line(home, args.role.as_str(), "internal error");
        }
        Vec::new()
    })
}

fn call(args: &Args, stdin: &mut dyn Read, env: Env, ancestors: Ancestors, home: Option<&Path>) -> Vec<u8> {
    let role = args.role;
    let fail = |msg: &str| {
        if let Some(home) = home {
            log::line(home, role.as_str(), msg);
        }
        Vec::new()
    };
    let not_claudes = runs_for_another(args, env);
    if role == HookRole::Statusline {
        // The original's own stdin is never capped: only the copy sent to the core is.
        let mut bytes = Vec::new();
        if let Err(e) = stdin.read_to_end(&mut bytes) {
            return fail(&format!("cannot read stdin: {e}"));
        }
        // The person's own line runs whoever runs it; only Claude Code's own reaches the core.
        return statusline::run(home, &args.agent, &bytes, env, args.no_chain, !not_claudes);
    }
    if not_claudes {
        return Vec::new();
    }
    let body = match post::read_capped(stdin) {
        Ok(Some(b)) => with_event(b, args.event.as_deref()),
        Ok(None) => return fail("stdin is over 1 MiB, nothing posted"),
        Err(e) => return fail(&format!("cannot read stdin: {e}")),
    };
    if role == HookRole::Record
        && let Some(home) = home
    {
        let dir = record::dir(env, home, &args.agent);
        if let Err(e) = record::save(&dir, args.event.as_deref().unwrap_or(role.as_str()), &body) {
            fail(&format!("cannot save the recording: {e}"));
        }
    }
    let tab = env(&brand::env_var("TAB_ID"))
        .filter(|t| !t.is_empty())
        // Codex's shared daemon keeps the tab id of the Codex that started it (slice 6a decision 12).
        .filter(|_| !(args.agent == "codex" && codex_daemon::runs_in_daemon(&ancestors())));
    if role == HookRole::Permission && tab.is_none() {
        // The core answers a request from outside Marshell with 204, so there is nothing to ask.
        return neutral(args);
    }
    // An administrator session's bridge answers only its own Marshell and passes on no saved rules
    // (slice 6j2 decision 12).
    let elevated = elevation::is_elevated();
    let found = if elevated {
        endpoint::discover_elevated(env, &codex_daemon::ancestor_pids())
    } else {
        endpoint::discover(env)
    };
    let Some((_, port, token)) = found else {
        return neutral(args);
    };
    let budget = post::budget(role);
    match post::post(port, &token, args, tab.as_deref(), &body, budget) {
        Ok((200, bytes)) if role == HookRole::Permission => {
            if permission::accepted(&args.agent, &bytes, &body, elevated) {
                bytes
            } else {
                fail("the answer is not one Marshell gives, nothing printed")
            }
        }
        Ok((200, bytes)) if role == HookRole::Event => {
            if context::accepted(&args.agent, &bytes) {
                bytes
            } else {
                fail("the answer is not one Marshell gives, nothing printed")
            }
        }
        Ok((200, bytes)) if role == HookRole::Context => bytes,
        Ok((status, _)) if (200..300).contains(&status) => neutral(args),
        Ok((status, _)) => fail(&format!("the core answered {status}")),
        Err(PostError::Closed) => neutral(args),
        Err(PostError::Failed(msg)) => fail(&msg.replace(&token, "***")),
    }
}

/// Whether this Claude Code call comes from another harness that runs Claude Code's settings, whose events and status
/// lines are not Claude's: the core would take them for Claude Code's and name the tab after it (a recognised harness
/// is never named through a supported one's hooks).
/// - Grok Build runs Claude Code's hooks from `.claude/settings*.json`, with `GROK_HOOK_EVENT` set.
/// - Copilot CLI runs a trusted project's `.claude/settings.json` hooks with `COPILOT_CLI` set and no `COPILOT_HOOK_DIR`
///   (6n1 spike Q14).
///
/// Inside WSL this Windows program sees a Linux variable only when `WSLENV` names it, so the entries Marshell writes in
/// a distro's Claude Code settings add both names to it (`DISTRO_WSLENV` in the core's Claude Code hooks).
fn runs_for_another(args: &Args, env: Env) -> bool {
    args.agent == "claude"
        && ["GROK_HOOK_EVENT", "COPILOT_CLI"]
            .iter()
            .any(|name| env(name).is_some_and(|v| !v.is_empty()))
}

/// What a call without an answer from the core prints: the permission role's neutral bytes, nothing
/// for every other role.
fn neutral(args: &Args) -> Vec<u8> {
    match args.role {
        HookRole::Permission => permission::neutral(&args.agent).to_vec(),
        _ => Vec::new(),
    }
}

/// `body` with `"hook_event_name": <event>` added when it is a JSON object that has none. An existing
/// name is never replaced, and anything that is not an object is returned as it is.
fn with_event(body: Vec<u8>, event: Option<&str>) -> Vec<u8> {
    let Some(event) = event else {
        return body;
    };
    match serde_json::from_slice::<serde_json::Value>(&body) {
        Ok(serde_json::Value::Object(mut object)) if !object.contains_key("hook_event_name") => {
            object.insert("hook_event_name".into(), event.into());
            serde_json::to_vec(&object).unwrap_or(body)
        }
        _ => body,
    }
}
