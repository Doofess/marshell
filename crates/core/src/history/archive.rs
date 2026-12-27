//! Compressed copies of agent transcripts, each with a small `.meta.json` sidecar.

use super::{SessionMeta, sidecar_allowed_in, valid_session_id};
use crate::{paths, store};
use anyhow::Context;
use std::path::{Path, PathBuf};

/// The archive file and the sidecar for a session: `(<id>.jsonl.zst, <id>.meta.json)`.
pub fn archive_paths(home: &Path, agent: &str, session_id: &str) -> (PathBuf, PathBuf) {
    let dir = paths::archive_dir(home, agent);
    (
        dir.join(format!("{session_id}.jsonl.zst")),
        dir.join(format!("{session_id}.meta.json")),
    )
}

#[cfg(test)]
thread_local! {
    /// What a test runs on its thread once, between a sidecar's next read and the write that follows it.
    static BEFORE_WRITE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

/// Has this thread's next change of a sidecar start `other` on a thread of its own once it has read the sidecar, and go
/// on when `other` is done, however long that takes. Where the change holds `SIDECARS`, `other` can't be done before it,
/// so the change goes on at once: every other test's sidecars wait for it too. The answer waits for `other`.
#[cfg(test)]
pub(crate) fn while_changing(other: impl FnOnce() + Send + 'static) -> impl FnOnce() {
    use std::sync::TryLockError;
    use std::time::Duration;
    let (started, thread) = std::sync::mpsc::channel();
    BEFORE_WRITE.set(Some(Box::new(move || {
        // Asked more than once, and before `other` runs: another test's change holds it for a moment, this one throughout.
        let held = (0..5).all(|_| {
            std::thread::sleep(Duration::from_millis(10));
            matches!(SIDECARS.try_lock(), Err(TryLockError::WouldBlock))
        });
        let (done, is_done) = std::sync::mpsc::channel();
        let running = std::thread::spawn(move || {
            other();
            let _ = done.send(());
        });
        if !held {
            let _ = is_done.recv();
        }
        started.send(running).unwrap();
    })));
    move || thread.try_recv().expect("no sidecar was changed").join().unwrap()
}

/// One writer at a time: a sidecar is read, changed and written back, and a copy writes on a thread of its own beside the
/// hooks (#718). Taken last, after any of `History`'s locks.
static SIDECARS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A sidecar as it is before a change to it. The caller holds `SIDECARS`.
fn read_to_change(sidecar: &Path) -> anyhow::Result<Option<SessionMeta>> {
    let stored = store::read::<SessionMeta>(sidecar);
    #[cfg(test)]
    if let Some(run) = BEFORE_WRITE.take() {
        run();
    }
    stored
}

/// Writes the sidecar for a session. A stored owner (a tab) and its client stay.
pub fn write_meta(home: &Path, meta: &SessionMeta) -> anyhow::Result<()> {
    let (_, sidecar) = archive_paths(home, &meta.agent, &meta.session_id);
    let _guard = SIDECARS.lock().unwrap_or_else(|e| e.into_inner());
    let stored = read_to_change(&sidecar).ok().flatten();
    // A writer that does not know the preset (the tab is gone, or an import) keeps the stored one.
    let preset = meta
        .preset
        .clone()
        .or_else(|| stored.as_ref().and_then(|old| old.preset.clone()));
    // The same for the distro: a writer with no tab (an import) doesn't know where the conversation ran.
    let distro = meta
        .distro
        .clone()
        .or_else(|| stored.as_ref().and_then(|old| old.distro.clone()));
    // And for the own agent it ran as: a writer with no tab, or an event the own agent's tab sent once it no longer ran
    // in front, doesn't know it.
    let own_agent = meta
        .own_agent
        .clone()
        .or_else(|| stored.as_ref().and_then(|old| old.own_agent.clone()));
    let cwd = stored
        .as_ref()
        .map_or(&*meta.cwd, |old| super::import::kept_folder(&old.cwd, meta))
        .to_string();
    let mut out = SessionMeta {
        cwd,
        preset,
        distro,
        own_agent,
        ..meta.clone()
    };
    // A copy carries the time of the event that asked for it, and the conversation may have been written since, to stay
    // its tab's latest (`History::stay_latest`): in one tab the time never goes back.
    if let Some(old) = stored
        .as_ref()
        .filter(|old| !old.tab_id.is_empty() && old.tab_id == meta.tab_id)
    {
        out.updated_ms = old.updated_ms.max(meta.updated_ms);
    }
    // A conversation that ran in a StackADE tab stays StackADE's when a writer with no tab (an import) comes
    // after. A writer with a tab, such as a resume in another tab, takes it.
    if let Some(old) = stored.filter(|old| !old.tab_id.is_empty() && meta.tab_id.is_empty()) {
        out.tab_id = old.tab_id;
        out.client = old.client;
        out.previous_in_tab = old.previous_in_tab;
        out.started_ms = old.started_ms.min(meta.started_ms);
        out.updated_ms = old.updated_ms.max(meta.updated_ms);
    }
    store::write(&sidecar, &out)
}

/// Moves the time in a session's sidecar up to `updated_ms` and keeps all else it says. Does nothing when it has none.
pub fn raise_updated(home: &Path, agent: &str, session_id: &str, updated_ms: u64) -> anyhow::Result<()> {
    let (_, sidecar) = archive_paths(home, agent, session_id);
    let _guard = SIDECARS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut stored) = read_to_change(&sidecar)? else {
        return Ok(());
    };
    stored.updated_ms = stored.updated_ms.max(updated_ms);
    store::write(&sidecar, &stored)
}

/// The session's sidecar, or None when it has none.
pub fn read_meta(home: &Path, agent: &str, session_id: &str) -> anyhow::Result<Option<SessionMeta>> {
    if !super::valid_session_id(session_id) {
        return Ok(None);
    }
    let (_, sidecar) = archive_paths(home, agent, session_id);
    store::read::<SessionMeta>(&sidecar)
}

/// Reads the whole transcript, compresses it, and replaces the archive copy and the sidecar.
/// If the transcript can't be read, returns an error and leaves the old copy as it was.
pub fn copy_transcript(home: &Path, meta: &SessionMeta) -> anyhow::Result<PathBuf> {
    copy_from(home, meta, Path::new(&meta.transcript_path))
}

/// Like `copy_transcript`, but from `source`, which may be a `.jsonl.zst` (decoded first, with the archive's
/// cap). The source is only opened for reading.
pub fn copy_from(home: &Path, meta: &SessionMeta, source: &Path) -> anyhow::Result<PathBuf> {
    copy_bytes(home, meta, &read_source(source)?)
}

/// Compresses `bytes`, a transcript already read, and replaces the archive copy and the sidecar.
pub fn copy_bytes(home: &Path, meta: &SessionMeta, bytes: &[u8]) -> anyhow::Result<PathBuf> {
    let packed = zstd::encode_all(bytes, 3).context("compressing the transcript")?;
    let (archive, _) = archive_paths(home, &meta.agent, &meta.session_id);
    store::write_bytes_atomic(&archive, &packed)?;
    write_meta(home, meta)?;
    // A copy made again is the user's to keep: the conversation is no longer a deleted one.
    clear_tombstone(home, &meta.agent, &meta.session_id);
    Ok(archive)
}

/// One conversation whose copy the user deleted.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Tombstone {
    agent: String,
    session_id: String,
    deleted_at_ms: u64,
}

/// `<home>/history/deleted.json`: the conversations whose copy was deleted, so the importer doesn't copy an
/// unchanged source file back. A conversation leaves the list when a copy of it is made again.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Tombstones {
    #[serde(default)]
    deleted: Vec<Tombstone>,
}

impl store::Versioned for Tombstones {
    const VERSION: u32 = 1;
}

/// One writer at a time: the file is read, changed and written back.
static TOMBSTONES: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn tombstones_path(home: &Path) -> PathBuf {
    paths::history_dir(home).join("deleted.json")
}

fn read_tombstones(home: &Path) -> anyhow::Result<Tombstones> {
    Ok(store::read::<Tombstones>(&tombstones_path(home))?.unwrap_or_default())
}

/// Notes that the session's copy was deleted at `deleted_at_ms`.
pub fn add_tombstone(home: &Path, agent: &str, session_id: &str, deleted_at_ms: u64) -> anyhow::Result<()> {
    let _guard = TOMBSTONES.lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = read_tombstones(home)?;
    doc.deleted
        .retain(|t| !(t.agent == agent && t.session_id == session_id));
    doc.deleted.push(Tombstone {
        agent: agent.into(),
        session_id: session_id.into(),
        deleted_at_ms,
    });
    store::write(&tombstones_path(home), &doc)
}

/// When the session's copy was deleted, or None when it wasn't (or the list can't be read).
pub fn deleted_at(home: &Path, agent: &str, session_id: &str) -> Option<u64> {
    let _guard = TOMBSTONES.lock().unwrap_or_else(|e| e.into_inner());
    match read_tombstones(home) {
        Ok(doc) => doc
            .deleted
            .iter()
            .find(|t| t.agent == agent && t.session_id == session_id)
            .map(|t| t.deleted_at_ms),
        Err(err) => {
            tracing::warn!("the list of deleted conversations could not be read: {err:#}");
            None
        }
    }
}

/// Forgets that the session's copy was deleted. Does nothing when it wasn't.
pub fn clear_tombstone(home: &Path, agent: &str, session_id: &str) {
    let _guard = TOMBSTONES.lock().unwrap_or_else(|e| e.into_inner());
    let result = read_tombstones(home).and_then(|mut doc| {
        let before = doc.deleted.len();
        doc.deleted
            .retain(|t| !(t.agent == agent && t.session_id == session_id));
        if doc.deleted.len() == before {
            return Ok(());
        }
        store::write(&tombstones_path(home), &doc)
    });
    if let Err(err) = result {
        tracing::warn!("the list of deleted conversations could not be updated: {err:#}");
    }
}

/// The bytes of a transcript file; a `.zst` file is decoded. Fails once the file, or what it decodes to, is over
/// `MAX_DECODED_BYTES`: the archive could not be read back past that.
pub fn read_source(source: &Path) -> anyhow::Result<Vec<u8>> {
    read_source_capped(source, MAX_DECODED_BYTES)
}

/// Why `read_source` refused a source before opening it: the file guard refused its path. In the error's chain, so a
/// caller can tell a folder that couldn't be read (worth trying again) from a link it won't follow.
#[derive(Debug)]
pub struct SourceRefused {
    path: std::path::PathBuf,
    pub(crate) why: crate::server::files::LinkRefusal,
}

impl std::fmt::Display for SourceRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.why {
            crate::server::files::LinkRefusal::UnreadableFolder => {
                write!(f, "a folder on the way to {} couldn't be read", self.path.display())
            }
            _ => write!(
                f,
                "{} passes through a link that leads off this PC",
                self.path.display()
            ),
        }
    }
}

impl std::error::Error for SourceRefused {}

/// `read_source` with a different cap. A source path the file guard refuses is an error (`SourceRefused`), and the
/// file is never opened.
pub fn read_source_capped(source: &Path, cap: u64) -> anyhow::Result<Vec<u8>> {
    read_source_walked(source, cap, crate::server::files::link_refusal)
}

/// `read_source_capped`, with the file guard's walk given (the importer's tests swap it).
pub(crate) fn read_source_walked(
    source: &Path,
    cap: u64,
    walk: fn(&Path) -> Option<crate::server::files::LinkRefusal>,
) -> anyhow::Result<Vec<u8>> {
    use std::io::Read;
    // The path came from a hook or a scan (ADR 0008): a link on its way that leads to a network share is refused before
    // `open` would follow it. No system code: the importer records the file and doesn't retry, unless the refusal is a
    // folder on the way that couldn't be read, twice, which may answer later.
    if let Some(why) = walk(source) {
        return Err(SourceRefused {
            path: source.to_path_buf(),
            why,
        }
        .into());
    }
    let reading = || format!("reading {}", source.display());
    let file = std::fs::File::open(source).with_context(reading)?;
    let mut bytes = Vec::new();
    if source.extension().is_some_and(|ext| ext == "zst") {
        zstd::Decoder::new(file)
            .context("starting to decompress the transcript")?
            .take(cap + 1)
            .read_to_end(&mut bytes)
            .with_context(reading)?;
    } else {
        // Before reading any of it: a file this large is not worth the memory.
        let len = file.metadata().with_context(reading)?.len();
        anyhow::ensure!(
            len <= cap,
            "{} is {len} bytes, over the {cap} byte limit",
            source.display()
        );
        file.take(cap + 1).read_to_end(&mut bytes).with_context(reading)?;
    }
    anyhow::ensure!(
        bytes.len() as u64 <= cap,
        "{} is over {cap} bytes decoded",
        source.display()
    );
    Ok(bytes)
}

/// The most a transcript may decode to before StackADE stops reading it.
pub const MAX_DECODED_BYTES: u64 = 200 * 1024 * 1024;

/// The archived transcript as text, or None when the session has no archive. Decodes in a stream and stops
/// with an error once more than `MAX_DECODED_BYTES` has come out. Invalid UTF-8 becomes U+FFFD.
pub fn read_archive(home: &Path, agent: &str, session_id: &str) -> anyhow::Result<Option<String>> {
    read_archive_capped(home, agent, session_id, MAX_DECODED_BYTES)
}

fn read_archive_capped(home: &Path, agent: &str, session_id: &str, cap: u64) -> anyhow::Result<Option<String>> {
    use std::io::Read;
    let (archive, _) = archive_paths(home, agent, session_id);
    let file = match std::fs::File::open(&archive) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err).with_context(|| format!("opening {}", archive.display())),
    };
    let decoder = zstd::Decoder::new(file).context("starting to decompress the archive")?;
    let mut bytes = Vec::new();
    decoder
        .take(cap + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("decompressing {}", archive.display()))?;
    anyhow::ensure!(
        bytes.len() as u64 <= cap,
        "{} is over {} MB decoded",
        archive.display(),
        cap / (1024 * 1024)
    );
    Ok(Some(String::from_utf8(bytes).unwrap_or_else(|e| {
        String::from_utf8_lossy(e.as_bytes()).into_owned()
    })))
}

/// Every readable sidecar in the archive. One that can't be read, or whose id or transcript path fails
/// `sidecar_allowed`, is skipped with a warning, so a rebuild never indexes it. A recognised harness's sidecar (an
/// older StackADE recorded Qwen Code's and Copilot CLI's) needs only a valid id: StackADE reads none of its
/// transcripts, but its pin still keeps its images from retention, and History lists none of its rows.
pub fn read_all_meta(home: &Path) -> Vec<SessionMeta> {
    let mut found = Vec::new();
    let Ok(agents) = std::fs::read_dir(paths::history_dir(home).join("archive")) else {
        return found;
    };
    for agent in agents.flatten() {
        let Ok(files) = std::fs::read_dir(agent.path()) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if !file.file_name().to_string_lossy().ends_with(".meta.json") {
                continue;
            }
            match store::read::<SessionMeta>(&path) {
                Ok(Some(meta))
                    if sidecar_allowed_in(
                        &meta.agent,
                        &meta.transcript_path,
                        &meta.session_id,
                        meta.distro.as_deref(),
                    ) || (crate::agents::recognised::get(&meta.agent).is_some()
                        && valid_session_id(&meta.session_id)) =>
                {
                    found.push(meta)
                }
                Ok(Some(_)) => tracing::warn!(
                    "skipping history sidecar {}: unsafe session id or transcript path",
                    path.display()
                ),
                Ok(None) => {}
                Err(err) => tracing::warn!("skipping history sidecar {}: {err:#}", path.display()),
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::super::SessionMeta;
    use super::*;
    use crate::store;
    use stackade_protocol::history::Client;

    #[test]
    fn read_meta_refuses_an_id_that_is_not_one() {
        let home = tempfile::tempdir().unwrap();
        let (_, sidecar) = archive_paths(home.path(), "claude", "../x");
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        std::fs::write(&sidecar, "{}").unwrap();
        assert!(read_meta(home.path(), "claude", "../x").unwrap().is_none());
    }

    fn meta(id: &str, transcript: &std::path::Path) -> SessionMeta {
        SessionMeta {
            agent: "claude".into(),
            session_id: id.into(),
            tab_id: "t1".into(),
            cwd: "c".into(),
            transcript_path: transcript.to_string_lossy().into_owned(),
            started_ms: 1,
            updated_ms: 2,
            previous_in_tab: None,
            client: Default::default(),
            preset: None,
            distro: None,
            own_agent: None,
        }
    }

    /// #718: moving a sidecar's time up undoes nothing another writer, here an import that knows an earlier start, says
    /// meanwhile.
    #[test]
    fn raising_the_time_keeps_what_another_writer_says_meanwhile() {
        let home = tempfile::tempdir().unwrap();
        let src = home.path().join("s1.jsonl");
        let tab = SessionMeta {
            started_ms: 50,
            updated_ms: 60,
            ..meta("s1", &src)
        };
        write_meta(home.path(), &tab).unwrap();
        let import = SessionMeta {
            tab_id: String::new(),
            started_ms: 10,
            ..tab.clone()
        };
        let to = home.path().to_path_buf();
        let imported = while_changing(move || write_meta(&to, &import).unwrap());
        raise_updated(home.path(), "claude", "s1", 90).unwrap();
        imported();
        let stored = read_meta(home.path(), "claude", "s1").unwrap().unwrap();
        assert_eq!((stored.started_ms, stored.updated_ms), (10, 90));
    }

    #[test]
    fn a_tombstone_is_kept_until_a_copy_is_made_again() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(deleted_at(home.path(), "claude", "s1"), None);
        add_tombstone(home.path(), "claude", "s1", 10).unwrap();
        add_tombstone(home.path(), "codex", "s1", 20).unwrap();
        add_tombstone(home.path(), "claude", "s1", 30).unwrap();
        assert_eq!(deleted_at(home.path(), "claude", "s1"), Some(30));
        assert_eq!(deleted_at(home.path(), "codex", "s1"), Some(20));
        let src = home.path().join("s1.jsonl");
        std::fs::write(&src, b"{\"a\":1}\n").unwrap();
        copy_transcript(home.path(), &meta("s1", &src)).unwrap();
        assert_eq!(deleted_at(home.path(), "claude", "s1"), None);
        assert_eq!(deleted_at(home.path(), "codex", "s1"), Some(20));
    }

    #[test]
    fn copy_round_trips() {
        let home = tempfile::tempdir().unwrap();
        let src = home.path().join("s1.jsonl");
        let bytes = b"{\"a\":1}\n{\"b\":2}\n".repeat(50);
        std::fs::write(&src, &bytes).unwrap();
        let m = meta("s1", &src);
        let archived = copy_transcript(home.path(), &m).unwrap();
        assert_eq!(
            zstd::decode_all(std::fs::File::open(&archived).unwrap()).unwrap(),
            bytes
        );
        let (_, sidecar) = archive_paths(home.path(), "claude", "s1");
        assert_eq!(store::read::<SessionMeta>(&sidecar).unwrap(), Some(m));
    }

    /// A Stop hook copies the transcript at the path the hook reported, with no click: the file is opened only after
    /// the links on its way pass the file guard, so a folder that links to `\\host\share` never makes Windows connect
    /// to that host (ADR 0008). The chain here is one the guard refuses that Windows follows to a local folder. The
    /// importer's and the archive pass's reads go through the same `read_source`.
    #[cfg(windows)]
    #[test]
    fn a_copy_never_opens_the_transcript_through_a_link_the_guard_refuses() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let src = crate::history::refused_link_chain(work.path()).join("s1.jsonl");
        std::fs::write(&src, b"{\"a\":1}\n").unwrap();
        // Windows follows the chain, so without the guard the copy would be made.
        assert!(src.is_file());
        assert!(read_source(&src).is_err());
        assert!(copy_transcript(home.path(), &meta("s1", &src)).is_err());
        let (archive, sidecar) = archive_paths(home.path(), "claude", "s1");
        assert!(!archive.exists() && !sidecar.exists());
    }

    /// #701: a sidecar from before #699 links the recordings its conversation ran in. It opens with all else it says, and
    /// it isn't written for them alone; the next write leaves them out.
    #[test]
    fn a_sidecar_with_links_to_recordings_opens_and_the_next_write_drops_them() {
        let home = tempfile::tempdir().unwrap();
        let (_, sidecar) = archive_paths(home.path(), "claude", "s1");
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        let old = r#"{"version":2,"agent":"claude","session_id":"s1","tab_id":"t1","cwd":"c","transcript_path":"p","started_ms":1,"updated_ms":2,"previous_in_tab":"s0","recordings":[{"file":"t1-1000.cast","first_ms":1000,"last_ms":2000}],"client":"stackade","preset":"deepseek","distro":"Ubuntu","own_agent":{"id":"my-claude","name":"My Claude"}}"#;
        std::fs::write(&sidecar, old).unwrap();
        let got = read_meta(home.path(), "claude", "s1").unwrap().unwrap();
        let want = SessionMeta {
            transcript_path: "p".into(),
            previous_in_tab: Some("s0".into()),
            preset: Some("deepseek".into()),
            distro: Some("Ubuntu".into()),
            own_agent: Some(stackade_protocol::history::OwnAgentRef {
                id: "my-claude".into(),
                name: "My Claude".into(),
            }),
            ..meta("s1", Path::new("p"))
        };
        assert_eq!(got, want);
        assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), old);

        write_meta(home.path(), &got).unwrap();
        assert!(!std::fs::read_to_string(&sidecar).unwrap().contains("recordings"));
        assert_eq!(read_meta(home.path(), "claude", "s1").unwrap(), Some(want));
    }

    #[test]
    fn an_old_sidecar_without_a_client_reads_as_stackade() {
        let home = tempfile::tempdir().unwrap();
        let (_, sidecar) = archive_paths(home.path(), "claude", "s1");
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        std::fs::write(
            &sidecar,
            r#"{"version":2,"agent":"claude","session_id":"s1","tab_id":"t1","cwd":"c","transcript_path":"p","started_ms":1,"updated_ms":2,"previous_in_tab":null,"recordings":[]}"#,
        )
        .unwrap();
        let got = read_meta(home.path(), "claude", "s1").unwrap().unwrap();
        assert_eq!(got.client, Client::Stackade);
    }

    #[test]
    fn an_old_sidecar_without_distro_still_reads() {
        let home = tempfile::tempdir().unwrap();
        let (_, sidecar) = archive_paths(home.path(), "claude", "s1");
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        std::fs::write(
            &sidecar,
            r#"{"version":2,"agent":"claude","session_id":"s1","tab_id":"t1","cwd":"c","transcript_path":"p","started_ms":1,"updated_ms":2,"previous_in_tab":null,"recordings":[],"client":"stackade"}"#,
        )
        .unwrap();
        assert_eq!(read_meta(home.path(), "claude", "s1").unwrap().unwrap().distro, None);
        // A sidecar of a WSL conversation keeps its distro, and a writer that does not know it leaves it.
        let mut wsl = meta("s2", &home.path().join("s2.jsonl"));
        wsl.distro = Some("Ubuntu".into());
        write_meta(home.path(), &wsl).unwrap();
        let mut again = wsl.clone();
        again.distro = None;
        write_meta(home.path(), &again).unwrap();
        let got = read_meta(home.path(), "claude", "s2").unwrap().unwrap();
        assert_eq!(got.distro.as_deref(), Some("Ubuntu"));
        // No distro leaves no key in the file.
        write_meta(home.path(), &meta("s3", &home.path().join("s3.jsonl"))).unwrap();
        let text = std::fs::read_to_string(archive_paths(home.path(), "claude", "s3").1).unwrap();
        assert!(!text.contains("distro"));
    }

    #[test]
    fn a_rebuild_keeps_a_wsl_sidecar_only_with_its_own_distro() {
        let home = tempfile::tempdir().unwrap();
        let unc = |id: &str| format!(r"\\wsl.localhost\Ubuntu\home\u\.claude\projects\p\{id}.jsonl");
        for (id, distro) in [("s1", Some("Ubuntu")), ("s2", None), ("s3", Some("Debian"))] {
            let mut m = meta(id, &home.path().join(format!("{id}.jsonl")));
            m.transcript_path = unc(id);
            m.distro = distro.map(str::to_string);
            write_meta(home.path(), &m).unwrap();
        }
        let kept: Vec<String> = read_all_meta(home.path()).into_iter().map(|m| m.session_id).collect();
        assert_eq!(kept, ["s1"]);
    }

    #[test]
    fn write_meta_keeps_a_stackade_owner() {
        let home = tempfile::tempdir().unwrap();
        let mut owned = meta("s1", &home.path().join("s1.jsonl"));
        owned.started_ms = 5;
        owned.updated_ms = 10;
        write_meta(home.path(), &owned).unwrap();
        let mut imported = owned.clone();
        imported.tab_id = String::new();
        imported.client = Client::Terminal;
        imported.started_ms = 3;
        imported.updated_ms = 20;
        write_meta(home.path(), &imported).unwrap();
        let got = read_meta(home.path(), "claude", "s1").unwrap().unwrap();
        assert_eq!(got.tab_id, "t1");
        assert_eq!(got.client, Client::Stackade);
        assert_eq!(got.updated_ms, 20);
        assert_eq!(got.started_ms, 3);
    }

    #[test]
    fn write_meta_lets_stackade_take_over_an_imported_session() {
        let home = tempfile::tempdir().unwrap();
        let mut imported = meta("s1", &home.path().join("s1.jsonl"));
        imported.tab_id = String::new();
        imported.client = Client::Terminal;
        write_meta(home.path(), &imported).unwrap();
        let owned = meta("s1", &home.path().join("s1.jsonl"));
        write_meta(home.path(), &owned).unwrap();
        let got = read_meta(home.path(), "claude", "s1").unwrap().unwrap();
        assert_eq!(got.tab_id, "t1");
        assert_eq!(got.client, Client::Stackade);
    }

    #[test]
    fn write_meta_lets_a_resume_in_another_tab_take_the_session() {
        let home = tempfile::tempdir().unwrap();
        let owned = meta("s1", &home.path().join("s1.jsonl"));
        write_meta(home.path(), &owned).unwrap();
        let mut resumed = owned.clone();
        resumed.tab_id = "t2".into();
        resumed.previous_in_tab = Some("s0".into());
        write_meta(home.path(), &resumed).unwrap();
        let got = read_meta(home.path(), "claude", "s1").unwrap().unwrap();
        assert_eq!(got.tab_id, "t2");
        assert_eq!(got.previous_in_tab.as_deref(), Some("s0"));
    }

    #[test]
    fn a_version_1_sidecar_is_read_and_upgraded() {
        let home = tempfile::tempdir().unwrap();
        let (_, sidecar) = archive_paths(home.path(), "claude", "s1");
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        std::fs::write(
            &sidecar,
            r#"{"version":1,"agent":"claude","session_id":"s1","tab_id":"t1","cwd":"c","transcript_path":"p","started_ms":1,"updated_ms":2,"previous_in_tab":null}"#,
        )
        .unwrap();
        let got = read_meta(home.path(), "claude", "s1").unwrap().unwrap();
        assert_eq!(got, meta("s1", Path::new("p")));
        let written: serde_json::Value = serde_json::from_slice(&std::fs::read(&sidecar).unwrap()).unwrap();
        assert_eq!(written["version"], 2);
    }

    #[test]
    fn missing_transcript_keeps_the_old_copy() {
        let home = tempfile::tempdir().unwrap();
        let src = home.path().join("s1.jsonl");
        std::fs::write(&src, b"hello\n").unwrap();
        let m = meta("s1", &src);
        let archived = copy_transcript(home.path(), &m).unwrap();
        let before = std::fs::read(&archived).unwrap();
        std::fs::remove_file(&src).unwrap();
        assert!(copy_transcript(home.path(), &m).is_err());
        assert_eq!(std::fs::read(&archived).unwrap(), before);
        let leftovers = std::fs::read_dir(archived.parent().unwrap())
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp"))
            .count();
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn read_archive_round_trips_and_caps() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(read_archive(home.path(), "claude", "s1").unwrap(), None);
        let src = home.path().join("s1.jsonl");
        std::fs::write(
            &src,
            "{\"a\":1}
{\"b\":2}
",
        )
        .unwrap();
        copy_transcript(home.path(), &meta("s1", &src)).unwrap();
        assert_eq!(
            read_archive(home.path(), "claude", "s1").unwrap().as_deref(),
            Some(
                "{\"a\":1}
{\"b\":2}
"
            )
        );
        assert!(read_archive_capped(home.path(), "claude", "s1", 16).unwrap().is_some());
        assert!(read_archive_capped(home.path(), "claude", "s1", 15).is_err());
        let (archive, _) = archive_paths(home.path(), "claude", "s1");
        std::fs::write(&archive, b"not zstd").unwrap();
        assert!(read_archive(home.path(), "claude", "s1").is_err());
    }

    #[test]
    fn read_all_meta_skips_broken_sidecars() {
        let home = tempfile::tempdir().unwrap();
        write_meta(home.path(), &meta("a", &home.path().join("a.jsonl"))).unwrap();
        write_meta(home.path(), &meta("b", &home.path().join("b.jsonl"))).unwrap();
        let (_, broken) = archive_paths(home.path(), "claude", "c");
        std::fs::write(&broken, b"garbage \xff not json").unwrap();
        assert_eq!(read_all_meta(home.path()).len(), 2);
    }

    #[test]
    fn rebuild_skips_unsafe_sidecars() {
        let home = tempfile::tempdir().unwrap();
        let dir = std::path::Path::new(if cfg!(windows) {
            r"C:\Users\u\.claude\p"
        } else {
            "/home/u/.claude/p"
        });
        write_meta(home.path(), &meta("good-1", &dir.join("good-1.jsonl"))).unwrap();
        // Sidecars as something that skipped the hook-time check would have left them.
        write_meta(home.path(), &meta("x; calc", &dir.join("x; calc.jsonl"))).unwrap();
        write_meta(home.path(), &meta("-rf", &dir.join("-rf.jsonl"))).unwrap();
        write_meta(
            home.path(),
            &meta("unc-1", std::path::Path::new(r"\\host\share\unc-1.jsonl")),
        )
        .unwrap();
        write_meta(home.path(), &meta("other-1", &dir.join("elsewhere.jsonl"))).unwrap();
        let ids: Vec<String> = read_all_meta(home.path()).into_iter().map(|m| m.session_id).collect();
        assert_eq!(ids, vec!["good-1".to_string()]);
    }

    /// A recognised harness's sidecar stays on its id alone, whatever its transcript path, so its pin still protects its
    /// images; one whose id is not one is still skipped.
    #[test]
    fn a_recognised_harness_sidecar_is_kept_on_a_valid_id() {
        let home = tempfile::tempdir().unwrap();
        let id = "00000000-0000-4000-8000-000000000001";
        for (agent, id) in [("qwen", id), ("copilot", id), ("copilot", "x; calc")] {
            let mut m = meta(id, std::path::Path::new(r"\\host\share\events.jsonl"));
            m.agent = agent.into();
            write_meta(home.path(), &m).unwrap();
        }
        let mut kept: Vec<(String, String)> = read_all_meta(home.path())
            .into_iter()
            .map(|m| (m.agent, m.session_id))
            .collect();
        kept.sort();
        assert_eq!(kept, [("copilot".into(), id.into()), ("qwen".into(), id.into())]);
    }
}
