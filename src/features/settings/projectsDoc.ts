import type { Alias } from "../../generated/Alias";
import type { AliasInfo } from "../../generated/AliasInfo";
import type { ProjectInfo } from "../../generated/ProjectInfo";
import type { StartDir } from "../pane/place";

/** One alias row as edited. `exists` is what the core found when it was read; editing the path forgets it. */
export type Row = { name: string; path: string; exists?: boolean };

const MAX_ALIASES = 100;
const MAX_NAME_CHARS = 40;

export const rowsOf = (aliases: AliasInfo[]): Row[] => aliases.map((a) => ({ name: a.name, path: a.path, exists: a.exists }));

export const addRow = (rows: Row[]): Row[] => [...rows, { name: "", path: "" }];

export const removeRow = (rows: Row[], index: number): Row[] => rows.filter((_, i) => i !== index);

export function patchRow(rows: Row[], index: number, patch: { name?: string; path?: string }): Row[] {
  return rows.map((r, i) => {
    if (i !== index) return r;
    if (patch.path === undefined) return { ...r, ...patch };
    const { exists: _forgotten, ...rest } = r;
    return { ...rest, ...patch };
  });
}

/** What Save sends: names and paths trimmed. The core trims too; this keeps the checks below on the same text. */
export const forSave = (rows: Row[]): Alias[] => rows.map((r) => ({ name: r.name.trim(), path: r.path.trim() }));

/** The part of a project's references that Save sends. */
export type RefsDoc = { enabled: boolean; rows: Row[] };

/** True when the switch or any alias differs from the last loaded or saved doc, compared as Save sends them (trimmed). */
export function projectsDirty(loaded: RefsDoc, edited: RefsDoc): boolean {
  if (loaded.enabled !== edited.enabled) return true;
  const a = forSave(loaded.rows);
  const b = forSave(edited.rows);
  return a.length !== b.length || a.some((x, i) => x.name !== b[i]?.name || x.path !== b[i]?.path);
}

/** A save's read-back belongs on screen only while the project that was saved is still the selected one. */
export const sameProject = (saved: string, selected: string | null): boolean => saved === selected;

/**
 * The first refusal the core would give for this list, in the core's order, so the person hears it without a round trip.
 * "Isn't inside the project" is left to the core, which knows the project's root.
 */
export function firstProblem(rows: Row[]): string | null {
  if (rows.length > MAX_ALIASES) return `A project can have at most ${MAX_ALIASES} aliases.`;
  const seen = new Set<string>();
  for (const { name, path } of forSave(rows)) {
    if (name === "") return "An alias needs a name.";
    if (path === "") return "An alias needs a path.";
    if ([...name].length > MAX_NAME_CHARS) return `A name can be at most ${MAX_NAME_CHARS} characters.`;
    const key = name.toLowerCase();
    if (seen.has(key)) return `Two aliases are named "${name}".`;
    seen.add(key);
  }
  return null;
}

const norm = (p: string) => p.replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
const holds = (project: string, cwd: string) => {
  const a = norm(project);
  const b = norm(cwd);
  return b === a || b.startsWith(`${a}/`);
};
const leaf = (p: string) => p.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || p;

/**
 * The picker's options and the one preselected. A launch folder's project is the listed project holding it (the longest
 * match). A project the core named (`startDirOf`, for a tab that moved) is that project alone: a listed project that only
 * holds it is another one. Either way, a folder no listed project answers for is offered first, so the palette command
 * always lands on the focused session's folder. With no tab the first project is selected, and with no project to name
 * (null), none.
 */
export function pickProject(projects: ProjectInfo[], start: StartDir): { options: ProjectInfo[]; selected: string | null } {
  if (start === undefined) return { options: projects, selected: projects[0]?.path ?? null };
  if (start === null) return { options: projects, selected: null };
  const dir = typeof start === "string" ? start : start.project;
  const match = typeof start === "string" ? projects.filter((p) => holds(p.path, dir)).sort((a, b) => b.path.length - a.path.length)[0] : projects.find((p) => norm(p.path) === norm(dir));
  if (match) return { options: projects, selected: match.path };
  return { options: [{ path: dir, name: leaf(dir), branch: null, last_used_ms: 0 }, ...projects], selected: dir };
}
