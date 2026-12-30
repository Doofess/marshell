mod common;

use futures_util::{SinkExt, StreamExt};
use stackade_core::pty::elevated::PtyControl;
use stackade_core::pty::{MarkCallback, PtyParts, Pull, Session, SpawnSpec};
use stackade_core::registry::Relaunch;
use stackade_core::server::{CoreConfig, RunningCore, start};
use stackade_protocol::api::{CreateSessionRequest, CreateSessionResponse};
use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

async fn core() -> (RunningCore, tempfile::TempDir) {
    common::tie_children_to_test();
    let home = tempfile::tempdir().unwrap();
    let core = start(CoreConfig {
        home: home.path().to_path_buf(),
        allowed_origins: vec![],
        programs_dir: None,
        notify: None,
        focus: None,
        notify_paused: Default::default(),
        window_hidden: Default::default(),
        in_front: None,
        import: None,
        default_folder: None,
        dev_build: false,
        dev_scratch_home: false,
    })
    .await
    .unwrap();
    (core, home)
}

fn fake(args: &[&str]) -> Vec<String> {
    let mut v = vec![env!("CARGO_BIN_EXE_fake-agent").to_string()];
    v.extend(args.iter().map(|s| s.to_string()));
    v
}

async fn create(core: &RunningCore, shell: Vec<String>, cwd: Option<String>) -> Result<String, (u16, String)> {
    let url = format!("http://127.0.0.1:{}/v1/sessions", core.endpoint.port);
    let token = core.endpoint.token.clone();
    let body = CreateSessionRequest {
        shell: Some(shell),
        cwd,
        cols: 80,
        rows: 24,
        elevated: false,
        profile_id: None,
        agent: None,
        name: None,
        prompt: None,
        mode: None,
        setup: None,
        color_scheme: None,
        terminal_background: None,
        preset: None,
        cli_task: None,
    };
    tokio::task::spawn_blocking(move || {
        let res = ureq::post(&url)
            .header("Authorization", &format!("Bearer {token}"))
            .config()
            .http_status_as_error(false)
            .build()
            .send_json(&body)
            .unwrap();
        let status = res.status().as_u16();
        let mut res = res;
        if status == 200 {
            Ok(res.body_mut().read_json::<CreateSessionResponse>().unwrap().tab_id)
        } else {
            Err((status, res.body_mut().read_to_string().unwrap_or_default()))
        }
    })
    .await
    .unwrap()
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(core: &RunningCore, tab: &str, resume_from: u64) -> Ws {
    let mut req = format!("ws://127.0.0.1:{}/v1/pty/{tab}", core.endpoint.port)
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        format!("stackade.v1, token.{}", core.endpoint.token).parse().unwrap(),
    );
    let (mut ws, res) = tokio_tungstenite::connect_async(req).await.unwrap();
    assert_eq!(res.headers()["sec-websocket-protocol"], "stackade.v1");
    let mut resume = vec![0x13];
    resume.extend_from_slice(&resume_from.to_be_bytes());
    ws.send(Message::Binary(resume.into())).await.unwrap();
    ws
}

struct Received {
    bytes: Vec<u8>,
    exit: Option<i32>,
    end: u64,
    resets: usize,
    /// The offset of every LIVE frame, in arrival order.
    live: Vec<u64>,
    /// Every SIZE frame, as (cols, rows), in arrival order.
    sizes: Vec<(u16, u16)>,
    /// The size told right before each reset, or None when another frame came between.
    reset_sizes: Vec<Option<(u16, u16)>>,
}

/// Reads frames, acking each, until EXIT, `stop` matches, or the timeout passes.
async fn read_until(ws: &mut Ws, timeout: Duration, stop: impl Fn(&[u8]) -> bool) -> Received {
    let mut r = Received {
        bytes: vec![],
        exit: None,
        end: 0,
        resets: 0,
        live: vec![],
        sizes: vec![],
        reset_sizes: vec![],
    };
    let mut just_told = None;
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline && !stop(&r.bytes) {
        let f = match tokio::time::timeout(Duration::from_millis(200), ws.next()).await {
            Err(_) => continue,
            Ok(Some(Ok(Message::Binary(f)))) => f,
            Ok(Some(Ok(Message::Close(_)))) | Ok(None) | Ok(Some(Err(_))) => break,
            Ok(Some(Ok(_))) => continue,
        };
        let seq = || u64::from_be_bytes(f[1..9].try_into().unwrap());
        let told = just_told.take();
        match f[0] {
            // SIZE carries no output either.
            0x05 => {
                let sizes = sizes_in(&f[1..]);
                just_told = sizes.last().copied();
                r.sizes.extend(sizes);
                continue;
            }
            0x01 => {
                r.bytes.extend_from_slice(&f[9..]);
                r.end = seq() + (f.len() - 9) as u64;
            }
            0x03 => {
                r.resets += 1;
                r.reset_sizes.push(told);
                r.bytes.extend_from_slice(&f[9..]);
                r.end = seq();
            }
            0x02 => {
                r.exit = Some(i32::from_be_bytes(f[1..5].try_into().unwrap()));
                break;
            }
            // LIVE carries no output and needs no ack.
            0x04 => {
                r.live.push(seq());
                continue;
            }
            // Nor does PROCESS.
            0x06 => continue,
            _ => {}
        }
        let mut ack = vec![0x12];
        ack.extend_from_slice(&r.end.to_be_bytes());
        ws.send(Message::Binary(ack.into())).await.unwrap();
    }
    r
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[tokio::test]
async fn echo_round_trip_and_exit() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["echo"]), None).await.unwrap();
    let mut ws = connect(&core, &tab, 0).await;
    let mut input = vec![0x10];
    input.extend_from_slice(b"ping\r");
    ws.send(Message::Binary(input.into())).await.unwrap();
    let got = read_until(&mut ws, Duration::from_secs(10), |b| text(b).contains("got:ping")).await;
    assert!(text(&got.bytes).contains("got:ping"));
    let mut input = vec![0x10];
    input.extend_from_slice(b"exit\r");
    ws.send(Message::Binary(input.into())).await.unwrap();
    let rest = read_until(&mut ws, Duration::from_secs(10), |_| false).await;
    assert_eq!(rest.exit, Some(0));
}

#[tokio::test]
async fn cwd_with_space() {
    let (core, _home) = core().await;
    let dir = tempfile::Builder::new().prefix("has space ").tempdir().unwrap();
    let tab = create(&core, fake(&["cwd"]), Some(dir.path().display().to_string()))
        .await
        .unwrap();
    let mut ws = connect(&core, &tab, 0).await;
    let got = read_until(&mut ws, Duration::from_secs(10), |_| false).await;
    let name = dir.path().file_name().unwrap().to_string_lossy().into_owned();
    assert!(text(&got.bytes).contains(&name), "cwd output: {}", text(&got.bytes));
}

/// The session sees its terminal id (its tab id) and agent in its environment, and no session number, even one the app itself
/// inherited from a terminal an older build opened.
#[cfg(windows)]
#[tokio::test]
async fn session_env_has_terminal_id() {
    // No other test in this binary reads or sets it, so setting the process environment cannot race one.
    unsafe { std::env::set_var("STACKADE_SESSION_NUMBER", "3") };
    let (core, _home) = core().await;
    let shell = vec![
        "cmd".to_string(),
        "/c".to_string(),
        "echo env=%STACKADE_TERMINAL_ID%,%STACKADE_AGENT%,%STACKADE_SESSION_NUMBER%,%STACKADE_TAB_GENERATION%"
            .to_string(),
    ];
    let tab = create(&core, shell, None).await.unwrap();
    // The generation of the tab's process, which its hooks' bridge sends with each call (#423).
    let generation = core.state.registry().generation(&tab).unwrap();
    // cmd leaves an unset variable as its own name.
    let want = format!("env={tab},shell,%STACKADE_SESSION_NUMBER%,{generation}");
    let mut ws = connect(&core, &tab, 0).await;
    let got = read_until(&mut ws, Duration::from_secs(10), |b| text(b).contains(&want)).await;
    assert!(text(&got.bytes).contains(&want), "output: {}", text(&got.bytes));
}

#[cfg(unix)]
#[tokio::test]
async fn session_env_has_terminal_id() {
    let (core, _home) = core().await;
    let shell = vec![
        "sh".to_string(),
        "-c".to_string(),
        "echo env=$STACKADE_TERMINAL_ID,$STACKADE_AGENT,$STACKADE_SESSION_NUMBER.$STACKADE_TAB_GENERATION".to_string(),
    ];
    let tab = create(&core, shell, None).await.unwrap();
    let generation = core.state.registry().generation(&tab).unwrap();
    let want = format!("env={tab},shell,.{generation}");
    let mut ws = connect(&core, &tab, 0).await;
    let got = read_until(&mut ws, Duration::from_secs(10), |b| text(b).contains(&want)).await;
    assert!(text(&got.bytes).contains(&want), "output: {}", text(&got.bytes));
}

#[tokio::test]
async fn utf8_passthrough() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["print", "héllo ✓ 日本"]), None).await.unwrap();
    let mut ws = connect(&core, &tab, 0).await;
    let got = read_until(&mut ws, Duration::from_secs(10), |_| false).await;
    assert!(text(&got.bytes).contains("héllo ✓ 日本"), "got: {:?}", text(&got.bytes));
}

#[tokio::test]
async fn bad_shell_is_an_error() {
    let (core, _home) = core().await;
    let err = create(&core, vec!["definitely-not-a-shell-xyz".into()], None)
        .await
        .unwrap_err();
    assert!(err.0 >= 400, "status {}", err.0);
    assert!(!err.1.is_empty());
}

#[tokio::test]
async fn reconnect_resumes_without_duplicates() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["echo"]), None).await.unwrap();
    let mut ws = connect(&core, &tab, 0).await;
    let mut input = vec![0x10];
    input.extend_from_slice(b"one\r");
    ws.send(Message::Binary(input.into())).await.unwrap();
    let first = read_until(&mut ws, Duration::from_secs(10), |b| text(b).contains("got:one")).await;
    drop(ws);
    let mut ws = connect(&core, &tab, first.end).await;
    let mut input = vec![0x10];
    input.extend_from_slice(b"two\r");
    ws.send(Message::Binary(input.into())).await.unwrap();
    let second = read_until(&mut ws, Duration::from_secs(10), |b| text(b).contains("got:two")).await;
    assert!(
        !text(&second.bytes).contains("got:one"),
        "replayed output that was already acked"
    );
    assert!(text(&second.bytes).contains("got:two"));
}

/// The next binary frame of `ws`.
async fn next_frame(ws: &mut Ws) -> Vec<u8> {
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("no frame")
        {
            Some(Ok(Message::Binary(f))) => return f.to_vec(),
            Some(Ok(_)) => continue,
            other => panic!("socket ended before the frame: {other:?}"),
        }
    }
}

/// The next binary frame of `ws`, which must be PROCESS: the number of the process this connection reached, and whether it has ended.
async fn process_reached(ws: &mut Ws) -> (u64, bool) {
    let f = next_frame(ws).await;
    assert_eq!((f[0], f.len()), (0x06, 10), "not a PROCESS frame: {f:?}");
    assert!(f[9] <= 1, "{f:?}");
    (u64::from_be_bytes(f[1..9].try_into().unwrap()), f[9] == 1)
}

/// Connects to `tab` and answers what its PROCESS frame says.
async fn reached(core: &RunningCore, tab: &str) -> (u64, bool) {
    process_reached(&mut connect(core, tab, 0).await).await
}

/// The number of its process that the tab's row gives a view before it connects.
fn told_by_the_row(core: &RunningCore, tab: &str) -> Option<u64> {
    core.state.registry().row(tab).unwrap().generation
}

/// #771: every connection hears first which process it reached, after each Resume, and the tab's row said the same before.
#[tokio::test]
async fn each_connection_hears_which_process_it_reached_before_anything_else() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["echo"]), None).await.unwrap();
    let other = create(&core, fake(&["echo"]), None).await.unwrap();
    let told = told_by_the_row(&core, &tab).expect("the row names its process");

    let mut first = connect(&core, &tab, 0).await;
    assert_eq!(process_reached(&mut first).await, (told, false));
    assert_eq!(next_frame(&mut first).await[0], 0x04, "LIVE comes next");
    drop(first);
    let mut second = connect(&core, &tab, 0).await;
    assert_eq!(process_reached(&mut second).await, (told, false));
    drop(second);

    let (elsewhere, _) = reached(&core, &other).await;
    assert_eq!(told_by_the_row(&core, &other), Some(elsewhere));
    assert_ne!(elsewhere, told, "two processes share a number");
}

/// #771: the same connection can ask again, and is told again.
#[tokio::test]
async fn a_second_resume_on_one_connection_hears_the_process_again() {
    let (core, _home) = core().await;
    let (tab, end) = session_with_one_line(&core).await;
    let mut ws = connect(&core, &tab, end).await;
    let first = process_reached(&mut ws).await;
    assert_eq!(next_frame(&mut ws).await[0], 0x04);
    let mut resume = vec![0x13];
    resume.extend_from_slice(&end.to_be_bytes());
    ws.send(Message::Binary(resume.into())).await.unwrap();
    assert_eq!(process_reached(&mut ws).await, first);
    assert_eq!(next_frame(&mut ws).await[0], 0x04);
}

/// #771: a Restart gives the row its new process before the old one is out of the way. A socket that still reaches the old one says
/// that one's number, never the row's.
#[tokio::test]
async fn a_socket_that_reaches_the_process_a_restart_replaces_says_that_ones_number() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["echo"]), None).await.unwrap();
    let old = told_by_the_row(&core, &tab).unwrap();
    let (_, new) = core.state.registry().begin_restart(&tab, None).unwrap();
    assert_eq!(told_by_the_row(&core, &tab), Some(new));
    assert_ne!(new, old);
    assert_eq!(reached(&core, &tab).await, (old, false));
}

/// #771: a process that has ended says so, on every connection made after it, and keeps its number.
#[tokio::test]
async fn a_process_that_ended_says_so_on_every_connection() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["echo"]), None).await.unwrap();
    let mut ws = connect(&core, &tab, 0).await;
    let (number, ended) = process_reached(&mut ws).await;
    assert!(!ended);
    ws.send(Message::Binary(b"\x10exit\r".to_vec().into())).await.unwrap();
    let rest = read_until(&mut ws, Duration::from_secs(10), |_| false).await;
    assert_eq!(rest.exit, Some(0));
    drop(ws);

    for _ in 0..2 {
        assert_eq!(reached(&core, &tab).await, (number, true));
    }
    assert_eq!(told_by_the_row(&core, &tab), Some(number));
}

/// #771: a core that starts again counts on. A tab comes back under its id, and its next process never has the number of one of the
/// core before, however many each of them started.
#[tokio::test]
async fn a_new_core_repeats_no_number_of_the_one_before() {
    let mut seen = std::collections::HashSet::new();
    for _ in 0..2 {
        let (core, _home) = core().await;
        for _ in 0..3 {
            let tab = create(&core, fake(&["echo"]), None).await.unwrap();
            let (number, _) = reached(&core, &tab).await;
            assert!(seen.insert(number), "{number} was given twice");
            // The window reads it as a JavaScript number, which is exact up to here.
            assert!((1..1 << 53).contains(&number), "{number}");
        }
        core.shutdown();
    }
}

/// The next binary frame of `ws` after PROCESS, which must be LIVE: returns its offset.
async fn expect_live_first(ws: &mut Ws) -> u64 {
    live_first(ws).await.0
}

/// The sizes at the end of a LIVE or SIZE frame, as (cols, rows): one or two.
fn sizes_in(f: &[u8]) -> Vec<(u16, u16)> {
    assert!(matches!(f.len(), 4 | 8), "{f:?}");
    f.chunks(4)
        .map(|s| (u16::from_be_bytes([s[0], s[1]]), u16::from_be_bytes([s[2], s[3]])))
        .collect()
}

/// `expect_live_first`, with the sizes the frame says came before live output.
async fn live_first(ws: &mut Ws) -> (u64, Vec<(u16, u16)>) {
    process_reached(ws).await;
    let f = next_frame(ws).await;
    assert_eq!(f[0], 0x04, "LIVE must come before any output, got opcode {}", f[0]);
    (u64::from_be_bytes(f[1..9].try_into().unwrap()), sizes_in(&f[9..]))
}

/// A terminal made anew while hidden has no size of its own and goes on at the program's, which may have changed after
/// the last output. The process has ended here, so nothing is printed for the new size.
#[tokio::test]
async fn live_says_the_size_that_no_output_was_written_for() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["print", "hello"]), None).await.unwrap();
    let session = core.state.session(&tab).unwrap();
    let give_up = Instant::now() + Duration::from_secs(10);
    while !matches!(session.pull(session.counters().0, 1), Pull::Exit(_)) {
        assert!(Instant::now() < give_up, "the print never exited");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // The second time it was shorter for a moment: every terminal made anew has to be that short too (#751).
    for (rows, told) in [(24, vec![(100, 30)]), (9, vec![(80, 9), (100, 30)])] {
        session.resize(80, rows).unwrap();
        session.resize(100, 30).unwrap();
        let mut ws = connect(&core, &tab, 0).await;
        let (live, sizes) = live_first(&mut ws).await;
        assert_eq!(sizes, told);
        let pieces = pieces_until(&mut ws, live).await;
        assert!(
            matches!(pieces.as_slice(), [Piece::Size(80, 24), Piece::Output(_)]),
            "{pieces:?}"
        );
    }
}

/// #751: the terminal was shorter for a moment, with no output between the two sizes, in the middle of its output.
#[tokio::test]
async fn a_replay_tells_that_the_terminal_was_shorter_for_a_moment() {
    let (core, _home) = core().await;
    let (tab, mut end) = session_with_one_line(&core).await;
    let session = core.state.session(&tab).unwrap();
    // The ConPTY that Windows brings prints its screen again a moment after a resize, unlike the one the app brings along, so
    // both sizes have to be there before that. They all but always are; when not, once it is quiet again.
    for tries in 1.. {
        session.resize(80, 9).unwrap();
        session.resize(80, 24).unwrap();
        if session.sizes_at(end).len() == 2 {
            break;
        }
        assert!(tries < 20, "something was printed between the two sizes each time");
        tokio::time::sleep(Duration::from_millis(500)).await;
        end = session.counters().0;
    }
    session.write_input(b"more\r".to_vec());
    let give_up = Instant::now() + Duration::from_secs(10);
    while !matches!(session.pull(end, 65536), Pull::Data { bytes, .. } if text(&bytes).contains("got:more")) {
        assert!(Instant::now() < give_up, "no answer to the line");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let mut ws = connect(&core, &tab, 0).await;
    let (live, sizes) = live_first(&mut ws).await;
    assert_eq!(sizes, [(80, 24)]);
    let pieces = pieces_until(&mut ws, live).await;
    let [
        Piece::Size(80, 24),
        Piece::Output(before),
        Piece::Shorter((80, 9), (80, 24)),
        Piece::Output(after),
    ] = pieces.as_slice()
    else {
        panic!("{pieces:?}")
    };
    assert!(before.contains("got:ping") && after.contains("got:more"), "{pieces:?}");
    // A terminal whose connection was lost right there has not heard of them yet.
    let mut ws = connect(&core, &tab, end).await;
    let live = expect_live_first(&mut ws).await;
    let pieces = pieces_until(&mut ws, live).await;
    assert!(
        matches!(pieces.as_slice(), [Piece::Shorter((80, 9), (80, 24)), Piece::Output(_)]),
        "{pieces:?}"
    );
}

/// Starts an echo session, lets it print one line, and waits until its output stops growing.
/// Returns the tab and the final length of its output.
async fn session_with_one_line(core: &RunningCore) -> (String, u64) {
    let tab = create(core, fake(&["echo"]), None).await.unwrap();
    let mut ws = connect(core, &tab, 0).await;
    let mut input = vec![0x10];
    input.extend_from_slice(b"ping\r");
    ws.send(Message::Binary(input.into())).await.unwrap();
    let first = read_until(&mut ws, Duration::from_secs(10), |b| text(b).contains("got:ping")).await;
    assert!(text(&first.bytes).contains("got:ping"));
    drop(ws);
    let session = core.state.session(&tab).unwrap();
    let mut stable = (session.counters().0, Instant::now());
    while stable.1.elapsed() < Duration::from_millis(300) {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let end = session.counters().0;
        if end != stable.0 {
            stable = (end, Instant::now());
        }
    }
    (tab, stable.0)
}

#[tokio::test]
async fn resume_sends_live_before_the_replay() {
    let (core, _home) = core().await;
    let (tab, end) = session_with_one_line(&core).await;
    let mut ws = connect(&core, &tab, 0).await;
    let live = expect_live_first(&mut ws).await;
    assert_eq!(live, end, "live starts where the output ended at attach");
    // The replay covers exactly 0..live.
    let got = read_until(&mut ws, Duration::from_secs(10), |b| b.len() as u64 >= live).await;
    assert_eq!(got.resets, 0);
    assert_eq!(got.bytes.len() as u64, live);
    assert_eq!(got.end, live);
    assert!(text(&got.bytes).contains("got:ping"));
    assert!(got.live.is_empty(), "one Resume gets one LIVE");
}

#[tokio::test]
async fn a_reconnect_gets_its_own_live() {
    let (core, _home) = core().await;
    let (tab, end) = session_with_one_line(&core).await;
    let mut ws = connect(&core, &tab, 0).await;
    assert_eq!(expect_live_first(&mut ws).await, end);
    drop(ws);
    let mut ws = connect(&core, &tab, end).await;
    assert_eq!(expect_live_first(&mut ws).await, end);
}

/// A frame of the replay: the size the output after it was written for, with a shorter one to take first or without, or
/// that output.
#[derive(Debug, PartialEq)]
enum Piece {
    Size(u16, u16),
    Shorter((u16, u16), (u16, u16)),
    Output(String),
}

/// Everything up to offset `until`, acked, with the output of one size put together.
async fn pieces_until(ws: &mut Ws, until: u64) -> Vec<Piece> {
    let mut pieces = vec![];
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut end = 0;
    while end < until {
        assert!(
            Instant::now() < deadline,
            "output stopped at {end} of {until}: {pieces:?}"
        );
        let f = match tokio::time::timeout(Duration::from_millis(200), ws.next()).await {
            Err(_) => continue,
            Ok(Some(Ok(Message::Binary(f)))) => f,
            other => panic!("socket ended at {end} of {until}: {other:?}"),
        };
        match f[0] {
            0x01 => {
                end = u64::from_be_bytes(f[1..9].try_into().unwrap()) + (f.len() - 9) as u64;
                match pieces.last_mut() {
                    Some(Piece::Output(all)) => all.push_str(&text(&f[9..])),
                    _ => pieces.push(Piece::Output(text(&f[9..]))),
                }
                let mut ack = vec![0x12];
                ack.extend_from_slice(&end.to_be_bytes());
                ws.send(Message::Binary(ack.into())).await.unwrap();
            }
            0x05 => pieces.push(match sizes_in(&f[1..])[..] {
                [(cols, rows)] => Piece::Size(cols, rows),
                [first, last] => Piece::Shorter(first, last),
                _ => unreachable!(),
            }),
            other => panic!("opcode {other} in a replay"),
        }
    }
    pieces
}

/// A pty that prints what the test sends and tells it what is written, over a process that only sleeps.
struct OwnPty {
    print: Sender<Vec<u8>>,
    written: Receiver<Vec<u8>>,
    process: std::process::Child,
}

struct Prints(Receiver<Vec<u8>>);

impl Read for Prints {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        // Nothing more comes once the test is over.
        let bytes = self.0.recv().unwrap_or_default();
        buf[..bytes.len()].copy_from_slice(&bytes);
        Ok(bytes.len())
    }
}

struct Hears(Sender<Vec<u8>>);

impl Write for Hears {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let _ = self.0.send(bytes.to_vec());
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct NoControl;

impl PtyControl for NoControl {
    fn resize(&self, _: u16, _: u16) -> anyhow::Result<()> {
        Ok(())
    }
    fn close(&self) {}
}

impl OwnPty {
    /// Gives `core` the tab `tab` over it.
    fn open(core: &RunningCore, tab: &str) -> (OwnPty, Arc<Session>) {
        Self::open_with(core, tab, None)
    }

    fn open_with(core: &RunningCore, tab: &str, on_mark: Option<MarkCallback>) -> (OwnPty, Arc<Session>) {
        let (print, prints) = channel();
        let (hears, written) = channel();
        let argv = fake(&["sleep"]);
        let process = std::process::Command::new(&argv[0]).args(&argv[1..]).spawn().unwrap();
        let parts = PtyParts {
            reader: Box::new(Prints(prints)),
            writer: Box::new(Hears(hears)),
            control: Box::new(NoControl),
            wait: Box::new(|| {
                loop {
                    std::thread::park();
                }
            }),
            pid: Some(process.id()),
            elevated: false,
        };
        let spec = SpawnSpec {
            argv,
            cwd: None,
            env: vec![],
            env_remove: vec![],
            env_strip: None,
            cols: 80,
            rows: 24,
            on_exit: None,
            on_mark,
            classify: None,
            initial_command: None,
            nonce: None,
            wslenv: vec![],
        };
        let session = Session::over_for_tests(tab.into(), spec, parts).unwrap();
        core.state.insert_session(session.clone());
        let pty = OwnPty {
            print,
            written,
            process,
        };
        (pty, session)
    }

    /// What is written next, or None when nothing comes.
    fn next(&self) -> Option<String> {
        let bytes = self.written.recv_timeout(Duration::from_secs(1)).ok()?;
        Some(String::from_utf8(bytes).unwrap())
    }
}

impl Drop for OwnPty {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// #750: the tab is paused after ConPTY has asked the window where the cursor is. ConPTY isn't paused and still waits for the answer,
/// and one the window can't give would be typed into whatever runs when its socket goes.
#[tokio::test(flavor = "multi_thread")]
async fn a_paused_terminal_gets_the_windows_answer_and_none_of_its_keys() {
    let (core, _home) = core().await;
    let (pty, session) = OwnPty::open(&core, "t-own");
    // The first question of a terminal is always the core's.
    pty.print.send(b"\x1b[6n".to_vec()).unwrap();
    assert_eq!(pty.next().as_deref(), Some("\x1b[1;1R"));
    let mut ws = connect(&core, "t-own", 0).await;
    expect_live_first(&mut ws).await;
    pty.print.send(b"PS>\x1b[6n".to_vec()).unwrap();
    let got = read_until(&mut ws, Duration::from_secs(10), |b| b.ends_with(b"\x1b[6n")).await;
    assert_eq!(text(&got.bytes), "PS>\x1b[6n");
    session.freeze().unwrap();
    let input = |bytes: &str| Message::Binary([b"\x10", bytes.as_bytes()].concat().into());
    ws.send(input("x")).await.unwrap();
    ws.send(input("\x1b[1;4R")).await.unwrap();
    assert_eq!(pty.next().as_deref(), Some("\x1b[1;4R"));
    session.thaw();
    ws.send(input("y")).await.unwrap();
    assert_eq!(pty.next().as_deref(), Some("y"));
    drop(ws);
    session.attach();
    assert_eq!(pty.next(), None, "an answer to nothing");
}

/// #748: what one terminal's marks run into in the registry is over once it is caught. The registry's lock is every terminal's: a key
/// in another one goes through it before it is written, and so does a new tab.
#[tokio::test(flavor = "multi_thread")]
async fn a_fault_under_the_registrys_lock_in_one_terminal_stops_no_other() {
    let (core, _home) = core().await;
    let state = core.state.clone();
    let relaunch = |name: &str| Relaunch {
        elevated: false,
        profile_id: "custom".into(),
        agent: None,
        cwd: "C:/work".into(),
        mode: None,
        name: name.into(),
        preset: None,
    };
    core.state.registry().reserve("t-other", relaunch("other"));
    let faulty = relaunch("one");
    let on_mark: MarkCallback = Box::new(move |_| {
        // What `adopt` is handed runs under the registry's lock.
        let fault = || panic!("a fault of this test's own");
        state
            .registry()
            .adopt("t-one", faulty.clone(), "C:/work".into(), 1, fault);
    });
    let (one, faults) = OwnPty::open_with(&core, "t-one", Some(on_mark));
    let (other, _session) = OwnPty::open(&core, "t-other");
    let mut ws = connect(&core, "t-other", 0).await;
    expect_live_first(&mut ws).await;

    one.print.send(b"\x1b]133;A\x07one".to_vec()).unwrap();
    one.print.send(b" goes on".to_vec()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while faults.peek(1) != ["one goes on"] {
        assert!(Instant::now() < deadline, "the first terminal stopped");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    ws.send(Message::Binary(b"\x10\r".to_vec().into())).await.unwrap();
    assert_eq!(other.next().as_deref(), Some("\r"));
    let new = create(&core, fake(&["echo"]), None).await.unwrap();
    let rows = core.state.registry().snapshot().sessions;
    assert_eq!(
        rows.iter().map(|row| &*row.tab_id).collect::<Vec<_>>(),
        ["t-other", &*new]
    );
}

/// Sizes the terminal over the socket and types `line` into it, as the window does, and waits for the answer.
async fn resize_and_type(ws: &mut Ws, size: Option<(u16, u16)>, line: &str) {
    if let Some((cols, rows)) = size {
        let mut resize = vec![0x11];
        resize.extend_from_slice(format!(r#"{{"cols":{cols},"rows":{rows}}}"#).as_bytes());
        ws.send(Message::Binary(resize.into())).await.unwrap();
    }
    let mut input = vec![0x10];
    input.extend_from_slice(format!("{line}\r").as_bytes());
    ws.send(Message::Binary(input.into())).await.unwrap();
    let want = format!("got:{line}");
    let got = read_until(ws, Duration::from_secs(10), |b| text(b).contains(&want)).await;
    assert!(text(&got.bytes).contains(&want), "{}", text(&got.bytes));
    assert!(got.sizes.is_empty(), "a size was told in live output");
}

/// #748: a size no terminal gets leaves the socket and the terminal as they were. The window says a size once for each it takes, so
/// nothing asks again.
#[tokio::test]
async fn a_size_that_is_refused_leaves_the_terminal_as_it_was() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["echo"]), None).await.unwrap();
    let session = core.state.session(&tab).unwrap();
    let mut ws = connect(&core, &tab, 0).await;
    expect_live_first(&mut ws).await;
    resize_and_type(&mut ws, Some((100, 30)), "taken").await;
    resize_and_type(&mut ws, Some((2001, 30)), "refused").await;
    let size = session.sizes_at(session.counters().0);
    assert_eq!(size.last().map(|size| (size.cols, size.rows)), Some((100, 30)));
}

/// #745: a terminal made anew hears each size right before the output that was written for it.
#[tokio::test]
async fn a_replay_tells_each_size_before_its_output() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["echo"]), None).await.unwrap();
    // Offset 0 is all live here, so nothing is told: ConPTY's first bytes may be older than the socket.
    let session = core.state.session(&tab).unwrap();
    let mut ws = connect(&core, &tab, 0).await;
    expect_live_first(&mut ws).await;
    let first = read_until(&mut ws, Duration::from_millis(500), |_| false).await;
    assert!(first.sizes.iter().all(|&s| s == (80, 24)), "{:?}", first.sizes);
    resize_and_type(&mut ws, None, "panel").await;
    resize_and_type(&mut ws, Some((100, 30)), "taller").await;
    // Twice the same size is one.
    resize_and_type(&mut ws, Some((100, 30)), "same").await;
    resize_and_type(&mut ws, Some((183, 49)), "tab").await;
    drop(ws);
    tokio::time::sleep(Duration::from_millis(300)).await;

    let mut ws = connect(&core, &tab, 0).await;
    let live = expect_live_first(&mut ws).await;
    let pieces = pieces_until(&mut ws, live).await;
    let [
        Piece::Size(80, 24),
        Piece::Output(panel),
        Piece::Size(100, 30),
        Piece::Output(taller),
        Piece::Size(183, 49),
        Piece::Output(tab_text),
    ] = pieces.as_slice()
    else {
        panic!("{pieces:?}")
    };
    assert!(panel.contains("got:panel") && !panel.contains("got:taller"));
    assert!(taller.contains("got:taller") && taller.contains("got:same") && !taller.contains("got:tab"));
    assert!(tab_text.contains("got:tab"));
    let Pull::Data { bytes, .. } = session.pull(0, usize::try_from(live).unwrap()) else {
        panic!("the ring is empty")
    };
    assert_eq!(
        format!("{panel}{taller}{tab_text}"),
        text(&bytes),
        "the bytes are the ring's"
    );
    // What comes next is live.
    resize_and_type(&mut ws, Some((90, 20)), "after").await;
}

#[tokio::test]
async fn a_reconnect_in_the_middle_hears_the_size_there_and_one_at_the_end_hears_none() {
    let (core, _home) = core().await;
    let (tab, end) = session_with_one_line(&core).await;
    let mut ws = connect(&core, &tab, end - 5).await;
    assert_eq!(expect_live_first(&mut ws).await, end);
    let pieces = pieces_until(&mut ws, end).await;
    let [Piece::Size(80, 24), Piece::Output(rest)] = pieces.as_slice() else {
        panic!("{pieces:?}")
    };
    assert_eq!(rest.len(), 5);
    drop(ws);
    let mut ws = connect(&core, &tab, end).await;
    assert_eq!(expect_live_first(&mut ws).await, end);
    resize_and_type(&mut ws, None, "more").await;
}

/// Reads Output frames as (offset, length), acking each, until the output reaches `until`. Other frames are skipped.
async fn output_frames_until(ws: &mut Ws, until: u64) -> Vec<(u64, usize)> {
    let mut frames = vec![];
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut end = 0;
    while end < until {
        assert!(Instant::now() < deadline, "output stopped at {end} of {until}");
        let f = match tokio::time::timeout(Duration::from_millis(200), ws.next()).await {
            Err(_) => continue,
            Ok(Some(Ok(Message::Binary(f)))) => f,
            other => panic!("socket ended at {end} of {until}: {other:?}"),
        };
        if f[0] != 0x01 {
            continue;
        }
        let seq = u64::from_be_bytes(f[1..9].try_into().unwrap());
        frames.push((seq, f.len() - 9));
        end = seq + (f.len() - 9) as u64;
        let mut ack = vec![0x12];
        ack.extend_from_slice(&end.to_be_bytes());
        ws.send(Message::Binary(ack.into())).await.unwrap();
    }
    frames
}

/// No replayed Output frame may cross the live offset. The cap is only visible when the session holds output
/// from after attach, so the test asks for the replay a second time, on the same socket (which keeps its LIVE
/// offset), once the child has printed more.
#[tokio::test]
async fn no_replayed_frame_straddles_the_live_offset() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["echo"]), None).await.unwrap();
    let mut ws = connect(&core, &tab, 0).await;
    expect_live_first(&mut ws).await;

    // Print well over two flushes (FLUSH_BYTES = 64 KiB), then wait for the last line.
    let line = "x".repeat(200);
    for _ in 0..400 {
        let mut input = vec![0x10];
        input.extend_from_slice(format!("{line}\r").as_bytes());
        ws.send(Message::Binary(input.into())).await.unwrap();
    }
    let mut input = vec![0x10];
    input.extend_from_slice(b"done\r");
    ws.send(Message::Binary(input.into())).await.unwrap();
    let printed = read_until(&mut ws, Duration::from_secs(20), |b| text(b).contains("got:done")).await;
    assert!(text(&printed.bytes).contains("got:done"));
    drop(ws);
    let session = core.state.session(&tab).unwrap();
    let mut stable = (session.counters().0, Instant::now());
    while stable.1.elapsed() < Duration::from_millis(300) {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let end = session.counters().0;
        if end != stable.0 {
            stable = (end, Instant::now());
        }
    }

    // Attach again: the output so far is the replay, and `live` is where it ends.
    let mut ws = connect(&core, &tab, 0).await;
    let live = expect_live_first(&mut ws).await;
    assert_eq!(live, stable.0);
    assert!(
        live > 2 * 64 * 1024 + 1000,
        "the replay must span several flushes, got {live} bytes"
    );
    assert_ne!(
        live % (64 * 1024),
        0,
        "a live offset on a flush boundary cannot show a straddle"
    );
    // Output from after attach: a line the replay does not hold yet.
    let mut input = vec![0x10];
    input.extend_from_slice(b"after\r");
    ws.send(Message::Binary(input.into())).await.unwrap();
    let seen = read_until(&mut ws, Duration::from_secs(10), |b| text(b).contains("got:after")).await;
    assert!(text(&seen.bytes).contains("got:after"));
    assert!(seen.end > live);
    // The echo's last bytes can trail "got:after"; let the output settle so the replay's length is known.
    let mut stable = (session.counters().0, Instant::now());
    while stable.1.elapsed() < Duration::from_millis(300) {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let end = session.counters().0;
        if end != stable.0 {
            stable = (end, Instant::now());
        }
    }
    let total = stable.0;

    // The second Resume replays from 0 again, with the session now holding bytes past `live`.
    let mut resume = vec![0x13];
    resume.extend_from_slice(&0u64.to_be_bytes());
    ws.send(Message::Binary(resume.into())).await.unwrap();
    // Frames still in flight from before the Resume come first; the Resume's own LIVE precedes its replay.
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("no LIVE for the second Resume")
        {
            Some(Ok(Message::Binary(f))) if f[0] == 0x04 => {
                assert_eq!(u64::from_be_bytes(f[1..9].try_into().unwrap()), live);
                break;
            }
            Some(Ok(_)) => continue,
            other => panic!("socket ended before the second LIVE: {other:?}"),
        }
    }
    let frames = output_frames_until(&mut ws, total).await;
    for &(seq, len) in &frames {
        let end = seq + len as u64;
        assert!(
            end <= live || seq >= live,
            "frame {seq}..{end} straddles live at {live}"
        );
    }
    assert!(
        frames.iter().any(|&(seq, len)| seq + len as u64 == live),
        "no frame ends at live ({live})"
    );
    assert!(
        frames.iter().any(|&(seq, _)| seq >= live),
        "no output continues past live"
    );
}

#[tokio::test]
async fn evicted_cursor_gets_a_reset() {
    let (core, _home) = core().await;
    // 9 MiB with nobody attached overflows the 8 MiB ring.
    let tab = create(&core, fake(&["flood", "9437184"]), None).await.unwrap();
    let session = core.state.session(&tab).unwrap();
    let overflow = Instant::now() + Duration::from_secs(20);
    while session.counters().0 < 9_437_184 {
        assert!(Instant::now() < overflow, "flood never overflowed the ring");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    session.resize(100, 30).unwrap();
    let mut ws = connect(&core, &tab, 0).await;
    let got = read_until(&mut ws, Duration::from_secs(20), |_| false).await;
    assert!(got.resets >= 1);
    // The screen is drawn for the size the terminal has by now (#745).
    assert!(
        got.reset_sizes.iter().all(|&s| s == Some((100, 30))),
        "{:?}",
        got.reset_sizes
    );
    assert_eq!(got.exit, Some(0));
}

/// Reads OUTPUT frames, acking each, until `needle` shows up. Returns when the first frame at or
/// past `baseline` arrived; leftover frames from before it are read but not timed.
async fn first_frame_of_reply(ws: &mut Ws, needle: &str, baseline: u64) -> Instant {
    let mut first: Option<Instant> = None;
    let mut bytes = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !text(&bytes).contains(needle) {
        assert!(Instant::now() < deadline, "no {needle:?} in {:?}", text(&bytes));
        let f = match tokio::time::timeout(Duration::from_millis(200), ws.next()).await {
            Err(_) => continue,
            Ok(Some(Ok(Message::Binary(f)))) => f,
            Ok(Some(Ok(_))) => continue,
            _ => panic!("socket closed while waiting for {needle:?}"),
        };
        if f[0] != 0x01 {
            continue;
        }
        let seq = u64::from_be_bytes(f[1..9].try_into().unwrap());
        if seq >= baseline {
            first.get_or_insert_with(Instant::now);
        }
        bytes.extend_from_slice(&f[9..]);
        let end = seq + (f.len() - 9) as u64;
        let mut ack = vec![0x12];
        ack.extend_from_slice(&end.to_be_bytes());
        ws.send(Message::Binary(ack.into())).await.unwrap();
    }
    first.unwrap()
}

/// Smoke test: output after an idle gap is sent at once, not held for the 8 ms coalescing window.
/// Measured inside the core: from the moment the bytes land in the session buffer to the moment
/// the first frame reaches the socket. The old code held every such frame for at least 8 ms
/// (about 15 ms on Windows, whose timer ticks at 15.6 ms), so no sample could dip under that.
/// Asserting on the minimum of several rounds keeps a busy CI runner from failing the test; the
/// regression guard proper is the `hold_until` unit test in `server/pty_ws.rs`.
#[tokio::test]
async fn idle_echo_is_not_held_for_the_coalescing_window() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["echo"]), None).await.unwrap();
    let session = core.state.session(&tab).unwrap();
    let mut ws = connect(&core, &tab, 0).await;
    let mut held = Vec::new();
    let mut unusable = 0;
    for i in 0..10 {
        // Let the stream go idle, well past one coalescing window.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let baseline = session.counters().0;
        // Watch the session buffer on a plain thread so the pty arrival is timed independently
        // of the socket. It must not wait on `session.notified()`: that would steal the
        // handler's wake-up. It reports "ready" so the input is only sent once it is spinning.
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let watched = session.clone();
        let landed = tokio::task::spawn_blocking(move || {
            ready_tx.send(()).unwrap();
            let give_up = Instant::now() + Duration::from_secs(10);
            while watched.counters().0 <= baseline {
                assert!(Instant::now() < give_up, "pty produced nothing after input");
                std::thread::yield_now();
            }
            Instant::now()
        });
        ready_rx.await.unwrap();
        let mut input = vec![0x10];
        input.extend_from_slice(format!("p{i}\r").as_bytes());
        ws.send(Message::Binary(input.into())).await.unwrap();
        let sent = first_frame_of_reply(&mut ws, &format!("got:p{i}"), baseline).await;
        let landed = landed.await.unwrap();
        // If the socket beat the watcher, the watcher was descheduled: that sample says nothing.
        match sent.checked_duration_since(landed) {
            Some(d) => held.push(d),
            None => unusable += 1,
        }
    }
    println!("held in core (pty arrival -> first frame): {held:?}, {unusable} unusable");
    let best = held
        .iter()
        .min()
        .expect("every sample was unusable; the watcher thread never ran in time");
    // Half the coalescing window: the old code could not produce any sample under 8 ms.
    assert!(
        *best < Duration::from_millis(4),
        "idle output was held for the coalescing window: {held:?}"
    );
}

/// The server must finish the WebSocket close handshake, not drop the socket after its Close frame.
///
/// The real client acks every frame and can be up to MAX_UNACKED behind. When the server dropped
/// the socket right after EXIT and Close, those late acks hit a closed socket, and Linux answers
/// that with a TCP RST, which throws away everything the client had not read yet, EXIT included.
/// The S6 run in CI failed exactly this way. This client is deliberately slow: it lets the whole
/// burst, EXIT and Close pile up unread, then reads one frame at a time, acking and pausing after
/// each, so at least one ack is sent while frames are still unread.
#[tokio::test]
async fn slow_acking_client_still_gets_exit() {
    let (core, _home) = core().await;
    // Under MAX_UNACKED, so the server never waits for an ack; over FLUSH_BYTES, so the burst
    // takes several frames and the client acks while some are still unread.
    let tab = create(&core, fake(&["flood", "81920"]), None).await.unwrap();
    let session = core.state.session(&tab).unwrap();
    let mut ws = connect(&core, &tab, 0).await;

    // Read nothing until the server can send EXIT, then give it time to send EXIT and Close
    // (and, before the fix, to drop the socket).
    let give_up = Instant::now() + Duration::from_secs(10);
    while !matches!(session.pull(session.counters().0, 1), Pull::Exit(_)) {
        assert!(Instant::now() < give_up, "the flood never exited");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;

    let mut frames = 0;
    let mut exit = None;
    let deadline = Instant::now() + Duration::from_secs(10);
    while exit.is_none() {
        assert!(Instant::now() < deadline, "no EXIT after {frames} frames");
        let f = match ws.next().await {
            Some(Ok(Message::Binary(f))) => f,
            other => panic!("stream ended before EXIT, after {frames} frames: {other:?}"),
        };
        let end = match f[0] {
            0x01 => u64::from_be_bytes(f[1..9].try_into().unwrap()) + (f.len() - 9) as u64,
            0x02 => {
                exit = Some(i32::from_be_bytes(f[1..5].try_into().unwrap()));
                break;
            }
            _ => continue,
        };
        frames += 1;
        // Ack like the real client, then pause so the ack reaches the server before the next read.
        let mut ack = vec![0x12];
        ack.extend_from_slice(&end.to_be_bytes());
        ws.send(Message::Binary(ack.into()))
            .await
            .expect("ack after the server's Close frame");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(exit, Some(0));
    assert!(
        frames >= 2,
        "the burst must span several frames to exercise the race, got {frames}"
    );
}

#[tokio::test]
async fn no_resume_closes_socket() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["echo"]), None).await.unwrap();
    let mut req = format!("ws://127.0.0.1:{}/v1/pty/{tab}", core.endpoint.port)
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        format!("stackade.v1, token.{}", core.endpoint.token).parse().unwrap(),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(7), async {
        loop {
            match ws.next().await {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => break,
                Some(Ok(_)) => {}
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "socket stayed open without RESUME");
}

/// Tries a `/v1/pty/{tab}` upgrade with the given `Sec-WebSocket-Protocol` value and optional
/// Origin. Returns the HTTP status the server refused it with.
async fn refused_upgrade(core: &RunningCore, tab: &str, protocols: &str, origin: Option<&str>) -> u16 {
    let mut req = format!("ws://127.0.0.1:{}/v1/pty/{tab}", core.endpoint.port)
        .into_client_request()
        .unwrap();
    req.headers_mut()
        .insert("Sec-WebSocket-Protocol", protocols.parse().unwrap());
    if let Some(origin) = origin {
        req.headers_mut().insert("Origin", origin.parse().unwrap());
    }
    match tokio_tungstenite::connect_async(req).await {
        Err(tokio_tungstenite::tungstenite::Error::Http(res)) => res.status().as_u16(),
        Ok(_) => panic!("the upgrade was accepted"),
        Err(e) => panic!("unexpected error: {e}"),
    }
}

#[tokio::test]
async fn websocket_with_wrong_token_is_unauthorized() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["exit", "0"]), None).await.unwrap();
    assert_eq!(refused_upgrade(&core, &tab, "stackade.v1, token.nope", None).await, 401);
}

#[tokio::test]
async fn websocket_without_token_is_unauthorized() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["exit", "0"]), None).await.unwrap();
    assert_eq!(refused_upgrade(&core, &tab, "stackade.v1", None).await, 401);
}

#[tokio::test]
async fn websocket_from_foreign_origin_is_forbidden() {
    let home = tempfile::tempdir().unwrap();
    let core = start(CoreConfig {
        home: home.path().to_path_buf(),
        allowed_origins: vec!["http://tauri.localhost".into()],
        programs_dir: None,
        notify: None,
        focus: None,
        notify_paused: Default::default(),
        window_hidden: Default::default(),
        in_front: None,
        import: None,
        default_folder: None,
        dev_build: false,
        dev_scratch_home: false,
    })
    .await
    .unwrap();
    let tab = create(&core, fake(&["exit", "0"]), None).await.unwrap();
    let protocols = format!("stackade.v1, token.{}", core.endpoint.token);
    assert_eq!(
        refused_upgrade(&core, &tab, &protocols, Some("https://evil.example")).await,
        403
    );
}

/// Opens `/v1/pty/{tab}` with the right token and returns the handshake outcome and how long it took.
async fn try_connect(core: &RunningCore, tab: &str) -> (Result<Ws, u16>, Duration) {
    let mut req = format!("ws://127.0.0.1:{}/v1/pty/{tab}", core.endpoint.port)
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        format!("stackade.v1, token.{}", core.endpoint.token).parse().unwrap(),
    );
    let started = Instant::now();
    let outcome = match tokio_tungstenite::connect_async(req).await {
        Ok((ws, _)) => Ok(ws),
        Err(tokio_tungstenite::tungstenite::Error::Http(res)) => Err(res.status().as_u16()),
        Err(e) => panic!("unexpected error: {e}"),
    };
    (outcome, started.elapsed())
}

#[tokio::test]
async fn a_socket_for_a_session_that_is_starting_waits_for_it() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["echo"]), None).await.unwrap();
    // Put the tab back into the state of a start in progress: claimed, and no session yet.
    let session = core.state.remove_session(&tab).expect("the session exists");
    let claim = core.state.claim_start(&tab).expect("nothing else is starting the tab");
    let state = core.state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        state.insert_session(session);
        drop(claim);
    });
    let (outcome, _) = try_connect(&core, &tab).await;
    assert!(outcome.is_ok(), "the socket was refused with {:?}", outcome.err());
}

#[tokio::test]
async fn a_socket_for_a_start_that_ends_without_a_session_gets_404_at_once() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["echo"]), None).await.unwrap();
    let _gone = core.state.remove_session(&tab).expect("the session exists");
    let claim = core.state.claim_start(&tab).expect("nothing else is starting the tab");
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        drop(claim);
    });
    let started = Instant::now();
    let (outcome, _) = try_connect(&core, &tab).await;
    let elapsed = started.elapsed();
    assert_eq!(outcome.err(), Some(404));
    assert!(
        elapsed >= Duration::from_millis(250),
        "answered before the claim ended: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_millis(400),
        "answered long after the claim ended: {elapsed:?}"
    );
}

#[tokio::test]
async fn a_socket_for_an_unknown_or_ended_tab_gets_404_at_once() {
    let (core, _home) = core().await;
    let (outcome, took) = try_connect(&core, "t-unknown").await;
    assert_eq!(outcome.err(), Some(404));
    assert!(took < Duration::from_millis(100), "took {took:?}");
    // A tab whose session is gone and that nobody is starting.
    let tab = create(&core, fake(&["echo"]), None).await.unwrap();
    let _gone = core.state.remove_session(&tab).expect("the session exists");
    let (outcome, took) = try_connect(&core, &tab).await;
    assert_eq!(outcome.err(), Some(404));
    assert!(took < Duration::from_millis(100), "took {took:?}");
}

/// S6 throughput. Run with: cargo test -p stackade-core --release --test pty_ws -- --ignored --nocapture
#[tokio::test]
#[ignore]
async fn s6_throughput_50mb() {
    let (core, _home) = core().await;
    let tab = create(&core, fake(&["flood", "52428800"]), None).await.unwrap();
    let started = Instant::now();
    let mut ws = connect(&core, &tab, 0).await;
    let got = read_until(&mut ws, Duration::from_secs(120), |_| false).await;
    let secs = started.elapsed().as_secs_f64();
    println!(
        "S6: {} bytes in {secs:.2}s = {:.1} MB/s, exit {:?}",
        got.bytes.len(),
        got.bytes.len() as f64 / secs / 1e6,
        got.exit
    );
    assert_eq!(got.exit, Some(0));
    assert!(got.bytes.len() >= 50 * 1024 * 1024 - 1024);
}
