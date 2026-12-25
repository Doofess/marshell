import type { SessionInfo } from "../../generated/SessionInfo";
import type { Task } from "../../generated/Task";
import { holdsDir } from "../pane/dirs";
import { currentDirOf } from "../pane/place";

export { samePath } from "../pane/dirs";

/**
 * The task whose worktree the session is in now, if any: the tab's current directory is the task's folder or a folder inside
 * it, as the core last reported it; the deeper task wins. A tab on another machine over SSH is in no task, and one the core has reported no directory
 * for is where it started.
 */
export function taskOf(info: SessionInfo, tasks: Task[]): Task | undefined {
  if (info.ssh !== undefined) return undefined;
  const dir = currentDirOf(info);
  const holding = tasks.filter((t) => holdsDir(t.path, dir));
  // Where one task's folder is inside another's, the deeper one: it is inside every folder that holds `dir`.
  return holding.find((t) => holding.every((o) => holdsDir(o.path, t.path)));
}
