use stackade_protocol::brand;
use std::path::{Path, PathBuf};

/// Root of everything StackADE stores: `$STACKADE_HOME` if set and not empty (tests, and a dev build: `dev_home`), else
/// `~/.stackade`.
pub fn home_dir() -> anyhow::Result<PathBuf> {
    home_dir_from(std::env::var_os(brand::env_var("HOME")), dirs::home_dir())
        .ok_or_else(|| anyhow::anyhow!("could not find the user's home directory"))
}

/// `home_dir` with `$STACKADE_HOME` and the OS's profile passed in.
fn home_dir_from(over: Option<std::ffi::OsString>, user_home: Option<PathBuf>) -> Option<PathBuf> {
    match over.filter(|dir| !dir.is_empty()) {
        Some(dir) => Some(PathBuf::from(dir)),
        None => user_home.map(|home| home.join(brand::HOME_DIR_NAME)),
    }
}

/// The variable that marks a live check, `STACKADE_LIVE_CHECK`: a dev build is in scratch mode only when it is `1`
/// (the owner's ruling of 2026-12-05). `live-check.ps1` sets it. Release builds never read it.
pub fn live_check_var() -> String {
    brand::env_var("LIVE_CHECK")
}

/// Whether this process runs in a live check (`live_check_var` is `1`).
pub fn live_check() -> bool {
    live_check_from(std::env::var(live_check_var()).ok().as_deref())
}

/// `live_check` with the marker's value passed in.
pub fn live_check_from(marker: Option<&str>) -> bool {
    marker.is_some_and(|value| value.trim() == "1")
}

/// The home a dev build (`pnpm tauri dev`) sets for itself and everything it starts, or `None` to leave it be:
/// `~/.stackade-dev`, so a dev run never shares an installed StackADE's home, even when `$STACKADE_HOME` is set. Only
/// in a live check (`live_check`) does a set home win, and only a scratch one (`scratch_home_from`). Without the marker
/// a permanently set `STACKADE_HOME=D:\StackadeData` would make a plain dev run share an installed StackADE's home; and
/// with it, `STACKADE_HOME=~/.stackade` would (#323's review).
pub fn dev_home() -> Option<PathBuf> {
    dev_home_from(std::env::var_os(brand::env_var("HOME")), live_check(), dirs::home_dir())
}

/// `dev_home` with `$STACKADE_HOME`, the live-check marker and the OS's profile passed in.
pub fn dev_home_from(
    over: Option<std::ffi::OsString>,
    live_check: bool,
    user_home: Option<PathBuf>,
) -> Option<PathBuf> {
    if scratch_home_from(over, live_check, user_home.as_deref()) {
        return None;
    }
    user_home.map(|home| home.join(brand::DEV_HOME_DIR_NAME))
}

/// The user profile as the OS reports it (`dirs::home_dir`), which `USERPROFILE` doesn't move.
pub fn os_profile() -> Option<PathBuf> {
    dirs::home_dir()
}

/// The homes under the project's old name. Guard: they are the owner's backup (#722), so no dev build may take one as a
/// scratch home (`scratch_home_from`) or a scratch root (`config::guard`). Nothing reads them.
pub(crate) const OLD_HOME_DIR_NAMES: [&str; 2] = [".marshell", ".marshell-dev"];

/// Whether `$STACKADE_HOME` names a scratch home, as a live check sets it along with every CLI's home variable: in a
/// live check (`live_check`), set, not empty, and neither `~/.stackade` nor the `~/.stackade-dev` a dev build defaults
/// to and hands everything it starts, nor a home under the old name (`OLD_HOME_DIR_NAMES`). Only then does a dev build's fence open the folders the CLI home variables name
/// (`DevFence`, the owner's rulings of 2026-12-05).
pub fn scratch_home() -> bool {
    scratch_home_from(
        std::env::var_os(brand::env_var("HOME")),
        live_check(),
        dirs::home_dir().as_deref(),
    )
}

/// `scratch_home` with `$STACKADE_HOME`, the live-check marker and the OS's profile passed in.
pub fn scratch_home_from(over: Option<std::ffi::OsString>, live_check: bool, os_profile: Option<&Path>) -> bool {
    // Outside a live check no home is scratch, whatever `STACKADE_HOME` says.
    if !live_check {
        return false;
    }
    let Some(home) = over.filter(|home| !home.is_empty()) else {
        return false;
    };
    // With no profile to tell the defaults by, no home counts as scratch: the fence stays closed.
    let Some(profile) = os_profile else {
        return false;
    };
    // By every spelling Windows opens alike, and where a link leads: `C:/Users/me/.stackade-dev` (Git Bash) is the
    // default home, and taking it for scratch would open the real configs the CLI home variables name.
    ![brand::HOME_DIR_NAME, brand::DEV_HOME_DIR_NAME]
        .iter()
        .chain(&OLD_HOME_DIR_NAMES)
        .any(|name| crate::config::guard::same_folder(Path::new(&home), &profile.join(name)))
}

/// Where a picture of a page is saved: `$STACKADE_DOWNLOADS` when set and not empty (tests and live checks),
/// else the person's Downloads folder. `dirs` asks the system for the known folder and doesn't follow `USERPROFILE`.
pub fn downloads_dir() -> Option<PathBuf> {
    downloads_dir_from(std::env::var_os(brand::env_var("DOWNLOADS")))
}

fn downloads_dir_from(over: Option<std::ffi::OsString>) -> Option<PathBuf> {
    match over {
        Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir)),
        _ => dirs::download_dir(),
    }
}

/// StackADE's own default folder: `$STACKADE_DEFAULT_FOLDER` when set and not empty (live checks), else on Windows
/// `StackADE` at the root of the system drive (`C:\StackADE`: a standard user can make a folder there), else
/// `<home>/StackADE` in the person's home folder. None when there is neither a drive nor a home folder.
pub fn builtin_default_folder() -> Option<PathBuf> {
    builtin_default_folder_from(
        std::env::var_os(brand::env_var("DEFAULT_FOLDER")),
        dirs::home_dir(),
        cfg!(windows).then(|| system_drive_root(std::env::var_os("SystemDrive"))),
    )
}

/// `system_drive` is the root of the system drive, given only where StackADE's folder lies there (Windows).
fn builtin_default_folder_from(
    over: Option<std::ffi::OsString>,
    home: Option<PathBuf>,
    system_drive: Option<PathBuf>,
) -> Option<PathBuf> {
    match over {
        Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir)),
        _ => system_drive.or(home).map(|base| base.join(brand::APP_NAME)),
    }
}

/// The root of the system drive from `%SystemDrive%` (`C:`), with its backslash: `C:` alone is the current folder
/// on C, not its root. `C:\` when the variable is missing or empty.
fn system_drive_root(var: Option<std::ffi::OsString>) -> PathBuf {
    let drive = var.map(|v| v.to_string_lossy().trim_end_matches(['\\', '/']).to_owned());
    match drive {
        Some(d) if !d.is_empty() => PathBuf::from(format!("{d}\\")),
        _ => PathBuf::from("C:\\"),
    }
}

/// `<home>/run/endpoint.json`: port + token for the bridge and CLI.
pub fn endpoint_file(home: &Path) -> PathBuf {
    home.join("run").join("endpoint.json")
}

/// `<home>/settings.json`: how the app looks (theme, terminal colours and font).
pub fn settings_file(home: &Path) -> PathBuf {
    home.join("settings.json")
}

/// `<home>/layout.json`: the tabs that were open and how the window was laid out.
pub fn layout_file(home: &Path) -> PathBuf {
    home.join("layout.json")
}

/// `<home>/agents.json`: the agents the person defined themselves.
pub fn agents_file(home: &Path) -> PathBuf {
    home.join("agents.json")
}

/// `<home>/logs/stackade.log`: the core's own log. Older copies are `stackade.log.1` to `.4`.
pub fn stackade_log(home: &Path) -> PathBuf {
    home.join("logs").join("stackade.log")
}

/// `<home>/logs/crash.log`: one line per panic.
pub fn crash_log(home: &Path) -> PathBuf {
    home.join("logs").join("crash.log")
}

/// `<home>/history`: the transcript archive and the sessions index.
pub fn history_dir(home: &Path) -> PathBuf {
    home.join("history")
}

/// `<home>/history/archive`: every agent's transcript copies.
pub fn archive_root(home: &Path) -> PathBuf {
    history_dir(home).join("archive")
}

/// `<home>/logs`: the core's, the crash and the bridge logs.
pub fn logs_dir(home: &Path) -> PathBuf {
    home.join("logs")
}

/// `<home>/history/archive/<agent>`: compressed transcript copies and their sidecars.
pub fn archive_dir(home: &Path, agent: &str) -> PathBuf {
    history_dir(home).join("archive").join(agent)
}

/// `<home>/history/index.sqlite`: the sessions index.
pub fn index_file(home: &Path) -> PathBuf {
    history_dir(home).join("index.sqlite")
}

/// `<home>/history/recordings`: where StackADE recorded terminals until #699, one asciicast file per session run,
/// `<tab>-<unix ms>.cast`. Nothing writes there, and each start deletes what is left (`server::old_data`).
pub fn recordings_dir(home: &Path) -> PathBuf {
    home.join("history").join("recordings")
}

/// `<home>/attachments`: the images saved for a session, one folder per tab.
pub fn attachments_dir(home: &Path) -> PathBuf {
    home.join("attachments")
}

/// `<home>/shell`: the shell integration scripts, owned and rewritten by StackADE.
pub fn shell_dir(home: &Path) -> PathBuf {
    home.join("shell")
}

/// `<home>/bin`: the bridge program the agents' hooks run.
pub fn bin_dir(home: &Path) -> PathBuf {
    home.join("bin")
}

/// `<home>/bin/app.json`: `{ "exe": "<path>" }`, where the app is, for the command line program.
pub fn app_record(home: &Path) -> PathBuf {
    bin_dir(home).join("app.json")
}

/// `<home>/bin/stackade-hook` (`.exe` on Windows).
pub fn bridge_exe(home: &Path) -> PathBuf {
    bin_dir(home).join(format!("stackade-hook{}", std::env::consts::EXE_SUFFIX))
}

/// `<home>/bin/stade` (`.exe` on Windows): the command line program.
pub fn cli_exe(home: &Path) -> PathBuf {
    bin_dir(home).join(format!("{}{}", brand::CLI_BIN, std::env::consts::EXE_SUFFIX))
}

/// `<home>/logs/bridge.log`: one line per bridge failure.
pub fn bridge_log(home: &Path) -> PathBuf {
    home.join("logs").join("bridge.log")
}

/// `<home>/agents/<agent>/statusline-chain.json`: the status line command the bridge forwards to.
pub fn statusline_chain(home: &Path, agent: &str) -> PathBuf {
    home.join("agents").join(agent).join("statusline-chain.json")
}

/// `<home>/snapshots`: `index.json` and one folder of file copies per snapshot.
pub fn snapshots_dir(home: &Path) -> PathBuf {
    home.join("snapshots")
}

/// `<home>/file-history`: `index.json` and one copy of each file a text tab's save replaced.
pub fn file_history_dir(home: &Path) -> PathBuf {
    home.join("file-history")
}

/// `<home>/drafts`: the unsaved edits of text tabs, one file per edited file.
pub fn drafts_dir(home: &Path) -> PathBuf {
    home.join("drafts")
}

/// `<home>/git-sandbox`: one git folder of StackADE's own per checkout, which the Changes panel runs git
/// against so that no config of the repository is read (spike S15).
pub fn git_sandbox_dir(home: &Path) -> PathBuf {
    home.join("git-sandbox")
}

/// `<home>/gh`: the working folder of every GitHub CLI call, never a checkout. It holds nothing of the user's.
pub fn gh_dir(home: &Path) -> PathBuf {
    home.join("gh")
}

/// `<home>/managed.json`: the config entries StackADE wrote.
pub fn managed_file(home: &Path) -> PathBuf {
    home.join("managed.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty `STACKADE_HOME` taken as a home would be the folder StackADE was started from (#580's review).
    #[test]
    fn an_empty_stackade_home_counts_as_not_set() {
        let user = PathBuf::from("user");
        let default = Some(user.join(".stackade"));
        assert_eq!(home_dir_from(Some("".into()), Some(user.clone())), default);
        assert_eq!(home_dir_from(None, Some(user.clone())), default);
        assert_eq!(home_dir_from(Some("".into()), None), None);
        // A set one is taken as it is, a relative one included.
        assert_eq!(home_dir_from(Some("D:/m".into()), None), Some(PathBuf::from("D:/m")));
        assert_eq!(home_dir_from(Some("m".into()), Some(user)), Some(PathBuf::from("m")));
    }

    #[test]
    fn downloads_follows_the_override() {
        let over = std::ffi::OsString::from("scratch-downloads");
        assert_eq!(downloads_dir_from(Some(over)), Some(PathBuf::from("scratch-downloads")));
        // Empty or unset: the system's folder, whatever it is.
        assert_eq!(downloads_dir_from(Some("".into())), dirs::download_dir());
        assert_eq!(downloads_dir_from(None), dirs::download_dir());
    }

    #[test]
    fn the_builtin_default_folder_is_the_override_else_the_system_drive_else_home_stackade() {
        let home = PathBuf::from("home-dir");
        let drive = Some(PathBuf::from("S:\\"));
        // The override wins over everything.
        assert_eq!(
            builtin_default_folder_from(Some("D:/x".into()), Some(home.clone()), drive.clone()),
            Some(PathBuf::from("D:/x"))
        );
        // Where there is a system drive, StackADE's folder is at its root, never the home folder's `StackADE`.
        let at_root = PathBuf::from("S:\\").join("StackADE");
        assert_eq!(
            builtin_default_folder_from(Some("".into()), Some(home.clone()), drive.clone()),
            Some(at_root.clone())
        );
        assert_eq!(
            builtin_default_folder_from(None, Some(home.clone()), drive.clone()),
            Some(at_root.clone())
        );
        assert_eq!(builtin_default_folder_from(None, None, drive.clone()), Some(at_root));
        // Nothing points at the home folder's `StackADE`: that folder and its files stay as they are.
        assert_ne!(
            builtin_default_folder_from(None, Some(home.clone()), drive),
            Some(home.join("StackADE"))
        );
        // Elsewhere it is the home folder's `StackADE`.
        let stackade = home.join("StackADE");
        assert_eq!(
            builtin_default_folder_from(None, Some(home.clone()), None),
            Some(stackade.clone())
        );
        assert_eq!(
            builtin_default_folder_from(Some("".into()), Some(home), None),
            Some(stackade)
        );
        assert_eq!(builtin_default_folder_from(None, None, None), None);
    }

    #[test]
    fn the_system_drive_root_has_its_backslash_and_falls_back_on_c() {
        // `C:` alone means "the current folder on C", so the root needs its backslash.
        assert_eq!(system_drive_root(Some("D:".into())), PathBuf::from("D:\\"));
        assert_eq!(system_drive_root(Some("D:\\".into())), PathBuf::from("D:\\"));
        assert_eq!(system_drive_root(Some("".into())), PathBuf::from("C:\\"));
        assert_eq!(system_drive_root(None), PathBuf::from("C:\\"));
    }

    /// Only `STACKADE_LIVE_CHECK=1` marks a live check (the owner's ruling of 2026-12-05).
    #[test]
    fn only_a_marker_of_1_is_a_live_check() {
        assert!(live_check_from(Some("1")));
        assert!(live_check_from(Some(" 1 ")));
        for other in [None, Some(""), Some("0"), Some("true"), Some("yes")] {
            assert!(!live_check_from(other), "{other:?}");
        }
    }

    /// In a live check (the marker set), a set home wins; outside one, a dev build takes `~/.stackade-dev` whatever
    /// `STACKADE_HOME` says, so a permanently set `STACKADE_HOME` never makes a plain dev run share an installed
    /// StackADE's home (#323's review).
    #[test]
    fn a_dev_build_takes_stackade_dev_unless_a_live_check_sets_a_home() {
        let user = PathBuf::from("user-home");
        let dev = user.join(".stackade-dev");
        for live in [false, true] {
            assert_eq!(dev_home_from(None, live, Some(user.clone())), Some(dev.clone()));
            assert_eq!(
                dev_home_from(Some("".into()), live, Some(user.clone())),
                Some(dev.clone())
            );
            assert_eq!(dev_home_from(None, live, None), None);
        }
        // A live check's scratch home wins: nothing to set.
        assert_eq!(dev_home_from(Some("D:/scratch".into()), true, Some(user.clone())), None);
        // Without the marker, a set home is ignored.
        assert_eq!(dev_home_from(Some(r"D:\x".into()), false, Some(user)), Some(dev));
    }

    /// In a live check a set home wins only when it is a scratch home (`scratch_home_from`): the installed
    /// `~/.stackade`, or the dev `~/.stackade-dev`, by any case or a trailing separator, gives `~/.stackade-dev`, so a
    /// dev app never shares an installed StackADE's home or overwrites its `run/endpoint.json` (#323's review, round 3).
    #[test]
    fn a_live_check_keeps_only_a_scratch_home() {
        let user = PathBuf::from("user-home");
        let dev = user.join(".stackade-dev");
        for name in [".stackade", ".stackade-dev"] {
            let own = user.join(name).to_string_lossy().into_owned();
            let mut spellings = vec![own.clone(), format!("{own}{}", std::path::MAIN_SEPARATOR)];
            if cfg!(windows) {
                spellings.push(own.to_uppercase());
                spellings.push(format!("{}{}", own.to_uppercase(), std::path::MAIN_SEPARATOR));
            }
            for spelt in spellings {
                assert_eq!(
                    dev_home_from(Some(spelt.clone().into()), true, Some(user.clone())),
                    Some(dev.clone()),
                    "{spelt}"
                );
            }
        }
        // A scratch home of its own is still kept.
        assert_eq!(
            dev_home_from(Some("scratch-home".into()), true, Some(user.clone())),
            None
        );
        // With no profile to tell the defaults by, nothing is scratch, and there is no dev home either.
        assert_eq!(dev_home_from(Some("scratch-home".into()), true, None), None);
    }

    /// Only a `STACKADE_HOME` set to a home of its own, in a live check, is a scratch home: not an unset or empty one,
    /// not the `~/.stackade-dev` a dev app hands the programs it starts, nor the real `~/.stackade`, by any spelling,
    /// and none at all without the marker.
    #[test]
    fn only_a_home_of_its_own_is_a_scratch_home() {
        let profile = PathBuf::from("profile");
        let own = |name: &str| Some(profile.join(name).into_os_string());
        assert!(scratch_home_from(Some("scratch-home".into()), true, Some(&profile)));
        assert!(!scratch_home_from(Some("scratch-home".into()), false, Some(&profile)));
        assert!(!scratch_home_from(Some(r"D:\x".into()), false, Some(&profile)));
        assert!(!scratch_home_from(Some("scratch-home".into()), true, None));
        assert!(!scratch_home_from(None, true, Some(&profile)));
        assert!(!scratch_home_from(Some("".into()), true, Some(&profile)));
        assert!(!scratch_home_from(own(".stackade-dev"), true, Some(&profile)));
        assert!(!scratch_home_from(own(".stackade"), true, Some(&profile)));
        let trailing = format!(
            "{}{}",
            profile.join(".stackade-dev").display(),
            std::path::MAIN_SEPARATOR
        );
        assert!(!scratch_home_from(Some(trailing.into()), true, Some(&profile)));
    }

    /// The homes under the old name are the owner's backup (#722): in a live check neither is a scratch home, by any
    /// case or a trailing separator, so a dev build takes `~/.stackade-dev` instead.
    #[test]
    fn a_home_under_the_old_name_is_no_scratch_home() {
        let user = PathBuf::from("user-home");
        // The old names (#722).
        for name in [".marshell", ".marshell-dev"] {
            let old = user.join(name).to_string_lossy().into_owned();
            let mut spellings = vec![old.clone(), format!("{old}{}", std::path::MAIN_SEPARATOR)];
            if cfg!(windows) {
                spellings.push(old.to_uppercase());
            }
            for spelt in spellings {
                assert_eq!(
                    dev_home_from(Some(spelt.clone().into()), true, Some(user.clone())),
                    Some(user.join(".stackade-dev")),
                    "{spelt}"
                );
            }
        }
    }

    /// Every spelling Windows opens as `~/.stackade` or `~/.stackade-dev`, or as a home under the old name (#722), is
    /// no scratch home: forward slashes (Git Bash), the `\\?\` form, a trailing `\.` or space, and a link to one. Were
    /// it scratch, a plain dev run would open what a permanently set `CODEX_HOME` names, the person's real config.
    #[cfg(windows)]
    #[test]
    fn no_spelling_of_the_default_homes_is_a_scratch_home() {
        let dir = tempfile::tempdir().unwrap();
        let tmp = crate::projects::canonical(dir.path());
        let profile = tmp.join("me");
        // The last two are the old names (#722).
        for name in [".stackade", ".stackade-dev", ".marshell", ".marshell-dev"] {
            std::fs::create_dir_all(profile.join(name)).unwrap();
            let own = profile.join(name).to_string_lossy().into_owned();
            for spelt in [
                own.replace('\\', "/"),
                format!(r"\\?\{own}"),
                format!(r"{own}\."),
                format!("{own} "),
                format!("{own}."),
            ] {
                assert!(
                    !scratch_home_from(Some(spelt.clone().into()), true, Some(&profile)),
                    "{spelt}"
                );
            }
            // A junction to the default home is that home.
            let link = tmp.join(format!("link{name}"));
            let made = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&link)
                .arg(profile.join(name))
                .output()
                .is_ok_and(|out| out.status.success());
            if made {
                assert!(
                    !scratch_home_from(Some(link.clone().into()), true, Some(&profile)),
                    "{}",
                    link.display()
                );
            } else {
                eprintln!("skipped the link case: cannot create a junction here");
            }
        }
        // A home of its own still is scratch, whether it exists yet or not, and however it is spelt.
        let scratch = tmp.join("scratch-home");
        assert!(scratch_home_from(Some(scratch.clone().into()), true, Some(&profile)));
        std::fs::create_dir_all(&scratch).unwrap();
        assert!(scratch_home_from(Some(scratch.clone().into()), true, Some(&profile)));
        let slashes = scratch.to_string_lossy().replace('\\', "/");
        assert!(scratch_home_from(Some(slashes.into()), true, Some(&profile)));
        // `.stackade-dev2` beside the default is a home of its own.
        let beside = profile.join(".stackade-dev2");
        assert!(scratch_home_from(Some(beside.into()), true, Some(&profile)));
    }

    #[test]
    fn app_record_is_in_bin() {
        let p = app_record(Path::new("/x/.stackade"));
        assert!(p.ends_with("bin/app.json") || p.ends_with(r"bin\app.json"));
    }

    #[test]
    fn endpoint_file_is_under_run() {
        let p = endpoint_file(Path::new("/x/.stackade"));
        assert!(p.ends_with("run/endpoint.json") || p.ends_with("run\\endpoint.json"));
    }
}
