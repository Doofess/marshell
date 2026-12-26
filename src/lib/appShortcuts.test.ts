import { describe, expect, it } from "vitest";
import { shortcutOwner } from "../features/terminal/terminalKeys";
import { cancelsCloseBar, commandShortcut, sessionShortcut, waitsForPalette } from "./appShortcuts";
import type { KeyEventLike } from "./bindings";
import { DEFAULT_NAV_MODIFIER } from "./navigation/modifier";

const ev = (code: string, m: Partial<Omit<KeyEventLike, "code">> = {}): KeyEventLike => ({ code, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false, ...m });
const cs = { ctrlKey: true, shiftKey: true };

describe("cancelsCloseBar", () => {
  const key = (k: string, m: Partial<{ ctrlKey: boolean; shiftKey: boolean; altKey: boolean; metaKey: boolean; isComposing: boolean }> = {}) => ({ key: k, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false, ...m });
  it("is a plain Escape while the bar is up, wherever focus is", () => {
    expect(cancelsCloseBar(key("Escape"), true)).toBe(true);
  });
  it("is nothing when the bar is not up, so Escape still reaches the terminal", () => {
    expect(cancelsCloseBar(key("Escape"), false)).toBe(false);
  });
  it("ignores other keys, modified Escape and an Escape inside an input method", () => {
    expect(cancelsCloseBar(key("Enter"), true)).toBe(false);
    expect(cancelsCloseBar(key("Escape", { shiftKey: true }), true)).toBe(false);
    expect(cancelsCloseBar(key("Escape", { isComposing: true }), true)).toBe(false);
  });
});

describe("sessionShortcut", () => {
  it("names the keys the app takes from a focused terminal", () => {
    expect(sessionShortcut(ev("KeyT", cs), "windows")).toEqual({ kind: "launcher" });
    expect(sessionShortcut(ev("KeyW", cs), "windows")).toEqual({ kind: "close" });
    expect(sessionShortcut(ev("KeyT", { ...cs, altKey: true }), "windows")).toEqual({ kind: "reopen" });
    expect(sessionShortcut(ev("F2"), "windows")).toEqual({ kind: "rename" });
    expect(sessionShortcut(ev("KeyK", cs), "windows")).toEqual({ kind: "palette" });
    expect(sessionShortcut(ev("ArrowUp", { altKey: true, shiftKey: true }), "linux")).toEqual({ kind: "move", by: -1 });
    expect(sessionShortcut(ev("ArrowDown", { altKey: true, shiftKey: true }), "linux")).toEqual({ kind: "move", by: 1 });
    expect(sessionShortcut(ev("PageUp", cs), "windows")).toEqual({ kind: "prompt", by: -1 });
    expect(sessionShortcut(ev("PageDown", { metaKey: true }), "mac")).toEqual({ kind: "prompt", by: 1 });
  });
  it("Ctrl+Shift+P is Go to file…", () => {
    expect(sessionShortcut(ev("KeyP", cs), "windows")).toEqual({ kind: "openFile" });
  });
  it("Ctrl+Shift+A is the Browser panel and Ctrl+Shift+D the Files panel", () => {
    expect(sessionShortcut(ev("KeyA", cs), "windows")).toEqual({ kind: "panel", panel: "browser" });
    expect(sessionShortcut(ev("KeyD", cs), "windows")).toEqual({ kind: "panel", panel: "files" });
    expect(sessionShortcut(ev("KeyA", { metaKey: true, altKey: true }), "mac")).toEqual({ kind: "panel", panel: "browser" });
    expect(sessionShortcut(ev("KeyD", { metaKey: true }), "mac")).toEqual({ kind: "panel", panel: "files" });
    // Cmd+A is Select all on macOS.
    expect(sessionShortcut(ev("KeyA", { metaKey: true }), "mac")).toBeNull();
    expect(commandShortcut("browser-panel")).toEqual({ kind: "panel", panel: "browser" });
    expect(commandShortcut("files-panel")).toEqual({ kind: "panel", panel: "files" });
  });
  it("Ctrl+Shift+H is the Changes panel, and ⌘⇧H on macOS", () => {
    expect(sessionShortcut(ev("KeyH", cs), "windows")).toEqual({ kind: "panel", panel: "changes" });
    expect(sessionShortcut(ev("KeyH", { metaKey: true, shiftKey: true }), "mac")).toEqual({ kind: "panel", panel: "changes" });
    // ⌘H is Hide on macOS.
    expect(sessionShortcut(ev("KeyH", { metaKey: true }), "mac")).toBeNull();
    expect(commandShortcut("changes-panel")).toEqual({ kind: "panel", panel: "changes" });
  });
  it("selects no terminal with the navigation modifier and Backspace; Tab is the navigation hook's own", () => {
    expect(DEFAULT_NAV_MODIFIER).toBe("ctrl+shift");
    expect(sessionShortcut(ev("Backspace", cs), "windows")).toEqual({ kind: "nonePane" });
    expect(sessionShortcut(ev("Tab", cs), "windows")).toBeNull();
    expect(sessionShortcut(ev("Tab"), "windows")).toBeNull();
  });
  it("Ctrl+Shift+I is focus mode on Windows and Linux and Cmd+I on macOS", () => {
    expect(sessionShortcut(ev("KeyI", cs), "windows")).toEqual({ kind: "focusMode" });
    expect(sessionShortcut(ev("KeyI", cs), "linux")).toEqual({ kind: "focusMode" });
    expect(sessionShortcut(ev("KeyI", { metaKey: true }), "mac")).toEqual({ kind: "focusMode" });
    expect(sessionShortcut(ev("KeyI"), "windows")).toBeNull();
  });
  it("uses Cmd on macOS", () => {
    expect(sessionShortcut(ev("KeyW", { metaKey: true }), "mac")).toEqual({ kind: "close" });
    expect(sessionShortcut(ev("Digit9", { metaKey: true }), "mac")).toBeNull();
  });
  it("leaves every other key to the program in the terminal", () => {
    expect(sessionShortcut(ev("KeyW", { ctrlKey: true }), "windows")).toBeNull();
    expect(sessionShortcut(ev("ArrowUp"), "windows")).toBeNull();
    expect(sessionShortcut(ev("ArrowUp", { ctrlKey: true, shiftKey: true }), "windows")).toBeNull();
    expect(sessionShortcut(ev("F3"), "windows")).toBeNull();
    expect(sessionShortcut(ev("Digit0", cs), "windows")).toBeNull();
  });
});

describe("the shell panel shortcut", () => {
  it("Ctrl+Shift+S is the shell panel", () => {
    expect(sessionShortcut(ev("KeyS", cs), "windows")).toEqual({ kind: "shellPanel" });
    expect(sessionShortcut(ev("KeyS", { metaKey: true }), "mac")).toEqual({ kind: "shellPanel" });
    expect(commandShortcut("shell-panel")).toEqual({ kind: "shellPanel" });
  });
});

describe("the cheat sheet shortcut", () => {
  it("Ctrl+Shift+O (Cmd+O) is the cheat sheet", () => {
    expect(sessionShortcut(ev("KeyO", cs), "windows")).toEqual({ kind: "cheatsheet" });
    expect(sessionShortcut(ev("KeyO", { metaKey: true }), "mac")).toEqual({ kind: "cheatsheet" });
    expect(commandShortcut("cheatsheet")).toEqual({ kind: "cheatsheet" });
  });
});

describe("the needs-you shortcut", () => {
  it("Ctrl+Shift+N (Cmd+N) goes to the oldest waiting request", () => {
    expect(sessionShortcut(ev("KeyN", cs), "windows")).toEqual({ kind: "nextWaiting" });
    expect(sessionShortcut(ev("KeyN", { metaKey: true }), "mac")).toEqual({ kind: "nextWaiting" });
    expect(commandShortcut("next-waiting")).toEqual({ kind: "nextWaiting" });
  });
});

describe("the unread shortcuts", () => {
  it("Ctrl+Shift+Alt+N (⌘⌥N) goes to the oldest unread terminal, and plain Ctrl+Shift+N is still Next waiting", () => {
    expect(sessionShortcut(ev("KeyN", { ...cs, altKey: true }), "windows")).toEqual({ kind: "nextUnread" });
    expect(sessionShortcut(ev("KeyN", { metaKey: true, altKey: true }), "mac")).toEqual({ kind: "nextUnread" });
    expect(sessionShortcut(ev("KeyN", cs), "windows")).toEqual({ kind: "nextWaiting" });
    expect(commandShortcut("next-unread")).toEqual({ kind: "nextUnread" });
  });
  it("the three Mark commands are run by the window with no key of their own", () => {
    expect(commandShortcut("mark-unread")).toEqual({ kind: "mark", what: "unread" });
    expect(commandShortcut("mark-read")).toEqual({ kind: "mark", what: "read" });
    expect(commandShortcut("mark-all-read")).toEqual({ kind: "mark", what: "all" });
  });
});

describe("terminal numbers", () => {
  it("Ctrl+Shift+1 resolves to no app shortcut", () => {
    expect(sessionShortcut(ev("Digit1", cs), "windows")).toBeNull();
  });
});

describe("commandShortcut", () => {
  it("maps the palette commands the live window runs, and nothing else", () => {
    expect(commandShortcut("close")).toEqual({ kind: "close" });
    expect(commandShortcut("move-down")).toEqual({ kind: "move", by: 1 });
    expect(commandShortcut("prompt-prev")).toEqual({ kind: "prompt", by: -1 });
    expect(commandShortcut("prompt-next")).toEqual({ kind: "prompt", by: 1 });
    expect(commandShortcut("split")).toBeNull();
    expect(commandShortcut("zoom-pane")).toBeNull();
    expect(commandShortcut("nav-none")).toEqual({ kind: "nonePane" });
    expect(commandShortcut("focus-mode")).toEqual({ kind: "focusMode" });
    expect(commandShortcut("sidebar")).toEqual({ kind: "sidebar" });
    expect(commandShortcut("profiles")).toBeNull();
  });
});

describe("history shortcuts", () => {
  it("takes Ctrl+Shift+Y and the palette's command, and Ctrl+Shift+Alt+F does nothing", () => {
    expect(sessionShortcut(ev("KeyY", cs), "windows")).toEqual({ kind: "history" });
    expect(sessionShortcut(ev("KeyF", { ...cs, altKey: true }), "windows")).toBeNull();
    expect(commandShortcut("history")).toEqual({ kind: "history" });
  });
});

describe("menu shortcut", () => {
  it("takes Ctrl+Shift+M and the palette's command", () => {
    expect(sessionShortcut(ev("KeyM", cs), "windows")).toEqual({ kind: "menu" });
    expect(commandShortcut("menu")).toEqual({ kind: "menu" });
  });
});

describe("Ctrl+Shift+B", () => {
  it("is no Marshell shortcut on any system, so the terminal gets it", () => {
    expect(sessionShortcut(ev("KeyB", cs), "windows")).toBeNull();
    expect(sessionShortcut(ev("KeyB", cs), "linux")).toBeNull();
    expect(sessionShortcut(ev("KeyB", { metaKey: true }), "mac")).toBeNull();
    // What the terminal's own key handler asks before it lets the program have a key.
    expect(shortcutOwner({ ...ev("KeyB", cs), type: "keydown" }, "windows")).toBeNull();
  });
});

describe("side pane commands", () => {
  it("maps the new ids to their shortcut kinds", () => {
    expect(commandShortcut("pane-next-tab")).toEqual({ kind: "paneTab", by: 1 });
    expect(commandShortcut("pane-previous-tab")).toEqual({ kind: "paneTab", by: -1 });
    expect(commandShortcut("pane-close-tab")).toEqual({ kind: "closePaneTab" });
    expect(commandShortcut("browse-file")).toEqual({ kind: "browse" });
    expect(commandShortcut("preview")).toEqual({ kind: "preview" });
    expect(commandShortcut("open-file")).toEqual({ kind: "openFile" });
    expect(commandShortcut("files-tree")).toEqual({ kind: "filesTree" });
    expect(commandShortcut("files-collapse")).toEqual({ kind: "filesCollapse" });
  });
});

describe("the Changes panel's commands", () => {
  it("each palette command maps to a shortcut kind", () => {
    expect(commandShortcut("changes-refresh")).toEqual({ kind: "changes", what: "refresh" });
    expect(commandShortcut("changes-review")).toEqual({ kind: "changes", what: "review" });
    expect(commandShortcut("changes-send")).toEqual({ kind: "changes", what: "send" });
  });
  it("maps the four palette commands", () => {
    expect(commandShortcut("changes-create-pull")).toEqual({ kind: "changes", what: "createPull" });
    expect(commandShortcut("changes-push")).toEqual({ kind: "changes", what: "push" });
    expect(commandShortcut("changes-merge")).toEqual({ kind: "changes", what: "merge" });
    expect(commandShortcut("changes-open-pull")).toEqual({ kind: "changes", what: "openPull" });
  });
  it("maps the two commands for GitHub's review comments", () => {
    expect(commandShortcut("changes-next-comment")).toEqual({ kind: "changes", what: "nextComment" });
    expect(commandShortcut("changes-add-comments")).toEqual({ kind: "changes", what: "addComments" });
  });
});

describe("the text tab's commands", () => {
  it("map_to_their_shortcut_kinds_and_have_no_key", () => {
    expect(commandShortcut("pane-save")).toEqual({ kind: "paneSave" });
    expect(commandShortcut("pane-undo-save")).toEqual({ kind: "paneUndoSave" });
    expect(commandShortcut("pane-go-to-line")).toEqual({ kind: "paneGoToLine" });
    expect(commandShortcut("pane-word-wrap")).toEqual({ kind: "paneWordWrap" });
    expect(commandShortcut("pane-next-conflict")).toEqual({ kind: "paneNextConflict" });
    expect(commandShortcut("pane-previous-conflict")).toEqual({ kind: "panePreviousConflict" });
  });
});

describe("the PDF tab's commands", () => {
  it("map_to_their_shortcut_kinds", () => {
    expect(commandShortcut("pane-pdf-find")).toEqual({ kind: "paneFind" });
    expect(commandShortcut("pane-pdf-outline")).toEqual({ kind: "paneOutline" });
    expect(commandShortcut("pane-pdf-pages")).toEqual({ kind: "panePages" });
    expect(commandShortcut("pane-pdf-notes")).toEqual({ kind: "paneNotes" });
  });
});

describe("select region command", () => {
  it("maps to its shortcut kind", () => {
    expect(commandShortcut("select-region")).toEqual({ kind: "selectRegion" });
  });
});

describe("browser tab commands", () => {
  it("map to their shortcut kinds", () => {
    expect(commandShortcut("new-browser-tab")).toEqual({ kind: "newBrowserTab" });
    expect(commandShortcut("open-url")).toEqual({ kind: "newBrowserTab" });
    expect(commandShortcut("clear-browser-data")).toEqual({ kind: "clearBrowserData" });
  });
});

describe("the screenshot and viewport commands", () => {
  it("maps the new commands", () => {
    expect(commandShortcut("save-screenshot")).toEqual({ kind: "screenshot", full: false });
    expect(commandShortcut("save-full-screenshot")).toEqual({ kind: "screenshot", full: true });
    expect(commandShortcut("viewport-responsive")).toEqual({ kind: "viewport", viewport: null });
    expect(commandShortcut("viewport-phone")).toEqual({ kind: "viewport", viewport: "phone" });
    expect(commandShortcut("viewport-tablet")).toEqual({ kind: "viewport", viewport: "tablet" });
    expect(commandShortcut("viewport-laptop")).toEqual({ kind: "viewport", viewport: "laptop" });
    expect(commandShortcut("viewport-desktop")).toEqual({ kind: "viewport", viewport: "desktop" });
  });
});

describe("waitsForPalette", () => {
  it("a palette command that moves the keyboard waits for the palette to hand it back", () => {
    for (const id of ["browser-panel", "files-panel", "changes-panel"]) expect(waitsForPalette(commandShortcut(id)), id).toBe(true);
    expect(waitsForPalette({ kind: "preview" })).toBe(true);
    expect(waitsForPalette({ kind: "paneTab", by: 1 })).toBe(true);
    expect(waitsForPalette({ kind: "closePaneTab" })).toBe(true);
    expect(waitsForPalette({ kind: "newBrowserTab" })).toBe(true);
  });
  it("the file tree's command waits too: in the narrow layout the tree's filter box takes the keyboard from the file, and it can only tell once the file has it back (live check 6w)", () => {
    expect(waitsForPalette(commandShortcut("files-tree"))).toBe(true);
  });
  it("Next unread waits too: it moves the keyboard into the terminal, which the palette's own return of the focus would undo", () => {
    expect(waitsForPalette(commandShortcut("next-unread"))).toBe(true);
  });
  it("the other commands run at once", () => {
    expect(waitsForPalette({ kind: "focusMode" })).toBe(false);
    expect(waitsForPalette({ kind: "launcher" })).toBe(false);
    expect(waitsForPalette(null)).toBe(false);
  });
});
