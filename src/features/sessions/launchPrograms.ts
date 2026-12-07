import { isAgentId } from "../../components/AgentMark/agents";
import type { AgentCatalog } from "../../generated/AgentCatalog";
import type { CatalogAgent } from "../../generated/CatalogAgent";
import type { CreateSessionRequest } from "../../generated/CreateSessionRequest";
import type { FolderInfo } from "../../generated/FolderInfo";
import type { LayoutDoc } from "../../generated/LayoutDoc";
import type { Profile } from "../../generated/Profile";
import type { ProfilesDoc } from "../../generated/ProfilesDoc";
import type { ProjectInfo } from "../../generated/ProjectInfo";
import type { Task } from "../../generated/Task";
import type { TaskCreateRequest } from "../../generated/TaskCreateRequest";
import type { TaskPlanRequest } from "../../generated/TaskPlanRequest";
import { ApiError } from "../../lib/api/client";
import type { Project } from "../launcher/filter";
import type { PathCheck } from "../launcher/folderRows";
import { samePath } from "../tasks/taskOf";
import type { TaskConfirm } from "../launcher/Launcher";
import { LAUNCH_AGENTS, programById, sessionNameFor, type LaunchProgram, type LaunchShell, type LauncherChoice, type Mode, type ProgramId } from "../launcher/launchChoice";
import { catalogModes, offeredMode } from "../modes/sessionModes";
import { shellKind } from "./toRow";

/** The agents with a Rust adapter. Without a catalog these are all the live launcher lists, as before the core had one. */
const ADAPTER_AGENTS = ["claude", "codex", "antigravity"];
const PRESET_PREFIX = "preset:";

const askFirst = (name: string) => `What should ${name} do first? (optional)`;

/** A program for an agent the catalog lists. An adapter keeps the launcher's own names; any other agent is named by its manifest. */
function agentProgram(a: CatalogAgent): LaunchProgram {
  const own = ADAPTER_AGENTS.includes(a.id) ? LAUNCH_AGENTS.find((p) => p.id === a.id) : undefined;
  const base: LaunchProgram = own ?? { id: a.id, kind: isAgentId(a.mark) ? a.mark : "generic", label: a.name, cli: a.cli, group: "Agents", first: askFirst(a.name) };
  // A recognised harness is only started: no mode, no first prompt (the core sends none for it, and this holds even for a stale entry).
  if (a.harness === "recognised") return { ...base, modes: [], noFirst: true };
  // A CLI with no way to take a first prompt gets no box for one: the core refuses a prompt it can't pass.
  return { ...base, modes: catalogModes(a.modes), ...(a.prompt.style === "none" ? { noFirst: true } : {}) };
}

/**
 * The agents the live launcher can list: every agent the catalog knows (adapters first, then the shipped agents, then the person's
 * own) and the presets whose agent it knows. Which of them a shell offers is the core's answer for that shell (`offerFor`), not
 * this list: a WSL distro has its own PATH. With no catalog (it could not be read) it lists the three adapters as before and
 * claims nothing about any other agent.
 */
export function liveAgents(catalog: AgentCatalog | null): LaunchProgram[] {
  const agents = catalog === null ? ADAPTER_AGENTS.map((id) => LAUNCH_AGENTS.find((p) => p.id === id)!) : catalog.agents.map(agentProgram);
  const presets = (catalog?.presets ?? []).flatMap((preset): LaunchProgram[] => {
    const target = catalog?.agents.find((a) => a.id === preset.agent);
    if (target === undefined) return [];
    const starts = agentProgram(target);
    return [
      {
        ...starts,
        id: `${PRESET_PREFIX}${preset.id}`,
        kind: isAgentId(preset.mark) ? preset.mark : "generic",
        label: preset.name,
        cli: preset.name,
        first: askFirst(preset.name),
        preset: preset.id,
        agent: preset.agent,
        ...(preset.problem === null ? {} : { problem: preset.problem }),
      },
    ];
  });
  return [...agents, ...presets];
}

/** Why the chosen agent can't be started yet (a preset without its key, say), or undefined. Starting it shows this and sends nothing. */
export function startProblem(choice: LauncherChoice, programs: LaunchProgram[]): string | undefined {
  return choice.agent === null ? undefined : programById(choice.agent, programs)?.problem;
}

/** One launcher shell per profile the core knows, marked by its family. The profile id is the shell's id. */
export function liveShells(profiles: Profile[]): LaunchShell[] {
  return profiles.map((p): LaunchShell => ({ id: p.id, label: p.name, kind: shellKind(p) as LaunchShell["kind"], family: p.family }));
}

/** The launcher's folder for one of the core's recent projects. The path is the id: the core knows no other. */
export function toLauncherProject(p: ProjectInfo): Project {
  return { id: p.path, name: p.name, path: p.path, lastUsedMs: p.last_used_ms, ...(p.branch === null ? {} : { branch: p.branch }) };
}

export { samePath };

/** The launcher's folder for a folder the core checked. Its canonical path is the id, as for a recent project. */
function folderProject(folder: FolderInfo): Project {
  return { id: folder.path, name: folder.name, path: folder.path, lastUsedMs: 0, ...(folder.branch === null ? {} : { branch: folder.branch }) };
}

/**
 * Using a typed or browsed folder: the recent project at the same path (however it is spelt) is selected, so nothing is added twice;
 * otherwise `extra` is a project for the folder, to list beside the recent ones.
 */
export function chooseFolder(projects: Project[], folder: FolderInfo): { projectId: string; extra: Project | null } {
  const same = projects.find((p) => samePath(p.path, folder.path));
  return same ? { projectId: same.id, extra: null } : { projectId: folder.path, extra: folderProject(folder) };
}

/** What the folder field shows for the core's answer to a typed path: found, or missing (404); a 400 (not a full path) shows no row; any other failure is "failed", not a guess. */
export function checkState(path: string, result: { ok: FolderInfo } | { status: number }): PathCheck | null {
  if ("ok" in result) return { path, state: "found", folder: result.ok };
  if (result.status === 400) return null;
  return { path, state: result.status === 404 ? "missing" : "failed" };
}

/**
 * The Browse… flow: pick a folder, have the core check it, take it. Every way out except taking puts focus back in the field
 * (a cancel or a failure shows its message there), so a keyboard user keeps their place.
 */
export async function browseFolder(deps: {
  start: string | null;
  pick: (start: string | null) => Promise<string | null>;
  check: (path: string) => Promise<FolderInfo>;
  take: (folder: FolderInfo) => void;
  fail: (message: string) => void;
  focusField: () => void;
}): Promise<void> {
  const why = (e: unknown) => (e instanceof Error ? e.message : String(e));
  let picked: string | null;
  try {
    picked = await deps.pick(deps.start);
  } catch (e) {
    deps.fail(`Couldn't open the folder picker: ${why(e)}`);
    deps.focusField();
    return;
  }
  if (picked === null) {
    deps.focusField();
    return;
  }
  let folder: FolderInfo;
  try {
    folder = await deps.check(picked);
  } catch (e) {
    deps.fail(`Couldn't use ${picked}: ${why(e)}`);
    deps.focusField();
    return;
  }
  deps.take(folder);
}

/** Numbers the requests so only the newest one's answer is used: an older answer that arrives late is dropped. */
export function latestOnly() {
  let n = 0;
  return {
    next: () => ++n,
    isLatest: (k: number) => k === n,
  };
}

/**
 * The shell and agent last started in this folder. The shell falls back to the default profile when the remembered one is gone;
 * a preset is `preset:<id>`; no agent is Just the shell. Whether the shell still offers the agent is for `effectiveAgent`.
 * Undefined means nothing is remembered.
 */
export function preselect(doc: LayoutDoc | null, projectPath: string, shells: { id: string }[], defaultId: string): { shell: string; agent: ProgramId | null } | undefined {
  const remembered = doc?.launcher[projectPath];
  if (!remembered) return undefined;
  const shell = shells.some((x) => x.id === remembered.profile_id) ? remembered.profile_id : defaultId;
  const agent = remembered.preset !== undefined && remembered.preset !== null ? `${PRESET_PREFIX}${remembered.preset}` : (remembered.agent as ProgramId | null);
  return { shell, agent };
}

/** The mode last used in this folder, which the core stores only for the modes that ask first (never Full auto or Bypass). */
export function preselectMode(doc: LayoutDoc | null, projectPath: string): Mode | undefined {
  return doc?.launcher[projectPath]?.mode ?? undefined;
}

/** True when the shell is Command Prompt, which can't pass a first prompt safely. */
const isCmd = (shells: { id: string; family: string }[], id: string) => shells.find((x) => x.id === id)?.family === "cmd";

/**
 * The request for what the launcher shows. An agent runs inside the chosen shell and may take a first prompt, except in Command
 * Prompt; with no agent it is that shell alone. No folder means the core's default (the default folder).
 */
export function launchRequest(
  choice: LauncherChoice,
  prompt: string,
  programs: LaunchProgram[],
  profiles: ProfilesDoc,
  projects: Project[],
  size: { cols: number; rows: number },
  /** The folder of a task made for this launch; it takes the place of the chosen folder. */
  taskPath?: string,
  /** The launcher's Administrator chip. It is not part of `choice`: it is never remembered. */
  elevated = false,
  /** The session's name: sent only when it is not empty once cleaned and trimmed; empty leaves the core's default. */
  name?: string,
): CreateSessionRequest {
  const cwd = taskPath ?? projects.find((p) => p.id === choice.projectId)?.path;
  const named = sessionNameFor(name ?? "", "");
  const base: CreateSessionRequest = { cols: size.cols, rows: size.rows, elevated, ...(cwd === undefined ? {} : { cwd }), ...(named === "" ? {} : { name: named }) };
  if (choice.agent === null) return { ...base, profile_id: choice.shell };
  const program = programById(choice.agent, programs);
  const id = program?.id ?? choice.agent;
  // A preset starts its agent (Claude Code) with the preset named; the core reads whatever the preset needs, such as a key, itself.
  const withAgent = { ...base, agent: program?.agent ?? id, profile_id: choice.shell, ...(program?.preset === undefined ? {} : { preset: program.preset }) };
  // Only what the agent maps is sent: the core refuses a mode its manifest has no flag for, and a prompt to a CLI that takes none.
  // An agent running as administrator always starts in Manual (the core forces it too).
  const mode = offeredMode(program?.modes, elevated ? "manual" : choice.mode);
  const withMode = mode === undefined ? withAgent : { ...withAgent, mode };
  return prompt.trim() !== "" && program?.noFirst !== true && !isCmd(profiles.profiles, choice.shell) ? { ...withMode, prompt } : withMode;
}

/**
 * True when Start must first show the worktree commands: the worktree chip is on and the chosen folder is in git (it has a
 * branch). Any program can start in a worktree, a plain shell too. The chip is not offered outside git, so a stale flag never counts.
 */
export function wantsTask(choice: LauncherChoice, projects: Project[]): boolean {
  const inGit = projects.find((p) => p.id === choice.projectId)?.branch !== undefined;
  return choice.worktree && inGit;
}

/** The text the task is named from until the user types a name: the first prompt, or nothing where none is sent (no agent, an agent that takes none, Command Prompt). */
export function nameSource(choice: LauncherChoice, prompt: string, programs: LaunchProgram[], shells: { id: string; family: string }[] = []): string {
  if (choice.agent === null || isCmd(shells, choice.shell)) return "";
  return programById(choice.agent, programs)?.noFirst ? "" : prompt;
}

/** What the core is asked to plan: the chosen folder and the name as typed (the core slugs it). */
export function taskRequest(choice: LauncherChoice, projects: Project[], name: string): TaskPlanRequest {
  return { cwd: projects.find((p) => p.id === choice.projectId)?.path ?? "", name };
}

/** The create request: the plan request plus the commands the confirm view shows. Null until it shows some. */
export function createRequest(plan: TaskPlanRequest, confirm: TaskConfirm | null): TaskCreateRequest | null {
  return confirm?.state === "ready" ? { ...plan, commands: confirm.commands } : null;
}

/** A create the core refused (409: the commands changed, or it can't be made now): show why and plan again, so the next try shows what would run. */
export function replansAfter(e: unknown): boolean {
  return e instanceof ApiError && e.status === 409;
}

/** Creates the task, and only when that has answered starts the session in its folder. A failed create never launches. */
export async function createThenLaunch<T>(create: () => Promise<Task>, launch: (task: Task) => Promise<T>): Promise<T> {
  return launch(await create());
}

/**
 * The task made for the request being confirmed. If the session then fails to start, trying again must not make a second
 * worktree; but leaving the confirm view with Back forgets it, because the next plan may show other commands (another free name).
 */
export function rememberTasks() {
  let made: { key: string; task: Task } | null = null;
  return {
    async get(req: TaskCreateRequest, create: () => Promise<Task>): Promise<Task> {
      const key = JSON.stringify(req);
      if (made?.key === key) return made.task;
      const task = await create();
      made = { key, task };
      return task;
    },
    forget() {
      made = null;
    },
  };
}

/** The one status line of the confirm view while it works: the worktree first, then the program in it. */
export function progressText(phase: "creating" | "starting", program: string): string {
  return phase === "creating" ? "Creating the worktree…" : `Starting ${program}…`;
}

/**
 * What takes focus when the launcher opens: the prompt, where Enter starts. Just the shell has no prompt, so the Start button (a chip
 * would open its list). The launcher opens before its lists load, with neither a prompt nor an enabled Start; then the sheet itself
 * holds the focus, so Esc and Tab reach the launcher and not the window behind, until one of the two is there.
 */
export function initialFocus(root: { querySelector(selector: string): HTMLElement | null }): HTMLElement | null {
  const start = root.querySelector(".launcher__start") as (HTMLElement & { disabled?: boolean }) | null;
  return root.querySelector(".launcher__prompt") ?? (start && start.disabled !== true ? start : null) ?? root.querySelector(".launcher__sheet");
}

/**
 * What the focus depends on: how many shell and agent picks the person made here, whether there is a prompt, and whether Start is
 * enabled. Picks, not the agent shown: a shell's answer can change the agent while the person types, and nobody picked that.
 */
export type FocusState = { picks: number; prompt: boolean; ready: boolean };

/**
 * Whether a change of the choice is a pick that moves focus on: a shell, an agent or a mode, unless it was a letter typed in an open list
 * (`pick: false`), where moving focus would close the list under the typist.
 */
export function countsAsPick(patch: { shell?: unknown; agent?: unknown; mode?: unknown; [other: string]: unknown }, how: { pick?: boolean } | undefined): boolean {
  return (patch.shell !== undefined || patch.agent !== undefined || patch.mode !== undefined) && how?.pick !== false;
}

/** The focus state for the agent shown in a shell: Command Prompt has no prompt line, nor has an agent that takes no first prompt. */
export function focusStateOf(o: { picks: number; program: LaunchProgram | undefined; shellFamily: string | undefined; loaded: boolean }): FocusState {
  return { picks: o.picks, prompt: o.program !== undefined && o.program.noFirst !== true && o.shellFamily !== "cmd", ready: o.loaded };
}

/**
 * Where focus goes after the choice changed, so Enter starts. After a pick the focus is on the program chip, where Enter reopens
 * the list. A program without a prompt takes focus to Start once it is enabled; one with a prompt, to the prompt. Esc, with no
 * pick, is not a change here: it returns focus to the chip (#317).
 */
export function refocus(prev: FocusState | null, next: FocusState): "prompt" | "start" | null {
  if (prev === null || (prev.picks === next.picks && prev.ready === next.ready)) return null;
  if (next.prompt) return prev.picks === next.picks ? null : "prompt";
  return next.ready ? "start" : null;
}

/** The agent chip, which says why the agent it showed went. */
const AGENT_CHIP = '.launcher__chip[aria-label^="Agent:"]';

/**
 * Where focus goes when the control that had it went away with no pick: a shell's answer took the prompt being typed in. The prompt
 * if there still is one, else the agent chip; never Start, where the next Enter would start a bare shell.
 */
export function lostFocus(root: { querySelector(selector: string): HTMLElement | null }): HTMLElement | null {
  return root.querySelector(".launcher__prompt") ?? root.querySelector(AGENT_CHIP);
}

/** What the launcher says when starting failed. The core's own text (a 4xx explaining a refusal) is shown as it is. */
export function startFailure(e: unknown): string {
  return e instanceof ApiError ? e.message : `Couldn't start the terminal: ${String(e)}`;
}
