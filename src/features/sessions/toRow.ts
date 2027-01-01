import { isAgentId } from "../../components/AgentMark/agents";
import type { SessionKind } from "../../components/AgentMark/kinds";
import type { ToolId } from "../../components/AgentMark/tools";
import type { HookAgent } from "../../lib/api/agents";
import type { HookInstall } from "../../generated/HookInstall";
import type { LiveState } from "../../generated/LiveState";
import type { LiveStatus } from "../../generated/LiveStatus";
import type { Profile } from "../../generated/Profile";
import type { SessionInfo } from "../../generated/SessionInfo";
import type { SshInfo } from "../../generated/SshInfo";
import type { GlyphKind } from "../../components/StatusGlyph/glyphs";
import { effectiveMode } from "../modes/sessionModes";
import type { Detection } from "../onboarding/types";
import { currentDirOf, sshNameOf } from "../pane/place";
import type { RowModel } from "../sidebar/types";
import { isRecognised } from "./recognised";

/** A POSIX profile's shell, from the program it starts: Zsh, Git's own Bash (a copy of the Git Bash profile has another id), else Bash. */
function posixKind({ id, command }: Profile): ToolId {
  const folders = (command[0] ?? "").toLowerCase().split(/[\\/]+/);
  const program = (folders.pop() ?? "").replace(/\.exe$/, "");
  if (program === "zsh") return "zsh";
  return id === "git-bash" || ((program === "bash" || program === "sh") && folders.includes("git")) ? "gitbash" : "bash";
}

/** The mark for a shell tab, from its profile's family. A profile that no longer exists gets the unnamed shell mark. */
export function shellKind(profile: Profile | undefined): ToolId {
  switch (profile?.family) {
    case "power_shell":
      return "powershell";
    case "cmd":
      return "cmd";
    case "posix":
      return posixKind(profile);
    case "wsl":
      return "wsl";
    default:
      return "shell";
  }
}

/** The last folder of a path, with either kind of separator and any trailing ones. */
export function lastSegment(path: string): string {
  return path.split(/[\\/]+/).filter(Boolean).pop() ?? path;
}

/**
 * The second line of a tab whose shell runs `ssh`: `SSH : user@host → path`, or `SSH : user@host` while the remote shell has
 * said nothing about where it is (a remote path is never guessed). The path is shown exactly as it said it.
 */
export function sshLine(ssh: SshInfo): string {
  const machine = `SSH : ${sshNameOf(ssh)}`;
  return ssh.directory === undefined || ssh.directory === "" ? machine : `${machine} → ${ssh.directory}`;
}

/** The row phrase of a tab with no process: it was open when the app last closed. The Resume strip tells it from an Exited tab by this. */
export const ENDED_PHRASE = "Ended Last Time";

/** The row phrase of a hook agent whose hooks have not reported yet. */
const HOOKS_PHRASE = "Status Arrives with Hooks";

/** The tooltip note of an agent row that has no live status but the output-activity fallback, and the tail of its row phrase. */
export const LIMITED_NOTE = "Status Limited";

/**
 * The glyph for a live state. A finished turn reads done-seen, the thin check; `toRow` turns it into done-unseen, the vivid
 * check, when the core's turns say the terminal is unread.
 */
const GLYPH: Record<LiveState, GlyphKind> = {
  idle: "idle",
  working: "working",
  needs_permission: "needs-permission",
  needs_question: "needs-question",
  done: "done-seen",
  error: "error",
  ended: "ended",
};

/** The core's words for a sign-in (`registry/program_status.rs`). */
const SIGN_IN_PHRASE = "Needs Sign-In";

/** A sign-in is no question: it stays locked until the person signs in, so it takes the padlock. */
const SIGN_IN_WAIT = { status: "needs-permission", signIn: true } as const;

/**
 * What the kind a harness reports for its wait (`Attention.asked_for`) makes of the row. A permission takes the padlock; a
 * question, a wait the harness doesn't name and a program's call, which has no kind, stay the "?".
 */
function waitKind(asked_for: NonNullable<SessionInfo["attention"]>["asked_for"]): Pick<RowModel, "status" | "signIn"> {
  if (asked_for === "sign_in") return SIGN_IN_WAIT;
  return { status: asked_for === "permission" ? "needs-permission" : "needs-question" };
}

/** The row fields a live status gives. What the status line has not reported is left out, not zero. `now` is passed in so a row is a pure function of its input. */
function liveRow(live: LiveStatus, stuck: SessionInfo["stuck"], now: number): Pick<RowModel, "status" | "signIn" | "phrase" | "detail" | "waitingMs" | "ageMs" | "model" | "effort" | "contextPct" | "subagents" | "recap"> {
  const since = Math.max(0, now - live.since_ms);
  const reason = live.state === "working" && stuck !== null ? stuck.reason === "repeat" ? "Same Command 9× in 4 Min" : "No Progress for 10 Min" : null;
  return {
    status: reason !== null ? "stuck" : GLYPH[live.state],
    // A report's sign-in reaches a row with live status as a question, and its words are all the core says of its kind there.
    ...(live.state === "needs_question" && live.phrase === SIGN_IN_PHRASE ? SIGN_IN_WAIT : {}),
    phrase: reason ?? (live.state === "done" && live.recap !== null ? `${live.phrase} · ${live.recap.text}` : live.phrase),
    // What the phrase leaves out (a command's first line, or a file): the row doesn't draw it, a wait's one-liner in Departures does.
    ...(live.detail === undefined ? {} : { detail: live.detail }),
    ...(live.state === "needs_permission" || live.state === "needs_question" ? { waitingMs: since } : {}),
    ...(live.state === "done" ? { ageMs: since } : {}),
    ...(live.model === null ? {} : { model: live.model }),
    ...(live.effort === null ? {} : { effort: live.effort }),
    ...(live.context_pct === null ? {} : { contextPct: live.context_pct }),
    ...(live.subagents === 0 ? {} : { subagents: live.subagents }),
    ...(live.recap === null ? {} : { recap: { text: live.recap.text, ageMs: Math.max(0, now - live.recap.at_ms) } }),
  };
}

/**
 * The core's `attention` when it is the wait the row shows, which then gives the row its time: a bell, a command's end or a
 * harness's own report on a tab with no live status, or a limited one over it. Null on a row that shows none: one with no
 * process, paused, or a recognised harness's.
 */
function shownAttention(info: SessionInfo): SessionInfo["attention"] {
  if (info.state.kind !== "running" || info.paused || isRecognised(info.harness ?? null)) return null;
  return info.attention !== null && (info.live === null || info.attention.limited === true) ? info.attention : null;
}

/**
 * How often the rows' ages need recounting: every second while a session waits for you or an age shown is under a minute
 * (it shows seconds), every half minute when the ages shown are in minutes, and never when no row shows one.
 */
export function ageTick(infos: SessionInfo[], now: number): number | undefined {
  let tick: number | undefined;
  for (const info of infos) {
    if (shownAttention(info) !== null) return 1000;
    const { live } = info;
    if (live === null) continue;
    if (live.state === "needs_permission" || live.state === "needs_question") return 1000;
    const ages = [...(live.state === "done" ? [live.since_ms] : []), ...(live.recap === null ? [] : [live.recap.at_ms])];
    for (const at of ages) {
      if (now - at < 60_000) return 1000;
      tick = 30_000;
    }
  }
  return tick;
}

/**
 * The plan ring: the highest 5-hour use any Claude session reports for a window that has not reset, or nothing when none does.
 * A claude run inside a shell tab feeds that shell's row, not the ring. `until` is when the shown use's window resets.
 */
export function planRing(infos: SessionInfo[], now = Date.now()): { pct: number; until?: number } | undefined {
  let best: { pct: number; until?: number } | undefined;
  for (const i of infos) {
    if (i.agent !== "claude" || !i.live) continue;
    const p = i.live.five_hour_pct;
    if (p === null || !Number.isFinite(p)) continue;
    // A use from a window that has since reset says nothing about the new one: within a window, use only rises.
    const until = i.live.five_hour_resets_at === null ? undefined : i.live.five_hour_resets_at * 1000;
    if (until !== undefined && until <= now) continue;
    if (best === undefined || p > best.pct) best = until === undefined ? { pct: p } : { pct: p, until };
  }
  return best;
}

const isHookAgent = (agent: string): agent is HookAgent => agent === "claude" || agent === "codex" || agent === "antigravity";

/** The agents with a Rust adapter. Any other agent (an own agent) is a manifest: StackADE writes no hooks for it, so there are none to wait for. A recognised harness is no manifest row: it has no status at all. */
const isManifestAgent = (agent: string): boolean => !isHookAgent(agent);

/** The pty fallback of an agent without live status: Working or Idle from its output, noted as limited. Undefined without activity. */
function fallbackRow(info: SessionInfo, base: Omit<RowModel, "status" | "phrase">): RowModel | undefined {
  const note = info.status_note === null ? LIMITED_NOTE : `${LIMITED_NOTE} · ${info.status_note}`;
  const statusNote = info.status_note === null ? {} : { statusNote: info.status_note };
  if (info.activity === "working") return { ...base, status: "working", phrase: `Working · ${LIMITED_NOTE}`, note, ...statusNote };
  if (info.activity === "idle") return { ...base, status: "idle", phrase: `Idle · ${LIMITED_NOTE}`, note, ...statusNote };
  return undefined;
}

/**
 * The sidebar row for one open session the core lists. An agent with live status shows it. One without shows the pty
 * fallback (Working or Idle, noted as limited) or, with no activity either, a limited row that says why. A shell row's
 * status comes from its prompt marks: "working" while a command runs, and "idle" at the prompt (or before any mark),
 * naming a failed last command. `now` is the clock the ages count from.
 */
export function toRow(info: SessionInfo, profiles: Profile[], setup?: Partial<Record<HookAgent, HookInstall>>, now: number = Date.now(), detections: Detection[] = []): RowModel {
  const row = rowOf(info, profiles, setup, now);
  // Unread is the core's word, from the turns field, and holds whatever the glyph says now; only a Done changes its check by it.
  if (info.turns?.finished !== undefined) row.finished = info.turns.finished;
  if (info.turns?.oldest_unread_ms != null) {
    row.unread = true;
    if (row.status === "done-seen") row.status = "done-unseen";
  }
  if (row.mode !== undefined && info.agent !== null && profiles.find((p) => p.id === info.profile_id)?.family !== "wsl") row.mode = effectiveMode(row.mode, detections.some((d) => d.cli === info.agent && d.skipsAll !== undefined));
  const outcome = info.setup?.outcome;
  if (info.setup === undefined || outcome === undefined || outcome.kind === "passed") return row;
  const text = outcome.kind === "failed" ? `Setup failed (exit ${outcome.code}).` : "Setup was closed before it finished.";
  return { ...row, setupNote: { text, tabId: info.setup.tab_id } };
}

/** Leaves the link out of a setup note whose tab is not in the session list any more. */
export function dropGoneSetupTabs(rows: RowModel[], infos: SessionInfo[]): RowModel[] {
  return rows.map((r) => {
    const tabId = r.setupNote?.tabId;
    if (r.setupNote === undefined || tabId === undefined || infos.some((i) => i.tab_id === tabId)) return r;
    return { ...r, setupNote: { text: r.setupNote.text } };
  });
}

function rowOf(info: SessionInfo, profiles: Profile[], setup: Partial<Record<HookAgent, HookInstall>> | undefined, now: number): RowModel {
  const profile = profiles.find((p) => p.id === info.profile_id);
  // What runs in the tab now, as the core says (`SessionInfo.harness`), and never what the tab was launched as (`agent`):
  // a launched tab whose harness has gone is a shell row, and a shell tab that started a harness is that harness's row.
  const harness = info.harness ?? null;
  // The harness the tab was launched as is the one running: its own row, with its hooks, preset and mode.
  const launched = harness !== null && harness === info.agent;
  // The foreground only names what a shell runs: one with no harness in front, that is running and not paused.
  const fg = harness === null && info.state.kind === "running" && !info.paused ? info.foreground : null;
  // A recognised harness, launched as one or typed into a shell: StackADE shows its mark and name, and no status.
  const recognised = isRecognised(harness);
  // A shell tab wears its profile's shell, whatever runs in it: only a harness changes the mark.
  const agent: SessionKind =
    harness === null
      ? shellKind(profile)
      : isAgentId(harness)
        ? // A preset has its own mark ("deepseek" runs Claude Code); `harness` stays what the hooks and the status are keyed by.
          launched && info.preset != null && isAgentId(info.preset)
          ? info.preset
          : harness
        : "generic"; // Aider, Crush and an own agent have no mark of their own; `nameAgents` gives the row their name.
  const base = {
    id: info.tab_id,
    name: info.name,
    // The tab's label is where it is now, exactly as it was reported (`currentDirOf`); the repository stays the group's key.
    project: lastSegment(currentDirOf(info)),
    projectKey: info.project,
    ...(info.subfolder === "" ? {} : { subfolder: info.subfolder }),
    agent,
    // A manifest agent with the generic mark: until the catalog names it (nameAgents), its program's name is the best there is.
    ...(agent === "generic" && info.agent !== null && info.foreground !== null ? { agentName: info.foreground.program } : {}),
    // The mode is the launched harness's: no chip on a shell row, nor on one a different harness took over.
    ...(info.mode === null || !launched ? {} : { mode: info.mode }),
    ...(info.muted ? { muted: true } : {}),
    ...(info.elevated ? { elevated: true } : {}),
    ...(info.ports !== undefined && info.ports.length > 0 ? { ports: info.ports } : {}),
    ...(info.references ? { references: info.references } : {}),
  };
  if (info.state.kind === "ended") return { ...base, status: "ended", phrase: ENDED_PHRASE };
  if (info.state.kind === "exited") return { ...base, status: "ended", phrase: `Exited with Code ${info.state.code}` };
  if (info.paused) return { ...base, status: "paused", phrase: "" };
  // A recognised harness shows no status at all (docs/PLAN.md: no guessed status values; it gets a mark, colour, name and a stopped
  // notice and nothing more), so a bell or a prompt guessed from its output changes nothing on its row either.
  if (recognised) return { ...base, status: "none", phrase: "" };
  // A limited Needs you shows over live status too: on a live row only the core's "the agent shows its own prompt" sets
  // one (Antigravity's status line), and its hooks keep the row live meanwhile. A bell stays behind live status.
  const attention = shownAttention(info);
  if (attention !== null) {
    const message = attention.message ?? "Wants Your Attention";
    const waitingMs = Math.max(0, now - attention.since_ms);
    // `limited` says the agent's own prompt raised this. The row's status is limited only where it has no live one.
    if (attention.limited === true && info.live === null) return { ...base, status: "needs-question", phrase: `${message} · ${LIMITED_NOTE}`, note: LIMITED_NOTE, waitingMs };
    return { ...base, ...waitKind(attention.asked_for), phrase: message, waitingMs, ...(attention.ended ? { commandEnded: true } : {}) };
  }
  if (launched && harness !== null) {
    if (info.live !== null) return { ...base, ...liveRow(info.live, info.stuck, now) };
    // A hook agent (Claude Code, Codex, Antigravity) without StackADE's hooks: say so and offer the setup, ahead of the output fallback. An unknown state (not fetched yet) says and offers nothing.
    // Installed hooks offer nothing, even for a Codex that has not trusted them yet: the row keeps the limited fallback and never claims they work.
    // The setup state is the Windows files'; it says nothing about a WSL tab's distro, so a WSL tab never offers the Windows setup.
    const hooks = isHookAgent(harness) && profile?.family !== "wsl" ? setup?.[harness] : undefined;
    if (hooks !== undefined && hooks !== "installed") return { ...base, status: "limited", phrase: `${LIMITED_NOTE} · Set Up`, setupLink: true };
    const fallback = fallbackRow(info, base);
    if (fallback !== undefined) return fallback;
    // A manifest agent has no hooks coming, so it never says it waits for them.
    return { ...base, status: "limited", phrase: info.status_note ?? (isManifestAgent(harness) ? LIMITED_NOTE : HOOKS_PHRASE) };
  }
  if (harness !== null) {
    // A harness in front of a shell, or one that took the launched one's place (the foreground watcher saw it, or its hooks named it).
    if (isManifestAgent(harness)) return fallbackRow(info, base) ?? { ...base, status: "limited", phrase: LIMITED_NOTE };
    // A hook agent typed into a shell (on Windows, or one a WSL tab's hooks named) reports like a launched one.
    if (isHookAgent(harness) && info.live !== null) return { ...base, ...liveRow(info.live, info.stuck, now) };
    return { ...base, status: "limited", phrase: info.status_note ?? HOOKS_PHRASE };
  }
  // The tab's shell runs an `ssh`: the row says which machine and where, from the core's own fields. It reads nothing from the
  // foreground or the prompt, which a remote shell's own prompts clear between commands.
  if (info.ssh !== undefined) return { ...base, status: "working", phrase: sshLine(info.ssh) };
  if (fg !== null) {
    // The program's name only: a command line can carry a secret, and the row stays general (#460). The side pane shows the detail.
    return { ...base, status: "working", phrase: `Running ${fg.program}` };
  }
  const command = info.command;
  if (command.kind === "running") return { ...base, status: "working", phrase: "Running a Command" };
  if (command.kind === "prompt" && command.last_exit !== null && command.last_exit !== 0) {
    return { ...base, status: "idle", phrase: `Last Command Failed (Exit ${command.last_exit})` };
  }
  return { ...base, status: "idle", phrase: "" };
}

/**
 * Gives each generic-marked agent row (Crush, Aider, an agent of the person's own) its catalog name, so the mark and the row say
 * "Crush" and not "Own agent". Without a catalog entry the row keeps the foreground program's name, and without that, no name.
 */
export function nameAgents(rows: RowModel[], infos: SessionInfo[], agents: { id: string; name: string }[] | undefined): RowModel[] {
  if (agents === undefined) return rows;
  return rows.map((r) => {
    if (r.agent !== "generic") return r;
    const found = infos.find((i) => i.tab_id === r.id);
    // The harness running in the tab now, whether the tab was launched as it or the shell started it.
    const id = found?.harness;
    const name = agents.find((a) => a.id === id)?.name;
    return name === undefined ? r : { ...r, agentName: name };
  });
}
