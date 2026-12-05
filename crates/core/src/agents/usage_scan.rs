//! What the usage readers under `agents/<cli>/usage.rs` share about their history files: listing them without opening
//! them, telling an unchanged one by its length, and reading the changed ones on a few threads at once (#311).

use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::{Scope, ScopedJoinHandle};

use crate::doctor::usage::{AgentStore, Cursor, Event};

/// The files read at once. Each reader holds one line of its file at a time.
const READERS: usize = 4;

/// The read buffer under each reader; a longer line grows only that line's own buffer.
const LINE_BUF: usize = 64 * 1024;

/// A history file and its length now, read from its metadata without opening it for reading.
#[derive(Debug, Clone)]
pub(crate) struct Listed {
    pub path: PathBuf,
    pub len: u64,
}

/// The entries of `dir`, sorted, each with whether it is a folder. A link is followed, as `Path::is_dir` would.
fn entries(dir: &Path) -> Vec<(PathBuf, bool)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<(PathBuf, bool)> = rd
        .flatten()
        .map(|e| {
            let path = e.path();
            let is_dir = match e.file_type() {
                Ok(t) if t.is_symlink() => path.is_dir(),
                Ok(t) => t.is_dir(),
                // The entry's own type couldn't be read: ask the path, as the readers did before #311, rather than
                // skip a folder that may hold history.
                Err(_) => path.is_dir(),
            };
            (path, is_dir)
        })
        .collect();
    v.sort();
    v
}

/// `path` when it is a file, with its length. The length comes from the file's own metadata rather than the folder
/// listing, whose length on Windows can lag while another program keeps the file open. Windows may still take it from
/// the folder entry when it can't open the file even for its attributes (access denied, or a sharing violation).
pub(crate) fn file(path: PathBuf) -> Option<Listed> {
    let md = std::fs::metadata(&path).ok().filter(std::fs::Metadata::is_file)?;
    Some(Listed { path, len: md.len() })
}

/// The files directly in `dir` whose names `wanted` accepts, sorted by path. `wanted` gets the name as the system gives
/// it, so a name that isn't valid Unicode can still be matched by its ASCII parts (`OsStr::as_encoded_bytes`).
pub(crate) fn files(dir: &Path, wanted: impl Fn(&OsStr) -> bool) -> Vec<Listed> {
    entries(dir)
        .into_iter()
        .filter(|(p, is_dir)| !is_dir && p.file_name().is_some_and(&wanted))
        .filter_map(|(p, _)| file(p))
        .collect()
}

/// The folders directly in `dir`, sorted.
pub(crate) fn dirs(dir: &Path) -> Vec<PathBuf> {
    entries(dir)
        .into_iter()
        .filter(|(_, is_dir)| *is_dir)
        .map(|(p, _)| p)
        .collect()
}

/// Hands each new complete line of `path` to `each`, from `from.read_to` on (from the start when the file is now
/// shorter), and answers the cursor after them: `len` at what was read, `read_to` after the last whole line, `first_ms`
/// and `cwd` as `from` and `each` left them. A half line at the end waits for the next read. The same lines and cursor as
/// `doctor::usage::new_lines`, but one line is held at a time rather than the whole new part (#311).
pub(crate) fn read_lines(
    path: &Path,
    from: Cursor,
    mut each: impl FnMut(&str, &mut Cursor),
) -> std::io::Result<Cursor> {
    let mut f = std::fs::File::open(path)?;
    let now_len = f.metadata()?.len();
    let start = if now_len < from.read_to { 0 } else { from.read_to };
    f.seek(SeekFrom::Start(start))?;
    let mut reader = BufReader::with_capacity(LINE_BUF, f);
    let mut cur = from;
    let (mut at, mut read_to) = (start, start);
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = reader.read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        at += n as u64;
        let Some(body) = line.strip_suffix(b"\n") else { break };
        read_to = at;
        let body = body.strip_suffix(b"\r").unwrap_or(body);
        each(&String::from_utf8_lossy(body), &mut cur);
    }
    cur.len = at;
    cur.read_to = read_to;
    Ok(cur)
}

/// The key a history file's cursor is kept under in the usage store. A path that is valid Unicode is keyed as it
/// displays, as every cursor already kept is. Shown that way, a name that isn't valid Unicode turns its unpaired
/// surrogates into U+FFFD, so two such names in one folder would share a cursor. Such a path is keyed instead by its
/// encoded bytes (`OsStr::as_encoded_bytes`), its valid runs as they are and every other byte, and every `%`, as `%XX`,
/// after a NUL: no path holds a NUL, so this key can't be a valid path's, and the escaping keeps two such paths apart.
pub(crate) fn cursor_key(path: &Path) -> String {
    if path.to_str().is_some() {
        return path.display().to_string();
    }
    let mut key = String::from('\0');
    for chunk in path.as_os_str().as_encoded_bytes().utf8_chunks() {
        for c in chunk.valid().chars() {
            match c {
                '%' => key.push_str("%25"),
                c => key.push(c),
            }
        }
        for b in chunk.invalid() {
            key.push_str(&format!("%{b:02X}"));
        }
    }
    key
}

/// The cursor as it stands when the file's length is still the one it had when last read: reading it again would find
/// no new whole line, so it isn't opened. A file rewritten or recreated at exactly its cursor's length is deliberately
/// not caught: a read before #311 missed it too, resuming at `read_to` and finding nothing new.
pub(crate) fn unchanged(len: u64, old: Option<&Cursor>) -> Option<Cursor> {
    old.filter(|c| c.len == len).cloned()
}

/// What one file's read gave: its new events and cursor, or `None` when it can't be read now.
pub(crate) type Read = Option<(Vec<Event>, Cursor)>;

/// What a read `got`, or when the file can't be opened now (another program holds it without sharing, say), no events
/// and the cursor `old`: the next scan resumes where this one would have, rather than from the file's start, and the
/// file's first time still counts towards what the history covers. `None` only for a file that never had a cursor.
pub(crate) fn or_kept(got: Read, old: Option<&Cursor>) -> Read {
    got.or_else(|| old.map(|c| (Vec::new(), c.clone())))
}

/// Each file keyed as its cursor is, with what `read` gives from the cursor `store` kept, in the files' order. A file
/// whose length hasn't changed since that cursor isn't opened: it gives no events and keeps its cursor, as does one that
/// can't be opened now (`or_kept`).
pub(crate) fn read_changed(
    files: &[Listed],
    store: &AgentStore,
    read: impl Fn(&Path, Option<&Cursor>) -> Read + Sync,
) -> Vec<(String, Read)> {
    read_each(files, |file| {
        let key = cursor_key(&file.path);
        let old = store.cursors.get(&key);
        let got = match unchanged(file.len, old) {
            Some(cur) => Some((Vec::new(), cur)),
            None => or_kept(read(&file.path, old), old),
        };
        (key, got)
    })
}

/// How the readers' threads are started: the seam where a test makes starting one fail.
trait Spawn {
    fn spawn<'s, 'e, T: Send + 's>(
        &self,
        scope: &'s Scope<'s, 'e>,
        f: impl FnOnce() -> T + Send + 's,
    ) -> std::io::Result<ScopedJoinHandle<'s, T>>;
}

/// The operating system's threads.
struct Threads;

impl Spawn for Threads {
    fn spawn<'s, 'e, T: Send + 's>(
        &self,
        scope: &'s Scope<'s, 'e>,
        f: impl FnOnce() -> T + Send + 's,
    ) -> std::io::Result<ScopedJoinHandle<'s, T>> {
        std::thread::Builder::new().spawn_scoped(scope, f)
    }
}

/// `read` over every item, on up to `READERS` threads, with the answers in the items' order.
pub(crate) fn read_each<I: Sync, R: Send>(items: &[I], read: impl Fn(&I) -> R + Sync) -> Vec<R> {
    read_each_on(&Threads, items, read)
}

/// `read_each`, with its threads started by `threads`.
fn read_each_on<I: Sync, R: Send>(threads: &impl Spawn, items: &[I], read: impl Fn(&I) -> R + Sync) -> Vec<R> {
    let workers = READERS.min(items.len());
    if workers <= 1 {
        return items.iter().map(read).collect();
    }
    let next = AtomicUsize::new(0);
    let mut out: Vec<Option<R>> = std::iter::repeat_with(|| None).take(items.len()).collect();
    // Takes the next item not yet taken until none is left, so however many run it, each item is read once.
    let work = || {
        let mut got = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(i) else { break };
            got.push((i, read(item)));
        }
        got
    };
    std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(workers);
        let mut here = Vec::new();
        for _ in 0..workers {
            match threads.spawn(s, work) {
                Ok(h) => handles.push(h),
                // The system can't create another thread now: what the started ones don't take is read here, in order.
                Err(_) => {
                    here = work();
                    break;
                }
            }
        }
        for h in handles {
            // A reader that panicked panics the scan, as it would have on one thread.
            let got = h.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
            for (i, r) in got {
                out[i] = Some(r);
            }
        }
        for (i, r) in here {
            out[i] = Some(r);
        }
    });
    out.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doctor::usage::new_lines;

    fn lines_of(path: &Path, from: &Cursor) -> (Vec<String>, Cursor) {
        let mut got = Vec::new();
        let cur = read_lines(path, from.clone(), |l, _| got.push(l.to_string())).unwrap();
        (got, cur)
    }

    /// Starts `ok` threads, then fails as the system does when it can't create one.
    struct FailAfter {
        ok: usize,
        started: AtomicUsize,
    }

    impl Spawn for FailAfter {
        fn spawn<'s, 'e, T: Send + 's>(
            &self,
            scope: &'s Scope<'s, 'e>,
            f: impl FnOnce() -> T + Send + 's,
        ) -> std::io::Result<ScopedJoinHandle<'s, T>> {
            if self.started.fetch_add(1, Ordering::Relaxed) < self.ok {
                Threads.spawn(scope, f)
            } else {
                Err(std::io::Error::other("no thread"))
            }
        }
    }

    // #321 review: a thread the system couldn't create panicked the scan. The files it would have read are read on the
    // scan's own thread instead, with the same answers in the same order.
    #[test]
    fn a_reader_thread_that_cant_start_leaves_its_files_to_the_scan_itself() {
        let items: Vec<usize> = (0..40).collect();
        let want: Vec<String> = items.iter().map(|i| format!("file {i}")).collect();
        for ok in 0..READERS {
            let threads = FailAfter {
                ok,
                started: AtomicUsize::new(0),
            };
            let got = read_each_on(&threads, &items, |i| format!("file {i}"));
            assert_eq!(got, want, "with {ok} of {READERS} threads started");
        }
    }

    // #321 review: the cursors already in a user's store are keyed by how a valid Unicode path displays, so that key
    // doesn't change and nothing is read again.
    #[test]
    fn a_valid_unicode_path_keeps_the_key_its_cursor_has() {
        let path = Path::new(r"C:\Users\A Name\.codex\sessions\2026\11\01\rollout-100%-é.jsonl");
        assert_eq!(
            cursor_key(path),
            r"C:\Users\A Name\.codex\sessions\2026\11\01\rollout-100%-é.jsonl"
        );
    }

    // #321 review: names that aren't valid Unicode get keys of their own, none of them a valid path's.
    #[cfg(windows)]
    #[test]
    fn names_outside_unicode_get_keys_of_their_own() {
        use std::os::windows::ffi::OsStringExt;
        let named = |units: &[u16]| {
            let mut name: Vec<u16> = r"C:\h\r-".encode_utf16().collect();
            name.extend_from_slice(units);
            name.extend(".jsonl".encode_utf16());
            PathBuf::from(std::ffi::OsString::from_wide(&name))
        };
        let keys = [
            cursor_key(&named(&[0xD800])),
            cursor_key(&named(&[0xD801])),
            cursor_key(&named(&[0xDC00])),
            cursor_key(&named(&[0xD800, 0x25])),
            cursor_key(&named(&[0xD800, 0x25, 0x32, 0x35])),
            cursor_key(Path::new(r"C:\h\r-�.jsonl")),
        ];
        let distinct: std::collections::BTreeSet<&String> = keys.iter().collect();
        assert_eq!(distinct.len(), keys.len(), "{keys:?}");
        assert_eq!(keys[0], "\0C:\\h\\r-%ED%A0%80.jsonl");
    }

    // #311: the scanners read a line at a time; what they find is what reading the whole new part found.
    #[test]
    fn reading_line_by_line_gives_the_lines_and_cursor_a_whole_read_gives() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("h.jsonl");
        let long = "x".repeat(LINE_BUF * 3 + 17);
        let mut bytes = format!("first\r\n{long}\n\nlast whole\n").into_bytes();
        bytes.extend_from_slice(b"bad \xff utf8\nhalf a li");
        std::fs::write(&f, &bytes).unwrap();
        let from = Cursor {
            cwd: Some("c:/dev/x".into()),
            first_ms: Some(7),
            ..Cursor::default()
        };

        let (got, cur) = lines_of(&f, &from);
        let (want, want_cur) = new_lines(&f, Some(&from)).unwrap();
        assert_eq!(got, want);
        assert_eq!(got.len(), 5);
        assert_eq!(got[1].len(), long.len(), "a line longer than the buffer comes whole");
        assert_eq!(cur, want_cur);
        assert_eq!(cur.len, bytes.len() as u64);
        assert_eq!(cur.read_to, bytes.len() as u64 - "half a li".len() as u64);

        // Resumed from the cursor: the half line, once whole, and what follows.
        let mut more = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
        std::io::Write::write_all(&mut more, b"ne\nnext\n").unwrap();
        drop(more);
        assert_eq!(lines_of(&f, &cur), new_lines(&f, Some(&cur)).unwrap());
        assert_eq!(lines_of(&f, &cur).0, vec!["half a line", "next"]);

        // A file now shorter than the cursor is read from its start.
        std::fs::write(&f, "one\ntwo\n").unwrap();
        assert_eq!(lines_of(&f, &cur), new_lines(&f, Some(&cur)).unwrap());
        assert_eq!(lines_of(&f, &cur).0, vec!["one", "two"]);
    }
}
