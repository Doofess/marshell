//! The words of a banner, ported from `src/features/notifications/banner.ts`. A command that a person
//! must look at is never in a banner: a risky request reads "Needs a careful look.", and a row phrase
//! names no command (#460).

use super::{Banner, BannerAction};
use crate::agents::claude::panel::PLAN_TO_START;
use stackade_protocol::api::SessionInfo;

/// The longest permission phrase a banner shows; longer, or with a line break, it is cut with "…".
const PHRASE_MAX: usize = 160;

/// A folder as the webview's `folderKey` (sidebar/labels.ts) keys it: either separator, no case, no trailing
/// separator, on every platform. "src\api" and "src/api/" are one folder.
fn folder_key(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// What the words need of a session, taken when the event happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Who {
    pub tab_id: String,
    pub name: String,
    /// The project folder's name; empty when the session has none.
    pub project: String,
    /// The terminal's folder below its project, when another terminal of the project has the same name in a
    /// different folder; empty otherwise (and at the project's own folder).
    pub folder: String,
    /// The harness whose status the row shows: the one running in the tab now, else the one it was launched as. None for
    /// a plain shell.
    pub harness: Option<String>,
}

impl Who {
    pub fn of(info: &SessionInfo) -> Who {
        let project = info
            .project
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("");
        Who {
            tab_id: info.tab_id.clone(),
            name: info.name.clone(),
            project: project.to_string(),
            folder: String::new(),
            harness: info.harness.clone().or_else(|| info.agent.clone()),
        }
    }

    /// Like `of`, with the folder added when another terminal in `all` has the same project and name but
    /// a different folder. Folders compare as the webview's `folderAmong` (sidebar/labels.ts) compares them, so a
    /// banner and the tray agree.
    pub fn among(info: &SessionInfo, all: &[SessionInfo]) -> Who {
        let mut who = Who::of(info);
        let twin = |o: &&SessionInfo| {
            o.tab_id != info.tab_id
                && o.name == info.name
                && folder_key(&o.project) == folder_key(&info.project)
                && folder_key(&o.subfolder) != folder_key(&info.subfolder)
        };
        if !who.project.is_empty() && all.iter().any(|o| twin(&o)) {
            who.folder = info.subfolder.clone();
        }
        who
    }

    /// "my-app · api-server", or the name alone with no project; "my-app · pwsh (src\api)" when the folder tells
    /// two terminals of one name apart.
    pub fn label(&self) -> String {
        if self.project.is_empty() {
            self.name.clone()
        } else if self.folder.is_empty() {
            format!("{} · {}", self.project, self.name)
        } else {
            format!("{} · {} ({})", self.project, self.name, self.folder)
        }
    }

    /// The banner's meta line: the terminal's label.
    pub fn meta(&self) -> String {
        self.label()
    }

    fn banner(&self, title: String, body: String, action: BannerAction) -> Banner {
        Banner {
            title,
            body,
            meta: self.meta(),
            action,
            tab_id: Some(self.tab_id.clone()),
        }
    }
}

/// The kinds of event that can fold into one banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    NeedsYou,
    Done,
    Error,
    Stopped,
}

/// A session that needs a permission or an answer. `phrase` is the row's line 2.
pub fn needs_you(who: &Who, phrase: &str, risky: bool) -> Banner {
    let title = format!("{} needs you", who.name);
    if risky {
        return who.banner(title, "Needs a careful look.".into(), BannerAction::Review);
    }
    let body = if phrase.is_empty() {
        "Needs you".to_string()
    } else {
        fit_phrase(phrase)
    };
    who.banner(title, body, BannerAction::Open)
}

/// `phrase` on one line of at most `PHRASE_MAX` characters: cut with "…" at its first line break, or where it runs
/// past the end (the owner's ruling on #460: a long server name is cut).
fn fit_phrase(phrase: &str) -> String {
    let line = phrase.split(['\r', '\n']).next().unwrap_or("");
    if line.len() == phrase.len() && line.chars().count() <= PHRASE_MAX {
        return line.to_string();
    }
    let kept: String = line.chars().take(PHRASE_MAX - 1).collect();
    format!("{kept}…")
}

/// A finished turn; `recap` is what the agent last said.
pub fn done(who: &Who, recap: Option<&str>) -> Banner {
    let line = recap
        .and_then(|r| r.lines().map(str::trim).find(|l| !l.is_empty()))
        .unwrap_or("Done");
    who.banner(format!("{} is done", who.name), line.to_string(), BannerAction::Open)
}

/// A session that stopped on an error; `phrase` is why, the row's line. A line StackADE wrote for the row's harness
/// reads in sentence case inside the sentence; the harness's own text stays as it is.
pub fn error(who: &Who, phrase: &str) -> Banner {
    let why = phrase.trim().trim_end_matches('.');
    let why = if why.is_empty() {
        "an error"
    } else {
        crate::agents::phrase_in_sentence(who.harness.as_deref(), why)
    };
    who.banner(
        format!("{} stopped", who.name),
        format!("Stopped: {why}."),
        BannerAction::Open,
    )
}

/// A recognised harness's process exited. StackADE reads no status of one, so the notice says only that it stopped,
/// and names the terminal by its label.
pub fn stopped(who: &Who) -> Banner {
    who.banner(
        format!("{} stopped", who.label()),
        "Stopped running.".into(),
        BannerAction::Open,
    )
}

/// What the reminder says each of the row's phrases waits for (#797). The shells' names are left out, as before: the
/// reminder says that a command waits.
const WAITS_FOR: [(&str, &str); 16] = [
    ("Wants to Run Bash", "to run a command"),
    ("Wants to Run PowerShell", "to run a command"),
    ("Wants to Run Command", "to run a command"),
    ("Wants to Run Subagent", "to run a subagent"),
    ("Wants to Edit File", "to edit a file"),
    ("Wants to Read File", "to read a file"),
    ("Wants to Search Files", "to search files"),
    ("Wants to Search the Web", "to search the web"),
    ("Wants to Fetch Web Page", "to fetch a web page"),
    ("Wants to Use a Tool", "to use a tool"),
    ("Needs Permission", "for permission"),
    ("Has a Plan to Approve", "for you to approve its plan"),
    (PLAN_TO_START, "for you to start its plan"),
    ("Asks to Trust This Folder", "for you to trust this folder"),
    ("Hooks Need Review", "for you to review its hooks"),
    ("Needs Sign-In", "for you to sign in"),
];

/// `phrase`, the row's of a wait, as the end of the reminder's sentence. A question, and any words that aren't StackADE's
/// own, wait for an answer.
fn waits_for(phrase: &str) -> String {
    if let Some((_, waits)) = WAITS_FOR.iter().find(|(words, _)| *words == phrase) {
        return waits.to_string();
    }
    // The MCP server's configured name, which is never recased.
    match phrase.strip_prefix("Wants to Use ") {
        Some(server) => format!("to use {}", fit_phrase(server)),
        None => "for an answer".to_string(),
    }
}

/// The one reminder for a wait that has gone on: the needs-you title, how long it has been, and what it waits for by
/// `phrase`, the row's words.
pub fn escalation(who: &Who, minutes: u64, phrase: &str, risky: bool) -> Banner {
    let what = waits_for(phrase);
    who.banner(
        format!("{} needs you", who.name),
        format!("{} has waited {minutes} min {what}", who.name),
        if risky {
            BannerAction::Review
        } else {
            BannerAction::Open
        },
    )
}

/// Several terminals in one banner. A click opens the window only; any risky request makes it Review.
pub fn batch(kind: Kind, items: &[(Who, bool)]) -> Banner {
    let k = items.len();
    let title = match kind {
        Kind::NeedsYou => format!("{k} terminals need you"),
        Kind::Done => format!("{k} terminals are done"),
        Kind::Error | Kind::Stopped => format!("{k} terminals stopped"),
    };
    let named: Vec<String> = items.iter().map(|(w, _)| w.label()).collect();
    let list = match named.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => named.join(""),
    };
    Banner {
        title,
        body: list,
        meta: format!("{k} terminals"),
        action: if items.iter().any(|(_, risky)| *risky) {
            BannerAction::Review
        } else {
            BannerAction::Open
        },
        tab_id: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notify::BannerAction;

    fn who(tab: &str, name: &str, project: &str) -> Who {
        Who {
            tab_id: tab.into(),
            name: name.into(),
            project: project.into(),
            folder: String::new(),
            harness: None,
        }
    }

    fn info(project: &str) -> SessionInfo {
        SessionInfo {
            tab_id: "t".into(),
            name: "n".into(),
            agent: None,
            harness: None,
            profile_id: "p".into(),
            cwd: String::new(),
            current_dir: None,
            ssh: None,
            project: project.into(),
            current_project: None,
            subfolder: String::new(),
            mode: None,
            state: stackade_protocol::api::SessionState::Running,
            command: stackade_protocol::api::CommandState::Unknown,
            paused: false,
            foreground: None,
            live: None,
            activity: None,
            status_note: None,
            muted: false,
            elevated: false,
            attention: None,
            stuck: None,
            preset: None,
            ports: Vec::new(),
            script: None,
            setup: None,
            references: None,
            turns: Default::default(),
            generation: None,
        }
    }

    fn row(tab: &str, name: &str, project: &str, subfolder: &str) -> SessionInfo {
        let mut i = info(project);
        i.tab_id = tab.into();
        i.name = name.into();
        i.subfolder = subfolder.into();
        i
    }

    #[test]
    fn a_repeated_name_adds_its_folder() {
        let all = [
            row("a", "pwsh", r"C:\w\billing", ""),
            row("b", "pwsh", r"C:\w\billing", r"src\api"),
        ];
        assert_eq!(Who::among(&all[1], &all).label(), r"billing · pwsh (src\api)");
        assert_eq!(Who::among(&all[0], &all).label(), "billing · pwsh");
    }

    #[test]
    fn twins_in_one_folder_read_the_same() {
        let all = [
            row("a", "pwsh", r"C:\w\billing", r"src\api"),
            row("b", "pwsh", r"C:\w\billing", r"src\api"),
        ];
        assert_eq!(Who::among(&all[0], &all).label(), "billing · pwsh");
        assert_eq!(Who::among(&all[1], &all).label(), "billing · pwsh");
    }

    #[test]
    fn folders_written_differently_are_one_folder_as_in_the_tray() {
        // A start folder gives "src\api", a reported one may give "src/api"; the webview's folderAmong treats them as one
        // (either separator, no case, no trailing separator), so a banner must too, on every platform.
        let all = [
            row("a", "pwsh", r"C:\w\billing", r"src\api"),
            row("b", "pwsh", r"C:\w\billing", "Src/API/"),
        ];
        assert_eq!(Who::among(&all[0], &all).label(), "billing · pwsh");
        assert_eq!(Who::among(&all[1], &all).label(), "billing · pwsh");
        // And a project written either way is one project, so its twins still tell apart.
        let all = [
            row("a", "pwsh", r"C:\w\billing", ""),
            row("b", "pwsh", "C:/w/billing/", r"src\api"),
        ];
        assert_eq!(Who::among(&all[1], &all).label(), r"billing · pwsh (src\api)");
    }

    #[test]
    fn a_name_repeated_in_another_project_adds_nothing() {
        let all = [
            row("a", "pwsh", r"C:\w\billing", r"src\api"),
            row("b", "pwsh", r"C:\w\site", ""),
        ];
        assert_eq!(Who::among(&all[0], &all).label(), "billing · pwsh");
    }

    #[test]
    fn the_project_folder_adds_nothing() {
        let all = [
            row("a", "pwsh", r"C:\w\billing", ""),
            row("b", "pwsh", r"C:\w\billing", r"src\api"),
            row("c", "web", r"C:\w\billing", ""),
        ];
        assert_eq!(Who::among(&all[0], &all).label(), "billing · pwsh");
        assert_eq!(Who::among(&all[2], &all).label(), "billing · web");
    }

    fn api() -> Who {
        who("t3", "api-server", "my-app")
    }

    #[test]
    fn a_permission_request_shows_the_row_phrase() {
        // A row phrase standing alone keeps its Title Case (the owner's ruling on #460).
        let b = needs_you(&api(), "Wants to Run Bash", false);
        assert_eq!(b.title, "api-server needs you");
        assert_eq!(b.body, "Wants to Run Bash");
        assert_eq!(b.meta, "my-app · api-server");
        assert_eq!(b.action, BannerAction::Open);
        assert_eq!(b.tab_id.as_deref(), Some("t3"));
    }

    #[test]
    fn a_question_says_so() {
        assert_eq!(needs_you(&api(), "Has a Question", false).body, "Has a Question");
    }

    #[test]
    fn a_risky_request_never_shows_its_command() {
        let b = needs_you(&api(), "Wants to Run Bash", true);
        assert_eq!(b.body, "Needs a careful look.");
        assert_eq!(b.action, BannerAction::Review);
        assert!(!format!("{} {} {}", b.title, b.body, b.meta).contains("Wants to"));
    }

    // The owner's ruling on #460: a server name too long for the banner is cut with "…", and the banner no longer says
    // a command doesn't fit. A configured MCP server's name is the one part of a phrase that can run long.
    #[test]
    fn a_permission_phrase_that_does_not_fit_is_cut() {
        let fits = format!("Wants to Use {}", "é".repeat(160 - "Wants to Use ".len()));
        assert_eq!(fits.chars().count(), 160);
        assert_eq!(needs_you(&api(), &fits, false).body, fits);
        let long = format!("{fits}x");
        let cut = format!("Wants to Use {}…", "é".repeat(159 - "Wants to Use ".len()));
        assert_eq!(cut.chars().count(), 160);
        assert_eq!(needs_you(&api(), &long, false).body, cut);
        // A name with a line break is cut at the break, so the banner stays one line.
        assert_eq!(
            needs_you(&api(), "Wants to Use my\nserver", false).body,
            "Wants to Use my…"
        );
        assert_eq!(
            needs_you(&api(), "Wants to Use my\r\nserver", false).body,
            "Wants to Use my…"
        );
        for b in [needs_you(&api(), &long, false), needs_you(&api(), "a\nb", false)] {
            assert!(!b.body.contains("does not fit"), "{}", b.body);
        }
    }

    #[test]
    fn done_shows_the_first_line_of_the_recap() {
        let b = done(&api(), Some("All tests pass.\nI also fixed the lint."));
        assert_eq!(b.title, "api-server is done");
        assert_eq!(b.body, "All tests pass.");
        assert_eq!(b.action, BannerAction::Open);
        assert_eq!(b.tab_id.as_deref(), Some("t3"));
    }

    #[test]
    fn done_without_a_recap_says_done() {
        assert_eq!(done(&api(), None).body, "Done");
        assert_eq!(done(&api(), Some("  \n ")).body, "Done");
    }

    /// `api()` running Claude Code, whose error lines are StackADE's own.
    fn claude_api() -> Who {
        Who {
            harness: Some("claude".into()),
            ..api()
        }
    }

    #[test]
    fn an_error_says_what_stopped_it() {
        let b = error(&claude_api(), "Rate Limit Reached");
        assert_eq!(b.title, "api-server stopped");
        assert_eq!(b.body, "Stopped: rate limit reached.");
        assert_eq!(error(&api(), "").body, "Stopped: an error.");
        assert_eq!(error(&api(), "out of credit.").body, "Stopped: out of credit.");
    }

    // The owner's ruling on #460: a row phrase inside a sentence takes sentence case, names keep their capitals, and
    // text the harness wrote itself is never recased.
    #[test]
    fn a_row_phrase_inside_the_sentence_is_in_sentence_case() {
        for (phrase, body) in [
            ("Sign-In Failed", "Stopped: sign-in failed."),
            ("Claude Is Overloaded", "Stopped: Claude is overloaded."),
            ("Organization Not Allowed", "Stopped: organization not allowed."),
            ("Account on Hold", "Stopped: account on hold."),
            ("Billing Problem", "Stopped: billing problem."),
            ("Invalid Request", "Stopped: invalid request."),
            ("Model Not Found", "Stopped: model not found."),
            ("Server Error", "Stopped: server error."),
            ("Reply Hit the Output Limit", "Stopped: reply hit the output limit."),
            ("Cloud Sign-In Failed", "Stopped: cloud sign-in failed."),
            ("API Error", "Stopped: API error."),
        ] {
            assert_eq!(error(&claude_api(), phrase).body, body, "{phrase}");
        }
        assert_eq!(
            error(&claude_api(), "API Error: Something New").body,
            "Stopped: API Error: Something New."
        );
        assert_eq!(error(&claude_api(), "Quota Exceeded").body, "Stopped: Quota Exceeded.");
    }

    // Review of #460: only the lines StackADE wrote for Claude Code's errors are recased. Antigravity's `error` is its own
    // text, even when it reads like one of them.
    #[test]
    fn only_a_claude_code_row_is_recased() {
        let tab = |harness: &str| {
            let mut i = info("C:/w/my-app");
            i.harness = Some(harness.into());
            Who::of(&i)
        };
        assert_eq!(
            error(&tab("antigravity"), "Server Error").body,
            "Stopped: Server Error."
        );
        assert_eq!(error(&tab("codex"), "Server Error").body, "Stopped: Server Error.");
        assert_eq!(error(&tab("claude"), "Server Error").body, "Stopped: server error.");
        // A tab launched as Claude Code with no harness reported yet is Claude Code's.
        let mut launched = info("C:/w/my-app");
        launched.agent = Some("claude".into());
        assert_eq!(
            error(&Who::of(&launched), "Server Error").body,
            "Stopped: server error."
        );
        // The harness running now wins over the one launched: Antigravity typed into a Claude Code tab's shell after
        // Claude Code returned there writes its own text.
        launched.harness = Some("antigravity".into());
        assert_eq!(
            error(&Who::of(&launched), "Server Error").body,
            "Stopped: Server Error."
        );
    }

    #[test]
    fn a_stopped_harness_is_named_by_its_terminal_label() {
        let b = stopped(&api());
        assert_eq!(b.title, "my-app · api-server stopped");
        assert_eq!(b.body, "Stopped running.");
        assert_eq!(b.meta, "my-app · api-server");
        assert_eq!(b.action, BannerAction::Open);
        assert_eq!(b.tab_id.as_deref(), Some("t3"));
        assert_eq!(stopped(&who("t", "grok", "")).title, "grok stopped");
    }

    #[test]
    fn the_meta_line_names_the_project_when_there_is_one() {
        assert_eq!(api().meta(), "my-app · api-server");
    }

    #[test]
    fn a_terminal_with_no_project_is_named_alone() {
        assert_eq!(who("t", "api-server", "").meta(), "api-server");
    }

    #[test]
    fn the_project_is_the_folders_name() {
        assert_eq!(Who::of(&info("C:\\work\\my-app")).project, "my-app");
        assert_eq!(Who::of(&info("/home/me/my-app/")).project, "my-app");
        assert_eq!(Who::of(&info("")).project, "");
    }

    #[test]
    fn a_batch_lists_every_terminal() {
        let items = [
            (who("a", "api-server", "a"), false),
            (who("b", "y", "b"), false),
            (who("c", "z", "c"), false),
        ];
        let b = batch(Kind::NeedsYou, &items);
        assert_eq!(b.title, "3 terminals need you");
        assert_eq!(b.body, "a · api-server, b · y and c · z");
        assert_eq!(b.meta, "3 terminals");
        assert_eq!(b.action, BannerAction::Open);
        assert_eq!(b.tab_id, None);
        let two = [
            (who("a", "api-server", "my-app"), false),
            (who("b", "web", "web"), false),
        ];
        let b = batch(Kind::NeedsYou, &two);
        assert_eq!(b.title, "2 terminals need you");
        assert_eq!(b.body, "my-app · api-server and web · web");
        assert_eq!(b.meta, "2 terminals");
        assert_eq!(batch(Kind::Done, &two).title, "2 terminals are done");
        assert_eq!(batch(Kind::Error, &two).title, "2 terminals stopped");
    }

    #[test]
    fn a_batch_of_three_reads_a_x_b_y_and_c_z() {
        let items = [
            (who("a", "x", "a"), false),
            (who("b", "y", "b"), false),
            (who("c", "z", "c"), false),
        ];
        assert_eq!(batch(Kind::Done, &items).body, "a · x, b · y and c · z");
    }

    #[test]
    fn a_batch_with_a_risky_request_says_review() {
        let items = [(who("a", "api", "x"), false), (who("b", "web", "x"), true)];
        assert_eq!(batch(Kind::NeedsYou, &items).action, BannerAction::Review);
    }

    #[test]
    fn an_escalation_says_how_long_it_has_waited() {
        let b = escalation(&api(), 1, "Wants to Run Bash", false);
        assert_eq!(b.title, "api-server needs you");
        assert_eq!(b.body, "api-server has waited 1 min to run a command");
        assert_eq!(b.action, BannerAction::Open);
        assert_eq!(
            escalation(&api(), 3, "Has a Question", false).body,
            "api-server has waited 3 min for an answer"
        );
        assert_eq!(
            escalation(&api(), 1, "Wants to Run Bash", true).action,
            BannerAction::Review
        );
    }

    /// #797: it names what is asked, by the row's words.
    #[test]
    fn an_escalation_names_what_is_asked() {
        for (phrase, asks) in [
            ("Wants to Run Bash", "to run a command"),
            ("Wants to Run PowerShell", "to run a command"),
            ("Wants to Run Command", "to run a command"),
            ("Wants to Run Subagent", "to run a subagent"),
            ("Wants to Edit File", "to edit a file"),
            ("Wants to Read File", "to read a file"),
            ("Wants to Search Files", "to search files"),
            ("Wants to Search the Web", "to search the web"),
            ("Wants to Fetch Web Page", "to fetch a web page"),
            ("Wants to Use a Tool", "to use a tool"),
            // A server's name stays as it is.
            ("Wants to Use claude.ai Google Drive", "to use claude.ai Google Drive"),
            ("Needs Permission", "for permission"),
            ("Has a Plan to Approve", "for you to approve its plan"),
            ("Has a Plan to Start", "for you to start its plan"),
            ("Has a Question", "for an answer"),
            ("Asks to Trust This Folder", "for you to trust this folder"),
            ("Hooks Need Review", "for you to review its hooks"),
            ("Needs Sign-In", "for you to sign in"),
            ("Waiting for You in the Terminal", "for an answer"),
            ("Build needs input", "for an answer"),
        ] {
            let body = escalation(&api(), 1, phrase, false).body;
            assert_eq!(body, format!("api-server has waited 1 min {asks}"), "{phrase}");
        }
        // Every permission the harnesses' own tools ask for is on the list.
        for tool in [
            "Bash",
            "PowerShell",
            "Edit",
            "Read",
            "Grep",
            "WebFetch",
            "WebSearch",
            "Task",
            "ExitPlanMode",
            "apply_patch",
            "Other",
        ] {
            use crate::agents::{claude, codex};
            let body = serde_json::json!({"hook_event_name": "PermissionRequest", "tool_name": tool});
            for asked in [
                claude::status::fold_event(None, &body, 1),
                codex::status::fold_event(None, &body, 1),
            ] {
                let phrase = asked.unwrap().phrase;
                assert!(WAITS_FOR.iter().any(|(words, _)| *words == phrase), "{phrase}");
            }
        }
        let long = format!("Wants to Use {}", "x".repeat(300));
        assert!(escalation(&api(), 1, &long, false).body.ends_with("x…"));
    }

    #[test]
    fn no_line_cheers() {
        let all = [
            needs_you(&api(), "Has a Question", false),
            done(&api(), None),
            error(&api(), "Rate Limit Reached"),
            stopped(&api()),
            escalation(&api(), 1, "Has a Plan to Approve", false),
        ];
        for b in all {
            let text = format!("{} {}", b.title, b.body).to_lowercase();
            assert!(!text.contains('!') && !text.contains("successfully") && !text.contains("oops"));
        }
    }
}
