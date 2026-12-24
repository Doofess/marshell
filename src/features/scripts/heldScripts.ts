import type { RepoScripts } from "../../generated/RepoScripts";

/** A repo's scripts as read: for which tab, and from which directory (`scriptsDirOf`). */
export type HeldScripts = { id: string; dir: string; scripts: RepoScripts };

/** The scripts read for where the tab in front is now. A read made before a `cd` is not this directory's, so it shows nothing. */
export const heldFor = (held: HeldScripts | null, id: string | undefined, dir: string | undefined): RepoScripts | null =>
  held !== null && held.id === id && held.dir === dir ? held.scripts : null;

/** A later read or allow of a repository's file replaces what is held for that repository, and never what is held for another. */
export const reread = (held: HeldScripts | null, scripts: RepoScripts): HeldScripts | null =>
  held !== null && held.scripts.root === scripts.root ? { ...held, scripts } : held;
