//! Puts text on the clipboard, for `send` and `new --prompt` where the core answers Copy (#464). The person's own
//! process copies, not the app: no route behind the token writes the person's clipboard. Never called by a test: the
//! commands take it as an argument, and their tests pass a fake.

/// How many times an open that another program holds the clipboard against is tried, and how long apart.
#[cfg(windows)]
const TRIES: u32 = 10;
#[cfg(windows)]
const APART: std::time::Duration = std::time::Duration::from_millis(50);

/// Replaces what is on the clipboard with `text`, as Unicode text. The `Err` is a sentence to print.
#[cfg(windows)]
pub fn copy_text(text: &str) -> Result<(), String> {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;

    /// The clipboard, open for this thread; dropping it closes it, on every path out.
    struct Open;
    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: only an open clipboard has a guard, and this thread opened it.
            unsafe { CloseClipboard() };
        }
    }

    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let mut tries = 0;
    let _open = loop {
        // SAFETY: a null owner window ties the open clipboard to this thread; the guard closes it again.
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            break Open;
        }
        tries += 1;
        if tries >= TRIES {
            return Err("another program is holding the clipboard.".into());
        }
        std::thread::sleep(APART);
    };
    // SAFETY: the clipboard is open (`_open`). The memory is allocated for exactly `wide`, locked only while it is
    // filled, and handed to the clipboard, which owns it from then on; only when that fails is it freed here.
    unsafe {
        if EmptyClipboard() == 0 {
            return Err("the clipboard couldn't be emptied.".into());
        }
        let bytes = wide.len() * std::mem::size_of::<u16>();
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if memory.is_null() {
            return Err("there was no memory for the text.".into());
        }
        let target = GlobalLock(memory) as *mut u16;
        if target.is_null() {
            GlobalFree(memory);
            return Err("there was no memory for the text.".into());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), target, wide.len());
        GlobalUnlock(memory);
        if SetClipboardData(CF_UNICODETEXT, memory).is_null() {
            GlobalFree(memory);
            return Err("the clipboard didn't take the text.".into());
        }
    }
    Ok(())
}

/// Only Windows answers Copy (`sent_delivery` in the core), so elsewhere there is nothing to copy for.
#[cfg(not(windows))]
pub fn copy_text(_text: &str) -> Result<(), String> {
    Err("Marshell can't reach the clipboard here.".into())
}
