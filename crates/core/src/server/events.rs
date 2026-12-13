//! `GET /v1/events`: pushes the session list and the held permission requests to the UI. Every
//! message is a text frame: `{"type":"sessions","data":SessionsSnapshot}` and
//! `{"type":"permissions","data":[PermissionView]}` (oldest request first) and
//! `{"type":"doctor","data":DoctorSummary}` and `{"type":"opens","data":[PaneOpen]}` (what `marshell open` asked
//! for and the app has not answered, oldest first). Each kind is sent once on connect (in that order), then once
//! per change. `{"type":"typed","data":TypedNotice}` goes once for each line Marshell types into a tab while the socket
//! is open ("Allow Marshell to Input", ADR 0007), and never on connect.
//! The UI sends nothing; whatever text it does send is ignored.

use super::AppState;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use futures_util::SinkExt;
use futures_util::StreamExt;
use marshell_protocol::api::{PaneOpen, SessionsSnapshot, TypedNotice};
use marshell_protocol::brand;
use marshell_protocol::doctor::DoctorSummary;
use marshell_protocol::hook::PermissionView;
use std::time::Duration;
use tokio::sync::watch;

const SEND_TIMEOUT: Duration = Duration::from_secs(10);

pub async fn handler(State(st): State<AppState>, ws: WebSocketUpgrade) -> Response {
    let rx = st.0.registry.subscribe();
    let holds = st.holds().subscribe();
    let doctor = st.doctor().summary.subscribe();
    let opens = st.opens().subscribe();
    let typed = st.typed_notices();
    // Echo our subprotocol, or browsers drop the connection.
    ws.protocols([brand::WS_SUBPROTOCOL])
        .on_upgrade(move |socket| run(socket, st, rx, (holds, doctor, opens), typed))
}

fn event(snapshot: &SessionsSnapshot) -> Message {
    let json = serde_json::json!({ "type": "sessions", "data": snapshot });
    Message::Text(json.to_string().into())
}

fn permissions_event(views: &[PermissionView]) -> Message {
    let json = serde_json::json!({ "type": "permissions", "data": views });
    Message::Text(json.to_string().into())
}

fn doctor_event(summary: &DoctorSummary) -> Message {
    let json = serde_json::json!({ "type": "doctor", "data": summary });
    Message::Text(json.to_string().into())
}

fn opens_event(waiting: &[PaneOpen]) -> Message {
    let json = serde_json::json!({ "type": "opens", "data": waiting });
    Message::Text(json.to_string().into())
}

/// A line Marshell typed into a tab ("Allow Marshell to Input", ADR 0007), for the tab's notice.
fn typed_event(notice: &TypedNotice) -> Message {
    let json = serde_json::json!({ "type": "typed", "data": notice });
    Message::Text(json.to_string().into())
}

/// What a change to the waiting tabs sends: the session list first when it changed too and hasn't gone out, so the window
/// knows every session a request names before it reads the request. `select!` takes either of two ready branches.
fn opens_frames(rx: &mut watch::Receiver<SessionsSnapshot>, waiting: &[PaneOpen]) -> Vec<Message> {
    let mut frames = Vec::with_capacity(2);
    if rx.has_changed().unwrap_or(false) {
        frames.push(event(&rx.borrow_and_update()));
    }
    frames.push(opens_event(waiting));
    frames
}

/// The watched values besides the session list: the held requests' counter, the Doctor's summary and the waiting opens.
type Watched = (
    watch::Receiver<u64>,
    watch::Receiver<DoctorSummary>,
    watch::Receiver<Vec<PaneOpen>>,
);

async fn run(
    socket: WebSocket,
    st: AppState,
    mut rx: watch::Receiver<SessionsSnapshot>,
    (mut holds, mut doctor, mut opens): Watched,
    mut typed: tokio::sync::broadcast::Receiver<TypedNotice>,
) {
    let (mut tx, mut incoming) = socket.split();
    // The first send covers the state at connect; `borrow_and_update` marks it as seen.
    let first = event(&rx.borrow_and_update());
    if !send(&mut tx, first).await {
        return;
    }
    // Mark the counter as seen before reading the list, so a change in between sends another frame.
    // The views are cloned under the holds lock, which is released before anything is sent.
    holds.borrow_and_update();
    if !send_permissions(&mut tx, &st, &mut rx).await {
        return;
    }
    let first = doctor_event(&doctor.borrow_and_update());
    if !send(&mut tx, first).await {
        return;
    }
    // A window that connects again (a reload) gets what waited while it was away.
    let first = opens_event(&opens.borrow_and_update());
    if !send(&mut tx, first).await {
        return;
    }
    loop {
        tokio::select! {
            changed = rx.changed() => {
                // Err: the registry is gone, so there is nothing more to push.
                if changed.is_err() {
                    break;
                }
                let msg = event(&rx.borrow_and_update());
                if !send(&mut tx, msg).await {
                    break;
                }
            }
            changed = holds.changed() => {
                if changed.is_err() {
                    break;
                }
                holds.borrow_and_update();
                if !send_permissions(&mut tx, &st, &mut rx).await {
                    break;
                }
            }
            changed = doctor.changed() => {
                if changed.is_err() {
                    break;
                }
                let msg = doctor_event(&doctor.borrow_and_update());
                if !send(&mut tx, msg).await {
                    break;
                }
            }
            changed = opens.changed() => {
                if changed.is_err() {
                    break;
                }
                let frames = opens_frames(&mut rx, &opens.borrow_and_update());
                let mut sent = true;
                for msg in frames {
                    sent = sent && send(&mut tx, msg).await;
                }
                if !sent {
                    break;
                }
            }
            notice = typed.recv() => match notice {
                Ok(notice) => {
                    if !send(&mut tx, typed_event(&notice)).await {
                        break;
                    }
                }
                // More lines than the channel holds came while this socket was slow: the log keeps each one.
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            },
            msg = incoming.next() => match msg {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            },
        }
    }
}

/// Read the views first, then send any waiting session update before them. A decision updates
/// the row before publishing the removal, even when select chooses the holds channel first.
async fn send_permissions(
    tx: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    st: &AppState,
    rx: &mut watch::Receiver<SessionsSnapshot>,
) -> bool {
    let msg = permissions_event(&st.permission_views());
    if rx.has_changed().unwrap_or(false) {
        let sessions = event(&rx.borrow_and_update());
        if !send(tx, sessions).await {
            return false;
        }
    }
    send(tx, msg).await
}

/// False when the peer is gone or stuck.
async fn send(tx: &mut futures_util::stream::SplitSink<WebSocket, Message>, msg: Message) -> bool {
    matches!(tokio::time::timeout(SEND_TIMEOUT, tx.send(msg)).await, Ok(Ok(())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(msg: &Message) -> String {
        let Message::Text(text) = msg else {
            panic!("not a text frame")
        };
        let json: serde_json::Value = serde_json::from_str(text.as_str()).unwrap();
        json["type"].as_str().unwrap().to_string()
    }

    #[test]
    fn a_typed_line_goes_out_as_a_typed_frame() {
        let notice = TypedNotice {
            tab_id: "t1".into(),
            feature: marshell_protocol::api::InputFeature::ResumeHarness,
            line: "claude --resume 0123".into(),
        };
        let Message::Text(text) = typed_event(&notice) else {
            panic!("not a text frame")
        };
        let json: serde_json::Value = serde_json::from_str(text.as_str()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "type": "typed",
                "data": { "tab_id": "t1", "feature": "resume_harness", "line": "claude --resume 0123" },
            })
        );
    }

    #[test]
    fn a_waiting_tab_goes_out_after_the_session_it_is_for() {
        let empty = SessionsSnapshot {
            sessions: Vec::new(),
            closed: Vec::new(),
            shell_panel: None,
        };
        let (tx, mut rx) = watch::channel(empty.clone());
        rx.borrow_and_update();
        let open = PaneOpen {
            id: 1,
            tab_id: "t9".into(),
            kind: "file".into(),
            target: r"C:\a.md".into(),
            by: "shell".into(),
            auto: false,
        };
        // The session list changed too (a session that has just started), and has not gone out yet.
        tx.send_replace(empty);
        let frames: Vec<_> = opens_frames(&mut rx, std::slice::from_ref(&open))
            .iter()
            .map(kind)
            .collect();
        assert_eq!(frames, ["sessions", "opens"]);
        // Nothing new in the list: the waiting tabs alone.
        let frames: Vec<_> = opens_frames(&mut rx, &[open]).iter().map(kind).collect();
        assert_eq!(frames, ["opens"]);
    }
}
