mod common;

use std::io::Cursor;
use std::path::Path;
use std::time::{Duration, Instant};

use common::{Reply, argv, env_of, refused_port, serve, write_endpoint};
use stackade_hook::run;

const WAIT: Duration = Duration::from_secs(2);
const STDIN: &[u8] = b"{\"model\":{\"display_name\":\"Opus\"}}\n";

fn write_chain(home: &Path, command: &str) {
    let dir = home.join("agents").join("claude");
    std::fs::create_dir_all(&dir).unwrap();
    let chain = serde_json::json!({"version":1,"statusLine":{"type":"command","command":command}});
    std::fs::write(dir.join("statusline-chain.json"), chain.to_string()).unwrap();
}

/// The real PATH is passed on, so the resolver finds Git Bash the way it does for a user.
fn go(home: &Path) -> Vec<u8> {
    let path = std::env::var("PATH").unwrap_or_default();
    let extra = [("PATH", path.as_str())];
    let env = env_of(home, &extra);
    run(&argv("statusline"), &mut Cursor::new(STDIN.to_vec()), &env)
}

fn log_lines(home: &Path) -> Vec<String> {
    std::fs::read_to_string(home.join("logs").join("bridge.log"))
        .map(|t| t.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

#[test]
fn prints_the_original_output_byte_for_byte() {
    let home = tempfile::tempdir().unwrap();
    let fake = serve(Reply::new(204, ""));
    write_endpoint(home.path(), fake.port, "t");
    write_chain(home.path(), "cat");
    let out = go(home.path());
    assert_eq!(out, STDIN);
    let c = fake.captured(WAIT).expect("no request");
    assert_eq!(c.headers["x-stackade-role"], "statusline");
    assert_eq!(c.headers["x-stackade-agent"], "claude");
    assert_eq!(c.body, STDIN);
    assert!(log_lines(home.path()).is_empty());
}

#[test]
fn still_prints_when_the_app_is_closed() {
    let home = tempfile::tempdir().unwrap();
    write_chain(home.path(), "cat");
    assert_eq!(go(home.path()), STDIN);
    // A stale endpoint file does the same.
    write_endpoint(home.path(), refused_port(), "t");
    assert_eq!(go(home.path()), STDIN);
}

#[test]
fn still_prints_when_the_core_answers_an_error() {
    let home = tempfile::tempdir().unwrap();
    let fake = serve(Reply::new(401, "no"));
    write_endpoint(home.path(), fake.port, "secret-token");
    write_chain(home.path(), "cat");
    assert_eq!(go(home.path()), STDIN);
    assert!(fake.captured(WAIT).is_some());
}

#[test]
fn failing_original_prints_nothing_of_ours() {
    let home = tempfile::tempdir().unwrap();
    let fake = serve(Reply::new(204, ""));
    write_endpoint(home.path(), fake.port, "t");
    write_chain(home.path(), "printf x; exit 3");
    let out = go(home.path());
    assert!(out.is_empty(), "{:?}", String::from_utf8_lossy(&out));
    let lines = log_lines(home.path());
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains(" statusline "), "{}", lines[0]);
    assert!(!lines[0].contains("Opus"), "the body is not logged: {}", lines[0]);
}

#[test]
fn missing_chain_file_prints_nothing_and_logs() {
    let home = tempfile::tempdir().unwrap();
    let out = go(home.path());
    assert!(out.is_empty());
    let lines = log_lines(home.path());
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains(" statusline "), "{}", lines[0]);
}

#[test]
fn broken_chain_file_prints_nothing_and_logs() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("agents").join("claude");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("statusline-chain.json"), "{not json").unwrap();
    assert!(go(home.path()).is_empty());
    assert_eq!(log_lines(home.path()).len(), 1);
    std::fs::write(dir.join("statusline-chain.json"), r#"{"version":1,"statusLine":{}}"#).unwrap();
    assert!(go(home.path()).is_empty());
    assert_eq!(log_lines(home.path()).len(), 2);
}

#[test]
fn columns_and_lines_reach_the_original() {
    let home = tempfile::tempdir().unwrap();
    write_chain(home.path(), "printf '%s,%s' \"$COLUMNS\" \"$LINES\"");
    let path = std::env::var("PATH").unwrap_or_default();
    let extra = [("PATH", path.as_str()), ("COLUMNS", "97"), ("LINES", "31")];
    let env = env_of(home.path(), &extra);
    let out = run(&argv("statusline"), &mut Cursor::new(STDIN.to_vec()), &env);
    assert_eq!(out, b"97,31");
}

#[test]
fn null_chain_prints_nothing_and_logs_nothing() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("agents").join("claude");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("statusline-chain.json"), r#"{"version":1,"statusLine":null}"#).unwrap();
    assert!(go(home.path()).is_empty());
    assert!(!home.path().join("logs").join("bridge.log").exists());
}

/// The core reads context and plan use from the status line, so it gets the copy even when the person had no status line.
#[test]
fn a_null_chain_still_reaches_the_core() {
    let home = tempfile::tempdir().unwrap();
    let fake = serve(Reply::new(204, ""));
    write_endpoint(home.path(), fake.port, "t");
    let dir = home.path().join("agents").join("claude");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("statusline-chain.json"), r#"{"version":1,"statusLine":null}"#).unwrap();
    assert!(go(home.path()).is_empty());
    let c = fake.captured(WAIT).expect("no request");
    assert_eq!(c.headers["x-stackade-role"], "statusline");
    assert_eq!(c.body, STDIN);
}

/// Grok Build and Copilot CLI run Claude Code's settings: a Claude status line one of them runs is not Claude's, so the
/// core gets no copy of it, which would name the tab "Claude Code". The person's own line still runs and prints.
#[test]
fn a_claude_status_line_run_by_grok_or_copilot_reaches_no_core() {
    for (name, value) in [("GROK_HOOK_EVENT", "status_line"), ("COPILOT_CLI", "1")] {
        let home = tempfile::tempdir().unwrap();
        let fake = serve(Reply::new(204, ""));
        write_endpoint(home.path(), fake.port, "t");
        write_chain(home.path(), "cat");
        let path = std::env::var("PATH").unwrap_or_default();
        let extra = [("PATH", path.as_str()), ("STACKADE_TAB_ID", "tab1"), (name, value)];
        let env = env_of(home.path(), &extra);
        let out = run(&argv("statusline"), &mut Cursor::new(STDIN.to_vec()), &env);
        assert_eq!(out, STDIN, "{name}");
        assert!(
            fake.captured(Duration::from_millis(300)).is_none(),
            "{name}: the bridge posted a status line that is not Claude's"
        );
    }
}

/// #423: the status line's copy names the tab's process too, as a hook's call does.
#[test]
fn the_status_lines_copy_names_the_tabs_process() {
    let home = tempfile::tempdir().unwrap();
    let fake = serve(Reply::new(204, ""));
    write_endpoint(home.path(), fake.port, "t");
    let dir = home.path().join("agents").join("claude");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("statusline-chain.json"), r#"{"version":1,"statusLine":null}"#).unwrap();
    let extra = [("STACKADE_TAB_ID", "tab1"), ("STACKADE_TAB_GENERATION", "7")];
    let env = env_of(home.path(), &extra);
    run(&argv("statusline"), &mut Cursor::new(STDIN.to_vec()), &env);
    let c = fake.captured(WAIT).expect("no request");
    assert_eq!(c.headers["x-stackade-tab"], "tab1");
    assert_eq!(c.headers["x-stackade-generation"], "7");
}

#[test]
fn a_missing_chain_file_still_reaches_the_core() {
    let home = tempfile::tempdir().unwrap();
    let fake = serve(Reply::new(204, ""));
    write_endpoint(home.path(), fake.port, "t");
    assert!(go(home.path()).is_empty());
    assert_eq!(fake.captured(WAIT).expect("no request").body, STDIN);
}

#[test]
fn a_chain_naming_the_bridge_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let marker = home.path().join("ran");
    // If the chain were run, the marker file would be left behind.
    let command = format!(
        "touch '{}'; \"C:/m/bin/stackade-hook.exe\" statusline --agent claude --tag stade1",
        marker.display().to_string().replace('\\', "/")
    );
    write_chain(home.path(), &command);
    assert!(go(home.path()).is_empty());
    assert!(!marker.exists(), "the chain was run");
    let lines = log_lines(home.path());
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains(" statusline "), "{}", lines[0]);
    assert!(lines[0].contains("StackADE's own status line"), "{}", lines[0]);
}

#[test]
fn slow_core_does_not_delay_output() {
    let home = tempfile::tempdir().unwrap();
    let fake = serve(Reply::new(204, "").delayed(Duration::from_secs(2)));
    write_endpoint(home.path(), fake.port, "t");
    write_chain(home.path(), "cat");
    let start = Instant::now();
    let out = go(home.path());
    let took = start.elapsed();
    eprintln!("slow_core_does_not_delay_output took {took:?}");
    assert_eq!(out, STDIN);
    assert!(took < Duration::from_secs(1), "took {took:?}");
}
