//! `marshell send <terminal> <text>`: puts text on a terminal's prompt line. Marshell never presses Enter, so the
//! person does that themselves.
//!
//! Where a digit typed there could answer a prompt Marshell can't see (Grok Build or Cursor CLI on Windows, #464), the
//! core types nothing and the text goes to the clipboard instead, but only when a person runs `send` at their own
//! console: run by an agent, it copies nothing and says to ask the person to paste it.
//!
//! Exit codes: 0 filled or copied, 1 refused, failed, not copied for an agent, or the app is closed.

use crate::client::{Client, NOT_RUNNING, NUMBERS_GONE, Refusal, Sent, number_form, resolve};
use marshell_protocol::api::SessionInfo;
use std::io::{self, Write};

/// Whether a person runs this at their own console, from the facts the CLI can check: its stdin and its stdout are
/// both a terminal (a console, or Git Bash's mintty). An agent's shell tool pipes them to read the output, so its run
/// is no person's. `GetConsoleWindow` can't tell: under ConPTY, as in a Marshell tab, it is never null.
pub fn run_by_a_person(stdin_is_tty: bool, stdout_is_tty: bool) -> bool {
    stdin_is_tty && stdout_is_tty
}

/// Whether the core's Copy answer names a program only an install folder tells apart (`agent`) that none placed: it
/// may be Grok Build's or Cursor CLI's, so Marshell can't tell whether typing into it is safe (#512).
fn unplaced(paste_into: &str) -> bool {
    marshell_core::agents::recognised::named_by_install(paste_into)
}

/// What a run that sent `text` to terminal `id` prints for the core's answer, and its exit code: 0 when the text is on
/// the prompt line or, where the core answers Copy (#464), on the clipboard, through `copy`; 1 for a refusal, or a
/// clipboard that can't be written. Only a run by a `person` at their own console copies: an agent's run copies
/// nothing and exits 1 (#464). Shared by `send` and `new --prompt`.
pub fn report(
    id: &str,
    text: &str,
    sent: Result<Sent, Refusal>,
    person: bool,
    copy: &dyn Fn(&str) -> Result<(), String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    match sent {
        Ok(Sent::Typed) => {
            let _ = writeln!(out, "Filled terminal {id}'s prompt line.");
            0
        }
        // Run by an agent, not a person at their own console: nothing is copied, so the person's clipboard is never
        // replaced behind their back (the owner's ruling of 2026-12-12 on #464).
        Ok(Sent::Copy { paste_into }) if !person => {
            let why = if unplaced(&paste_into) {
                format!("Marshell can't tell when it is safe to type into {paste_into}.")
            } else {
                format!("Marshell won't type into {paste_into} on Windows.")
            };
            let _ = writeln!(err, "{why} Ask the person to paste it.");
            1
        }
        Ok(Sent::Copy { paste_into }) => match copy(text) {
            Ok(()) => {
                let why = if unplaced(&paste_into) {
                    format!("Marshell can't tell when it is safe to type into {paste_into}.")
                } else {
                    format!("{paste_into} on Windows can take typed text as the answer to a prompt Marshell can't see.")
                };
                let _ = writeln!(
                    out,
                    "Copied the text instead of typing it: {why} Paste it into terminal {id} with Ctrl+Shift+V. It \
                     replaced what was on the clipboard."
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
    person: bool,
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
    report(id, text, client.send(&row.tab_id, text, false), person, copy, out, err)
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
        reported_for(sent, true, copy)
    }

    /// As `reported`, for a run by a person (`person`) or by an agent.
    fn reported_for(
        sent: Result<Sent, Refusal>,
        person: bool,
        copy: &dyn Fn(&str) -> Result<(), String>,
    ) -> (i32, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = report("t3", "fix 1", sent, person, copy, &mut out, &mut err);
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

    /// The owner's ruling of 2026-12-12 on #464: run by an agent (no console of a person's), a Copy answer copies
    /// nothing, so the person's clipboard is never replaced behind their back, and the run says to ask the person to
    /// paste it. Nothing reached the terminal, so it exits 1.
    #[test]
    fn a_copy_answer_run_by_an_agent_copies_nothing_and_says_to_ask_the_person() {
        let copied = std::cell::RefCell::new(Vec::<String>::new());
        let copy = |text: &str| {
            copied.borrow_mut().push(text.to_string());
            Ok(())
        };
        for paste_into in ["Grok Build", "Cursor CLI"] {
            let sent = Ok(Sent::Copy {
                paste_into: paste_into.into(),
            });
            assert_eq!(
                reported_for(sent, false, &copy),
                (
                    1,
                    String::new(),
                    format!("Marshell won't type into {paste_into} on Windows. Ask the person to paste it.\n")
                )
            );
        }
        assert!(copied.borrow().is_empty(), "{:?}", copied.borrow());
    }

    /// #512: an `agent` no install folder placed may be Grok Build's or Cursor CLI's, so the run says what Marshell
    /// can't tell, as the core's refusal does, rather than what `agent` does.
    #[test]
    fn an_unplaced_agent_is_named_as_one_marshell_cant_tell_is_safe() {
        let copied = std::cell::RefCell::new(Vec::<String>::new());
        let copy = |text: &str| {
            copied.borrow_mut().push(text.to_string());
            Ok(())
        };
        let agent = || {
            Ok(Sent::Copy {
                paste_into: "agent".into(),
            })
        };
        assert_eq!(
            reported_for(agent(), false, &copy),
            (
                1,
                String::new(),
                "Marshell can't tell when it is safe to type into agent. Ask the person to paste it.\n".into()
            )
        );
        assert!(copied.borrow().is_empty(), "{:?}", copied.borrow());
        assert_eq!(
            reported_for(agent(), true, &copy),
            (
                0,
                "Copied the text instead of typing it: Marshell can't tell when it is safe to type into agent. Paste \
                 it into terminal t3 with Ctrl+Shift+V. It replaced what was on the clipboard.\n"
                    .into(),
                String::new()
            )
        );
        assert_eq!(*copied.borrow(), ["fix 1"]);
    }

    /// A person's run has a terminal on both stdin and stdout; an agent's tool pipes either, or both.
    #[test]
    fn only_a_run_with_a_terminal_on_stdin_and_stdout_is_a_persons() {
        assert!(run_by_a_person(true, true));
        assert!(!run_by_a_person(true, false));
        assert!(!run_by_a_person(false, true));
        assert!(!run_by_a_person(false, false));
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
            assert_eq!(run(&env, arg, "hi", true, &never, &mut out, &mut err), 1);
            assert_eq!(out, b"");
            assert_eq!(String::from_utf8(err).unwrap(), format!("{NUMBERS_GONE}\n"));
        }
    }
}
