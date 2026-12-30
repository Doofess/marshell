use super::AppState;
use super::frames::{
    ClientFrame, decode_client, encode_exit, encode_live, encode_output, encode_process, encode_reset, encode_size,
};
use crate::pty::{FLUSH_BYTES, Pull, Session};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use stackade_protocol::api::Resize;
use stackade_protocol::brand;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

const FLUSH_INTERVAL: Duration = Duration::from_millis(8);
/// Slow safety re-pull: covers a Notify permit eaten by a stale connection and the exit fallback.
const SAFETY_TICK: Duration = Duration::from_millis(250);
const RESUME_TIMEOUT: Duration = Duration::from_secs(5);
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
/// How long we wait for the client's Close frame after sending ours.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_MESSAGE: usize = 1 << 20;
/// How long a socket waits for a session whose start is in progress, and how often it looks.
const START_WAIT: Duration = Duration::from_secs(120);
const START_POLL: Duration = Duration::from_millis(25);

/// Detaches the session when dropped, so a panic or abort also detaches.
struct AttachGuard {
    session: Arc<Session>,
    generation: u64,
}

impl Drop for AttachGuard {
    fn drop(&mut self) {
        self.session.detach(self.generation);
    }
}

/// The tab's session. While a start holds a claim on the tab and no session exists yet (an elevated start
/// waiting for UAC, a Reopen, Restart or Resume), waits for it: the UI would otherwise get 404s and retry,
/// and each failed handshake is a console error. None when the claim ends without a session, or at the deadline.
async fn session_or_wait(st: &AppState, tab: &str) -> Option<Arc<Session>> {
    let deadline = Instant::now() + START_WAIT;
    loop {
        if let Some(session) = st.session(tab) {
            return Some(session);
        }
        if !st.is_starting(tab) {
            // The claim may have ended just after the session entered the map.
            return st.session(tab);
        }
        if Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(START_POLL).await;
    }
}

pub async fn handler(State(st): State<AppState>, Path(tab): Path<String>, ws: WebSocketUpgrade) -> Response {
    let Some(session) = session_or_wait(&st, &tab).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // Echo our subprotocol, or browsers drop the connection.
    ws.max_message_size(MAX_MESSAGE)
        .protocols([brand::WS_SUBPROTOCOL])
        .on_upgrade(move |socket| run(socket, session, st, tab))
}

/// The flush rule. None: send what is pending now. Some(t): hold it until t.
///
/// Leading-edge flush: after an idle gap (no frame within FLUSH_INTERVAL) output goes out at once.
/// Only a sustained stream is coalesced, until FLUSH_INTERVAL after the previous frame or until
/// FLUSH_BYTES are pending, whichever comes first. With nothing pending we never hold, so the
/// caller still pulls and EXIT is noticed.
fn hold_until(avail: u64, last_sent: Option<Instant>, now: Instant) -> Option<Instant> {
    if avail == 0 || avail >= FLUSH_BYTES as u64 {
        return None;
    }
    last_sent.map(|t| t + FLUSH_INTERVAL).filter(|d| *d > now)
}

/// How many bytes one frame may carry. A replay (below `live_from`) ends exactly at `live_from`,
/// so the terminal can tell the replay from live output by the frame boundary.
fn pull_limit(cursor: u64, live_from: u64, flush: usize) -> usize {
    if cursor < live_from {
        flush.min(usize::try_from(live_from - cursor).unwrap_or(usize::MAX))
    } else {
        flush
    }
}

/// Sends one frame. False when that failed or timed out: the peer is gone or stuck.
async fn send(tx: &mut SplitSink<WebSocket, Message>, frame: Vec<u8>) -> bool {
    let sent = tokio::time::timeout(SEND_TIMEOUT, tx.send(Message::Binary(frame.into()))).await;
    matches!(sent, Ok(Ok(())))
}

async fn run(socket: WebSocket, session: Arc<Session>, st: AppState, tab: String) {
    let (mut tx, mut rx) = socket.split();
    // Set when the first RESUME arrives; nothing is attached before that.
    let mut guard: Option<AttachGuard> = None;
    let mut cursor: Option<u64> = None;
    // Where live output starts, from `attach()`. The replay below it is pulled up to this offset
    // and no further, so no frame straddles it.
    let mut live_from: u64 = 0;
    // The last size told since the Resume, so the terminal hears one only where it changes.
    let mut told: Option<Resize> = None;
    // When pending output must be flushed at the latest; derived from `hold_until`.
    let mut deadline: Option<Instant> = None;
    // When the last OUTPUT or RESET frame went out (a RESET is a paint too); decides whether
    // new output is coalesced or sent at once.
    let mut last_sent: Option<Instant> = None;
    let resume_by = Instant::now() + RESUME_TIMEOUT;
    // Set when we end the connection ourselves (EXIT sent, or no RESUME in time): then we owe the
    // client a close handshake. When the client ends it, or the socket is broken, we just leave.
    let mut closing = false;

    loop {
        let mut check = false;
        tokio::select! {
            msg = rx.next() => match msg {
                Some(Ok(Message::Binary(frame))) => match decode_client(&frame) {
                    // An administrator session takes input and resizes only from StackADE's own window, through
                    // the in-process door; the socket carries its output and acks. There is no error frame.
                    Some(ClientFrame::Input(_) | ClientFrame::Resize(_)) if session.is_elevated() => {
                        tracing::warn!(tab = %tab, "dropped a socket frame for an administrator session");
                    }
                    Some(ClientFrame::Input(bytes)) => {
                        let from = guard.as_ref().map_or(0, |guard| guard.generation);
                        // A paused session takes no keys; the pane shows why.
                        if session.takes_input(from, &bytes) {
                            st.typed_in_terminal(&tab, &bytes);
                            session.write_input_from(from, bytes);
                        }
                    }
                    Some(ClientFrame::Resize(r)) => { let _ = session.resize(r.cols, r.rows); }
                    Some(ClientFrame::Ack(n)) => if let Some(guard) = &guard { session.ack_from(guard.generation, n) },
                    Some(ClientFrame::Resume(from)) => {
                        if guard.is_none() {
                            let (generation, live) = session.attach();
                            live_from = live;
                            guard = Some(AttachGuard { generation, session: session.clone() });
                        }
                        let from = from.min(session.counters().0);
                        session.resume(from);
                        // First of all which process this is (#771). The number is the attached session's own: one read
                        // by the tab's id can be the next start's by now.
                        if !send(&mut tx, encode_process(session.process(), session.has_exited())).await {
                            break;
                        }
                        // Tell the terminal where live output starts, before any output of this
                        // Resume. A later Resume on this socket reuses the offset: what the
                        // terminal got on this connection was never written before it attached.
                        if !send(&mut tx, encode_live(live_from, &session.sizes_at(live_from))).await {
                            break;
                        }
                        told = None;
                        cursor = Some(from);
                        check = true;
                    }
                    None => {}
                },
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            },
            _ = session.notified(), if cursor.is_some() => check = true,
            _ = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => check = true,
            _ = tokio::time::sleep(SAFETY_TICK), if cursor.is_some() => check = true,
            _ = tokio::time::sleep_until(resume_by), if cursor.is_none() => {
                closing = true;
                break;
            }
        }
        if !check {
            continue;
        }
        let Some(mut c) = cursor else { continue };

        let avail = session.available(c);
        // The deadline is always in the future when armed, and tokio never completes a timer
        // early, so this branch never spins.
        if let Some(d) = hold_until(avail, last_sent, Instant::now()) {
            deadline = Some(d);
            continue;
        }
        let mut done = false;
        loop {
            let (pull, sizes) = session.pull_sized(c, pull_limit(c, live_from, FLUSH_BYTES), c < live_from);
            // A terminal made anew draws what comes at the size it was written for (#745). It fits itself again after a
            // reset, so that always says its size.
            if matches!(pull, Pull::Reset { .. }) {
                told = None;
            }
            // Two are always told: the terminal came back to the size it had, but it was shorter for a moment (#751).
            if let Some(&size) = sizes.last().filter(|&&size| sizes.len() > 1 || told != Some(size)) {
                if !send(&mut tx, encode_size(&sizes)).await {
                    done = true;
                    break;
                }
                told = Some(size);
            }
            let (frame, exited) = match pull {
                Pull::Data { seq, bytes } => {
                    c = seq + bytes.len() as u64;
                    (encode_output(seq, &bytes), false)
                }
                Pull::Reset { seq, screen } => {
                    c = seq;
                    (encode_reset(seq, &screen), false)
                }
                Pull::Exit(code) => (encode_exit(code), true),
                Pull::Idle => break,
            };
            if !send(&mut tx, frame).await {
                done = true;
                break;
            }
            last_sent = Some(Instant::now());
            if exited {
                closing = true;
                done = true;
                break;
            }
        }
        cursor = Some(c);
        deadline = None;
        if done {
            break;
        }
    }
    if closing {
        close_handshake(&mut tx, &mut rx).await;
    }
}

/// The WebSocket close handshake, started by us: send Close, then read and discard whatever the
/// client still sends until its own Close frame (or the end of the stream) arrives.
///
/// Dropping the socket right after our Close frame is not enough. The client acks every frame and
/// can be up to MAX_UNACKED behind, so it may still be sending acks for frames it has not read
/// yet. Data arriving at a closed socket is answered with a TCP RST, which throws away everything
/// the client had not read, EXIT included. Bounded by CLOSE_TIMEOUT, so a client that never
/// answers cannot keep this task alive.
async fn close_handshake(tx: &mut SplitSink<WebSocket, Message>, rx: &mut SplitStream<WebSocket>) {
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, async {
        if tx.send(Message::Close(None)).await.is_err() {
            return;
        }
        while let Some(Ok(msg)) = rx.next().await {
            if matches!(msg, Message::Close(_)) {
                break;
            }
        }
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn idle_stream_sends_at_once() {
        let now = Instant::now();
        assert_eq!(hold_until(1, None, now), None);
        assert_eq!(hold_until(1, Some(now - 8 * MS), now), None);
        assert_eq!(hold_until(1, Some(now - 20 * MS), now), None);
    }

    #[test]
    fn sustained_stream_holds_until_one_interval_after_the_last_frame() {
        let now = Instant::now();
        assert_eq!(hold_until(1, Some(now - MS), now), Some(now + 7 * MS));
    }

    #[test]
    fn nothing_pending_never_holds_so_exit_is_noticed() {
        let now = Instant::now();
        assert_eq!(hold_until(0, Some(now - MS), now), None);
    }

    #[test]
    fn replay_is_capped_at_live() {
        assert_eq!(pull_limit(0, 10, 64), 10);
        assert_eq!(pull_limit(10, 10, 64), 64);
        assert_eq!(pull_limit(0, 1000, 64), 64);
        assert_eq!(pull_limit(11, 10, 64), 64);
    }

    #[test]
    fn a_full_frame_is_sent_at_once() {
        let now = Instant::now();
        assert_eq!(hold_until(FLUSH_BYTES as u64, Some(now - MS), now), None);
    }
}
