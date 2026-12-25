//! What an older Marshell's Doctor left in the Marshell home is deleted when the core starts (#580): the `doctor` folder
//! and each project's `reference-notes.json`, and nothing else. Every home here is a temp folder.

mod common;

use marshell_core::server::{CoreConfig, start};
use std::path::{Path, PathBuf};

/// Starts a core on `home` and stops it. What it deletes is gone once `start` has returned.
async fn start_once(home: &Path) {
    common::tie_children_to_test();
    let core = start(CoreConfig {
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
    .expect("the core starts");
    core.shutdown();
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
            ("doctor/usage.json", r#"{"version":1}"#),
            ("doctor/deep/er/file.txt", "x"),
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
        let out = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// The person's own files, in a folder a link leads to. The names are the ones the core deletes in the home.
const OWN: [(&str, &str); 5] = [
    ("own.txt", "mine"),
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
async fn a_link_inside_the_folder_goes_with_it_and_what_it_leads_to_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, own) = (tmp.path().join("home"), tmp.path().join("own"));
    seed(&own, &OWN);
    seed(&home, &[("doctor/usage.json", "{}"), ("doctor/deep/a.txt", "x")]);
    link_folder(&own, &home.join("doctor/link"));
    link_folder(&own, &home.join("doctor/deep/link"));

    start_once(&home).await;

    assert!(!is_there(&home.join("doctor")), "the Doctor's folder is still there");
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
            eprintln!("skipped: cannot create a file symlink here: {e}");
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
    // The counter in one project, the backup in the next, and neither in the last.
    let held_paths = [home.join("doctor/usage.json"), counter(&home, ONE), backup(&home, TWO)];
    let held = held_paths.clone().map(hold);

    start_once(&home).await;

    assert!(held_paths.iter().all(|path| is_there(path)), "a held file can't go");
    for path in [
        backup(&home, ONE),
        counter(&home, TWO),
        counter(&home, LAST),
        backup(&home, LAST),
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
             tries again: uncategorized error (os error 32)"
        ],
        "one line, with the error and no path"
    );

    drop(held);
    start_once(&home).await;

    assert!(!is_there(&home.join("doctor")), "the next start left the folder");
    assert!(!is_there(&counter(&home, ONE)), "the next start left the counter");
    assert!(!is_there(&backup(&home, TWO)), "the next start left the backup");
    assert_eq!(log.of_the_deletion().len(), 1, "a deletion that works says nothing");
}

#[tokio::test]
async fn a_read_only_file_goes_too() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let files = [
        ("doctor/usage.json", "{}"),
        ("projects/0123456789abcdef/reference-notes.json", "{}"),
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
        ],
    );
    let kept = [("projects/0123456789abcdef/references.json", "{}")];
    seed(&real, &kept);
    link_folder(&real, &home);

    start_once(&home).await;

    assert!(!is_there(&real.join("doctor")), "the Doctor's folder is still there");
    assert!(!is_there(&counter(&real, ONE)), "the counter is still there");
    assert_kept(&real, &kept);
}
