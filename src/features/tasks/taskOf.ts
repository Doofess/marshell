import type { SessionInfo } from "../../generated/SessionInfo";
import type { Task } from "../../generated/Task";
import { currentDirOf } from "../pane/place";

/** A Windows path starts with a drive letter or a UNC share; only those compare without regard to case. */
const isWindowsPath = (p: string) => /^[A-Za-z]:/.test(p) || p.startsWith("\\\\");

/**
 * The text two paths are compared by, like the core's `projects::same_path`: separators are all "/", a trailing separator is
 * dropped (a root such as `C:/` or `/` keeps one), and a Windows path ignores ASCII case. The core also resolves short names
 * on disk, which the page cannot do; the cwd of a task's session is the task's own path, so the text matches.
 */
function key(path: string): string {
  const slashed = path.replace(/\\/g, "/");
  let trimmed = slashed.replace(/\/+$/, "");
  if (trimmed === "" || /^[A-Za-z]:$/.test(trimmed)) trimmed = slashed.slice(0, trimmed.length + 1);
  return isWindowsPath(path) ? trimmed.replace(/[A-Z]/g, (c) => c.toLowerCase()) : trimmed;
}

export function samePath(a: string, b: string): boolean {
  return key(a) === key(b);
}

/** A Git Bash (`/c/dev`) or WSL (`/mnt/c/dev`) shell's path as the Windows path it names, or null for another POSIX path. */
function windowsFormOf(path: string): string | null {
  const m = /^\/(?:mnt\/)?([A-Za-z])(?:\/(.*))?$/.exec(path);
  return m === null ? null : `${m[1]!.toUpperCase()}:/${m[2] ?? ""}`;
}

/**
 * The task whose worktree the session is in now, if any: the tab's current directory is the task's folder (not a folder inside
 * it), as the core last reported it. A tab on another machine over SSH is in no task, and one the core has reported no directory
 * for is where it started.
 */
export function taskOf(info: SessionInfo, tasks: Task[]): Task | undefined {
  if (info.ssh !== undefined) return undefined;
  const dir = currentDirOf(info);
  const windows = windowsFormOf(dir);
  return tasks.find((t) => samePath(dir, t.path) || (windows !== null && isWindowsPath(t.path) && samePath(windows, t.path)));
}
