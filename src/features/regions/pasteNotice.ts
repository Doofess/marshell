import type { SkippedPath } from "../../generated/SkippedPath";
import { lastSegment } from "../sessions/toRow";

/**
 * What a paste of `paths` into the terminal `name` says. Only the paths the core typed are counted; it left out the `skipped` ones
 * (a WSL tab can't open a file on a network share or in another distro), and each says why, in the core's words.
 */
export function pasteNotice(paths: string[], skipped: SkippedPath[], name: string): string {
  const left = new Set(skipped.map((s) => s.path));
  const typed = paths.filter((p) => !left.has(p));
  const said = typed.length === 0 ? `Nothing was pasted into ${name}.` : typed.length === 1 ? `Pasted ${lastSegment(typed[0] ?? "")} into ${name}.` : `Pasted ${typed.length} paths into ${name}.`;
  return [said, ...skipped.map((s) => `${lastSegment(s.path)} wasn't pasted. ${s.reason}`)].join(" ");
}
