import type { SessionInfo } from "../../generated/SessionInfo";
import type { SshInfo } from "../../generated/SshInfo";
import { isRecognised } from "../sessions/recognised";
import { namesDir } from "./dirs";

/**
 * The tab's current directory exactly as the core last reported it (a WSL or Git Bash shell writes a POSIX path), and the
 * launch directory while nothing has reported one, or for a core from before the field. The side pane reads this and never
 * keeps a directory of its own: it only asks the core again when this changes (`placeKeyOf`).
 */
export function currentDirOf(info: SessionInfo): string {
  return info.current_dir === undefined || info.current_dir === "" ? info.cwd : info.current_dir;
}

/**
 * Whether the tab is still in its launch directory, compared as a shell may spell it (Git Bash reports `/c/…` for the launch
 * directory itself). For deciding only: what is handed on is `cwd` or `project`, never the reported text (ADR 0008).
 */
export function inLaunchDir(info: SessionInfo): boolean {
  return namesDir(currentDirOf(info), info.cwd);
}

/**
 * The directory the repo scripts are read from, and none with no tab: the project the core found for the tab's current
 * directory (`current_project`). Never the reported directory itself: the scripts route reads what it is given, and a report
 * can name a network path, which must never be opened (ADR 0008). The core names no project for one. While it names none,
 * a tab still in its launch directory with no `ssh` reads that one, which the person chose; one that has moved, or is on
 * another machine, reads nothing.
 */
export function scriptsDirOf(info: SessionInfo | undefined): string | undefined {
  if (info === undefined) return undefined;
  if (info.current_project !== undefined) return info.current_project;
  return inLaunchDir(info) && info.ssh === undefined ? info.cwd : undefined;
}

/**
 * Where a tab's file dialogs, Instructions page and references start: its launch directory (a string) while it hasn't
 * moved, and then the project the core found for its current directory (`scriptsDirOf`, so never the reported directory).
 * Null: it moved and the core names no project, so Marshell picks none. Undefined: there is no tab.
 */
export type StartDir = string | { project: string } | null | undefined;

export function startDirOf(info: SessionInfo | undefined): StartDir {
  if (info === undefined) return undefined;
  if (inLaunchDir(info)) return info.cwd;
  const project = scriptsDirOf(info);
  return project === undefined ? null : { project };
}

/** The folder a file dialog is asked to start in; null leaves the choice to the system. */
export function pickerStartOf(start: StartDir): string | null {
  return typeof start === "string" ? start : (start?.project ?? null);
}

/** The machine an `ssh` tab is on, as the core's sentences say it: `user@host`, the host alone, or "another machine". */
export function sshNameOf(ssh: SshInfo): string {
  const target = ssh.target;
  if (target === undefined) return "another machine";
  return target.user === undefined ? target.host : `${target.user}@${target.host}`;
}

/**
 * What tells the side pane to read the tab's place again: the current directory, and the machine while `ssh` runs. The remote
 * shell's directory is left out, since it is never opened here. Null with no tab. The core pushes both inside each
 * `sessions` frame, so a change of this key is the core's current-directory event as the window sees it.
 */
export function placeKeyOf(info: SessionInfo | undefined): string | null {
  if (info === undefined) return null;
  return info.ssh === undefined ? `dir:${currentDirOf(info)}` : `ssh:${sshNameOf(info.ssh)}`;
}

/** Records `key` as the tab's place in `seen` and says whether the tab was seen before in another one: what a cache keyed by the tab must forget. */
export function placeMoved(seen: Map<string, string | null>, tab: string, key: string | null): boolean {
  const had = seen.has(tab);
  const before = seen.get(tab);
  seen.set(tab, key);
  return had && before !== key;
}

/** Whether the tab has a recognised harness in front now: the core copies to it and types nothing (paste, review, comments, GitHub's ask). */
export function copiesOnlyOf(info: SessionInfo | undefined): boolean {
  return info !== undefined && info.state.kind === "running" && info.harness != null && isRecognised(info.harness);
}

/**
 * The harness a tab runs now that takes typed text, or null. It reads `SessionInfo.harness`, which is what the core's review,
 * comments, GitHub and paste routes judge, and never `agent`, which only says what the tab was launched as. A tab that is
 * back at its shell, one whose process is over, and one running a recognised harness (the core answers those with a copy and
 * types nothing) have none.
 */
export function typedAgentOf(info: SessionInfo | undefined): string | null {
  if (info === undefined || info.state.kind !== "running") return null;
  const harness = info.harness ?? null;
  return harness === null || isRecognised(harness) ? null : harness;
}
