use marshell_protocol::brand;
use std::path::{Path, PathBuf};

/// Root of everything Marshell stores: `$MARSHELL_HOME` if set (tests), else `~/.marshell`.
pub fn home_dir() -> anyhow::Result<PathBuf> {
    if let Some(dir) = std::env::var_os(brand::env_var("HOME")) {
        return Ok(PathBuf::from(dir));
    }
    let home = dirs::home_dir().ok_or_else(|| anyhow::anyhow!("could not find the user's home directory"))?;
    Ok(home.join(brand::HOME_DIR_NAME))
}

/// Where a picture of a page is saved: `$MARSHELL_DOWNLOADS` when set and not empty (tests and live checks),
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

/// Marshell's own default folder: `$MARSHELL_DEFAULT_FOLDER` when set and not empty (live checks), else on Windows
/// `Marshell` at the root of the system drive (`C:\Marshell`: a standard user can make a folder there), else
/// `<home>/Marshell` in the person's home folder. None when there is neither a drive nor a home folder.
pub fn builtin_default_folder() -> Option<PathBuf> {
    builtin_default_folder_from(
        std::env::var_os(brand::env_var("DEFAULT_FOLDER")),
        dirs::home_dir(),
        cfg!(windows).then(|| system_drive_root(std::env::var_os("SystemDrive"))),
    )
}

/// `system_drive` is the root of the system drive, given only where Marshell's folder lies there (Windows).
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

/// `<home>/logs/marshell.log`: the core's own log. Older copies are `marshell.log.1` to `.4`.
pub fn marshell_log(home: &Path) -> PathBuf {
    home.join("logs").join("marshell.log")
}

/// `<home>/logs/crash.log`: one line per panic.
pub fn crash_log(home: &Path) -> PathBuf {
    home.join("logs").join("crash.log")
}

/// `<home>/history`: recordings, the transcript archive and the sessions index.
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

/// `<home>/history/recordings`: one asciicast file per session run, `<tab>-<unix ms>.cast`.
pub fn recordings_dir(home: &Path) -> PathBuf {
    home.join("history").join("recordings")
}

/// `<home>/attachments`: the images saved for a session, one folder per tab.
pub fn attachments_dir(home: &Path) -> PathBuf {
    home.join("attachments")
}

/// `<home>/shell`: the shell integration scripts, owned and rewritten by Marshell.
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

/// `<home>/bin/marshell-hook` (`.exe` on Windows).
pub fn bridge_exe(home: &Path) -> PathBuf {
    bin_dir(home).join(format!("marshell-hook{}", std::env::consts::EXE_SUFFIX))
}

/// `<home>/bin/marshell` (`.exe` on Windows): the command line program.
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

/// `<home>/git-sandbox`: one git folder of Marshell's own per checkout, which the Changes panel runs git
/// against so that no config of the repository is read (spike S15).
pub fn git_sandbox_dir(home: &Path) -> PathBuf {
    home.join("git-sandbox")
}

/// `<home>/gh`: the working folder of every GitHub CLI call, never a checkout. It holds nothing of the user's.
pub fn gh_dir(home: &Path) -> PathBuf {
    home.join("gh")
}

/// `<home>/doctor/last-fix.json`: the last fix the Doctor applied, which "Undo last fix" puts back.
pub fn doctor_last_fix(home: &Path) -> PathBuf {
    home.join("doctor").join("last-fix.json")
}

/// `<home>/doctor/usage.json`: what each CLI's history showed was used, for the Doctor's usage items.
pub fn doctor_usage(home: &Path) -> PathBuf {
    home.join("doctor").join("usage.json")
}

/// `<home>/managed.json`: the config entries Marshell wrote.
pub fn managed_file(home: &Path) -> PathBuf {
    home.join("managed.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downloads_follows_the_override() {
        let over = std::ffi::OsString::from("scratch-downloads");
        assert_eq!(downloads_dir_from(Some(over)), Some(PathBuf::from("scratch-downloads")));
        // Empty or unset: the system's folder, whatever it is.
        assert_eq!(downloads_dir_from(Some("".into())), dirs::download_dir());
        assert_eq!(downloads_dir_from(None), dirs::download_dir());
    }

    #[test]
    fn the_builtin_default_folder_is_the_override_else_the_system_drive_else_home_marshell() {
        let home = PathBuf::from("home-dir");
        let drive = Some(PathBuf::from("S:\\"));
        // The override wins over everything.
        assert_eq!(
            builtin_default_folder_from(Some("D:/x".into()), Some(home.clone()), drive.clone()),
            Some(PathBuf::from("D:/x"))
        );
        // Where there is a system drive, Marshell's folder is at its root, never the home folder's `Marshell`.
        let at_root = PathBuf::from("S:\\").join("Marshell");
        assert_eq!(
            builtin_default_folder_from(Some("".into()), Some(home.clone()), drive.clone()),
            Some(at_root.clone())
        );
        assert_eq!(
            builtin_default_folder_from(None, Some(home.clone()), drive.clone()),
            Some(at_root.clone())
        );
        assert_eq!(builtin_default_folder_from(None, None, drive.clone()), Some(at_root));
        // Nothing points at the home folder's `Marshell`: that folder and its files stay as they are.
        assert_ne!(
            builtin_default_folder_from(None, Some(home.clone()), drive),
            Some(home.join("Marshell"))
        );
        // Elsewhere it is the home folder's `Marshell`.
        let marshell = home.join("Marshell");
        assert_eq!(
            builtin_default_folder_from(None, Some(home.clone()), None),
            Some(marshell.clone())
        );
        assert_eq!(
            builtin_default_folder_from(Some("".into()), Some(home), None),
            Some(marshell)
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

    #[test]
    fn app_record_is_in_bin() {
        let p = app_record(Path::new("/x/.marshell"));
        assert!(p.ends_with("bin/app.json") || p.ends_with(r"bin\app.json"));
    }

    #[test]
    fn endpoint_file_is_under_run() {
        let p = endpoint_file(Path::new("/x/.marshell"));
        assert!(p.ends_with("run/endpoint.json") || p.ends_with("run\\endpoint.json"));
    }
}
