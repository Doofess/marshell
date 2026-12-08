//! Whether a host name a shell reports (the host of an OSC 7 `file://` URI) is this PC.

use std::sync::OnceLock;

/// True for no host, `localhost`, and each name this PC goes by, in any ASCII case: shells write the one they know
/// (PowerShell the NetBIOS name, Git Bash and WSL the DNS host name).
pub(crate) fn is_this_pc(host: &str) -> bool {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    host.is_empty()
        || host.eq_ignore_ascii_case("localhost")
        || NAMES
            .get_or_init(names)
            .iter()
            .any(|name| name.eq_ignore_ascii_case(host))
}

#[cfg(windows)]
fn names() -> Vec<String> {
    use windows_sys::Win32::System::SystemInformation::{
        COMPUTER_NAME_FORMAT, ComputerNameDnsFullyQualified, ComputerNameDnsHostname, ComputerNameNetBIOS,
        GetComputerNameExW,
    };
    let read = |format: COMPUTER_NAME_FORMAT| {
        // A DNS name is at most 255 characters.
        let mut buffer = [0u16; 256];
        let mut len = buffer.len() as u32;
        // SAFETY: the buffer is writable for `len` UTF-16 units, and the call writes at most that many.
        let ok = unsafe { GetComputerNameExW(format, buffer.as_mut_ptr(), &mut len) } != 0;
        (ok && len > 0).then(|| String::from_utf16_lossy(&buffer[..len as usize]))
    };
    [
        ComputerNameNetBIOS,
        ComputerNameDnsHostname,
        ComputerNameDnsFullyQualified,
    ]
    .into_iter()
    .filter_map(read)
    .collect()
}

#[cfg(unix)]
fn names() -> Vec<String> {
    let mut buffer = [0u8; 256];
    // SAFETY: the buffer is writable for its whole length, and gethostname writes at most that many bytes.
    if unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } != 0 {
        return Vec::new();
    }
    let len = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
    vec![String::from_utf8_lossy(&buffer[..len]).into_owned()]
}

#[cfg(not(any(windows, unix)))]
fn names() -> Vec<String> {
    Vec::new()
}
