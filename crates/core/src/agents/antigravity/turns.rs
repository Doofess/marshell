//! What a `Stop` of Antigravity ends (#813). It comes while a subagent or a command that the turn started still works, and
//! says so, but not which (`status::still_works`).
//!
//! - **A subagent** has hook events of its own, in a conversation below the tab's: the row waits for one that has started and
//!   not ended, and for a while after the last one's end, as for Claude Code (`Registry::settle_subagent_wait`). A command has
//!   none and may run for good (a dev server), so beside one alone the turn is Done.
//! - **The Done after such a `Stop`** is that of background work, unless the person has sent a message since its turn began.
//!   What the work wakes starts like a message does, with `invocationNum` 0 and the words of the last one
//!   (`lastUserInput`). So an Enter typed in the tab counts as a message, whatever it was for, and so do other words.
//! - **A message forgets the subagents,** since one may be gone with no `Stop`.
//! - **A subagent that was refused** sends nothing more, and its parent isn't woken (recorded 2027-01-02). So after an answer
//!   the row waits for a subagent only once that one has spoken again, and where none does the Done is the parent's.
//!
//! Whatever isn't known is the person's Done: one told too often is the smaller mistake.

use crate::agents::antigravity::status::still_works;
use crate::agents::common::{TurnEnd, str_at};
use serde_json::Value;

/// What the conversation a tab follows has at work.
#[derive(Debug, Default)]
pub struct Turns {
    conversation: Option<String>,
    /// The last message, as `common::fingerprint` has it. None where no body had one.
    words: Option<u64>,
    /// The last `Stop` left something at work, and no message came since its turn began.
    left: bool,
    /// Enter was typed since the turn's first hook, which comes after the one that sent its message.
    typed: bool,
    /// The subagents that have started and not ended, as far as is known since the last message: one that the person said no
    /// to may send no `Stop`.
    subagents: Vec<Subagent>,
    /// StackADE ended the wait for them itself, and nothing came since.
    given_up: bool,
}

#[derive(Debug)]
struct Subagent {
    conversation: String,
    /// It sent nothing since an answer, which may have been a no to it: then it never will.
    silent: bool,
}

impl Turns {
    /// Folds in hook event `body`, whose message is `words`. What it says is of a main `Stop`, and nothing for any other.
    pub fn hear(&mut self, body: &Value, words: Option<u64>) -> TurnEnd {
        let conversation = str_at(body, "/conversationId");
        let main = main_conversation(body);
        if self.conversation.as_deref() != main {
            *self = Self {
                conversation: main.map(String::from),
                ..Self::default()
            };
        }
        let event = str_at(body, "/hook_event_name");
        // A subagent's events have its own words, or none.
        if main != conversation {
            self.subagent_did(conversation, event);
            return TurnEnd::default();
        }
        if words.is_some() {
            if self.words.is_some() && self.words != words {
                self.over();
            }
            self.words = words;
        }
        if event == Some("PreInvocation") && body["invocationNum"] == 0 {
            self.typed = false;
        }
        if event != Some("Stop") {
            return TurnEnd::default();
        }
        self.given_up = false;
        let woken = self.left;
        self.left = still_works(body) && !std::mem::take(&mut self.typed);
        if !still_works(body) {
            self.subagents.clear();
        }
        TurnEnd {
            woken,
            subagents_work: !self.subagents.is_empty(),
        }
    }

    /// Its `PostInvocation` isn't read: it comes late (`registry::reported_end`), so maybe after its `Stop`.
    fn subagent_did(&mut self, id: Option<&str>, event: Option<&str>) {
        let Some(id) = id else {
            return;
        };
        match event {
            Some("SessionStart" | "PreInvocation" | "PreToolUse" | "PostToolUse") => {
                self.subagents.retain(|known| known.conversation != id);
                self.subagents.push(Subagent {
                    conversation: id.to_string(),
                    silent: false,
                });
            }
            Some("Stop") => self.subagents.retain(|known| known.conversation != id),
            _ => {}
        }
    }

    /// The person typed Enter in the tab. `asked`: while Antigravity asked something there, so it may be the answer, and the
    /// subagent that asked works on.
    pub fn enter_typed(&mut self, asked: bool) {
        self.left = false;
        self.typed = true;
        if !asked {
            self.subagents.clear();
        }
    }

    /// The person may have answered what Antigravity asked, with any key. Which subagent asked it nothing tells, and one that
    /// was refused is gone without a word, so each has to speak again to count as working.
    pub fn answered(&mut self) {
        for subagent in &mut self.subagents {
            subagent.silent = true;
        }
    }

    /// What the last `Stop` left is over, or the turn that it woke: by Antigravity's own report, or since the person sent a
    /// message. A subagent that works on all the same says so with its next event.
    pub fn over(&mut self) {
        self.left = false;
        self.given_up = false;
        self.subagents.clear();
    }

    /// StackADE ends the wait for the subagents itself. Whether one may have been refused: then the Done is their parent's.
    pub fn give_up(&mut self) -> bool {
        self.given_up = true;
        !self.subagents.is_empty()
    }

    /// Whether a subagent has spoken since StackADE gave them up, which is news once.
    pub fn works_after_all(&mut self) -> bool {
        self.given_up && !self.none_works() && std::mem::take(&mut self.given_up)
    }

    /// Whether a subagent has started and not ended, silent or not.
    pub fn has_subagents(&self) -> bool {
        !self.subagents.is_empty()
    }

    /// Whether no subagent is known to work: none is left, or none has spoken since an answer.
    pub fn none_works(&self) -> bool {
        self.subagents.iter().all(|subagent| subagent.silent)
    }

    /// Whether what the last `Stop` left at work goes on, with no message since: an end that no `Stop` tells of is that
    /// work's.
    pub fn left_at_work(&self) -> bool {
        self.left
    }
}

/// The conversation that `body` belongs to: a subagent's events name the one it is below as their root, and a version that
/// names none has no subagents to tell of.
pub fn main_conversation(body: &Value) -> Option<&str> {
    let root = str_at(body, "/rootConversationId").filter(|root| !root.is_empty());
    root.or_else(|| str_at(body, "/conversationId"))
}
