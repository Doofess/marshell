import { describe, expect, it } from "vitest";
import type { LiveStatus } from "../../generated/LiveStatus";
import type { Profile } from "../../generated/Profile";
import type { SessionInfo } from "../../generated/SessionInfo";
import { isAgentId } from "../../components/AgentMark/agents";
import { laneEntries } from "../approval/fromCore";
import { boardRows, splitGroups } from "../departures/board";
import { gateRows } from "../departures/liveBoard";
import { nextWaiting } from "../lane/laneLayout";
import { rowLabel, rowTitle } from "../sidebar/labels";
import { traySessions } from "../tray/useTray";
import { RECOGNISED_IDS } from "./recognised";
import { ageTick, dropGoneSetupTabs, nameAgents, planRing, toRow } from "./toRow";

const profile = (id: string, family: Profile["family"]): Profile => ({ id, name: id, command: [id], family, cwd: null, env: [], shell_integration: true, detected: true });
const PROFILES: Profile[] = [
  profile("pwsh", "power_shell"),
  profile("cmd", "cmd"),
  profile("git-bash", "posix"),
  profile("zsh", "posix"),
  profile("wsl-ubuntu", "wsl"),
];
/**
 * A session as the core lists it. The core names `harness`, what runs in the tab now: the harness a tab was launched as
 * (`agent`) while it runs, else the one in front of its shell (`foreground.agent`). A test says `harness` itself to say
 * otherwise (a launched tab whose harness has gone has none).
 */
const info = (patch: Partial<SessionInfo> = {}): SessionInfo => {
  const session = listed(patch);
  const named = session.agent ?? session.foreground?.agent ?? undefined;
  return "harness" in patch || named === undefined ? session : { ...session, harness: named };
};
const listed = (patch: Partial<SessionInfo>): SessionInfo => ({
  tab_id: "t1",
  name: "Shell",
  agent: null,
  profile_id: "pwsh",
  cwd: "C:\\dev\\my-app",
  project: "C:\\dev\\my-app",
  subfolder: "",
  mode: null,
  state: { kind: "running" },
  command: { kind: "unknown" },
  paused: false,
  elevated: false,
  foreground: null,
  live: null,
  activity: null,
  status_note: null,
  muted: false,
  attention: null,
  stuck: null,
  ...patch,
});

describe("which rows are a plain shell at its prompt, so their name says no Idle (#539)", () => {
  const atPrompt = { command: { kind: "prompt", last_exit: 0 } } satisfies Partial<SessionInfo>;
  it.each(["pwsh", "cmd", "git-bash", "zsh", "wsl-ubuntu", "a-profile-that-is-gone"])("%s", (profile_id) => {
    expect(rowLabel(toRow(info({ ...atPrompt, profile_id }), PROFILES))).not.toContain("Idle");
  });
  it("keeps Idle on a harness of the person's own typed into a shell, which wears the generic mark", () => {
    const session = info({ foreground: { program: "node", command_line: "node agent.js", agent: "my-agent" }, activity: "idle" });
    const row = toRow(session, PROFILES);
    expect(row).toMatchObject({ agent: "generic", status: "idle" });
    const [named] = nameAgents([row], [session], [{ id: "my-agent", name: "My Agent" }]);
    expect(rowLabel(named!)).toContain("My Agent, Idle");
  });
});

describe("toRow", () => {
  // #801: a shell command's end (#800) is Needs you, and nothing asked: the row says so, so no page calls it a question.
  it("marks a command's end, and no program's call", () => {
    const ended = toRow(info({ attention: { message: "Command Finished", since_ms: 1000, ended: true } }), PROFILES);
    expect(ended).toMatchObject({ status: "needs-question", phrase: "Command Finished", commandEnded: true });
    expect(toRow(info({ attention: { message: "Build done", since_ms: 1000 } }), PROFILES)).not.toHaveProperty("commandEnded");
    // The wait's time follows it (#802).
    expect(rowLabel(ended)).toMatch(/Needs you, \d/);
    expect(rowLabel(ended)).not.toMatch(/question/i);
  });
  it("attention on a plain shell is needs-question with its message", () => {
    for (const patch of [{}, { command: { kind: "running" } }, { command: { kind: "prompt", last_exit: 2 } }, { foreground: { program: "docker", command_line: "docker build .", agent: null } }] satisfies Partial<SessionInfo>[]) {
      const row = toRow(info({ ...patch, attention: { message: "Build done", since_ms: 1000 } }), PROFILES);
      expect(row).toMatchObject({ status: "needs-question", phrase: "Build done" });
      expect(rowLabel(row)).toContain("Needs you");
      expect(rowLabel(row)).toContain("Build done");
    }
  });

  it("an_antigravity_row_with_a_limited_needs_you_says_status_limited", () => {
    const limited = toRow(info({ agent: "antigravity", attention: { message: "Waiting for you in the terminal", since_ms: 1000, limited: true } }), PROFILES);
    expect(limited).toMatchObject({ agent: "antigravity", status: "needs-question", phrase: "Waiting for you in the terminal · Status Limited", note: "Status Limited" });
    expect(rowLabel(limited)).toContain("Waiting for you in the terminal · Status Limited");
  });
  it("an_antigravity_prompt_shows_over_its_live_status: agy's hooks keep the row live while its own prompt waits", () => {
    const live: LiveStatus = { state: "working", phrase: "Running `echo hi`", since_ms: 0, recap: null, model: null, effort: null, context_pct: null, five_hour_pct: null, five_hour_resets_at: null, seven_day_pct: null, subagents: 0 };
    const row = toRow(info({ agent: "antigravity", live, attention: { message: "Waiting for You in the Terminal", since_ms: 1000, limited: true } }), PROFILES);
    // The row's status is not limited, so it doesn't say it is (#711).
    expect(row).toMatchObject({ status: "needs-question", phrase: "Waiting for You in the Terminal" });
    expect(row).not.toHaveProperty("note");
    expect(rowLabel(row)).not.toContain("Status Limited");
    expect(rowTitle(row)).not.toContain("Status Limited");
    // A bell or a notification on a live row stays behind the live status, as before.
    const bell = toRow(info({ agent: "claude", live, attention: { message: null, since_ms: 1000 } }), PROFILES);
    expect(bell).toMatchObject({ status: "working" });
  });
  it("a recognised harness's row has its mark and no status, no hooks to wait for and no setup", () => {
    for (const agent of RECOGNISED_IDS) {
      const row = toRow(info({ agent }), PROFILES, { claude: "none" });
      expect(row, agent).toMatchObject({ status: "none", phrase: "" });
      expect(row.agent, agent).toBe(isAgentId(agent) ? agent : "generic");
      for (const key of ["setupLink", "note", "statusNote"]) expect(row, `${agent} ${key}`).not.toHaveProperty(key);
    }
  });
  it("a recognised harness's accessible name says its name and no status", () => {
    const row = toRow(info({ agent: "copilot", name: "api" }), PROFILES);
    const label = rowLabel(row);
    expect(label).toContain("api, my-app.");
    expect(label).toContain("GitHub Copilot.");
    for (const status of ["Idle", "Working", "Done", "Needs you", "Status Limited", "Running a command", "Running a Command"]) expect(label, status).not.toContain(status);
    expect(label).not.toMatch(/,\s*\./);
    expect(rowTitle(row)).not.toContain("Status Limited");
  });
  it("a recognised harness's row shows no status however its terminal has been busy", () => {
    const live: LiveStatus = { state: "working", phrase: "Editing", since_ms: 0, recap: null, model: null, effort: null, context_pct: null, five_hour_pct: null, five_hour_resets_at: null, seven_day_pct: null, subagents: 0 };
    for (const patch of [{ activity: "working" }, { activity: "idle" }, { status_note: "Copilot CLI 0.9 is older than StackADE knows" }, { live }, { attention: { message: "Asks", since_ms: 1, limited: true } }, { attention: { message: "Bell", since_ms: 1, limited: false } }, { attention: { message: null, since_ms: 1 } }, { stuck: { reason: "repeat", since_ms: 1 } }] satisfies Partial<SessionInfo>[]) {
      expect(toRow(info({ agent: "grok", ...(patch as Partial<SessionInfo>) }), PROFILES), JSON.stringify(patch)).toMatchObject({ status: "none", phrase: "" });
    }
  });
  it("a recognised harness's row still says when its terminal has ended, exited or paused", () => {
    expect(toRow(info({ agent: "amp", state: { kind: "exited", code: 1 } }), PROFILES)).toMatchObject({ status: "ended", phrase: "Exited with Code 1" });
    expect(toRow(info({ agent: "amp", state: { kind: "ended" } }), PROFILES)).toMatchObject({ status: "ended", phrase: "Ended Last Time" });
    expect(toRow(info({ agent: "amp", paused: true }), PROFILES)).toMatchObject({ status: "paused" });
  });

  it("an_antigravity_row_shows_no_plan_meter: only Claude Code's five-hour use makes the ring", () => {
    const live: LiveStatus = { state: "idle", phrase: "", since_ms: 0, recap: null, model: null, effort: null, context_pct: null, five_hour_pct: 80, five_hour_resets_at: null, seven_day_pct: null, subagents: 0 };
    expect(planRing([info({ agent: "antigravity", live })])).toBeUndefined();
    expect(toRow(info({ agent: "antigravity", live }), PROFILES)).not.toHaveProperty("planPct");
  });
  it("attention from a tool's prompt is marked Status limited, a plain one is not", () => {
    const limited = toRow(info({ attention: { message: "Asks to continue", since_ms: 1000, limited: true } }), PROFILES);
    expect(limited).toMatchObject({ status: "needs-question", phrase: "Asks to continue · Status Limited", note: "Status Limited" });
    expect(rowLabel(limited)).toContain("Asks to continue · Status Limited");
    const plain = toRow(info({ attention: { message: "Asks to continue", since_ms: 1000 } }), PROFILES);
    expect(plain).toMatchObject({ phrase: "Asks to continue" });
    expect(plain.note).toBeUndefined();
  });

  it("attention without a message says Wants your attention", () => {
    expect(toRow(info({ attention: { message: null, since_ms: 1000 } }), PROFILES)).toMatchObject({ status: "needs-question", phrase: "Wants Your Attention" });
  });

  it("attention on a paused shell stays paused", () => {
    expect(toRow(info({ paused: true, attention: { message: "Build done", since_ms: 1000 } }), PROFILES)).toMatchObject({ status: "paused", phrase: "" });
  });

  it("attention on an agent without live status wins over setup and activity", () => {
    for (const agent of ["claude", "codex"]) {
      const row = toRow(info({ agent, activity: "working", attention: { message: "Build done", since_ms: 1000 } }), PROFILES, { claude: "none" });
      expect(row).toMatchObject({ status: "needs-question", phrase: "Build done" });
      expect(row.setupLink).toBeUndefined();
    }
  });

  it("attention leaves ended and exited rows unchanged", () => {
    const attention = { message: "Build done", since_ms: 1000 };
    expect(toRow(info({ attention, state: { kind: "ended" } }), PROFILES)).toMatchObject({ status: "ended", phrase: "Ended Last Time" });
    expect(toRow(info({ attention, state: { kind: "exited", code: 3 } }), PROFILES)).toMatchObject({ status: "ended", phrase: "Exited with Code 3" });
  });

  it("labels the tab by the folder it is in, and keys its group by the repository", () => {
    const row = toRow(info({ cwd: "C:\\w\\app\\src", project: "C:\\w\\app" }), PROFILES);
    expect(row.project).toBe("src");
    expect(row.projectKey).toBe("C:\\w\\app");
  });

  it("maps exited to ended with code phrase", () => {
    const row = toRow(info({ state: { kind: "exited", code: 3 } }), PROFILES);
    expect(row.status).toBe("ended");
    expect(row.phrase).toBe("Exited with Code 3");
  });

  it("an ended tab reads Ended", () => {
    const row = toRow(info({ state: { kind: "ended" } }), PROFILES);
    expect(row.status).toBe("ended");
    expect(row.phrase).toContain("Ended");
  });

  it("agent session is limited, never working", () => {
    const row = toRow(info({ agent: "claude", name: "Claude Code" }), PROFILES);
    expect(row.agent).toBe("claude");
    expect(row.status).toBe("limited");
    expect(row.phrase).toBe("Status Arrives with Hooks");
  });

  it("a running, paused agent is Paused, with no phrase", () => {
    const row = toRow(info({ agent: "claude", paused: true }), PROFILES);
    expect(row.status).toBe("paused");
    expect(row.phrase).toBe("");
    expect(rowLabel(row)).toContain("Paused");
  });

  it("a paused shell is Paused too, ahead of running a command", () => {
    expect(toRow(info({ paused: true, command: { kind: "running" } as SessionInfo["command"] }), PROFILES).status).toBe("paused");
  });

  it("an exited agent session is ended, not limited", () => {
    expect(toRow(info({ agent: "codex", state: { kind: "exited", code: 0 } }), PROFILES).status).toBe("ended");
  });

  it("a running shell is idle with no phrase", () => {
    const row = toRow(info(), PROFILES);
    expect(row.status).toBe("idle");
    expect(row.phrase).toBe("");
  });

  it("git bash profile maps to gitbash mark", () => {
    expect(toRow(info({ profile_id: "git-bash" }), PROFILES).agent).toBe("gitbash");
  });

  it("maps each shell family to its mark", () => {
    const kind = (profile_id: string) => toRow(info({ profile_id }), PROFILES).agent;
    expect(kind("pwsh")).toBe("powershell");
    expect(kind("cmd")).toBe("cmd");
    expect(kind("zsh")).toBe("zsh");
    expect(kind("wsl-ubuntu")).toBe("wsl");
  });

  it.each([
    [["/bin/zsh", "-l"], "zsh"],
    [["C:\\msys64\\usr\\bin\\zsh.exe"], "zsh"],
    [["C:\\Program Files\\Git\\bin\\bash.exe", "-l"], "gitbash"],
    [["/bin/bash", "-l"], "bash"],
    [["ssh", "myserver"], "bash"],
  ])("a POSIX profile of the person's own starting %j wears the %s mark", (command, mark) => {
    const own: Profile = { ...profile("custom-1", "posix"), command };
    expect(toRow(info({ profile_id: "custom-1" }), [own]).agent).toBe(mark);
  });

  it("a tab whose profile is gone wears the unnamed shell mark", () => {
    expect(toRow(info({ profile_id: "deleted" }), PROFILES).agent).toBe("shell");
  });

  it("carries id, name and the last folder of the cwd", () => {
    const row = toRow(info({ tab_id: "abc", name: "api", cwd: "C:\\dev\\my-app\\" }), PROFILES);
    expect(row).toMatchObject({ id: "abc", name: "api", project: "my-app" });
    expect(row).not.toHaveProperty("number");
    expect(toRow(info({ cwd: "/home/me/proj", project: "/home/me/proj" }), PROFILES).project).toBe("proj");
  });

  it("carries the mode the session started in, and none when the core has none", () => {
    expect(toRow(info({ agent: "claude", mode: "bypass" }), PROFILES).mode).toBe("bypass");
    expect(toRow(info({ agent: "claude", mode: null }), PROFILES).mode).toBeUndefined();
  });

  describe("shell command state", () => {
    const row = (command: SessionInfo["command"]) => toRow(info({ command }), PROFILES);

    it("before any mark the shell is idle with no phrase", () => {
      expect(row({ kind: "unknown" })).toMatchObject({ status: "idle", phrase: "" });
    });

    it("a running command is working", () => {
      expect(row({ kind: "running" })).toMatchObject({ status: "working", phrase: "Running a Command" });
    });

    it("a failed last command is idle with the exit code", () => {
      expect(row({ kind: "prompt", last_exit: 2 })).toMatchObject({ status: "idle", phrase: "Last Command Failed (Exit 2)" });
    });

    it("a prompt after success or with no code is idle with no phrase", () => {
      expect(row({ kind: "prompt", last_exit: 0 })).toMatchObject({ status: "idle", phrase: "" });
      expect(row({ kind: "prompt", last_exit: null })).toMatchObject({ status: "idle", phrase: "" });
    });

    it("an exited shell is ended whatever its command state", () => {
      const ended = toRow(info({ state: { kind: "exited", code: 0 }, command: { kind: "running" } }), PROFILES);
      expect(ended).toMatchObject({ status: "ended", phrase: "Exited with Code 0" });
    });

    it("an agent session ignores command state", () => {
      expect(toRow(info({ agent: "claude", command: { kind: "running" } }), PROFILES).status).toBe("limited");
    });
  });

  describe("foreground", () => {
    const fg = (program: string, command_line: string | null, agent: string | null = null) => ({ program, command_line, agent });

    it.each(["node", "ssh", "fake-agent"])("a PowerShell tab with %s in front keeps PowerShell's mark", (program) => {
      expect(toRow(info({ foreground: fg(program, program) }), PROFILES).agent).toBe("powershell");
    });

    it("a shell running a program keeps the shell's mark and names the program, never the command line", () => {
      const row = toRow(info({ foreground: fg("docker", "docker compose up --secret-flag") }), PROFILES);
      expect(row).toMatchObject({ agent: "powershell", status: "working", phrase: "Running docker" });
      expect(row.phrase).not.toContain("compose");
      expect(row.phrase).not.toContain("secret");
    });

    it("a shell running npm reads Running npm whatever its arguments", () => {
      expect(toRow(info({ foreground: fg("npm", "npm test -- --token abc") }), PROFILES).phrase).toBe("Running npm");
    });

    it("without a command line the phrase names the program", () => {
      const row = toRow(info({ foreground: fg("fake-agent", null) }), PROFILES);
      expect(row).toMatchObject({ agent: "powershell", status: "working", phrase: "Running fake-agent" });
    });

    it("a known agent in a shell shows as that agent, limited until the hooks arrive", () => {
      const row = toRow(info({ foreground: fg("codex", "codex", "codex") }), PROFILES);
      expect(row).toMatchObject({ agent: "codex", status: "limited", phrase: "Status Arrives with Hooks" });
    });

    it("a shell row running a hooked agent shows its live status", () => {
      const live: LiveStatus = { state: "working", phrase: "Running `npm test`", since_ms: 0, recap: null, model: null, effort: null, context_pct: null, five_hour_pct: null, five_hour_resets_at: null, seven_day_pct: null, subagents: 0 };
      for (const profile_id of ["wsl-ubuntu", "pwsh"]) {
        const row = toRow(info({ profile_id, foreground: fg("claude", null, "claude"), live }), PROFILES);
        expect(row, profile_id).toMatchObject({ agent: "claude", status: "working", phrase: "Running `npm test`" });
      }
    });

    it("without live status it still waits for the hooks", () => {
      const row = toRow(info({ profile_id: "wsl-ubuntu", foreground: fg("agy", null, "antigravity") }), PROFILES);
      expect(row).toMatchObject({ agent: "antigravity", status: "limited", phrase: "Status Arrives with Hooks" });
    });

    it("an own agent in front keeps the fallback even with live status", () => {
      const live: LiveStatus = { state: "working", phrase: "Editing", since_ms: 0, recap: null, model: null, effort: null, context_pct: null, five_hour_pct: null, five_hour_resets_at: null, seven_day_pct: null, subagents: 0 };
      expect(toRow(info({ foreground: fg("mine", "mine", "mine"), live }), PROFILES)).toMatchObject({ status: "limited", phrase: "Status Limited" });
    });
    it("a recognised harness in front shows its mark and no status, even with live status", () => {
      const live: LiveStatus = { state: "working", phrase: "Editing", since_ms: 0, recap: null, model: null, effort: null, context_pct: null, five_hour_pct: null, five_hour_resets_at: null, seven_day_pct: null, subagents: 0 };
      for (const patch of [{}, { live }, { activity: "working" as const }])
        expect(toRow(info({ foreground: fg("grok", "grok", "grok"), ...patch }), PROFILES)).toMatchObject({ agent: "grok", status: "none", phrase: "" });
    });

    it("no foreground keeps the shell's own mark", () => {
      expect(toRow(info({ foreground: null }), PROFILES).agent).toBe("powershell");
    });

    it("paused, exited and ended win over the foreground", () => {
      const foreground = fg("docker", "docker compose up");
      expect(toRow(info({ foreground, paused: true }), PROFILES)).toMatchObject({ status: "paused", agent: "powershell" });
      expect(toRow(info({ foreground, state: { kind: "exited", code: 1 } }), PROFILES)).toMatchObject({ status: "ended", agent: "powershell" });
      expect(toRow(info({ foreground, state: { kind: "ended" } }), PROFILES)).toMatchObject({ status: "ended", agent: "powershell" });
    });

    it("a launched agent row ignores the foreground", () => {
      const row = toRow(info({ agent: "claude", foreground: fg("docker", "docker compose up") }), PROFILES);
      expect(row).toMatchObject({ agent: "claude", status: "limited" });
    });
  });

  describe("an own agent has no hooks to wait for", () => {
    const fg = (program: string, agent: string) => ({ program, command_line: program, agent });
    it("a row without activity reads Status limited, not Status arrives with hooks", () => {
      expect(toRow(info({ agent: "mine" }), PROFILES)).toMatchObject({ status: "limited", phrase: "Status Limited" });
    });
    it("a row with activity reads Working or Idle · Status Limited", () => {
      expect(toRow(info({ agent: "mine", activity: "working" }), PROFILES)).toMatchObject({ status: "working", phrase: "Working · Status Limited" });
      expect(toRow(info({ agent: "mine", activity: "idle" }), PROFILES)).toMatchObject({ status: "idle", phrase: "Idle · Status Limited" });
    });
    it("keeps the core's own note when it gives one", () => {
      expect(toRow(info({ agent: "mine", status_note: "Mine 0.9 is older than StackADE knows" }), PROFILES).phrase).toBe("Mine 0.9 is older than StackADE knows");
    });
    it("a shell whose foreground is an own agent gets the same fallback", () => {
      expect(toRow(info({ foreground: fg("mine", "mine") }), PROFILES)).toMatchObject({ status: "limited", phrase: "Status Limited" });
      expect(toRow(info({ foreground: fg("mine", "mine"), activity: "working" }), PROFILES)).toMatchObject({ status: "working", phrase: "Working · Status Limited" });
      expect(toRow(info({ foreground: fg("mine", "mine"), activity: "idle" }), PROFILES)).toMatchObject({ status: "idle", phrase: "Idle · Status Limited" });
    });
    it("leaves the copy of the adapters unchanged", () => {
      for (const agent of ["claude", "codex", "antigravity"]) {
        expect(toRow(info({ agent }), PROFILES).phrase, agent).toBe("Status Arrives with Hooks");
        expect(toRow(info({ foreground: fg(agent, agent), activity: "working" }), PROFILES), agent).toMatchObject({ status: "limited", phrase: "Status Arrives with Hooks" });
      }
    });
    it("a row started with the DeepSeek preset shows the deepseek mark and keeps Claude's hook copy", () => {
      const row = toRow(info({ agent: "claude", preset: "deepseek" }), PROFILES);
      expect(row).toMatchObject({ agent: "deepseek", phrase: "Status Arrives with Hooks" });
      expect(toRow(info({ agent: "claude" }), PROFILES).agent).toBe("claude");
      expect(toRow(info({ agent: "claude", preset: "unknown-preset" }), PROFILES).agent).toBe("claude");
    });
    it("a manifest agent with no mark of its own gets the generic mark", () => {
      expect(toRow(info({ agent: "aider" }), PROFILES).agent).toBe("generic");
    });
    it("names a generic-marked agent from the catalog, else from its program, else leaves the generic name", () => {
      const crush = info({ agent: "crush", foreground: { program: "crush-cli", command_line: null, agent: null } });
      const rows = [toRow(crush, PROFILES), toRow(info({ tab_id: "t2", agent: "own" }), PROFILES), toRow(info({ tab_id: "t3", agent: "claude" }), PROFILES)];
      expect(rows[0]!.agentName).toBe("crush-cli");
      const named = nameAgents(rows, [crush, info({ tab_id: "t2", agent: "own" }), info({ tab_id: "t3", agent: "claude" })], [{ id: "crush", name: "Crush" }]);
      expect(named[0]!.agentName).toBe("Crush");
      expect(named[1]!.agentName).toBeUndefined();
      expect(named[2]!.agentName).toBeUndefined();
      expect(rowLabel(named[0]!, "comfortable")).toContain("Crush");
      expect(rowLabel(named[0]!, "comfortable")).not.toContain("Own agent");
      expect(rowLabel(named[1]!, "comfortable")).toContain("Own agent");
    });
    it("Aider typed into a shell shows the generic mark with Aider's name and no status", () => {
      const typed = info({ foreground: { program: "aider", command_line: "aider", agent: "aider" } });
      const [row] = nameAgents([toRow(typed, PROFILES)], [typed], [{ id: "aider", name: "Aider" }]);
      expect(row).toMatchObject({ agent: "generic", agentName: "Aider", status: "none" });
      expect(rowLabel(row!)).toContain("Aider.");
    });
  });

  describe("the set up link", () => {
    it("a claude row without hooks links to set up", () => {
      for (const claude of ["none", "partial", "orphaned"] as const) {
        const row = toRow(info({ agent: "claude" }), PROFILES, { claude });
        expect(row).toMatchObject({ status: "limited", phrase: "Status Limited · Set Up", setupLink: true });
      }
    });
    it("wsl_agent_tab_ignores_the_windows_hooks_state", () => {
      for (const agent of ["claude", "codex"] as const) {
        const row = toRow(info({ agent, profile_id: "wsl-ubuntu" }), PROFILES, { [agent]: "none" });
        expect(row.setupLink).toBeUndefined();
        expect(row).toMatchObject({ status: "limited", phrase: "Status Arrives with Hooks" });
      }
      expect(toRow(info({ agent: "codex", profile_id: "wsl-ubuntu", status_note: "Can't read Codex's version in Ubuntu" }), PROFILES, { codex: "none" })).toMatchObject({ phrase: "Can't read Codex's version in Ubuntu" });
    });
    it("windows_agent_tab_still_links_to_set_up", () => {
      expect(toRow(info({ agent: "codex", profile_id: "pwsh" }), PROFILES, { codex: "none" })).toMatchObject({ phrase: "Status Limited · Set Up", setupLink: true });
    });
    it("wsl_shell_row_with_a_hook_agent_foreground_shows_the_status_note", () => {
      const foreground = { program: "codex", command_line: null, agent: "codex" };
      expect(toRow(info({ profile_id: "wsl-ubuntu", foreground, status_note: "Codex 0.166.0 is not one StackADE has recorded yet" }), PROFILES)).toMatchObject({ status: "limited", phrase: "Codex 0.166.0 is not one StackADE has recorded yet" });
      expect(toRow(info({ profile_id: "wsl-ubuntu", foreground }), PROFILES).phrase).toBe("Status Arrives with Hooks");
    });
    it("an installed claude row has no link", () => {
      const row = toRow(info({ agent: "claude" }), PROFILES, { claude: "installed" });
      expect(row.setupLink).toBeUndefined();
      expect(row.phrase).toBe("Status Arrives with Hooks");
    });
    it("a shell row never has one", () => {
      const row = toRow(info(), PROFILES, { claude: "none" });
      expect(row.setupLink).toBeUndefined();
      expect(row.phrase).not.toBe("Status Limited");
      expect(toRow(info({ foreground: { program: "claude", command_line: null, agent: "claude" } }), PROFILES, { claude: "none" }).setupLink).toBeUndefined();
    });
    it("a claude row has none before the state is known, and a codex row none for Claude's state", () => {
      expect(toRow(info({ agent: "codex" }), PROFILES, { claude: "none" }).setupLink).toBeUndefined();
      expect(toRow(info({ agent: "claude" }), PROFILES).setupLink).toBeUndefined();
      expect(toRow(info({ agent: "claude" }), PROFILES, { codex: "none" }).setupLink).toBeUndefined();
    });
    it("a Codex row without hooks offers the setup", () => {
      for (const codex of ["none", "partial", "orphaned"] as const) {
        expect(toRow(info({ agent: "codex" }), PROFILES, { codex })).toMatchObject({ status: "limited", phrase: "Status Limited · Set Up", setupLink: true });
      }
    });
    it("an installed but untrusted Codex keeps the limited fallback with no setup link", () => {
      const r = toRow(info({ agent: "codex", activity: "working" }), PROFILES, { codex: "installed" });
      expect(r.setupLink).toBeUndefined();
      expect(r).toMatchObject({ status: "working", phrase: "Working · Status Limited" });
      expect(toRow(info({ agent: "codex" }), PROFILES, { codex: "installed" })).toMatchObject({ status: "limited", phrase: "Status Arrives with Hooks" });
    });
  });
});

describe("toRow: live status", () => {
  const NOW = 1_000_000;
  const live = (patch: Partial<LiveStatus> = {}): LiveStatus => ({ state: "idle", phrase: "", since_ms: NOW - 5000, recap: null, model: null, effort: null, context_pct: null, five_hour_pct: null, five_hour_resets_at: null, seven_day_pct: null, subagents: 0, ...patch });
  const claude = (l: LiveStatus | null, patch: Partial<SessionInfo> = {}) => info({ agent: "claude", live: l, ...patch });
  const row = (l: LiveStatus | null, patch: Partial<SessionInfo> = {}) => toRow(claude(l, patch), PROFILES, { claude: "installed" }, NOW);

  it("a Codex row with live status shows its phrase", () => {
    const l = live({ state: "working", phrase: "Running a command" });
    expect(toRow(info({ agent: "codex", live: l }), PROFILES, { codex: "none" }, NOW)).toMatchObject({ agent: "codex", status: "working", phrase: "Running a command" });
  });

  it("a live status's detail (the command or the file the phrase leaves out) reaches the row, and nothing is made up without one", () => {
    const l = live({ state: "needs_permission", phrase: "Wants to Run Bash", detail: "npm test" });
    expect(row(l)).toMatchObject({ status: "needs-permission", phrase: "Wants to Run Bash", detail: "npm test" });
    expect(row(live({ state: "working", phrase: "Thinking" }))).not.toHaveProperty("detail");
  });

  it("attention is ignored when live is set", () => {
    for (const agent of [null, "claude"]) {
      const l = live({ state: "working", phrase: "Thinking" });
      expect(row(l, { agent, attention: { message: "Build done", since_ms: NOW } })).toEqual(row(l, { agent }));
    }
  });
  it("stuck repeat reads Same command 9× in 4 min", () => {
    const l = live({ state: "working", phrase: "Thinking", model: "Opus", effort: "high", context_pct: 42, subagents: 2, recap: { text: "Fixed it", at_ms: NOW - 7000 } });
    const r = row(l, { mode: "plan", stuck: { reason: "repeat", since_ms: NOW } });
    expect(r).toEqual({ ...row(l, { mode: "plan" }), status: "stuck", phrase: "Same Command 9× in 4 Min" });
    expect(rowLabel(r)).toContain("Same Command 9× in 4 Min");
    expect(rowTitle(r)).toContain("Same Command 9× in 4 Min");
  });
  it("stuck quiet reads No progress for 10 min", () => {
    const r = row(live({ state: "working", phrase: "Thinking" }), { stuck: { reason: "quiet", since_ms: NOW } });
    expect(r).toMatchObject({ status: "stuck", phrase: "No Progress for 10 Min" });
    expect(rowLabel(r)).toContain("No Progress for 10 Min");
    expect(rowTitle(r)).toContain("No Progress for 10 Min");
  });
  it("stuck outside Working is ignored", () => {
    for (const state of ["idle", "needs_permission", "needs_question", "done", "error", "ended"] as const) {
      const l = live({ state, phrase: "Original phrase" });
      expect(row(l, { stuck: { reason: "repeat", since_ms: NOW } })).toEqual(row(l));
    }
    expect(row(null, { stuck: { reason: "quiet", since_ms: NOW } })).toEqual(row(null));
  });

  it.each([
    ["idle", "idle"],
    ["working", "working"],
    ["needs_permission", "needs-permission"],
    ["needs_question", "needs-question"],
    ["done", "done-seen"],
    ["error", "error"],
    ["ended", "ended"],
  ] as const)("maps %s to %s", (state, glyph) => {
    expect(row(live({ state, phrase: "p" })).status).toBe(glyph);
    expect(row(live({ state, phrase: "p" })).phrase).toBe("p");
  });
  describe("unread, from the turns field", () => {
    const unread = { finished: 2, seen: 1, oldest_unread_ms: NOW - 9000 };
    const read = { finished: 2, seen: 2, oldest_unread_ms: null };

    it("maps a Done with an unread turn to the vivid check, and a read one to the thin check", () => {
      expect(row(live({ state: "done" }), { turns: unread })).toMatchObject({ status: "done-unseen", unread: true });
      expect(row(live({ state: "done" }), { turns: read })).toMatchObject({ status: "done-seen" });
      expect(row(live({ state: "done" }), { turns: read }).unread).toBeUndefined();
    });

    it("carries the count of finished turns, so a rise reads as a cycle that finished", () => {
      expect(row(live({ state: "done" }), { turns: unread }).finished).toBe(2);
      expect(row(live({ state: "done" }), { turns: read }).finished).toBe(2);
      expect(row(live({ state: "done" })).finished).toBeUndefined();
    });

    it("maps a Done with no turns at all to the thin check, as before", () => {
      expect(row(live({ state: "done" }))).toMatchObject({ status: "done-seen" });
      expect(row(live({ state: "done" })).unread).toBeUndefined();
    });

    it.each(["idle", "working", "needs_permission", "needs_question", "error", "ended"] as const)("marks a %s row unread and keeps its glyph", (state) => {
      const plain = row(live({ state, phrase: "p" }));
      const r = row(live({ state, phrase: "p" }), { turns: unread });
      expect(r.unread).toBe(true);
      expect(r.status).toBe(plain.status);
    });

    it("marks an exited, an ended and a plain-limited row unread whatever its glyph", () => {
      expect(toRow(info({ agent: "claude", state: { kind: "exited", code: 1 }, turns: unread }), PROFILES, {}, NOW)).toMatchObject({ status: "ended", unread: true });
      expect(toRow(info({ agent: "claude", state: { kind: "ended" }, turns: unread }), PROFILES, {}, NOW)).toMatchObject({ status: "ended", unread: true });
      expect(toRow(info({ agent: "claude", turns: unread }), PROFILES, { claude: "installed" }, NOW)).toMatchObject({ status: "limited", unread: true });
    });

    it("marks a shell with an agent in it unread too", () => {
      expect(toRow(info({ turns: unread }), PROFILES, {}, NOW)).toMatchObject({ status: "idle", unread: true });
    });

    it("is not unread when the oldest-unread time is none, whatever the counts say", () => {
      expect(row(live({ state: "done" }), { turns: { finished: 3, seen: 0, oldest_unread_ms: null } }).unread).toBeUndefined();
    });
  });
  it("carries model, effort, context and subagents, and leaves out what is null or 0", () => {
    const r = row(live({ model: "Opus", effort: "high", context_pct: 42, subagents: 2 }));
    expect(r).toMatchObject({ model: "Opus", effort: "high", contextPct: 42, subagents: 2 });
    const bare = row(live());
    expect(Object.keys(bare)).not.toEqual(expect.arrayContaining(["model"]));
    for (const k of ["model", "effort", "contextPct", "subagents", "recap"]) expect(Object.keys(bare)).not.toContain(k);
  });
  it("reads Done · recap on a done row that has one, and Done without", () => {
    expect(row(live({ state: "done", phrase: "Done", recap: { text: "Fixed it", at_ms: NOW - 7000 } })).phrase).toBe("Done · Fixed it");
    expect(row(live({ state: "done", phrase: "Done" })).phrase).toBe("Done");
    expect(row(live({ state: "idle", phrase: "Idle", recap: { text: "Fixed it", at_ms: NOW - 7000 } })).phrase).toBe("Idle");
  });
  it("gives the recap its age and a done row its age", () => {
    const r = row(live({ state: "done", since_ms: NOW - 3000, recap: { text: "Fixed it", at_ms: NOW - 7000 } }));
    expect(r.recap).toEqual({ text: "Fixed it", ageMs: 7000 });
    expect(r.ageMs).toBe(3000);
    expect(r.waitingMs).toBeUndefined();
  });
  it("gives a needs-you row how long it has waited", () => {
    expect(row(live({ state: "needs_permission", since_ms: NOW - 9000 })).waitingMs).toBe(9000);
    expect(row(live({ state: "needs_question", since_ms: NOW - 2000 })).waitingMs).toBe(2000);
  });
  it("never reports a negative age when the clock is behind", () => {
    expect(row(live({ state: "needs_permission", since_ms: NOW + 500 })).waitingMs).toBe(0);
  });
  it("falls back to output activity with a status-limited note on the tooltip", () => {
    const w = row(null, { activity: "working" });
    expect(w).toMatchObject({ status: "working", phrase: "Working · Status Limited", note: "Status Limited" });
    const i = row(null, { activity: "idle" });
    expect(i).toMatchObject({ status: "idle", phrase: "Idle · Status Limited", note: "Status Limited" });
    expect(rowTitle(w)).toContain("Status Limited");
  });
  it("says set up for a Claude row without hooks, and the core's note otherwise", () => {
    const setup = toRow(claude(null, { status_note: "x" }), PROFILES, { claude: "none" }, NOW);
    expect(setup).toMatchObject({ status: "limited", phrase: "Status Limited · Set Up", setupLink: true });
    const noted = row(null, { status_note: "Live status is off for Claude Code" });
    expect(noted).toMatchObject({ status: "limited", phrase: "Live status is off for Claude Code" });
    expect(noted.setupLink).toBeUndefined();
    expect(row(null).phrase).toBe("Status Arrives with Hooks");
  });
  it("keeps offering the setup for a Claude row without hooks, even while its output shows activity", () => {
    const r = toRow(claude(null, { activity: "working" }), PROFILES, { claude: "none" }, NOW);
    expect(r).toMatchObject({ status: "limited", phrase: "Status Limited · Set Up", setupLink: true });
  });
  it("puts the core's reason in the fallback row's note", () => {
    const r = row(null, { activity: "idle", status_note: "Live status is off for Claude Code" });
    expect(r).toMatchObject({ status: "idle", phrase: "Idle · Status Limited", note: "Status Limited · Live status is off for Claude Code", statusNote: "Live status is off for Claude Code" });
  });
  it("puts the limited status in the fallback row's accessible name", () => {
    const r = row(null, { activity: "idle", status_note: "Live status is off for Claude Code" });
    expect(rowLabel(r)).toContain("Idle · Status Limited. Claude, Idle. Status limited: Live status is off for Claude Code.");
    expect(rowLabel(row(null, { activity: "idle" }))).not.toContain("Status limited:");
  });
  it("lets live status win over a missing setup", () => {
    expect(toRow(claude(live({ state: "working", phrase: "Thinking" })), PROFILES, { claude: "none" }, NOW)).toMatchObject({ status: "working", phrase: "Thinking" });
  });
});

// #791 "The time stays in the data": a bell, a command's end and a harness's own report come with no live status, and
// still have a time, which orders the tray, Departures and Ctrl+Shift+N and is said in the row's name (#802).
describe("a wait without a hook keeps its time", () => {
  const NOW = 1_000_000;
  const live = { state: "needs_question", phrase: "Has a Question", since_ms: NOW - 60_000, recap: null, model: null, effort: null, context_pct: null, five_hour_pct: null, five_hour_resets_at: null, seven_day_pct: null, subagents: 0 } satisfies LiveStatus;
  const waits = [
    info({ tab_id: "newer", agent: "claude", live }),
    info({ tab_id: "bell", attention: { message: "Build done", since_ms: NOW - 180_000 } }),
    info({ tab_id: "ended", attention: { message: "Command Finished", since_ms: NOW - 240_000, ended: true } }),
    info({ tab_id: "trust", agent: "codex", attention: { message: "Asks to Trust This Folder", since_ms: NOW - 120_000, asked_for: "permission" } }),
    info({ tab_id: "limited", agent: "antigravity", attention: { message: "Waiting for You in the Terminal", since_ms: NOW - 300_000, limited: true } }),
  ];
  const rows = waits.map((i) => toRow(i, PROFILES, undefined, NOW));
  const oldestFirst = ["limited", "ended", "bell", "trust", "newer"];

  it("orders Ctrl+Shift+N, the tray and Departures oldest first", () => {
    const entries = laneEntries([], rows, NOW);
    expect(entries.map((e) => e.tab)).toEqual(oldestFirst);
    expect(nextWaiting(entries)?.request.tab).toBe("limited");
    expect(traySessions(entries, rows).map((s) => s.id)).toEqual(oldestFirst);
    expect(splitGroups(boardRows(gateRows(rows, entries))).gate.map((r) => r.id)).toEqual(oldestFirst);
  });
  it("says the time in the row's name, and counts it from the rows' clock", () => {
    expect(rowLabel(rows[1]!)).toContain("3m.");
    expect(rowLabel(toRow(waits[1]!, PROFILES, undefined, NOW + 60_000))).toContain("4m.");
  });
  it("recounts the time every second while the attention is what the row shows", () => {
    for (const shown of waits.slice(1)) expect(ageTick([shown], NOW), shown.tab_id).toBe(1000);
  });
  it("does not for a row that shows no wait", () => {
    const attention = { message: "Build done", since_ms: NOW - 600_000 };
    for (const patch of [{ state: { kind: "ended" } }, { state: { kind: "exited", code: 1 } }, { paused: true }, { harness: RECOGNISED_IDS[0]! }, { agent: "claude", live: { ...live, state: "working" } }] satisfies Partial<SessionInfo>[]) {
      expect(ageTick([info({ ...patch, attention })], NOW), JSON.stringify(patch)).toBeUndefined();
    }
  });
});

describe("ageTick", () => {
  const NOW = 1_000_000;
  const at = (state: LiveStatus["state"], since: number, recapAt: number | null = null): SessionInfo =>
    info({ agent: "claude", live: { state, phrase: "", since_ms: NOW - since, recap: recapAt === null ? null : { text: "r", at_ms: NOW - recapAt }, model: null, effort: null, context_pct: null, five_hour_pct: null, five_hour_resets_at: null, seven_day_pct: null, subagents: 0 } });
  it("counts every second while a session waits for you or an age is under a minute", () => {
    expect(ageTick([at("needs_permission", 600_000)], NOW)).toBe(1000);
    expect(ageTick([at("done", 5000)], NOW)).toBe(1000);
    expect(ageTick([at("working", 600_000, 30_000)], NOW)).toBe(1000);
  });
  it("counts every half minute when the ages shown are in minutes", () => {
    expect(ageTick([at("done", 600_000, 600_000)], NOW)).toBe(30_000);
  });
  it("does not tick when no row shows an age", () => {
    expect(ageTick([at("working", 5000), info()], NOW)).toBeUndefined();
    expect(ageTick([], NOW)).toBeUndefined();
  });
});

describe("planRing", () => {
  const withPct = (n: number, pct: number | null): SessionInfo =>
    info({ tab_id: `t${n}`, live: { state: "idle", phrase: "", since_ms: 0, recap: null, model: null, effort: null, context_pct: null, five_hour_pct: pct, five_hour_resets_at: null, seven_day_pct: null, subagents: 0 } });
  it("takes the highest five-hour use among the sessions that report one", () => {
    const c = (n: number, pct: number | null) => ({ ...withPct(n, pct), agent: "claude" });
    expect(planRing([c(1, 20), c(2, 61), c(3, null), info()])).toEqual({ pct: 61 });
  });
  it("counts only Claude rows: a claude run inside a shell tab does not feed the ring", () => {
    const shell = withPct(1, 85);
    const claudeRow = { ...withPct(2, 4), agent: "claude" };
    expect(planRing([shell, claudeRow])).toEqual({ pct: 4 });
    expect(planRing([shell])).toBeUndefined();
  });
  it("is undefined when none does", () => {
    expect(planRing([{ ...withPct(1, null), agent: "claude" }, info()])).toBeUndefined();
    expect(planRing([])).toBeUndefined();
  });
  it("leaves out a use whose 5-hour window has reset, and says when the shown one runs out", () => {
    const c = (n: number, pct: number, resets: number | null): SessionInfo => {
      const row = withPct(n, pct);
      return { ...row, agent: "claude", live: row.live && { ...row.live, five_hour_resets_at: resets } };
    };
    const now = 1_000_000_000_000;
    const gone = now / 1000 - 1;
    const soon = now / 1000 + 600;
    expect(planRing([c(1, 90, gone), c(2, 12, soon)], now)).toEqual({ pct: 12, until: soon * 1000 });
    expect(planRing([c(1, 90, gone)], now)).toBeUndefined();
    expect(planRing([c(1, 30, null)], now)).toEqual({ pct: 30 });
  });
});

describe("toRow: the setup result on an agent row", () => {
  const agent = (setup: SessionInfo["setup"]) => info({ agent: "claude", setup });
  it("says a failed setup with its exit code and links to the setup tab", () => {
    const row = toRow(agent({ tab_id: "t-s", outcome: { kind: "failed", code: 3 } }), PROFILES);
    expect(row.setupNote).toEqual({ text: "Setup failed (exit 3).", tabId: "t-s" });
  });
  it("says a closed setup", () => {
    const row = toRow(agent({ tab_id: "t-s", outcome: { kind: "closed" } }), PROFILES);
    expect(row.setupNote).toEqual({ text: "Setup was closed before it finished.", tabId: "t-s" });
  });
  it("says nothing for a setup that passed or none", () => {
    expect(toRow(agent({ tab_id: "t-s", outcome: { kind: "passed" } }), PROFILES).setupNote).toBeUndefined();
    expect(toRow(agent(undefined), PROFILES).setupNote).toBeUndefined();
  });
  it("leaves the link out when the setup tab is not in the list", () => {
    const failed = agent({ tab_id: "t-s", outcome: { kind: "failed", code: 1 } });
    const rows = [toRow(failed, PROFILES)];
    expect(dropGoneSetupTabs(rows, [failed])[0]?.setupNote).toEqual({ text: "Setup failed (exit 1)." });
    expect(dropGoneSetupTabs(rows, [failed, info({ tab_id: "t-s" })])[0]?.setupNote?.tabId).toBe("t-s");
  });
});

describe("toRow: Administrator", () => {
  it("carries the session elevated flag to the row", () => {
    expect(toRow(info({ elevated: true }), PROFILES).elevated).toBe(true);
    expect(toRow(info({ elevated: false }), PROFILES)).not.toHaveProperty("elevated");
  });
});


describe("an agent's own skip-every-prompt setting", () => {
  it("labels a Manual session Bypass when its detection skips all prompts", () => {
    const row = toRow(info({ agent: "antigravity", mode: "manual" }), PROFILES, undefined, 0, [{ cli: "antigravity", installed: true, configPath: "settings.json", configState: "ok", skipsAll: { setting: "dangerouslySkipPermissions" } }]);
    expect(row.mode).toBe("bypass");
    expect(rowLabel(row)).toContain("Bypass");
  });
});


it("does not apply the Windows skip-every-prompt setting to a WSL session", () => {
  const row = toRow(info({ agent: "antigravity", mode: "manual", profile_id: "wsl-ubuntu" }), PROFILES, undefined, 0, [{ cli: "antigravity", installed: true, configPath: "settings.json", configState: "ok", skipsAll: { setting: "dangerouslySkipPermissions" } }]);
  expect(row.mode).toBe("manual");
});

describe("toRow: the tab's current harness and directory (#413)", () => {
  const launch = "C:\\Users\\Home Office\\StackADE";

  it("the owner's dogfood case: a shell tab launched in StackADE's folder runs Claude Code in claude-setup, and the row says both", () => {
    const row = toRow(info({ name: "Claude Code", harness: "claude", cwd: launch, project: launch, current_dir: "C:\\dev\\claude-setup" }), PROFILES);
    expect(row).toMatchObject({ agent: "claude", name: "Claude Code", project: "claude-setup", projectKey: launch });
    expect(rowLabel(row)).toContain("Claude Code, claude-setup");
  });

  it("the mark and colour follow the harness with no foreground read: a hook-named shell tab is a Claude row", () => {
    expect(toRow(info({ harness: "claude", foreground: null }), PROFILES).agent).toBe("claude");
    expect(toRow(info({ harness: "codex", foreground: null, profile_id: "wsl-ubuntu" }), PROFILES).agent).toBe("codex");
  });

  it("a tab launched as a harness is a shell row once the harness has gone and its shell stays", () => {
    const row = toRow(info({ agent: "claude", harness: undefined, name: "PowerShell 7", mode: "bypass", command: { kind: "prompt", last_exit: 0 } }), PROFILES);
    expect(row).toMatchObject({ agent: "powershell", name: "PowerShell 7", status: "idle", phrase: "" });
    expect(row).not.toHaveProperty("mode");
    expect(row).not.toHaveProperty("setupLink");
  });

  it("a shell tab's mark goes back to its shell when the harness exits", () => {
    expect(toRow(info({ harness: "claude" }), PROFILES).agent).toBe("claude");
    expect(toRow(info({}), PROFILES).agent).toBe("powershell");
  });

  it("the row shows the name the core gives, whoever chose it: a typed name stays through a harness coming and going", () => {
    for (const harness of [undefined, "claude", "grok"]) {
      const patch: Partial<SessionInfo> = harness === undefined ? {} : { harness };
      expect(toRow(info({ name: "my build box", ...patch }), PROFILES).name, String(harness)).toBe("my build box");
    }
  });

  it("a harness that took a launched tab's place is the row, and the launched one's mode is not", () => {
    const row = toRow(info({ agent: "claude", harness: "codex", mode: "plan" }), PROFILES);
    expect(row.agent).toBe("codex");
    expect(row).not.toHaveProperty("mode");
  });

  it("an ended tab keeps the mark of the harness that ran when it stopped", () => {
    expect(toRow(info({ harness: "codex", state: { kind: "ended" } }), PROFILES)).toMatchObject({ agent: "codex", status: "ended" });
  });

  describe("the directory", () => {
    it("the label is the current directory's last folder, and the repository stays the group's key", () => {
      const row = toRow(info({ cwd: "C:\\w\\app", project: "C:\\w\\app", current_dir: "C:\\w\\app\\src\\api" }), PROFILES);
      expect(row).toMatchObject({ project: "api", projectKey: "C:\\w\\app" });
    });
    it("a path is read as it was reported, never translated: a WSL tab's /mnt path stays a Linux one", () => {
      expect(toRow(info({ profile_id: "wsl-ubuntu", cwd: "C:\\dev", project: "C:\\dev", current_dir: "/mnt/c/dev/app/" }), PROFILES).project).toBe("app");
      expect(toRow(info({ profile_id: "wsl-ubuntu", current_dir: "/home/me/proj" }), PROFILES).project).toBe("proj");
    });
    it("the launch directory stands in while nothing has reported one", () => {
      expect(toRow(info({ cwd: "C:\\dev\\launch" }), PROFILES).project).toBe("launch");
      expect(toRow(info({ cwd: "C:\\dev\\launch", current_dir: "" }), PROFILES).project).toBe("launch");
    });
    it("a directory with a space, Unicode or a percent sign reads exactly", () => {
      expect(toRow(info({ current_dir: "C:\\dev\\100% café (new)" }), PROFILES).project).toBe("100% café (new)");
    });
  });

  describe("the SSH line", () => {
    const ssh = (extra: Partial<NonNullable<SessionInfo["ssh"]>> = {}) => ({ target: { user: "me", host: "box" }, ...extra });
    it("reads SSH : user@host → path while the remote shell has said where it is", () => {
      const row = toRow(info({ ssh: ssh({ directory: "/srv/app" }) }), PROFILES);
      expect(row).toMatchObject({ status: "working", phrase: "SSH : me@box → /srv/app", agent: "powershell" });
    });
    it("reads SSH : user@host alone when it has said nothing, and never guesses a path", () => {
      const row = toRow(info({ ssh: ssh() }), PROFILES);
      expect(row.phrase).toBe("SSH : me@box");
      expect(row.phrase).not.toContain("→");
    });
    it("names the host alone when the command line has no user, and says another machine when it names none", () => {
      expect(toRow(info({ ssh: { target: { host: "prod" } } }), PROFILES).phrase).toBe("SSH : prod");
      expect(toRow(info({ ssh: {} }), PROFILES).phrase).toBe("SSH : another machine");
    });
    it("holds while the foreground flickers: a remote prompt that clears it changes nothing", () => {
      const a = toRow(info({ ssh: ssh({ directory: "/srv" }), foreground: { program: "ssh", command_line: "ssh me@box", agent: null } }), PROFILES);
      const b = toRow(info({ ssh: ssh({ directory: "/srv" }), foreground: null, command: { kind: "prompt", last_exit: 0 } }), PROFILES);
      expect(b).toEqual(a);
    });
    it("clears when ssh exits: the row is the shell's again", () => {
      const row = toRow(info({ command: { kind: "prompt", last_exit: 0 } }), PROFILES);
      expect(row).toMatchObject({ agent: "powershell", status: "idle", phrase: "" });
    });
    it("shows the path exactly as reported, with no translation of a remote POSIX path or a space", () => {
      expect(toRow(info({ ssh: ssh({ directory: "/home/me/my project" }) }), PROFILES).phrase).toBe("SSH : me@box → /home/me/my project");
    });
    it("an ended or exited ssh tab says so, not the line", () => {
      expect(toRow(info({ ssh: ssh(), state: { kind: "ended" } }), PROFILES).phrase).toBe("Ended Last Time");
    });
  });
});
