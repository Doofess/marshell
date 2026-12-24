//! The stand-in harness of the tests that launch one, and what stops it.

use std::path::{Path, PathBuf};

/// The stand-in harness: a copy of fake-agent under a name no real program uses, run by its full path.
pub const STAND_IN: &str = "stand-in-marshell-test.exe";

/// Stops, when dropped, each process whose image is the stand-in at its path, by that process's PID: SCOPE.md's
/// exception of 2026-12-07 has a test stop the stand-in a launcher script runs by PID. Dropped on an unwind too, so a
/// failed assert or unwrap still stops it. Declare it after the stand-in's folder, so it drops first and the folder
/// can go.
pub struct StandInReaper {
    exe: PathBuf,
    /// The exe's file name, lowercase: what `pids_named` narrows by.
    name: String,
}

impl StandInReaper {
    pub fn new(exe: &Path) -> Self {
        Self {
            exe: std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf()),
            name: exe
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default(),
        }
    }

    /// Stops each process whose image is the stand-in at its path, now. Never panics.
    pub fn stop(&self) {
        for pid in pids_named(&self.name) {
            stop_if_image_is(pid, &self.exe);
        }
    }
}

impl Drop for StandInReaper {
    fn drop(&mut self) {
        // Never panics: a panic here, during an unwind, would abort the whole test binary.
        self.stop();
    }
}

/// The PIDs of the processes whose exe file name is `name`, lowercase. Only narrows which processes the reaper opens:
/// whether one is stopped is decided by its full path (`stop_if_image_is`), never by this name.
fn pids_named(name: &str) -> Vec<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    // SAFETY: process id 0 means every process; the result is checked.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    // SAFETY: an all-zero PROCESSENTRY32W is valid (plain integers and arrays).
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut pids = Vec::new();
    // SAFETY: `snap` is a valid snapshot and `entry` has its size set.
    let mut more = unsafe { Process32FirstW(snap, &mut entry) } != 0;
    while more {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        if String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase() == name {
            pids.push(entry.th32ProcessID);
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(snap, &mut entry) } != 0;
    }
    // SAFETY: the snapshot is valid and closed once.
    unsafe { CloseHandle(snap) };
    pids
}

/// Stops the process `pid` if its image is `exe`. The path is read through the same handle that stops it, so a PID
/// reused by another program since the snapshot is never stopped.
fn stop_if_image_is(pid: u32, exe: &Path) {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
        QueryFullProcessImageNameW, TerminateProcess,
    };
    // SAFETY: the result is checked, and the handle is closed below.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, 0, pid) };
    if handle.is_null() {
        return;
    }
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` holds `len` u16s, and the handle has PROCESS_QUERY_LIMITED_INFORMATION.
    let read = unsafe { QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) } != 0;
    if read {
        let image = PathBuf::from(std::ffi::OsString::from_wide(&buf[..len as usize]));
        let image = std::fs::canonicalize(&image).unwrap_or(image);
        if image.to_string_lossy().to_lowercase() == exe.to_string_lossy().to_lowercase() {
            // SAFETY: the handle has PROCESS_TERMINATE.
            unsafe { TerminateProcess(handle, 1) };
        }
    }
    // SAFETY: the handle is valid and closed once.
    unsafe { CloseHandle(handle) };
}
