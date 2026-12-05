//! Checks a folder path the person typed in the launcher: is it a full path, and is a folder there.

use crate::projects;
use marshell_protocol::api::FolderInfo;
use std::path::{Path, PathBuf};

/// Why typed text is not a folder to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderRefusal {
    /// The text is not a full path for this OS (and not `~`), so it only filters the known folders.
    NotFullPath,
    /// A full path, but nothing is there, or what is there is not a folder.
    Missing,
}

/// The home folder for a leading `~` (alone, or followed by `/` or `\`), else the text as it is.
fn expand_tilde(text: &str) -> PathBuf {
    if let Some(rest) = text.strip_prefix('~')
        && (rest.is_empty() || rest.starts_with(['/', '\\']))
        && let Some(home) = dirs::home_dir()
    {
        let rest = rest.trim_start_matches(['/', '\\']);
        return if rest.is_empty() { home } else { home.join(rest) };
    }
    PathBuf::from(text)
}

/// Looks at `raw` as typed: trims it, expands `~`, and answers with the folder's canonical path,
/// name and branch. A path with `..` parts is fine: `canonical` resolves it.
pub fn check(raw: &str) -> Result<FolderInfo, FolderRefusal> {
    let path = expand_tilde(raw.trim());
    if !path.is_absolute() {
        return Err(FolderRefusal::NotFullPath);
    }
    if !path.is_dir() {
        return Err(FolderRefusal::Missing);
    }
    let path = projects::canonical(&path);
    let text = path.to_string_lossy().into_owned();
    Ok(FolderInfo {
        name: path
            .file_name()
            .map_or_else(|| text.clone(), |n| n.to_string_lossy().into_owned()),
        branch: projects::git_branch(&path),
        path: text,
    })
}

/// The start of the name of the file `make_default_folder` writes, and removes again, to know the folder can be
/// written to.
const PROBE_PREFIX: &str = ".marshell-write-probe";

/// A probe file name no other probe shares: two cores starting together would otherwise write and remove the same
/// file, and the one that lost the race would read a folder it can write to as unusable.
fn probe_name() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{PROBE_PREFIX}-{}-{nanos:x}-{n}", std::process::id())
}

/// Removes the probe. A probe that is already gone is fine: it was removed, whoever did it.
fn remove_probe(probe: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(probe) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn probe_writable(dir: &Path, name: &str) -> std::io::Result<()> {
    probe_writable_with(dir, name, remove_probe)
}

/// The write proves the folder takes files. A removal that fails (antivirus holding the new file open gives a sharing
/// violation) is tried once more, then only logged: the folder is writable all the same, and a probe left behind
/// harms nothing.
fn probe_writable_with(dir: &Path, name: &str, remove: impl Fn(&Path) -> std::io::Result<()>) -> std::io::Result<()> {
    let probe = dir.join(name);
    std::fs::write(&probe, b"")?;
    if remove(&probe).is_err()
        && let Err(e) = remove(&probe)
    {
        tracing::warn!("the write probe {} was not removed: {e}", probe.display());
    }
    Ok(())
}

/// Test hook: the folders `make_default_folder` finds unwritable, as a folder an administrator locked is. A test lists a
/// folder of its own, so tests that run together never see each other's.
#[cfg(test)]
pub(crate) static UNWRITABLE: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Makes Marshell's own default folder when it is missing, and writes then removes a probe file in it, so a folder
/// that is there but can't be written to (or can't be made, as at the root of a drive a policy locks) is an error.
/// The caller never calls this for a folder the person chose.
///
/// A folder made here is private to the user (owner ruling of 2026-12-05): on Windows only the user, SYSTEM and
/// Administrators have access, and nothing is inherited from the folder above (at the root of a drive, Authenticated
/// Users may add files); elsewhere the mode is 0700. A folder that is already there is left as it is.
pub fn make_default_folder(dir: &Path) -> std::io::Result<()> {
    create_private_dir(dir)?;
    #[cfg(test)]
    if UNWRITABLE.lock().unwrap().iter().any(|p| p == dir) {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    remove_stale_probes(dir);
    probe_writable(dir, &probe_name())
}

/// Clears the probes an earlier start could not remove (each start's probe has a name of its own, so one left behind
/// is never written over). Only files named `.marshell-write-probe-*`, only in `dir` itself, and only as well as it
/// goes: a probe that is still held stays until the next start.
fn remove_stale_probes(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let stale = format!("{PROBE_PREFIX}-");
    for entry in entries.flatten() {
        let is_probe = entry.file_name().to_string_lossy().starts_with(&stale);
        if is_probe && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = remove_probe(&entry.path());
        }
    }
}

/// Makes `dir` (and the folders above it, as they come) when it is missing. Only `dir` itself is made private.
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match private::create_dir(dir) {
        // Another core made it between the look and now: it is there, which is all that is asked.
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && dir.is_dir() => Ok(()),
        other => other,
    }
}

#[cfg(windows)]
mod private {
    use std::ffi::OsStr;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use std::path::Path;
    use windows_sys::Win32::Foundation::{HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
        s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
    }

    /// The current user's SID as text, from the process token.
    fn current_user_sid() -> io::Result<String> {
        // SAFETY: every out-pointer describes a local that outlives its call; the token handle is owned (and closed)
        // by `OwnedHandle`; the buffer is 8-aligned and sized by the first call; the SID text is freed once.
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let token = OwnedHandle::from_raw_handle(token as RawHandle);
            let mut needed = 0u32;
            GetTokenInformation(
                token.as_raw_handle() as HANDLE,
                TokenUser,
                std::ptr::null_mut(),
                0,
                &mut needed,
            );
            if needed == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
            if GetTokenInformation(
                token.as_raw_handle() as HANDLE,
                TokenUser,
                buf.as_mut_ptr().cast(),
                needed,
                &mut needed,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let user = &*(buf.as_ptr().cast::<TOKEN_USER>());
            let mut text: *mut u16 = std::ptr::null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut len = 0;
            while *text.add(len) != 0 {
                len += 1;
            }
            let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
            LocalFree(text.cast());
            Ok(sid)
        }
    }

    /// Makes `dir` with a protected access list: full control for SYSTEM, Administrators and the current user, which
    /// folders and files inside inherit. The parent must be there.
    pub(super) fn create_dir(dir: &Path) -> io::Result<()> {
        let sddl = wide(format!(
            "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;{})",
            current_user_sid()?
        ));
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: `sddl` is NUL-terminated; revision 1 is SDDL_REVISION_1; the out-pointer is a local.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let path = wide(dir);
        // SAFETY: `path` is NUL-terminated; the attributes outlive the call; the descriptor was allocated by the
        // Convert call with LocalAlloc and is freed once, after the call.
        let made = unsafe { CreateDirectoryW(path.as_ptr(), &attributes) };
        let result = if made == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        };
        unsafe { LocalFree(descriptor) };
        result
    }
}

#[cfg(not(windows))]
mod private {
    use std::io;
    use std::path::Path;

    pub(super) fn create_dir(dir: &Path) -> io::Result<()> {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn making_the_default_folder_makes_it_and_leaves_no_probe() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("a").join("Marshell");
        make_default_folder(&dir).unwrap();
        assert!(dir.is_dir());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        // Again, with the folder there: still fine.
        make_default_folder(&dir).unwrap();
    }

    #[test]
    fn a_default_folder_that_cannot_be_made_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let blocker = tmp.path().join("blocker");
        std::fs::write(&blocker, "a file").unwrap();
        assert!(make_default_folder(&blocker.join("Marshell")).is_err());
        assert!(make_default_folder(&blocker).is_err());
    }

    #[test]
    fn a_default_folder_that_cannot_be_written_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        // A folder where the probe file would go stands in for a folder that takes no new files.
        std::fs::create_dir_all(tmp.path().join("taken")).unwrap();
        assert!(probe_writable(tmp.path(), "taken").is_err());
        assert!(probe_writable(tmp.path(), "free").is_ok());
    }

    /// The folder's access list as SDDL text, read back from the file system.
    #[cfg(windows)]
    fn dacl_text(path: &Path) -> String {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Authorization::{
            ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW, SE_FILE_OBJECT,
        };
        use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is NUL-terminated; every out-pointer is a local; the descriptor and the text are freed once.
        unsafe {
            let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            let code = GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut descriptor,
            );
            assert_eq!(code, 0, "GetNamedSecurityInfoW");
            let mut text: *mut u16 = std::ptr::null_mut();
            let ok = ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                std::ptr::null_mut(),
            );
            assert_ne!(ok, 0, "ConvertSecurityDescriptorToStringSecurityDescriptorW");
            let mut len = 0;
            while *text.add(len) != 0 {
                len += 1;
            }
            let sddl = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
            LocalFree(text.cast());
            LocalFree(descriptor);
            sddl
        }
    }

    /// A folder Marshell makes itself is private to the user (owner ruling of 2026-12-05): the user, SYSTEM and
    /// Administrators, and nothing inherited from the folder above, where Authenticated Users may add files.
    #[cfg(windows)]
    #[test]
    fn a_folder_marshell_makes_is_private_to_the_user() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Marshell");
        make_default_folder(&dir).unwrap();
        let sddl = dacl_text(&dir);
        assert!(sddl.starts_with("D:P"), "not protected from inheritance: {sddl}");
        for group in ["AU", "BU", "WD", "IU"] {
            assert!(!sddl.contains(&format!(";;;{group})")), "{group} in {sddl}");
        }
        assert!(sddl.contains(";;;SY)") && sddl.contains(";;;BA)"), "{sddl}");
        assert_eq!(
            sddl.matches('(').count(),
            3,
            "SYSTEM, Administrators and the user: {sddl}"
        );
    }

    /// A folder that is already there keeps the access list it has: the person or an administrator set it.
    #[cfg(windows)]
    #[test]
    fn a_folder_that_is_already_there_keeps_its_access_list() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Marshell");
        std::fs::create_dir(&dir).unwrap();
        let before = dacl_text(&dir);
        make_default_folder(&dir).unwrap();
        assert_eq!(dacl_text(&dir), before);
    }

    #[test]
    fn two_probes_never_share_a_name() {
        let names: std::collections::HashSet<String> = (0..50).map(|_| probe_name()).collect();
        assert_eq!(names.len(), 50);
        assert!(names.iter().all(|n| n.starts_with(".marshell-write-probe")));
    }

    /// A sharing violation (antivirus holding the new file) fails the removal, never the proof: the write worked.
    #[test]
    fn a_probe_that_was_written_but_cannot_be_removed_still_shows_the_folder_is_writable() {
        let tmp = tempfile::tempdir().unwrap();
        let busy = |_: &Path| -> std::io::Result<()> { Err(std::io::ErrorKind::PermissionDenied.into()) };
        assert!(probe_writable_with(tmp.path(), "held", busy).is_ok());
        // The write still has to work.
        std::fs::create_dir_all(tmp.path().join("taken")).unwrap();
        assert!(probe_writable_with(tmp.path(), "taken", busy).is_err());
    }

    /// A removal that fails once and then works is tried again, so the probe file is not left behind.
    #[test]
    fn a_probe_removal_is_tried_a_second_time() {
        let tmp = tempfile::tempdir().unwrap();
        let tries = std::cell::Cell::new(0);
        let flaky = |p: &Path| -> std::io::Result<()> {
            tries.set(tries.get() + 1);
            if tries.get() == 1 {
                Err(std::io::ErrorKind::PermissionDenied.into())
            } else {
                remove_probe(p)
            }
        };
        probe_writable_with(tmp.path(), "flaky", flaky).unwrap();
        assert_eq!(tries.get(), 2);
        assert!(!tmp.path().join("flaky").exists());
    }

    /// A probe that could not be removed is left behind (a sharing violation); the next start clears it, and only files
    /// with the probe's own name, only in that folder.
    #[test]
    fn a_start_clears_the_stale_probes_an_earlier_start_left_behind() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Marshell");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let stale = [".marshell-write-probe-1-abc-0", ".marshell-write-probe-2-def-7"];
        for name in stale {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        // Not probes: another file, a name that only contains the prefix, the bare prefix, a folder with the prefix,
        // and a stale-looking file one folder down.
        let keep = ["notes.txt", "my.marshell-write-probe-1", ".marshell-write-probe"];
        for name in keep {
            std::fs::write(dir.join(name), b"keep").unwrap();
        }
        std::fs::create_dir_all(dir.join(".marshell-write-probe-dir")).unwrap();
        std::fs::write(dir.join("sub").join(stale[0]), b"keep").unwrap();

        make_default_folder(&dir).unwrap();

        for name in stale {
            assert!(!dir.join(name).exists(), "{name} was not cleared");
        }
        for name in keep {
            assert!(dir.join(name).is_file(), "{name} was removed");
        }
        assert!(dir.join(".marshell-write-probe-dir").is_dir());
        assert!(dir.join("sub").join(stale[0]).is_file());
    }

    #[test]
    fn a_probe_another_core_already_removed_is_not_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(remove_probe(&tmp.path().join("gone")).is_ok());
    }

    fn text(dir: &tempfile::TempDir) -> String {
        dir.path().to_string_lossy().into_owned()
    }

    #[test]
    fn an_existing_folder_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let got = check(&text(&dir)).unwrap();
        assert_eq!(got.path, projects::canonical(dir.path()).to_string_lossy());
        assert_eq!(got.name, dir.path().file_name().unwrap().to_string_lossy().into_owned());
        assert_eq!(got.branch, None);
    }

    #[test]
    fn a_folder_in_git_has_its_branch() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        std::fs::write(dir.path().join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
        assert_eq!(check(&text(&dir)).unwrap().branch.as_deref(), Some("main"));
    }

    #[test]
    fn a_missing_folder_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let nope = dir.path().join("nope");
        assert_eq!(check(&nope.to_string_lossy()), Err(FolderRefusal::Missing));
    }

    #[test]
    fn a_file_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(check(&file.to_string_lossy()), Err(FolderRefusal::Missing));
    }

    #[test]
    fn tilde_is_the_home_folder() {
        let home = projects::canonical(&dirs::home_dir().unwrap())
            .to_string_lossy()
            .into_owned();
        assert_eq!(check("~").unwrap().path, home);
        assert_eq!(check("~/").unwrap().path, home);
        if cfg!(windows) {
            assert_eq!(check("~\\").unwrap().path, home);
        }
    }

    #[test]
    fn a_relative_path_is_not_a_full_path() {
        for raw in ["src", "./x", "", "   "] {
            assert_eq!(check(raw), Err(FolderRefusal::NotFullPath), "{raw:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_rooted_path_without_a_drive_is_not_full_on_windows() {
        for raw in ["/x", "\\x"] {
            assert_eq!(check(raw), Err(FolderRefusal::NotFullPath), "{raw:?}");
        }
    }

    #[test]
    fn surrounding_whitespace_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        assert!(check(&format!("  {}  ", text(&dir))).is_ok());
    }

    #[test]
    fn dot_dot_parts_are_resolved() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("a")).unwrap();
        let raw = Path::new(&text(&dir)).join("a").join("..");
        let got = check(&raw.to_string_lossy()).unwrap();
        assert_eq!(got.path, projects::canonical(dir.path()).to_string_lossy());
    }
}
