//! Images the app saves for a session, so the person can point the agent at them: a PDF region's PNG.

use super::AppState;
use super::files::IMAGE_CAP;
use super::sessions::cannot_resume;
use crate::profiles::detect::{attachment_ref, dropped_path_ref};
use crate::pty::Session;
use crate::{paths, store};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use marshell_protocol::api::{
    AttachmentSaved, PastePathsRequest, PastePathsSkipped, PasteRequest, SessionInfo, ShellFamily, SkippedPath,
};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const PNG_SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];

/// Where a distro mounts the Windows drives when its `wsl.conf` says nothing.
const DEFAULT_MOUNT_ROOT: &str = "/mnt";

/// The folder a distro mounts the Windows drives under, from the text of its `/etc/wsl.conf` (`[automount] root`), without
/// a trailing `/`. `/mnt` when the file sets none (or an empty one). The tree's own root is "".
///
/// The root is typed into the tab's prompt, so one that isn't an absolute path of letters, digits, spaces and `. _ - /`
/// (no `..`) is refused with the reason, never guessed as `/mnt`: a tab, an escape, a quote, `$` or a backtick in it
/// would end a paste, close a quote or run something (ADR 0001, the fill route's rule for text typed into a prompt).
pub(crate) fn automount_root(conf: &str) -> Result<String, String> {
    let mut in_automount = false;
    let mut root = None;
    for line in conf.lines() {
        let line = line.trim();
        if let Some(section) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            in_automount = section.trim().eq_ignore_ascii_case("automount");
        } else if in_automount
            && let Some((key, value)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case("root")
        {
            // A `#` after a space starts a comment; the value may be quoted.
            let value = value.split(" #").next().unwrap_or_default().trim();
            let value = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .unwrap_or(value);
            root = Some(value.trim().to_string());
        }
    }
    let usable = |root: &str| {
        root.starts_with('/')
            && !root.split('/').any(|part| part == "..")
            && root
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | ' '))
    };
    match root {
        None => Ok(DEFAULT_MOUNT_ROOT.to_string()),
        Some(root) if root.is_empty() => Ok(DEFAULT_MOUNT_ROOT.to_string()),
        Some(root) if usable(&root) => Ok(root.trim_end_matches('/').to_string()),
        Some(root) => Err(format!(
            "Marshell can't use the drive mount root {root:?} in the distro's wsl.conf: it may hold only an absolute path of letters, digits, spaces and . _ - /."
        )),
    }
}

/// How a file reference is written for one tab: a path the program in the tab can open.
#[derive(Debug, Clone)]
pub(crate) enum RefTarget {
    /// Any tab but a WSL one: the Windows path as it is.
    Windows,
    /// A WSL tab: the path as its distro sees it, a Windows drive under `mount_root`. A file on a drive that
    /// `drive_is_remote` says is a network drive is skipped.
    Distro {
        name: String,
        mount_root: String,
        drive_is_remote: fn(char) -> bool,
    },
    /// A WSL tab for which no file can be written: its distro can't be named, or its drive mount root can't be read or
    /// can't be typed. The sentence says which.
    Refused(String),
}

impl RefTarget {
    /// The sentence that says why no file can be written for this tab, when none can.
    pub(crate) fn refusal(&self) -> Option<&str> {
        match self {
            RefTarget::Refused(why) => Some(why),
            _ => None,
        }
    }

    /// `path` as the tab's program opens it, or in one plain sentence why it can't: a network share, another distro's
    /// file and a path that isn't a full Windows path are never typed, since the program would find nothing there.
    /// Reads the text only.
    pub(crate) fn path(&self, path: &std::path::Path) -> Result<std::path::PathBuf, String> {
        let typed = self.distro_path(path)?;
        // What is typed into a WSL prompt holds no control character and no `"`, whatever the path was.
        if !matches!(self, RefTarget::Windows) && typed.to_string_lossy().chars().any(|c| c.is_control() || c == '"') {
            return Err(format!("{} can't be typed into a terminal.", path.display()));
        }
        Ok(typed)
    }

    fn distro_path(&self, path: &std::path::Path) -> Result<std::path::PathBuf, String> {
        let (name, mount_root, drive_is_remote) = match self {
            RefTarget::Windows => return Ok(path.to_path_buf()),
            RefTarget::Refused(why) => return Err(why.clone()),
            RefTarget::Distro {
                name,
                mount_root,
                drive_is_remote,
            } => (name, mount_root, drive_is_remote),
        };
        let shown = path.display();
        let text = path.to_string_lossy();
        // The `\\?\` forms name the same files as the plain ones.
        let plain = match text.strip_prefix(r"\\?\UNC\") {
            Some(rest) => format!(r"\\{rest}"),
            None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
        };
        let plain = std::path::Path::new(&plain);
        if let Some(linux) = crate::wsl::to_linux(name, plain) {
            // The distro's own files keep their path.
            if crate::wsl::under_distro(name, plain) {
                return Ok(linux.into());
            }
            // A drive goes under the mount root, which `to_linux` spelt `/mnt`, unless it is a network drive.
            let letter = linux[DEFAULT_MOUNT_ROOT.len() + 1..]
                .chars()
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase();
            if drive_is_remote(letter) {
                return Err(format!(
                    "{shown} is on the network drive {letter}:, which {name} can't open."
                ));
            }
            return Ok(format!("{mount_root}{}", &linux[DEFAULT_MOUNT_ROOT.len()..]).into());
        }
        Err(match crate::wsl::share_distro(&plain.to_string_lossy()) {
            Some(other) if !other.eq_ignore_ascii_case(name) => {
                format!("{shown} is in the WSL distro {other}, which {name} can't open.")
            }
            Some(_) => format!("{shown} isn't a full Windows path, so {name} can't open it."),
            None if plain.to_string_lossy().starts_with(r"\\") || plain.to_string_lossy().starts_with("//") => {
                format!("{shown} is on a network share, which {name} can't open.")
            }
            None => format!("{shown} isn't a full Windows path, so {name} can't open it."),
        })
    }
}

/// Whether a drive letter names a network drive (a mapped `Z:`), by the drive's type alone: that reads no share, so a
/// drive whose share is offline answers at once. False off Windows.
#[cfg(windows)]
pub(crate) fn drive_is_remote(letter: char) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    // DRIVE_REMOTE, from winbase.h.
    const DRIVE_REMOTE: u32 = 4;
    let root: Vec<u16> = format!("{letter}:\\").encode_utf16().chain([0]).collect();
    // SAFETY: `root` is a NUL-terminated UTF-16 string that outlives the call.
    unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
}

#[cfg(not(windows))]
pub(crate) fn drive_is_remote(_letter: char) -> bool {
    false
}

/// How the tab's references are written (`RefTarget`). Blocks: a WSL tab with no distro in its profile asks `wsl.exe`
/// for the default one, and its drive mount root is read once from the distro's share. So async callers go through
/// `spawn_blocking`.
pub(crate) fn ref_target(st: &AppState, tab: &str) -> RefTarget {
    let Some(profile) = st.wsl_profile(tab) else {
        return RefTarget::Windows;
    };
    // Reading a distro's share starts the distro if it is stopped, and one whose program has exited may be: Marshell
    // never starts a distro just to ask (the owner's ruling of 2026-12-08). Nothing of WSL is asked for such a tab.
    if st.session(tab).is_none_or(|session| session.has_exited()) {
        return RefTarget::Refused(
            "This terminal's program has exited, and Marshell never starts a WSL distro just to ask where it mounts the drives."
                .into(),
        );
    }
    match st.wsl_distro_of(&profile) {
        None => RefTarget::Refused(
            "Marshell can't tell which WSL distro this terminal runs, so it can't write a file's path the way the terminal sees it."
                .into(),
        ),
        Some(name) => match st.wsl_mount_root(tab, &name) {
            Ok(mount_root) => RefTarget::Distro {
                name,
                mount_root,
                drive_is_remote: st.drive_is_remote_fn(),
            },
            Err(why) => RefTarget::Refused(why),
        },
    }
}

/// `ref_target` off the async threads.
pub(crate) async fn ref_target_of(st: &AppState, tab: &str) -> RefTarget {
    let (st, tab) = (st.clone(), tab.to_string());
    tokio::task::spawn_blocking(move || ref_target(&st, &tab))
        .await
        .unwrap_or_else(|_| RefTarget::Refused("Marshell couldn't work out how this terminal sees files.".into()))
}

/// `target.path` of each of `paths`, off the async threads: telling a drive's type is a call to Windows, and a mapped
/// drive that was disconnected may make it wait.
pub(crate) async fn typed_paths(
    target: &RefTarget,
    paths: Vec<std::path::PathBuf>,
) -> Vec<Result<std::path::PathBuf, String>> {
    let (target, count) = (target.clone(), paths.len());
    tokio::task::spawn_blocking(move || paths.iter().map(|path| target.path(path)).collect())
        .await
        .unwrap_or_else(|_| vec![Err("Marshell couldn't work out how this terminal sees files.".to_string()); count])
}

/// `typed_paths` of one path.
pub(crate) async fn typed_path(target: &RefTarget, path: std::path::PathBuf) -> Result<std::path::PathBuf, String> {
    typed_paths(target, vec![path]).await.remove(0)
}

/// The agent the session runs now: its harness (`SessionInfo::harness`), the one it was launched as until that returns
/// to its shell, else the one in front of its shell. A tab whose launched agent returned to its shell is a plain shell.
pub(crate) fn effective_agent(info: &SessionInfo) -> Option<String> {
    info.harness.clone()
}

/// POST /v1/sessions/{tab}/attachments: the body is a PNG. 404 for an unknown tab, 400 for anything
/// else than a PNG, 413 over the image cap.
pub async fn save(State(st): State<AppState>, Path(tab): Path<String>, body: Bytes) -> Response {
    // `tab` becomes a folder name only after the registry found it; tab ids are made by the core.
    if st.session(&tab).is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    if body.len() as u64 > IMAGE_CAP {
        return (StatusCode::PAYLOAD_TOO_LARGE, "That image is over 20 MB.").into_response();
    }
    if !body.starts_with(&PNG_SIGNATURE) {
        return (StatusCode::BAD_REQUEST, "That isn't a PNG image.").into_response();
    }
    let agent = st
        .registry()
        .snapshot()
        .sessions
        .iter()
        .find(|s| s.tab_id == tab)
        .and_then(effective_agent);
    let dir = paths::attachments_dir(st.home()).join(&tab);
    // The reference is what the tab's program can open. Where it can't open the folder, nothing is saved.
    let target = ref_target_of(&st, &tab).await;
    if let Err(why) = typed_path(&target, dir.clone()).await {
        return (StatusCode::UNPROCESSABLE_ENTITY, why).into_response();
    }
    let saved = tokio::task::spawn_blocking(move || save_png(&dir, &body)).await;
    match saved {
        Ok(Ok(path)) => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let reference = match typed_path(&target, path.clone()).await {
                Ok(typed) => attachment_ref(agent.as_deref(), &typed),
                Err(why) => return (StatusCode::UNPROCESSABLE_ENTITY, why).into_response(),
            };
            Json(AttachmentSaved {
                name,
                path: path.to_string_lossy().into_owned(),
                reference,
            })
            .into_response()
        }
        _ => (StatusCode::INTERNAL_SERVER_ERROR, "Couldn't save the image.").into_response(),
    }
}

const COMMENT_LIMIT: usize = 2000;

/// A comment goes into the prompt as typed text: no control characters (a line break would submit it,
/// an escape could close the bracketed paste early), and at most 2000 characters.
pub(crate) fn check_comment(text: &str) -> Result<(), &'static str> {
    if text.chars().any(char::is_control) {
        return Err("The comment can't contain line breaks or control characters.");
    }
    if text.chars().count() > COMMENT_LIMIT {
        return Err("The comment is over 2000 characters.");
    }
    Ok(())
}

/// The bytes to type: each piece wrapped as its own bracketed paste when the program asked for that.
pub(crate) fn paste_pieces(pieces: &[&str], bracketed: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for part in pieces {
        if bracketed {
            out.extend_from_slice(b"\x1b[200~");
        }
        out.extend_from_slice(part.as_bytes());
        if bracketed {
            out.extend_from_slice(b"\x1b[201~");
        }
    }
    out
}

/// The refusal of a paste into a tab whose harness in front the delivery seam copies to rather than types into (#508): a
/// recognised harness's menus are out of Marshell's sight, and one may take the paste as its answer (#464). The one the
/// row names, and the one a fresh read of the tab's processes finds, since the row's reading may be a second old. Asked
/// right before the write, after every slow lookup. The row is judged after the read, with no await between that and the caller's write (`refused_in_front`). `paste` and
/// `paste-paths` ask it; `review`, `comments` and `github/ask` judge the same way beside their readiness, in
/// `changes::agent_ready` (#510).
pub(super) async fn refuse_recognised(st: &AppState, tab: &str, session: &Arc<Session>) -> Option<Response> {
    let fresh = super::delivery::harness_read_now(st, tab, session.clone()).await;
    super::fill::refused_in_front(st, st.registry().row(tab).as_ref(), fresh.as_deref())
}

/// Pastes `parts` into the session, unless a question of the harness waits there, which would take them as its answer
/// (#715): the check and the write are one step (`Registry::unless_asking`). The 409 that says so, or None once pasted.
fn paste_unless_asking(st: &AppState, tab: &str, session: &Session, parts: &[&str]) -> Option<Response> {
    let pieces = paste_pieces(parts, session.bracketed_paste());
    match st.registry().unless_asking(tab, || session.write_input(pieces)) {
        Some(()) => None,
        None => Some(cannot_resume(
            "It is waiting for your answer in the terminal, so nothing was typed.",
        )),
    }
}

/// `<digits>.png` or `<digits>-<digits>.png`: the names `save_png` makes.
fn is_attachment_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".png") else {
        return false;
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match stem.split_once('-') {
        Some((ms, n)) => digits(ms) && digits(n),
        None => digits(stem),
    }
}

/// POST /v1/sessions/{tab}/paste: types the saved attachment's reference, then the comment, into the
/// session. No Enter is added. 404 unknown tab, 409 paused or while the harness waits for an answer, 400 for a name that
/// isn't a saved attachment or a bad comment.
pub async fn paste(State(st): State<AppState>, Path(tab): Path<String>, Json(req): Json<PasteRequest>) -> Response {
    let Some(session) = st.session(&tab) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // An administrator session takes input only from Marshell's own window.
    if session.is_elevated() {
        return cannot_resume(crate::pty::elevated::API_WRITE_COPY);
    }
    if session.is_frozen() {
        return cannot_resume("It is paused.");
    }
    if let Err(why) = check_comment(&req.text) {
        return (StatusCode::BAD_REQUEST, why).into_response();
    }
    let not_saved = || (StatusCode::BAD_REQUEST, "That isn't a saved attachment.").into_response();
    if !is_attachment_name(&req.attachment) {
        return not_saved();
    }
    let path = paths::attachments_dir(st.home()).join(&tab).join(&req.attachment);
    if !path.is_file() {
        return not_saved();
    }
    let agent = st
        .registry()
        .snapshot()
        .sessions
        .iter()
        .find(|s| s.tab_id == tab)
        .and_then(effective_agent);
    let target = ref_target_of(&st, &tab).await;
    let typed = match typed_path(&target, path).await {
        Ok(typed) => typed,
        Err(why) => return (StatusCode::UNPROCESSABLE_ENTITY, why).into_response(),
    };
    let reference = attachment_ref(agent.as_deref(), &typed);
    let comment = format!(" {}", req.text);
    let parts: Vec<&str> = if req.text.is_empty() {
        vec![&reference]
    } else {
        vec![&reference, &comment]
    };
    if let Some(refused) = refuse_recognised(&st, &tab, &session).await {
        return refused;
    }
    if let Some(refused) = paste_unless_asking(&st, &tab, &session, &parts) {
        return refused;
    }
    StatusCode::NO_CONTENT.into_response()
}

const MAX_PASTED_PATHS: usize = 32;

/// A path is typed inside quotes, so a `"` would end them early and a control character could end the
/// paste or submit the line.
fn pasteable(path: &str) -> bool {
    std::path::Path::new(path).is_absolute() && !path.chars().any(|c| c == '"' || c.is_control())
}

/// POST /v1/sessions/{tab}/paste-paths: types dropped files and folders into the session, each
/// reference as its own paste with a space as its own paste between them. No Enter is added. 404
/// unknown tab, 409 paused or while the harness waits for an answer, 400 for no paths, more than 32, or a path that
/// isn't absolute, doesn't exist or can't be quoted.
pub async fn paste_paths(
    State(st): State<AppState>,
    Path(tab): Path<String>,
    Json(req): Json<PastePathsRequest>,
) -> Response {
    let Some(session) = st.session(&tab) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // An administrator session takes input only from Marshell's own window.
    if session.is_elevated() {
        return cannot_resume(crate::pty::elevated::API_WRITE_COPY);
    }
    if session.is_frozen() {
        return cannot_resume("It is paused.");
    }
    if req.paths.is_empty() || req.paths.len() > MAX_PASTED_PATHS {
        return (StatusCode::BAD_REQUEST, "Paste between 1 and 32 paths at a time.").into_response();
    }
    if let Some(bad) = req.paths.iter().find(|p| !pasteable(p)) {
        return (StatusCode::BAD_REQUEST, format!("{bad} can't be pasted.")).into_response();
    }
    // What the tab's program can't open is skipped with its reason, before anything touches it: a share is never asked.
    let target = ref_target_of(&st, &tab).await;
    // A tab no path can be written for says so once, not once per file.
    if let Some(why) = target.refusal() {
        return (StatusCode::UNPROCESSABLE_ENTITY, why.to_string()).into_response();
    }
    let mut to_type = Vec::new();
    let mut skipped = Vec::new();
    let asked: Vec<std::path::PathBuf> = req.paths.iter().map(std::path::PathBuf::from).collect();
    for (path, answer) in req.paths.iter().zip(typed_paths(&target, asked).await) {
        match answer {
            Ok(typed) => to_type.push((path.clone(), typed)),
            Err(reason) => skipped.push(SkippedPath {
                path: path.clone(),
                reason,
            }),
        }
    }
    if to_type.is_empty() {
        let why = skipped.iter().map(|s| s.reason.as_str()).collect::<Vec<_>>().join(" ");
        return (StatusCode::BAD_REQUEST, why).into_response();
    }
    // A stat on a slow share can block, so it stays off the async threads.
    let exist: Vec<std::path::PathBuf> = to_type.iter().map(|(sent, _)| sent.into()).collect();
    let all_exist = tokio::task::spawn_blocking(move || exist.iter().all(|p| std::fs::metadata(p).is_ok())).await;
    if !all_exist.unwrap_or(false) {
        return (StatusCode::BAD_REQUEST, "That path doesn't exist.").into_response();
    }
    let info = st.registry().snapshot().sessions.into_iter().find(|s| s.tab_id == tab);
    let agent = info.as_ref().and_then(effective_agent);
    let family = shell_family(&st, info.as_ref().map(|i| i.profile_id.as_str()));
    let references: Vec<String> = to_type
        .iter()
        .map(|(_, typed)| dropped_path_ref(agent.as_deref(), family, typed))
        .collect();
    // Each path is its own paste, and a space follows each one, so the next drop stays apart.
    let mut pieces: Vec<&str> = Vec::with_capacity(references.len() * 2);
    for reference in &references {
        pieces.push(reference);
        pieces.push(" ");
    }
    if let Some(refused) = refuse_recognised(&st, &tab, &session).await {
        return refused;
    }
    if let Some(refused) = paste_unless_asking(&st, &tab, &session, &pieces) {
        return refused;
    }
    if skipped.is_empty() {
        StatusCode::NO_CONTENT.into_response()
    } else {
        Json(PastePathsSkipped { skipped }).into_response()
    }
}

/// The shell family of the session's profile. A session with no known profile runs the default shell.
fn shell_family(st: &AppState, profile_id: Option<&str>) -> ShellFamily {
    let doc = st.0.profiles.lock().unwrap();
    profile_id
        .and_then(|id| doc.profiles.iter().find(|p| p.id == id))
        .map(|p| p.family)
        .unwrap_or(if cfg!(windows) {
            ShellFamily::PowerShell
        } else {
            ShellFamily::Posix
        })
}

/// Writes `bytes` to `<dir>/<unix ms>.png`, or `<unix ms>-2.png` and up when that name is taken.
/// A file that already exists is never replaced.
fn save_png(dir: &std::path::Path, bytes: &[u8]) -> anyhow::Result<std::path::PathBuf> {
    store::create_private_dir(dir)?;
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    for n in 1u32.. {
        let name = if n == 1 {
            format!("{ms}.png")
        } else {
            format!("{ms}-{n}.png")
        };
        let path = dir.join(name);
        match store::write_new_private_file(&path, bytes) {
            Ok(()) => return Ok(path),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.into()),
        }
    }
    unreachable!("the loop only ends by returning")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_pieces_wraps_each_piece_when_the_program_asked_for_it() {
        assert_eq!(
            paste_pieces(&["\"a.png\"", " x.pdf, page 1: hi"], true),
            b"\x1b[200~\"a.png\"\x1b[201~\x1b[200~ x.pdf, page 1: hi\x1b[201~".to_vec()
        );
        assert_eq!(paste_pieces(&["\"a.png\"", " hi"], false), b"\"a.png\" hi".to_vec());
    }

    #[test]
    fn the_automount_root_comes_from_wsl_conf_and_is_mnt_when_unset() {
        let root = |conf: &str| automount_root(conf).unwrap();
        assert_eq!(root("[automount]\nroot = /windir/\n"), "/windir");
        assert_eq!(root("[automount]\r\nroot=/mnt/host\r\n"), "/mnt/host");
        assert_eq!(root("[automount]\nroot = /my drives/c_d-1.x\n"), "/my drives/c_d-1.x");
        // Case, spaces, comments and quotes do not matter; a later line wins.
        assert_eq!(
            root("# note\n[ AutoMount ]\n  ROOT = \"/win\"  # drives\nroot = /drives\n"),
            "/drives"
        );
        // The root of the whole tree makes a drive `/c`.
        assert_eq!(root("[automount]\nroot = /\n"), "");
        // Nothing set (or set empty), or another section's `root`: /mnt.
        assert_eq!(root(""), "/mnt");
        assert_eq!(root("[boot]\nsystemd = true\n"), "/mnt");
        assert_eq!(root("[user]\nroot = /x\n"), "/mnt");
        assert_eq!(root("[automount]\nroot =\n"), "/mnt");
    }

    /// The root is typed into the prompt, so one that could end a paste, close a quote or run something is refused, not
    /// replaced by `/mnt` (the reviewer's finding on #467).
    #[test]
    fn a_mount_root_that_cant_be_typed_safely_is_refused_with_the_reason() {
        for root in [
            "/windir\t# drives here",
            "/win\x1b[201~dir",
            "/win\x03dir",
            "/win\rdir",
            "/win\"dir",
            "/win$HOME",
            "/win`id`",
            "/win'dir",
            "/win;dir",
            "/win!dir",
            "/win\u{85}dir",
            "drives",
            "/a/../b",
        ] {
            let why = automount_root(&format!("[automount]\nroot = {root}\n")).unwrap_err();
            assert!(
                why.starts_with("Marshell can't use the drive mount root"),
                "{root:?} gave {why:?}"
            );
            // The sentence itself holds no raw control character, so it can be shown anywhere.
            assert!(!why.chars().any(char::is_control), "{why:?}");
        }
    }

    #[test]
    fn a_wsl_tab_never_types_a_control_character_or_a_quote() {
        for path in ["C:\\a\\b\nc.txt", "C:\\a\\b\x1b[201~.txt", "C:\\a\\b\"c.txt"] {
            assert_eq!(
                typed_as(&ubuntu("/mnt"), path).unwrap_err(),
                format!("{path} can't be typed into a terminal.")
            );
        }
        // A Windows tab is unchanged.
        assert!(typed_as(&RefTarget::Windows, "C:\\a\\b\nc.txt").is_ok());
    }

    fn ubuntu(root: &str) -> RefTarget {
        RefTarget::Distro {
            name: "Ubuntu".into(),
            mount_root: root.into(),
            drive_is_remote: |_| false,
        }
    }

    /// A file on a mapped network drive (`Z:`) is skipped with a reason, not typed as `/mnt/z/...`; a local or removable
    /// drive is typed as before, and the distro's own files and the other skips don't ask about drives.
    #[test]
    fn a_wsl_tab_skips_a_file_on_a_network_drive() {
        let target = RefTarget::Distro {
            name: "Ubuntu".into(),
            mount_root: "/mnt".into(),
            drive_is_remote: |letter| letter == 'Z',
        };
        for path in [r"Z:\work\a.txt", r"z:\work\a.txt", r"\\?\Z:\work\a.txt", r"Z:\"] {
            assert_eq!(
                typed_as(&target, path).unwrap_err(),
                format!("{path} is on the network drive Z:, which Ubuntu can't open.")
            );
        }
        assert_eq!(typed_as(&target, r"C:\work\a.txt").as_deref(), Ok("/mnt/c/work/a.txt"));
        assert_eq!(
            typed_as(&target, r"\\wsl.localhost\Ubuntu\home\me").as_deref(),
            Ok("/home/me")
        );
        // A Windows tab types the path as it is, whatever the drive.
        assert!(typed_as(&RefTarget::Windows, r"Z:\work\a.txt").is_ok());
    }

    fn typed_as(target: &RefTarget, path: &str) -> Result<String, String> {
        target
            .path(std::path::Path::new(path))
            .map(|p| p.to_string_lossy().into_owned())
    }

    #[test]
    fn a_windows_tab_types_every_path_as_it_is() {
        for path in [
            r"C:\Users\me\a.png",
            r"\\server\share\x",
            r"\\wsl.localhost\Ubuntu\home\me",
        ] {
            assert_eq!(typed_as(&RefTarget::Windows, path).as_deref(), Ok(path));
        }
    }

    #[test]
    fn a_wsl_tab_types_a_windows_file_under_its_mount_root() {
        assert_eq!(
            typed_as(&ubuntu("/mnt"), r"C:\Users\me\.marshell\a.png").as_deref(),
            Ok("/mnt/c/Users/me/.marshell/a.png")
        );
        assert_eq!(
            typed_as(&ubuntu("/windir"), r"D:\x y\b.txt").as_deref(),
            Ok("/windir/d/x y/b.txt")
        );
        assert_eq!(typed_as(&ubuntu(""), r"C:\x").as_deref(), Ok("/c/x"));
        assert_eq!(typed_as(&ubuntu("/mnt"), r"\\?\C:\x\y").as_deref(), Ok("/mnt/c/x/y"));
    }

    #[test]
    fn a_wsl_tab_types_its_own_distros_file_as_the_distro_sees_it() {
        for root in ["/mnt", "/windir"] {
            assert_eq!(
                typed_as(&ubuntu(root), r"\\wsl.localhost\Ubuntu\home\me\a.txt").as_deref(),
                Ok("/home/me/a.txt")
            );
        }
        // A file of the distro under its own `/mnt/c` is not a Windows drive, whatever the root says.
        assert_eq!(
            typed_as(&ubuntu("/windir"), r"\\wsl$\Ubuntu\mnt\c\x").as_deref(),
            Ok("/mnt/c/x")
        );
    }

    #[test]
    fn a_wsl_tab_skips_a_file_its_distro_cant_open_and_says_why() {
        let skipped = |path: &str| typed_as(&ubuntu("/mnt"), path).unwrap_err();
        assert_eq!(
            skipped(r"\\server\share\x.txt"),
            r"\\server\share\x.txt is on a network share, which Ubuntu can't open."
        );
        assert_eq!(
            skipped(r"\\wsl.localhost\Debian\home\me\a.txt"),
            r"\\wsl.localhost\Debian\home\me\a.txt is in the WSL distro Debian, which Ubuntu can't open."
        );
        assert_eq!(
            skipped(r"\\?\UNC\server\share\x"),
            r"\\?\UNC\server\share\x is on a network share, which Ubuntu can't open."
        );
        assert_eq!(
            skipped(r"x\y.txt"),
            r"x\y.txt isn't a full Windows path, so Ubuntu can't open it."
        );
        let refused = RefTarget::Refused("No.".into());
        assert_eq!(typed_as(&refused, r"C:\x").unwrap_err(), "No.");
        assert_eq!(refused.refusal(), Some("No."));
        assert_eq!(ubuntu("/mnt").refusal(), None);
    }

    #[test]
    fn a_pasteable_path_is_absolute_without_a_quote_or_control_character() {
        let abs = if cfg!(windows) { "C:\\a b\\c.txt" } else { "/a b/c.txt" };
        assert!(pasteable(abs));
        assert!(!pasteable("a/b.txt"));
        assert!(!pasteable(&format!("{abs}\"")));
        assert!(!pasteable(&format!("{abs}\n")));
    }

    #[test]
    fn a_comment_has_no_control_characters_and_a_length_limit() {
        assert!(check_comment("x.pdf, page 2: is this right?").is_ok());
        for bad in ["a\nb", "a\rb", "a\tb", "a\x1b[201~b", "a\x7fb", "a\u{9b}201~b"] {
            assert!(check_comment(bad).is_err(), "{bad:?} should be refused");
        }
        assert!(check_comment(&"é".repeat(2000)).is_ok());
        assert!(check_comment(&"a".repeat(2001)).is_err());
    }
}
