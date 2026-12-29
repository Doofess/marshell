//! Whether a program file runs on Git for Windows' own runtime, `msys-2.0.dll`: a tool Git Bash brings (`sleep`), never a
//! native Windows program that lies in the same folder (#542).

use crate::lock::Mutex;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// The library every program built for Git Bash links, and no native one does: read on Git for Windows 2.55.0, 242 of the
/// 248 programs in its `usr\bin`, the other six being native.
const RUNTIME: &str = "msys-2.0.dll";

/// Whether the program `file` runs on Git's own runtime. False where the file can't be read: what isn't known to be
/// Git's is named. Each file is read once and its answer kept until StackADE ends, since a command that runs asks every
/// second. Blocking.
pub(crate) fn on_git_runtime(file: &Path) -> bool {
    static KEPT: LazyLock<Kept> = LazyLock::new(Kept::default);
    KEPT.answer(file, |file| links(file, RUNTIME))
}

/// The answers read so far, by file: as many as the programs of a Git install's `usr\bin` that ever ran in front.
#[derive(Default)]
struct Kept(Mutex<HashMap<PathBuf, bool>>);

impl Kept {
    fn answer(&self, file: &Path, read: impl FnOnce(&Path) -> io::Result<bool>) -> bool {
        let kept = self.0.lock().unwrap().get(file).copied();
        // The lock is not held while the file is read.
        kept.unwrap_or_else(|| {
            // A failed read isn't kept: the next reading asks again.
            let Ok(answer) = read(file) else {
                return false;
            };
            self.0.lock().unwrap().insert(file.to_path_buf(), answer);
            answer
        })
    }
}

/// Whether the Windows program `file` links the library `dll` at its start, by its import table (the PE format). An
/// error where it can't be read, or isn't such a program.
fn links(file: &Path, dll: &str) -> io::Result<bool> {
    // More libraries than any real program links: a table without an end is refused here.
    const MOST: u64 = 1024;
    let mut file = File::open(file)?;
    let mut read = |at: u64, len: usize| -> io::Result<Vec<u8>> {
        let mut bytes = vec![0; len];
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(&mut bytes)?;
        Ok(bytes)
    };
    let u16_at = |bytes: &[u8], at: usize| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
    let u32_at = |bytes: &[u8], at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let refused = || io::Error::from(io::ErrorKind::InvalidData);

    let start = u64::from(u32_at(&read(0, 64)?, 60));
    let header = read(start, 24)?;
    if !header.starts_with(b"PE\0\0") {
        return Err(refused());
    }
    let (sections, optional) = (u16_at(&header, 6), u16_at(&header, 20));
    let headers = read(start + 24, optional + 40 * sections)?;
    // Where the optional header's list of tables starts, in a 64-bit and a 32-bit program. The second is the import table.
    let tables = match headers.get(..2) {
        Some([0x0b, 0x02]) => 112,
        Some([0x0b, 0x01]) => 96,
        _ => return Err(refused()),
    };
    if optional < tables + 16 {
        return Err(refused());
    }
    // Where in the file lies what is loaded at `address`, by the section that holds it.
    let place = |address: u32| {
        headers[optional..]
            .as_chunks::<40>()
            .0
            .iter()
            .find_map(|section| {
                let into = address.checked_sub(u32_at(section, 12))?;
                (into < u32_at(section, 16)).then(|| u64::from(u32_at(section, 20)) + u64::from(into))
            })
            .ok_or_else(refused)
    };
    let imports = u32_at(&headers, tables + 8);
    if imports == 0 {
        return Ok(false);
    }
    let imports = place(imports)?;
    for library in 0..MOST {
        let name = u32_at(&read(imports + 20 * library, 20)?, 12);
        if name == 0 {
            return Ok(false);
        }
        let name = match read(place(name)?, dll.len() + 1) {
            // A shorter name at the file's very end leaves too few bytes, and is another library's.
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => continue,
            name => name?,
        };
        if name
            .strip_suffix(&[0])
            .is_some_and(|name| name.eq_ignore_ascii_case(dll.as_bytes()))
        {
            return Ok(true);
        }
    }
    Err(refused())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A native Windows program links Windows' own libraries, and not Git's runtime.
    #[cfg(windows)]
    #[test]
    fn a_native_program_links_windows_own_libraries_and_not_gits_runtime() {
        let native = std::env::current_exe().unwrap();
        assert!(links(&native, "KERNEL32.dll").unwrap());
        assert!(!links(&native, RUNTIME).unwrap());
        assert!(!on_git_runtime(&native));
    }

    /// Git Bash's own tools and its shell run on its runtime; the native helper Git puts beside them doesn't.
    #[cfg(windows)]
    #[test]
    fn git_bashs_own_tools_run_on_its_runtime() {
        let folder = Path::new(r"C:\Program Files\Git\usr\bin");
        if !folder.join("bash.exe").is_file() {
            eprintln!("skipped: Git for Windows not installed");
            return;
        }
        for tool in ["bash.exe", "sleep.exe"] {
            assert!(on_git_runtime(&folder.join(tool)), "{tool}");
        }
        assert!(!on_git_runtime(&folder.join("winpty-agent.exe")));
    }

    /// A file that is no program, is cut off anywhere, or isn't there says nothing, and is not taken for Git's.
    #[test]
    fn a_file_that_cannot_be_read_as_a_program_is_not_taken_for_gits() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("make.exe");
        assert!(links(&file, RUNTIME).is_err());
        let program = program_that_links(&["KERNEL32.dll", "msys-2.0.dll"]);
        std::fs::write(&file, &program).unwrap();
        assert!(links(&file, RUNTIME).unwrap());
        for len in 0..program.len() {
            std::fs::write(&file, &program[..len]).unwrap();
            assert!(!matches!(links(&file, RUNTIME), Ok(true)), "cut to {len} bytes");
        }
        for bytes in [&[0; 4096][..], &[0xff; 4096], b"#!/bin/sh\nexec make \"$@\"\n"] {
            std::fs::write(&file, bytes).unwrap();
            assert!(links(&file, RUNTIME).is_err());
        }
        assert!(!on_git_runtime(&file));
    }

    /// An import table that never ends is refused, not read for ever.
    #[test]
    fn an_import_table_without_an_end_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("make.exe");
        std::fs::write(&file, program_that_links(&["KERNEL32.dll"; 5000])).unwrap();
        assert!(links(&file, RUNTIME).is_err());
    }

    /// An answer is kept, so the file isn't read at every reading of a tab; a failed read isn't, so one bad moment
    /// doesn't decide for good.
    #[test]
    fn an_answer_is_kept_and_a_failed_read_is_not() {
        let kept = Kept::default();
        let file = Path::new("sleep.exe");
        assert!(!kept.answer(file, |_| Err(io::ErrorKind::PermissionDenied.into())));
        assert!(kept.answer(file, |_| Ok(true)));
        assert!(kept.answer(file, |_| panic!("read again")));
        assert!(!kept.answer(Path::new("make.exe"), |_| Ok(false)));
        assert!(!kept.answer(Path::new("make.exe"), |_| panic!("read again")));
    }

    /// The least 64-bit Windows program file with an import table of `dlls`, laid out by the PE format: one section,
    /// loaded at 0x1000 and kept at 0x200, holds the table and then the names.
    fn program_that_links(dlls: &[&str]) -> Vec<u8> {
        const LOADED: u32 = 0x1000;
        const KEPT: usize = 0x200;
        const OPTIONAL: usize = 128;
        let mut section = vec![0u8; 20 * (dlls.len() + 1)];
        for (at, dll) in dlls.iter().enumerate() {
            let name = LOADED + section.len() as u32;
            section[20 * at + 12..][..4].copy_from_slice(&name.to_le_bytes());
            section.extend_from_slice(dll.as_bytes());
            section.push(0);
        }
        let mut file = vec![0u8; KEPT];
        let mut put = |at: usize, bytes: &[u8]| file[at..at + bytes.len()].copy_from_slice(bytes);
        put(0, b"MZ");
        put(60, &64u32.to_le_bytes());
        put(64, b"PE\0\0");
        put(70, &1u16.to_le_bytes());
        put(84, &(OPTIONAL as u16).to_le_bytes());
        put(88, &0x20bu16.to_le_bytes());
        put(88 + 120, &LOADED.to_le_bytes());
        let header = 88 + OPTIONAL;
        put(header + 12, &LOADED.to_le_bytes());
        put(header + 16, &(section.len() as u32).to_le_bytes());
        put(header + 20, &(KEPT as u32).to_le_bytes());
        file.extend_from_slice(&section);
        file
    }
}
