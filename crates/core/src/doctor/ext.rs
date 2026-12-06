//! The Doctor's MCP-server and skill items: each CLI's inventory in, report items out. No I/O except `skill_files`.
//! This module knows no CLI's file names or rules; those live in the readers under `agents/<cli>/extensions.rs`.

use std::path::{Path, PathBuf};

use marshell_protocol::doctor::{DoctorGroup, DoctorItem};

use super::checks::display_name;
use crate::config::hash::hash_bytes;

const ORDER: [&str; 5] = ["claude", "codex", "antigravity", "qwen", "copilot"];
const FIX_NOTE: &str = " The fix turns it off and doesn't delete it.";

/// Where the CLI's files are, as the server resolved them. A reader never reads the environment.
pub struct ExtRoots {
    /// The user home (UNC in a distro).
    pub home: PathBuf,
    /// CLAUDE_CONFIG_DIR or `<home>/.claude`.
    pub claude_dir: PathBuf,
    /// `<CLAUDE_CONFIG_DIR>/.claude.json` or `<home>/.claude.json`.
    pub claude_json: PathBuf,
    /// AppState's claude_settings_path.
    pub claude_settings: PathBuf,
    /// CODEX_HOME or `<home>/.codex`.
    pub codex_home: PathBuf,
    /// `<home>/.qwen`. This field, `qwen_runtime` and the `copilot_` ones stay at their defaults, since the Doctor
    /// reads no recognised harness (#353); they stay only for those adapters' own code until #359 and #360 delete it.
    pub qwen_dir: PathBuf,
    /// Marshell's own `ENABLE_TOOL_SEARCH`, which Claude Code reads when the user settings don't set it.
    pub claude_tool_search: Option<String>,
    /// `qwen_dir`: where Qwen Code keeps its chats.
    pub qwen_runtime: PathBuf,
    /// `<home>/.gemini`.
    pub gemini_dir: PathBuf,
    /// `<home>/.copilot`.
    pub copilot_dir: PathBuf,
    /// Always false: COPILOT_HOME isn't read.
    pub copilot_home_set: bool,
    /// Always false: COPILOT_OFFLINE isn't read.
    pub copilot_offline: bool,
}

impl ExtRoots {
    /// Every CLI folder at its default under `home`, with no environment read.
    pub fn under(home: &Path) -> ExtRoots {
        ExtRoots {
            home: home.to_path_buf(),
            claude_dir: home.join(".claude"),
            claude_json: home.join(".claude.json"),
            claude_settings: home.join(".claude").join("settings.json"),
            codex_home: home.join(".codex"),
            qwen_dir: home.join(".qwen"),
            claude_tool_search: None,
            qwen_runtime: home.join(".qwen"),
            gemini_dir: home.join(".gemini"),
            copilot_dir: home.join(".copilot"),
            copilot_home_set: false,
            copilot_offline: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    User,
    Project(PathBuf),
    Plugin(String),
    Bundled,
    /// Comes with the CLI, and is judged and switched like the person's own (Copilot CLI's GitHub server).
    BuiltIn,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Switch {
    /// Adds `name` to the JSON array at `pointer` in `file`; a missing file or key starts an empty array.
    JsonAdd {
        file: PathBuf,
        pointer: String,
        name: String,
    },
    /// Sets `pointer` in `file` to the JSON text `value`.
    JsonSet {
        file: PathBuf,
        pointer: String,
        value: String,
    },
    /// Codex: `[mcp_servers.<name>] enabled = false` in `file`.
    CodexServer { file: PathBuf, name: String },
    /// Codex: a `[[skills.config]]` table `{ path = "<skill>", enabled = false }` in `file`.
    CodexSkill { file: PathBuf, skill: PathBuf },
}

/// Why an item has no switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoSwitch {
    ClaudeUser,
    Shared(PathBuf),
    Plugin(String),
    NoSkillSwitch,
    Bundled,
    /// The file the switch writes can't be edited safely: it doesn't parse, the config guard refuses it, or it is too
    /// large, read-only or unreadable.
    CantEdit(PathBuf),
    /// The CLI turns items off by name, and another item in use has this name.
    SameName,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandState {
    Found,
    /// An absolute path that isn't there.
    Missing,
    /// A bare name the PATH check doesn't find.
    NotOnPath,
    NotChecked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transport {
    Stdio { command: String, state: CommandState },
    Remote,
    Nothing,
}

/// How a CLI starts a stdio server, for "Measure MCP servers".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub command: String,
    pub args: Vec<String>,
    /// The entry's own variables, as written. Never shown or logged.
    pub env: Vec<(String, String)>,
    pub inherit: Inherit,
    /// Variables the CLI sets for the server itself (CLAUDE_PROJECT_DIR, CLAUDE_PLUGIN_ROOT).
    pub set: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
    pub expand: Expand,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inherit {
    All,
    Only(Vec<String>),
}

/// How the CLI expands variables in command, args, env values and cwd.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expand {
    None,
    /// `${VAR}`, `${VAR:-default}`
    Braces,
    /// `$VAR`, `${VAR}`
    Dollar,
    /// `$VAR`, `${VAR}`, `${VAR:-default}`
    DollarDefault,
}

/// Why a server isn't started by "Measure MCP servers".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotMeasured {
    Remote,
    NotApproved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CostRule {
    pub listing: Listing,
    /// A tool whose `_meta` has this key set to `true` loads in full whatever `listing` says.
    pub always_load_meta: Option<&'static str>,
    /// When set, only these tools count.
    pub only: Option<Vec<String>>,
    /// These tools never count.
    pub except: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listing {
    /// Each tool's full definition: `prefix` + name, its description cut at `desc_cap`, its input schema.
    Full { prefix: String, desc_cap: Option<usize> },
    /// Each tool's name (`prefix` + name), and the server's instructions cut at `instructions_cap` (Claude Code).
    Names {
        prefix: String,
        instructions_cap: Option<usize>,
    },
    /// One line: `namespace`, and the first line of the instructions cut at `cap` (Codex).
    Namespace { namespace: String, cap: usize },
    /// `heading`, then each tool's name and the first line of its description, cut at `cap` (Qwen Code).
    FirstLines { heading: String, cap: usize },
    /// Each tool's name only (Antigravity).
    NamesOnly,
    /// Claude Code's `auto:N`: Full while every such server's full cost totals under `percent`% of 200,000 tokens,
    /// else Names.
    FullUnder {
        percent: u32,
        prefix: String,
        desc_cap: Option<usize>,
        instructions_cap: Option<usize>,
    },
}

impl CostRule {
    /// A rule that lists each tool's name only, with no filter.
    pub fn names_only() -> CostRule {
        CostRule {
            listing: Listing::NamesOnly,
            always_load_meta: None,
            only: None,
            except: Vec::new(),
        }
    }
}

/// How the CLI's history names a server's calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsedAs {
    ToolPrefix(String),
    Server(String),
    Unknown,
}

/// How the CLI's history names a skill's use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillUse {
    Name(String),
    File(PathBuf),
}

/// The move hint of a broad-scope item: (name, project) -> the sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(unpredictable_function_pointer_comparisons)]
pub struct Hints {
    pub move_server: fn(&str, &Path) -> String,
    pub move_skill: fn(&str, &Path) -> String,
}

impl Default for Hints {
    fn default() -> Self {
        fn generic(_: &str, _: &Path) -> String {
            "Move it to that project.".to_string()
        }
        Hints {
            move_server: generic,
            move_skill: generic,
        }
    }
}

/// Claude Code and Qwen Code both name a tool's server with every character outside `[A-Za-z0-9_-]` turned into `_`.
pub fn sanitize_tool_part(name: &str) -> String {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    pub file: PathBuf,
    pub origin: Origin,
    pub transport: Transport,
    pub off: bool,
    pub switch: Result<Switch, NoSwitch>,
    pub launch: Result<Launch, NotMeasured>,
    pub cost: CostRule,
    pub used_as: UsedAs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillState {
    Ok,
    NoBlock,
    Missing(&'static str),
    BadName,
    /// A field over the CLI's limit: (field, limit in characters). The CLI refuses the skill (Copilot CLI).
    TooLong(&'static str, usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    /// The skill's SKILL.md.
    pub file: PathBuf,
    pub origin: Origin,
    pub state: SkillState,
    /// What the CLI lists besides the name: `description` (+ `when_to_use` for Claude Code), in characters.
    pub listed_chars: usize,
    /// The description's first line, in characters (Qwen Code's cut).
    pub first_line_chars: usize,
    /// Listed by name only (Claude Code's `"name-only"`).
    pub name_only: bool,
    pub off: bool,
    pub hidden: bool,
    pub switch: Result<Switch, NoSwitch>,
    pub used_as: Vec<SkillUse>,
    /// The skill folder's creation time, epoch ms.
    pub created_ms: Option<u64>,
}

/// The skill folder's creation time in epoch ms, for `Skill::created_ms`.
pub fn created_ms(skill_file: &Path) -> Option<u64> {
    let t = std::fs::metadata(skill_file.parent()?).ok()?.created().ok()?;
    u64::try_from(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis()).ok()
}

/// What a CLI cuts. Set by its reader.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Caps {
    pub per_skill: Option<usize>,
    pub listing_first_line_over: Option<usize>,
    /// The CLI describes skills in full up to this many characters of listing and only names the rest (Copilot CLI).
    /// The reader sets `name_only` on the skills past it.
    pub listing_named_over: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inventory {
    pub agent: &'static str,
    pub distro: Option<String>,
    /// The CLI is on this machine; an inventory of a CLI that isn't gives no item.
    pub found: bool,
    pub caps: Caps,
    pub servers: Vec<Server>,
    pub skills: Vec<Skill>,
    /// Config files that exist and don't parse: (file, message).
    pub unreadable: Vec<(PathBuf, String)>,
    /// Every config file the reader looked for, there or not, empty or not: the Doctor stamps them, so one made or
    /// changed during a run means one more run (#309).
    pub read: Vec<PathBuf>,
    pub hints: Hints,
    /// One sentence about how this CLI's cost is counted, if it needs one.
    pub cost_note: Option<&'static str>,
}

/// What an `unreadable` file's message says, in one sentence that never quotes the file: the Info item shows it, and a
/// parser's own message can repeat the line it stopped at, which can hold a token.
pub mod unreadable {
    use std::io::ErrorKind;

    pub const NOT_UTF8: &str = "It isn't UTF-8 text.";
    pub const CANT_READ: &str = "It can't be read.";

    /// `It doesn't parse (line N).`, or `It doesn't parse.` when the line isn't known.
    pub fn doesnt_parse(line: Option<usize>) -> String {
        match line {
            Some(n) => format!("It doesn't parse (line {n})."),
            None => "It doesn't parse.".to_string(),
        }
    }

    /// For a file that couldn't be read as text.
    pub fn io(e: &std::io::Error) -> String {
        match e.kind() {
            ErrorKind::InvalidData => NOT_UTF8.to_string(),
            _ => CANT_READ.to_string(),
        }
    }

    /// For JSON(C) text that doesn't parse: the line the parser reports.
    pub fn json(text: &str) -> String {
        doesnt_parse(crate::config::jsonc::parse_problem(text).and_then(|(line, _)| usize::try_from(line).ok()))
    }

    /// For TOML that doesn't parse: the line the error's span starts on.
    pub fn toml(text: &str, e: &toml_edit::TomlError) -> String {
        doesnt_parse(e.span().map(|span| {
            let start = span.start.min(text.len());
            text.as_bytes()[..start].iter().filter(|b| **b == b'\n').count() + 1
        }))
    }
}

/// The first 8 hex digits of `hash_bytes("<file>\n<name>")`, with the file as `display()` prints it.
pub fn key(file: &Path, name: &str) -> String {
    hash_bytes(format!("{}\n{name}", file.display()).as_bytes())[..8].to_string()
}

/// An item's key: `key(file, name)`, with a project item's folder added to the name, because one file can hold the
/// same name for several projects (Claude Code's local-scope servers in `~/.claude.json`).
pub(crate) fn item_key(file: &Path, origin: &Origin, name: &str) -> String {
    match origin {
        Origin::Project(p) => key(
            file,
            &format!(
                "{}
{name}",
                p.display()
            ),
        ),
        _ => key(file, name),
    }
}

/// What the report knows besides the inventories: the usage store, the last measurement, the projects Marshell has
/// seen and the time. Every engine function takes `now_ms`; only the server reads the clock.
#[derive(Default)]
pub struct Signals<'a> {
    pub usage: Option<&'a super::usage::UsageStore>,
    pub measured: Option<&'a super::measure::Measurements>,
    pub projects: &'a [PathBuf],
    pub now_ms: u64,
}

/// The report's items for these inventories.
pub fn items(inv: &[Inventory], sig: &Signals) -> Vec<DoctorItem> {
    build(inv, sig).into_iter().map(|(item, _)| item).collect()
}

/// The switch of the fixable item `id` in these inventories, or None.
pub fn switch_of(inv: &[Inventory], sig: &Signals, id: &str) -> Option<Switch> {
    build(inv, sig)
        .into_iter()
        .find(|(item, _)| item.fixable && item.id == id)
        .and_then(|(_, sw)| sw)
}

/// Every `<dir>/<folder>/SKILL.md`, sorted by folder name. A missing dir is empty. Folders starting with `.` are
/// left to the readers. `listed` gets `dir` and each folder's `SKILL.md`, there or not, for the Doctor to stamp: a skill
/// folder added changes `dir`'s time, and a `SKILL.md` written into a folder that was there is a file that appeared
/// (#327 review).
pub fn skill_files(dir: &Path, listed: &mut Vec<PathBuf>) -> Vec<(String, PathBuf)> {
    listed.push(dir.to_path_buf());
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || !e.path().is_dir() {
                return None;
            }
            let file = e.path().join("SKILL.md");
            listed.push(file.clone());
            file.is_file().then_some((name, file))
        })
        .collect();
    out.sort();
    out
}

fn rank(agent: &str) -> usize {
    ORDER.iter().position(|a| *a == agent).unwrap_or(ORDER.len())
}

fn build(inv: &[Inventory], sig: &Signals) -> Vec<(DoctorItem, Option<Switch>)> {
    let mut sorted: Vec<&Inventory> = inv.iter().collect();
    sorted.sort_by(|a, b| (&a.distro, rank(a.agent)).cmp(&(&b.distro, rank(b.agent))));
    let mut out = Vec::new();
    for i in sorted.into_iter().filter(|i| i.found) {
        let start = out.len();
        inventory_items(i, &mut out);
        super::measure::items(i, sig.measured, &mut out);
        // An item key that already has a Broken item ("can't start", "doesn't load", "didn't start") gets no usage verdict.
        let broken: std::collections::HashSet<String> = out[start..]
            .iter()
            .filter_map(|(item, _)| {
                ["mcp", "skill", "mcpfail"].iter().find_map(|kind| {
                    let rest = item.id.strip_prefix(&format!("{kind}.{}.", i.agent))?;
                    Some(rest.split('@').next().unwrap_or(rest).to_string())
                })
            })
            .collect();
        super::usage::items(
            i,
            sig.usage,
            &|k| broken.contains(k),
            sig.projects,
            sig.now_ms,
            &mut out,
        );
    }
    out
}

/// `1024` as `1,024`.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub(crate) fn tokens(chars: usize) -> usize {
    chars.div_ceil(4)
}

/// Why an item can't be fixed. `kind` is `server` or `skill`, and `name` the item's name.
fn cannot_fix_of(no: &NoSwitch, cli: &str, kind: &str, name: &str) -> String {
    match no {
        NoSwitch::ClaudeUser => format!(
            "Claude Code can turn a user-level server off only per project. To remove it, run claude mcp remove {name} -s user."
        ),
        NoSwitch::SameName => {
            let name = if kind == "skill" {
                name.rsplit(':').next().unwrap_or(name)
            } else {
                name
            };
            format!("{cli} turns {kind}s off by name, and another {kind} named {name} is in use.")
        }
        NoSwitch::CantEdit(f) => format!(
            "Marshell can't edit {} safely, so it leaves the file alone. Turn the {kind} off in {cli}.",
            f.display()
        ),
        NoSwitch::Shared(f) => format!(
            "Only {}, which the project shares, can turn it off. Marshell doesn't edit a project's shared files.",
            f.display()
        ),
        NoSwitch::Plugin(p) => format!("It comes from the plugin {p}, whose next update would undo a change."),
        NoSwitch::NoSkillSwitch => format!("{cli} has no switch for one skill."),
        NoSwitch::Bundled => format!("It comes with {cli}."),
    }
}

fn inventory_items(inv: &Inventory, out: &mut Vec<(DoctorItem, Option<Switch>)>) {
    let cli = display_name(inv.agent);
    let suffix = inv.distro.as_ref().map(|d| format!("@{d}")).unwrap_or_default();
    let place = inv.distro.as_ref().map(|d| format!(" in {d}")).unwrap_or_default();
    let mk = |id: String, group: DoctorGroup, title: String, detail: String, path: Option<&Path>| DoctorItem {
        id,
        agent: Some(inv.agent.to_string()),
        distro: inv.distro.clone(),
        group,
        title,
        detail,
        fixable: false,
        cannot_fix: None,
        path: path.map(|p| p.display().to_string()),
        open_agents: false,
        unchecked: false,
        action: None,
        loads: Vec::new(),
        opens: Vec::new(),
    };

    // 1. Files that don't parse.
    let mut unreadable: Vec<&(PathBuf, String)> = inv.unreadable.iter().collect();
    unreadable.sort();
    for (file, message) in unreadable {
        let file_name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        out.push((
            mk(
                format!("extfile.{}.{}{suffix}", inv.agent, key(file, "")),
                DoctorGroup::Info,
                format!("{cli}'s {file_name}{place} can't be read"),
                format!("{message} What it sets for MCP servers and skills wasn't checked."),
                Some(file),
            ),
            None,
        ));
    }

    // 2. Servers that can't start.
    let mut servers: Vec<&Server> = inv
        .servers
        .iter()
        .filter(|s| !s.off && s.origin != Origin::Bundled)
        .collect();
    servers.sort_by(|a, b| (&a.name, &a.file).cmp(&(&b.name, &b.file)));
    for s in servers {
        let (why, unchecked) = match &s.transport {
            Transport::Stdio {
                command,
                state: CommandState::Missing,
            } => (format!("Its command, {command}, isn't on this PC."), false),
            Transport::Stdio {
                command,
                state: CommandState::NotOnPath,
            } => (
                format!("Its command, {command}, isn't on the PATH Marshell's terminals get."),
                true,
            ),
            Transport::Nothing => ("Its entry has no command and no URL.".to_string(), false),
            _ => continue,
        };
        let mut item = mk(
            format!("mcp.{}.{}{suffix}", inv.agent, item_key(&s.file, &s.origin, &s.name)),
            DoctorGroup::Broken,
            format!("{cli}'s MCP server {}{place} can't start", s.name),
            why,
            Some(&s.file),
        );
        item.unchecked = unchecked;
        let switch = fixability(&mut item, &s.switch, cli, "server", &s.name);
        out.push((item, switch));
    }

    // 3. Skills that don't load.
    let mut skills: Vec<&Skill> = inv
        .skills
        .iter()
        .filter(|s| !s.off && s.origin != Origin::Bundled)
        .collect();
    skills.sort_by(|a, b| (&a.name, &a.file).cmp(&(&b.name, &b.file)));
    for s in &skills {
        let why = match &s.state {
            SkillState::Ok => continue,
            SkillState::NoBlock => "Its SKILL.md doesn't start with a --- block that closes.".to_string(),
            SkillState::Missing(field) => format!("Its SKILL.md has no {field}."),
            SkillState::BadName => format!("Its name has characters {cli} refuses."),
            SkillState::TooLong(field, limit) => format!("Its {field} is over {} characters.", thousands(*limit)),
        };
        let mut item = mk(
            format!("skill.{}.{}{suffix}", inv.agent, item_key(&s.file, &s.origin, &s.name)),
            DoctorGroup::Broken,
            format!("{cli}'s skill {}{place} doesn't load", s.name),
            why,
            Some(&s.file),
        );
        let switch = fixability(&mut item, &s.switch, cli, "skill", &s.name);
        out.push((item, switch));
    }

    // 4. Descriptions the CLI cuts.
    if let Some(cap) = inv.caps.per_skill {
        for s in skills
            .iter()
            .filter(|s| !s.hidden && !s.name_only && s.listed_chars > cap)
        {
            let mut item = mk(
                format!(
                    "skilldesc.{}.{}{suffix}",
                    inv.agent,
                    item_key(&s.file, &s.origin, &s.name)
                ),
                DoctorGroup::Waste,
                format!("{cli}'s skill {}{place} has a description {cli} cuts", s.name),
                format!("It is {} characters, and {cli} keeps the first {cap}.", s.listed_chars),
                Some(&s.file),
            );
            item.cannot_fix = Some("Shorten the description in its SKILL.md.".into());
            out.push((item, None));
        }
    }

    // 5 and 6. The listing cut and the cost, over the skills that are listed. A skill that doesn't load isn't listed.
    let listed: Vec<&Skill> = inv
        .skills
        .iter()
        .filter(|s| !s.off && !s.hidden && s.state == SkillState::Ok)
        .collect();
    let full_chars = |s: &Skill| -> usize {
        let desc = if s.name_only {
            0
        } else {
            inv.caps.per_skill.map_or(s.listed_chars, |c| s.listed_chars.min(c))
        };
        s.name.chars().count() + desc
    };
    let uncut_total: usize = listed
        .iter()
        .filter(|s| s.origin != Origin::Bundled)
        .map(|s| full_chars(s))
        .sum();
    let cut = inv.caps.listing_first_line_over.filter(|cap| uncut_total > *cap);
    if let Some(cap) = cut {
        let mut item = mk(
            format!("skilllisting.{}{suffix}", inv.agent),
            DoctorGroup::Waste,
            format!("{cli}{place} cuts its skills' descriptions to their first line"),
            format!("Its skill listing is {uncut_total} characters, over the {cap} it keeps in full."),
            None,
        );
        item.cannot_fix = Some("Shorten the longest descriptions, or turn off skills you don't use.".into());
        out.push((item, None));
    }
    if let Some(cap) = inv.caps.listing_named_over {
        let named = listed
            .iter()
            .filter(|s| s.name_only && s.origin != Origin::Bundled)
            .count();
        if named > 0 {
            let mut item = mk(
                format!("skilllisting.{}{suffix}", inv.agent),
                DoctorGroup::Waste,
                format!(
                    "{cli}{place} lists {} by name only",
                    if named == 1 {
                        "1 skill".to_string()
                    } else {
                        format!("{named} skills")
                    }
                ),
                format!(
                    "Its skill listing is over the {} characters it describes in full, so the skills past that get no description.",
                    thousands(cap)
                ),
                None,
            );
            item.cannot_fix = Some("Shorten the longest descriptions, or turn off skills you don't use.".into());
            out.push((item, None));
        }
    }
    if !listed.is_empty() {
        let counted = |s: &Skill| -> usize {
            if cut.is_some() && s.origin != Origin::Bundled && !s.name_only {
                s.name.chars().count() + s.first_line_chars
            } else {
                full_chars(s)
            }
        };
        let total: usize = listed.iter().map(|s| counted(s)).sum();
        let mut largest: Vec<(usize, &str)> = listed.iter().map(|s| (counted(s), s.name.as_str())).collect();
        largest.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
        let top: Vec<String> = largest
            .iter()
            .take(3)
            .map(|(c, n)| format!("{n} ({})", tokens(*c)))
            .collect();
        out.push((
            mk(
                format!("skillcost.{}{suffix}", inv.agent),
                DoctorGroup::Info,
                format!(
                    "{cli}'s skills{place} add about {} tokens to each session",
                    tokens(total)
                ),
                format!(
                    "{} listed, by name and description. The largest: {}.",
                    if listed.len() == 1 {
                        "1 skill is".to_string()
                    } else {
                        format!("{} skills are", listed.len())
                    },
                    top.join(", ")
                ),
                None,
            ),
            None,
        ));
    }
}

/// Sets `fixable` and `cannot_fix` (and the fix note) on a Broken item from its switch.
pub(crate) fn fixability(
    item: &mut DoctorItem,
    switch: &Result<Switch, NoSwitch>,
    cli: &str,
    kind: &str,
    name: &str,
) -> Option<Switch> {
    match switch {
        Ok(sw) => {
            item.fixable = true;
            item.detail.push_str(FIX_NOTE);
            Some(sw.clone())
        }
        Err(no) => {
            item.cannot_fix = Some(cannot_fix_of(no, cli, kind, name));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use marshell_protocol::doctor::DoctorGroup;

    fn inv(agent: &'static str) -> Inventory {
        Inventory {
            agent,
            distro: None,
            found: true,
            caps: Caps::default(),
            servers: vec![],
            skills: vec![],
            unreadable: vec![],
            read: vec![],
            hints: Hints::default(),
            cost_note: None,
        }
    }

    fn server(name: &str, file: &str, transport: Transport, switch: Result<Switch, NoSwitch>) -> Server {
        Server {
            name: name.into(),
            file: PathBuf::from(file),
            origin: Origin::User,
            transport,
            off: false,
            switch,
            launch: Err(NotMeasured::NotApproved),
            cost: CostRule::names_only(),
            used_as: UsedAs::Unknown,
        }
    }

    fn missing(command: &str) -> Transport {
        Transport::Stdio {
            command: command.into(),
            state: CommandState::Missing,
        }
    }

    fn skill(name: &str, listed: usize) -> Skill {
        Skill {
            name: name.into(),
            file: PathBuf::from(format!("C:/h/skills/{name}/SKILL.md")),
            origin: Origin::User,
            state: SkillState::Ok,
            listed_chars: listed,
            first_line_chars: listed.min(10),
            name_only: false,
            off: false,
            hidden: false,
            switch: Err(NoSwitch::NoSkillSwitch),
            used_as: Vec::new(),
            created_ms: None,
        }
    }

    fn with_prefix<'a>(items: &'a [DoctorItem], prefix: &str) -> Vec<&'a DoctorItem> {
        items.iter().filter(|i| i.id.starts_with(prefix)).collect()
    }

    #[test]
    fn same_name_in_one_file_for_two_projects_gets_two_ids() {
        // Claude Code keeps user and local-scope servers in one `~/.claude.json`.
        let mut i = inv("claude");
        let add = |pointer: &str| {
            Ok(Switch::JsonAdd {
                file: PathBuf::from("C:/h/.claude.json"),
                pointer: pointer.into(),
                name: "pw".into(),
            })
        };
        for (origin, pointer) in [
            (
                Origin::Project(PathBuf::from("C:/a")),
                "/projects/C:~1a/disabledMcpServers",
            ),
            (
                Origin::Project(PathBuf::from("C:/b")),
                "/projects/C:~1b/disabledMcpServers",
            ),
        ] {
            let mut s = server("pw", "C:/h/.claude.json", missing("ghost"), add(pointer));
            s.origin = origin;
            i.servers.push(s);
        }
        i.servers.push(server(
            "pw",
            "C:/h/.claude.json",
            missing("ghost"),
            Err(NoSwitch::ClaudeUser),
        ));
        let inv = [i];
        let items = items(&inv, &Signals::default());
        let ids: Vec<&str> = with_prefix(&items, "mcp.").iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids.len(), 3);
        let mut unique = ids.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), 3, "{ids:?}");
        let pointers: Vec<String> = with_prefix(&items, "mcp.")
            .iter()
            .filter(|it| it.fixable)
            .map(|it| match switch_of(&inv, &Signals::default(), &it.id) {
                Some(Switch::JsonAdd { pointer, .. }) => pointer,
                other => panic!("{other:?}"),
            })
            .collect();
        let mut sorted = pointers.clone();
        sorted.sort();
        assert_eq!(
            sorted,
            [
                "/projects/C:~1a/disabledMcpServers",
                "/projects/C:~1b/disabledMcpServers"
            ]
        );
    }

    #[test]
    fn a_same_name_item_says_who_else_uses_the_name() {
        let mut i = inv("qwen");
        i.servers.push(server(
            "github",
            "C:/h/.qwen/settings.json",
            missing("C:/x/gone.exe"),
            Err(NoSwitch::SameName),
        ));
        let mut dup = skill("dup", 5);
        dup.state = SkillState::Missing("description");
        dup.switch = Err(NoSwitch::SameName);
        i.skills.push(dup);
        let items = items(&[i], &Signals::default());
        let said = |prefix: &str| with_prefix(&items, prefix)[0].cannot_fix.clone();
        assert_eq!(
            said("mcp.").as_deref(),
            Some("Qwen Code turns servers off by name, and another server named github is in use.")
        );
        assert_eq!(
            said("skill.").as_deref(),
            Some("Qwen Code turns skills off by name, and another skill named dup is in use.")
        );
    }

    #[test]
    fn a_bare_command_not_on_the_path_is_broken_but_unchecked() {
        let file = PathBuf::from("C:/h/.codex/config.toml");
        let mut i = inv("codex");
        let switch = || {
            Ok(Switch::CodexServer {
                file: file.clone(),
                name: "files".into(),
            })
        };
        i.servers.push(server(
            "files",
            "C:/h/.codex/config.toml",
            Transport::Stdio {
                command: "npx-x".into(),
                state: CommandState::NotOnPath,
            },
            switch(),
        ));
        i.servers.push(server(
            "gone",
            "C:/h/.codex/config.toml",
            missing("C:/x/gone.exe"),
            switch(),
        ));
        let items = items(&[i], &Signals::default());
        assert_eq!(items.len(), 2);
        let on_path = items.iter().find(|it| it.title.contains("files")).unwrap();
        assert_eq!(on_path.group, DoctorGroup::Broken);
        assert!(on_path.fixable);
        assert!(on_path.unchecked);
        assert_eq!(
            on_path.detail,
            "Its command, npx-x, isn't on the PATH Marshell's terminals get. The fix turns it off and doesn't delete it."
        );
        let absolute = items.iter().find(|it| it.title.contains("gone")).unwrap();
        assert!(absolute.fixable && !absolute.unchecked);
        assert_eq!(
            absolute.detail,
            "Its command, C:/x/gone.exe, isn't on this PC. The fix turns it off and doesn't delete it."
        );
    }

    #[test]
    fn missing_command_is_broken_and_fixable_with_switch() {
        let file = PathBuf::from("C:/h/.codex/config.toml");
        let mut i = inv("codex");
        i.servers.push(server(
            "files",
            "C:/h/.codex/config.toml",
            missing("npx-x"),
            Ok(Switch::CodexServer {
                file: file.clone(),
                name: "files".into(),
            }),
        ));
        let items = items(&[i], &Signals::default());
        assert_eq!(items.len(), 1);
        let it = &items[0];
        assert_eq!(it.id, format!("mcp.codex.{}", key(&file, "files")));
        assert_eq!(it.agent.as_deref(), Some("codex"));
        assert_eq!(it.group, DoctorGroup::Broken);
        assert!(it.fixable);
        assert_eq!(it.title, "Codex's MCP server files can't start");
        assert_eq!(
            it.detail,
            "Its command, npx-x, isn't on this PC. The fix turns it off and doesn't delete it."
        );
        assert_eq!(it.cannot_fix, None);
        assert_eq!(it.path.as_deref(), Some(file.display().to_string().as_str()));
    }

    #[test]
    fn an_entry_with_nothing_to_run_is_broken() {
        let mut i = inv("qwen");
        i.servers.push(server(
            "empty",
            "C:/h/.qwen/settings.json",
            Transport::Nothing,
            Err(NoSwitch::Shared(PathBuf::from("C:/p/.qwen/settings.json"))),
        ));
        let items = items(&[i], &Signals::default());
        assert_eq!(items[0].detail, "Its entry has no command and no URL.");
        assert!(!items[0].fixable);
    }

    #[test]
    fn no_switch_reasons_are_the_cannot_fix_copy() {
        let cases = [
            (
                NoSwitch::ClaudeUser,
                "Claude Code can turn a user-level server off only per project. To remove it, run claude mcp remove s -s user.",
            ),
            (
                NoSwitch::Shared(PathBuf::from("C:/p/.mcp.json")),
                "Only C:/p/.mcp.json, which the project shares, can turn it off. Marshell doesn't edit a project's shared files.",
            ),
            (
                NoSwitch::Plugin("pdf@market".into()),
                "It comes from the plugin pdf@market, whose next update would undo a change.",
            ),
        ];
        for (no, expected) in cases {
            let mut i = inv("claude");
            i.servers.push(server("s", "C:/h/.claude.json", missing("zz"), Err(no)));
            let items = items(&[i], &Signals::default());
            assert_eq!(items.len(), 1);
            assert!(!items[0].fixable);
            assert_eq!(items[0].cannot_fix.as_deref(), Some(expected));
            assert_eq!(items[0].detail, "Its command, zz, isn't on this PC.");
        }
        let mut i = inv("codex");
        let mut s = skill("bad", 5);
        s.state = SkillState::NoBlock;
        i.skills.push(s);
        let items = items(&[i], &Signals::default());
        let broken = with_prefix(&items, "skill.");
        assert_eq!(broken.len(), 1);
        assert_eq!(
            broken[0].cannot_fix.as_deref(),
            Some("Codex has no switch for one skill.")
        );
        assert_eq!(broken[0].title, "Codex's skill bad doesn't load");
        assert_eq!(
            broken[0].detail,
            "Its SKILL.md doesn't start with a --- block that closes."
        );
    }

    #[test]
    fn skill_states_have_their_detail() {
        let mut i = inv("antigravity");
        let mut a = skill("a", 1);
        a.state = SkillState::Missing("description");
        a.switch = Ok(Switch::JsonAdd {
            file: "f".into(),
            pointer: "/x".into(),
            name: "a".into(),
        });
        let mut b = skill("b", 1);
        b.state = SkillState::BadName;
        i.skills = vec![b, a];
        let items = items(&[i], &Signals::default());
        let broken = with_prefix(&items, "skill.");
        assert_eq!(broken[0].title, "Antigravity's skill a doesn't load");
        assert_eq!(
            broken[0].detail,
            "Its SKILL.md has no description. The fix turns it off and doesn't delete it."
        );
        assert!(broken[0].fixable);
        assert_eq!(broken[1].detail, "Its name has characters Antigravity refuses.");
        assert_eq!(
            broken[0].path.as_deref(),
            Some(skill("a", 1).file.display().to_string().as_str())
        );
    }

    #[test]
    fn off_found_and_bundled_rules() {
        let mut i = inv("codex");
        let mut off_server = server("o", "f", missing("zz"), Err(NoSwitch::Bundled));
        off_server.off = true;
        i.servers.push(off_server);
        let mut off_skill = skill("x", 0);
        off_skill.state = SkillState::NoBlock;
        off_skill.off = true;
        i.skills.push(off_skill);
        assert!(items(&[i], &Signals::default()).is_empty());

        let mut gone = inv("codex");
        gone.found = false;
        gone.servers
            .push(server("o", "f", missing("zz"), Err(NoSwitch::Bundled)));
        gone.unreadable.push((PathBuf::from("f"), "Bad.".into()));
        assert!(items(&[gone], &Signals::default()).is_empty());

        let mut b = inv("codex");
        let mut sk = skill("imagegen", 0);
        sk.origin = Origin::Bundled;
        sk.state = SkillState::NoBlock;
        b.skills.push(sk);
        let mut loads = skill("pdf", 4);
        loads.origin = Origin::Bundled;
        b.skills.push(loads);
        let items = items(&[b], &Signals::default());
        assert!(with_prefix(&items, "skill.").is_empty());
        // A bundled skill that loads still counts toward the cost; one that doesn't load isn't listed.
        let cost = with_prefix(&items, "skillcost.");
        assert_eq!(cost.len(), 1);
        assert!(cost[0].detail.starts_with("1 skill is listed"), "{}", cost[0].detail);
    }

    #[test]
    fn long_description_uses_the_cap() {
        let mut i = inv("claude");
        i.caps.per_skill = Some(1536);
        i.skills.push(skill("long", 1537));
        i.skills.push(skill("exact", 1536));
        let mut hidden = skill("hidden", 5000);
        hidden.hidden = true;
        i.skills.push(hidden);
        let mut name_only = skill("nameonly", 5000);
        name_only.name_only = true;
        i.skills.push(name_only);
        let items = items(&[i], &Signals::default());
        let long = with_prefix(&items, "skilldesc.");
        assert_eq!(long.len(), 1);
        let it = long[0];
        assert_eq!(it.group, DoctorGroup::Waste);
        assert!(!it.fixable);
        assert_eq!(it.title, "Claude Code's skill long has a description Claude Code cuts");
        assert_eq!(
            it.detail,
            "It is 1537 characters, and Claude Code keeps the first 1536."
        );
        assert_eq!(
            it.cannot_fix.as_deref(),
            Some("Shorten the description in its SKILL.md.")
        );
        assert!(it.path.as_deref().unwrap().ends_with("SKILL.md"));
    }

    #[test]
    fn qwen_listing_cut() {
        let mut i = inv("qwen");
        i.caps.listing_first_line_over = Some(8000);
        i.skills.push(skill("a", 8000));
        let mut bundled = skill("bb", 100);
        bundled.origin = Origin::Bundled;
        i.skills.push(bundled);
        let items = items(&[i], &Signals::default());
        let l = with_prefix(&items, "skilllisting.");
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].id, "skilllisting.qwen");
        assert_eq!(l[0].group, DoctorGroup::Waste);
        assert_eq!(
            l[0].title,
            "Qwen Code cuts its skills' descriptions to their first line"
        );
        assert_eq!(
            l[0].detail,
            "Its skill listing is 8001 characters, over the 8000 it keeps in full."
        );
        assert_eq!(
            l[0].cannot_fix.as_deref(),
            Some("Shorten the longest descriptions, or turn off skills you don't use.")
        );
        assert_eq!(l[0].path, None);
        // a: 1 + 10 (first line), bb: 2 + 100 (bundled, kept whole) = 113 characters.
        let cost = with_prefix(&items, "skillcost.");
        assert_eq!(cost[0].title, "Qwen Code's skills add about 29 tokens to each session");

        // Exactly at the cap: no cut.
        let mut j = inv("qwen");
        j.caps.listing_first_line_over = Some(8000);
        j.skills.push(skill("a", 7999));
        assert!(with_prefix(&super::items(&[j], &Signals::default()), "skilllisting.").is_empty());
    }

    #[test]
    fn a_skill_over_a_limit_is_broken_and_fixable_through_its_switch() {
        let mut i = inv("copilot");
        let add = |name: &str| {
            Ok(Switch::JsonAdd {
                file: PathBuf::from("C:/h/.copilot/settings.json"),
                pointer: "/disabledSkills".into(),
                name: name.into(),
            })
        };
        let mut a = skill("a", 1);
        a.state = SkillState::TooLong("name", 64);
        a.switch = add("a");
        let mut b = skill("b", 1);
        b.state = SkillState::TooLong("description", 1024);
        b.switch = add("b");
        let mut c = skill("c", 1);
        c.state = SkillState::TooLong("description", 1024);
        c.switch = Err(NoSwitch::SameName);
        i.skills = vec![c, b, a];

        let items = items(&[i], &Signals::default());
        let broken = with_prefix(&items, "skill.copilot.");
        assert_eq!(broken.len(), 3);
        assert!(broken.iter().all(|it| it.group == DoctorGroup::Broken));
        assert_eq!(broken[0].title, "Copilot CLI's skill a doesn't load");
        assert_eq!(
            broken[0].detail,
            "Its name is over 64 characters. The fix turns it off and doesn't delete it."
        );
        assert!(broken[0].fixable);
        assert_eq!(
            broken[1].detail,
            "Its description is over 1,024 characters. The fix turns it off and doesn't delete it."
        );
        assert!(!broken[2].fixable);
        assert_eq!(broken[2].detail, "Its description is over 1,024 characters.");
        assert_eq!(
            broken[2].cannot_fix.as_deref(),
            Some("Copilot CLI turns skills off by name, and another skill named c is in use.")
        );
        // A skill Copilot refuses isn't listed, so it isn't in the cost.
        assert!(with_prefix(&items, "skillcost.").is_empty());
    }

    #[test]
    fn skills_listed_by_name_only_are_one_waste_item_with_the_count() {
        let named = |n: usize| {
            let mut i = inv("copilot");
            i.caps.listing_named_over = Some(15_000);
            for k in 0..n {
                let mut s = skill(&format!("s{k}"), 15);
                s.name_only = true;
                i.skills.push(s);
            }
            i.skills.push(skill("described", 15));
            // None of these counts: off, hidden, not loading and bundled skills.
            let mut off = skill("off", 15);
            off.name_only = true;
            off.off = true;
            let mut hidden = skill("hidden", 15);
            hidden.name_only = true;
            hidden.hidden = true;
            let mut bad = skill("bad", 15);
            bad.name_only = true;
            bad.state = SkillState::NoBlock;
            let mut bundled = skill("bundled", 15);
            bundled.name_only = true;
            bundled.origin = Origin::Bundled;
            i.skills.extend([off, hidden, bad, bundled]);
            i
        };

        let items_of = |i: Inventory| super::items(&[i], &Signals::default());
        let all = items_of(named(69));
        let l = with_prefix(&all, "skilllisting.");
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].id, "skilllisting.copilot");
        assert_eq!(l[0].group, DoctorGroup::Waste);
        assert!(!l[0].fixable);
        assert_eq!(l[0].title, "Copilot CLI lists 69 skills by name only");
        assert_eq!(
            l[0].detail,
            "Its skill listing is over the 15,000 characters it describes in full, so the skills past that get no description."
        );
        assert_eq!(
            l[0].cannot_fix.as_deref(),
            Some("Shorten the longest descriptions, or turn off skills you don't use.")
        );
        assert_eq!(l[0].path, None);
        assert_eq!(l[0].agent.as_deref(), Some("copilot"));

        let one = items_of(named(1));
        assert_eq!(
            with_prefix(&one, "skilllisting.")[0].title,
            "Copilot CLI lists 1 skill by name only"
        );
        // None named, or no cap: no item. A distro's item keeps the id and sets the distro.
        assert!(with_prefix(&items_of(named(0)), "skilllisting.").is_empty());
        let mut no_cap = named(3);
        no_cap.caps.listing_named_over = None;
        assert!(with_prefix(&items_of(no_cap), "skilllisting.").is_empty());
        let mut wsl = named(2);
        wsl.distro = Some("Ubuntu".into());
        let wsl = items_of(wsl);
        let l = with_prefix(&wsl, "skilllisting.");
        assert_eq!(l[0].id, "skilllisting.copilot@Ubuntu");
        assert_eq!(l[0].distro.as_deref(), Some("Ubuntu"));
        assert_eq!(l[0].title, "Copilot CLI in Ubuntu lists 2 skills by name only");
    }

    #[test]
    fn cost_line() {
        let mut i = inv("claude");
        i.skills.push(skill("a", 7));
        let mut bb = skill("bb", 10);
        bb.name_only = true;
        i.skills.push(bb);
        i.skills.push(skill("ccc", 0));
        let mut off = skill("off", 1000);
        off.off = true;
        i.skills.push(off);
        let mut hidden = skill("hid", 1000);
        hidden.hidden = true;
        i.skills.push(hidden);
        let items = items(&[i], &Signals::default());
        assert_eq!(items.len(), 1);
        let it = &items[0];
        assert_eq!(it.id, "skillcost.claude");
        assert_eq!(it.group, DoctorGroup::Info);
        assert!(!it.fixable);
        assert_eq!(it.path, None);
        // a: 8, bb: 2 (name only), ccc: 3 = 13 characters, 4 tokens.
        assert_eq!(it.title, "Claude Code's skills add about 4 tokens to each session");
        assert_eq!(
            it.detail,
            "3 skills are listed, by name and description. The largest: a (2), ccc (1), bb (1)."
        );
    }

    #[test]
    fn a_skill_that_does_not_load_costs_nothing() {
        let mut i = inv("codex");
        i.skills.push(skill("a", 7));
        let mut broken = skill("broken", 1000);
        broken.state = SkillState::Missing("description");
        i.skills.push(broken);
        let items = items(&[i], &Signals::default());
        let cost = items.iter().find(|it| it.id == "skillcost.codex").unwrap();
        // Only `a`: 8 characters, 2 tokens.
        assert_eq!(cost.title, "Codex's skills add about 2 tokens to each session");
        assert_eq!(
            cost.detail,
            "1 skill is listed, by name and description. The largest: a (2)."
        );
    }

    #[test]
    fn distro_ids_and_titles() {
        let mut i = inv("codex");
        i.distro = Some("Ubuntu".into());
        let file = PathBuf::from("//wsl$/Ubuntu/home/u/.codex/config.toml");
        i.servers.push(server(
            "x",
            "//wsl$/Ubuntu/home/u/.codex/config.toml",
            missing("zz"),
            Err(NoSwitch::Bundled),
        ));
        i.unreadable.push((file.clone(), "Bad.".into()));
        i.skills.push(skill("s", 4));
        let items = items(&[i], &Signals::default());
        assert_eq!(items.len(), 3);
        for it in &items {
            assert!(it.id.ends_with("@Ubuntu"), "{}", it.id);
            assert_eq!(it.distro.as_deref(), Some("Ubuntu"));
        }
        assert_eq!(items[0].title, "Codex's config.toml in Ubuntu can't be read");
        assert_eq!(items[1].title, "Codex's MCP server x in Ubuntu can't start");
        assert_eq!(
            items[2].title,
            "Codex's skills in Ubuntu add about 2 tokens to each session"
        );
        assert_eq!(items[0].id, format!("extfile.codex.{}@Ubuntu", key(&file, "")));
        assert_eq!(items[2].id, "skillcost.codex@Ubuntu");
    }

    #[test]
    fn unreadable_file_is_info() {
        let file = PathBuf::from("C:/h/.gemini/config/mcp_config.json");
        let mut i = inv("antigravity");
        i.unreadable.push((file.clone(), "Expected a value.".into()));
        let items = items(&[i], &Signals::default());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, format!("extfile.antigravity.{}", key(&file, "")));
        assert_eq!(items[0].group, DoctorGroup::Info);
        assert!(!items[0].fixable);
        assert_eq!(items[0].cannot_fix, None);
        assert_eq!(items[0].title, "Antigravity's mcp_config.json can't be read");
        assert_eq!(
            items[0].detail,
            "Expected a value. What it sets for MCP servers and skills wasn't checked."
        );
        assert_eq!(items[0].path.as_deref(), Some(file.display().to_string().as_str()));
    }

    #[test]
    fn order_is_distro_then_cli_then_kind() {
        let mut qwen = inv("qwen");
        qwen.unreadable.push((PathBuf::from("q"), "Bad.".into()));
        let mut claude = inv("claude");
        claude.skills.push(skill("s", 4));
        claude
            .servers
            .push(server("z", "f", missing("zz"), Err(NoSwitch::ClaudeUser)));
        claude
            .servers
            .push(server("a", "f", missing("zz"), Err(NoSwitch::ClaudeUser)));
        let mut wsl = inv("claude");
        wsl.distro = Some("Debian".into());
        wsl.unreadable.push((PathBuf::from("w"), "Bad.".into()));
        let ids: Vec<String> = items(&[wsl, qwen, claude], &Signals::default())
            .into_iter()
            .map(|i| i.title)
            .collect();
        assert_eq!(
            ids,
            [
                "Claude Code's MCP server a can't start",
                "Claude Code's MCP server z can't start",
                "Claude Code's skills add about 2 tokens to each session",
                "Qwen Code's q can't be read",
                "Claude Code's w in Debian can't be read",
            ]
        );
    }

    #[test]
    fn copilot_comes_after_qwen_and_a_built_in_server_is_judged_like_the_persons_own() {
        let mut copilot = inv("copilot");
        let mut gh = server("github-mcp-server", "f", missing("zz"), Err(NoSwitch::SameName));
        gh.origin = Origin::BuiltIn;
        copilot.servers.push(gh);
        let mut qwen = inv("qwen");
        qwen.unreadable.push((PathBuf::from("q"), "Bad.".into()));
        let titles: Vec<String> = items(&[copilot, qwen], &Signals::default())
            .into_iter()
            .map(|i| i.title)
            .collect();
        assert_eq!(
            titles,
            [
                "Qwen Code's q can't be read",
                "Copilot CLI's MCP server github-mcp-server can't start"
            ]
        );
    }

    #[test]
    fn switch_of_finds_only_fixable_items() {
        let file = PathBuf::from("C:/h/.codex/config.toml");
        let sw = Switch::CodexServer {
            file: file.clone(),
            name: "files".into(),
        };
        let mut i = inv("codex");
        i.servers.push(server(
            "files",
            "C:/h/.codex/config.toml",
            missing("zz"),
            Ok(sw.clone()),
        ));
        i.servers.push(server(
            "other",
            "C:/h/.codex/config.toml",
            missing("zz"),
            Err(NoSwitch::Bundled),
        ));
        let mut s = skill("sk", 3);
        s.state = SkillState::NoBlock;
        let skill_sw = Switch::CodexSkill {
            file: file.clone(),
            skill: PathBuf::from("C:/h/skills/sk"),
        };
        s.switch = Ok(skill_sw.clone());
        i.skills.push(s);
        let inv_all = [i];
        let ids: Vec<String> = items(&inv_all, &Signals::default()).into_iter().map(|i| i.id).collect();
        let server_id = format!("mcp.codex.{}", key(&file, "files"));
        let other_id = format!("mcp.codex.{}", key(&file, "other"));
        assert!(ids.contains(&server_id) && ids.contains(&other_id));
        assert_eq!(switch_of(&inv_all, &Signals::default(), &server_id), Some(sw));
        assert_eq!(switch_of(&inv_all, &Signals::default(), &other_id), None);
        assert_eq!(switch_of(&inv_all, &Signals::default(), "mcp.codex.00000000"), None);
        let skill_id = ids.iter().find(|i| i.starts_with("skill.codex.")).unwrap();
        assert_eq!(switch_of(&inv_all, &Signals::default(), skill_id), Some(skill_sw));
    }

    #[test]
    fn key_is_stable() {
        let f = Path::new("C:/h/.codex/config.toml");
        let a = key(f, "files");
        assert_eq!(a.len(), 8);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(a, key(f, "files"));
        assert_ne!(a, key(f, "other"));
        assert_ne!(a, key(Path::new("C:/h/other.toml"), "files"));
    }

    #[test]
    fn skill_files_lists_folders_with_a_skill_md() {
        let dir = std::env::temp_dir().join(format!("marshell-ext-skill-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (folder, has) in [("b", true), ("a", true), ("empty", false), (".system", true)] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
            if has {
                std::fs::write(dir.join(folder).join("SKILL.md"), "x").unwrap();
            }
        }
        let mut listed = Vec::new();
        let got: Vec<String> = skill_files(&dir, &mut listed).into_iter().map(|(n, _)| n).collect();
        assert_eq!(got, ["a", "b"]);
        assert!(skill_files(&dir.join("missing"), &mut listed).is_empty());
        // The folders it looked in and every SKILL.md it looked for, there or not.
        listed.sort();
        let mut want = vec![
            dir.clone(),
            dir.join("a").join("SKILL.md"),
            dir.join("b").join("SKILL.md"),
            dir.join("empty").join("SKILL.md"),
            dir.join("missing"),
        ];
        want.sort();
        assert_eq!(listed, want);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn composed_switch_of_finds_mcpfail() {
        use crate::doctor::measure::{Measured, Measurements, fingerprint};
        use crate::doctor::probe::Failure;
        let sw = Switch::CodexServer {
            file: PathBuf::from("C:/h/config.toml"),
            name: "pw".into(),
        };
        let mut s = server(
            "pw",
            "C:/h/config.toml",
            Transport::Stdio {
                command: "npx".into(),
                state: CommandState::Found,
            },
            Ok(sw.clone()),
        );
        let launch = Launch {
            command: "npx".into(),
            args: vec![],
            env: vec![],
            inherit: Inherit::All,
            set: vec![],
            cwd: None,
            expand: Expand::None,
            timeout_secs: 20,
        };
        s.launch = Ok(launch.clone());
        let key = item_key(&s.file, &s.origin, &s.name);
        let mut i = inv("codex");
        i.servers.push(s);
        let m = Measurements {
            at_ms: 1,
            servers: vec![Measured {
                agent: "codex",
                key: key.clone(),
                fingerprint: fingerprint(&launch),
                outcome: Err(Failure::CantStart),
            }],
        };
        let sig = Signals {
            measured: Some(&m),
            ..Signals::default()
        };
        let id = format!("mcpfail.codex.{key}");
        assert_eq!(switch_of(&[i.clone()], &sig, &id), Some(sw));
        assert_eq!(switch_of(&[i], &Signals::default(), &id), None);
    }
}
