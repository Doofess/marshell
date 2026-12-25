//! Claude Code's MCP servers by name, for live status: which configured server an MCP tool belongs to, from the files
//! Claude Code keeps its servers in. The lookup takes its roots as an argument and never reads the environment.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::config::jsonc::read_value;
use crate::instructions::roots::ExtRoots;

/// A file's modified time and length, or None when there is no file.
type Stamp = Option<(std::time::SystemTime, u64)>;

/// The stamp of `path` now; None when it can't be had.
fn stamp_of(path: &Path) -> Option<Stamp> {
    match std::fs::metadata(path) {
        Ok(m) => m.modified().ok().map(|t| Some((t, m.len()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(None),
        Err(_) => None,
    }
}

/// JSON files read once each.
struct Files {
    cache: HashMap<PathBuf, Option<Value>>,
    /// Each file's stamp, taken just before it was read, so a change made during the read shows as a newer stamp later.
    /// None once a stamp couldn't be had.
    stamps: Option<Vec<(PathBuf, Stamp)>>,
}

impl Files {
    fn new() -> Self {
        Self {
            cache: HashMap::new(),
            stamps: Some(Vec::new()),
        }
    }

    /// The JSON in `path`; None for a file that isn't there, can't be read or doesn't parse.
    fn json(&mut self, path: &Path) -> Option<Value> {
        if let Some(v) = self.cache.get(path) {
            return v.clone();
        }
        match (stamp_of(path), self.stamps.as_mut()) {
            (Some(stamp), Some(stamps)) => stamps.push((path.to_path_buf(), stamp)),
            _ => self.stamps = None,
        }
        let value = std::fs::read(path)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|text| read_value(&text).ok());
        self.cache.insert(path.to_path_buf(), value.clone());
        value
    }
}

/// A project path as `~/.claude.json` keys it: forward slashes, no trailing slash, case ignored.
fn norm(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// Claude Code names a tool's server with every character outside `[A-Za-z0-9_-]` turned into `_`.
fn sanitize_tool_part(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Adds each server in `config`'s `mcpServers` object to `out`: its name and its tools' `mcp__<server>__` prefix. A
/// server that is off, not approved or has nothing to start is among them: its tool ran, so it was on then. `plugin` is
/// the key of the plugin the file belongs to.
fn servers_in(config: Option<&Value>, plugin: Option<&str>, out: &mut Vec<(String, String)>) {
    let Some(map) = config.and_then(|v| v.get("mcpServers")).and_then(Value::as_object) else {
        return;
    };
    for name in map.keys() {
        // A plugin server reads `plugin:<plugin>:<server>` in the CLI.
        let display = match plugin {
            Some(key) => format!("plugin:{}:{name}", key.split('@').next().unwrap_or(key)),
            None => name.clone(),
        };
        out.push((name.clone(), format!("mcp__{}__", sanitize_tool_part(&display))));
    }
}

/// One read of the server list: each server's name and its tools' `mcp__<server>__` prefix, and the stamps of the files
/// it was read from (every JSON file asked for, there or not).
struct McpList {
    servers: Vec<(String, String)>,
    stamps: Vec<(PathBuf, Stamp)>,
}

impl McpList {
    /// None when a file's stamp couldn't be had: such a list is not kept.
    fn read(roots: &ExtRoots, project: Option<&Path>) -> (Vec<(String, String)>, Option<Self>) {
        let mut files = Files::new();
        let mut servers = Vec::new();
        let claude_json = files.json(&roots.claude_json);
        let user_settings = files.json(&roots.claude_settings);

        // User-level servers.
        servers_in(claude_json.as_ref(), None, &mut servers);

        // Plugins that are turned on.
        let enabled: Vec<String> = user_settings
            .as_ref()
            .and_then(|s| s.get("enabledPlugins"))
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter(|(_, v)| v.as_bool() == Some(true))
                    .map(|(k, _)| k.clone())
                    .collect()
            })
            .unwrap_or_default();
        if !enabled.is_empty() {
            let installed = files.json(&roots.claude_dir.join("plugins").join("installed_plugins.json"));
            for key in enabled {
                let Some(install) = installed
                    .as_ref()
                    .and_then(|i| i.get("plugins")?.get(&key)?.get(0)?.get("installPath")?.as_str())
                    .map(PathBuf::from)
                else {
                    continue;
                };
                servers_in(
                    files.json(&install.join(".mcp.json")).as_ref(),
                    Some(&key),
                    &mut servers,
                );
            }
        }

        if let Some(project) = project {
            // Local scope: the project's entry in `~/.claude.json`, under any spelling of its folder.
            let wanted = norm(&project.to_string_lossy());
            let entries = claude_json
                .as_ref()
                .and_then(|v| v.get("projects"))
                .and_then(Value::as_object);
            for (_, entry) in entries.into_iter().flatten().filter(|(k, _)| norm(k) == wanted) {
                servers_in(Some(entry), None, &mut servers);
            }
            // Project scope: `<p>/.mcp.json`, one of the files `project_readable` walked before this read.
            servers_in(files.json(&mcp_json_of(project)).as_ref(), None, &mut servers);
        }

        let list = files.stamps.map(|stamps| Self {
            servers: servers.clone(),
            stamps,
        });
        (servers, list)
    }

    /// Whether every file it was read from has the stamp it had then: the files that decide which others are read
    /// (the user settings, `installed_plugins.json`) are among them, so an unchanged set means an unchanged list.
    fn current(&self) -> bool {
        self.stamps
            .iter()
            .all(|(path, stamp)| stamp_of(path).as_ref() == Some(stamp))
    }
}

/// The file a project shares its servers in.
fn mcp_json_of(project: &Path) -> PathBuf {
    project.join(".mcp.json")
}

/// The files of a project folder that say which servers it has and which of them are on: `.claude/settings.local.json`,
/// `.claude/settings.json` and `.mcp.json`. Only `.mcp.json` is read here. The guard walks all three, on purpose: a
/// folder with any of them behind a refused link is one Marshell doesn't read (#502), whichever file it needs today.
fn project_files(project: &Path) -> [PathBuf; 3] {
    let claude = project.join(".claude");
    [
        claude.join("settings.local.json"),
        claude.join("settings.json"),
        mcp_json_of(project),
    ]
}

/// Whether the server lists may read `project`'s files: a full path the file guard's text check lets through, and no
/// link on the way to any of them that `links_refused` refuses (one to a network location among them). The text is
/// checked first, since the walk itself would touch a network path.
fn project_readable(project: &Path, links_refused: &dyn Fn(&Path) -> bool) -> bool {
    let local = |path: &Path| path.to_str().is_some_and(|text| !crate::server::refused(text));
    project.is_absolute()
        && local(project)
        && project_files(project)
            .iter()
            .all(|file| local(file) && !links_refused(file))
}

fn name_among(servers: &[(String, String)], tool: &str) -> Option<String> {
    let mut names = servers
        .iter()
        .filter(|(_, prefix)| tool.starts_with(prefix.as_str()))
        .map(|(name, _)| name.as_str());
    let first = names.next()?;
    names.all(|name| name == first).then(|| first.to_string())
}

/// Which files a server list was read from: Claude Code's folder, `~/.claude.json`, the user settings, and the project
/// folder as `folder_key` writes it.
type McpKey = (PathBuf, PathBuf, PathBuf, Option<String>);

/// Whether two project folders that differ only in case are one folder: on Windows only.
const FOLD_CASE: bool = cfg!(windows);

/// A project folder as the server lists are keyed by it: as `norm` writes it where case doesn't count, else the path
/// as given, so two folders of a case-sensitive file system keep their own lists.
fn folder_key(project: &Path, fold_case: bool) -> String {
    let path = project.to_string_lossy();
    if fold_case { norm(&path) } else { path.into_owned() }
}

/// At most this many lists are kept. The project is the tool call's `cwd`, so a session that moves through many
/// subfolders adds one each; past this the lists are dropped and read again as they are asked for.
const MCP_LISTS_MAX: usize = 64;

/// Claude Code's MCP servers' names, read once per project folder and kept: a list is read again only when one of its
/// files' modified time or length changes, or a file appears or goes away (the owner's ruling on #460), so an MCP call
/// doesn't parse `~/.claude.json` and the plugin files each time. There is no watcher.
///
/// Lock order: the mutex is a leaf. It is held only to clone a list out or to put one in, never across a file's stamp
/// or read, and no other lock is taken while it is held. Two calls that miss at once both read; the later one's list
/// stays, and its stamps say whether it is still current.
#[derive(Default)]
pub struct McpNames(std::sync::Mutex<HashMap<McpKey, std::sync::Arc<McpList>>>);

impl McpNames {
    /// The name an MCP tool's server is configured under, among the user's servers, the turned-on plugins' and
    /// `project`'s: the one whose `mcp__<server>__` prefix the tool's name starts with. Claude Code's tool names lose
    /// characters (a space or a `.` becomes `_`), so None when no server has the prefix or servers of more than one name
    /// do: a guess could name the wrong one. A claude.ai connector is in no file, so it is never found.
    pub fn name(&self, roots: &ExtRoots, project: Option<&Path>, tool: &str) -> Option<String> {
        self.name_with(roots, project, tool, &crate::server::links_refused)
    }

    /// `name`, where `links_refused` is the file guard's walk: whether following a path would pass through a link it
    /// refuses.
    fn name_with(
        &self,
        roots: &ExtRoots,
        project: Option<&Path>,
        tool: &str,
        links_refused: &dyn Fn(&Path) -> bool,
    ) -> Option<String> {
        // The project is the hook's `cwd`, which is untrusted (ADR 0008): a folder the guard refuses is never read, nor
        // a kept list's files stamped (a stamp follows links as a read does), so this runs before the lookup. Its names
        // are then those of no project, as for a `cwd` refused as text (#502).
        let project = project.filter(|project| project_readable(project, links_refused));
        let key = (
            roots.claude_dir.clone(),
            roots.claude_json.clone(),
            roots.claude_settings.clone(),
            project.map(|p| folder_key(p, FOLD_CASE)),
        );
        let kept = self.0.lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned();
        if let Some(list) = kept
            && list.current()
        {
            return name_among(&list.servers, tool);
        }
        let (servers, list) = McpList::read(roots, project);
        let mut lists = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match list {
            Some(list) => {
                if lists.len() >= MCP_LISTS_MAX && !lists.contains_key(&key) {
                    lists.clear();
                }
                lists.insert(key, std::sync::Arc::new(list));
            }
            None => {
                lists.remove(&key);
            }
        }
        drop(lists);
        name_among(&servers, tool)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    fn fake_home(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("test-ext-claude-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn roots(h: &Path) -> ExtRoots {
        ExtRoots {
            home: h.to_path_buf(),
            claude_dir: h.join(".claude"),
            claude_json: h.join(".claude.json"),
            claude_settings: h.join(".claude").join("settings.json"),
            codex_home: h.join(".codex"),
            claude_tool_search: None,
            gemini_dir: h.join(".gemini"),
        }
    }

    fn put(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// One lookup with nothing kept from before.
    fn mcp_server_name(roots: &ExtRoots, project: Option<&Path>, tool: &str) -> Option<String> {
        McpNames::default().name(roots, project, tool)
    }

    // Claude Code turns a space in a server's name into `_` in its tools' names: the row names the server as configured.
    #[test]
    fn an_mcp_tool_finds_its_server_named_with_a_space() {
        let h = fake_home("mcp-name-space");
        let r = roots(&h);
        put(
            &r.claude_json,
            &json!({"mcpServers": {"My Server": {"command": "x"}, "context7": {"command": "y"}}}).to_string(),
        );
        assert_eq!(
            mcp_server_name(&r, None, "mcp__My_Server__search").as_deref(),
            Some("My Server")
        );
        assert_eq!(
            mcp_server_name(&r, None, "mcp__context7__query-docs").as_deref(),
            Some("context7")
        );
    }

    // A plugin's server is `mcp__plugin_<plugin>_<server>__<tool>` (research 2026-11-06-mcp-and-skills.md): the row
    // names the server as its plugin configures it.
    #[test]
    fn an_mcp_tool_finds_its_plugins_server() {
        let h = fake_home("mcp-name-plugin");
        let r = roots(&h);
        let cache = h.join("plugcache");
        put(
            &r.claude_settings,
            &json!({"enabledPlugins": {"gh@mk": true}}).to_string(),
        );
        put(
            &r.claude_dir.join("plugins").join("installed_plugins.json"),
            &json!({"plugins": {"gh@mk": [{"installPath": cache.to_string_lossy()}]}}).to_string(),
        );
        put(
            &cache.join(".mcp.json"),
            &json!({"mcpServers": {"github": {"command": "p"}}}).to_string(),
        );
        assert_eq!(
            mcp_server_name(&r, None, "mcp__plugin_gh_github__create_issue").as_deref(),
            Some("github")
        );
    }

    #[test]
    fn an_mcp_tool_finds_its_projects_server() {
        let h = fake_home("mcp-name-project");
        let r = roots(&h);
        let proj = h.join("proj");
        put(
            &proj.join(".mcp.json"),
            &json!({"mcpServers": {"docs.site": {"command": "d"}}}).to_string(),
        );
        assert_eq!(
            mcp_server_name(&r, Some(&proj), "mcp__docs_site__search").as_deref(),
            Some("docs.site")
        );
        assert_eq!(mcp_server_name(&r, None, "mcp__docs_site__search"), None);
    }

    // A server added with `claude mcp add` in a project is in that project's entry of `~/.claude.json`, whose key may
    // spell the folder with other slashes, in another case or with a slash at its end.
    #[test]
    fn an_mcp_tool_finds_a_server_kept_for_its_project_in_the_users_file() {
        let h = fake_home("mcp-name-local");
        let r = roots(&h);
        let proj = h.join("proj");
        let key = proj.to_string_lossy().replace('\\', "/").to_uppercase() + "/";
        put(
            &r.claude_json,
            &json!({"projects": {
                key: {"mcpServers": {"my.local": {"command": "l"}}},
                "C:/other": {"mcpServers": {"elsewhere": {"command": "e"}}}
            }})
            .to_string(),
        );
        assert_eq!(
            mcp_server_name(&r, Some(&proj), "mcp__my_local__t").as_deref(),
            Some("my.local")
        );
        assert_eq!(mcp_server_name(&r, Some(&proj), "mcp__elsewhere__t"), None);
        assert_eq!(mcp_server_name(&r, None, "mcp__my_local__t"), None);
    }

    // A plugin that is turned off, or that has no install folder on record, brings no server.
    #[test]
    fn a_plugin_that_is_off_or_not_installed_names_no_server() {
        let h = fake_home("mcp-name-plugin-off");
        let r = roots(&h);
        let cache = h.join("plugcache");
        put(
            &r.claude_settings,
            &json!({"enabledPlugins": {"off@mk": false, "gone@mk": true, "on@mk": true}}).to_string(),
        );
        let installed = json!([{"installPath": cache.to_string_lossy()}]);
        put(
            &r.claude_dir.join("plugins").join("installed_plugins.json"),
            &json!({"plugins": {"off@mk": installed, "on@mk": installed}}).to_string(),
        );
        put(
            &cache.join(".mcp.json"),
            &json!({"mcpServers": {"srv": {"command": "p"}}}).to_string(),
        );
        assert_eq!(
            mcp_server_name(&r, None, "mcp__plugin_on_srv__t").as_deref(),
            Some("srv")
        );
        assert_eq!(mcp_server_name(&r, None, "mcp__plugin_off_srv__t"), None);
        assert_eq!(mcp_server_name(&r, None, "mcp__plugin_gone_srv__t"), None);
    }

    // The tool ran, so its server is on whatever a file says now: one turned off, not approved, or written with no
    // command or address is named all the same, and still keeps two that collide from being told apart.
    #[test]
    fn a_server_that_is_off_or_has_nothing_to_start_is_still_named() {
        let h = fake_home("mcp-name-off");
        let r = roots(&h);
        let proj = h.join("proj");
        put(
            &proj.join(".mcp.json"),
            &json!({"mcpServers": {"off.one": {"command": "o"}, "empty.one": {}, "two.x": {"url": "u"}, "two x": 1}})
                .to_string(),
        );
        put(
            &proj.join(".claude").join("settings.local.json"),
            &json!({"disabledMcpjsonServers": ["off.one", "two x"]}).to_string(),
        );
        for (tool, server) in [
            ("mcp__off_one__t", Some("off.one")),
            ("mcp__empty_one__t", Some("empty.one")),
            ("mcp__two_x__t", None),
        ] {
            assert_eq!(mcp_server_name(&r, Some(&proj), tool).as_deref(), server, "{tool}");
        }
    }

    // A file that doesn't parse names no server, and the servers of the other files are still found.
    #[test]
    fn a_file_that_does_not_parse_leaves_the_other_files_servers() {
        let (r, proj) = project_with_a_server("mcp-name-unparsable");
        let names = McpNames::default();
        std::fs::write(proj.join(".mcp.json"), "{").unwrap();
        assert_eq!(names.name(&r, Some(&proj), "mcp__usr__t").as_deref(), Some("usr"));
        assert_eq!(names.name(&r, Some(&proj), "mcp__docs_site__t"), None);
        // Put right, it is read again.
        put(
            &proj.join(".mcp.json"),
            &json!({"mcpServers": {"docs.site": {"command": "d"}}}).to_string(),
        );
        assert_eq!(
            names.name(&r, Some(&proj), "mcp__docs_site__t").as_deref(),
            Some("docs.site")
        );
    }

    /// A project folder with its own server, `docs.site`, beside a user-level one, `usr`.
    fn project_with_a_server(name: &str) -> (ExtRoots, PathBuf) {
        let h = fake_home(name);
        let r = roots(&h);
        put(
            &r.claude_json,
            &json!({"mcpServers": {"usr": {"command": "u"}}}).to_string(),
        );
        let proj = h.join("proj");
        put(
            &proj.join(".mcp.json"),
            &json!({"mcpServers": {"docs.site": {"command": "d"}}}).to_string(),
        );
        (r, proj)
    }

    /// The paths each list `names` keeps was stamped with, beside whether that list is keyed by a project.
    /// `Files::json` stamps every file it is asked about before it reads it, so a path here was read or looked for.
    fn stamped(names: &McpNames) -> Vec<(bool, PathBuf)> {
        let lists = names.0.lock().unwrap();
        lists
            .iter()
            .flat_map(|(key, list)| list.stamps.iter().map(|(path, _)| (key.3.is_some(), path.clone())))
            .collect()
    }

    /// Asserts that the lists `names` keeps under no project hold a stamp, and that none of them is of a path in `proj`.
    fn read_nothing_in(names: &McpNames, proj: &Path) {
        let without: Vec<PathBuf> = stamped(names)
            .into_iter()
            .filter(|(keyed, _)| !keyed)
            .map(|(_, path)| path)
            .collect();
        assert!(!without.is_empty(), "no list was kept under no project");
        for path in without {
            assert!(!path.starts_with(proj), "{} was read or stamped", path.display());
        }
    }

    // #502: a hook's `cwd` that leads through a link to a network location (a junction to `\\host\share`, or a link to
    // a mapped network drive) is never read: Windows would connect to the host and send the person's credentials
    // (ADR 0008). Once the file guard's walk refuses, the names are those found without the project, the user's own
    // servers still among them.
    #[test]
    fn a_project_behind_a_refused_link_is_never_read() {
        let (r, proj) = project_with_a_server("mcp-name-refused-link");
        let asked = std::cell::Cell::new(0);
        let refuse = |_: &Path| {
            asked.set(asked.get() + 1);
            true
        };
        let names = McpNames::default();
        assert_eq!(
            names.name_with(&r, Some(&proj), "mcp__docs_site__search", &refuse),
            None
        );
        assert_eq!(
            names.name_with(&r, Some(&proj), "mcp__usr__t", &refuse).as_deref(),
            Some("usr")
        );
        assert!(asked.get() > 0, "the walk was never asked");
        // No file in the folder was read or stamped, and no list was kept under it.
        read_nothing_in(&names, &proj);
        assert!(stamped(&names).iter().all(|(keyed, _)| !keyed));
        // The same folder, when the walk lets it through, is read.
        assert_eq!(
            McpNames::default()
                .name_with(&r, Some(&proj), "mcp__docs_site__search", &|_| false)
                .as_deref(),
            Some("docs.site")
        );
    }

    // #502: a list kept from when the folder was local is not asked about its files once the folder leads off this PC,
    // since asking a file's stamp follows links as a read does.
    #[test]
    fn a_kept_list_is_not_used_once_its_folder_is_refused() {
        let (r, proj) = project_with_a_server("mcp-name-refused-later");
        let names = McpNames::default();
        assert_eq!(
            names
                .name_with(&r, Some(&proj), "mcp__docs_site__search", &|_| false)
                .as_deref(),
            Some("docs.site")
        );
        assert_eq!(
            names.name_with(&r, Some(&proj), "mcp__docs_site__search", &|_| true),
            None
        );
        // The refused call read under no project: no file in the folder was read or stamped for it.
        read_nothing_in(&names, &proj);
    }

    // #502: the walk is asked about each file the project is read from, so a link on the way to any one of them (a
    // `.claude` junction, a `.mcp.json` linked to a share) is enough to read none.
    #[test]
    fn one_refused_file_keeps_the_whole_project_unread() {
        let (r, proj) = project_with_a_server("mcp-name-refused-file");
        for file in [
            proj.join(".claude").join("settings.local.json"),
            proj.join(".claude").join("settings.json"),
            proj.join(".mcp.json"),
        ] {
            let names = McpNames::default();
            assert_eq!(
                names.name_with(&r, Some(&proj), "mcp__docs_site__search", &|path| path == file),
                None,
                "{} was not walked",
                file.display()
            );
            read_nothing_in(&names, &proj);
            assert!(stamped(&names).iter().all(|(keyed, _)| !keyed));
        }
    }

    // A claude.ai connector (`mcp__claude_ai_<Name>__…`) is in no config file (research 2026-11-06-usage-and-measure.md).
    #[test]
    fn a_connector_or_an_unknown_server_is_not_found() {
        let h = fake_home("mcp-name-none");
        let r = roots(&h);
        put(
            &r.claude_json,
            &json!({"mcpServers": {"context7": {"command": "y"}}}).to_string(),
        );
        assert_eq!(mcp_server_name(&r, None, "mcp__claude_ai_Gmail__search"), None);
        assert_eq!(mcp_server_name(&r, None, "mcp__gone__x"), None);
        assert_eq!(mcp_server_name(&r, None, "Bash"), None);
    }

    // Two names that Claude Code turns into one: which server ran isn't known, so neither is named.
    #[test]
    fn servers_whose_tool_names_collide_are_not_named() {
        let h = fake_home("mcp-name-collide");
        let r = roots(&h);
        put(
            &r.claude_json,
            &json!({"mcpServers": {"My Server": {"command": "x"}, "My.Server": {"command": "y"}, "a": {"command": "a"}, "a__b": {"command": "b"}}}).to_string(),
        );
        assert_eq!(mcp_server_name(&r, None, "mcp__My_Server__search"), None);
        assert_eq!(mcp_server_name(&r, None, "mcp__a__b__x"), None);
        assert_eq!(mcp_server_name(&r, None, "mcp__a__tool").as_deref(), Some("a"));
    }

    /// Writes `text` over `path` and puts back the modified time it had, as if the file had not changed.
    fn rewrite_keeping_time(path: &Path, text: &str) {
        let was = std::fs::metadata(path).unwrap().modified().unwrap();
        std::fs::write(path, text).unwrap();
        set_time(path, was);
    }

    fn set_time(path: &Path, time: std::time::SystemTime) {
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    // The owner's ruling on #460: the hook reads the server list once and keeps it, so an MCP call doesn't parse the
    // files again while their modified times stay the same.
    #[test]
    fn a_second_call_with_unchanged_files_does_not_parse_them_again() {
        let h = fake_home("mcp-cache-kept");
        let r = roots(&h);
        let names = McpNames::default();
        put(
            &r.claude_json,
            &json!({"mcpServers": {"aaaa": {"command": "x"}}}).to_string(),
        );
        assert_eq!(names.name(&r, None, "mcp__aaaa__t").as_deref(), Some("aaaa"));
        // Same length, same modified time: a parse would find "bbbb".
        rewrite_keeping_time(
            &r.claude_json,
            &json!({"mcpServers": {"bbbb": {"command": "x"}}}).to_string(),
        );
        assert_eq!(names.name(&r, None, "mcp__aaaa__t").as_deref(), Some("aaaa"));
        assert_eq!(names.name(&r, None, "mcp__bbbb__t"), None);
    }

    // A file whose modified time changes is read again: a server renamed in it is found by its new name. Same length,
    // so only the time tells the change.
    #[test]
    fn a_changed_modified_time_finds_a_renamed_server() {
        let h = fake_home("mcp-cache-renamed");
        let r = roots(&h);
        let cache = h.join("plugcache");
        put(
            &r.claude_settings,
            &json!({"enabledPlugins": {"gh@mk": true}}).to_string(),
        );
        put(
            &r.claude_dir.join("plugins").join("installed_plugins.json"),
            &json!({"plugins": {"gh@mk": [{"installPath": cache.to_string_lossy()}]}}).to_string(),
        );
        let mcp = cache.join(".mcp.json");
        put(&mcp, &json!({"mcpServers": {"aaaa": {"command": "x"}}}).to_string());
        let names = McpNames::default();
        assert_eq!(names.name(&r, None, "mcp__plugin_gh_aaaa__t").as_deref(), Some("aaaa"));
        let was = std::fs::metadata(&mcp).unwrap().modified().unwrap();
        std::fs::write(&mcp, json!({"mcpServers": {"bbbb": {"command": "x"}}}).to_string()).unwrap();
        set_time(&mcp, was + std::time::Duration::from_secs(5));
        assert_eq!(names.name(&r, None, "mcp__plugin_gh_bbbb__t").as_deref(), Some("bbbb"));
        assert_eq!(names.name(&r, None, "mcp__plugin_gh_aaaa__t"), None);
    }

    // A file that appears, or goes away, is read: a project's `.mcp.json` made after the first call is found.
    #[test]
    fn a_file_that_appears_or_goes_away_is_read() {
        let h = fake_home("mcp-cache-appears");
        let r = roots(&h);
        let proj = h.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let names = McpNames::default();
        assert_eq!(names.name(&r, Some(&proj), "mcp__late__t"), None);
        put(
            &proj.join(".mcp.json"),
            &json!({"mcpServers": {"late": {"command": "x"}}}).to_string(),
        );
        assert_eq!(names.name(&r, Some(&proj), "mcp__late__t").as_deref(), Some("late"));
        std::fs::remove_file(proj.join(".mcp.json")).unwrap();
        assert_eq!(names.name(&r, Some(&proj), "mcp__late__t"), None);
    }

    // Review of #460: on Windows two folders that differ only in case are one folder, but elsewhere they are two, each
    // with its own servers. The key folds case only on Windows, and elsewhere is the path as given.
    #[test]
    fn a_folders_case_counts_only_off_windows() {
        let (upper, lower) = (Path::new("/x/Proj"), Path::new("/x/proj"));
        assert_ne!(folder_key(upper, false), folder_key(lower, false));
        assert_eq!(folder_key(upper, false), "/x/Proj");
        assert_eq!(
            folder_key(Path::new(r"C:\X\Proj\"), true),
            folder_key(Path::new("c:/x/proj"), true)
        );
    }

    // Off Windows, folders that differ only in case keep their own servers. Linux only: the test needs a case-sensitive
    // file system, and macOS's is not by default.
    #[cfg(target_os = "linux")]
    #[test]
    fn folders_that_differ_in_case_keep_their_own_servers_on_linux() {
        let h = fake_home("mcp-cache-case");
        let r = roots(&h);
        let (upper, lower) = (h.join("Proj"), h.join("proj"));
        put(
            &upper.join(".mcp.json"),
            &json!({"mcpServers": {"upper": {"command": "x"}}}).to_string(),
        );
        put(
            &lower.join(".mcp.json"),
            &json!({"mcpServers": {"lower": {"command": "x"}}}).to_string(),
        );
        let names = McpNames::default();
        assert_eq!(names.name(&r, Some(&upper), "mcp__upper__t").as_deref(), Some("upper"));
        assert_eq!(names.name(&r, Some(&lower), "mcp__lower__t").as_deref(), Some("lower"));
    }

    // Each project folder keeps its own servers: a second project's call reads that project's files.
    #[test]
    fn each_project_folder_keeps_its_own_servers() {
        let h = fake_home("mcp-cache-projects");
        let r = roots(&h);
        let (one, two) = (h.join("one"), h.join("two"));
        put(
            &one.join(".mcp.json"),
            &json!({"mcpServers": {"first": {"command": "x"}}}).to_string(),
        );
        put(
            &two.join(".mcp.json"),
            &json!({"mcpServers": {"second": {"command": "x"}}}).to_string(),
        );
        let names = McpNames::default();
        assert_eq!(names.name(&r, Some(&one), "mcp__first__t").as_deref(), Some("first"));
        assert_eq!(names.name(&r, Some(&two), "mcp__second__t").as_deref(), Some("second"));
        assert_eq!(names.name(&r, Some(&two), "mcp__first__t"), None);
        assert_eq!(names.name(&r, Some(&one), "mcp__first__t").as_deref(), Some("first"));
    }
}
