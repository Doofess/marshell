//! What an older Marshell's Doctor left in the Marshell home is deleted when the core starts (#580): the `doctor` folder
//! and each project's `reference-notes.json`, and nothing else. So are the terminal recordings it saved (#699), and
//! the bookmarks in its marks files (#701). Every home here is a temp folder.

mod common;

use marshell_core::server::{CoreConfig, RunningCore, start};
use std::path::{Path, PathBuf};

/// Starts a core on `home` and stops it. What it deletes is gone once `start` has returned.
async fn start_once(home: &Path) {
    start_on(home).await.shutdown();
}

async fn start_on(home: &Path) -> RunningCore {
    common::tie_children_to_test();
    start(CoreConfig {
        home: home.to_path_buf(),
        allowed_origins: vec![],
        programs_dir: None,
        notify: None,
        focus: None,
        notify_paused: Default::default(),
        window_hidden: Default::default(),
        in_front: None,
        import: None,
        default_folder: None,
        dev_build: false,
        dev_scratch_home: false,
    })
    .await
    .expect("the core starts")
}

/// Writes `files` (a path under `dir`, and its text), with the folders they lie in.
fn seed(dir: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

/// Every one of `files` is still under `dir`, byte for byte.
#[track_caller]
fn assert_kept(dir: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let now = std::fs::read(dir.join(path)).unwrap_or_else(|e| panic!("{path} is gone: {e}"));
        assert_eq!(now, text.as_bytes(), "{path} changed");
    }
}

/// Whether anything has this name, a link that leads nowhere included.
fn is_there(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

const ONE: &str = "projects/0123456789abcdef";
const TWO: &str = "projects/fedcba9876543210";

fn counter(home: &Path, project: &str) -> PathBuf {
    home.join(project).join("reference-notes.json")
}

fn backup(home: &Path, project: &str) -> PathBuf {
    home.join(project).join("reference-notes.json.bak")
}

#[tokio::test]
async fn the_doctors_folder_and_the_counters_go_and_everything_else_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    seed(
        &home,
        &[
            ("doctor/last-fix.json", r#"{"version":1}"#),
            ("doctor/last-fix.json.bak", r#"{"version":1}"#),
            ("doctor/usage.json", r#"{"version":1}"#),
            ("doctor/usage.json.bak", r#"{"version":1}"#),
            ("projects/0123456789abcdef/reference-notes.json", r#"{"version":1}"#),
            ("projects/fedcba9876543210/reference-notes.json", r#"{"version":1}"#),
        ],
    );
    let kept = [
        ("projects/0123456789abcdef/references.json", r#"{"version":1,"a":"b"}"#),
        (
            "projects/0123456789abcdef/references.json.bak",
            "{ \"version\": 1 }\r\n",
        ),
        ("projects/fedcba9876543210/references.json", "not even JSON \u{0}"),
        // The names count only where the Doctor and the counter had them.
        ("projects/0123456789abcdef/doctor/usage.json", "a"),
        ("projects/0123456789abcdef/deeper/reference-notes.json", "b"),
        ("projects/reference-notes.json", "c"),
        ("reference-notes.json", "d"),
        ("doctor.txt", "e"),
        ("doctors/usage.json", "f"),
        ("attachments/tab/doctor/image.png", "g"),
    ];
    seed(&home, &kept);

    start_once(&home).await;

    assert!(!is_there(&home.join("doctor")), "the Doctor's folder is still there");
    assert!(!is_there(&counter(&home, ONE)), "the first project's counter is there");
    assert!(!is_there(&counter(&home, TWO)), "the second project's counter is there");
    assert_kept(&home, &kept);
}

/// Where an older Marshell kept its terminal recordings.
const RECORDINGS: &str = "history/recordings";

/// #699: no terminal is recorded any more, and what an older Marshell recorded goes: each form a recording can have on
/// disk, a compression that was cut short included.
#[tokio::test]
async fn the_saved_recordings_go_and_everything_else_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    seed(
        &home,
        &[
            (
                "history/recordings/t0123456789ab-1792486800000.cast",
                "{\"version\":2}\n",
            ),
            ("history/recordings/tba9876543210-1792486800001.cast.zst", "packed"),
            ("history/recordings/tba9876543210-1792486800002.cast.zst.tmp", "half"),
        ],
    );
    let kept = [
        (
            "history/archive/claude/00000000-0000-4000-8000-000000000001.json",
            "{\"version\":2,\"agent\":\"claude\",\"session_id\":\"00000000-0000-4000-8000-000000000001\",\"tab_id\":\
             \"t0123456789ab\",\"cwd\":\"c\",\"transcript_path\":\"p\",\"started_ms\":1,\"updated_ms\":2,\
             \"previous_in_tab\":null,\"recordings\":[{\"file\":\"t0123456789ab-1792486800000.cast\",\"first_ms\":1,\
             \"last_ms\":2}]}",
        ),
        (
            "history/archive/claude/00000000-0000-4000-8000-000000000001.marks.json",
            r#"{"version":1,"name":"Mine","tags":["a"],"pinned":true}"#,
        ),
        // The names count only where the recorder had them.
        ("history/archive/claude/t0123456789ab-1792486800000.cast", "a"),
        ("history/t0123456789ab-1792486800000.cast", "b"),
        ("recordings/t0123456789ab-1792486800000.cast", "c"),
        ("attachments/t0123456789ab/image.png", "d"),
        ("attachments/t0123456789ab/t0123456789ab-1792486800000.cast", "e"),
    ];
    seed(&home, &kept);

    start_once(&home).await;

    assert!(!is_there(&home.join(RECORDINGS)), "the recordings are still there");
    assert_kept(&home, &kept);
}

/// A home can be a folder the person had before: a file the recorder didn't name stays, with the folder it is in, and
/// that is no failure to log.
#[test]
fn a_persons_own_files_beside_the_recordings_stay() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let recordings = [
        ("history/recordings/t000000000001-1792486800001.cast", "a"),
        ("history/recordings/t000000000002-1792486800002.cast.zst", "b"),
    ];
    seed(&home, &recordings);
    let kept = [
        ("history/recordings/demo.cast", "my own asciicast"),
        ("history/recordings/my-demo.cast", "no time"),
        ("history/recordings/demo-1.cast", "a name and a number"),
        ("history/recordings/take-2.cast.zst", "another, packed"),
        ("history/recordings/t000000000001-1792486800001.cast.bak", "a copy"),
        ("history/recordings/t000000000001-1792486800001.cast.txt", "notes"),
        ("history/recordings/t000000000001-1792486800001.gif", "a picture"),
        ("history/recordings/t000000000001-1792486800001", "no ending"),
        ("history/recordings/tab0000000001-17924868000010.cast", "14 digits"),
        ("history/recordings/tab0000000001-179248680000.cast", "12 digits"),
        ("history/recordings/tab000000001-1792486800001.cast", "a short tab id"),
        ("history/recordings/tab00000000012-1792486800001.cast", "a long tab id"),
        ("history/recordings/tAB0000000001-1792486800001.cast", "capitals"),
        ("history/recordings/takeonetwoone-1792486800001.cast", "not hex"),
        ("history/recordings/cab0000000001-1792486800001.cast", "not a tab's id"),
        ("history/recordings/-1792486800001.cast", "no tab"),
        (
            "history/recordings/best/t000000000001-1792486800001.cast",
            "a folder below",
        ),
        (
            "history/recordings/t000000000003-1792486800003.cast/inside.txt",
            "a folder named like one",
        ),
    ];
    seed(&home, &kept);

    let logged = start_in_a_process(tmp.path(), home.to_str().unwrap());

    for (path, _) in recordings {
        assert!(!is_there(&home.join(path)), "{path} is still there");
    }
    assert_kept(&home, &kept);
    assert_eq!(logged, Vec::<String>::new());
}

/// Someone who keeps the recordings on another drive has a link in the folder's place.
#[tokio::test]
async fn a_link_in_the_recordings_place_goes_and_what_it_leads_to_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, own) = (tmp.path().join("home"), tmp.path().join("own"));
    seed(&own, &OWN);
    link_folder(&own, &home.join(RECORDINGS));

    start_once(&home).await;

    assert!(!is_there(&home.join(RECORDINGS)), "the link is still there");
    assert_kept(&own, &OWN);
}

#[tokio::test]
async fn nothing_behind_a_link_in_the_place_of_history_is_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, own) = (tmp.path().join("home"), tmp.path().join("own"));
    let kept = [
        ("recordings/t000000000001-1792486800001.cast", "a"),
        ("recordings/t000000000002-1792486800002.cast.zst", "b"),
    ];
    seed(&own, &kept);
    link_folder(&own, &home.join("history"));

    start_once(&home).await;

    assert!(is_there(&home.join("history")), "the link itself is the person's");
    assert_kept(&own, &kept);
}

#[tokio::test]
async fn a_link_beside_the_recordings_goes_only_from_the_place_of_one() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, own) = (tmp.path().join("home"), tmp.path().join("own"));
    seed(&own, &OWN);
    seed(&home, &[("history/recordings/t000000000001-1792486800001.cast", "a")]);
    link_folder(&own, &home.join("history/recordings/t000000000002-1792486800002.cast"));
    link_folder(&own, &home.join("history/recordings/link"));

    start_once(&home).await;

    assert!(!is_there(
        &home.join("history/recordings/t000000000001-1792486800001.cast")
    ));
    assert!(!is_there(
        &home.join("history/recordings/t000000000002-1792486800002.cast")
    ));
    assert!(
        is_there(&home.join("history/recordings/link")),
        "a link of another name is the person's"
    );
    assert_kept(&own, &OWN);
}

/// The backup folder mirrors the history, so the recordings go there as well, and nothing else does. The storage thread
/// starts after the deletion, so its first pass already finds them gone and copies none again.
#[tokio::test]
async fn the_recordings_go_from_the_backup_folder_too() {
    const ID: &str = "0123456789abcdef0123456789abcdef";
    let tmp = tempfile::tempdir().unwrap();
    let (home, backup) = (tmp.path().join("home"), tmp.path().join("backup"));
    let history = [("history/install-id", ID), ("history/archive/claude/kept.txt", "kept")];
    seed(&home, &history);
    seed(
        &home,
        &[
            (
                "history/recordings/t000000000001-1792486800001.cast.zst",
                "copied before",
            ),
            (
                "history/recordings/t000000000002-1792486800002.cast.zst",
                "not copied yet",
            ),
        ],
    );
    let marker = format!(r#"{{"install_id":"{ID}"}}"#);
    let copies = [
        ("Marshell history/.marshell-backup.json", marker.as_str()),
        ("Marshell history/archive/claude/kept.txt", "kept"),
        ("holiday.jpg", "photo"),
    ];
    seed(&backup, &copies);
    seed(
        &backup,
        &[(
            "Marshell history/recordings/t000000000001-1792486800001.cast.zst",
            "copied before",
        )],
    );
    let settings = marshell_protocol::api::Settings {
        history_backup_dir: Some(backup.to_string_lossy().into_owned()),
        ..Default::default()
    };
    marshell_core::settings::save(&home, &settings).unwrap();

    let core = start_on(&home).await;
    let started = std::time::Instant::now();
    while is_there(&backup.join("Marshell history/recordings")) {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "the backup folder still has the recordings"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    core.shutdown();

    assert!(!is_there(&home.join(RECORDINGS)));
    assert_kept(&home, &history);
    assert_kept(&backup, &copies);
}

const ARCHIVE: &str = "history/archive/claude";

/// A marks file as an older version wrote it, with its bookmarks.
const MARKED: &str = r#"{
  "name": "Fix the retry limit",
  "tags": [
    "Bug",
    "ui"
  ],
  "pinned": true,
  "archived": true,
  "bookmarks": [
    1792486800001,
    1792486800002
  ],
  "version": 1
}"#;

/// `MARKED` without them, which is all that may change.
const UNMARKED: &str = r#"{
  "name": "Fix the retry limit",
  "tags": [
    "Bug",
    "ui"
  ],
  "pinned": true,
  "archived": true,
  "version": 1
}"#;

/// The copy `store::write` kept of the file before its last change: another name, no pin yet, one bookmark.
const EARLIER: &str =
    r#"{"name":"Earlier","tags":["Bug"],"pinned":false,"archived":false,"bookmarks":[7],"version":1}"#;

fn marks_of(home: &Path, id: &str) -> marshell_core::history::marks::Marks {
    marshell_core::history::marks::try_read(home, "claude", id).expect("the marks can be read")
}

/// The name, whether it is pinned, and its tags: what a person noted and keeps.
fn noted(home: &Path, id: &str) -> (Option<String>, bool, Vec<String>) {
    let marks = marks_of(home, id);
    (marks.name, marks.pinned, marks.tags)
}

/// #701, the owner's ruling of 2026-12-26 on #392. The backup beside a marks file is what is read when the file can't be,
/// so it loses its bookmarks too, and nothing else.
#[tokio::test]
async fn the_bookmarks_go_from_a_marks_file_and_its_backup_and_nothing_else_does() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let file = home.join(ARCHIVE).join("one.marks.json");
    let bak = home.join(ARCHIVE).join("one.marks.json.bak");
    seed(
        &home,
        &[
            ("history/archive/claude/one.marks.json", MARKED),
            ("history/archive/claude/one.marks.json.bak", EARLIER),
            ("history/archive/codex/two.marks.json", MARKED),
            // Only the backup is left of this one.
            ("history/archive/qwen/three.marks.json.bak", MARKED),
        ],
    );

    start_once(&home).await;

    assert_eq!(std::fs::read_to_string(&file).unwrap(), UNMARKED);
    assert_kept(
        &home,
        &[
            ("history/archive/codex/two.marks.json", UNMARKED),
            ("history/archive/qwen/three.marks.json.bak", UNMARKED),
        ],
    );
    assert!(!std::fs::read_to_string(&bak).unwrap().contains("bookmarks"));
    let tags = vec!["Bug".to_string(), "ui".to_string()];
    assert_eq!(noted(&home, "one"), (Some("Fix the retry limit".into()), true, tags));
    assert!(marks_of(&home, "one").archived);
    // The backup still does its work, with what it held before.
    std::fs::write(&file, "{ cut short").unwrap();
    assert_eq!(
        noted(&home, "one"),
        (Some("Earlier".into()), false, vec!["Bug".to_string()])
    );
    let names: Vec<_> = std::fs::read_dir(home.join(ARCHIVE))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 2, "no temp file is left: {names:?}");
}

/// Each of the two is judged on its own: one that can't be read, or that a newer version wrote, stays byte for byte, and
/// so does one with no bookmarks to lose. None of it is a failure to log.
#[test]
fn a_marks_file_that_is_not_this_marshells_to_change_stays_as_it_is() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let kept = [
        // As a power cut or a bad disk leaves one.
        (
            "history/archive/claude/cut.marks.json",
            "{\"name\":\"Cut\",\"bookmarks\":[1",
        ),
        ("history/archive/claude/zeros.marks.json", "\0\0\0\0\0\0\0\0"),
        ("history/archive/claude/empty.marks.json", ""),
        (
            "history/archive/claude/odd.marks.json",
            r#"{"name":"Odd","pinned":"yes","bookmarks":[1],"version":1}"#,
        ),
        (
            "history/archive/claude/other.marks.json",
            r#"{"name":"Other","bookmarks":["first turn"],"version":1}"#,
        ),
        ("history/archive/claude/list.marks.json", r#"[{"bookmarks":[1]}]"#),
        (
            "history/archive/claude/newer.marks.json",
            r#"{"name":"Newer","pinned":true,"bookmarks":[1],"version":2}"#,
        ),
        (
            "history/archive/claude/newer.marks.json.bak",
            r#"{"name":"Newer","bookmarks":[1],"version":4294967297}"#,
        ),
        // None to lose: an older version wrote the empty list in every file.
        (
            "history/archive/claude/none.marks.json",
            "{ \"name\": \"None\",\r\n\"bookmarks\": [], \"version\": 1 }",
        ),
        (
            "history/archive/claude/none.marks.json.bak",
            r#"{"pinned":true,"version":1}"#,
        ),
        // Not the names, or the place, of a conversation's marks.
        ("history/archive/claude/my own.marks.json", MARKED),
        ("history/archive/claude/one.marks.json.bak.bak", MARKED),
        ("history/archive/claude/one.marks.json.txt", MARKED),
        ("history/archive/claude/.marks.json", MARKED),
        ("history/archive/claude/.one.marks.json.4242.0.tmp", MARKED),
        ("history/archive/claude/deeper/one.marks.json", MARKED),
        ("history/archive/claude/two.marks.json/inside.txt", MARKED),
        ("history/archive/one.marks.json", MARKED),
        ("history/one.marks.json", MARKED),
        ("archive/claude/one.marks.json", MARKED),
    ];
    seed(&home, &kept);
    // Beside a file that stays, its backup is still Marshell's, and what the person noted is read from it.
    seed(&home, &[("history/archive/claude/cut.marks.json.bak", MARKED)]);

    let logged = start_in_a_process(tmp.path(), home.to_str().unwrap());

    assert_kept(&home, &kept);
    assert_kept(&home, &[("history/archive/claude/cut.marks.json.bak", UNMARKED)]);
    assert_eq!(noted(&home, "cut").0.as_deref(), Some("Fix the retry limit"));
    assert_eq!(logged, Vec::<String>::new());
}

/// The PC went off between the two, or while the second was being written: the first start since goes on from there.
#[tokio::test]
async fn a_start_that_was_cut_short_is_finished_by_the_next() {
    for (file, bak) in [(UNMARKED, MARKED), (MARKED, UNMARKED)] {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        // Half of the temp file a write goes through first. It never had the bookmarks, and it never has the file's name.
        let half = (
            "history/archive/claude/.one.marks.json.bak.4242.0.tmp",
            "{\n  \"name\": \"Fi",
        );
        seed(
            &home,
            &[
                ("history/archive/claude/one.marks.json", file),
                ("history/archive/claude/one.marks.json.bak", bak),
                half,
            ],
        );

        start_once(&home).await;

        assert_kept(
            &home,
            &[
                ("history/archive/claude/one.marks.json", UNMARKED),
                ("history/archive/claude/one.marks.json.bak", UNMARKED),
                half,
            ],
        );
    }
}

/// A marks file is replaced in one step, never written over, which a power cut would leave cut short. Another name of the
/// same file shows it: it still has the old bytes, as the file under the marks file's name is a new one.
#[tokio::test]
async fn a_marks_file_is_replaced_and_never_written_over() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, own) = (tmp.path().join("home"), tmp.path().join("own"));
    let names = ["one.marks.json", "one.marks.json.bak"];
    std::fs::create_dir_all(&own).unwrap();
    for name in names {
        seed(&home.join(ARCHIVE), &[(name, MARKED)]);
        std::fs::hard_link(home.join(ARCHIVE).join(name), own.join(name)).unwrap();
    }

    start_once(&home).await;

    assert_kept(&home.join(ARCHIVE), &names.map(|name| (name, UNMARKED)));
    assert_kept(&own, &names.map(|name| (name, MARKED)));
}

/// A second start finds nothing to do, so no file is written again: the backup folder would copy each one anew.
#[tokio::test]
async fn a_file_without_bookmarks_is_not_written_again() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    seed(&home, &[("history/archive/claude/one.marks.json", UNMARKED)]);
    let file = home.join(ARCHIVE).join("one.marks.json");
    let written = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(written)
        .unwrap();
    let before = std::fs::metadata(&file).unwrap().modified().unwrap();

    start_once(&home).await;

    assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), before);
}

/// As for the recordings: what a link leads to is the person's, wherever on the way to the marks the link is.
#[tokio::test]
async fn marks_files_behind_a_link_stay_as_they_are() {
    // The link's place in the home, and the marks file below it.
    for (link, below) in [
        ("history", "archive/claude/one.marks.json"),
        ("history/archive", "claude/one.marks.json"),
        ("history/archive/claude", "one.marks.json"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (home, own) = (tmp.path().join("home"), tmp.path().join("own"));
        seed(&own, &[(below, MARKED)]);
        link_folder(&own, &home.join(link));
        if link == "history/archive/claude" {
            seed(&home, &[("history/archive/codex/two.marks.json", MARKED)]);
        }

        start_once(&home).await;

        assert_kept(&own, &[(below, MARKED)]);
        assert!(is_there(&home.join(link)), "the link itself is the person's");
        if link == "history/archive/claude" {
            assert_kept(&home, &[("history/archive/codex/two.marks.json", UNMARKED)]);
        }
    }
}

/// A link in a marks file's own place is not Marshell's: it stays with what it leads to, and it isn't a failure to log.
#[test]
fn a_link_in_a_marks_files_place_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, own) = (tmp.path().join("home"), tmp.path().join("own"));
    let kept = [("one.marks.json", MARKED), ("own.txt", "mine")];
    seed(&own, &kept);
    seed(&home, &[("history/archive/claude/two.marks.json", MARKED)]);
    let link = home.join(ARCHIVE).join("one.marks.json");
    link_folder(&own, &link);

    let logged = start_in_a_process(tmp.path(), home.to_str().unwrap());

    let kind = std::fs::symlink_metadata(&link).unwrap().file_type();
    assert!(kind.is_symlink(), "the link itself is the person's");
    assert_kept(&own, &kept);
    assert_kept(&home, &[("history/archive/claude/two.marks.json", UNMARKED)]);
    assert_eq!(logged, Vec::<String>::new());
}

/// A marks file that another program holds can't be replaced: it stays whole, the others lose their bookmarks all the
/// same, and the next start does the rest.
#[cfg(windows)]
#[test]
fn a_marks_file_that_is_held_open_is_left_whole_for_the_next_start() {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let names = [
        "history/archive/claude/a.marks.json",
        "history/archive/claude/a.marks.json.bak",
        "history/archive/claude/b.marks.json",
        "history/archive/codex/c.marks.json",
    ];
    seed(&home, &names.map(|name| (name, MARKED)));
    let held = std::fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(home.join(names[0]))
        .unwrap();

    let logged = start_in_a_process(tmp.path(), home.to_str().unwrap());

    assert_kept(&home, &[(names[0], MARKED)]);
    for name in &names[1..] {
        assert_kept(&home, &[(name, UNMARKED)]);
    }
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert!(
        logged[0].contains("the saved bookmarks could not all be deleted, so the next start tries again"),
        "{logged:?}"
    );
    assert!(!logged[0].contains("marks.json"), "no path in the log: {logged:?}");
    let left = std::fs::read_dir(home.join(ARCHIVE)).unwrap().count();
    assert_eq!(left, 3, "the temp file of the one that failed is gone");

    drop(held);
    assert_eq!(
        start_in_a_process(tmp.path(), home.to_str().unwrap()),
        Vec::<String>::new()
    );
    assert_kept(&home, &[(names[0], UNMARKED)]);
}

/// The backup folder mirrors the marks files too, so its copies lose the bookmarks with the next pass.
#[tokio::test]
async fn the_bookmarks_go_from_the_backup_folder_too() {
    use marshell_core::history::storage::backup::mirror;
    let tmp = tempfile::tempdir().unwrap();
    let (home, backup) = (tmp.path().join("home"), tmp.path().join("backup"));
    std::fs::create_dir(&backup).unwrap();
    seed(
        &home,
        &[
            ("history/archive/claude/one.marks.json", MARKED),
            ("history/archive/claude/one.marks.json.bak", MARKED),
        ],
    );
    let copies = |text| {
        [
            ("Marshell history/archive/claude/one.marks.json", text),
            ("Marshell history/archive/claude/one.marks.json.bak", text),
        ]
    };
    mirror(&home, &backup, std::time::Duration::ZERO).unwrap();
    assert_kept(&backup, &copies(MARKED));

    start_once(&home).await;
    mirror(&home, &backup, std::time::Duration::ZERO).unwrap();

    assert_kept(&backup, &copies(UNMARKED));
}

/// Names the home that `starts_on_the_home_it_is_given` starts a core on.
const CHILD_HOME: &str = "OLD_DATA_TEST_HOME";

/// Not a test of its own: `start_in_a_process` runs it in a process of its own.
#[tokio::test]
#[ignore = "run by the tests that need a process of their own"]
async fn starts_on_the_home_it_is_given() {
    let Ok(home) = std::env::var(CHILD_HOME) else {
        return;
    };
    let log = Log::all();
    start_once(Path::new(&home)).await;
    for line in log.of_the_deletion() {
        println!("\ndeletion: {line}");
    }
}

/// Starts a core on `home` in a process whose current folder is `folder`, and returns the deletion's log lines. A test
/// never changes its own current folder: the others run beside it.
fn start_in_a_process(folder: &Path, home: &str) -> Vec<String> {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "starts_on_the_home_it_is_given", "--nocapture"])
        .current_dir(folder)
        .env(CHILD_HOME, home)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success() && text.contains("1 passed"),
        "{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    text.lines()
        .filter_map(|line| line.strip_prefix("deletion: "))
        .map(str::to_string)
        .collect()
}

/// A home that is no absolute path is looked for from the folder Marshell was started in, which can be any folder of
/// the person's: nothing in it goes, whatever its name.
#[test]
fn a_home_that_is_no_absolute_path_loses_nothing() {
    let own = [
        ("doctor/usage.json", "mine"),
        ("doctor/last-fix.json", "mine"),
        ("projects/0123456789abcdef/reference-notes.json", "mine"),
        ("history/recordings/t000000000001-1792486800001.cast", "mine"),
    ];
    for (home, below) in [("", ""), (".", ""), ("work", "work")] {
        let tmp = tempfile::tempdir().unwrap();
        seed(&tmp.path().join(below), &own);

        start_in_a_process(tmp.path(), home);

        assert_kept(&tmp.path().join(below), &own);
    }
}

/// Only what the Doctor wrote goes. A `doctor` folder that holds anything else is the person's too, so it stays, and
/// that is no failure to log.
#[test]
fn a_persons_own_files_in_a_doctor_folder_stay_with_it() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let four = [
        ("doctor/last-fix.json", "{}"),
        ("doctor/last-fix.json.bak", "{}"),
        ("doctor/usage.json", "{}"),
        ("doctor/usage.json.bak", "{}"),
    ];
    seed(&home, &four);
    let kept = [
        ("doctor/visits.txt", "monday\r\n"),
        ("doctor/usage.json.old", "x"),
        ("doctor/2026/usage.json", "a folder below"),
    ];
    seed(&home, &kept);

    let logged = start_in_a_process(tmp.path(), home.to_str().unwrap());

    for (path, _) in four {
        assert!(!is_there(&home.join(path)), "{path} is still there");
    }
    assert_kept(&home, &kept);
    assert_eq!(logged, Vec::<String>::new());
}

#[tokio::test]
async fn a_counter_in_a_folder_marshell_did_not_name_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let kept = [
        ("projects/website/reference-notes.json", "a"),
        ("projects/website/reference-notes.json.bak", "b"),
        ("projects/0123456789abcde/reference-notes.json", "15 characters"),
        ("projects/0123456789abcdef0/reference-notes.json", "17 characters"),
        ("projects/0123456789abcdeg/reference-notes.json", "not hex"),
    ];
    seed(&home, &kept);
    seed(&home, &[("projects/fedcba9876543210/reference-notes.json", "{}")]);

    start_once(&home).await;

    assert!(!is_there(&counter(&home, TWO)), "Marshell's own is still there");
    assert_kept(&home, &kept);
}

/// The copy the old counter kept of itself holds the same project path and names, so it goes by the same rules.
#[tokio::test]
async fn the_counters_backup_goes_too_and_nothing_else_beside_it() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    seed(
        &home,
        &[
            ("projects/0123456789abcdef/reference-notes.json", "{}"),
            ("projects/0123456789abcdef/reference-notes.json.bak", "{}"),
        ],
    );
    let kept = [
        ("projects/0123456789abcdef/references.json", "{}"),
        ("projects/0123456789abcdef/references.json.bak", "{ }"),
        // What an interrupted write left: named by a pattern, so not one of the names that go.
        ("projects/0123456789abcdef/.reference-notes.json.4242.0.tmp", "{"),
        ("projects/0123456789abcdef/reference-notes.json.bak.bak", "a"),
        ("projects/0123456789abcdef/reference-notes.bak", "b"),
        ("projects/reference-notes.json.bak", "c"),
        ("reference-notes.json.bak", "d"),
    ];
    seed(&home, &kept);

    start_once(&home).await;

    assert!(!is_there(&counter(&home, ONE)), "the counter is still there");
    assert!(!is_there(&backup(&home, ONE)), "its backup is still there");
    assert_kept(&home, &kept);
}

#[tokio::test]
async fn a_backup_whose_counter_is_gone_goes_too() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    seed(&home, &[("projects/0123456789abcdef/reference-notes.json.bak", "{}")]);
    let kept = [("projects/0123456789abcdef/references.json", "{}")];
    seed(&home, &kept);

    start_once(&home).await;

    assert!(!is_there(&backup(&home, ONE)), "the backup is still there");
    assert_kept(&home, &kept);
}

#[tokio::test]
async fn a_link_in_a_backups_place_goes_and_a_folder_named_like_it_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, own) = (tmp.path().join("home"), tmp.path().join("own"));
    seed(&own, &OWN);
    link_folder(&own, &backup(&home, ONE));
    let kept = [(
        "projects/fedcba9876543210/reference-notes.json.bak/inside.txt",
        "a folder",
    )];
    seed(&home, &kept);

    start_once(&home).await;

    assert!(!is_there(&backup(&home, ONE)), "the link is still there");
    assert_kept(&own, &OWN);
    assert_kept(&home, &kept);
}

/// A folder link at `link` to `target`: a junction on Windows, which needs no privilege, so no test skips.
fn link_folder(target: &Path, link: &Path) {
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    #[cfg(windows)]
    {
        // `mklink` takes what follows a forward slash for a switch, unless the path has a space and so gets quotes.
        let backslashes = |path: &Path| path.components().collect::<PathBuf>();
        let out = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(backslashes(link))
            .arg(backslashes(target))
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// The person's own files, in a folder a link leads to. The names are the ones the core deletes in the home.
const OWN: [(&str, &str); 7] = [
    ("own.txt", "mine"),
    ("t000000000001-1792486800001.cast", "my recording"),
    ("t000000000002-1792486800002.cast.zst", "my packed recording"),
    ("usage.json", "mine too"),
    ("reference-notes.json", "my notes"),
    ("reference-notes.json.bak", "my older notes"),
    ("sub/reference-notes.json", "more notes"),
];

#[tokio::test]
async fn a_link_in_the_folders_place_goes_and_what_it_leads_to_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, own) = (tmp.path().join("home"), tmp.path().join("own"));
    seed(&own, &OWN);
    link_folder(&own, &home.join("doctor"));

    start_once(&home).await;

    assert!(!is_there(&home.join("doctor")), "the link is still there");
    assert_kept(&own, &OWN);
}

#[tokio::test]
async fn a_link_that_leads_nowhere_goes_too() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, gone) = (tmp.path().join("home"), tmp.path().join("gone"));
    std::fs::create_dir(&gone).unwrap();
    link_folder(&gone, &home.join("doctor"));
    std::fs::remove_dir(&gone).unwrap();

    start_once(&home).await;

    assert!(!is_there(&home.join("doctor")), "the link is still there");
}

#[tokio::test]
async fn a_link_inside_the_folder_goes_only_from_the_place_of_one_of_its_files() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, own) = (tmp.path().join("home"), tmp.path().join("own"));
    seed(&own, &OWN);
    seed(&home, &[("doctor/last-fix.json", "{}")]);
    link_folder(&own, &home.join("doctor/usage.json"));
    link_folder(&own, &home.join("doctor/link"));

    start_once(&home).await;

    assert!(!is_there(&home.join("doctor/last-fix.json")), "the file is still there");
    assert!(!is_there(&home.join("doctor/usage.json")), "the link is still there");
    assert!(
        is_there(&home.join("doctor/link")),
        "a link of another name is the person's"
    );
    assert_kept(&own, &OWN);
}

#[tokio::test]
async fn nothing_behind_a_link_in_the_place_of_projects_is_touched() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, own) = (tmp.path().join("home"), tmp.path().join("own"));
    seed(&own, &OWN);
    seed(&home, &[("doctor/usage.json", "{}")]);
    link_folder(&own, &home.join("projects"));

    start_once(&home).await;

    assert!(!is_there(&home.join("doctor")), "the Doctor's folder is still there");
    assert!(is_there(&home.join("projects")), "the link itself is the person's");
    assert_kept(&own, &OWN);
}

#[tokio::test]
async fn nothing_behind_a_link_in_the_place_of_a_projects_folder_is_touched() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, own) = (tmp.path().join("home"), tmp.path().join("own"));
    seed(&own, &OWN);
    seed(&home, &[("projects/fedcba9876543210/reference-notes.json", "{}")]);
    link_folder(&own, &home.join(ONE));

    start_once(&home).await;

    assert!(!is_there(&counter(&home, TWO)), "the real project's counter is there");
    assert!(is_there(&home.join(ONE)), "the link itself is the person's");
    assert_kept(&own, &OWN);
}

#[tokio::test]
async fn a_link_in_a_counters_place_goes_and_what_it_leads_to_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, own) = (tmp.path().join("home"), tmp.path().join("own"));
    seed(&own, &OWN);
    link_folder(&own, &counter(&home, ONE));

    start_once(&home).await;

    assert!(!is_there(&counter(&home, ONE)), "the link is still there");
    assert_kept(&own, &OWN);
}

/// Making a file symlink on Windows takes developer mode or an elevated process, so this one says when it can't.
#[tokio::test]
async fn a_file_link_in_either_place_goes_and_what_it_leads_to_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, own) = (tmp.path().join("home"), tmp.path().join("own"));
    seed(&own, &OWN);
    std::fs::create_dir_all(home.join(ONE)).unwrap();
    for link in [home.join("doctor"), counter(&home, ONE)] {
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(own.join("own.txt"), &link);
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(own.join("own.txt"), &link);
        if let Err(e) = made {
            // Straight to the process's stderr: the test harness keeps what `eprintln!` says in a test that passes, and a
            // run where this one was skipped must say so.
            let line = format!("skipped a_file_link_in_either_place: cannot create a file symlink here: {e}\n");
            let _ = std::io::Write::write_all(&mut std::io::stderr(), line.as_bytes());
            return;
        }
    }

    start_once(&home).await;

    assert!(!is_there(&home.join("doctor")), "the link at `doctor` is there");
    assert!(!is_there(&counter(&home, ONE)), "the link at the counter is there");
    assert_kept(&own, &OWN);
}

/// Everything the cores of this test binary log, as it is before the app's log hides paths and names in it.
#[derive(Clone, Default)]
struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Log {
    /// Installed for the whole process: the deletion runs on a thread of its own, which a test's own subscriber misses.
    fn all() -> Log {
        static LOG: std::sync::OnceLock<Log> = std::sync::OnceLock::new();
        LOG.get_or_init(|| {
            let log = Log::default();
            let writer = log.clone();
            let subscriber = tracing_subscriber::fmt()
                .with_ansi(false)
                .without_time()
                .with_writer(move || writer.clone())
                .finish();
            tracing::subscriber::set_global_default(subscriber).unwrap();
            log
        })
        .clone()
    }

    /// The deletion's own lines. Only the test with the held file makes one, so the others may run beside it.
    fn of_the_deletion(&self) -> Vec<String> {
        let text = String::from_utf8(self.0.lock().unwrap().clone()).unwrap();
        text.lines()
            .filter(|line| line.contains("::old_data:"))
            .map(str::to_string)
            .collect()
    }
}

/// Windows weighs the share mode of each open file, whichever process opened it, so this test's own handle holds the
/// file as another program's would. It shares reading only: std's default shares deletion too.
#[cfg(windows)]
#[tokio::test]
async fn a_file_that_is_held_open_is_left_for_the_next_start() {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    let log = Log::all();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    seed(
        &home,
        &[
            ("doctor/usage.json", "{}"),
            ("projects/0123456789abcdef/reference-notes.json", "{}"),
            ("projects/0123456789abcdef/reference-notes.json.bak", "{}"),
            ("projects/fedcba9876543210/reference-notes.json", "{}"),
            ("projects/fedcba9876543210/reference-notes.json.bak", "{}"),
            ("projects/ffffffffffffffff/reference-notes.json", "{}"),
            ("projects/ffffffffffffffff/reference-notes.json.bak", "{}"),
            ("history/recordings/t000000000001-1792486800001.cast", "a"),
            ("history/recordings/t000000000002-1792486800002.cast", "b"),
            ("history/recordings/t000000000003-1792486800003.cast.zst", "c"),
        ],
    );
    const LAST: &str = "projects/ffffffffffffffff";
    let hold = |path: PathBuf| {
        std::fs::File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)
            .unwrap()
    };
    // The counter in one project, the backup in the next, and neither in the last. The middle recording of three.
    let held_paths = [
        home.join("doctor/usage.json"),
        counter(&home, ONE),
        backup(&home, TWO),
        home.join("history/recordings/t000000000002-1792486800002.cast"),
    ];
    let held = held_paths.clone().map(hold);

    start_once(&home).await;

    assert!(held_paths.iter().all(|path| is_there(path)), "a held file can't go");
    for path in [
        backup(&home, ONE),
        counter(&home, TWO),
        counter(&home, LAST),
        backup(&home, LAST),
        home.join("history/recordings/t000000000001-1792486800001.cast"),
        home.join("history/recordings/t000000000003-1792486800003.cast.zst"),
    ] {
        assert!(
            !is_there(&path),
            "what isn't held goes all the same: {}",
            path.display()
        );
    }
    assert_eq!(
        log.of_the_deletion(),
        [
            " WARN marshell_core::server::old_data: the Doctor's old data could not all be deleted, so the next start \
             tries again: uncategorized error (os error 32)",
            " WARN marshell_core::server::old_data: the saved terminal recordings could not all be deleted, so the next \
             start tries again: uncategorized error (os error 32)"
        ],
        "one line for each, with the error and no path"
    );

    drop(held);
    start_once(&home).await;

    assert!(!is_there(&home.join("doctor")), "the next start left the folder");
    assert!(!is_there(&counter(&home, ONE)), "the next start left the counter");
    assert!(!is_there(&backup(&home, TWO)), "the next start left the backup");
    assert!(!is_there(&home.join(RECORDINGS)), "the next start left a recording");
    assert_eq!(log.of_the_deletion().len(), 2, "a deletion that works says nothing");
}

#[tokio::test]
async fn a_read_only_file_goes_too() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let files = [
        ("doctor/usage.json", "{}"),
        ("projects/0123456789abcdef/reference-notes.json", "{}"),
        ("history/recordings/t000000000001-1792486800001.cast", "a"),
    ];
    seed(&home, &files);
    for (path, _) in files {
        let mut read_only = std::fs::metadata(home.join(path)).unwrap().permissions();
        read_only.set_readonly(true);
        std::fs::set_permissions(home.join(path), read_only).unwrap();
    }

    start_once(&home).await;

    assert!(!is_there(&home.join("doctor")), "the Doctor's folder is still there");
    assert!(!is_there(&counter(&home, ONE)), "the counter is still there");
    assert!(!is_there(&home.join(RECORDINGS)), "the recording is still there");
}

/// Neither is what the Doctor wrote, so neither is Marshell's to delete, and leaving them is no failure to log.
#[tokio::test]
async fn a_file_named_doctor_and_a_folder_named_like_the_counter_stay() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let kept = [
        ("doctor", "a file"),
        ("projects/0123456789abcdef/reference-notes.json/inside.txt", "a folder"),
    ];
    seed(&home, &kept);
    seed(&home, &[("projects/fedcba9876543210/reference-notes.json", "{}")]);

    start_once(&home).await;

    assert!(!is_there(&counter(&home, TWO)), "the real counter is still there");
    assert_kept(&home, &kept);
}

#[tokio::test]
async fn a_new_home_gets_nothing_for_this() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");

    start_once(&home).await;

    assert!(home.is_dir(), "the core made its home");
    assert!(!is_there(&home.join("doctor")) && !is_there(&home.join("projects")));
    assert!(!is_there(&home.join(RECORDINGS)));
}

/// Where the home itself lies is the person's choice: a link on the way to it doesn't count.
#[tokio::test]
async fn a_home_that_is_reached_through_a_link_is_cleaned() {
    let tmp = tempfile::tempdir().unwrap();
    let (real, home) = (tmp.path().join("real"), tmp.path().join("home"));
    seed(
        &real,
        &[
            ("doctor/usage.json", "{}"),
            ("projects/0123456789abcdef/reference-notes.json", "{}"),
            ("history/recordings/t000000000001-1792486800001.cast", "a"),
        ],
    );
    let kept = [("projects/0123456789abcdef/references.json", "{}")];
    seed(&real, &kept);
    link_folder(&real, &home);

    start_once(&home).await;

    assert!(!is_there(&real.join("doctor")), "the Doctor's folder is still there");
    assert!(!is_there(&counter(&real, ONE)), "the counter is still there");
    assert!(!is_there(&real.join(RECORDINGS)), "the recording is still there");
    assert_kept(&real, &kept);
}
