use crate::{paths, store};
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

/// The log is moved to `crash.log.1` once it grows past this, so it never grows without bound.
const MAX_LOG_BYTES: u64 = 1024 * 1024;

thread_local! {
    /// `contain` runs on this thread.
    static CONTAINING: Cell<bool> = const { Cell::new(false) };
    /// Where the panic was that it catches.
    static PLACE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Appends one line per panic to `<home>/logs/crash.log`, then runs the hook that was there before
/// (which prints the usual message to stderr). One that `contain` catches gets neither: its caller
/// logs it. Writing the log never panics: errors are ignored.
pub fn install_panic_hook(home: &Path) {
    let log = paths::crash_log(home);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let place = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "unknown place".into());
        // The first panic in `contain` is its caller's to log. A second, while that one unwinds, ends the app, so it is logged here.
        if CONTAINING.get() && PLACE.with_borrow(Option::is_none) {
            PLACE.set(Some(place));
            return;
        }
        let thread = std::thread::current();
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(non-string panic)".into());
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let line = format!(
            "{seconds} thread={} at {place}: {message}\n",
            thread.name().unwrap_or("unnamed")
        );
        let _ = append(&log, &line);
        previous(info);
    }));
}

/// Runs `act` and catches its panic. The error is the place of the panic in the code, for the caller to log: `crash.log` gets no
/// line, since output that panics can come without end, and the message can hold a terminal's text. What `act` was changing may be
/// half done: the caller replaces it, or knows that it can go on so.
pub fn contain<T>(act: impl FnOnce() -> T) -> Result<T, String> {
    let outer = CONTAINING.replace(true);
    PLACE.take();
    let result = catch_unwind(AssertUnwindSafe(act));
    CONTAINING.set(outer);
    result.map_err(|_| PLACE.take().unwrap_or_else(|| "unknown place".into()))
}

fn append(log: &Path, line: &str) -> anyhow::Result<()> {
    if let Some(dir) = log.parent() {
        store::create_private_dir(dir)?;
    }
    if std::fs::metadata(log).is_ok_and(|m| m.len() > MAX_LOG_BYTES) {
        std::fs::rename(log, log.with_file_name("crash.log.1"))?;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(log)?;
    file.write_all(line.as_bytes())?;
    Ok(())
}
