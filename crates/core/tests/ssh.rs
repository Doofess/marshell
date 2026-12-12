//! An SSH tab (#409): the foreground watcher finds the `ssh` in front of a tab's shell, the row names the machine its
//! command line reaches (the owner's ruling of 2026-12-09: as typed, never `ssh -G`, never an SSH config) and the
//! remote shell's directory, and both go when the `ssh` does. The tab's own current directory stays where its shell
//! was.
//!
//! The `ssh` is a stand-in: a copy of the fake agent named `ssh-marshell-test.exe`, never `ssh.exe`, which notes each run
//! of it. Windows only: it runs under `cmd.exe`, so the process chain has a shell to read.
#![cfg(windows)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_core::pty::ShellState;
use marshell_core::server::{AppState, router};
use marshell_protocol::api::{Profile, ShellFamily};
use std::path::Path;
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5555;
const ORIGIN: &str = "http://tauri.localhost";
/// The stand-in's name, and the program name the watcher is told is `ssh`.
const SSH: &str = "ssh-marshell-test";

/// A `cmd /k` tab that runs the stand-in from the tab's folder (`cmd` here doesn't search the current folder, so
/// `.\`), as `ssh -p 2200 me@box.example`. It "logs in" until the file `go` exists (`release`), or at once with none,
/// prints `reports`, and stays `stays_ms`, so the shell is then left with nothing in front.
fn profile(reports: &str, stays_ms: u64, go: Option<&Path>) -> Profile {
    let line = format!(r".\{SSH}.exe -p 2200 me@box.example");
    let command = ["cmd.exe", "/d", "/k", &line].map(String::from).to_vec();
    profile_running(command, reports, stays_ms, go)
}

/// A tab whose own program is `command`, the stand-in told as `profile` says.
fn profile_running(command: Vec<String>, reports: &str, stays_ms: u64, go: Option<&Path>) -> Profile {
    let mut env: Vec<(String, String)> = vec![
        ("FAKE_SSH_EMIT".into(), reports.into()),
        ("FAKE_SSH_FOR_MS".into(), stays_ms.to_string()),
    ];
    if let Some(go) = go {
        env.push(("FAKE_SSH_GO".into(), go.to_string_lossy().into_owned()));
    }
    Profile {
        id: "ssh".into(),
        name: "ssh".into(),
        command,
        family: ShellFamily::Cmd,
        cwd: None,
        env,
        shell_integration: false,
        terminal_theme: None,
        detected: true,
    }
}

/// A Marshell home, and the folder the tab runs in, holding the stand-in.
struct Scratch {
    home: tempfile::TempDir,
    folder: tempfile::TempDir,
}

impl Scratch {
    fn stand_in(&self) -> String {
        self.folder
            .path()
            .join(format!("{SSH}.exe"))
            .to_string_lossy()
            .into_owned()
    }

    /// Each run of the stand-in, its arguments one line each.
    fn runs(&self) -> Vec<String> {
        let runs = std::fs::read_to_string(self.folder.path().join("ssh-runs")).unwrap_or_default();
        runs.lines().map(str::to_string).collect()
    }
}

fn scratch() -> Scratch {
    common::tie_children_to_test();
    let scratch = Scratch {
        home: tempfile::tempdir().unwrap(),
        folder: tempfile::tempdir().unwrap(),
    };
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), scratch.stand_in()).unwrap();
    scratch
}

/// The state, its tab's stand-in waiting for `release` (`gated`) before it reports.
fn state_in(scratch: &Scratch, reports: &str, stays_ms: u64, gated: bool) -> AppState {
    let go = gated.then(|| go_file(scratch));
    state_with(scratch, profile(reports, stays_ms, go.as_deref()))
}

fn state_with(scratch: &Scratch, profile: Profile) -> AppState {
    AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        scratch.home.path().to_path_buf(),
        vec![profile],
    )
    .with_ssh(SSH)
}

fn go_file(scratch: &Scratch) -> std::path::PathBuf {
    scratch.home.path().join("ssh-go")
}

/// Lets a gated stand-in print its reports: once the row shows its `ssh`, so they come while it does.
fn release(scratch: &Scratch) {
    std::fs::write(go_file(scratch), "").unwrap();
}

fn api(method: &str, path: &str, body: Option<serde_json::Value>) -> Request<Body> {
    let builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
    match body {
        Some(json) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    }
}

async fn open(app: &axum::Router, cwd: &Path) -> String {
    let body = serde_json::json!({"cols": 80, "rows": 24, "profile_id": "ssh", "cwd": cwd.to_string_lossy()});
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024).await.unwrap();
    serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["tab_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The whole list's JSON, as the UI gets it, and the tab's row in it.
async fn listed(app: &axum::Router, tab: &str) -> (String, serde_json::Value) {
    let res = app.clone().oneshot(api("GET", "/v1/sessions", None)).await.unwrap();
    let bytes = axum::body::to_bytes(res.into_body(), 256 * 1024).await.unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let list: serde_json::Value = serde_json::from_str(&text).unwrap();
    let row = list["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["tab_id"] == tab)
        .cloned()
        .unwrap();
    (text, row)
}

/// Polls the tab's row until `done` holds. On every poll on the way the tab's current directory is its launch
/// directory: no report from the remote shell ever moves it, not even for a moment before the watcher sees the `ssh`.
async fn until_row(
    app: &axum::Router,
    tab: &str,
    what: &str,
    done: impl Fn(&serde_json::Value) -> bool,
) -> serde_json::Value {
    let start = Instant::now();
    loop {
        let (_, row) = listed(app, tab).await;
        assert_eq!(row["current_dir"], row["cwd"], "{what}: {row}");
        if done(&row) {
            return row;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "never: {what}: {row}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn stop(st: &AppState, tab: &str) {
    if let Some(session) = st.remove_session(tab) {
        session.force_kill();
    }
}

/// The remote shell's reports as a real one sends them: an OSC 7 from its host, an OSC 9;9 that looks like a path on
/// this PC, and OSC 3008 last.
fn remote_reports() -> String {
    [
        "\x1b]7;file://box.example/home/gee\x1b\\",
        "\x1b]9;9;\"C:\\Users\\gee\"\x1b\\",
        "\x1b]3008;start=1;user=gee;hostname=box.example;cwd=/srv/app\x1b\\",
    ]
    .concat()
}

/// Story 27: the row names the machine the `ssh` command line reaches, as typed, from the moment the `ssh` is seen; the
/// remote shell's directory follows its reports, and the tab's own directory never does. Both go when the `ssh` ends.
/// Marshell runs no `ssh` of its own (no `ssh -G`): the stand-in ran once, as the tab's.
#[tokio::test]
async fn an_ssh_tab_shows_the_typed_target_and_the_remote_directory() {
    let scratch = scratch();
    let st = state_in(&scratch, &remote_reports(), 4000, true);
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;
    let launch = scratch.folder.path().to_string_lossy().into_owned();

    let row = until_row(&app, &tab, "the ssh is seen", |r| r.get("ssh").is_some()).await;
    let typed = serde_json::json!({"user": "me", "host": "box.example", "port": 2200});
    assert_eq!(row["ssh"]["target"], typed, "{row}");
    release(&scratch);
    let row = until_row(&app, &tab, "the remote directory", |r| {
        r["ssh"]["directory"] == "/srv/app"
    })
    .await;
    assert_eq!(row["ssh"]["target"], typed, "{row}");
    assert_eq!(row["current_dir"], launch.as_str(), "{row}");
    assert_eq!(scratch.runs(), ["-p 2200 me@box.example"]);

    let row = until_row(&app, &tab, "the ssh goes when it ends", |r| r.get("ssh").is_none()).await;
    assert_eq!(row["current_dir"], launch.as_str(), "{row}");
    stop(&st, &tab);
}

/// A remote shell's last report can come just before `ssh` exits, with no reading of the watcher between: a path that
/// looks like this PC's (OSC 9;9) is still the remote shell's, and never becomes the tab's directory once `ssh` is gone.
#[tokio::test]
async fn a_remote_report_just_before_ssh_exits_never_moves_the_tab() {
    let scratch = scratch();
    let report = "\x1b]9;9;\"C:\\Users\\gee\"\x1b\\";
    let st = state_in(&scratch, report, 50, true);
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;
    let launch = scratch.folder.path().to_string_lossy().into_owned();

    until_row(&app, &tab, "the ssh is seen", |r| r.get("ssh").is_some()).await;
    release(&scratch);
    until_row(&app, &tab, "the ssh goes", |r| r.get("ssh").is_none()).await;
    // A second reading after it went.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let (_, row) = listed(&app, &tab).await;
    assert_eq!(row["current_dir"], launch.as_str(), "{row}");
    stop(&st, &tab);
}

/// #524: while an `ssh` is in front the tab is on another machine, so it names no current project, though its own
/// directory is a checkout of this PC; once the `ssh` goes it names that checkout again.
#[tokio::test]
async fn an_ssh_tab_has_no_current_project_until_the_ssh_goes() {
    let scratch = scratch();
    std::fs::create_dir_all(scratch.folder.path().join(".git")).unwrap();
    let real = std::fs::canonicalize(scratch.folder.path()).unwrap();
    let real = real.to_string_lossy().into_owned();
    let checkout = real.strip_prefix(r"\\?\").unwrap_or(&real).to_string();
    let st = state_in(&scratch, &remote_reports(), 300, true);
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;

    until_row(&app, &tab, "the ssh is seen", |r| r.get("ssh").is_some()).await;
    // Readings come once a second: across two of them the row stays on the other machine and names no project here.
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(2500) {
        let (_, row) = listed(&app, &tab).await;
        assert!(row.get("ssh").is_some(), "{row}");
        assert!(row.get("current_project").is_none(), "{row}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    release(&scratch);
    until_row(&app, &tab, "the checkout is named again once the ssh goes", |r| {
        r.get("ssh").is_none() && r["current_project"] == checkout.as_str()
    })
    .await;
    stop(&st, &tab);
}

/// The remote shell can report before the watcher first sees the `ssh` (it reads once a second), in a shell with no
/// prompt marks to say a command started: that report is the remote shell's too, and never the tab's directory.
#[tokio::test]
async fn a_remote_report_before_the_first_sighting_never_moves_the_tab() {
    let scratch = scratch();
    let reports = [
        "\x1b]9;9;\"C:\\Users\\gee\"\x1b\\",
        "\x1b]7;file://box.example/home/gee\x1b\\",
    ]
    .concat();
    let st = state_in(&scratch, &reports, 4000, false);
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;
    let launch = scratch.folder.path().to_string_lossy().into_owned();

    let row = until_row(&app, &tab, "the ssh is seen", |r| r.get("ssh").is_some()).await;
    assert_eq!(row["current_dir"], launch.as_str(), "{row}");
    let row = until_row(&app, &tab, "the remote directory", |r| {
        r["ssh"]["directory"] == "/home/gee"
    })
    .await;
    assert_eq!(row["current_dir"], launch.as_str(), "{row}");
    stop(&st, &tab);
}

/// The remote shell's own prompt marks put the row at its prompt, where a child is no foreground: the tab's `ssh`, on the
/// tab's own console, stays its `ssh` reading after reading, with its target.
#[tokio::test]
async fn an_ssh_on_the_tabs_console_stays_while_the_remote_prompt_shows() {
    let scratch = scratch();
    let reports = [
        "\x1b]133;C\x1b\\\x1b]133;D;0\x1b\\\x1b]133;A\x1b\\".to_string(),
        remote_reports(),
    ]
    .concat();
    let st = state_in(&scratch, &reports, 6000, true);
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;

    until_row(&app, &tab, "the ssh is seen", |r| r.get("ssh").is_some()).await;
    release(&scratch);
    until_row(&app, &tab, "the remote directory", |r| {
        r["ssh"]["directory"] == "/srv/app"
    })
    .await;
    let typed = serde_json::json!({"user": "me", "host": "box.example", "port": 2200});
    // Two readings of the watcher, at least, at the remote prompt.
    let seen = Instant::now();
    while seen.elapsed() < Duration::from_millis(2500) {
        let (_, row) = listed(&app, &tab).await;
        assert_eq!(row["ssh"]["target"], typed, "{row}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    stop(&st, &tab);
}

/// Round 2's Important 2: an `ssh` the tab's program started in another window (`Start-Process ssh box`; here on a
/// hidden console, so no window opens) is its child, but not the tab's: the row never shows it.
#[tokio::test]
async fn an_ssh_started_on_another_console_is_not_the_tabs() {
    let scratch = scratch();
    let command = [
        env!("CARGO_BIN_EXE_fake-agent").to_string(),
        "hidden".into(),
        scratch.stand_in(),
        "-p".into(),
        "2200".into(),
        "me@box.example".into(),
    ]
    .to_vec();
    let st = state_with(&scratch, profile_running(command, &remote_reports(), 4000, None));
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;

    let start = Instant::now();
    while scratch.runs().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(15), "the stand-in never ran");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    // Two readings of the watcher, at least, while it runs.
    let seen = Instant::now();
    while seen.elapsed() < Duration::from_millis(2500) {
        let (_, row) = listed(&app, &tab).await;
        assert!(row.get("ssh").is_none(), "{row}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    stop(&st, &tab);
}

/// What a remote shell, or anything that pretends, prints to put the tab at its prompt (#434): a plain prompt mark, a
/// report from another machine, and a prompt mark with a guessed nonce.
fn pretend_prompt() -> String {
    [
        "\x1b]133;A\x1b\\",
        "\x1b]7;file://box.example/home/gee\x1b\\",
        "\x1b]633;A;deadbeef\x1b\\",
    ]
    .concat()
}

/// A Git Bash tab with Marshell's integration, its home a scratch folder so no rc of the person's loads, and the
/// stand-in told as `profile` says. None without Git Bash.
fn git_bash_tab(scratch: &Scratch, reports: &str, stays_ms: u64, go: Option<&Path>) -> Option<AppState> {
    let roots: Vec<std::path::PathBuf> = ["ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(|v| std::env::var_os(v).map(std::path::PathBuf::from))
        .collect();
    let Some(bash) = marshell_core::profiles::detect::git_bash_path(&roots) else {
        println!("skipped: Git Bash not found");
        return None;
    };
    let shell_home = scratch.home.path().join("shell-home");
    std::fs::create_dir_all(&shell_home).unwrap();
    let mut profile = profile_running(vec![bash.to_string_lossy().into_owned()], reports, stays_ms, go);
    profile.family = ShellFamily::Posix;
    profile.shell_integration = true;
    profile
        .env
        .push(("HOME".into(), shell_home.to_string_lossy().into_owned()));
    Some(state_with(scratch, profile))
}

/// Waits until the tab's shell, by the marks it attests, is in `want`.
async fn until_shell(st: &AppState, tab: &str, want: ShellState) {
    let start = Instant::now();
    loop {
        let shell = st.session(tab).and_then(|s| s.shell_state());
        if shell == Some(want) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "never {want:?}: {shell:?}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// `until_row` for a tab whose shell has reported its directory (`dir`, as it spells it): it stays there.
async fn until_row_in(
    app: &axum::Router,
    tab: &str,
    dir: &serde_json::Value,
    what: &str,
    done: impl Fn(&serde_json::Value) -> bool,
) -> serde_json::Value {
    let start = Instant::now();
    loop {
        let (_, row) = listed(app, tab).await;
        assert_eq!(&row["current_dir"], dir, "{what}: {row}");
        if done(&row) {
            return row;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "never: {what}: {row}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn type_line(st: &AppState, tab: &str, line: &str) {
    st.session(tab).unwrap().write_input(line.as_bytes().to_vec());
}

/// The rule (#434): with an `ssh` run in front of a shell that attests its marks, whatever the remote side prints (a
/// prompt mark, VS Code's or a guessed nonce, a folder report from its host) leaves the tab running: the row shows the
/// `ssh`, the remote folder goes to it, and the tab's own directory doesn't move.
#[tokio::test]
async fn an_ssh_in_front_of_an_attesting_shell_keeps_the_tab_running_whatever_it_prints() {
    let scratch = scratch();
    let go = go_file(&scratch);
    let Some(st) = git_bash_tab(&scratch, &pretend_prompt(), 6000, Some(&go)) else {
        return;
    };
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;
    until_shell(&st, &tab, ShellState::Prompt).await;
    let (_, before) = listed(&app, &tab).await;
    type_line(&st, &tab, &format!("./{SSH}.exe -p 2200 me@box.example\r"));

    // The remote side prints once it has "logged in", after the row shows the `ssh`, so its folder report reaches the
    // row directly. One that came before, after the `ssh` started, would reach it too, as the hint the row takes once it
    // shows the `ssh` (`report_unattested`); this test waits so that it checks the direct path.
    let dir = &before["current_dir"];
    until_row_in(&app, &tab, dir, "the ssh row", |r| r.get("ssh").is_some()).await;
    release(&scratch);
    let row = until_row_in(&app, &tab, dir, "the remote folder", |r| {
        r["ssh"]["directory"] == "/home/gee"
    })
    .await;
    let typed = serde_json::json!({"user": "me", "host": "box.example", "port": 2200});
    assert_eq!(row["ssh"]["target"], typed, "{row}");
    // Two readings of the watcher, at least, after the remote side's prompt marks.
    let seen = Instant::now();
    while seen.elapsed() < Duration::from_millis(2500) {
        let (_, row) = listed(&app, &tab).await;
        assert_eq!(row["ssh"]["target"], typed, "{row}");
        assert_eq!(row["current_dir"], before["current_dir"], "{row}");
        assert_eq!(st.session(&tab).unwrap().shell_state(), Some(ShellState::Run));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    stop(&st, &tab);
}

/// #434, as #409's "before the first sighting": the remote side can print before the watcher first sees the `ssh` (here
/// at once). Its folder report is still the row's remote directory once the row shows the `ssh`, and never the tab's.
#[tokio::test]
async fn a_remote_report_before_the_first_sighting_in_an_attesting_shell_is_the_ssh_rows() {
    let scratch = scratch();
    let Some(st) = git_bash_tab(&scratch, &pretend_prompt(), 6000, None) else {
        return;
    };
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;
    until_shell(&st, &tab, ShellState::Prompt).await;
    let (_, before) = listed(&app, &tab).await;
    type_line(&st, &tab, &format!("./{SSH}.exe -p 2200 me@box.example\r"));
    let dir = &before["current_dir"];
    until_row_in(&app, &tab, dir, "the remote folder", |r| {
        r["ssh"]["directory"] == "/home/gee"
    })
    .await;
    assert_eq!(st.session(&tab).unwrap().shell_state(), Some(ShellState::Run));
    stop(&st, &tab);
}

/// The rule (#434): an `ssh` put in the background (`ssh box &`) is alive in the tab's chain, but the shell attests its
/// prompt, so no `ssh` is in front: the row never shows it, and what it prints later moves nothing.
#[tokio::test]
async fn an_ssh_in_the_background_of_an_attesting_shell_is_not_in_front() {
    let scratch = scratch();
    let go = go_file(&scratch);
    let Some(st) = git_bash_tab(&scratch, &pretend_prompt(), 6000, Some(&go)) else {
        return;
    };
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;
    until_shell(&st, &tab, ShellState::Prompt).await;
    let (_, before) = listed(&app, &tab).await;
    type_line(&st, &tab, &format!("./{SSH}.exe -p 2200 me@box.example &\r"));
    let start = Instant::now();
    while scratch.runs().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(15), "the stand-in never ran");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    until_shell(&st, &tab, ShellState::Prompt).await;
    release(&scratch);
    // Two readings of the watcher, at least, with the stand-in alive and its marks printed.
    let seen = Instant::now();
    while seen.elapsed() < Duration::from_millis(2500) {
        let (_, row) = listed(&app, &tab).await;
        assert!(row.get("ssh").is_none(), "{row}");
        assert_eq!(row["current_dir"], before["current_dir"], "{row}");
        assert_eq!(st.session(&tab).unwrap().shell_state(), Some(ShellState::Prompt));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    stop(&st, &tab);
}

/// Review finding 1 of #434: a tab is given a nonce at spawn, but its integration may never load (WSL's `*)` arm, pwsh
/// in Constrained Language Mode, an rc that `exec`s another shell). Such a tab keeps today's rules: the folder its shell
/// reports with plain marks is its directory, as in a tab without a nonce. Here the rc `exec`s a bash with no
/// integration, whose prompt sends a plain OSC 9;9 for another folder.
#[tokio::test]
async fn a_tab_whose_shell_never_attests_keeps_todays_rules() {
    let scratch = scratch();
    let Some(st) = git_bash_tab(&scratch, "", 0, None) else {
        return;
    };
    let shell_home = scratch.home.path().join("shell-home");
    let elsewhere = scratch.folder.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(
        shell_home.join("plain-prompt.sh"),
        format!(
            "printf '\\033]133;D\\007\\033]9;9;%s\\007\\033]133;A\\007' '{}'\n",
            elsewhere.display()
        ),
    )
    .unwrap();
    std::fs::write(
        shell_home.join(".bashrc"),
        "export PROMPT_COMMAND='. \"$HOME/plain-prompt.sh\"'\nexec bash --norc --noprofile -i\n",
    )
    .unwrap();
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;
    let start = Instant::now();
    loop {
        let (_, row) = listed(&app, &tab).await;
        if row["current_dir"].as_str().is_some_and(|d| d.ends_with("elsewhere")) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "never moved: {row}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(st.session(&tab).unwrap().shell_state(), None);
    stop(&st, &tab);
}

/// The owner's ruling of 2026-12-08: a tab whose own program is `ssh` (a profile with the command `ssh me@box`) is an
/// SSH tab like one whose shell runs it: the same typed target, the same remote directory, and both go when it ends.
#[tokio::test]
async fn a_tab_whose_own_program_is_ssh_is_an_ssh_tab() {
    let scratch = scratch();
    let command = [scratch.stand_in(), "-p".into(), "2200".into(), "me@box.example".into()].to_vec();
    let go = go_file(&scratch);
    let st = state_with(&scratch, profile_running(command, &remote_reports(), 1500, Some(&go)));
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;

    until_row(&app, &tab, "the ssh is seen", |r| r.get("ssh").is_some()).await;
    release(&scratch);
    let row = until_row(&app, &tab, "the target and the remote directory", |r| {
        !r["ssh"]["target"].is_null() && r["ssh"]["directory"] == "/srv/app"
    })
    .await;
    assert_eq!(
        row["ssh"]["target"],
        serde_json::json!({"user": "me", "host": "box.example", "port": 2200}),
        "{row}"
    );
    let row = until_row(&app, &tab, "the ssh goes with the tab's program", |r| {
        r.get("ssh").is_none()
    })
    .await;
    assert_ne!(row["state"], "running", "{row}");
    stop(&st, &tab);
}
