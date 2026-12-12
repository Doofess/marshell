//! The recognised harnesses (`GLOSSARY.md`): the data that lets Marshell find, start and label a harness it has no
//! adapter for. A recognised harness starts with its plain command: no mode, first prompt or continue.

use crate::agents::manifest::{AgentManifest, PromptStyle};

/// One recognised harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recognised {
    pub id: &'static str,
    /// The name the launcher and the rows show.
    pub name: &'static str,
    /// The product's own name for its program.
    pub cli: &'static str,
    /// The frontend's mark for it (`generic` when it has none of its own).
    pub mark: &'static str,
    /// Program names to look up on PATH, in order. A WSL distro is asked for the first.
    pub commands: &'static [&'static str],
    /// Resolved paths containing one of these (case-insensitive, `/` read as `\`) are not this harness.
    pub reject_paths: &'static [&'static str],
    /// Whether the search goes on past a rejected PATH folder to a later one holding the same command. Only where a
    /// later file of that name is known to be this harness (Copilot CLI past VS Code's launcher): elsewhere a later
    /// file could be any program of that name (Cursor's `agent`).
    pub looks_past_rejects: bool,
    /// Its own install files under `%LOCALAPPDATA%`, tried after the PATH. A harness found here, or past a rejected
    /// PATH folder, starts by the path the search found, since its bare command would run something else or nothing.
    pub local_installs: &'static [&'static str],
    /// A regex the `--version` output must match.
    pub version_shape: Option<&'static str>,
    /// Executable names (without extension) that identify a running process as this harness.
    pub exe_names: &'static [&'static str],
    /// Programs that are this harness only by where they are installed, as (install folder, program name as
    /// `program_name` gives it): a name another harness ships too (`agent`, Grok Build's and Cursor CLI's). A running
    /// program of that name is this harness when its program file's full path is in that folder (`InstallFolder`), and
    /// no harness's anywhere else (`installed_as`).
    pub installed_programs: &'static [(InstallFolder, &'static str)],
    /// npm package names that install it.
    pub packages: &'static [&'static str],
    /// It runs on Windows itself.
    pub windows: bool,
    /// It runs inside a WSL distro.
    pub wsl: bool,
}

/// Where a harness installs a program another harness ships under the same name (`Recognised::installed_programs`). A
/// folder matches by whole folder names, case-insensitive, with `/` read as `\`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallFolder {
    /// The program's own folder ends with these folders: Grok Build's `.grok\bin`, Cursor CLI's `cursor-agent`.
    Ends(&'static [&'static str]),
}

impl InstallFolder {
    /// Whether a program file whose folders, outermost first and lowercase, are `folders` is in this folder.
    fn holds(&self, folders: &[String]) -> bool {
        match self {
            Self::Ends(names) => {
                folders.len() >= names.len()
                    && folders[folders.len() - names.len()..]
                        .iter()
                        .zip(names.iter())
                        .all(|(folder, name)| folder.eq_ignore_ascii_case(name))
            }
        }
    }
}

impl Recognised {
    /// The launch data `Agents` holds for it: its plain command, with no mode, first prompt or continue.
    pub fn manifest(&self) -> AgentManifest {
        let strings = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        AgentManifest {
            id: self.id.into(),
            name: self.name.into(),
            cli: self.cli.into(),
            mark: self.mark.into(),
            commands: strings(self.commands),
            reject_paths: strings(self.reject_paths),
            version_shape: self.version_shape.map(String::from),
            exe_names: strings(self.exe_names),
            packages: strings(self.packages),
            prompt: PromptStyle::None,
            continue_args: None,
            modes: Default::default(),
        }
    }
}

const fn harness(id: &'static str, name: &'static str, cli: &'static str, mark: &'static str) -> Recognised {
    Recognised {
        id,
        name,
        cli,
        mark,
        commands: &[],
        reject_paths: &[],
        looks_past_rejects: false,
        local_installs: &[],
        version_shape: None,
        exe_names: &[],
        installed_programs: &[],
        packages: &[],
        windows: true,
        wsl: true,
    }
}

/// Every recognised harness, in launcher order. Each has a Windows program (`docs/research/2026-10-25-agent-and-tool-cli-manifests.md`,
/// `docs/research/2026-12-07-recognised-official-install.md`), and each is offered in a WSL distro only where its first
/// command is found there.
pub const RECOGNISED: [Recognised; 9] = [
    Recognised {
        commands: &["qwen"],
        // The standalone install script puts its launcher here, which may not be on the PATH a tab gets
        // (`docs/research/2026-10-25-agent-and-tool-cli-manifests.md`, `docs/research/2026-11-03-qwen-code-hooks.md`).
        local_installs: &["qwen-code\\bin\\qwen.cmd"],
        exe_names: &["qwen"],
        packages: &["@qwen-code/qwen-code"],
        ..harness("qwen", "Qwen", "Qwen Code", "qwen")
    },
    Recognised {
        commands: &["copilot"],
        // VS Code's `copilot-shim` folder holds a `copilot` that starts the real one as its child, and may offer to
        // install it; Marshell never runs it (6n1 decision 11). Winget puts the real one in its own folder, which may
        // not be on the PATH a tab gets (`docs/research/2026-11-06-copilot-cli.md`).
        reject_paths: &["\\copilot-shim\\"],
        looks_past_rejects: true,
        local_installs: &["GitHubCopilotCLI\\copilot.exe"],
        exe_names: &["copilot"],
        packages: &["@github/copilot"],
        ..harness("copilot", "GitHub Copilot", "Copilot CLI", "copilot")
    },
    Recognised {
        // Grok Build's installer puts an `agent.exe` in `.grok\bin` that is a copy of its `grok.exe` and answers
        // `--version` as Grok, so it is not Cursor's (`docs/research/2026-12-07-recognised-official-install.md`,
        // the 2026-12-07 addendum). Cursor's own installer copies `cursor-agent.exe` to `agent.exe` in
        // `%LOCALAPPDATA%\cursor-agent` itself (finding 3), so a running `agent` is Cursor's only from that folder, not
        // one below it (#512).
        commands: &["cursor-agent", "agent"],
        reject_paths: &["\\.grok\\bin\\"],
        exe_names: &["cursor-agent"],
        installed_programs: &[(InstallFolder::Ends(&["cursor-agent"]), "agent")],
        ..harness("cursor", "Cursor", "Cursor CLI", "cursor")
    },
    Recognised {
        commands: &["opencode"],
        exe_names: &["opencode"],
        // V1, then V2 (`docs/research/2026-12-07-recognised-official-install.md`, finding 4).
        packages: &["opencode-ai", "@opencode/cli"],
        ..harness("opencode", "opencode", "opencode", "opencode")
    },
    Recognised {
        commands: &["amp"],
        exe_names: &["amp"],
        // `@sourcegraph/amp` is the old name, an alias npm still resolves to the same CLI on 2026-12-07, past its
        // announced removal (`docs/research/2026-12-07-recognised-official-install.md`, finding 5).
        packages: &["@ampcode/cli", "@sourcegraph/amp"],
        ..harness("amp", "Amp", "Amp", "amp")
    },
    Recognised {
        commands: &["grok"],
        version_shape: Some("^grok \\d+\\.\\d+\\.\\d+ \\("),
        exe_names: &["grok"],
        // Its installer's `agent.exe` beside `grok.exe`, a copy of it (the research note's 2026-12-07 addendum).
        installed_programs: &[(InstallFolder::Ends(&[".grok", "bin"]), "agent")],
        ..harness("grok", "Grok", "Grok Build", "grok")
    },
    Recognised {
        commands: &["kimi"],
        exe_names: &["kimi"],
        ..harness("kimi", "Kimi", "Kimi Code CLI", "kimi")
    },
    Recognised {
        commands: &["aider"],
        exe_names: &["aider"],
        ..harness("aider", "Aider", "Aider", "generic")
    },
    Recognised {
        commands: &["crush"],
        exe_names: &["crush"],
        ..harness("crush", "Crush", "Crush", "generic")
    },
];

/// The recognised harness with this id.
pub fn get(id: &str) -> Option<&'static Recognised> {
    RECOGNISED.iter().find(|r| r.id == id)
}

/// Whether a program name is one only its install folder tells apart (`Recognised::installed_programs`): `agent`.
pub fn named_by_install(name: &str) -> bool {
    RECOGNISED
        .iter()
        .any(|r| r.installed_programs.iter().any(|(_, program)| *program == name))
}

/// The recognised harness a program file is by where it is installed (`Recognised::installed_programs`): Grok Build's
/// `agent` in `.grok\bin`, Cursor CLI's in a `cursor-agent` folder itself. None for any other file, an `agent` elsewhere
/// among them, one below a `cursor-agent` folder included (#512).
pub fn installed_as(file: &std::path::Path) -> Option<&'static Recognised> {
    let text = file.to_string_lossy();
    let name = crate::profiles::detect::program_name(&text);
    let mut folders: Vec<String> = text
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .map(str::to_lowercase)
        .collect();
    folders.pop();
    RECOGNISED.iter().find(|r| {
        r.installed_programs
            .iter()
            .any(|(folder, program)| *program == name && folder.holds(&folders))
    })
}

/// What starts the id the typing check gives a program only an install folder names (`agent`) that no install folder
/// placed. No agent's id holds a `:` (`manifest::id_is_well_formed`), so no harness or own agent is taken for it.
const UNPLACED: &str = "unplaced:";

/// The id the typing check (`foreground::harness_in_front_now`) gives `program`, a name only an install folder tells
/// apart (`named_by_install`), when no install folder placed it: its file is elsewhere or can't be read. It may be Grok
/// Build's or Cursor CLI's, so nothing is typed into it (#509). Never a row's harness: a row never shows a guess.
pub fn unplaced(program: &str) -> String {
    format!("{UNPLACED}{program}")
}

/// The program an `unplaced` id stands for, or None for any other id.
pub fn unplaced_program(id: &str) -> Option<&str> {
    id.strip_prefix(UNPLACED)
}

#[cfg(test)]
mod tests {
    use super::{RECOGNISED, installed_as, unplaced};
    use crate::agents::manifest::Agents;
    use crate::profiles::detect::{agent_in, agent_in_for_typing};

    /// Each recognised harness and the program a terminal runs it as.
    const BY_HAND: [(&str, &str); 9] = [
        ("qwen", "qwen"),
        ("copilot", "copilot"),
        ("cursor", "cursor-agent"),
        ("opencode", "opencode"),
        ("amp", "amp"),
        ("grok", "grok"),
        ("kimi", "kimi"),
        ("aider", "aider"),
        ("crush", "crush"),
    ];

    /// Only Copilot CLI is looked for past a rejected folder (#359); Cursor keeps its first-hit search. Qwen Code's
    /// standalone install (#360) and Copilot CLI's winget one are the only install files.
    #[test]
    fn only_copilot_looks_past_a_rejected_folder_and_only_qwen_and_copilot_have_install_files() {
        let past: Vec<_> = RECOGNISED
            .iter()
            .filter(|r| r.looks_past_rejects)
            .map(|r| r.id)
            .collect();
        assert_eq!(past, ["copilot"]);
        let installs: Vec<_> = RECOGNISED
            .iter()
            .filter(|r| !r.local_installs.is_empty())
            .map(|r| r.id)
            .collect();
        assert_eq!(installs, ["qwen", "copilot"]);
    }

    /// opencode's V1 (`opencode-ai`) and V2 (`@opencode/cli`) packages, and Amp's package (`@ampcode/cli`) and the old
    /// name npm still resolves to it (`@sourcegraph/amp`), started through npx
    /// (`docs/research/2026-12-07-recognised-official-install.md`, findings 4 and 5): npx runs node on a script in the
    /// package's folder, which names it.
    #[test]
    fn opencode_and_amp_are_detected_through_each_of_their_packages() {
        let agents = Agents::shipped();
        for (package, id) in [
            (r"opencode-ai\bin\opencode", "opencode"),
            (r"@opencode\cli\bin\opencode.js", "opencode"),
            (r"@ampcode\cli\dist\main.js", "amp"),
            (r"@sourcegraph\amp\dist\main.js", "amp"),
        ] {
            let node = format!(r"node C:\u\npm-cache\_npx\4b\node_modules\{package}");
            let words: Vec<String> = node.split(' ').map(String::from).collect();
            let found = agent_in(&agents, &["node".to_string()], |_| Some(words.clone()));
            assert_eq!(found.as_deref(), Some(id), "{package}");
        }
    }

    /// Empty stand-ins named `agent.exe` in folders shaped like each install, never run (SCOPE.md): Grok Build's copy in
    /// `%USERPROFILE%\.grok\bin` and Cursor CLI's in `%LOCALAPPDATA%\cursor-agent`
    /// (`docs/research/2026-12-07-recognised-official-install.md`, finding 3 and its addendum). An `agent.exe` anywhere
    /// else is no harness's.
    #[test]
    fn an_agent_program_is_named_by_the_folder_it_is_installed_in() {
        let tmp = tempfile::tempdir().unwrap();
        let stand_in = |relative: &str| {
            let path = tmp.path().join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"").unwrap();
            path
        };
        let cases = [
            (r"Users\u\.grok\bin\agent.exe", Some("grok")),
            (r"Users\u\.GROK\Bin\AGENT.EXE", Some("grok")),
            (r"Users\u\AppData\Local\cursor-agent\agent.exe", Some("cursor")),
            (r"Users\u\AppData\Local\Cursor-Agent\Agent.exe", Some("cursor")),
            // Cursor CLI's copy is in `cursor-agent` itself (#512): one below it, as a build of a project that folder
            // holds, is not Cursor CLI's.
            (r"dev\cursor-agent\target\release\agent.exe", None),
            (r"Users\u\AppData\Local\cursor-agent\versions\1\agent.exe", None),
            (r"tools\agent.exe", None),
            (r"Users\u\.grok\agent.exe", None),
            (r"Users\u\AppData\Local\cursor\agent.exe", None),
            (r"Users\u\.grok\bin\other.exe", None),
            // Grok Build's is in `.grok\bin` itself, and Cursor CLI's folder is named `cursor-agent` whole.
            (r"Users\u\.grok\bin\x\agent.exe", None),
            (r"src\cursor-agent-x\agent.exe", None),
            (r"src\my-cursor-agent\agent.exe", None),
            (r"src\x.grok\bin\agent.exe", None),
        ];
        for (relative, id) in cases {
            let path = stand_in(relative);
            assert_eq!(installed_as(&path).map(|r| r.id), id, "{relative}");
        }
        // The typing check still refuses an `agent` no install folder placed (#509): it may be Grok Build's or Cursor
        // CLI's.
        let nested = stand_in(r"dev\cursor-agent\target\release\agent.exe");
        let chain = ["agent".to_string()];
        assert_eq!(
            agent_in_for_typing(&Agents::shipped(), &chain, |_| None, |_| Some(nested.clone())),
            Some(unplaced("agent"))
        );
        // A path written with `/` reads the same.
        let slashed = stand_in(r"a\.grok\bin\agent.exe").to_string_lossy().replace('\\', "/");
        assert_eq!(installed_as(std::path::Path::new(&slashed)).map(|r| r.id), Some("grok"));
    }

    #[test]
    fn a_recognised_harness_run_by_hand_is_detected_with_its_id() {
        let agents = Agents::shipped();
        for (id, exe) in BY_HAND {
            let chain = ["pwsh".to_string(), exe.to_string()];
            assert_eq!(
                agent_in(&agents, &chain, |_| None).as_deref(),
                Some(id),
                "{exe} running"
            );
        }
    }
}
