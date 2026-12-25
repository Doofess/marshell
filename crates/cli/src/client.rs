//! The CLI's client of the running app's loopback API. It finds the app through `<home>/run/endpoint.json`, as the
//! hook bridge does, and sends the token as a bearer. The token is never printed: it is replaced in any error text.

use crate::open::Opened;
use marshell_protocol::api::{
    CreateSessionRequest, CreateSessionResponse, FillRequest, OpenRequest, SendCopy, SessionInfo, SessionsSnapshot,
};
use std::io;
use std::time::Duration;

/// The app is closed: there is no `endpoint.json`, or it names a process that is gone.
#[derive(Debug, PartialEq, Eq)]
pub struct NotRunning;

/// Printed when the app is closed.
pub const NOT_RUNNING: &str = "Marshell isn't running.";

/// Printed for a bare number where a terminal is wanted: terminals were numbered once, and have ids now.
pub const NUMBERS_GONE: &str = "Terminal numbers are gone. Use the ID from `marshell list`.";

/// Why the core did not fill a prompt line. Each one prints as one line.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The core's own line (a text refusal, a 404, a paused session, or a failure to reach it): printed as it is.
    Line(String),
    /// The terminal has ended: the line names it by id.
    Ended,
    /// The agent wasn't ready within the core's 30 s.
    NotReady,
    /// The agent is waiting for an answer (a permission or a question), which text would land in.
    Waiting,
}

impl Refusal {
    /// The line to print for the terminal with id `id`.
    pub fn message(&self, id: &str) -> String {
        match self {
            Refusal::Line(line) => line.clone(),
            Refusal::Ended => format!("Terminal {id} has ended, so it can't take text."),
            Refusal::NotReady => {
                format!("Terminal {id} wasn't ready within 30 s, so its prompt line wasn't filled.")
            }
            Refusal::Waiting => format!("Terminal {id} is waiting for an answer, so it can't take text."),
        }
    }
}

/// What the core did with text the person sent.
#[derive(Debug, PartialEq, Eq)]
pub enum Sent {
    /// It is on the terminal's prompt line.
    Typed,
    /// Nothing was typed: the harness in front may take typed text as an answer Marshell can't see (#464). The CLI
    /// copies the text, to paste into `paste_into`, the program's own name.
    Copy { paste_into: String },
}

pub struct Client {
    port: u16,
    token: String,
}

/// How long a request may take.
const TIMEOUT: Duration = Duration::from_secs(5);
/// The core waits up to 5 s for the app to answer an open request: this is longer than that.
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);
/// `send` with `wait` is held by the core for up to 30 s: it gets a little longer than that.
const WAIT_TIMEOUT: Duration = Duration::from_secs(35);
/// `create` may wait on a cold version check; giving up early would fail a session that still opens, and a retry would open another.
const CREATE_TIMEOUT: Duration = Duration::from_secs(30);

impl Client {
    pub fn connect(env: &dyn Fn(&str) -> Option<String>) -> Result<Client, NotRunning> {
        let (_, port, token) = marshell_hook::endpoint::discover(env).ok_or(NotRunning)?;
        Ok(Client { port, token })
    }

    /// `GET /v1/sessions`.
    pub fn sessions(&self) -> io::Result<SessionsSnapshot> {
        let (status, body) = self.request("/v1/sessions", None, TIMEOUT)?;
        if status != 200 {
            return Err(io::Error::other(format!("Marshell answered {status}: {}", body.trim())));
        }
        serde_json::from_str(&body).map_err(|e| io::Error::other(format!("Marshell's answer didn't parse: {e}")))
    }

    /// `POST /v1/sessions/{tab}/send`: the text the person sends, typed, or answered with where to paste it.
    pub fn send(&self, tab: &str, text: &str, wait: bool) -> Result<Sent, Refusal> {
        let body = serde_json::to_value(FillRequest {
            text: text.to_string(),
            wait,
        })
        .map_err(|e| Refusal::Line(e.to_string()))?;
        let timeout = if wait { WAIT_TIMEOUT } else { TIMEOUT };
        match self.request(&format!("/v1/sessions/{tab}/send"), Some(&body), timeout) {
            Ok((204, _)) => Ok(Sent::Typed),
            Ok((200, body)) => serde_json::from_str::<SendCopy>(&body)
                .map(|copy| Sent::Copy {
                    paste_into: copy.paste_into,
                })
                .map_err(|e| Refusal::Line(format!("Marshell's answer didn't parse: {e}"))),
            Ok((409, body)) => Err(refusal(&body)),
            Ok((_, body)) => Err(Refusal::Line(body.trim().to_string())),
            Err(e) => Err(Refusal::Line(e.to_string())),
        }
    }

    /// `GET /v1/health`: whether the app answers. A closed port and a wrong answer are both `false`.
    pub fn health(&self) -> bool {
        matches!(self.request("/v1/health", None, TIMEOUT), Ok((200, _)))
    }

    /// `POST /v1/sessions`. An `Err` is one line to print: the core's own, or why it could not be reached.
    pub fn create(&self, req: &CreateSessionRequest) -> Result<CreateSessionResponse, String> {
        let body = serde_json::to_value(req).map_err(|e| e.to_string())?;
        match self.request("/v1/sessions", Some(&body), CREATE_TIMEOUT) {
            Ok((200, body)) => serde_json::from_str(&body).map_err(|e| format!("Marshell's answer didn't parse: {e}")),
            Ok((_, body)) => Err(body.trim().to_string()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// `POST /v1/sessions/{tab}/focus`. An `Err` is one line to print.
    pub fn focus(&self, tab: &str) -> Result<(), String> {
        match self.request(
            &format!("/v1/sessions/{tab}/focus"),
            Some(&serde_json::json!({})),
            TIMEOUT,
        ) {
            Ok((204, _)) => Ok(()),
            Ok((_, body)) => Err(body.trim().to_string()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// `POST /v1/sessions/{tab}/open`: 204 opened, 202 the app hasn't answered yet, anything else is a line to print.
    pub fn open(&self, tab: &str, req: &OpenRequest) -> Opened {
        let body = match serde_json::to_value(req) {
            Ok(body) => body,
            Err(e) => return Opened::Refused(e.to_string()),
        };
        match self.request(&format!("/v1/sessions/{tab}/open"), Some(&body), OPEN_TIMEOUT) {
            Ok((204, _)) => Opened::Done,
            Ok((202, body)) => Opened::Late(body.trim().to_string()),
            Ok((_, body)) => Opened::Refused(body.trim().to_string()),
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => Opened::Refused(NOT_RUNNING.to_string()),
            Err(e) => Opened::Refused(e.to_string()),
        }
    }

    /// A GET without a body, a POST with one.
    fn request(&self, path: &str, body: Option<&serde_json::Value>, timeout: Duration) -> io::Result<(u16, String)> {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .http_status_as_error(false)
            // Loopback only: no proxy from the environment, and never follow a redirect with a token.
            .proxy(None)
            .max_redirects(0)
            .build();
        let agent = ureq::Agent::new_with_config(config);
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let auth = format!("Bearer {}", self.token);
        let result = match body {
            Some(body) => agent
                .post(url)
                .header("Authorization", auth)
                .header("Content-Type", "application/json")
                .send(body.to_string().as_bytes()),
            None => agent.get(url).header("Authorization", auth).call(),
        };
        let mut resp = result.map_err(|e| self.failure(e))?;
        let status = resp.status().as_u16();
        let text = resp.body_mut().read_to_string().map_err(|e| self.failure(e))?;
        Ok((status, text))
    }

    /// An `io::Error` for a failed request, with the token replaced in its text.
    fn failure(&self, e: ureq::Error) -> io::Error {
        let kind = match &e {
            ureq::Error::Io(io) => io.kind(),
            _ => io::ErrorKind::Other,
        };
        io::Error::new(kind, e.to_string().replace(&self.token, "***"))
    }
}

/// Whether `arg` is a number as terminals were once named: ASCII digits, or `#` and ASCII digits. `send`, `focus` and
/// `open` answer it with `NUMBERS_GONE` before they connect, so a number never reaches another terminal.
pub fn number_form(arg: &str) -> bool {
    let digits = arg.strip_prefix('#').unwrap_or(arg);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// The open terminal `arg` names: the first open row whose id (its tab id) equals it, ignoring ASCII case. A closed
/// row never matches.
pub fn resolve<'a>(snapshot: &'a SessionsSnapshot, arg: &str) -> Option<&'a SessionInfo> {
    if arg.is_empty() {
        return None;
    }
    snapshot.sessions.iter().find(|s| s.tab_id.eq_ignore_ascii_case(arg))
}

/// The refusal for a 409 body `{"reason": ..}`.
fn refusal(body: &str) -> Refusal {
    let reason = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("reason")?.as_str().map(str::to_string));
    match reason.as_deref() {
        Some("ended") => Refusal::Ended,
        Some("not_ready") => Refusal::NotReady,
        Some("waiting") => Refusal::Waiting,
        Some(other) => Refusal::Line(other.to_string()),
        None => Refusal::Line(body.trim().to_string()),
    }
}

/// A live status whose agent has ended (its hooks reported SessionEnd).
#[cfg(test)]
pub fn ended_live() -> marshell_protocol::api::LiveStatus {
    serde_json::from_value(serde_json::json!({
        "state": "ended", "phrase": "Ended", "since_ms": 0, "recap": null, "model": null, "effort": null,
        "context_pct": null, "five_hour_pct": null, "five_hour_resets_at": null, "seven_day_pct": null,
        "subagents": 0, "subagents_finished": 0,
    }))
    .unwrap()
}

#[cfg(test)]
pub fn sample(name: &str, tab: &str, state: marshell_protocol::api::SessionState) -> SessionInfo {
    let mut row: SessionInfo = serde_json::from_value(serde_json::json!({
        "tab_id": tab, "name": name, "agent": "claude",
        "profile_id": "claude", "cwd": "C:\\work\\app", "project": "C:\\work", "subfolder": "app", "mode": "plan",
        "state": { "kind": "running" }, "command": { "kind": "unknown" },
    }))
    .unwrap();
    row.state = state;
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use marshell_protocol::api::SessionState;

    #[test]
    fn resolve_matches_open_ids() {
        let snapshot = SessionsSnapshot {
            sessions: vec![
                sample("api", "tab-a", SessionState::Running),
                sample("site", "tab-six", SessionState::Ended),
            ],
            closed: vec![sample("web", "tab-closed", SessionState::Ended)],
            shell_panel: None,
            conversations: vec![],
        };
        assert_eq!(resolve(&snapshot, "tab-a").unwrap().name, "api");
        assert_eq!(resolve(&snapshot, "TAB-A").unwrap().name, "api");
        assert_eq!(resolve(&snapshot, "tab-six").unwrap().name, "site");
        // A closed row does not match.
        assert!(resolve(&snapshot, "tab-closed").is_none());
        // No partial matches, no signs, no bare numbers.
        assert!(resolve(&snapshot, "tab").is_none());
        assert!(resolve(&snapshot, "+1").is_none());
        assert!(resolve(&snapshot, "t1").is_none());
        assert!(resolve(&snapshot, "1").is_none());
        assert!(resolve(&snapshot, "").is_none());
    }

    #[test]
    fn number_forms() {
        for arg in ["6", "#6", "12", "007", "#12"] {
            assert!(number_form(arg), "{arg}");
        }
        for arg in [
            "t6",
            "+1",
            "#",
            "",
            "6a",
            "#6a",
            "##6",
            "-1",
            " 6",
            "\u{0666}",
            "#\u{0666}",
        ] {
            assert!(!number_form(arg), "{arg:?}");
        }
    }

    #[test]
    fn a_refusal_prints_as_one_line() {
        assert_eq!(
            Refusal::Ended.message("t4"),
            "Terminal t4 has ended, so it can't take text."
        );
        assert_eq!(
            Refusal::NotReady.message("t4"),
            "Terminal t4 wasn't ready within 30 s, so its prompt line wasn't filled."
        );
        assert_eq!(
            Refusal::Waiting.message("t4"),
            "Terminal t4 is waiting for an answer, so it can't take text."
        );
        assert_eq!(Refusal::Line("x".into()).message("t4"), "x");
    }

    #[test]
    fn a_409_reason_becomes_a_refusal() {
        assert_eq!(refusal(r#"{"reason":"ended"}"#), Refusal::Ended);
        assert_eq!(refusal(r#"{"reason":"not_ready"}"#), Refusal::NotReady);
        assert_eq!(refusal(r#"{"reason":"waiting"}"#), Refusal::Waiting);
        assert_eq!(
            refusal(r#"{"reason":"It is paused."}"#),
            Refusal::Line("It is paused.".into())
        );
    }
}
