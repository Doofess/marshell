//! Whether background work brought the end of a turn of Antigravity (#813). Its `Stop` comes while a subagent or a command it
//! started still works, and says so (`status::still_works`). What that work then wakes starts like a person's message does,
//! with `invocationNum` 0, and every event has the words of the last message (`lastUserInput`): only other words than that
//! `Stop` had are a message sent since. One with the same words again is not told from a wake.

use crate::agents::antigravity::status::still_works;
use crate::agents::common::str_at;
use serde_json::Value;

/// What the last `Stop` of the conversation a tab follows left at work.
#[derive(Debug, Default)]
pub struct Turns {
    conversation: Option<String>,
    left: Option<Left>,
}

#[derive(Debug)]
struct Left {
    /// The last message, as `common::fingerprint` has it. None where the body had none.
    words: Option<u64>,
}

impl Turns {
    /// Folds in hook event `body`, whose message is `words`. True for a main `Stop` of a turn that background work brought.
    pub fn hear(&mut self, body: &Value, words: Option<u64>) -> bool {
        let conversation = str_at(body, "/conversationId");
        let root = str_at(body, "/rootConversationId").filter(|root| !root.is_empty());
        // A subagent's conversation has its own words, or none.
        if root.is_some() && root != conversation {
            return false;
        }
        if self.conversation.as_deref() != conversation {
            *self = Self {
                conversation: conversation.map(String::from),
                left: None,
            };
        }
        if words.is_some() {
            self.left.take_if(|left| left.words.is_some() && left.words != words);
        }
        if str_at(body, "/hook_event_name") != Some("Stop") {
            return false;
        }
        let woken = self.left.is_some();
        self.left = still_works(body).then_some(Left { words });
        woken
    }

    /// Whether what the last `Stop` left at work goes on, with no message since: the end that a report alone tells of is
    /// that work's.
    pub fn left_at_work(&self) -> bool {
        self.left.is_some()
    }
}
