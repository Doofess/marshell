//! Capture a screen region (Windows): open the system's snipping tool, then wait for the image it puts on the clipboard.
//!
//! Ruling: the wait polls the clipboard's change counter every 150 ms for at most 60 s, rather than using
//! `AddClipboardFormatListener`, which needs a message-only window of its own. A poll is simpler and cannot leak a window.
//!
//! The wait ends on the first change that carries an image (a text copy during the wait is not the capture), when the frontend
//! cancels (Esc in the overlay shows up there as the window getting its focus back with no image), or after 60 s. Every end
//! releases the running flag, because the flag is held by a guard.
//!
//! The image is read here, not by the page: while the snipping overlay is up the page has no focus, and `navigator.clipboard.read()`
//! fails with "Document is not focused". `read_clipboard_image` opens the clipboard itself (no focus needed), retrying briefly while
//! another process holds it, and hands the raw PNG or .bmp bytes to the page, which converts them to PNG like any other image.
//!
//! `read_clipboard_text` reads the text the same way, for a paste that no key press starts (#720): the page may not read
//! the clipboard itself. It gives the text and nothing else, never an image or a file list.
//!
//! `write_clipboard_text` is the other way, for a copy made when the mouse button is let go (#792): the page's own write
//! never settles after a button held for some seconds. It writes plain text and nothing else, one write at a time, and
//! the newest copy stays (`Copies`). Only the app's own webview may call any of these (`capabilities/default.json`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// What the person sees when a capture can't run here.
#[cfg_attr(windows, allow(dead_code))]
const NOT_AVAILABLE: &str = "Capturing the screen isn't available on this system yet.";
#[cfg_attr(windows, allow(dead_code))]
const TEXT_NOT_AVAILABLE: &str = "Reading the clipboard isn't available on this system yet.";
#[cfg_attr(windows, allow(dead_code))]
const COPY_NOT_AVAILABLE: &str = "Writing to the clipboard isn't available on this system yet.";
#[cfg_attr(not(windows), allow(dead_code))]
const NOT_COPIED: &str = "Couldn't copy.";
#[cfg_attr(not(windows), allow(dead_code))]
const ALREADY_RUNNING: &str = "A capture is already running.";
#[cfg_attr(not(windows), allow(dead_code))]
const DID_NOT_OPEN: &str = "The snipping tool didn't open.";
#[cfg_attr(not(windows), allow(dead_code))]
const CLIPBOARD_BUSY: &str = "The clipboard is busy.";
#[cfg_attr(not(windows), allow(dead_code))]
const TOO_LONG: &str = "That's too much text to copy.";
#[cfg_attr(not(windows), allow(dead_code))]
const HOLDS_NUL: &str = "That text can't be copied whole.";
/// The most one copy takes, in bytes of UTF-8. Why this much: a tab's whole scrollback highlighted, 10,000 lines of 500
/// columns of three-byte box drawing, is under it, so nothing larger came from a highlight. It bounds the block made for
/// the clipboard; the message that carried the text has been read by then.
#[cfg_attr(not(windows), allow(dead_code))]
const MOST_COPIED: usize = 16 * 1024 * 1024;

/// A clipboard change counts as the capture only when it carries an image: a text copy changes the counter too.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn image_arrived(start_seq: u32, now_seq: u32, has_image: bool) -> bool {
    now_seq != start_seq && has_image
}

/// Wraps a CF_DIB payload (an info header of 40 bytes or more, optional masks and colour table, then the pixels) in a BITMAPFILEHEADER, so
/// it is a .bmp file the webview can decode. None when the header doesn't fit the payload.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn dib_to_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    const FILE_HEADER: usize = 14;
    let u32_at = |at: usize| -> Option<u32> { Some(u32::from_le_bytes(dib.get(at..at + 4)?.try_into().ok()?)) };
    let u16_at = |at: usize| -> Option<u16> { Some(u16::from_le_bytes(dib.get(at..at + 2)?.try_into().ok()?)) };
    if dib.len() < 40 {
        return None;
    }
    let header = usize::try_from(u32_at(0)?).ok()?;
    if header < 40 || header > dib.len() {
        return None;
    }
    // A 40-byte header keeps its channel masks after it; a larger one carries them inside.
    let masks = match (header, u32_at(16)?) {
        (40, 3) => 12,
        (40, 6) => 16,
        _ => 0,
    };
    let bit_count = u16_at(14)?;
    let colours_used = usize::try_from(u32_at(32)?).ok()?;
    let table = if colours_used != 0 {
        colours_used.checked_mul(4)?
    } else if bit_count <= 8 {
        (1usize << bit_count) * 4
    } else {
        0
    };
    let before_pixels = header.checked_add(masks)?.checked_add(table)?;
    if before_pixels > dib.len() {
        return None;
    }
    let offset = u32::try_from(FILE_HEADER + before_pixels).ok()?;
    let size = u32::try_from(FILE_HEADER + dib.len()).ok()?;
    let mut bmp = Vec::with_capacity(FILE_HEADER + dib.len());
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&size.to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&offset.to_le_bytes());
    bmp.extend_from_slice(dib);
    Some(bmp)
}

/// The text in a CF_UNICODETEXT block: UTF-16 up to its first NUL. The block can be larger than the text, and one that
/// lacks the NUL is read to its end, less an odd last byte. Half a surrogate pair becomes U+FFFD.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn utf16_text(block: &[u8]) -> String {
    let (pairs, _odd) = block.as_chunks::<2>();
    let units = pairs
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .take_while(|&unit| unit != 0);
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// `text` as a CF_UNICODETEXT block: UTF-16, CR LF line ends as that format's are, and one NUL at its end. An LF that
/// has its CR already is left as it is, as is a CR alone.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn text_block(text: &str) -> Result<Vec<u16>, &'static str> {
    const CR: u16 = b'\r' as u16;
    const LF: u16 = b'\n' as u16;
    // Guard: refused, never cut. A cut command could run as another one.
    if text.len() > MOST_COPIED {
        return Err(TOO_LONG);
    }
    // Guard: the format ends at its first NUL, so text holding one would paste cut.
    if text.contains('\0') {
        return Err(HOLDS_NUL);
    }
    let mut units = Vec::with_capacity(text.len() + 1);
    for unit in text.encode_utf16() {
        if unit == LF && units.last() != Some(&CR) {
            units.push(CR);
        }
        units.push(unit);
    }
    units.push(0);
    Ok(units)
}

/// Text on the clipboard: UTF-16, CR LF line ends, ended by a NUL.
#[cfg_attr(not(windows), allow(dead_code))]
const CF_UNICODETEXT: u32 = 13;

/// Another process holds the clipboard open; the caller tries again.
pub(crate) struct Busy;

/// The system calls a write is made of, one each, so their order and who frees the block are tested without the real
/// clipboard.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) trait Calls {
    /// A movable block of global memory.
    type Block: Copy;
    fn open(&mut self) -> bool;
    /// A new block holding `units`, or None when there is no memory for it.
    fn fill(&mut self, units: &[u16]) -> Option<Self::Block>;
    fn empty(&mut self) -> bool;
    /// Sets `block` as the clipboard's `format`. True when the clipboard took it, which is the system's from then on.
    fn set(&mut self, format: u32, block: Self::Block) -> bool;
    fn free(&mut self, block: Self::Block);
    fn close(&mut self);
}

/// Puts `units`, a CF_UNICODETEXT block, on the clipboard in place of all it held. False when it couldn't be done.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn put<C: Calls>(calls: &mut C, units: &[u16]) -> Result<bool, Busy> {
    if !calls.open() {
        return Err(Busy);
    }
    // Guard: the block is filled before the clipboard is emptied, so a failed allocation leaves what it held.
    let written = calls.fill(units).is_some_and(|block| {
        // Plain text and no other format. Windows makes the older text ones from it itself.
        let taken = calls.empty() && calls.set(CF_UNICODETEXT, block);
        // Guard: freed only when the clipboard didn't take it. Freeing one it took would be a double free.
        if !taken {
            calls.free(block);
        }
        taken
    });
    calls.close();
    Ok(written)
}

/// Calls `read`, a read or a write, until it gets the clipboard, ten times at most and 50 ms apart, since a program that
/// copies holds it for a moment. `read` must close the clipboard before it returns, so it is never open across the wait.
#[cfg(windows)]
async fn when_free<T, E>(mut read: impl FnMut() -> Result<T, E>) -> Result<T, String> {
    const ATTEMPTS: u32 = 10;
    const RETRY_AFTER: std::time::Duration = std::time::Duration::from_millis(50);

    for attempt in 0..ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(RETRY_AFTER).await;
        }
        if let Ok(read) = read() {
            return Ok(read);
        }
    }
    Err(CLIPBOARD_BUSY.to_string())
}

/// The app's clipboard writes: one at a time, and the newest copy is the one that stays. The page numbers its copies,
/// each above the one before. Why a number and not the lock's queue: each call runs in a task of its own, and two can
/// reach the lock in the other order.
#[derive(Default)]
pub struct Copies {
    /// Held while a write is being made.
    turn: Arc<tauri::async_runtime::Mutex<()>>,
    /// The number of the newest copy asked for, and when it was.
    newest: Mutex<Option<(u64, Instant)>>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Copies {
    fn newest(&self) -> MutexGuard<'_, Option<(u64, Instant)>> {
        self.newest.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `write`, the copy numbered `order`, when those before it are done. A copy that a later one has overtaken
    /// by then isn't written, and is no failure. Not done within `limit`, its wait included, it is a failure.
    async fn in_turn(
        &self,
        order: u64,
        limit: Duration,
        write: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> Result<(), String> {
        {
            let mut newest = self.newest();
            // Guard: a number counts only while its write can still be under way. A page counts its copies from the time
            // it was loaded, so one loaded again after the clock was set back would else stay overtaken by the last one.
            if !newest.is_some_and(|(later, asked)| later > order && asked.elapsed() < limit) {
                *newest = Some((order, Instant::now()));
            }
        }
        let written = async {
            let turn = Arc::clone(&self.turn).lock_owned().await;
            if self.newest().is_some_and(|(later, _)| later > order) {
                return Ok(());
            }
            // On a thread of its own, since the system's calls block. The thread holds the turn until the write returns,
            // so a caller that gave up lets no other write in beside it.
            let writing = tauri::async_runtime::spawn_blocking(move || {
                let _turn = turn;
                write()
            });
            writing.await.map_err(|_| NOT_COPIED.to_string())?
        };
        // Guard: a write can stay in a system call for ever, on a program that hangs while it owns the clipboard's
        // content. Every copy is still answered. One that was waiting is dropped here, so it is never written late.
        tokio::time::timeout(limit, written)
            .await
            .unwrap_or_else(|_| Err(NOT_COPIED.to_string()))
    }
}

/// How long a copy may take before its caller is told it failed, its wait for those before it included. Why this long:
/// a held clipboard is given up on after half a second, so only a write that doesn't come back reaches it.
#[cfg_attr(not(windows), allow(dead_code))]
const WRITE_LIMIT: Duration = Duration::from_secs(5);

/// Writes `units` with `calls`, trying again while the clipboard is held. It blocks, so it runs on the thread that
/// `Copies::in_turn` gives a write.
#[cfg(windows)]
fn write_when_free(mut calls: impl Calls, units: &[u16]) -> Result<(), String> {
    let written = tauri::async_runtime::block_on(when_free(|| put(&mut calls, units)))?;
    written.then_some(()).ok_or_else(|| NOT_COPIED.to_string())
}

/// Whether a capture is running, and whether the frontend asked it to stop. And the copies' turn.
#[derive(Default)]
pub struct CaptureState {
    running: AtomicBool,
    cancelled: AtomicBool,
    #[cfg_attr(not(windows), allow(dead_code))]
    copies: Copies,
}

/// Holds the running flag; dropping it, on any path out of the capture, clears the flag.
#[cfg_attr(not(windows), allow(dead_code))]
struct Running<'a>(&'a CaptureState);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.running.store(false, Ordering::SeqCst);
    }
}

impl CaptureState {
    /// Claims the capture, or None when one is already running.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn begin(&self) -> Option<Running<'_>> {
        self.running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()?;
        self.cancelled.store(false, Ordering::SeqCst);
        Some(Running(self))
    }

    /// Asks the running capture to stop. With nothing running it does nothing, so a late cancel can't end the next capture.
    fn cancel(&self) {
        if self.running.load(Ordering::SeqCst) {
            self.cancelled.store(true, Ordering::SeqCst);
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

#[cfg(windows)]
mod clipboard {
    use super::{Busy, CF_UNICODETEXT, Calls, dib_to_bmp, utf16_text};
    use windows_sys::Win32::Foundation::{GlobalFree, HGLOBAL, HWND};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
        OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};

    const CF_DIB: u32 = 8;
    const CF_DIBV5: u32 = 17;

    /// The clipboard, open for this thread; dropping it closes it, on every path out of a read.
    struct Open;

    impl Open {
        fn new() -> Result<Self, Busy> {
            // SAFETY: a null owner window ties the open clipboard to this thread; the guard closes it again.
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                Ok(Self)
            } else {
                Err(Busy)
            }
        }

        /// Copies the global memory the clipboard holds for `format`, or None when it holds none.
        fn copy(&self, format: u32) -> Option<Vec<u8>> {
            // SAFETY: `self` proves the clipboard is open, which GetClipboardData needs. The handle stays owned by the clipboard:
            // it is only locked here, read for exactly the size the system reports, and unlocked, before the clipboard closes.
            unsafe {
                let handle = GetClipboardData(format);
                if handle.is_null() {
                    return None;
                }
                let size = GlobalSize(handle);
                let ptr = GlobalLock(handle) as *const u8;
                if ptr.is_null() {
                    return None;
                }
                let bytes = std::slice::from_raw_parts(ptr, size).to_vec();
                GlobalUnlock(handle);
                Some(bytes)
            }
        }
    }

    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: only an open clipboard has a guard, and this thread opened it.
            unsafe { CloseClipboard() };
        }
    }

    /// The formats an image can arrive in: the registered `PNG`, and the two bitmap formats the snipping tool and most apps use.
    pub struct ImageFormats {
        png: u32,
    }

    impl ImageFormats {
        pub fn new() -> Self {
            let name: Vec<u16> = "PNG".encode_utf16().chain(Some(0)).collect();
            // SAFETY: `name` is a NUL-terminated UTF-16 string that outlives the call.
            Self {
                png: unsafe { RegisterClipboardFormatW(name.as_ptr()) },
            }
        }

        pub fn on_clipboard(&self) -> bool {
            [self.png, CF_DIB, CF_DIBV5].into_iter().any(|format| {
                format != 0 && {
                    // SAFETY: plain query of the clipboard's formats; it needs no open clipboard.
                    unsafe { IsClipboardFormatAvailable(format) != 0 }
                }
            })
        }

        /// The image on the clipboard: PNG bytes if it holds the registered `PNG` format, else the DIB as a .bmp file, else None.
        /// Err when the clipboard can't be opened right now.
        pub fn read_image(&self) -> Result<Option<Vec<u8>>, Busy> {
            let clipboard = Open::new()?;
            // SAFETY: plain query of the clipboard's formats.
            let has = |format: u32| format != 0 && unsafe { IsClipboardFormatAvailable(format) != 0 };
            if has(self.png) {
                return Ok(clipboard.copy(self.png));
            }
            if has(CF_DIB) {
                return Ok(clipboard.copy(CF_DIB).and_then(|dib| dib_to_bmp(&dib)));
            }
            Ok(None)
        }
    }

    /// The text on the clipboard, or None when it holds none. Windows makes this format from the older text ones itself.
    /// Err when the clipboard can't be opened right now.
    pub fn read_text() -> Result<Option<String>, Busy> {
        let block = Open::new()?.copy(CF_UNICODETEXT);
        Ok(block.map(|block| utf16_text(&block)))
    }

    /// The clipboard as a write uses it, one system call each (`put` says in what order). `owner` is the app's window.
    pub struct Writing {
        pub owner: isize,
    }

    impl Calls for Writing {
        type Block = HGLOBAL;

        fn open(&mut self) -> bool {
            // SAFETY: `owner` is the app's main window; a handle that no longer names a window only makes the call fail.
            unsafe { OpenClipboard(self.owner as HWND) != 0 }
        }

        fn fill(&mut self, units: &[u16]) -> Option<HGLOBAL> {
            // SAFETY: the block is `size_of_val(units)` bytes and is written only while locked, with that many; global memory
            // is aligned for u16. A block that can't be locked is freed here, and no other code has seen it.
            unsafe {
                let block = GlobalAlloc(GMEM_MOVEABLE, size_of_val(units));
                if block.is_null() {
                    return None;
                }
                let ptr = GlobalLock(block).cast::<u16>();
                if ptr.is_null() {
                    GlobalFree(block);
                    return None;
                }
                std::ptr::copy_nonoverlapping(units.as_ptr(), ptr, units.len());
                GlobalUnlock(block);
                Some(block)
            }
        }

        fn empty(&mut self) -> bool {
            // SAFETY: `put` calls this only after `open` succeeded on this thread.
            unsafe { EmptyClipboard() != 0 }
        }

        fn set(&mut self, format: u32, block: HGLOBAL) -> bool {
            // SAFETY: the clipboard is open and owned by the app's window, and `block` is unlocked movable memory holding
            // what `format` says it holds: `put` passes CF_UNICODETEXT with NUL-terminated UTF-16.
            unsafe { !SetClipboardData(format, block).is_null() }
        }

        fn free(&mut self, block: HGLOBAL) {
            // SAFETY: `put` frees only a block that `set` did not take, so it is still ours, and only once.
            unsafe { GlobalFree(block) };
        }

        fn close(&mut self) {
            // SAFETY: `put` calls this only after `open` succeeded on this thread.
            unsafe { CloseClipboard() };
        }
    }

    pub fn sequence() -> u32 {
        // SAFETY: no arguments, no state.
        unsafe { GetClipboardSequenceNumber() }
    }
}

/// Opens the snipping tool and waits for the image it leaves on the clipboard. True: an image arrived. False: cancelled or timed out.
#[cfg(windows)]
#[tauri::command]
pub async fn capture_screen_region(
    app: tauri::AppHandle,
    state: tauri::State<'_, CaptureState>,
) -> Result<bool, String> {
    use std::time::Duration;
    use tauri_plugin_opener::OpenerExt;
    use tokio::time::{Instant, MissedTickBehavior, interval};

    const POLL: Duration = Duration::from_millis(150);
    const LIMIT: Duration = Duration::from_secs(60);

    let _running = state.begin().ok_or_else(|| ALREADY_RUNNING.to_string())?;
    let formats = clipboard::ImageFormats::new();
    let start_seq = clipboard::sequence();
    app.opener()
        .open_url("ms-screenclip:", None::<&str>)
        .map_err(|_| DID_NOT_OPEN.to_string())?;
    let deadline = Instant::now() + LIMIT;
    let mut tick = interval(POLL);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        // The image is checked first, so one that lands as the cancel arrives is still taken.
        if image_arrived(start_seq, clipboard::sequence(), formats.on_clipboard()) {
            return Ok(true);
        }
        if state.is_cancelled() || Instant::now() >= deadline {
            return Ok(false);
        }
    }
}

#[cfg(not(windows))]
#[tauri::command]
pub async fn capture_screen_region(_state: tauri::State<'_, CaptureState>) -> Result<bool, String> {
    Err(NOT_AVAILABLE.to_string())
}

/// The image on the clipboard as raw bytes: PNG, or a .bmp file for a bitmap. Empty when the clipboard holds no image.
#[cfg(windows)]
#[tauri::command]
pub async fn read_clipboard_image() -> Result<tauri::ipc::Response, String> {
    let formats = clipboard::ImageFormats::new();
    let image = when_free(|| formats.read_image()).await?;
    Ok(tauri::ipc::Response::new(image.unwrap_or_default()))
}

#[cfg(not(windows))]
#[tauri::command]
pub async fn read_clipboard_image() -> Result<tauri::ipc::Response, String> {
    Err(NOT_AVAILABLE.to_string())
}

/// The clipboard's text, whole, and nothing else it holds. Empty when it holds no text.
/// Guard: the text is never logged, since what a person copies can be a password or a token.
#[cfg(windows)]
#[tauri::command]
pub async fn read_clipboard_text() -> Result<String, String> {
    Ok(when_free(clipboard::read_text).await?.unwrap_or_default())
}

#[cfg(not(windows))]
#[tauri::command]
pub async fn read_clipboard_text() -> Result<String, String> {
    Err(TEXT_NOT_AVAILABLE.to_string())
}

/// Puts `text` on the clipboard as plain text, in place of what it held, for a copy the page can't make itself (#792).
/// `order` is the page's number for this copy, above that of the one before (`Copies`). It gives nothing back of what
/// was there.
/// Guard: the text is never logged and in no error, since what a person copies can be a password or a token.
#[cfg(windows)]
#[tauri::command]
pub async fn write_clipboard_text(
    app: tauri::AppHandle,
    state: tauri::State<'_, CaptureState>,
    text: String,
    order: u64,
) -> Result<(), String> {
    let units = text_block(&text)?;
    // Guard: the app's window owns the clipboard. With no owner, SetClipboardData fails once EmptyClipboard has run.
    let window = crate::main_window(&app).and_then(|window| window.hwnd().ok());
    // As a number: a window handle is a pointer, which can't be sent to another thread.
    let owner = window.ok_or_else(|| NOT_COPIED.to_string())?.0 as isize;
    let write = move || write_when_free(clipboard::Writing { owner }, &units);
    state.copies.in_turn(order, WRITE_LIMIT, write).await
}

#[cfg(not(windows))]
#[tauri::command]
pub async fn write_clipboard_text(text: String, order: u64) -> Result<(), String> {
    drop((text, order));
    Err(COPY_NOT_AVAILABLE.to_string())
}

/// Ends the running capture early (Esc in the snipping overlay). With none running it does nothing.
#[tauri::command]
pub fn cancel_capture(state: tauri::State<'_, CaptureState>) {
    state.cancel();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    /// A DIB of `len` bytes whose info header says: `header` bytes long, `bits` per pixel, `compression`, `colours_used` colours.
    fn dib(header: u32, bits: u16, compression: u32, colours_used: u32, len: usize) -> Vec<u8> {
        let mut dib = vec![0u8; len];
        dib[0..4].copy_from_slice(&header.to_le_bytes());
        dib[14..16].copy_from_slice(&bits.to_le_bytes());
        dib[16..20].copy_from_slice(&compression.to_le_bytes());
        dib[32..36].copy_from_slice(&colours_used.to_le_bytes());
        dib
    }

    fn offset_of(bmp: &[u8]) -> u32 {
        u32::from_le_bytes(bmp[10..14].try_into().unwrap())
    }

    #[test]
    fn a_24_bit_dib_becomes_a_bmp_with_the_pixels_right_after_the_header() {
        let dib = dib(40, 24, 0, 0, 44);
        let bmp = dib_to_bmp(&dib).expect("valid");
        assert_eq!(bmp.len(), 14 + dib.len());
        assert_eq!(&bmp[0..2], b"BM");
        assert_eq!(u32::from_le_bytes(bmp[2..6].try_into().unwrap()), bmp.len() as u32);
        assert_eq!(&bmp[6..10], &[0; 4]);
        assert_eq!(offset_of(&bmp), 54);
        assert_eq!(&bmp[14..], &dib[..]);
    }

    #[test]
    fn a_bitfields_dib_skips_its_masks_before_the_pixels() {
        assert_eq!(offset_of(&dib_to_bmp(&dib(40, 32, 3, 0, 56)).unwrap()), 66);
        assert_eq!(offset_of(&dib_to_bmp(&dib(40, 32, 6, 0, 60)).unwrap()), 70);
    }

    #[test]
    fn a_palette_dib_skips_its_colour_table() {
        assert_eq!(
            offset_of(&dib_to_bmp(&dib(40, 8, 0, 0, 40 + 1024 + 4)).unwrap()),
            54 + 1024
        );
        assert_eq!(offset_of(&dib_to_bmp(&dib(40, 1, 0, 2, 40 + 8 + 4)).unwrap()), 54 + 8);
    }

    #[test]
    fn a_v5_header_carries_its_masks_inside() {
        assert_eq!(offset_of(&dib_to_bmp(&dib(124, 32, 3, 0, 128)).unwrap()), 14 + 124);
    }

    #[test]
    fn a_dib_whose_header_does_not_fit_is_refused() {
        assert!(dib_to_bmp(&[0; 39]).is_none());
        assert!(dib_to_bmp(&dib(39, 24, 0, 0, 44)).is_none());
        assert!(dib_to_bmp(&dib(45, 24, 0, 0, 44)).is_none());
        // The masks or the colour table would run past the end.
        assert!(dib_to_bmp(&dib(40, 32, 3, 0, 50)).is_none());
        assert!(dib_to_bmp(&dib(40, 8, 0, 0, 100)).is_none());
    }

    #[test]
    fn a_hostile_colour_count_is_refused_without_a_panic() {
        assert!(dib_to_bmp(&dib(40, 8, 0, u32::MAX, 44)).is_none());
        assert!(dib_to_bmp(&dib(40, 24, 0, u32::MAX, 44)).is_none());
    }

    #[test]
    fn clipboard_text_ends_at_its_first_nul() {
        // "hi", its NUL, then what else the block happens to hold.
        assert_eq!(utf16_text(&[b'h', 0, b'i', 0, 0, 0, b'x', 0, 0xff, 0xff]), "hi");
        assert_eq!(utf16_text(&[0, 0, b'x', 0]), "");
    }

    #[test]
    fn clipboard_text_without_its_nul_is_read_to_the_end_of_the_block() {
        assert_eq!(utf16_text(&[b'h', 0, b'i', 0]), "hi");
        // An odd last byte is half a unit.
        assert_eq!(utf16_text(&[b'h', 0, b'i']), "h");
        assert_eq!(utf16_text(&[]), "");
    }

    #[test]
    fn clipboard_text_keeps_its_line_breaks_and_every_script() {
        // "é", CR, LF, then U+1F600 as its surrogate pair.
        let bytes = [0xe9, 0, 0x0d, 0, 0x0a, 0, 0x3d, 0xd8, 0x00, 0xde, 0, 0];
        assert_eq!(utf16_text(&bytes), "\u{e9}\r\n\u{1f600}");
        // Half a surrogate pair is no character.
        assert_eq!(utf16_text(&[0x3d, 0xd8, b'a', 0]), "\u{fffd}a");
    }

    /// The units of `text`, then the one NUL that ends a CF_UNICODETEXT block.
    fn ended(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    #[test]
    fn a_copy_is_utf16_with_one_nul_at_its_end() {
        assert_eq!(text_block("h\u{e9}\u{1f600}"), Ok(vec![0x68, 0xe9, 0xd83d, 0xde00, 0]));
        assert_eq!(text_block(""), Ok(vec![0]));
    }

    /// CF_UNICODETEXT's lines end in CR LF. One that already does is not given a second CR, and a CR alone stays.
    #[test]
    fn a_copys_lines_end_in_cr_lf() {
        assert_eq!(text_block("a\nb\n\nc\n"), Ok(ended("a\r\nb\r\n\r\nc\r\n")));
        assert_eq!(text_block("a\r\nb\r\n"), Ok(ended("a\r\nb\r\n")));
        assert_eq!(text_block("\na\rb\r\r\n"), Ok(ended("\r\na\rb\r\r\n")));
    }

    /// CF_UNICODETEXT ends at its first NUL, so a paste would give what is before it alone.
    #[test]
    fn a_copy_holding_a_nul_is_refused_and_not_cut() {
        assert_eq!(
            text_block("rm -rf build\0/cache"),
            Err("That text can't be copied whole.")
        );
    }

    #[test]
    fn a_copy_over_the_limit_is_refused_and_not_cut() {
        let most = "a".repeat(16 * 1024 * 1024);
        // Lengths alone, so a failure doesn't print the block.
        let units = |text: &str| text_block(text).map(|units| units.len());
        assert_eq!(units(&most), Ok(16 * 1024 * 1024 + 1));
        assert_eq!(units(&format!("{most}a")), Err("That's too much text to copy."));
        // The limit counts the bytes of UTF-8 the caller sent: half as many two-byte letters are over it too.
        assert_eq!(
            units(&"\u{e9}".repeat(8 * 1024 * 1024 + 1)),
            Err("That's too much text to copy.")
        );
    }

    /// The clipboard of a test: what was called, in order, and the one call that fails.
    #[derive(Default)]
    struct Fake {
        calls: Vec<&'static str>,
        filled: Vec<u16>,
        formats: Vec<u32>,
        fails: &'static str,
    }

    impl Fake {
        fn call(&mut self, name: &'static str) -> bool {
            self.calls.push(name);
            self.fails != name
        }
    }

    impl Calls for Fake {
        type Block = u32;
        fn open(&mut self) -> bool {
            self.call("open")
        }
        fn fill(&mut self, units: &[u16]) -> Option<u32> {
            self.filled = units.to_vec();
            self.call("fill").then_some(7)
        }
        fn empty(&mut self) -> bool {
            self.call("empty")
        }
        fn set(&mut self, format: u32, block: u32) -> bool {
            assert_eq!(block, 7);
            self.formats.push(format);
            self.call("set")
        }
        fn free(&mut self, block: u32) {
            assert_eq!(block, 7);
            self.call("free");
        }
        fn close(&mut self) {
            self.call("close");
        }
    }

    /// One write on a clipboard where `fails` fails: its answer, None when busy, and the calls it made.
    fn put_where(fails: &'static str) -> (Option<bool>, Vec<&'static str>) {
        let mut fake = Fake {
            fails,
            ..Fake::default()
        };
        let written = put(&mut fake, &[104, 0]).ok();
        (written, fake.calls)
    }

    /// The block is the clipboard's once it takes it, so it is not freed here.
    #[test]
    fn a_write_fills_its_block_before_it_empties_the_clipboard() {
        let mut fake = Fake::default();
        assert_eq!(put(&mut fake, &[104, 105, 0]).ok(), Some(true));
        assert_eq!(fake.calls, ["open", "fill", "empty", "set", "close"]);
        assert_eq!(fake.filled, [104, 105, 0]);
    }

    /// Plain text and no other format: one is set, CF_UNICODETEXT, which winuser.h numbers 13.
    #[test]
    fn a_write_sets_plain_text_and_no_other_format() {
        let mut fake = Fake::default();
        assert_eq!(put(&mut fake, &[104, 0]).ok(), Some(true));
        assert_eq!(fake.formats, [13]);
    }

    #[test]
    fn a_write_to_a_held_clipboard_touches_nothing() {
        assert_eq!(put_where("open"), (None, vec!["open"]));
    }

    #[test]
    fn a_write_with_no_memory_leaves_the_clipboard_alone() {
        assert_eq!(put_where("fill"), (Some(false), vec!["open", "fill", "close"]));
    }

    #[test]
    fn a_block_the_clipboard_did_not_take_is_freed_once() {
        assert_eq!(
            put_where("empty"),
            (Some(false), vec!["open", "fill", "empty", "free", "close"])
        );
        assert_eq!(
            put_where("set"),
            (Some(false), vec!["open", "fill", "empty", "set", "free", "close"])
        );
    }

    /// The numbers of the copies written, in the order they were.
    type Written = Arc<std::sync::Mutex<Vec<u64>>>;

    /// Asks `copies` for the copy numbered `order`. As it is written it notes its number, then waits for `held`.
    fn ask(
        copies: &Arc<Copies>,
        order: u64,
        limit: Duration,
        written: &Written,
        held: Option<mpsc::Receiver<()>>,
    ) -> tauri::async_runtime::JoinHandle<Result<(), String>> {
        let (copies, written) = (copies.clone(), written.clone());
        tauri::async_runtime::spawn(async move {
            let write = move || {
                written.lock().unwrap().push(order);
                if let Some(held) = held {
                    let _ = held.recv();
                }
                Ok(())
            };
            copies.in_turn(order, limit, write).await
        })
    }

    /// What the caller was told. A test never waits for ever: a copy that is never answered fails it.
    fn answer(asked: tauri::async_runtime::JoinHandle<Result<(), String>>) -> Result<(), String> {
        tauri::async_runtime::block_on(async { tokio::time::timeout(Duration::from_secs(10), asked).await })
            .expect("a copy that is never answered")
            .unwrap()
    }

    fn wait_until(done: impl Fn() -> bool) {
        for _ in 0..5000 {
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("it never happened");
    }

    fn newest(copies: &Copies) -> Option<u64> {
        copies.newest.lock().unwrap().map(|(order, _)| order)
    }

    const LONG: Duration = Duration::from_secs(30);

    /// The write as the command makes it, inside its turn.
    #[cfg(windows)]
    #[test]
    fn a_copy_in_its_turn_says_how_it_ended() {
        let end = |fails| {
            let fake = Fake {
                fails,
                ..Fake::default()
            };
            let copies = Copies::default();
            tauri::async_runtime::block_on(copies.in_turn(1, LONG, move || write_when_free(fake, &[104, 0])))
        };
        assert_eq!(end(""), Ok(()));
        assert_eq!(end("set"), Err("Couldn't copy.".to_string()));
        assert_eq!(end("open"), Err("The clipboard is busy.".to_string()));
    }

    #[test]
    fn a_copy_waits_for_the_one_being_written() {
        let (copies, written) = (Arc::new(Copies::default()), Written::default());
        let (release, held) = mpsc::channel();
        let first = ask(&copies, 1, LONG, &written, Some(held));
        wait_until(|| *written.lock().unwrap() == [1]);
        let second = ask(&copies, 2, LONG, &written, None);
        wait_until(|| newest(&copies) == Some(2));
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(*written.lock().unwrap(), [1]);

        release.send(()).unwrap();
        assert_eq!((answer(first), answer(second)), (Ok(()), Ok(())));
        assert_eq!(*written.lock().unwrap(), [1, 2]);
    }

    /// Two calls can reach the app's tasks in the other order: the page's number says which copy is the later one.
    #[test]
    fn an_older_copy_never_overwrites_a_newer_one() {
        let (copies, written) = (Arc::new(Copies::default()), Written::default());
        let (release, held) = mpsc::channel();
        let first = ask(&copies, 1, LONG, &written, Some(held));
        wait_until(|| *written.lock().unwrap() == [1]);
        let newer = ask(&copies, 3, LONG, &written, None);
        wait_until(|| newest(&copies) == Some(3));
        let older = ask(&copies, 2, LONG, &written, None);

        release.send(()).unwrap();
        assert_eq!((answer(first), answer(newer), answer(older)), (Ok(()), Ok(()), Ok(())));
        assert_eq!(*written.lock().unwrap(), [1, 3]);
        // Also when the newer one is done before the older one is heard of.
        assert_eq!(answer(ask(&copies, 2, LONG, &written, None)), Ok(()));
        assert_eq!(*written.lock().unwrap(), [1, 3]);
    }

    /// A program that hangs while it owns the clipboard's content can keep a write from ever returning.
    #[test]
    fn a_copy_behind_one_that_never_returns_fails_and_is_not_written_later() {
        const SHORT: Duration = Duration::from_millis(200);
        let (copies, written) = (Arc::new(Copies::default()), Written::default());
        let (release, held) = mpsc::channel();
        let hung = ask(&copies, 1, SHORT, &written, Some(held));
        wait_until(|| *written.lock().unwrap() == [1]);
        let behind = ask(&copies, 2, SHORT, &written, None);
        assert_eq!(answer(behind), Err("Couldn't copy.".to_string()));
        // Its own caller is answered too.
        assert_eq!(answer(hung), Err("Couldn't copy.".to_string()));

        // The one that gave up never writes, and a later one does once the hung write is over.
        release.send(()).unwrap();
        assert_eq!(answer(ask(&copies, 3, LONG, &written, None)), Ok(()));
        assert_eq!(*written.lock().unwrap(), [1, 3]);
    }

    /// A page that was loaded again after the clock was set back counts its copies from a lower number: the last one isn't
    /// held against it for longer than a write can last.
    #[test]
    fn a_copys_number_is_forgotten_after_the_limit() {
        const SHORT: Duration = Duration::from_millis(50);
        let (copies, written) = (Arc::new(Copies::default()), Written::default());
        assert_eq!(answer(ask(&copies, 7, SHORT, &written, None)), Ok(()));
        std::thread::sleep(SHORT * 2);
        assert_eq!(answer(ask(&copies, 1, SHORT, &written, None)), Ok(()));
        assert_eq!(*written.lock().unwrap(), [7, 1]);
    }

    /// A cut command could run as another one, so text too long for a terminal is still returned whole.
    #[test]
    fn long_clipboard_text_is_never_cut_short() {
        let text = utf16_text(&[b'a', 0].repeat(3 << 20));
        assert_eq!(text.len(), 3 << 20);
    }

    #[cfg(windows)]
    #[test]
    fn a_clipboard_another_program_lets_go_of_is_read() {
        let mut tries = 0;
        let read = tauri::async_runtime::block_on(when_free(|| {
            tries += 1;
            if tries < 3 { Err(()) } else { Ok("text") }
        }));
        assert_eq!((read, tries), (Ok("text"), 3));
    }

    #[cfg(windows)]
    #[test]
    fn a_clipboard_another_program_keeps_is_reported_busy() {
        let mut tries = 0;
        let read = tauri::async_runtime::block_on(when_free(|| {
            tries += 1;
            Err::<(), ()>(())
        }));
        assert_eq!((read, tries), (Err("The clipboard is busy.".to_string()), 10));
    }

    #[test]
    fn an_unchanged_clipboard_is_not_an_arrival() {
        assert!(!image_arrived(5, 5, true));
    }

    #[test]
    fn a_text_copy_is_not_an_arrival() {
        assert!(!image_arrived(5, 6, false));
    }

    #[test]
    fn a_changed_clipboard_with_an_image_is_an_arrival() {
        assert!(image_arrived(5, 6, true));
    }

    #[test]
    fn a_second_capture_is_refused_until_the_first_is_dropped() {
        let state = CaptureState::default();
        let first = state.begin();
        assert!(first.is_some());
        assert!(state.begin().is_none());
        drop(first);
        assert!(state.begin().is_some());
    }

    #[test]
    fn a_cancel_with_nothing_running_is_forgotten() {
        let state = CaptureState::default();
        state.cancel();
        let _running = state.begin().expect("idle");
        assert!(!state.is_cancelled());
    }

    #[test]
    fn a_cancel_during_a_capture_is_seen_and_does_not_outlive_it() {
        let state = CaptureState::default();
        let running = state.begin().expect("idle");
        state.cancel();
        assert!(state.is_cancelled());
        drop(running);
        let _next = state.begin().expect("idle");
        assert!(!state.is_cancelled());
    }
}
