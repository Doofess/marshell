//! A tab's current project (#524): the project its current directory is in, by the Files tree's rule (#407): the
//! root of the checkout that holds the directory, or the directory itself outside any checkout, and none where the
//! side pane can't open it (an `ssh` in front, a network share by ADR 0008, a path with no form on this PC).
//!
//! The registry clears it whenever the directory moves or an `ssh` comes in front (`Entry::follow_dir`,
//! `Entry::ssh_starts`). Finding it reads the disk and may wait for WSL's list of distros, so it never runs under the
//! registry's lock or on an async worker (#503): this follower reads each change of the session list, finds the
//! project of every tab whose place changed on a blocking thread, and hands it to the registry, which keeps it only
//! while the tab is still where it was looked up (`Registry::found_current_project`).

use super::AppState;
use marshell_protocol::api::SessionInfo;
use std::collections::HashMap;

/// What a tab's current project is read from: its current directory, its launch directory (the fallback for a gone
/// directory), its profile (a WSL tab's distro) and whether an `ssh` is in front. A tab whose key is unchanged since
/// its last lookup is not looked up again.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Key {
    current_dir: Option<String>,
    cwd: String,
    profile_id: String,
    ssh: bool,
}

impl Key {
    fn of(row: &SessionInfo) -> Self {
        Key {
            current_dir: row.current_dir.clone(),
            cwd: row.cwd.clone(),
            profile_id: row.profile_id.clone(),
            ssh: row.ssh.is_some(),
        }
    }
}

/// The project `row`'s current directory is in, as the Files tree roots it, or None where it has no folder to read.
/// Blocking: it reads the disk, and asks WSL for its distros when the tab is in one.
fn current_project_of(st: &AppState, row: &SessionInfo) -> Option<String> {
    let place = super::place::place_of(st, row);
    let root = super::files::project_root(row, &place)?;
    super::files::strip_verbatim(root.path())
}

/// Keeps each open tab's `current_project` in step with where it is. Without a running tokio runtime (some tests)
/// there is nothing to spawn on, and no tab names one.
pub(super) fn spawn_follower(state: &AppState) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let mut changes = state.0.registry.subscribe();
    // A weak handle, so this task does not keep a dropped core alive.
    let inner = std::sync::Arc::downgrade(&state.0);
    runtime.spawn(async move {
        let mut looked_up: HashMap<String, Key> = HashMap::new();
        loop {
            // The list as it is now, restored tabs included: changes that came in during a lookup are covered here.
            let rows = changes.borrow_and_update().sessions.clone();
            looked_up.retain(|tab, _| rows.iter().any(|row| &row.tab_id == tab));
            let due: Vec<SessionInfo> = rows
                .into_iter()
                .filter(|row| looked_up.get(&row.tab_id) != Some(&Key::of(row)))
                .collect();
            if !due.is_empty() {
                let Some(inner) = inner.upgrade() else {
                    return;
                };
                for row in &due {
                    looked_up.insert(row.tab_id.clone(), Key::of(row));
                }
                let state = AppState(inner);
                let found = tokio::task::spawn_blocking(move || {
                    for row in due {
                        // The registry clears it under an `ssh` itself, and refuses it for a tab that has one now.
                        let (Some(dir), false) = (row.current_dir.as_deref(), row.ssh.is_some()) else {
                            continue;
                        };
                        let project = current_project_of(&state, &row);
                        state.0.registry.found_current_project(&row.tab_id, dir, project);
                    }
                })
                .await;
                if let Err(err) = found {
                    tracing::warn!("finding a tab's current project failed: {err}");
                }
            }
            if changes.changed().await.is_err() {
                return;
            }
        }
    });
}
