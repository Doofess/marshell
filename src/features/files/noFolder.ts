/** The line for a tab with no folder to show, when the core gave no sentence of its own. */
export const NO_FOLDER_LINE = "There is no folder the tree can show.";

/**
 * A tree or search route's 404: the tab has no folder to read here. `sentence` is the core's one plain sentence, exactly as it
 * came ("This terminal is on me@box over SSH, so Files doesn't show its files."), shown as it is.
 */
export type NoFolder = { kind: "no-folder"; sentence: string };

export const isNoFolder = (r: unknown): r is NoFolder => typeof r === "object" && r !== null && (r as { kind?: unknown }).kind === "no-folder";
