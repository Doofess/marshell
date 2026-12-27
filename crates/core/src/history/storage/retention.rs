//! Retention: removes the oldest images once they pass a size or age limit.
//!
//! Only `<home>/attachments/<tab>/*` is ever removed. Transcript copies, sidecars and marks stay. An image of a pinned
//! conversation is never chosen, though it still counts toward the size. Nothing follows a symbolic link or junction.

use super::Open;
use crate::history::{archive, marks};
use crate::paths;
use marshell_protocol::history::{CleanupRun, RetentionLimits};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const GB: u64 = 1024 * 1024 * 1024;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// One image retention may remove.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub path: PathBuf,
    pub bytes: u64,
    /// The file's modified time, unix ms.
    pub at_ms: u64,
    /// The image belongs to a pinned conversation: it counts toward the size and never goes.
    pub protected: bool,
}

/// An image seen in a listing, before the open set and the marks are known.
struct Seen {
    path: PathBuf,
    bytes: u64,
    modified: SystemTime,
    /// The tab whose folder it is in.
    tab: String,
}

pub fn unix_ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Every image that retention may remove, with those of open tabs and those modified within `settle` left out. `open` is
/// asked after the folders are listed, so an image added in between isn't a candidate.
pub fn collect_with(home: &Path, open: &dyn Fn() -> Open, now: SystemTime, settle: Duration) -> Vec<Item> {
    let seen = list_attachments(home);
    let open = open();
    let pinned = pinned_tabs(home);
    seen.into_iter()
        .filter(|file| {
            // A modified time in the future counts as recent.
            now.duration_since(file.modified).is_ok_and(|age| age >= settle) && !open.tabs.contains(&file.tab)
        })
        .map(|file| Item {
            protected: pinned.contains(&file.tab),
            path: file.path,
            bytes: file.bytes,
            at_ms: unix_ms(file.modified),
        })
        .collect()
}

/// `collect_with` for a set already in hand.
pub fn collect(home: &Path, open_tabs: &HashSet<String>, now: SystemTime, settle: Duration) -> Vec<Item> {
    let open = Open {
        tabs: open_tabs.clone(),
    };
    collect_with(home, &move || open.clone(), now, settle)
}

/// A regular file's size and modified time. None for a link, a folder or anything unreadable.
fn regular(path: &Path) -> Option<(u64, SystemTime)> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    // A time that can't be read counts as just now, so the file waits.
    Some((meta.len(), meta.modified().unwrap_or_else(|_| SystemTime::now())))
}

fn list_attachments(home: &Path) -> Vec<Seen> {
    let Ok(tabs) = std::fs::read_dir(paths::attachments_dir(home)) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for tab in tabs.flatten() {
        let Some(tab_name) = tab.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let dir = tab.path();
        if !std::fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        let Ok(files) = std::fs::read_dir(&dir) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if let Some((bytes, modified)) = regular(&path) {
                found.push(Seen {
                    path,
                    bytes,
                    modified,
                    tab: tab_name.clone(),
                });
            }
        }
    }
    found
}

/// The tabs whose conversations are pinned: their images stay.
fn pinned_tabs(home: &Path) -> HashSet<String> {
    let mut tabs = HashSet::new();
    for meta in archive::read_all_meta(home) {
        // Marks that can't be read may say pinned, so the conversation is kept until they can.
        match marks::try_read(home, &meta.agent, &meta.session_id) {
            Ok(marks) if !marks.pinned => continue,
            Ok(_) => {}
            Err(err) => tracing::warn!(
                "keeping the images of {} {}: its marks can't be read: {err:#}",
                meta.agent,
                meta.session_id
            ),
        }
        if !meta.tab_id.is_empty() {
            tabs.insert(meta.tab_id);
        }
    }
    tabs
}

/// The items to remove, as indexes into `items`: first every unprotected item older than the age limit, then,
/// while what is left (protected items included) is over the size limit, the oldest unprotected item left.
pub fn plan(items: &[Item], limits: &RetentionLimits, now_ms: u64) -> Vec<usize> {
    let mut chosen: Vec<usize> = Vec::new();
    let mut taken = vec![false; items.len()];
    if let Some(days) = limits.limit_days {
        let cutoff = now_ms.saturating_sub(u64::from(days) * DAY_MS);
        for (i, item) in items.iter().enumerate() {
            if !item.protected && item.at_ms < cutoff {
                taken[i] = true;
                chosen.push(i);
            }
        }
    }
    if let Some(gb) = limits.limit_gb {
        let limit = u64::from(gb) * GB;
        let mut total: u64 = items
            .iter()
            .enumerate()
            .filter(|(i, _)| !taken[*i])
            .fold(0u64, |sum, (_, item)| sum.saturating_add(item.bytes));
        let mut oldest: Vec<usize> = (0..items.len()).filter(|&i| !taken[i] && !items[i].protected).collect();
        oldest.sort_by_key(|&i| (items[i].at_ms, i));
        for i in oldest {
            if total <= limit {
                break;
            }
            total -= items[i].bytes;
            chosen.push(i);
        }
    }
    chosen
}

/// Removes the chosen files. One that fails is logged and skipped; one already gone is skipped quietly. An
/// tab's folder left empty goes too. Returns what was removed.
pub fn apply(items: &[Item], chosen: &[usize]) -> CleanupRun {
    let (mut files, mut bytes) = (0u32, 0u64);
    for item in chosen.iter().filter_map(|&i| items.get(i)) {
        match std::fs::remove_file(&item.path) {
            Ok(()) => {
                files += 1;
                bytes += item.bytes;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                tracing::warn!("retention could not remove {}: {err}", item.path.display());
                continue;
            }
        }
        remove_empty_tab_folder(&item.path);
    }
    tracing::info!("retention removed {files} files ({bytes} bytes)");
    CleanupRun {
        at_ms: unix_ms(SystemTime::now()),
        files,
        bytes,
    }
}

/// Removes `<home>/attachments/<tab>` when `file` was in it and it is now empty. `remove_dir` fails on a
/// folder with anything in it, so nothing else goes.
fn remove_empty_tab_folder(file: &Path) {
    let Some(folder) = file.parent() else { return };
    let in_attachments = folder
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == "attachments");
    if in_attachments {
        let _ = std::fs::remove_dir(folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::SessionMeta;
    use marshell_protocol::history::Client;
    use std::fs::File;

    const MIB: u64 = 1024 * 1024;

    fn item(name: &str, bytes: u64, at_ms: u64, protected: bool) -> Item {
        Item {
            path: PathBuf::from(name),
            bytes,
            at_ms,
            protected,
        }
    }

    fn limits(gb: Option<u32>, days: Option<u32>) -> RetentionLimits {
        RetentionLimits {
            limit_gb: gb,
            limit_days: days,
        }
    }

    #[test]
    fn age_limit_removes_only_old_unprotected_items() {
        let now = 1_000 * DAY_MS;
        let items = [
            item("old", 1, now - 31 * DAY_MS, false),
            item("old-protected", 1, now - 400 * DAY_MS, true),
            item("recent", 1, now - 29 * DAY_MS, false),
            item("older", 1, now - 90 * DAY_MS, false),
        ];
        assert_eq!(plan(&items, &limits(None, Some(30)), now), vec![0, 3]);
        assert_eq!(plan(&items, &limits(None, Some(365)), now), Vec::<usize>::new());
        assert_eq!(plan(&items, &limits(None, None), now), Vec::<usize>::new());
    }

    #[test]
    fn size_limit_removes_oldest_first_until_under() {
        // Newest listed first, so the order of the list is not the order of removal.
        let items = [
            item("c", 400 * MIB, 3, false),
            item("a", 400 * MIB, 1, false),
            item("b", 400 * MIB, 2, false),
        ];
        assert_eq!(plan(&items, &limits(Some(1), None), 10), vec![1]);
        // 1200 MiB against a 1 GB limit: one file is enough, and nothing is chosen when already under.
        assert!(plan(&items[..2], &limits(Some(1), None), 10).is_empty());
    }

    #[test]
    fn protected_items_count_toward_size_but_stay() {
        let items = [
            item("oldest-protected", 600 * MIB, 1, true),
            item("next", 600 * MIB, 2, false),
            item("newest", 600 * MIB, 3, false),
        ];
        // 1800 MiB: the protected oldest is skipped, "next" goes (1200 MiB left), then "newest" (600 MiB left).
        assert_eq!(plan(&items, &limits(Some(1), None), 10), vec![1, 2]);
        // Items the age pass took no longer count toward the size.
        let now = 100 * DAY_MS;
        let aged = [
            item("aged", 900 * MIB, now - 40 * DAY_MS, false),
            item("kept", 900 * MIB, now - DAY_MS, false),
        ];
        assert_eq!(plan(&aged, &limits(Some(1), Some(30)), now), vec![0]);
    }

    /// Writes `path` with `body` and sets its modified time `age` ago.
    fn write_aged(path: &Path, body: &[u8], age: Duration) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
        let file = File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - age).unwrap();
    }

    const HOUR: Duration = Duration::from_secs(3600);

    fn sidecar(home: &Path, id: &str, tab: &str) {
        let meta = SessionMeta {
            agent: "claude".into(),
            session_id: id.into(),
            tab_id: tab.into(),
            cwd: String::new(),
            // `read_all_meta` drops a sidecar whose transcript path isn't `<absolute>/<id>.jsonl`.
            transcript_path: home.join(format!("{id}.jsonl")).to_string_lossy().into_owned(),
            started_ms: 1,
            updated_ms: 2,
            previous_in_tab: None,
            client: Client::default(),
            preset: None,
            distro: None,
            own_agent: None,
        };
        archive::write_meta(home, &meta).unwrap();
    }

    fn mark(home: &Path, id: &str, pinned: bool) {
        let marks = marks::Marks {
            pinned,
            ..marks::Marks::default()
        };
        marks::write(home, "claude", id, &marks).unwrap();
    }

    /// The image in `tab`'s folder.
    #[track_caller]
    fn image_of<'a>(items: &'a [Item], tab: &str) -> &'a Item {
        items
            .iter()
            .find(|i| i.path.parent().unwrap().ends_with(tab))
            .unwrap_or_else(|| panic!("{tab}'s image was not collected"))
    }

    /// The limits remove images alone (#701): what lies where recordings were is the person's own by then.
    #[test]
    fn collect_takes_images_alone_and_protects_a_pinned_conversations() {
        let home = tempfile::tempdir().unwrap();
        let att = paths::attachments_dir(home.path());
        write_aged(&att.join("tp").join("a.png"), b"pinned", HOUR);
        write_aged(&att.join("tu").join("a.png"), b"png", HOUR);
        write_aged(&att.join("tn").join("a.png"), b"png", HOUR);
        write_aged(
            &paths::recordings_dir(home.path()).join("demo-1000.cast"),
            b"their own",
            HOUR,
        );
        sidecar(home.path(), "s-pinned", "tp");
        mark(home.path(), "s-pinned", true);
        sidecar(home.path(), "s-plain", "tu");
        mark(home.path(), "s-plain", false);

        let items = collect(home.path(), &HashSet::new(), SystemTime::now(), Duration::ZERO);
        assert_eq!(items.len(), 3, "{items:?}");
        assert!(image_of(&items, "tp").protected);
        assert_eq!(image_of(&items, "tp").bytes, 6);
        assert!(!image_of(&items, "tu").protected);
        assert!(!image_of(&items, "tn").protected, "no conversation ran in this tab");
    }

    #[test]
    fn collect_protects_a_conversation_whose_marks_cannot_be_read() {
        let home = tempfile::tempdir().unwrap();
        let att = paths::attachments_dir(home.path());
        for tab in ["tx", "tv", "tm"] {
            write_aged(&att.join(tab).join("a.png"), b"png", HOUR);
        }
        // Marks that are not valid JSON, with no backup to fall back on: they may well say pinned.
        sidecar(home.path(), "s-broken", "tx");
        let path = marks::marks_path(home.path(), "claude", "s-broken");
        std::fs::write(&path, b"{ not json").unwrap();
        // So may the marks a newer version wrote, whatever this one could make of them.
        sidecar(home.path(), "s-newer", "tv");
        let path = marks::marks_path(home.path(), "claude", "s-newer");
        std::fs::write(&path, br#"{"version":2,"pinned":false}"#).unwrap();
        // A conversation with no marks file at all has nothing to protect it.
        sidecar(home.path(), "s-missing", "tm");

        let items = collect(home.path(), &HashSet::new(), SystemTime::now(), Duration::ZERO);
        assert!(image_of(&items, "tx").protected);
        assert!(image_of(&items, "tv").protected);
        assert!(!image_of(&items, "tm").protected);
        let now = unix_ms(SystemTime::now()) + 400 * DAY_MS;
        let chosen = plan(&items, &limits(None, Some(30)), now);
        assert_eq!(chosen.len(), 1, "only the unmarked conversation's image goes");
        assert_eq!(&items[chosen[0]], image_of(&items, "tm"));
    }

    /// A pinned conversation of a recognised harness (an older Marshell recorded Qwen Code's and Copilot CLI's) keeps its
    /// images, though Marshell no longer reads its transcript.
    #[test]
    fn collect_protects_a_recognised_harness_conversation() {
        let home = tempfile::tempdir().unwrap();
        let att = paths::attachments_dir(home.path());
        let qwen = "00000000-0000-4000-8000-000000000001";
        let copilot = "00000000-0000-4000-8000-000000000002";
        let chats = home.path().join(".qwen/projects/p/chats").join(format!("{qwen}.jsonl"));
        let events = home
            .path()
            .join(".copilot/session-state")
            .join(copilot)
            .join("events.jsonl");
        for (agent, id, tab, transcript) in [("qwen", qwen, "tq", chats), ("copilot", copilot, "tc", events)] {
            write_aged(&att.join(tab).join("a.png"), b"png", HOUR);
            let meta = SessionMeta {
                agent: agent.into(),
                session_id: id.into(),
                tab_id: tab.into(),
                cwd: String::new(),
                transcript_path: transcript.to_string_lossy().into_owned(),
                started_ms: 1,
                updated_ms: 2,
                previous_in_tab: None,
                client: Client::default(),
                preset: None,
                distro: None,
                own_agent: None,
            };
            archive::write_meta(home.path(), &meta).unwrap();
            let pinned = marks::Marks {
                pinned: true,
                ..marks::Marks::default()
            };
            marks::write(home.path(), agent, id, &pinned).unwrap();
        }

        let items = collect(home.path(), &HashSet::new(), SystemTime::now(), Duration::ZERO);
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|i| i.protected), "{items:?}");
        let now = unix_ms(SystemTime::now()) + 400 * DAY_MS;
        assert!(plan(&items, &limits(Some(0), Some(1)), now).is_empty());
    }

    #[test]
    fn collect_leaves_out_open_and_recent_files() {
        let home = tempfile::tempdir().unwrap();
        let att = paths::attachments_dir(home.path());
        write_aged(&att.join("open-tab").join("a.png"), b"png", HOUR);
        write_aged(&att.join("gone-tab").join("a.png"), b"png", HOUR);
        write_aged(&att.join("gone-tab").join("b.png"), b"png", Duration::ZERO);
        let tabs: HashSet<String> = ["open-tab".to_owned()].into();
        let items = collect(home.path(), &tabs, SystemTime::now(), Duration::from_secs(10));
        let found: Vec<_> = items.iter().map(|i| i.path.clone()).collect();
        assert_eq!(found, [att.join("gone-tab").join("a.png")]);
    }

    #[test]
    fn collect_asks_for_the_open_set_after_listing_the_folders() {
        let home = tempfile::tempdir().unwrap();
        let att = paths::attachments_dir(home.path());
        let listed = att.join("t1").join("a.png");
        write_aged(&listed, b"listed", HOUR);
        let asked = std::cell::Cell::new(false);
        let late = att.join("t2").join("a.png");
        let items = collect_with(
            home.path(),
            &|| {
                // An image that appears while the set is being taken wasn't listed, so it isn't a candidate.
                write_aged(&late, b"late", HOUR);
                asked.set(true);
                Open::default()
            },
            SystemTime::now(),
            Duration::ZERO,
        );
        assert!(asked.get());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].path, listed);
    }

    #[cfg(unix)]
    #[test]
    fn collect_skips_links() {
        let home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let att = paths::attachments_dir(home.path());
        write_aged(&outside.path().join("x.png"), b"x", HOUR);
        std::fs::create_dir_all(att.join("t1")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("x.png"), att.join("t1").join("x.png")).unwrap();
        std::os::unix::fs::symlink(outside.path(), att.join("t2")).unwrap();
        let items = collect(home.path(), &HashSet::new(), SystemTime::now(), Duration::ZERO);
        assert!(items.is_empty());
    }

    #[test]
    fn apply_skips_a_file_already_gone_and_removes_an_empty_tab_folder() {
        let home = tempfile::tempdir().unwrap();
        let att = paths::attachments_dir(home.path());
        write_aged(&att.join("t1").join("a.png"), b"12345", HOUR);
        write_aged(&att.join("t1").join("b.png"), b"123", HOUR);
        write_aged(&att.join("t2").join("a.png"), b"1", HOUR);
        write_aged(&att.join("t3").join("a.png"), b"kept", HOUR);
        let items = collect(home.path(), &HashSet::new(), SystemTime::now(), Duration::ZERO);
        let index = |tab: &str, name: &str| {
            items
                .iter()
                .position(|i| i.path.ends_with(Path::new(tab).join(name)))
                .unwrap()
        };
        let chosen = [index("t1", "a.png"), index("t1", "b.png"), index("t2", "a.png")];
        // One of them goes before apply gets to it.
        std::fs::remove_file(&items[chosen[2]].path).unwrap();
        let run = apply(&items, &chosen);
        assert_eq!((run.files, run.bytes), (2, 8));
        assert!(!att.join("t1").exists(), "the emptied tab folder goes");
        assert!(!att.join("t2").exists(), "a folder emptied by someone else goes too");
        assert!(att.join("t3").join("a.png").exists());
    }

    #[test]
    fn apply_keeps_a_tab_folder_that_still_holds_a_file() {
        let home = tempfile::tempdir().unwrap();
        let att = paths::attachments_dir(home.path());
        write_aged(&att.join("t1").join("a.png"), b"1", HOUR);
        write_aged(&att.join("t1").join("b.png"), b"1", HOUR);
        let items = collect(home.path(), &HashSet::new(), SystemTime::now(), Duration::ZERO);
        let a = items.iter().position(|i| i.path.ends_with("a.png")).unwrap();
        let run = apply(&items, &[a]);
        assert_eq!(run.files, 1);
        assert!(att.join("t1").join("b.png").exists());
    }
}
