import type { SessionInfo } from "../../generated/SessionInfo";
import type { Task } from "../../generated/Task";
import { namesDir } from "../pane/dirs";
import { currentDirOf } from "../pane/place";

export { samePath } from "../pane/dirs";

/**
 * The task whose worktree the session is in now, if any: the tab's current directory is the task's folder (not a folder inside
 * it), as the core last reported it. A tab on another machine over SSH is in no task, and one the core has reported no directory
 * for is where it started.
 */
export function taskOf(info: SessionInfo, tasks: Task[]): Task | undefined {
  if (info.ssh !== undefined) return undefined;
  const dir = currentDirOf(info);
  return tasks.find((t) => namesDir(dir, t.path));
}
