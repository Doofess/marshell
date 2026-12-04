import { findCommand, type KeyEventLike } from "./bindings";
import type { ViewportId } from "../features/browser/viewport";
import type { Os } from "./keymap";

/** A shortcut the app takes even while a terminal has focus. Everything else goes to the program in the terminal. */
export type SessionShortcut =
  | { kind: "launcher" }
  | { kind: "palette" }
  | { kind: "close" }
  | { kind: "reopen" }
  | { kind: "rename" }
  | { kind: "goto"; tab: string }
  | { kind: "move"; by: -1 | 1 }
  | { kind: "prompt"; by: -1 | 1 }
  /** Selecting no terminal: the navigation modifier with Backspace. */
  | { kind: "nonePane" }
  /** Hide the sidebar, the rail and the prompt lines, or bring them back (Ctrl+Shift+I). */
  | { kind: "focusMode" }
  /** Fold the sidebar to the rail, or open it again. Has no key of its own: the palette runs it. */
  | { kind: "sidebar" }
  /** Show the shell panel, or focus its terminal (Ctrl+Shift+S). */
  | { kind: "shellPanel" }
  /** Open the Review sheet for the session in focus, when it is a task (Ctrl+Shift+R). The window owns the key even when there is nothing to review: the webview's hard reload must never run. */
  | { kind: "review" }
  /** Open the keyboard shortcuts sheet (Ctrl+Shift+O); pressed again while it is open, it closes it. */
  | { kind: "cheatsheet" }
  /** Show or hide the side pane (Ctrl+Shift+Q; Cmd+Alt+Q on macOS). With no tab open it shows the empty pane. */
  | { kind: "preview" }
  /** Show or hide one panel of the side pane (Ctrl+Shift+A for Browser, Ctrl+Shift+D for Files, Ctrl+Shift+H for Changes; Cmd+Alt+A, Cmd+D and Cmd+Shift+H on macOS). */
  | { kind: "panel"; panel: "browser" | "files" | "changes" }
  /** "Go to file…": the palette, to pick a file for the side pane (Ctrl+Shift+P; Cmd+P on macOS). */
  | { kind: "openFile" }
  /** "Show file tree" and "Collapse all folders": the Files panel's tree. Neither has a key of its own. */
  | { kind: "filesTree" }
  | { kind: "filesCollapse" }
  /** "Refresh changes", "Ask the agent to review", "Send comments", the four pull request commands and the two for GitHub's review comments: the Changes panel of the focused session. None has a key of its own. */
  | { kind: "changes"; what: "refresh" | "review" | "send" | "createPull" | "push" | "merge" | "openPull" | "nextComment" | "addComments" }
  /** The next or previous tab of the focused session's side pane, wrapping. */
  | { kind: "paneTab"; by: 1 | -1 }
  /** Close the side pane's selected tab. Has no key of its own. */
  | { kind: "closePaneTab" }
  /** "New browser tab" and "Open URL…": a blank browser tab with the keyboard in its address box. Neither has a key of its own. */
  | { kind: "newBrowserTab" }
  /** "Clear the browser's data…": asks first. Has no key of its own. */
  | { kind: "clearBrowserData" }
  /** "Save screenshot" and "Save full-page screenshot": the Browser panel's front page. Neither has a key of its own. */
  | { kind: "screenshot"; full: boolean }
  /** "Viewport: Responsive", "Viewport: Phone" and the other sizes, for the Browser panel's front tab (null is Responsive). None has a key of its own. */
  | { kind: "viewport"; viewport: ViewportId | null }
  /** "Select region": a box on the side pane's page, PDF or image. Has no key of its own. */
  | { kind: "selectRegion" }
  /** The text tab's commands: "Save file", "Undo last save", "Go to line…" and "Word wrap". None has a key of its own; the palette runs them on the shown text tab. */
  | { kind: "paneSave" }
  | { kind: "paneUndoSave" }
  | { kind: "paneGoToLine" }
  | { kind: "paneFind" }
  | { kind: "paneOutline" }
  | { kind: "panePages" }
  | { kind: "paneNotes" }
  | { kind: "paneWordWrap" }
  | { kind: "paneNextConflict" }
  | { kind: "panePreviousConflict" }
  /** "Browse…": the system's file dialog, to pick a file for the side pane. Has no key of its own. */
  | { kind: "browse" }
  /** Capture a screen region with the system's snipping tool and add the image to the focused session (Ctrl+Shift+X). Windows only for now. */
  | { kind: "capture" }
  /** Show or hide the History view in the main area (Ctrl+Shift+Y). */
  | { kind: "history" }
  /** Open the Menu, or close it when it is open (Ctrl+Shift+M; Cmd+E on macOS). */
  | { kind: "menu" }
  /** Bookmark the current point of the focused Claude Code session (Ctrl+Shift+B). */
  | { kind: "bookmark" }
  /** Focus the needs-you lane's target card, the oldest waiting request (Ctrl+Shift+N; Cmd+N on macOS). */
  | { kind: "nextWaiting" }
  /** Go to the oldest unread terminal of the list and scroll it to its last line (Ctrl+Shift+Alt+N; ⌘⌥N on macOS). */
  | { kind: "nextUnread" }
  /** "Mark unread" and "Mark read" for the terminal on screen, and "Mark all terminals read". None has a key of its own. */
  | { kind: "mark"; what: "unread" | "read" | "all" };

/** Escape while the busy-close bar is up cancels it, even with focus in the terminal (where the window takes the key first). */
export function cancelsCloseBar(e: { key: string; ctrlKey: boolean; shiftKey: boolean; altKey: boolean; metaKey: boolean; isComposing?: boolean }, barOpen: boolean): boolean {
  return barOpen && e.key === "Escape" && !e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey && !e.isComposing;
}

/** Which app shortcut a key press is, or null when it belongs to the terminal. Matching is by physical key (lib/bindings). */
export function sessionShortcut(e: KeyEventLike, os: Os): SessionShortcut | null {
  const id = findCommand(e, os)?.id;
  return id === undefined ? null : commandShortcut(id);
}

const AFTER_PALETTE: ReadonlySet<SessionShortcut["kind"]> = new Set<SessionShortcut["kind"]>([
  "nonePane",
  "shellPanel",
  "preview",
  "panel",
  "openFile",
  "history",
  "menu",
  // Selects a terminal and gives it the keyboard.
  "nextUnread",
  "paneTab",
  "closePaneTab",
  "browse",
  "newBrowserTab",
  "clearBrowserData",
  "selectRegion",
  "paneSave",
  "paneUndoSave",
  "paneGoToLine",
  "paneFind",
  "paneOutline",
  "panePages",
  "paneNotes",
  "paneWordWrap",
  // In the narrow layout the tree's filter box takes the keyboard when it was in the file, which is known only once the palette has given it back.
  "filesTree",
]);

/**
 * Whether a command run from the palette waits for the palette to hand the focus back first: the ones that move the keyboard, or
 * open something that takes it. Run at once, the palette's own return of the focus would land after theirs and undo it.
 */
export const waitsForPalette = (shortcut: SessionShortcut | null | undefined): boolean => shortcut != null && AFTER_PALETTE.has(shortcut.kind);

/** The shortcut a palette command id stands for, or null for a command the live window does not run yet. */
export function commandShortcut(id: string): SessionShortcut | null {
  switch (id) {
    case "launcher":
    case "palette":
    case "close":
    case "reopen":
    case "rename":
      return { kind: id };
    case "move-up":
      return { kind: "move", by: -1 };
    case "move-down":
      return { kind: "move", by: 1 };
    case "prompt-prev":
      return { kind: "prompt", by: -1 };
    case "prompt-next":
      return { kind: "prompt", by: 1 };
    case "nav-none":
      return { kind: "nonePane" };
    case "focus-mode":
      return { kind: "focusMode" };
    case "sidebar":
      return { kind: "sidebar" };
    case "shell-panel":
      return { kind: "shellPanel" };
    case "review-task":
      return { kind: "review" };
    case "cheatsheet":
      return { kind: "cheatsheet" };
    case "preview":
      return { kind: "preview" };
    case "browser-panel":
      return { kind: "panel", panel: "browser" };
    case "files-panel":
      return { kind: "panel", panel: "files" };
    case "changes-panel":
      return { kind: "panel", panel: "changes" };
    case "open-file":
      return { kind: "openFile" };
    case "browse-file":
      return { kind: "browse" };
    case "files-tree":
      return { kind: "filesTree" };
    case "files-collapse":
      return { kind: "filesCollapse" };
    case "changes-refresh":
      return { kind: "changes", what: "refresh" };
    case "changes-review":
      return { kind: "changes", what: "review" };
    case "changes-send":
      return { kind: "changes", what: "send" };
    case "changes-create-pull":
      return { kind: "changes", what: "createPull" };
    case "changes-push":
      return { kind: "changes", what: "push" };
    case "changes-merge":
      return { kind: "changes", what: "merge" };
    case "changes-open-pull":
      return { kind: "changes", what: "openPull" };
    case "changes-next-comment":
      return { kind: "changes", what: "nextComment" };
    case "changes-add-comments":
      return { kind: "changes", what: "addComments" };
    case "new-browser-tab":
    case "open-url":
      return { kind: "newBrowserTab" };
    case "clear-browser-data":
      return { kind: "clearBrowserData" };
    case "save-screenshot":
      return { kind: "screenshot", full: false };
    case "save-full-screenshot":
      return { kind: "screenshot", full: true };
    case "viewport-responsive":
      return { kind: "viewport", viewport: null };
    case "viewport-phone":
      return { kind: "viewport", viewport: "phone" };
    case "viewport-tablet":
      return { kind: "viewport", viewport: "tablet" };
    case "viewport-laptop":
      return { kind: "viewport", viewport: "laptop" };
    case "viewport-desktop":
      return { kind: "viewport", viewport: "desktop" };
    case "select-region":
      return { kind: "selectRegion" };
    case "pane-next-tab":
      return { kind: "paneTab", by: 1 };
    case "pane-previous-tab":
      return { kind: "paneTab", by: -1 };
    case "pane-close-tab":
      return { kind: "closePaneTab" };
    case "pane-save":
      return { kind: "paneSave" };
    case "pane-undo-save":
      return { kind: "paneUndoSave" };
    case "pane-go-to-line":
      return { kind: "paneGoToLine" };
    case "pane-pdf-find":
      return { kind: "paneFind" };
    case "pane-pdf-outline":
      return { kind: "paneOutline" };
    case "pane-pdf-pages":
      return { kind: "panePages" };
    case "pane-pdf-notes":
      return { kind: "paneNotes" };
    case "pane-word-wrap":
      return { kind: "paneWordWrap" };
    case "pane-next-conflict":
      return { kind: "paneNextConflict" };
    case "pane-previous-conflict":
      return { kind: "panePreviousConflict" };
    case "capture":
      return { kind: "capture" };
    case "next-waiting":
      return { kind: "nextWaiting" };
    case "next-unread":
      return { kind: "nextUnread" };
    case "mark-unread":
      return { kind: "mark", what: "unread" };
    case "mark-read":
      return { kind: "mark", what: "read" };
    case "mark-all-read":
      return { kind: "mark", what: "all" };
    case "bookmark":
      return { kind: "bookmark" };
    case "history":
      return { kind: "history" };
    case "menu":
      return { kind: "menu" };
  }
  return null;
}
