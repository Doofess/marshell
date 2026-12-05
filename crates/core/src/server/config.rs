use super::AppState;
use super::agents::undo_snapshot;
use crate::config::guard::{Guard, Refusal};
use crate::config::hash::hash_bytes;
use crate::config::preview::MAX_CONFIG_BYTES;
use crate::config::service::ApplyError;
use crate::config::write::resolve_link;
use crate::projects::canonical;
use axum::Json;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use marshell_protocol::config::{
    ApplyConflict, ApplyRequest, ChangeSet, ConfigFile, ConfigPreview, RefuseReason, SnapshotInfo,
};
use serde::Deserialize;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn failed(err: impl std::fmt::Display) -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response()
}

fn not_found(what: &str) -> Response {
    (StatusCode::NOT_FOUND, format!("no such {what}")).into_response()
}

#[derive(Deserialize)]
pub struct PathQuery {
    path: Option<String>,
}

fn refused_file(path: String, reason: RefuseReason) -> ConfigFile {
    ConfigFile {
        path,
        exists: false,
        hash: None,
        content: None,
        refused: Some(reason),
    }
}

/// Reads the file at `path` for the editor. Nothing is read for a path the guard refuses, except a
/// managed file, which is readable but marked so the UI knows it can't be written. What is read is decided by the
/// release rules alone (`Guard::check_unfenced`): a dev build's fence opens nothing to read (#323's review), and a file
/// the release rules allow but the fence refuses is readable and marked unwritable. A path the fence refuses by its
/// text alone (`Guard::fenced_by_text`: a share, a WSL distro's folder) is refused unopened, with no content.
fn read_file(guard: &Guard, given: String) -> ConfigFile {
    let path = Path::new(&given);
    let fenced = guard.check(path);
    let dev_refused = fenced == Err(Refusal::DevBuild);
    // Not resolved by the release rules: that could start a stopped WSL distro (#323's review, round 3).
    if dev_refused && guard.fenced_by_text(path) {
        return refused_file(given, RefuseReason::OutsideAllowed);
    }
    let checked = if dev_refused {
        guard.check_unfenced(path)
    } else {
        fenced
    };
    let mut refused = None;
    match checked {
        Ok(_) => {}
        Err(Refusal::NotAbsolute) => return refused_file(given, RefuseReason::NotAbsolute),
        Err(Refusal::OutsideAllowed) => return refused_file(given, RefuseReason::OutsideAllowed),
        Err(Refusal::MarshellOwn) => return refused_file(given, RefuseReason::MarshellOwn),
        Err(Refusal::Managed) => refused = Some(RefuseReason::Managed),
        // `check_unfenced` never gives it.
        Err(Refusal::DevBuild) => return refused_file(given, RefuseReason::OutsideAllowed),
    }
    if dev_refused {
        // A managed file keeps its own reason.
        refused = refused.or(Some(RefuseReason::OutsideAllowed));
    }
    let mut file = ConfigFile {
        path: given.clone(),
        exists: false,
        hash: None,
        content: None,
        refused,
    };
    let target = match resolve_link(&canonical(path)) {
        Ok(target) => target,
        Err(_) => {
            file.refused = Some(RefuseReason::Unreadable);
            return file;
        }
    };
    let meta = match std::fs::metadata(&target) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return file,
        Err(_) => {
            file.refused = Some(RefuseReason::Unreadable);
            return file;
        }
    };
    file.exists = true;
    if meta.len() > MAX_CONFIG_BYTES {
        file.refused = Some(RefuseReason::TooLarge);
        return file;
    }
    match std::fs::read(&target) {
        Ok(bytes) => {
            file.hash = Some(hash_bytes(&bytes));
            match String::from_utf8(bytes) {
                Ok(text) => file.content = Some(text),
                // A managed file keeps its own reason.
                Err(_) => file.refused = file.refused.or(Some(RefuseReason::NotUtf8)),
            }
        }
        Err(_) => file.refused = Some(RefuseReason::Unreadable),
    }
    file
}

pub async fn file(State(st): State<AppState>, Query(q): Query<PathQuery>) -> Response {
    let Some(path) = q.path else {
        return (StatusCode::BAD_REQUEST, "path is required").into_response();
    };
    match tokio::task::spawn_blocking(move || read_file(&st.0.config.guard(), path)).await {
        Ok(file) => Json(file).into_response(),
        Err(e) => failed(e),
    }
}

pub async fn preview(State(st): State<AppState>, Json(cs): Json<ChangeSet>) -> Response {
    match tokio::task::spawn_blocking(move || st.0.config.preview(cs)).await {
        Ok(preview) => Json(preview).into_response(),
        Err(e) => failed(e),
    }
}

pub async fn get_preview(State(st): State<AppState>, UrlPath(id): UrlPath<String>) -> Response {
    match tokio::task::spawn_blocking(move || st.0.config.get_preview(&id)).await {
        Ok(Some(preview)) => Json::<ConfigPreview>(preview).into_response(),
        Ok(None) => not_found("preview"),
        Err(e) => failed(e),
    }
}

pub async fn apply(State(st): State<AppState>, Json(req): Json<ApplyRequest>) -> Response {
    match tokio::task::spawn_blocking(move || st.0.config.apply(&req, now_ms())).await {
        Ok(Ok(result)) => Json(result).into_response(),
        Ok(Err(ApplyError::UnknownChangeSet)) => not_found("preview"),
        Ok(Err(ApplyError::Conflict { reason, paths })) => {
            (StatusCode::CONFLICT, Json(ApplyConflict { reason, paths })).into_response()
        }
        Ok(Err(ApplyError::Failed(e))) => failed(format!("{e:#}")),
        Err(e) => failed(e),
    }
}

/// Snapshots store resolved targets, so `path` is resolved the same way before it is looked up.
fn list_snapshots(st: &AppState, path: Option<String>) -> anyhow::Result<Vec<SnapshotInfo>> {
    let resolved: Option<PathBuf> = match path {
        Some(p) => {
            let canon = canonical(Path::new(&p));
            Some(resolve_link(&canon).unwrap_or(canon))
        }
        None => None,
    };
    st.0.config.snapshots().list(resolved.as_deref())
}

pub async fn snapshots(State(st): State<AppState>, Query(q): Query<PathQuery>) -> Response {
    match tokio::task::spawn_blocking(move || list_snapshots(&st, q.path)).await {
        Ok(Ok(list)) => Json(list).into_response(),
        Ok(Err(e)) => failed(format!("{e:#}")),
        Err(e) => failed(e),
    }
}

/// `POST /v1/snapshots/{id}/undo`: puts every file of one snapshot back in a single change set, when each is still as
/// that change left it. Otherwise 409 with the files that changed, and nothing is written. An unknown or invalid id is
/// a 404.
pub async fn undo(State(st): State<AppState>, UrlPath(id): UrlPath<String>) -> Response {
    let work = move || match st.0.config.snapshots().get(&id) {
        Ok(Some(info)) => undo_snapshot(&st, &info).map(Some),
        Ok(None) => Ok(None),
        Err(e) => Err(super::agents::Refusal::Plain(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{e:#}"),
        )),
    };
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(Some(result))) => Json(result).into_response(),
        Ok(Ok(None)) => not_found("snapshot"),
        Ok(Err(refusal)) => refusal.into_response(),
        Err(e) => failed(e),
    }
}

pub async fn restore(State(st): State<AppState>, UrlPath(id): UrlPath<String>) -> Response {
    let restore = move || {
        // After a restart the person may undo a change in a distro before any plan has looked the distro up.
        if let Ok(Some(info)) = st.0.config.snapshots().get(&id) {
            st.record_distros_of(info.files.iter().map(|f| Path::new(&f.path)));
        }
        st.0.config.restore_preview(&id)
    };
    match tokio::task::spawn_blocking(restore).await {
        Ok(Some(preview)) => Json(preview).into_response(),
        Ok(None) => not_found("snapshot"),
        Err(e) => failed(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::guard::DevFence;

    /// A stand-in profile with a CLI config in it, a credentials-like file outside every allowed folder and Marshell's
    /// own endpoint file, and the release guard for them: the profile open, Marshell's home beside it.
    fn files() -> (tempfile::TempDir, Guard, DevFence, [PathBuf; 3]) {
        let dir = tempfile::tempdir().unwrap();
        let root = canonical(dir.path());
        let profile = root.join("me");
        let config = profile.join(".claude").join("settings.json");
        let secret = root.join("elsewhere").join(".credentials.json");
        let home = root.join("home");
        let endpoint = crate::paths::endpoint_file(&home);
        for (file, text) in [
            (&config, "{\"model\":\"opus\"}"),
            (&secret, "not a real secret"),
            (&endpoint, "{}"),
        ] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        let guard = Guard::new(vec![profile.clone()], vec![], home);
        let fence = DevFence {
            profile: Some(profile),
            roots: Vec::new(),
            scratch_profile: None,
            claude_settings: None,
        };
        (dir, guard, fence, [config, secret, endpoint])
    }

    fn read(guard: &Guard, path: &Path) -> ConfigFile {
        read_file(guard, path.to_string_lossy().into_owned())
    }

    /// A dev build reads by the release rules alone: what a release build won't read (a file outside the allowed
    /// folders, Marshell's own data) comes back the same, with no content, and what it reads is marked unwritable.
    #[test]
    fn a_dev_build_reads_only_what_a_release_build_reads() {
        let (_dir, release, fence, [config, secret, endpoint]) = files();
        let dev = release.clone().fenced(fence);
        for file in [&secret, &endpoint] {
            let (r, d) = (read(&release, file), read(&dev, file));
            assert_eq!(r.content, None, "{}", file.display());
            assert_eq!(d.content, None, "{}", file.display());
            assert_eq!(d.refused, r.refused, "{}", file.display());
            assert_eq!(d.exists, r.exists, "{}", file.display());
        }
        assert_eq!(read(&dev, &secret).refused, Some(RefuseReason::OutsideAllowed));
        assert_eq!(read(&dev, &endpoint).refused, Some(RefuseReason::MarshellOwn));
        let shown = read(&dev, &config);
        assert_eq!(shown.content.as_deref(), Some("{\"model\":\"opus\"}"));
        assert_eq!(shown.refused, Some(RefuseReason::OutsideAllowed));
        assert_eq!(read(&release, &config).refused, None);
    }

    /// A path the fence refuses by its text alone (not on a plain drive letter: a WSL distro's share, a network share,
    /// a verbatim `\\?\` spelling) is refused with no content and never opened, so a dev build's read can't start a
    /// stopped distro (#323's review, round 3). The verbatim spelling of a real file shows it: a release build reads
    /// it, so a dev build that resolved it would have read it too.
    #[cfg(windows)]
    #[test]
    fn a_dev_build_reads_nothing_the_fence_refuses_by_its_text() {
        let (_dir, release, fence, [config, ..]) = files();
        let dev = release.clone().fenced(fence);
        let verbatim = PathBuf::from(format!(r"\\?\{}", config.display()));
        assert_eq!(
            read(&release, &verbatim).content.as_deref(),
            Some("{\"model\":\"opus\"}")
        );
        for path in [
            verbatim,
            PathBuf::from(r"\\wsl.localhost\MarshellTestDistro\home\me\.codex\config.toml"),
            PathBuf::from(r"\\marshell-test-server\share\.claude\settings.json"),
        ] {
            let file = read(&dev, &path);
            assert_eq!(file.content, None, "{}", path.display());
            assert!(!file.exists, "{}", path.display());
            assert_eq!(file.hash, None, "{}", path.display());
            assert_eq!(file.refused, Some(RefuseReason::OutsideAllowed), "{}", path.display());
        }
    }
}
