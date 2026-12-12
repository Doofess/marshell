import type { SessionInfo } from "../../generated/SessionInfo";
import type { SshInfo } from "../../generated/SshInfo";
import { isRecognised } from "../sessions/recognised";

/**
 * The tab's current directory exactly as the core last reported it (a WSL or Git Bash shell writes a POSIX path), and the
 * launch directory while nothing has reported one, or for a core from before the field. The side pane reads this and never
 * keeps a directory of its own: it only asks the core again when this changes (`placeKeyOf`).
 */
export function currentDirOf(info: SessionInfo): string {
  return info.current_dir === undefined || info.current_dir === "" ? info.cwd : info.current_dir;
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
