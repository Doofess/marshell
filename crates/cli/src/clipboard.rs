//! Puts text on the clipboard, for `send` and `new --prompt` where the core answers Copy (#464). The person's own
//! process copies, not the app: no route behind the token writes the person's clipboard. Never called by a test: the
//! commands take it as an argument, and their tests pass a fake.

/// How many times an open that another program holds the clipboard against is tried, and how long apart.
#[cfg(windows)]
const TRIES: u32 = 10;
#[cfg(windows)]
const APART: std::time::Duration = std::time::Duration::from_millis(50);

/// The steps of a copy, apart from their order (`copy_with`), so a test checks the order with a fake and never touches
/// the person's clipboard.
#[cfg_attr(not(windows), allow(dead_code))]
trait Board {
    /// Memory that holds the text until the clipboard takes it.
    type Memory;
    /// Memory filled with `text`, or None when there is none to be had.
    fn alloc(&mut self, text: &[u16]) -> Option<Self::Memory>;
    /// Frees memory the clipboard didn't take.
    fn free(&mut self, memory: Self::Memory);
    /// Opens the clipboard for this thread: false when another program holds it.
    fn open(&mut self) -> bool;
    /// Empties the open clipboard, which makes this thread its owner.
    fn empty(&mut self) -> bool;
    /// Hands the memory to the open clipboard, which owns it from then on, or gives it back.
    fn set(&mut self, memory: Self::Memory) -> Result<(), Self::Memory>;
    /// Closes the clipboard this thread opened.
    fn close(&mut self);
}

/// Replaces what is on `board` with `text`, as NUL-ended UTF-16. The text is put in memory of its own before the
/// clipboard is opened and emptied, so running out of memory leaves the person's clipboard as it was. The `Err` is a
/// sentence to print; with it nothing was copied.
#[cfg_attr(not(windows), allow(dead_code))]
fn copy_with<B: Board>(board: &mut B, text: &str) -> Result<(), String> {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let memory = board
        .alloc(&wide)
        .ok_or_else(|| "there was no memory for the text.".to_string())?;
    if !board.open() {
        board.free(memory);
        return Err("another program is holding the clipboard.".into());
    }
    let copied = if board.empty() {
        board.set(memory).map_err(|memory| {
            board.free(memory);
            "the clipboard didn't take the text, and is left empty.".to_string()
        })
    } else {
        board.free(memory);
        Err("the clipboard couldn't be emptied.".into())
    };
    board.close();
    copied
}

/// The Windows clipboard.
#[cfg(windows)]
struct Win32;

#[cfg(windows)]
impl Board for Win32 {
    type Memory = windows_sys::Win32::Foundation::HGLOBAL;

    fn alloc(&mut self, text: &[u16]) -> Option<Self::Memory> {
        use windows_sys::Win32::Foundation::GlobalFree;
        use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
        // SAFETY: the memory is allocated for exactly `text`, and locked only while it is filled.
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of_val(text));
            if memory.is_null() {
                return None;
            }
            let target = GlobalLock(memory) as *mut u16;
            if target.is_null() {
                GlobalFree(memory);
                return None;
            }
            std::ptr::copy_nonoverlapping(text.as_ptr(), target, text.len());
            GlobalUnlock(memory);
            Some(memory)
        }
    }

    fn free(&mut self, memory: Self::Memory) {
        // SAFETY: `memory` came from `alloc` and the clipboard didn't take it, so it is still this process's.
        unsafe { windows_sys::Win32::Foundation::GlobalFree(memory) };
    }

    fn open(&mut self) -> bool {
        use windows_sys::Win32::System::DataExchange::OpenClipboard;
        for tries in 1..=TRIES {
            // SAFETY: a null owner window ties the open clipboard to this thread; `copy_with` closes it again.
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                return true;
            }
            if tries < TRIES {
                std::thread::sleep(APART);
            }
        }
        false
    }

    fn empty(&mut self) -> bool {
        // SAFETY: called only while this thread has the clipboard open.
        unsafe { windows_sys::Win32::System::DataExchange::EmptyClipboard() != 0 }
    }

    fn set(&mut self, memory: Self::Memory) -> Result<(), Self::Memory> {
        const CF_UNICODETEXT: u32 = 13;
        // SAFETY: called only while this thread has the clipboard open and owns it; the memory holds NUL-ended UTF-16.
        let taken = unsafe { windows_sys::Win32::System::DataExchange::SetClipboardData(CF_UNICODETEXT, memory) };
        if taken.is_null() { Err(memory) } else { Ok(()) }
    }

    fn close(&mut self) {
        // SAFETY: called only after this thread opened the clipboard.
        unsafe { windows_sys::Win32::System::DataExchange::CloseClipboard() };
    }
}

/// Replaces what is on the clipboard with `text`, as Unicode text. The `Err` is a sentence to print: nothing was copied.
#[cfg(windows)]
pub fn copy_text(text: &str) -> Result<(), String> {
    copy_with(&mut Win32, text)
}

/// Only Windows answers Copy (`sent_delivery` in the core), so elsewhere there is nothing to copy for.
#[cfg(not(windows))]
pub fn copy_text(_text: &str) -> Result<(), String> {
    Err("Marshell can't reach the clipboard here.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A clipboard that records each step, and fails at the one named.
    struct Fake {
        steps: Vec<&'static str>,
        fails: Option<&'static str>,
        text: Vec<u16>,
    }

    impl Fake {
        fn failing(fails: Option<&'static str>) -> Self {
            Fake {
                steps: Vec::new(),
                fails,
                text: Vec::new(),
            }
        }
        fn step(&mut self, name: &'static str) -> bool {
            self.steps.push(name);
            self.fails != Some(name)
        }
    }

    impl Board for Fake {
        type Memory = ();
        fn alloc(&mut self, text: &[u16]) -> Option<()> {
            self.text = text.to_vec();
            self.step("alloc").then_some(())
        }
        fn free(&mut self, (): ()) {
            self.steps.push("free");
        }
        fn open(&mut self) -> bool {
            self.step("open")
        }
        fn empty(&mut self) -> bool {
            self.step("empty")
        }
        fn set(&mut self, (): ()) -> Result<(), ()> {
            if self.step("set") { Ok(()) } else { Err(()) }
        }
        fn close(&mut self) {
            self.steps.push("close");
        }
    }

    fn copied(fails: Option<&'static str>) -> (Result<(), String>, Vec<&'static str>) {
        let mut board = Fake::failing(fails);
        let result = copy_with(&mut board, "fix 1");
        (result, board.steps)
    }

    /// The text is in memory of its own before the person's clipboard is emptied, so running out of memory leaves what
    /// was on it. The memory goes to the clipboard, which owns it from then on.
    #[test]
    fn the_text_is_ready_before_the_clipboard_is_emptied() {
        let mut board = Fake::failing(None);
        assert_eq!(copy_with(&mut board, "fix 1"), Ok(()));
        assert_eq!(board.steps, ["alloc", "open", "empty", "set", "close"]);
        let wide: Vec<u16> = "fix 1\0".encode_utf16().collect();
        assert_eq!(board.text, wide);
    }

    /// Every failure says nothing was copied, frees the memory the clipboard didn't take and closes what it opened.
    /// Only a failure after the clipboard was emptied leaves it empty, and says so.
    #[test]
    fn a_failure_frees_the_text_and_never_empties_the_clipboard_for_nothing() {
        assert_eq!(
            copied(Some("alloc")),
            (Err("there was no memory for the text.".into()), vec!["alloc"])
        );
        assert_eq!(
            copied(Some("open")),
            (
                Err("another program is holding the clipboard.".into()),
                vec!["alloc", "open", "free"]
            )
        );
        assert_eq!(
            copied(Some("empty")),
            (
                Err("the clipboard couldn't be emptied.".into()),
                vec!["alloc", "open", "empty", "free", "close"]
            )
        );
        assert_eq!(
            copied(Some("set")),
            (
                Err("the clipboard didn't take the text, and is left empty.".into()),
                vec!["alloc", "open", "empty", "set", "free", "close"]
            )
        );
    }
}
