//! Where a tab is, for the side pane: the one route Files, Changes, GitHub and search read the tab's directory
//! through. It is the current directory the core keeps for the tab (`SessionInfo::current_dir`, which the registry
//! updates from the shell's and the harness's reports), so a tab with a running process, an ended one that has no
//! session and the shell panel's shell all answer alike, and no reader keeps a copy of its own.
//!
//! The reported text is shown as it was reported. Here it becomes a place this PC may open: a Linux path in a WSL
//! tab is read through its Windows drive (`/mnt/<drive>/…`) or its distro's share, and a place the core must not
//! touch (a network path, a device, a link to one) is refused, never replaced by the launch directory.

use super::AppState;
use super::files::{Installed, installed_distros, links_refused, off_limits_with};
use marshell_protocol::api::SessionInfo;
use std::path::{Path, PathBuf};

/// Where a tab is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Place {
    /// A folder the core may open: the tab's current directory, or the launch directory when the current one is gone
    /// or has no form this PC can open.
    Open {
        /// The folder as this PC opens it.
        dir: PathBuf,
        /// The directory as it was reported, for what the person reads.
        shown: String,
    },
    /// The tab is somewhere the core must not touch: a network or device path, or a link that leads to one.
    Refused { shown: String },
    /// The tab has no directory.
    Nowhere,
}

impl Place {
    /// The folder, when there is one to open.
    pub(super) fn dir(&self) -> Option<&Path> {
        match self {
            Place::Open { dir, .. } => Some(dir),
            _ => None,
        }
    }
}

/// `text` (a directory as a shell reported it) as this PC opens it. A Windows path is its own. A path that starts with
/// a `/` is a Linux path, and belongs to a WSL tab: `/mnt/<drive>/…` opens through its drive, anything else through the
/// tab's distro (`distro`, asked only for such a path). None for a Linux path in any other tab, which names nothing on
/// this PC. It reads the text only.
fn local_form(text: &str, distro: Option<&dyn Fn() -> Option<String>>) -> Option<PathBuf> {
    // `//server/share` is a share spelled with slashes: the guard's to refuse, not a Linux path.
    if !text.starts_with('/') || text.starts_with("//") {
        return Some(PathBuf::from(text));
    }
    let distro = distro?;
    crate::wsl::to_windows("", text).or_else(|| crate::wsl::to_windows(&distro()?, text))
}

/// The place `row` is in: its current directory, else where it started. `wsl` is None for a tab that is not a WSL
/// shell, else it names the distro; `off_limits` says whether a folder may not be touched and `is_dir` whether it is
/// a folder.
fn place_with(
    row: &SessionInfo,
    wsl: Option<&dyn Fn() -> Option<String>>,
    off_limits: &dyn Fn(&Path) -> bool,
    is_dir: &dyn Fn(&Path) -> bool,
) -> Place {
    let current = row.current_dir.as_deref().filter(|dir| !dir.is_empty());
    if let Some(shown) = current
        && let Some(dir) = local_form(shown, wsl).filter(|dir| dir.is_absolute())
    {
        if off_limits(&dir) {
            return Place::Refused {
                shown: shown.to_string(),
            };
        }
        // A folder that is gone leaves the tab where it started.
        if is_dir(&dir) {
            return Place::Open {
                dir,
                shown: shown.to_string(),
            };
        }
    }
    let launch = PathBuf::from(&row.cwd);
    match (row.cwd.is_empty(), off_limits(&launch)) {
        (true, _) => Place::Nowhere,
        (false, true) => Place::Refused { shown: row.cwd.clone() },
        (false, false) => Place::Open {
            dir: launch,
            shown: row.cwd.clone(),
        },
    }
}

/// The place the tab `row` is in. Blocking: it reads the disk, and asks WSL for its distros when the tab is in one.
pub(super) fn place_of(st: &AppState, row: &SessionInfo) -> Place {
    let profile = st
        .profiles_snapshot()
        .profiles
        .into_iter()
        .find(|p| p.id == row.profile_id)
        .filter(|p| matches!(p.family, marshell_protocol::api::ShellFamily::Wsl));
    let distro = || {
        let profile = profile.as_ref()?;
        crate::wsl::distro_of_argv(&profile.command).or_else(crate::wsl::default_distro)
    };
    let installed: Installed = &installed_distros;
    place_with(
        row,
        profile.as_ref().map(|_| &distro as &dyn Fn() -> Option<String>),
        &|dir| off_limits_with(dir, installed, &links_refused),
        &|dir| dir.is_dir(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use marshell_protocol::api::{CommandState, SessionState};

    fn row(cwd: &str, current: Option<&str>) -> SessionInfo {
        SessionInfo {
            tab_id: "t1".into(),
            name: "s1".into(),
            agent: None,
            profile_id: "p".into(),
            cwd: cwd.into(),
            current_dir: current.map(str::to_string),
            project: cwd.into(),
            subfolder: String::new(),
            mode: None,
            state: SessionState::Running,
            command: CommandState::Unknown,
            paused: false,
            foreground: None,
            live: None,
            activity: None,
            status_note: None,
            muted: false,
            elevated: false,
            attention: None,
            stuck: None,
            preset: None,
            ports: Vec::new(),
            script: None,
            setup: None,
            references: None,
            turns: Default::default(),
        }
    }

    /// The guard with these distros installed and no link anywhere, and every absolute path a folder: nothing here
    /// touches a disk or a share.
    fn place(row: &SessionInfo, wsl: Option<&str>, installed: &[&str]) -> Place {
        let list = || installed.iter().map(|d| d.to_string()).collect();
        let distro = || wsl.map(str::to_string);
        place_with(
            row,
            wsl.map(|_| &distro as &dyn Fn() -> Option<String>),
            &|dir| off_limits_with(dir, &list, &|_| false),
            &|_| true,
        )
    }

    fn open(dir: &str, shown: &str) -> Place {
        Place::Open {
            dir: PathBuf::from(dir),
            shown: shown.into(),
        }
    }

    #[test]
    fn a_tab_is_where_it_reported_and_not_where_it_started() {
        let tab = row(r"C:\work", Some(r"C:\work\src"));
        assert_eq!(place(&tab, None, &[]), open(r"C:\work\src", r"C:\work\src"));
    }

    #[test]
    fn a_tab_with_no_current_directory_is_where_it_started() {
        assert_eq!(place(&row(r"C:\work", None), None, &[]), open(r"C:\work", r"C:\work"));
        assert_eq!(
            place(&row(r"C:\work", Some("")), None, &[]),
            open(r"C:\work", r"C:\work")
        );
    }

    #[test]
    fn a_tab_with_no_directory_at_all_is_nowhere() {
        assert_eq!(place(&row("", None), None, &[]), Place::Nowhere);
    }

    #[test]
    fn a_current_directory_that_is_gone_leaves_the_tab_where_it_started() {
        let tab = row(r"C:\work", Some(r"C:\work\deleted"));
        let place = place_with(&tab, None, &|_| false, &|dir| dir == Path::new(r"C:\work"));
        assert_eq!(place, open(r"C:\work", r"C:\work"));
    }

    /// The tab is in a network folder: it is refused as it is, and the launch folder doesn't stand in for it, so
    /// Files and Changes both say the same thing.
    #[test]
    fn a_network_folder_is_refused_and_never_replaced_by_the_launch_folder() {
        for share in [
            r"\\192.0.2.1\share\proj",
            r"\\wsl.localhost.evil\Ubuntu\home",
            r"\\wsl.localhost\NotInstalled\home",
            r"\\?\UNC\wsl.localhost\Ubuntu\home",
            r"\\.\pipe\x",
        ] {
            let tab = row(r"C:\work", Some(share));
            assert_eq!(
                place(&tab, None, &["Ubuntu"]),
                Place::Refused { shown: share.into() },
                "{share}"
            );
        }
    }

    #[test]
    fn a_folder_in_an_installed_distro_is_open_and_in_no_other_is_refused() {
        let share = r"\\wsl.localhost\Ubuntu\home\me\proj";
        let tab = row(r"C:\work", Some(share));
        assert_eq!(place(&tab, None, &["Ubuntu"]), open(share, share));
        assert_eq!(place(&tab, None, &["Debian"]), Place::Refused { shown: share.into() });
        let old = r"\\wsl$\Ubuntu\home\me\proj";
        assert_eq!(place(&row(r"C:\work", Some(old)), None, &["Ubuntu"]), open(old, old));
    }

    #[test]
    fn a_wsl_tabs_mnt_directory_opens_through_its_drive() {
        let tab = row(r"C:\work", Some("/mnt/d/src/my app"));
        // No distro is needed for it, so none is asked.
        let asked = std::cell::Cell::new(false);
        let distro = || {
            asked.set(true);
            Some("Ubuntu".to_string())
        };
        let place = place_with(&tab, Some(&distro), &|_| false, &|_| true);
        assert_eq!(place, open(r"D:\src\my app", "/mnt/d/src/my app"));
        assert!(!asked.get());
    }

    #[test]
    fn a_wsl_tabs_linux_directory_opens_through_its_distros_share() {
        let tab = row(r"C:\work", Some("/home/me/proj"));
        assert_eq!(
            place(&tab, Some("Ubuntu"), &["Ubuntu"]),
            open(r"\\wsl.localhost\Ubuntu\home\me\proj", "/home/me/proj")
        );
        // A distro that isn't installed (the list is empty) is no share to open, and not the launch folder either.
        assert_eq!(
            place(&tab, Some("Ubuntu"), &[]),
            Place::Refused {
                shown: "/home/me/proj".into()
            }
        );
    }

    #[test]
    fn a_linux_directory_in_a_tab_that_is_not_wsl_opens_nothing_on_this_pc() {
        let tab = row(r"C:\work", Some("/home/me/proj"));
        assert_eq!(place(&tab, None, &["Ubuntu"]), open(r"C:\work", r"C:\work"));
    }

    #[test]
    fn a_wsl_tab_whose_distro_cannot_be_named_stays_at_its_launch_folder() {
        let tab = row(r"C:\work", Some("/home/me/proj"));
        let none = || None;
        let place = place_with(&tab, Some(&none), &|_| false, &|_| true);
        assert_eq!(place, open(r"C:\work", r"C:\work"));
    }

    #[test]
    fn a_linux_path_that_steps_up_is_not_opened() {
        let tab = row(r"C:\work", Some("/mnt/c/../Windows"));
        assert_eq!(place(&tab, Some("Ubuntu"), &["Ubuntu"]), open(r"C:\work", r"C:\work"));
    }

    #[test]
    fn a_launch_folder_on_a_share_is_refused() {
        let tab = row(r"\\192.0.2.1\share", None);
        assert_eq!(
            place(&tab, None, &[]),
            Place::Refused {
                shown: r"\\192.0.2.1\share".into()
            }
        );
    }
}
