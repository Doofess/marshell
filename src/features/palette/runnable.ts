/** What the window holds right now, as far as the palette's commands need it. */
export type RunFacts = {
  /** A session is in focus. */
  focused: boolean;
  /** How many sessions the list shows. */
  sessions: number;
  /** A session or request is waiting for the person. */
  waiting: boolean;
  /** A closed session can be reopened. */
  closed: boolean;
  /** The expanded sidebar is shown, so the shell panel is there to open. */
  shellPanel: boolean;
  /** The sidebar can fold or open; a window too narrow for it can't open it. */
  sidebarToggle: boolean;
  /** The selected tab of the pane on screen is a text tab, loaded. */
  textTab: boolean;
  /** The selected tab of the pane on screen is a PDF tab, loaded. */
  pdfTab: boolean;
  /** The selected tab saves: a loaded text tab, or a loaded PDF tab whose note tools aren't off. */
  saveTab: boolean;
  /** That tab has a save that can be undone now. */
  undoSave: boolean;
  /** Next unread has somewhere to go: a terminal of the list other than the one on screen is unread. (The shell panel never counts.) */
  unread: boolean;
  /** Any terminal is unread, the shell panel's included: Mark all terminals read has something to clear. */
  anyUnread: boolean;
  /** The terminal on screen has a finished turn, all seen, and a status that isn't limited: Mark unread applies. */
  canMarkUnread: boolean;
  /** The terminal on screen is unread: Mark read applies. */
  canMarkRead: boolean;
};

type Need = Exclude<keyof RunFacts, "sessions"> | "two sessions";

const NEEDS: ReadonlyArray<[Need, readonly string[]]> = [
  ["focused", ["close", "rename", "focus-prompt", "find", "bookmark", "announce-status", "prompt-prev", "prompt-next", "move-up", "move-down"]],
  ["two sessions", ["move-up", "move-down"]],
  ["waiting", ["next-waiting"]],
  ["closed", ["reopen"]],
  ["shellPanel", ["shell-panel"]],
  ["sidebarToggle", ["sidebar"]],
  ["textTab", ["pane-go-to-line", "pane-word-wrap", "pane-next-conflict", "pane-previous-conflict"]],
  ["saveTab", ["pane-save", "pane-undo-save"]],
  ["pdfTab", ["pane-pdf-find", "pane-pdf-outline", "pane-pdf-pages", "pane-pdf-notes"]],
  ["undoSave", ["pane-undo-save"]],
  ["unread", ["next-unread"]],
  ["anyUnread", ["mark-all-read"]],
  ["canMarkUnread", ["mark-unread"]],
  ["canMarkRead", ["mark-read"]],
];

/** The palette commands that would do nothing now, each once; the palette leaves them out rather than list a row that does nothing. */
export function cannotRun(f: RunFacts): readonly string[] {
  const holds = (need: Need) => (need === "two sessions" ? f.sessions > 1 : f[need]);
  return [...new Set(NEEDS.filter(([need]) => !holds(need)).flatMap(([, ids]) => ids))];
}
