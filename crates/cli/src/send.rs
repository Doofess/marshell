//! `marshell send <terminal> <text>`: puts text on a terminal's prompt line. Marshell never presses Enter, so the
//! person does that themselves.
//!
//! Where a digit typed there could answer a prompt Marshell can't see (Grok Build or Cursor CLI on Windows, #464), the
//! core types nothing and the text goes to the clipboard instead.
//!
//! Exit codes: 0 filled or copied, 1 refused, failed or the app is closed.

use crate::client::{Client, NOT_RUNNING, NUMBERS_GONE, Refusal, Sent, number_form, resolve};
use marshell_protocol::api::SessionInfo;
use std::io::{self, Write};

/// What a run that sent `text` to terminal `id` prints for the core's answer, and its exit code: 0 when the text is on
/// the prompt line or, where the core answers Copy (#464), on the clipboard, through `copy`; 1 for a refusal, or a
/// clipboard that can't be written. Shared by `send` and `new --prompt`.
pub fn report(
    id: &str,
    text: &str,
    sent: Result<Sent, Refusal>,
    copy: &dyn Fn(&str) -> Result<(), String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    match sent {
        Ok(Sent::Typed) => {
            let _ = writeln!(out, "Filled terminal {id}'s prompt line.");
            0
        }
        Ok(Sent::Copy { paste_into }) => match copy(text) {
            Ok(()) => {
                let _ = writeln!(
                    out,
                    "Copied the text instead of typing it: {paste_into} on Windows can take typed text as the answer \
                     to a prompt Marshell can't see. Paste it into terminal {id} with Ctrl+Shift+V. It replaced what \
                     was on the clipboard."
                );
                0
            }
            Err(why) => {
                let _ = writeln!(
                    err,
                    "Marshell doesn't type into {paste_into} on Windows, and nothing was copied: {why}"
                );
                1
            }
        },
        Err(refusal) => {
            let _ = writeln!(err, "{}", refusal.message(id));
            1
        }
    }
}

/// The refusal for a row that can't take text: its process or its agent has ended.
fn ended_message(row: &SessionInfo) -> Option<String> {
    (!row.running()).then(|| format!("Terminal {} has ended, so it can't take text.", row.tab_id))
}

pub fn run(
    env: &dyn Fn(&str) -> Option<String>,
    terminal: &str,
    text: &str,
    copy: &dyn Fn(&str) -> Result<(), String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    // A number is answered before the app is asked, so the pointer comes with the app closed too.
    if number_form(terminal) {
        let _ = writeln!(err, "{NUMBERS_GONE}");
        return 1;
    }
    let Ok(client) = Client::connect(env) else {
        let _ = writeln!(err, "{NOT_RUNNING}");
        return 1;
    };
    let snapshot = match client.sessions() {
        Ok(snapshot) => snapshot,
        Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
            let _ = writeln!(err, "{NOT_RUNNING}");
            return 1;
        }
        Err(e) => {
            let _ = writeln!(err, "{e}");
            return 1;
        }
    };
    let Some(row) = resolve(&snapshot, terminal) else {
        let _ = writeln!(err, "No terminal {terminal}.");
        return 1;
    };
    let id = row.tab_id.as_str();
    // An ended or exited row, or one whose agent has ended, is refused here, so nothing is written to a dead pty.
    if let Some(ended) = ended_message(row) {
        let _ = writeln!(err, "{ended}");
        return 1;
    }
    // `send` fills the line at once: only `new --prompt` waits for the agent.
    report(id, text, client.send(&row.tab_id, text, false), copy, out, err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{ended_live, sample};
    use marshell_protocol::api::SessionState;

    #[test]
    fn an_ended_exited_or_agent_ended_row_is_refused() {
        let message = "Terminal t has ended, so it can't take text.";
        assert_eq!(
            ended_message(&sample("docs", "t", SessionState::Ended)).as_deref(),
            Some(message)
        );
        assert_eq!(
            ended_message(&sample("docs", "t", SessionState::Exited { code: 0 })).as_deref(),
            Some(message)
        );
        let mut agent_ended = sample("docs", "t", SessionState::Running);
        assert_eq!(ended_message(&agent_ended), None);
        agent_ended.live = Some(ended_live());
        assert_eq!(ended_message(&agent_ended).as_deref(), Some(message));
    }

    /// What a run prints for an answer of the core, with the clipboard a fake that remembers what it was given.
    fn reported(sent: Result<Sent, Refusal>, copy: &dyn Fn(&str) -> Result<(), String>) -> (i32, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = report("t3", "fix 1", sent, copy, &mut out, &mut err);
        (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
    }

    /// #464: where the core answers Copy (Grok Build or Cursor CLI on Windows), the text goes to the clipboard and the
    /// run says where to paste it. Nothing failed, so it exits 0.
    #[test]
    fn a_copy_answer_copies_the_text_and_says_where_to_paste_it() {
        let copied = std::cell::RefCell::new(Vec::<String>::new());
        let copy = |text: &str| {
            copied.borrow_mut().push(text.to_string());
            Ok(())
        };
        let sent = Ok(Sent::Copy {
            paste_into: "Grok Build".into(),
        });
        assert_eq!(
            reported(sent, &copy),
            (
                0,
                "Copied the text instead of typing it: Grok Build on Windows can take typed text as the answer to a \
                 prompt Marshell can't see. Paste it into terminal t3 with Ctrl+Shift+V. It replaced what was on the \
                 clipboard.\n"
                    .into(),
                String::new()
            )
        );
        assert_eq!(*copied.borrow(), ["fix 1"]);

        // A clipboard that can't be written: nothing was typed or copied, which is a failure, and the run says so.
        let refused = |_: &str| Err("another program is holding the clipboard.".to_string());
        let sent = Ok(Sent::Copy {
            paste_into: "Grok Build".into(),
        });
        assert_eq!(
            reported(sent, &refused),
            (
                1,
                String::new(),
                "Marshell doesn't type into Grok Build on Windows, and nothing was copied: another program is holding \
                 the clipboard.\n"
                    .into()
            )
        );
    }

    #[test]
    fn a_typed_answer_and_a_refusal_print_as_before() {
        let never = |_: &str| -> Result<(), String> { panic!("nothing is copied") };
        assert_eq!(
            reported(Ok(Sent::Typed), &never),
            (0, "Filled terminal t3's prompt line.\n".into(), String::new())
        );
        assert_eq!(
            reported(Err(Refusal::Waiting), &never),
            (
                1,
                String::new(),
                "Terminal t3 is waiting for an answer, so it can't take text.\n".into()
            )
        );
    }

    #[test]
    fn a_bare_number_is_pointed_at_ids_before_the_app_is_asked() {
        // No home with an endpoint: connecting would print "Marshell isn't running." instead.
        let env = |_: &str| None;
        for arg in ["3", "#3"] {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let never = |_: &str| -> Result<(), String> { panic!("nothing is copied") };
            assert_eq!(run(&env, arg, "hi", &never, &mut out, &mut err), 1);
            assert_eq!(out, b"");
            assert_eq!(String::from_utf8(err).unwrap(), format!("{NUMBERS_GONE}\n"));
        }
    }
}
