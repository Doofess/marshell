//! Claude Code's hook entries and status line, planned as config changes (PLAN §4, §6). Nothing here
//! touches a file: a plan is built from the text of the settings file and the chain file, and the
//! config service previews, snapshots and writes it. Every doubt fails closed: a file that does not
//! parse, or a `hooks` value of the wrong shape, gives an error and no edits.

use crate::agents::common::{Bridge, chain_delete, is_ours, statusline_left_note};
use crate::config::hash::hash_bytes;
use crate::config::jsonc::{parse_problem, read_value};
#[cfg(test)]
use crate::paths;
use crate::profiles::detect::posix_quote;
use serde_json::{Value, json};
use stackade_protocol::agents::{HookInstall, HookPlanRequest};
use stackade_protocol::config::{Applies, ChangeSet, ConfigScope, EditOp, FileEdit};
use std::path::{Path, PathBuf};

/// The events whose hooks carry live status, in the order they are installed.
pub const STATUS_EVENTS: [&str; 10] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "Notification",
    "Stop",
    "StopFailure",
    "SubagentStart",
    "SubagentStop",
    "SessionEnd",
];

const AGENT: &str = "claude";
const HOOK_TIMEOUT: u64 = 5;
/// `SessionEnd` may take 3 s at most.
const SESSION_END_TIMEOUT: u64 = 2;
const PERMISSION_EVENT: &str = "PermissionRequest";

/// What removing the hooks would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovePlan {
    pub changes: ChangeSet,
    /// The person changed `statusLine` since the install; it is left alone.
    pub statusline_left: bool,
}

/// `STACKADE_CLAUDE_SETTINGS` when it is set and not empty, else `<user home>/.claude/settings.json`.
pub fn settings_path(env: &dyn Fn(&str) -> Option<String>, user_home: &Path) -> PathBuf {
    match env("STACKADE_CLAUDE_SETTINGS") {
        Some(path) if !path.trim().is_empty() => PathBuf::from(path),
        _ => user_home.join(".claude").join("settings.json"),
    }
}

/// Which config layer a Claude settings file is: `settings.local.json` is Local, the one in
/// `<user home>/.claude` is User, any other is the project's.
pub fn scope_of(path: &Path, user_home: &Path) -> ConfigScope {
    if path
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("settings.local.json"))
    {
        return ConfigScope::Local;
    }
    let normal = |p: &Path| {
        let s = forward(p).trim_end_matches('/').to_string();
        if cfg!(windows) { s.to_lowercase() } else { s }
    };
    if normal(path) == normal(&user_home.join(".claude").join("settings.json")) {
        ConfigScope::User
    } else {
        ConfigScope::Project
    }
}

fn forward(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
fn bridge_path(home: &Path) -> String {
    forward(&paths::bridge_exe(home))
}

/// The status line command: the quoted bridge path, forward slashes (PLAN §4). In a distro, which keeps no chain,
/// the Linux path is single-quoted for `sh` and the command says `--no-chain`.
fn statusline_of(bridge: &Bridge) -> String {
    match bridge.distro() {
        None => format!("\"{}\" statusline --agent {AGENT} --tag {TAG}", bridge.path()),
        Some(_) => distro_command(bridge, &format!("statusline --agent {AGENT} --tag {TAG} --no-chain")),
    }
}

/// A distro's command for the bridge with `rest` after it: one shell string, `sh -c` running `DISTRO_WSLENV` with the
/// single-quoted Linux path as `$0`. Whole on its own, so a harness that reads only `command` (Grok Build has no `args`)
/// runs all of it, and `sh` takes its script from `-c`, never from the hook's JSON on stdin.
fn distro_command(bridge: &Bridge, rest: &str) -> String {
    format!(
        "{DISTRO_SH} -c {} {} {rest}",
        posix_quote(DISTRO_WSLENV),
        posix_quote(&bridge.path())
    )
}

/// The shell a distro's entries run the bridge through, by its full path: it holds in every distro, whatever shell the
/// person or Claude Code would pick.
const DISTRO_SH: &str = "/bin/sh";

/// The script `sh` runs the bridge (`$0`) with, its arguments after it: Grok Build and Copilot CLI run Claude Code's
/// hooks with `GROK_HOOK_EVENT` or `COPILOT_CLI` set, and a variable reaches a Windows program through interop only
/// when `WSLENV` names it (`docs/research/2026-11-06-copilot-cli.md`, WSL), so they are added to the person's own
/// `WSLENV`, which comes first. `/w`: only from WSL into a Windows program. With them the bridge never takes another
/// harness's call for Claude Code's (`runs_for_another` in the bridge).
const DISTRO_WSLENV: &str = r#"WSLENV="${WSLENV:+$WSLENV:}GROK_HOOK_EVENT/w:COPILOT_CLI/w" exec "$0" "$@""#;

/// StackADE's hook entry for `event` where `bridge` is: on Windows the exec form with the bare bridge path
/// (`hook_entry_at`), in a distro one shell string with no `args` (`distro_command`), so that a harness that drops
/// `args` never runs a bare `sh` that would read the hook's JSON on stdin as a script.
fn hook_entry_for(bridge: &Bridge, event: &str) -> Value {
    let mut entry = hook_entry_at(&bridge.path(), event);
    if bridge.distro().is_some()
        && let Some(object) = entry.as_object_mut()
        && let Some(Value::Array(args)) = object.remove("args")
    {
        let rest: Vec<&str> = args.iter().filter_map(Value::as_str).collect();
        object.insert("command".into(), json!(distro_command(bridge, &rest.join(" "))));
    }
    entry
}

pub fn statusline_command(home: &Path) -> String {
    statusline_of(&Bridge::local(home))
}

/// A hook entry in the exec form: `command` is the bare bridge path, the role and tag in `args`.
fn hook_entry_at(bridge: &str, event: &str) -> Value {
    json!({
        "type": "command",
        "command": bridge,
        "args": [if event == PERMISSION_EVENT { "permission" } else { "event" }, "--agent", AGENT, "--tag", TAG],
        "timeout": match event {
            PERMISSION_EVENT => 600,
            "SessionEnd" => SESSION_END_TIMEOUT,
            _ => HOOK_TIMEOUT,
        },
    })
}

#[cfg(test)]
fn hook_entry(home: &Path, event: &str) -> Value {
    hook_entry_at(&bridge_path(home), event)
}

/// An RFC 6901 token.
fn esc(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

pub use crate::agents::common::{PlanError, TAG};

// ---- reading the settings ----

fn not_an_object(path: &Path, pointer: impl Into<String>) -> PlanError {
    PlanError::NotAnObject {
        path: path.to_path_buf(),
        pointer: pointer.into(),
    }
}

/// The settings as a value (a missing file is `{}`), checked for the shapes a plan relies on.
fn parse_settings(path: &Path, text: Option<&str>) -> Result<Value, PlanError> {
    let Some(text) = text else { return Ok(json!({})) };
    let Ok(settings) = read_value(text) else {
        let problem = parse_problem(text).unwrap_or((1, "The file does not parse.".to_string()));
        return Err(PlanError::DoesNotParse {
            path: path.to_path_buf(),
            problem,
        });
    };
    let Some(root) = settings.as_object() else {
        return Err(not_an_object(path, ""));
    };
    if let Some(line) = root.get("statusLine")
        && !line.is_null()
        && !line.is_object()
    {
        return Err(not_an_object(path, "/statusLine"));
    }
    if let Some(hooks) = root.get("hooks") {
        let Some(hooks) = hooks.as_object() else {
            return Err(not_an_object(path, "/hooks"));
        };
        for (event, groups) in hooks {
            let Some(groups) = groups.as_array() else {
                return Err(not_an_object(path, format!("/hooks/{}", esc(event))));
            };
            for (i, group) in groups.iter().enumerate() {
                if group.get("hooks").is_some_and(|h| !h.is_array()) {
                    return Err(not_an_object(path, format!("/hooks/{}/{i}/hooks", esc(event))));
                }
            }
        }
    }
    Ok(settings)
}

/// How many of StackADE's entries the settings hold, in any event.
fn ours_total(settings: &Value) -> usize {
    entries_of(settings).filter(|(_, e)| is_ours(e)).count()
}

/// Every hook entry as (event, entry); anything of an unexpected shape is skipped.
fn entries_of(settings: &Value) -> impl Iterator<Item = (&str, &Value)> {
    settings
        .get("hooks")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(event, groups)| groups.as_array().map(|g| (event.as_str(), g)))
        .flat_map(|(event, groups)| {
            groups
                .iter()
                .filter_map(|g| g.get("hooks").and_then(Value::as_array))
                .flatten()
                .map(move |entry| (event, entry))
        })
}

/// The pointers that take StackADE's entries out, highest index first so none shifts another.
/// A group holding nothing else goes whole. With `prune`, an event left without groups goes, and
/// `/hooks` itself when every event in it went.
fn removal_pointers(settings: &Value, prune: bool) -> Vec<String> {
    let Some(hooks) = settings.get("hooks").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut events_gone = 0;
    for (event, groups) in hooks {
        let Some(groups) = groups.as_array() else { continue };
        let event_pointer = format!("/hooks/{}", esc(event));
        let mut ops = Vec::new();
        let mut groups_gone = 0;
        let mut found = false;
        for (gi, group) in groups.iter().enumerate().rev() {
            let Some(entries) = group.get("hooks").and_then(Value::as_array) else {
                continue;
            };
            let ours: Vec<usize> = (0..entries.len()).filter(|&i| is_ours(&entries[i])).collect();
            if ours.is_empty() {
                continue;
            }
            found = true;
            if ours.len() == entries.len() && group.as_object().is_some_and(|o| o.len() == 1) {
                ops.push(format!("{event_pointer}/{gi}"));
                groups_gone += 1;
            } else {
                ops.extend(ours.iter().rev().map(|ei| format!("{event_pointer}/{gi}/hooks/{ei}")));
            }
        }
        // An empty approval list is what an earlier approvals-off install left behind: it counts as StackADE's.
        if !found && !(event == PERMISSION_EVENT && groups.is_empty()) {
            continue;
        }
        if prune && groups_gone == groups.len() {
            out.push(event_pointer);
            events_gone += 1;
        } else {
            out.extend(ops);
        }
    }
    if prune && events_gone > 0 && events_gone == hooks.len() {
        return vec!["/hooks".to_string()];
    }
    out
}

/// A command that is StackADE's status line.
fn line_is_ours(line: &Value) -> bool {
    line.get("command")
        .and_then(Value::as_str)
        .is_some_and(|c| c.contains(&format!("--tag {TAG}")))
}

// ---- inspect ----

pub struct Found {
    pub install: HookInstall,
    /// The PermissionRequest hook is in place.
    pub approve_installed: bool,
    /// A status line that is not StackADE's, or the one the chain keeps.
    pub has_own_statusline: bool,
    /// Ours is in place and the chain holds the user's.
    pub chained: bool,
}

/// The chain file's value, `{"statusLine": ...}`, holds a status line of the user's own.
fn chain_holds_users_line(chain: Option<&Value>) -> bool {
    chain
        .and_then(|c| c.get("statusLine"))
        .is_some_and(|s| s.is_object() && !line_is_ours(s))
}

/// The chain can be forwarded to: it holds the user's line, or says they had none.
fn chain_usable(chain: Option<&Value>) -> bool {
    chain_holds_users_line(chain) || chain.and_then(|c| c.get("statusLine")).is_some_and(Value::is_null)
}

/// What the settings (and the chain file's value, `{"statusLine": ...}`) say about the install.
pub fn inspect(settings: &Value, chain: Option<&Value>, home: &Path) -> Found {
    inspect_for(settings, chain, &Bridge::local(home))
}

/// `inspect` for the entries of `bridge`: the local one, or a distro's, whose entries name the Linux path and which
/// keeps no chain, so a status line there needs none.
pub fn inspect_for(settings: &Value, chain: Option<&Value>, bridge: &Bridge) -> Found {
    let line = settings.get("statusLine").filter(|l| l.is_object());
    let line_ours = line.is_some_and(line_is_ours);

    let chain_holds_users = chain_holds_users_line(chain);
    let chain_usable = chain_usable(chain) || bridge.distro().is_some();
    let line_current = line.is_some_and(|l| l.get("command").and_then(Value::as_str) == Some(&statusline_of(bridge)));

    let bridge_exists = bridge.exists();
    let exact_events = STATUS_EVENTS
        .iter()
        .filter(|event| {
            let mut ours = entries_of(settings).filter(|(e, entry)| e == *event && is_ours(entry));
            let expected = hook_entry_for(bridge, event);
            match (ours.next(), ours.next()) {
                (Some((_, entry)), None) => {
                    entry["command"] == expected["command"] && entry["args"] == expected["args"]
                }
                _ => false,
            }
        })
        .count();
    let total = ours_total(settings);
    let mut permission = entries_of(settings).filter(|(event, entry)| *event == PERMISSION_EVENT && is_ours(entry));
    let permission_exact = matches!((permission.next(), permission.next()), (Some((_, entry)), None) if *entry == hook_entry_for(bridge, PERMISSION_EVENT));

    let install = if total == 0 && !line_ours {
        HookInstall::None
    } else if !bridge_exists {
        HookInstall::Orphaned
    } else if exact_events == STATUS_EVENTS.len()
        && total == exact_events + usize::from(permission_exact)
        && (!line_ours || (chain_usable && line_current))
    {
        HookInstall::Installed
    } else {
        HookInstall::Partial
    };
    Found {
        install,
        approve_installed: permission_exact && bridge_exists,
        has_own_statusline: (line.is_some() && !line_ours) || (line_ours && chain_holds_users),
        chained: line_ours && chain_holds_users,
    }
}

// ---- plans ----

fn edit(path: &Path, scope: ConfigScope, op: EditOp, text: Option<&str>) -> FileEdit {
    FileEdit {
        path: path.to_string_lossy().into_owned(),
        scope,
        op,
        expected_hash: text.map(|t| hash_bytes(t.as_bytes())),
        applies: Applies::NewSessions,
    }
}

fn set(pointer: impl Into<String>, value: &Value) -> EditOp {
    EditOp::JsonSet {
        pointer: pointer.into(),
        value: value.to_string(),
    }
}

fn remove_op(pointer: String) -> EditOp {
    EditOp::JsonRemove { pointer }
}

/// The plan for status hooks, the status line and optional approval. Status off leaves status alone.
///
/// StackADE's existing entries come out first (so a rerun never duplicates), then one group per
/// event goes in at the end, after the user's own. A status line that is already StackADE's keeps its
/// place and is only pointed at this home's bridge. The chain is written only when it has nothing usable,
/// and then as null, so the chain never holds StackADE's own command.
///
/// `chain` is the chain file, `None` in a distro (see `Bridge::Distro`): there the chain is neither read nor
/// written, a status line that is not StackADE's stays as it is, and StackADE's own line says `--no-chain`.
pub fn install_plan(
    settings_path: &Path,
    user_home: &Path,
    text: Option<&str>,
    chain_text: Option<&str>,
    chain: Option<&Path>,
    bridge: &Bridge,
    want: &HookPlanRequest,
) -> Result<ChangeSet, PlanError> {
    let title = "Set up Claude Code hooks".to_string();
    let settings = parse_settings(settings_path, text)?;
    let scope = scope_of(settings_path, user_home);
    let mut ops: Vec<EditOp> = removal_pointers(&settings, false)
        .into_iter()
        .filter(|p| want.status || p.starts_with("/hooks/PermissionRequest/"))
        .map(remove_op)
        .collect();

    // Status arrays stay in place for the appends below. Only an approval array we no longer need is pruned,
    // whole, so an emptied `PermissionRequest` list is not left behind.
    let permission_pointer = format!("/hooks/{PERMISSION_EVENT}");
    if !want.approve
        && removal_pointers(&settings, true)
            .iter()
            .any(|p| p == &permission_pointer || p == "/hooks")
    {
        ops.retain(|op| !matches!(op, EditOp::JsonRemove { pointer } if pointer.starts_with(&format!("{permission_pointer}/"))));
        if settings.pointer(&permission_pointer).is_some() {
            ops.push(remove_op(permission_pointer));
        }
    }

    let existing = settings.get("hooks").and_then(Value::as_object);
    let events = STATUS_EVENTS
        .into_iter()
        .filter(|_| want.status)
        .chain(want.approve.then_some(PERMISSION_EVENT));
    for event in events {
        let group = json!({ "hooks": [hook_entry_for(bridge, event)] });
        if existing.is_some_and(|h| h.contains_key(event)) {
            ops.push(set(format!("/hooks/{}/-", esc(event)), &group));
        } else {
            // Setting `/-` under a missing event would make an object with a "-" key.
            ops.push(set(format!("/hooks/{}", esc(event)), &json!([group])));
        }
    }

    let approval = if want.approve {
        "Adds the PermissionRequest hook for Approve from anywhere"
    } else if entries_of(&settings).any(|(event, entry)| event == PERMISSION_EVENT && is_ours(entry)) {
        "Removes StackADE's PermissionRequest hook"
    } else {
        ""
    };
    if !want.status {
        return Ok(ChangeSet {
            title,
            reason: if approval.is_empty() {
                "Nothing was asked for, so nothing changes.".to_string()
            } else {
                format!("{approval}.")
            },
            edits: ops.into_iter().map(|op| edit(settings_path, scope, op, text)).collect(),
        });
    }

    let ours = statusline_of(bridge);
    let mut chain_edit = None;
    let line = settings.get("statusLine").filter(|l| !l.is_null());
    let how = format!(
        "Adds {} hook entries so StackADE can show what Claude Code is doing",
        STATUS_EVENTS.len()
    );
    let mut tail = "";
    let mut left_alone = None;
    match line {
        Some(line) if line_is_ours(line) => {
            // Ours already: the user's line is never read back from it. A line that runs another home's bridge
            // is pointed at this one, and a chain with nothing to forward to says the user had none.
            if line.get("command").and_then(Value::as_str) != Some(&ours) {
                ops.push(set("/statusLine/command", &json!(ours)));
            }
            let saved = chain_text.and_then(|t| read_value(t).ok());
            if chain.is_some() && !chain_usable(saved.as_ref()) {
                chain_edit = Some(set("/statusLine", &Value::Null));
                tail = ", and runs StackADE's status line on its own, because the saved copy of yours is missing";
            }
        }
        Some(_) if chain.is_none() => left_alone = bridge.distro().map(statusline_left_note),
        Some(line) if want.statusline => {
            ops.push(set("/statusLine/command", &json!(ours)));
            chain_edit = Some(set("/statusLine", line));
            tail = ", and passes your status line through StackADE, which runs it as before";
        }
        Some(_) => {}
        None => {
            ops.push(set("/statusLine", &json!({ "type": "command", "command": ours })));
            chain_edit = Some(set("/statusLine", &Value::Null));
            tail = ", and adds a status line so context and plan data arrive";
        }
    }

    let mut edits: Vec<FileEdit> = ops.into_iter().map(|op| edit(settings_path, scope, op, text)).collect();
    if let (Some(op), Some(chain)) = (chain_edit, chain) {
        edits.push(edit(chain, ConfigScope::Stackade, op, chain_text));
    }
    let mut reason = if approval.is_empty() {
        format!("{how}{tail}.")
    } else {
        format!("{how}{tail}. {approval}.")
    };
    if let Some(note) = left_alone {
        reason = format!("{reason} {note}");
    }
    Ok(ChangeSet { title, reason, edits })
}

/// What the chain file holds for the status line.
enum Saved {
    /// The user's command.
    Command(String),
    /// The user had no status line.
    Nothing,
    /// Missing, unreadable, or naming StackADE's own command.
    Unusable,
}

fn saved_line(chain_text: Option<&str>, in_distro: bool) -> Saved {
    if in_distro {
        return Saved::Nothing;
    }
    let Some(chain) = chain_text.and_then(|t| read_value(t).ok()) else {
        return Saved::Unusable;
    };
    match chain.get("statusLine") {
        Some(Value::Null) => Saved::Nothing,
        Some(line) if line.is_object() && !line_is_ours(line) => match line.get("command").and_then(Value::as_str) {
            Some(command) => Saved::Command(command.to_string()),
            None => Saved::Unusable,
        },
        _ => Saved::Unusable,
    }
}

/// The plan that takes StackADE's entries out and puts the user's status line back.
///
/// The chain file is read for the status line to put back, and goes in the same change set, so one undo
/// brings back both files. A status line that is no longer StackADE's was changed by the person since the
/// install and is left alone.
///
/// In a distro (`distro` is its name) there is no chain: a status line of StackADE's was added by it, and goes,
/// and any other is the person's, left alone.
pub fn remove_plan(
    settings_path: &Path,
    user_home: &Path,
    text: Option<&str>,
    chain_text: Option<&str>,
    chain: Option<&Path>,
    distro: Option<&str>,
) -> Result<RemovePlan, PlanError> {
    let title = "Turn Claude Code hooks off".to_string();
    let settings = parse_settings(settings_path, text)?;
    let scope = scope_of(settings_path, user_home);
    let mut ops: Vec<EditOp> = removal_pointers(&settings, true).into_iter().map(remove_op).collect();
    let removed = ours_total(&settings);

    let mut statusline_left = false;
    let mut line_note = "";
    match settings.get("statusLine") {
        Some(line) if line.is_object() && line_is_ours(line) => match saved_line(chain_text, distro.is_some()) {
            Saved::Command(command) => {
                ops.push(set("/statusLine/command", &json!(command)));
                line_note = "puts your status line back";
            }
            Saved::Nothing => {
                ops.push(remove_op("/statusLine".to_string()));
                line_note = "removes the status line it added";
            }
            Saved::Unusable => {
                ops.push(remove_op("/statusLine".to_string()));
                line_note = "removes its status line, because the saved copy of yours is missing and there is nothing to put back";
            }
        },
        Some(line) if !line.is_null() && (chain_text.is_some() || distro.is_some()) => {
            statusline_left = true;
            line_note = if distro.is_some() {
                "leaves your status line alone, because it is not StackADE's"
            } else {
                "leaves your status line alone, because it was changed since the setup"
            };
        }
        _ => {}
    }

    let chain_edit = chain_delete(chain, chain_text, distro);
    if ops.is_empty() && chain_edit.is_none() {
        return Ok(RemovePlan {
            changes: ChangeSet {
                title,
                reason: "StackADE has no hook entries or status line in this file, so nothing changes.".to_string(),
                edits: Vec::new(),
            },
            statusline_left,
        });
    }
    let entries = match removed {
        0 => String::new(),
        1 => "Removes the hook entry StackADE added".to_string(),
        n => format!("Removes the {n} hook entries StackADE added"),
    };
    let mut reason = match (entries.is_empty(), line_note.is_empty()) {
        (false, false) => format!("{entries} and {line_note}."),
        (false, true) => format!("{entries}."),
        (true, false) => format!("It {line_note}."),
        (true, true) if !ops.is_empty() => {
            "Removes the empty PermissionRequest hook list left by an earlier StackADE.".to_string()
        }
        (true, true) => String::new(),
    };
    let mut edits: Vec<FileEdit> = ops.into_iter().map(|op| edit(settings_path, scope, op, text)).collect();
    if let Some(chain_edit) = chain_edit {
        edits.push(chain_edit);
        let note = "Deletes the saved copy of the status line in StackADE's own folder.";
        reason = if reason.is_empty() {
            note.to_string()
        } else {
            format!("{reason} {note}")
        };
    }
    Ok(RemovePlan {
        changes: ChangeSet { title, reason, edits },
        statusline_left,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::jsonc::{JsonOp, apply_ops};

    const HOME: &str = "C:/Users/test user/.stackade";
    const BOTH: HookPlanRequest = HookPlanRequest {
        status: true,
        statusline: true,
        approve: false,
        skill: false,
        distro: None,
    };

    fn home() -> PathBuf {
        PathBuf::from(HOME)
    }
    fn user_home() -> PathBuf {
        PathBuf::from("C:/Users/test user")
    }
    fn sfile() -> PathBuf {
        PathBuf::from("C:/proj/.claude/settings.local.json")
    }
    fn chain_path() -> PathBuf {
        paths::statusline_chain(&home(), "claude")
    }
    fn bridge() -> String {
        format!("{HOME}/bin/stackade-hook{}", std::env::consts::EXE_SUFFIX)
    }
    fn ours_statusline() -> String {
        format!("\"{}\" statusline --agent claude --tag stade1", bridge())
    }
    fn entry(event: &str) -> Value {
        json!({
            "type": "command",
            "command": bridge(),
            "args": ["event", "--agent", "claude", "--tag", "stade1"],
            "timeout": if event == "SessionEnd" { 2 } else { 5 },
        })
    }
    fn fixture(name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/claude/settings")
            .join(name);
        std::fs::read_to_string(path).unwrap().replace("\r\n", "\n")
    }

    /// The two files a plan touches, as text; `None` is a missing file.
    #[derive(Clone, Default)]
    struct Files {
        settings: Option<String>,
        chain: Option<String>,
    }
    impl Files {
        fn settings(text: &str) -> Self {
            Files {
                settings: Some(text.to_string()),
                chain: None,
            }
        }
        fn settings_value(&self) -> Value {
            read_value(self.settings.as_deref().unwrap()).unwrap()
        }
        fn chain_value(&self) -> Value {
            read_value(self.chain.as_deref().unwrap()).unwrap()
        }
    }

    /// Applies a ChangeSet the way `preview` does: per path, in order, a missing file starting as
    /// `{}`. Every edit must carry the hash of the text the plan was built from.
    fn apply(cs: &ChangeSet, before: &Files) -> Files {
        let mut after = before.clone();
        for e in &cs.edits {
            assert_eq!(e.applies, Applies::NewSessions);
            let is_settings = e.path == sfile().to_string_lossy();
            let is_chain = e.path == chain_path().to_string_lossy();
            assert!(is_settings || is_chain, "unexpected path {}", e.path);
            assert_eq!(e.scope == ConfigScope::Stackade, is_chain, "scope of {}", e.path);
            let original = if is_settings { &before.settings } else { &before.chain };
            assert_eq!(
                e.expected_hash,
                original.as_ref().map(|t| hash_bytes(t.as_bytes())),
                "expected_hash of {}",
                e.path
            );
            let slot = if is_settings {
                &mut after.settings
            } else {
                &mut after.chain
            };
            let next = match &e.op {
                EditOp::JsonSet { pointer, value } => {
                    let v: Value = serde_json::from_str(value).unwrap();
                    apply_ops(slot.as_deref().unwrap_or("{}\n"), &[JsonOp::Set { pointer, value: &v }]).unwrap()
                }
                EditOp::JsonRemove { pointer } => match slot {
                    None => continue,
                    Some(text) => apply_ops(text, &[JsonOp::Remove { pointer }]).unwrap(),
                },
                EditOp::DeleteFile => {
                    assert!(slot.is_some(), "DeleteFile of a missing {}", e.path);
                    assert!(e.expected_hash.is_some(), "DeleteFile needs the hash");
                    *slot = None;
                    continue;
                }
                other => panic!("unexpected op {other:?}"),
            };
            *slot = Some(next);
        }
        after
    }

    fn try_install(files: &Files, want: HookPlanRequest, home: &Path) -> Result<ChangeSet, PlanError> {
        install_plan(
            &sfile(),
            &user_home(),
            files.settings.as_deref(),
            files.chain.as_deref(),
            Some(&paths::statusline_chain(home, AGENT)),
            &Bridge::local(home),
            &want,
        )
    }
    fn install(files: &Files, want: HookPlanRequest) -> (ChangeSet, Files) {
        let cs = try_install(files, want, &home()).unwrap();
        let after = apply(&cs, files);
        (cs, after)
    }
    fn remove(files: &Files) -> (RemovePlan, Files) {
        let plan = remove_plan(
            &sfile(),
            &user_home(),
            files.settings.as_deref(),
            files.chain.as_deref(),
            Some(&chain_path()),
            None,
        )
        .unwrap();
        let after = apply(&plan.changes, files);
        (plan, after)
    }

    fn pointers(cs: &ChangeSet, path: &Path) -> Vec<String> {
        cs.edits
            .iter()
            .filter(|e| e.path == path.to_string_lossy())
            .map(|e| match &e.op {
                EditOp::JsonSet { pointer, .. } | EditOp::JsonRemove { pointer } => pointer.clone(),
                other => panic!("unexpected op {other:?}"),
            })
            .collect()
    }
    /// How many hook entries carry the tag, wherever they sit.
    fn ours_count(v: &Value) -> usize {
        v["hooks"].to_string().matches("\"--tag\"").count()
    }
    fn tagged(v: &Value) -> bool {
        v.to_string().contains("--tag stade1") || v.to_string().contains("\"--tag\",\"stade1\"")
    }

    #[test]
    fn settings_path_prefers_a_non_empty_override() {
        let user = user_home();
        let default = user.join(".claude").join("settings.json");
        let with = |v: Option<&'static str>| {
            move |k: &str| (k == "STACKADE_CLAUDE_SETTINGS").then(|| v.map(String::from)).flatten()
        };
        assert_eq!(
            super::settings_path(&with(Some("D:/x/settings.local.json")), &user),
            PathBuf::from("D:/x/settings.local.json")
        );
        assert_eq!(super::settings_path(&with(Some("")), &user), default);
        assert_eq!(super::settings_path(&with(None), &user), default);
    }

    #[test]
    fn scope_follows_the_file() {
        let user = user_home();
        assert_eq!(
            scope_of(Path::new("C:/p/.claude/settings.local.json"), &user),
            ConfigScope::Local
        );
        assert_eq!(
            scope_of(&user.join(".claude").join("settings.json"), &user),
            ConfigScope::User
        );
        assert_eq!(
            scope_of(Path::new("C:/p/.claude/settings.json"), &user),
            ConfigScope::Project
        );
        let cs = try_install(&Files::settings("{}\n"), BOTH, &home()).unwrap();
        let scopes: Vec<_> = cs.edits.iter().map(|e| (e.path.clone(), e.scope)).collect();
        assert!(scopes.contains(&(sfile().to_string_lossy().into_owned(), ConfigScope::Local)));
        assert!(scopes.contains(&(chain_path().to_string_lossy().into_owned(), ConfigScope::Stackade)));
    }

    #[test]
    fn statusline_command_is_quoted_with_forward_slashes() {
        assert_eq!(super::statusline_command(&home()), ours_statusline());
    }

    /// #797: the entries, written out: an installed setup is complete only while they stay the same, so a change here asks
    /// everybody to set the hooks up again.
    #[test]
    fn the_installed_entries_are_these() {
        let (_, after) = install(&Files::default(), HookPlanRequest { approve: true, ..BOTH });
        let of = |role: &str, timeout: u64| {
            json!([{"hooks": [{
                "type": "command", "command": bridge(),
                "args": [role, "--agent", "claude", "--tag", "stade1"], "timeout": timeout,
            }]}])
        };
        let want = json!({
            "SessionStart": of("event", 5),
            "UserPromptSubmit": of("event", 5),
            "PreToolUse": of("event", 5),
            "PostToolUse": of("event", 5),
            "Notification": of("event", 5),
            "Stop": of("event", 5),
            "StopFailure": of("event", 5),
            "SubagentStart": of("event", 5),
            "SubagentStop": of("event", 5),
            "SessionEnd": of("event", 2),
            "PermissionRequest": of("permission", 600),
        });
        assert_eq!(after.settings_value()["hooks"], want);
    }

    #[test]
    fn install_appends_one_group_per_event() {
        let (cs, after) = install(&Files::settings("{}\n"), BOTH);
        assert_eq!(cs.title, "Set up Claude Code hooks");
        let v = after.settings_value();
        let events: Vec<&str> = v["hooks"].as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(events, STATUS_EVENTS);
        for event in STATUS_EVENTS {
            assert_eq!(v["hooks"][event], json!([{ "hooks": [entry(event)] }]), "{event}");
        }
        assert_eq!(v["hooks"]["SessionEnd"][0]["hooks"][0]["timeout"], 2);
        assert_eq!(v["hooks"]["Stop"][0]["hooks"][0]["timeout"], 5);
    }

    #[test]
    fn an_install_without_subagent_start_is_partial() {
        let (_keep, home) = scratch_home(true);
        // The settings an install made before SubagentStart joined the list.
        let old: Vec<&str> = STATUS_EVENTS.into_iter().filter(|e| *e != "SubagentStart").collect();
        assert_eq!(old.len(), 9);
        let mut hooks = serde_json::Map::new();
        for event in &old {
            hooks.insert((*event).into(), json!([{ "hooks": [hook_entry(&home, event)] }]));
        }
        let settings =
            json!({ "hooks": hooks, "statusLine": { "type": "command", "command": statusline_command(&home) } });
        let chain = json!({ "statusLine": { "type": "command", "command": "echo hi" } });
        let found = inspect(&settings, Some(&chain), &home);
        assert_eq!(found.install, HookInstall::Partial);

        let before = Files {
            settings: Some(settings.to_string()),
            chain: Some(chain.to_string()),
        };
        // The install replaces StackADE's own entries, so the new group is the only change to
        // the result: every event has one group and SubagentStart is the one that is new.
        let after = installed_over(&before, &home);
        let v = after.settings_value();
        assert_eq!(ours_count(&v), STATUS_EVENTS.len());
        assert_eq!(
            v["hooks"]["SubagentStart"],
            json!([{ "hooks": [hook_entry(&home, "SubagentStart")] }])
        );
        for event in &old {
            assert_eq!(v["hooks"][*event].as_array().unwrap().len(), 1, "{event}");
        }
        assert_eq!(
            inspect(&v, Some(&after.chain_value()), &home).install,
            HookInstall::Installed
        );
    }

    #[test]
    fn an_install_without_stop_failure_is_partial() {
        let (_keep, home) = scratch_home(true);
        // The settings an install made before StopFailure joined the list.
        let old: Vec<&str> = STATUS_EVENTS.into_iter().filter(|e| *e != "StopFailure").collect();
        assert_eq!(old.len(), 9);
        let mut hooks = serde_json::Map::new();
        for event in &old {
            hooks.insert((*event).into(), json!([{ "hooks": [hook_entry(&home, event)] }]));
        }
        let settings =
            json!({ "hooks": hooks, "statusLine": { "type": "command", "command": statusline_command(&home) } });
        let chain = json!({ "statusLine": { "type": "command", "command": "echo hi" } });
        let found = inspect(&settings, Some(&chain), &home);
        assert_eq!(found.install, HookInstall::Partial);

        let before = Files {
            settings: Some(settings.to_string()),
            chain: Some(chain.to_string()),
        };
        let after = installed_over(&before, &home);
        let v = after.settings_value();
        assert_eq!(ours_count(&v), STATUS_EVENTS.len());
        assert_eq!(
            v["hooks"]["StopFailure"],
            json!([{ "hooks": [hook_entry(&home, "StopFailure")] }])
        );
        for event in &old {
            assert_eq!(v["hooks"][*event].as_array().unwrap().len(), 1, "{event}");
        }
        assert_eq!(
            inspect(&v, Some(&after.chain_value()), &home).install,
            HookInstall::Installed
        );
    }

    #[test]
    fn the_install_headline_counts_the_status_events() {
        let cs = try_install(
            &Files::settings(
                "{}
",
            ),
            BOTH,
            &home(),
        )
        .unwrap();
        assert!(cs.reason.starts_with("Adds 10 hook entries"), "{}", cs.reason);
    }

    fn permission_entry() -> Value {
        json!({
            "type": "command", "command": bridge(),
            "args": ["permission", "--agent", "claude", "--tag", "stade1"],
            "timeout": 600,
        })
    }

    #[test]
    fn install_plan_adds_permission_request_when_approve() {
        let (_, after) = install(&Files::default(), HookPlanRequest { approve: true, ..BOTH });
        assert_eq!(
            after.settings_value()["hooks"]["PermissionRequest"],
            json!([{ "hooks": [permission_entry()] }])
        );
        let (_, again) = install(&after, HookPlanRequest { approve: true, ..BOTH });
        assert_eq!(again.settings_value(), after.settings_value());
    }

    #[test]
    fn install_plan_without_approve_removes_our_permission_request() {
        let before =
            Files::settings(&json!({"hooks": {"PermissionRequest": [{"hooks": [permission_entry()]}]}}).to_string());
        let (_, after) = install(&before, BOTH);
        assert!(
            !entries_of(&after.settings_value()).any(|(event, entry)| event == "PermissionRequest" && is_ours(entry))
        );
    }

    #[test]
    fn install_plan_keeps_the_users_own_permission_request() {
        let user = json!({"type": "command", "command": "echo my-permission", "timeout": 42});
        let before = Files::settings(
            &json!({"hooks": {"PermissionRequest": [{"matcher": "Bash", "hooks": [user, permission_entry()]}]}})
                .to_string(),
        );
        for approve in [false, true] {
            let (_, after) = install(&before, HookPlanRequest { approve, ..BOTH });
            assert_eq!(
                after.settings_value()["hooks"]["PermissionRequest"][0],
                json!({"matcher": "Bash", "hooks": [user]})
            );
        }
    }

    #[test]
    fn remove_plan_drops_permission_request() {
        let user = json!({"type": "command", "command": "echo my-permission"});
        let before = Files::settings(
            &json!({"hooks": {"PermissionRequest": [{"hooks": [user, permission_entry()]}]}}).to_string(),
        );
        let (_, after) = remove(&before);
        assert_eq!(
            after.settings_value(),
            json!({"hooks": {"PermissionRequest": [{"hooks": [user]}]}})
        );
    }

    #[test]
    fn approvals_off_removes_the_whole_permission_event() {
        let (_, both) = install(
            &Files::settings(&fixture("user-hooks.json")),
            HookPlanRequest { approve: true, ..BOTH },
        );
        assert!(both.settings_value()["hooks"].get("PermissionRequest").is_some());
        let (_, status) = install(&both, HookPlanRequest { approve: false, ..BOTH });
        assert!(status.settings_value()["hooks"].get("PermissionRequest").is_none());
        // Status off as well: only the approval hook is asked about.
        let (_, only) = install(
            &both,
            HookPlanRequest {
                status: false,
                approve: false,
                ..BOTH
            },
        );
        assert!(only.settings_value()["hooks"].get("PermissionRequest").is_none());
    }

    #[test]
    fn removal_takes_an_emptied_permission_list_and_nothing_else_empty() {
        let (_, after) = remove(&Files::settings(r#"{"hooks":{"PermissionRequest":[]}}"#));
        assert!(after.settings_value().get("hooks").is_none());

        let user = json!({"type": "command", "command": "echo mine"});
        let text = json!({"hooks": {"PermissionRequest": [], "Stop": [{"hooks": [user]}], "Notification": []}});
        let (plan, after) = remove(&Files::settings(&text.to_string()));
        assert_eq!(
            after.settings_value(),
            json!({"hooks": {"Stop": [{"hooks": [user]}], "Notification": []}})
        );
        assert!(
            plan.changes.reason.contains("empty PermissionRequest"),
            "{}",
            plan.changes.reason
        );
    }

    #[test]
    fn a_users_own_empty_permission_list_goes_with_a_status_install() {
        // The known limit: an empty list is taken for StackADE's, because it cannot be told apart.
        let (_, after) = install(
            &Files::settings(r#"{"hooks":{"PermissionRequest":[]}}"#),
            HookPlanRequest { approve: false, ..BOTH },
        );
        assert!(after.settings_value()["hooks"].get("PermissionRequest").is_none());
    }

    #[test]
    fn remove_deletes_the_chain_in_the_same_change_set() {
        let (_, installed) = install(&Files::settings(&fixture("user-hooks.json")), BOTH);
        let (plan, after) = remove(&installed);
        let chains: Vec<_> = plan
            .changes
            .edits
            .iter()
            .filter(|e| e.path == chain_path().to_string_lossy())
            .collect();
        assert_eq!(chains.len(), 1);
        assert_eq!(chains[0].op, EditOp::DeleteFile);
        assert_eq!(chains[0].scope, ConfigScope::Stackade);
        assert_eq!(
            chains[0].expected_hash,
            installed.chain.as_ref().map(|t| hash_bytes(t.as_bytes()))
        );
        assert_eq!(after.chain, None);
        for (chain_text, chain, distro) in [
            (None, Some(chain_path()), None),
            (installed.chain.clone(), None, None),
            (installed.chain.clone(), Some(chain_path()), Some("Ubuntu")),
        ] {
            let plan = remove_plan(
                &sfile(),
                &user_home(),
                installed.settings.as_deref(),
                chain_text.as_deref(),
                chain.as_deref(),
                distro,
            )
            .unwrap();
            assert!(
                plan.changes.edits.iter().all(|e| e.op != EditOp::DeleteFile),
                "{distro:?} {chain:?}"
            );
        }
    }

    #[test]
    fn existing_status_install_without_permission_request_is_installed() {
        let (_keep, home) = scratch_home(true);
        let before = installed_for(&fixture("user-hooks.json"), &home);
        let found = inspect(&before.settings_value(), Some(&before.chain_value()), &home);
        assert_eq!(found.install, HookInstall::Installed);
        assert!(!found.approve_installed);
    }

    #[test]
    fn inspect_reports_permission_hook_and_rejects_malformed_entries() {
        let (_keep, home) = scratch_home(true);
        let before = installed_for(&fixture("user-hooks.json"), &home);
        let mut settings = before.settings_value();
        settings["hooks"][PERMISSION_EVENT] = json!([{ "hooks": [hook_entry(&home, PERMISSION_EVENT)] }]);
        let found = inspect(&settings, Some(&before.chain_value()), &home);
        assert_eq!(found.install, HookInstall::Installed);
        assert!(found.approve_installed);
        for (key, value) in [
            ("timeout", json!(5)),
            ("args", json!(["event", "--tag", TAG])),
            ("command", json!("elsewhere")),
        ] {
            let mut wrong = settings.clone();
            wrong["hooks"][PERMISSION_EVENT][0]["hooks"][0][key] = value;
            let found = inspect(&wrong, Some(&before.chain_value()), &home);
            assert_eq!(found.install, HookInstall::Partial);
            assert!(!found.approve_installed);
        }
        settings["hooks"][PERMISSION_EVENT][0]["hooks"]
            .as_array_mut()
            .unwrap()
            .push(hook_entry(&home, PERMISSION_EVENT));
        assert!(!inspect(&settings, Some(&before.chain_value()), &home).approve_installed);
    }

    #[test]
    fn approval_only_plan_leaves_status_hooks_and_chain_untouched() {
        let (_, before) = install(&Files::settings(&fixture("user-hooks.json")), BOTH);
        let (plan, after) = install(
            &before,
            HookPlanRequest {
                status: false,
                statusline: false,
                approve: true,
                skill: false,
                distro: None,
            },
        );
        assert!(!plan.edits.is_empty());
        assert!(
            pointers(&plan, &sfile())
                .iter()
                .all(|p| p.starts_with("/hooks/PermissionRequest"))
        );
        assert_eq!(after.chain, before.chain);
        let mut expected = before.settings_value();
        expected["hooks"]["PermissionRequest"] = json!([{ "hooks": [permission_entry()] }]);
        assert_eq!(after.settings_value(), expected);
        let (plan, off) = install(
            &after,
            HookPlanRequest {
                status: false,
                statusline: false,
                approve: false,
                skill: false,
                distro: None,
            },
        );
        assert!(
            pointers(&plan, &sfile())
                .iter()
                .all(|p| p.starts_with("/hooks/PermissionRequest"))
        );
        assert_eq!(off.chain, before.chain);
        assert!(!entries_of(&off.settings_value()).any(|(event, entry)| event == PERMISSION_EVENT && is_ours(entry)));
    }

    #[test]
    fn install_creates_a_missing_settings_file() {
        let (cs, after) = install(&Files::default(), BOTH);
        assert!(cs.edits.iter().all(|e| e.expected_hash.is_none()));
        assert_eq!(ours_count(&after.settings_value()), STATUS_EVENTS.len());
    }

    #[test]
    fn install_with_status_off_has_no_edits() {
        let want = HookPlanRequest {
            status: false,
            statusline: true,
            approve: false,
            skill: false,
            distro: None,
        };
        let cs = try_install(&Files::settings("{}\n"), want, &home()).unwrap();
        assert!(cs.edits.is_empty());
    }

    #[test]
    fn install_keeps_the_users_hooks_first() {
        let before = Files::settings(&fixture("user-hooks.json"));
        let (_, after) = install(&before, BOTH);
        let (b, a) = (before.settings_value(), after.settings_value());
        assert_eq!(a["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(a["hooks"]["Stop"][0], b["hooks"]["Stop"][0]);
        assert_eq!(a["hooks"]["Stop"][1], json!({ "hooks": [entry("Stop")] }));
        assert_eq!(a["hooks"]["PreToolUse"][0], b["hooks"]["PreToolUse"][0]);
        assert_eq!(a["hooks"]["PreToolUse"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn install_chains_an_existing_status_line() {
        let original = json!({"type": "command", "command": "python ./line.py", "padding": 2, "refreshInterval": 5});
        let before = Files::settings(&json!({ "statusLine": original }).to_string());
        let (cs, after) = install(&before, BOTH);
        let status = after.settings_value()["statusLine"].clone();
        assert_eq!(status["command"], ours_statusline());
        assert_eq!(status["padding"], 2);
        assert_eq!(status["refreshInterval"], 5);
        assert_eq!(status["type"], "command");
        let ps = pointers(&cs, &sfile());
        assert!(ps.contains(&"/statusLine/command".to_string()) && !ps.contains(&"/statusLine".to_string()));
        assert_eq!(pointers(&cs, &chain_path()), ["/statusLine"]);
        assert_eq!(after.chain_value(), json!({ "statusLine": original }));
    }

    #[test]
    fn install_adds_a_status_line_when_there_is_none() {
        let (cs, after) = install(&Files::settings(&fixture("no-statusline.json")), BOTH);
        assert_eq!(
            after.settings_value()["statusLine"],
            json!({"type": "command", "command": ours_statusline()})
        );
        assert_eq!(after.chain_value(), json!({ "statusLine": null }));
        assert_eq!(pointers(&cs, &chain_path()), ["/statusLine"]);
        // The headline switch does not matter when there is nothing of the user's to keep.
        let off = HookPlanRequest {
            status: true,
            statusline: false,
            approve: false,
            skill: false,
            distro: None,
        };
        let (_, after_off) = install(&Files::settings(&fixture("no-statusline.json")), off);
        assert_eq!(after_off.settings_value()["statusLine"]["command"], ours_statusline());
    }

    #[test]
    fn statusline_off_leaves_status_line_alone() {
        let before = Files::settings(&fixture("user-hooks.json"));
        let off = HookPlanRequest {
            status: true,
            statusline: false,
            approve: false,
            skill: false,
            distro: None,
        };
        let (cs, after) = install(&before, off);
        assert!(pointers(&cs, &sfile()).iter().all(|p| !p.starts_with("/statusLine")));
        assert!(pointers(&cs, &chain_path()).is_empty());
        assert_eq!(after.chain, None);
        assert_eq!(
            after.settings_value()["statusLine"],
            before.settings_value()["statusLine"]
        );
        assert_eq!(ours_count(&after.settings_value()), STATUS_EVENTS.len());
    }

    #[test]
    fn reinstall_replaces_entries_and_keeps_the_chain() {
        let before = Files::settings(&fixture("user-hooks.json"));
        let (_, once) = install(&before, BOTH);
        let original_chain = once.chain_value();
        let (cs, twice) = install(&once, BOTH);
        let v = twice.settings_value();
        assert_eq!(ours_count(&v), STATUS_EVENTS.len());
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(v["hooks"]["Stop"][0], before.settings_value()["hooks"]["Stop"][0]);
        assert_eq!(v["statusLine"]["command"], ours_statusline());
        assert!(pointers(&cs, &chain_path()).is_empty(), "the chain is not rewritten");
        assert_eq!(twice.chain_value(), original_chain);
        assert!(!tagged(&original_chain));

        // Entries of another home's bridge are replaced, not kept beside the new ones.
        let other = PathBuf::from("D:/old home/.stackade");
        let cs = try_install(&before, BOTH, &other).unwrap();
        let other_files = Files {
            settings: Some(apply_for(&cs, &before.settings)),
            chain: None,
        };
        assert_eq!(ours_count(&other_files.settings_value()), STATUS_EVENTS.len());
        let other_files = Files {
            chain: Some(json!({ "statusLine": before.settings_value()["statusLine"] }).to_string()),
            ..other_files
        };
        let (cs, moved) = install(&other_files, BOTH);
        let v = moved.settings_value();
        assert_eq!(ours_count(&v), STATUS_EVENTS.len());
        assert!(v["hooks"].to_string().contains(&bridge()));
        assert!(!v["hooks"].to_string().contains("old home"));
        assert!(pointers(&cs, &chain_path()).is_empty());
        assert!(!tagged(&moved.chain_value()));
    }

    /// The settings text after the settings edits of `cs` (the chain edits are ignored).
    fn apply_for(cs: &ChangeSet, text: &Option<String>) -> String {
        let files = Files {
            settings: text.clone(),
            chain: None,
        };
        let only: Vec<FileEdit> = cs
            .edits
            .iter()
            .filter(|e| e.path == sfile().to_string_lossy())
            .cloned()
            .collect();
        let cs = ChangeSet {
            edits: only,
            ..cs.clone()
        };
        apply(&cs, &files).settings.unwrap()
    }

    #[test]
    fn install_never_writes_stackades_own_command_into_the_chain() {
        // Ours is in place and the chain file is gone: the user's line is not known, so the chain says
        // null. The status line command is never copied into it.
        let (_, once) = install(&Files::settings(&fixture("user-hooks.json")), BOTH);
        let lost = Files {
            chain: None,
            ..once.clone()
        };
        let (_, again) = install(&lost, BOTH);
        assert_eq!(again.chain_value(), json!({ "statusLine": null }));
        assert!(!tagged(&again.chain_value()));
    }

    #[test]
    fn reinstall_repairs_a_lost_chain() {
        let (_, once) = install(&Files::settings(&fixture("user-hooks.json")), BOTH);
        let lost = Files {
            chain: None,
            ..once.clone()
        };
        let (cs, again) = install(&lost, BOTH);
        assert_eq!(pointers(&cs, &chain_path()), ["/statusLine"]);
        let chain_edit = cs.edits.iter().find(|e| e.scope == ConfigScope::Stackade).unwrap();
        assert!(matches!(&chain_edit.op, EditOp::JsonSet { value, .. } if value == "null"));
        assert!(
            cs.reason
                .ends_with(", and runs StackADE's status line on its own, because the saved copy of yours is missing."),
            "{}",
            cs.reason
        );
        // The status line is already ours, so no edit touches it.
        assert!(pointers(&cs, &sfile()).iter().all(|p| p.starts_with("/hooks")));
        assert_eq!(
            again.settings_value()["statusLine"],
            once.settings_value()["statusLine"]
        );
        assert_eq!(again.chain_value(), json!({ "statusLine": null }));
    }

    #[test]
    fn reinstall_repoints_a_line_from_another_home() {
        let other = PathBuf::from("D:/old home/.stackade");
        let moved = installed_for(&fixture("user-hooks.json"), &other);
        let original_chain = moved.chain_value();
        assert_ne!(moved.settings_value()["statusLine"]["command"], ours_statusline());

        let (cs, again) = install(&moved, BOTH);
        let v = again.settings_value();
        assert_eq!(v["statusLine"]["command"], ours_statusline());
        assert_eq!(ours_count(&v), STATUS_EVENTS.len());
        assert!(pointers(&cs, &sfile()).contains(&"/statusLine/command".to_string()));
        // The chain already holds the user's line: it stays as it is.
        assert!(pointers(&cs, &chain_path()).is_empty());
        assert_eq!(again.chain_value(), original_chain);
    }

    #[test]
    fn install_fails_closed_on_a_hooks_array() {
        let cases = [
            (r#"{"hooks": []}"#, "/hooks"),
            (r#"{"hooks": null}"#, "/hooks"),
            (r#"{"hooks": {"Stop": {}}}"#, "/hooks/Stop"),
            (r#"{"hooks": {"Stop": [{"hooks": {}}]}}"#, "/hooks/Stop/0/hooks"),
        ];
        for (text, pointer) in cases {
            let files = Files::settings(text);
            match try_install(&files, BOTH, &home()) {
                Err(PlanError::NotAnObject { path, pointer: p }) => {
                    assert_eq!(path, sfile(), "{text}");
                    assert_eq!(p, pointer, "{text}");
                }
                other => panic!("{text}: {other:?}"),
            }
            let removed = remove_plan(&sfile(), &user_home(), Some(text), None, None, None);
            assert!(matches!(removed, Err(PlanError::NotAnObject { .. })), "{text}");
        }
    }

    #[test]
    fn unparsable_settings_name_the_line() {
        let text = "{\n  \"a\": 1,\n  \"b\": }\n";
        match try_install(&Files::settings(text), BOTH, &home()) {
            Err(PlanError::DoesNotParse { path, problem }) => {
                assert_eq!(path, sfile());
                assert_eq!(problem.0, 3, "{problem:?}");
                assert!(!problem.1.is_empty());
            }
            other => panic!("{other:?}"),
        }
        let removed = remove_plan(&sfile(), &user_home(), Some(text), None, None, None);
        assert!(matches!(removed, Err(PlanError::DoesNotParse { .. })));
    }

    #[test]
    fn remove_leaves_a_status_line_the_user_changed() {
        let (_, installed) = install(&Files::settings(&fixture("user-hooks.json")), BOTH);
        let edited = apply_ops(
            installed.settings.as_deref().unwrap(),
            &[JsonOp::Set {
                pointer: "/statusLine/command",
                value: &json!("node ./mine.js"),
            }],
        )
        .unwrap();
        let files = Files {
            settings: Some(edited),
            chain: installed.chain.clone(),
        };
        let (plan, after) = remove(&files);
        assert!(plan.statusline_left);
        assert!(
            pointers(&plan.changes, &sfile())
                .iter()
                .all(|p| !p.starts_with("/statusLine"))
        );
        assert_eq!(after.chain, None);
        let v = after.settings_value();
        assert_eq!(v["statusLine"]["command"], "node ./mine.js");
        assert_eq!(ours_count(&v), 0);
        assert!(plan.changes.reason.contains("status line"), "{}", plan.changes.reason);
    }

    #[test]
    fn remove_restores_the_users_status_line_and_deletes_the_chain() {
        let before = Files::settings(&fixture("user-hooks.json"));
        let (_, installed) = install(&before, BOTH);
        let (plan, after) = remove(&installed);
        assert!(!plan.statusline_left);
        assert_eq!(plan.changes.title, "Turn Claude Code hooks off");
        assert_eq!(after.chain, None);
        assert_eq!(after.settings, before.settings);
    }

    #[test]
    fn remove_takes_out_a_status_line_we_added() {
        let (_, installed) = install(&Files::settings(&fixture("no-statusline.json")), BOTH);
        let (plan, after) = remove(&installed);
        assert!(after.settings_value().get("statusLine").is_none());
        assert!(!plan.statusline_left);
    }

    #[test]
    fn remove_without_a_chain_takes_our_status_line_out_and_says_so() {
        let (_, installed) = install(&Files::settings(&fixture("user-hooks.json")), BOTH);
        for chain in [
            None,
            Some("{ not json".to_string()),
            Some(json!({"statusLine": {"command": ours_statusline()}}).to_string()),
        ] {
            let files = Files {
                chain,
                ..installed.clone()
            };
            let (plan, after) = remove(&files);
            assert!(after.settings_value().get("statusLine").is_none());
            assert!(
                plan.changes.reason.contains("nothing to put back"),
                "{}",
                plan.changes.reason
            );
            assert_eq!(ours_count(&after.settings_value()), 0);
        }
    }

    #[test]
    fn remove_finds_orphans_by_tag() {
        let text = json!({
            "hooks": {
                "Stop": [
                    { "hooks": [{
                        "type": "command", "command": "C:/gone/bin/stackade-hook.exe",
                        "args": ["event", "--agent", "claude", "--tag", "stade1"], "timeout": 5
                    }] }
                ],
                "PreToolUse": [
                    { "matcher": "Bash", "hooks": [
                        { "type": "command", "command": "python ./guard.py" },
                        { "type": "command", "command": "\"C:/gone/bin/stackade-hook.exe\" event --agent claude --tag stade1" }
                    ] }
                ],
                "Notification": [
                    { "hooks": [{ "type": "command", "command": "echo --tag stade2" }] }
                ]
            }
        })
        .to_string();
        let (_, after) = remove(&Files::settings(&text));
        let v = after.settings_value();
        assert!(v["hooks"].get("Stop").is_none(), "the emptied event is dropped");
        assert_eq!(
            v["hooks"]["PreToolUse"],
            json!([{ "matcher": "Bash", "hooks": [{ "type": "command", "command": "python ./guard.py" }] }])
        );
        assert_eq!(v["hooks"]["Notification"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn removing_a_trailing_group_restores_the_original_bytes() {
        const USER_GROUP: &str = r#"{"hooks":[{"type":"command","command":"echo mine"}]}"#;
        let plain = format!("{{\n  \"hooks\": {{\n    \"Stop\": [{USER_GROUP}]\n  }}\n}}\n");
        let comments =
            format!("{{\n  // my hooks\n  \"hooks\": {{\n    \"Stop\": [{USER_GROUP},], /* mine */\n  }},\n}}\n");
        for text in [
            plain.clone(),
            format!("\u{feff}{plain}"),
            plain.replace('\n', "\r\n"),
            comments,
        ] {
            let want = HookPlanRequest {
                statusline: false,
                ..BOTH
            };
            let (_, installed) = install(&Files::settings(&text), want);
            let (_, removed) = remove(&installed);
            assert_eq!(removed.settings.as_deref(), Some(text.as_str()));
        }
    }

    #[test]
    fn remove_on_a_missing_or_clean_file_has_no_edits() {
        let (plan, _) = remove(&Files::default());
        assert!(plan.changes.edits.is_empty());
        let (plan, _) = remove(&Files::settings(&fixture("user-hooks.json")));
        assert!(plan.changes.edits.is_empty());
        assert!(!plan.statusline_left);
    }

    /// A bridge file under a scratch home, or none.
    fn scratch_home(with_bridge: bool) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        if with_bridge {
            let exe = paths::bridge_exe(&home);
            std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
            std::fs::write(exe, b"").unwrap();
        }
        (dir, home)
    }
    /// The files an install into `text` leaves, planned for `home`.
    fn installed_for(text: &str, home: &Path) -> Files {
        let before = Files::settings(text);
        let cs = try_install(&before, BOTH, home).unwrap();
        let chain_edits: Vec<FileEdit> = cs
            .edits
            .iter()
            .filter(|e| e.scope == ConfigScope::Stackade)
            .cloned()
            .collect();
        let settings = apply_for(&cs, &before.settings);
        let chain = chain_edits.first().map(|e| match &e.op {
            EditOp::JsonSet { value, .. } => format!("{{\"statusLine\": {value}}}"),
            other => panic!("{other:?}"),
        });
        Files {
            settings: Some(settings),
            chain,
        }
    }

    #[test]
    fn inspect_states() {
        let (_keep, home) = scratch_home(true);
        let (_keep2, no_bridge) = scratch_home(false);

        let none = inspect(&json!({}), None, &home);
        assert_eq!(
            (none.install, none.has_own_statusline, none.chained),
            (HookInstall::None, false, false)
        );

        // Installed over the user's own status line: chained.
        let full = installed_for(&fixture("user-hooks.json"), &home);
        let chain = full.chain_value();
        let found = inspect(&full.settings_value(), Some(&chain), &home);
        assert_eq!(
            (found.install, found.has_own_statusline, found.chained),
            (HookInstall::Installed, true, true)
        );

        // Installed with nothing to chain: the chain says null.
        let plain = installed_for(&fixture("no-statusline.json"), &home);
        let chain = plain.chain_value();
        let found = inspect(&plain.settings_value(), Some(&chain), &home);
        assert_eq!(
            (found.install, found.has_own_statusline, found.chained),
            (HookInstall::Installed, false, false)
        );

        // Only 7 events.
        let seven = apply_ops(
            full.settings.as_deref().unwrap(),
            &[JsonOp::Remove {
                pointer: "/hooks/SessionEnd",
            }],
        )
        .unwrap();
        let chain = full.chain_value();
        let found = inspect(&read_value(&seven).unwrap(), Some(&chain), &home);
        assert_eq!(found.install, HookInstall::Partial);

        // The bridge file is gone.
        let found = inspect(&full.settings_value(), Some(&chain), &no_bridge);
        assert_eq!(found.install, HookInstall::Orphaned);

        // A different home's bridge in the entries.
        let moved = installed_for(&fixture("user-hooks.json"), &no_bridge);
        let found = inspect(&moved.settings_value(), Some(&chain), &home);
        assert_eq!(found.install, HookInstall::Partial);

        // Our status line with no chain to forward to.
        let found = inspect(&full.settings_value(), None, &home);
        assert_eq!(found.install, HookInstall::Partial);
        assert!(!found.chained);

        // The user's status line, not ours: reported, not chained.
        let own = json!({"statusLine": {"type": "command", "command": "python ./line.py"}});
        let found = inspect(&own, None, &home);
        assert_eq!(
            (found.install, found.has_own_statusline, found.chained),
            (HookInstall::None, true, false)
        );
    }

    /// The files after the install plan for `home` is applied: the settings edits through `apply_for`, and
    /// the chain, which is one whole-value edit, as `{"statusLine": <value>}`.
    fn installed_over(before: &Files, home: &Path) -> Files {
        let cs = try_install(before, BOTH, home).unwrap();
        let chain = cs
            .edits
            .iter()
            .find(|e| e.scope == ConfigScope::Stackade)
            .map(|e| match &e.op {
                EditOp::JsonSet { pointer, value } => {
                    assert_eq!(pointer, "/statusLine");
                    format!("{{\"statusLine\": {value}}}")
                }
                other => panic!("{other:?}"),
            })
            .or_else(|| before.chain.clone());
        Files {
            settings: Some(apply_for(&cs, &before.settings)),
            chain,
        }
    }

    #[test]
    fn every_partial_state_installs_to_installed() {
        let (_keep, home) = scratch_home(true);
        let other = PathBuf::from("D:/old home/.stackade");
        let other_line = statusline_command(&other);
        let other_bridge = bridge_path(&other);

        type Break = fn(&mut Value, &mut Option<String>, &str, &str);
        let breaks: [(&str, Break); 6] = [
            ("one event missing", |s, _, _, _| {
                s["hooks"].as_object_mut().unwrap().remove("SessionEnd");
            }),
            ("a duplicate entry", |s, _, _, _| {
                let groups = s["hooks"]["Stop"].as_array_mut().unwrap();
                let ours = groups.last().unwrap().clone();
                groups.push(ours);
            }),
            ("the wrong bridge in an entry", |s, _, _, bridge| {
                let groups = s["hooks"]["Stop"].as_array_mut().unwrap();
                groups.last_mut().unwrap()["hooks"][0]["command"] = json!(bridge);
            }),
            ("a lost chain", |_, chain, _, _| *chain = None),
            ("a chain that holds our own line", |s, chain, _, _| {
                *chain = Some(json!({ "statusLine": s["statusLine"] }).to_string());
            }),
            ("a status line from another home", |s, _, line, _| {
                s["statusLine"]["command"] = json!(line);
            }),
        ];
        for fixture_name in ["user-hooks.json", "no-statusline.json"] {
            let full = installed_over(&Files::settings(&fixture(fixture_name)), &home);
            let found = inspect(&full.settings_value(), Some(&full.chain_value()), &home);
            assert_eq!(found.install, HookInstall::Installed, "{fixture_name}: the baseline");
            for (name, break_it) in breaks {
                let mut settings = full.settings_value();
                let mut chain = full.chain.clone();
                break_it(&mut settings, &mut chain, &other_line, &other_bridge);
                let broken = Files {
                    settings: Some(settings.to_string()),
                    chain,
                };
                let chain_value = broken.chain.as_deref().and_then(|t| read_value(t).ok());
                let found = inspect(&broken.settings_value(), chain_value.as_ref(), &home);
                assert_eq!(found.install, HookInstall::Partial, "{fixture_name}: {name} is Partial");

                let fixed = installed_over(&broken, &home);
                let chain_value = fixed.chain.as_deref().and_then(|t| read_value(t).ok());
                let found = inspect(&fixed.settings_value(), chain_value.as_ref(), &home);
                assert_eq!(found.install, HookInstall::Installed, "{fixture_name}: {name} installs");
                assert!(
                    !tagged(&chain_value.unwrap()),
                    "{fixture_name}: {name} chain holds ours"
                );
            }
        }
    }

    #[test]
    fn byte_identity_install_then_remove() {
        let crlf = fixture("crlf.json").replace('\n', "\r\n");
        let bom = format!("\u{feff}{}", fixture("bom.json"));
        let cases: Vec<(&str, String, bool)> = vec![
            ("empty object", fixture("empty-object.json"), true),
            ("user hooks", fixture("user-hooks.json"), true),
            (
                "comments and trailing commas",
                fixture("comments-trailing-commas.json"),
                true,
            ),
            ("crlf", crlf, true),
            ("bom", bom, true),
            ("status line comment", fixture("statusline-comment.json"), true),
            ("no status line", fixture("no-statusline.json"), true),
            ("hooks already present", fixture("hooks-empty.json"), false),
        ];
        for (name, text, exact) in cases {
            for approve in [false, true] {
                let (_, installed) = install(&Files::settings(&text), HookPlanRequest { approve, ..BOTH });
                assert_ne!(
                    installed.settings.as_deref(),
                    Some(text.as_str()),
                    "{name}: install changed nothing"
                );
                let (_, removed) = remove(&installed);
                let got = removed.settings.unwrap();
                if exact {
                    assert_eq!(got, text, "{name}, approve={approve}");
                } else {
                    // Fallback for this fixture only: `"hooks": {}` was there before the install, but once
                    // the entries are out an empty `hooks` is indistinguishable from one the install
                    // created, and removing it is right for the other fixtures. So the value differs by
                    // exactly that empty object.
                    let mut want = read_value(&text).unwrap();
                    want.as_object_mut().unwrap().shift_remove("hooks");
                    assert_eq!(read_value(&got).unwrap(), want, "{name}, approve={approve}: {got}");
                }
            }
        }
    }

    // ---- inside a WSL distro ----

    const LINUX_BRIDGE: &str = "/mnt/c/Users/x y/.stackade/bin/stackade-hook.exe";
    const THEIRS: &str = r#"{"statusLine":{"type":"command","command":"echo mine"}}"#;

    fn distro_bridge() -> Bridge {
        Bridge::Distro {
            name: "Ubuntu".into(),
            path: LINUX_BRIDGE.into(),
        }
    }
    fn distro_user_home() -> PathBuf {
        PathBuf::from(r"\\wsl.localhost\Ubuntu\home\me")
    }
    fn distro_settings() -> PathBuf {
        distro_user_home().join(".claude").join("settings.json")
    }
    fn distro_install(text: Option<&str>, want: &HookPlanRequest) -> ChangeSet {
        install_plan(
            &distro_settings(),
            &distro_user_home(),
            text,
            None,
            None,
            &distro_bridge(),
            want,
        )
        .unwrap()
    }
    fn set_values(cs: &ChangeSet) -> Vec<(String, Value)> {
        cs.edits
            .iter()
            .filter_map(|e| match &e.op {
                EditOp::JsonSet { pointer, value } => Some((pointer.clone(), serde_json::from_str(value).unwrap())),
                _ => None,
            })
            .collect()
    }
    fn pointers_under(cs: &ChangeSet, prefix: &str) -> Vec<String> {
        cs.edits
            .iter()
            .filter_map(|e| match &e.op {
                EditOp::JsonSet { pointer, .. } | EditOp::JsonRemove { pointer } => Some(pointer.clone()),
                _ => None,
            })
            .filter(|p| p.starts_with(prefix))
            .collect()
    }

    /// What runs the bridge in a distro: `sh`, which adds Grok Build's and Copilot CLI's markers to the person's own
    /// `WSLENV` (`/w`: from Linux into a Windows program), so the Windows bridge sees them through interop.
    const WSLENV_SH: &str = r#"WSLENV="${WSLENV:+$WSLENV:}GROK_HOOK_EVENT/w:COPILOT_CLI/w" exec "$0" "$@""#;

    #[test]
    fn a_distro_plan_writes_the_linux_bridge() {
        let cs = distro_install(None, &HookPlanRequest { approve: true, ..BOTH });
        let mut entries = 0;
        for (pointer, value) in set_values(&cs) {
            if pointer == "/statusLine" {
                // A shell string: `sh -c` with its script and the Linux path in single quotes, then the rest.
                assert_eq!(
                    value["command"],
                    format!(
                        "/bin/sh -c '{WSLENV_SH}' '{LINUX_BRIDGE}' statusline --agent claude --tag stade1 --no-chain"
                    )
                );
                continue;
            }
            // One shell string, like the status line, and no `args`: a harness that drops `args` (Grok Build) still
            // runs all of it, and `sh -c` never reads the hook's JSON on stdin as a script.
            let entry = &value[0]["hooks"][0];
            let (role, timeout) = if pointer.ends_with(PERMISSION_EVENT) {
                ("permission", 600)
            } else if pointer.ends_with("SessionEnd") {
                ("event", 2)
            } else {
                ("event", 5)
            };
            assert_eq!(
                *entry,
                json!({
                    "type": "command",
                    "command": format!("/bin/sh -c '{WSLENV_SH}' '{LINUX_BRIDGE}' {role} --agent claude --tag stade1"),
                    "timeout": timeout,
                }),
                "{pointer}"
            );
            entries += 1;
        }
        assert_eq!(entries, STATUS_EVENTS.len() + 1);
        assert!(cs.edits.iter().all(|e| e.path == distro_settings().to_string_lossy()));
        assert!(cs.edits.iter().all(|e| e.scope == ConfigScope::User));
    }

    #[test]
    fn a_distro_path_with_a_quote_is_quoted_for_sh() {
        let bridge = Bridge::Distro {
            name: "Ubuntu".into(),
            path: "/mnt/c/Users/it's/bin/stackade-hook.exe".into(),
        };
        let cs = install_plan(
            &distro_settings(),
            &distro_user_home(),
            None,
            None,
            None,
            &bridge,
            &BOTH,
        )
        .unwrap();
        let line = set_values(&cs).into_iter().find(|(p, _)| p == "/statusLine").unwrap();
        assert_eq!(
            line.1["command"],
            format!(
                r"/bin/sh -c '{WSLENV_SH}' '/mnt/c/Users/it'\''s/bin/stackade-hook.exe' statusline --agent claude --tag stade1 --no-chain"
            )
        );
    }

    /// The words `sh` makes of `command`: single quotes, and a backslash outside them, as `posix_quote` writes them.
    fn sh_words(command: &str) -> Vec<String> {
        let (mut words, mut word, mut quoted, mut started) = (Vec::new(), String::new(), false, false);
        let mut chars = command.chars();
        while let Some(c) = chars.next() {
            match c {
                '\'' => (quoted, started) = (!quoted, true),
                '\\' if !quoted => word.extend(chars.next()),
                ' ' if !quoted => {
                    if started || !word.is_empty() {
                        words.push(std::mem::take(&mut word));
                    }
                    started = false;
                }
                c => word.push(c),
            }
        }
        assert!(!quoted, "an unclosed quote in {command}");
        if started || !word.is_empty() {
            words.push(word);
        }
        words
    }

    /// Every distro hook entry `install_plan` writes for `bridge`, approval included.
    fn distro_entries(bridge: &Bridge) -> Vec<(String, Value)> {
        let cs = install_plan(
            &distro_settings(),
            &distro_user_home(),
            None,
            None,
            None,
            bridge,
            &HookPlanRequest { approve: true, ..BOTH },
        )
        .unwrap();
        let entries: Vec<_> = set_values(&cs)
            .into_iter()
            .filter(|(p, _)| p.starts_with("/hooks/"))
            .map(|(p, v)| (p, v[0]["hooks"][0].clone()))
            .collect();
        assert_eq!(entries.len(), STATUS_EVENTS.len() + 1);
        entries
    }

    /// Grok Build reads a distro's Claude Code settings, has no `args`, and runs a `command` without spaces directly
    /// with the hook's JSON on stdin: a bare `/bin/sh` there would run a prompt's `$(…)` as a script. So each entry's
    /// `command` is whole on its own, and starts `sh -c`, which takes its script from the command, never from stdin.
    #[test]
    fn a_distro_entry_runs_whole_from_its_command_and_never_reads_stdin_as_a_script() {
        for path in [LINUX_BRIDGE, "/mnt/c/Users/it's x/.stackade/bin/stackade-hook.exe"] {
            let bridge = Bridge::Distro {
                name: "Ubuntu".into(),
                path: path.into(),
            };
            for (pointer, entry) in distro_entries(&bridge) {
                assert!(entry.get("args").is_none(), "{pointer}: {entry}");
                let words = sh_words(entry["command"].as_str().unwrap());
                let role = if pointer.ends_with(PERMISSION_EVENT) {
                    "permission"
                } else {
                    "event"
                };
                assert_eq!(&words[..2], ["/bin/sh", "-c"], "{pointer}: {entry}");
                assert_eq!(
                    &words[3..],
                    [path, role, "--agent", "claude", "--tag", "stade1"],
                    "{pointer}: {entry}"
                );
                assert!(is_ours(&entry), "{pointer}");
            }
        }
    }

    /// The markers Grok Build and Copilot CLI set reach the Windows bridge only through `WSLENV`, so the single command
    /// adds them, after the person's own `WSLENV`, and runs the bridge with them.
    #[test]
    fn a_distro_entry_puts_the_wslenv_markers_in_its_command() {
        for (pointer, entry) in distro_entries(&distro_bridge()) {
            let words = sh_words(entry["command"].as_str().unwrap());
            assert_eq!(
                words.get(2).map(String::as_str),
                Some(r#"WSLENV="${WSLENV:+$WSLENV:}GROK_HOOK_EVENT/w:COPILOT_CLI/w" exec "$0" "$@""#),
                "{pointer}: {entry}"
            );
        }
    }

    /// A distro whose hooks StackADE set up before they named Grok Build's and Copilot CLI's markers in `WSLENV` (the
    /// bridge run bare), or with `sh` in `command` and its script in `args`, shows partial until it is set up again, and
    /// then shows installed.
    #[cfg(windows)]
    #[test]
    fn a_distro_setup_without_the_wslenv_markers_is_partial_until_it_is_set_up_again() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("stackade-hook.exe");
        std::fs::write(&exe, "").unwrap();
        let linux = crate::wsl::to_linux("Ubuntu", &exe).unwrap();
        let bridge = Bridge::Distro {
            name: "Ubuntu".into(),
            path: linux.clone(),
        };
        // The entries earlier setups wrote, each event's own timeout: the exec form with the bare Linux path, then
        // `sh` in `command` with its script, the path and the arguments in `args`.
        let bare = |event: &str| hook_entry_at(&linux, event);
        let sh_in_args = |event: &str| {
            let mut entry = hook_entry_at(&linux, event);
            let mut args = vec![json!("-c"), json!(WSLENV_SH), json!(linux)];
            args.extend(entry["args"].as_array().cloned().unwrap());
            entry["command"] = json!("/bin/sh");
            entry["args"] = Value::Array(args);
            entry
        };
        let settings = |shape: &dyn Fn(&str) -> Value, line: String| {
            let mut hooks = serde_json::Map::new();
            for event in STATUS_EVENTS.into_iter().chain([PERMISSION_EVENT]) {
                hooks.insert(event.into(), json!([{ "hooks": [shape(event)] }]));
            }
            json!({ "hooks": hooks, "statusLine": { "type": "command", "command": line } })
        };
        let olds = [
            settings(
                &bare,
                format!("'{linux}' statusline --agent claude --tag stade1 --no-chain"),
            ),
            settings(
                &sh_in_args,
                format!("/bin/sh -c '{WSLENV_SH}' '{linux}' statusline --agent claude --tag stade1 --no-chain"),
            ),
        ];
        for old in olds {
            let found = inspect_for(&old, None, &bridge);
            assert_eq!(found.install, HookInstall::Partial, "{old}");
            assert!(!found.approve_installed, "{old}");

            let want = HookPlanRequest { approve: true, ..BOTH };
            let text = old.to_string();
            // Planned for the test's settings file, which `apply_for` applies; no chain, as in a distro.
            let cs = install_plan(&sfile(), &user_home(), Some(&text), None, None, &bridge, &want).unwrap();
            let again = read_value(&apply_for(&cs, &Some(text))).unwrap();
            let found = inspect_for(&again, None, &bridge);
            assert_eq!(found.install, HookInstall::Installed, "{again}");
            assert!(found.approve_installed);
            // Set up again, the person's settings hold StackADE's entries once each, and none takes `args`.
            assert_eq!(ours_total(&again), STATUS_EVENTS.len() + 1);
            assert!(entries_of(&again).all(|(_, e)| e.get("args").is_none()), "{again}");
        }
    }

    #[test]
    fn a_distro_plan_leaves_an_existing_statusline() {
        for statusline in [true, false] {
            let cs = distro_install(Some(THEIRS), &HookPlanRequest { statusline, ..BOTH });
            assert!(
                pointers_under(&cs, "/statusLine").is_empty(),
                "statusline={statusline}: the person's status line is not touched"
            );
            assert!(cs.reason.ends_with(
                "Ubuntu already has a status line, so StackADE leaves it. The row won't show the model or context use."
            ));
            // The hook entries still go in.
            assert_eq!(set_values(&cs).len(), STATUS_EVENTS.len());
        }
    }

    #[test]
    fn a_distro_plan_writes_no_chain_file() {
        // Nothing there, the person's own line, and a line of StackADE's from a Windows setup.
        let ours = json!({ "statusLine": { "type": "command", "command": ours_statusline() } }).to_string();
        for text in [None, Some(THEIRS.to_string()), Some(ours)] {
            let cs = distro_install(text.as_deref(), &BOTH);
            assert!(cs.edits.iter().all(|e| e.scope != ConfigScope::Stackade), "{text:?}");
            assert!(
                cs.edits.iter().all(|e| !e.path.contains("statusline-chain")),
                "{text:?}"
            );
        }
        // The line from the Windows setup is pointed at the distro's bridge, and says it has no chain.
        let ours = json!({ "statusLine": { "type": "command", "command": ours_statusline() } }).to_string();
        let cs = distro_install(Some(&ours), &BOTH);
        let line = set_values(&cs)
            .into_iter()
            .find(|(p, _)| p == "/statusLine/command")
            .unwrap();
        assert!(line.1.as_str().unwrap().ends_with(" --no-chain"));
    }

    #[test]
    fn a_distro_remove_takes_out_its_own_line_and_leaves_the_persons() {
        let installed = distro_install(None, &BOTH);
        let line = set_values(&installed)
            .into_iter()
            .find(|(p, _)| p == "/statusLine")
            .unwrap()
            .1;
        let ours = json!({ "statusLine": line }).to_string();
        let plan = remove_plan(
            &distro_settings(),
            &distro_user_home(),
            Some(&ours),
            None,
            None,
            Some("Ubuntu"),
        )
        .unwrap();
        assert_eq!(pointers_under(&plan.changes, "/statusLine"), ["/statusLine"]);
        assert!(!plan.statusline_left);

        let plan = remove_plan(
            &distro_settings(),
            &distro_user_home(),
            Some(THEIRS),
            None,
            None,
            Some("Ubuntu"),
        )
        .unwrap();
        assert!(pointers_under(&plan.changes, "/statusLine").is_empty());
        assert!(plan.statusline_left);
    }
}
