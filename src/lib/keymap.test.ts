import { describe, expect, it } from "vitest";
import { bindingConflicts, findCommand, problemsIn, reservedReason, type KeyEventLike } from "./bindings";
import { COMMANDS, MOVED_COMMANDS, NAV_COMMAND_IDS, commandById, keyText, osOfPlatform, shortcutLabel } from "./keymap";

describe("osOfPlatform", () => {
  it("maps the core's platform names to the shortcut families", () => {
    expect([osOfPlatform("windows"), osOfPlatform("macos"), osOfPlatform("linux")]).toEqual(["windows", "mac", "linux"]);
  });
});

describe("keyText", () => {
  it("names a physical key the way it is printed on the keycap", () => {
    expect(keyText("KeyK")).toBe("K");
    expect(keyText("Digit7")).toBe("7");
    expect(keyText("F2")).toBe("F2");
    expect(keyText("Tab")).toBe("Tab");
    expect(keyText("Backspace")).toBe("Backspace");
    expect(keyText("ArrowLeft")).toBe("←");
  });
});

describe("shortcutLabel", () => {
  it("is Ctrl+Shift+key on Windows and Linux, Cmd+key on macOS", () => {
    expect(shortcutLabel({ code: "KeyK" }, "windows")).toBe("Ctrl+Shift+K");
    expect(shortcutLabel({ code: "KeyK" }, "linux")).toBe("Ctrl+Shift+K");
    expect(shortcutLabel({ code: "KeyK" }, "mac")).toBe("⌘K");
  });
  it("adds Alt and Option", () => {
    expect(shortcutLabel({ code: "KeyT", alt: true }, "windows")).toBe("Ctrl+Shift+Alt+T");
    expect(shortcutLabel({ code: "KeyT", alt: true }, "mac")).toBe("⌘⌥T");
  });
  it("writes Alt+Shift without the app modifier for a shift binding", () => {
    expect(shortcutLabel({ code: "ArrowUp", alt: true, shift: true }, "windows")).toBe("Alt+Shift+↑");
    expect(shortcutLabel({ code: "ArrowDown", alt: true, shift: true }, "linux")).toBe("Alt+Shift+↓");
    expect(shortcutLabel({ code: "ArrowUp", alt: true, shift: true }, "mac")).toBe("⌥⇧↑");
  });
  it("keeps a plain key as it is (F2)", () => {
    expect(shortcutLabel({ code: "F2", plain: true }, "windows")).toBe("F2");
    expect(shortcutLabel({ code: "F2", plain: true }, "mac")).toBe("F2");
  });
  it("writes a navigation chord with the navigation modifier: Ctrl+Shift on Windows and Linux, ⌃⇧ on macOS", () => {
    expect(shortcutLabel({ code: "Tab", nav: true }, "windows")).toBe("Ctrl+Shift+Tab");
    expect(shortcutLabel({ code: "Backspace", nav: true }, "linux")).toBe("Ctrl+Shift+Backspace");
    expect(shortcutLabel({ code: "Tab", nav: true }, "mac")).toBe("⌃⇧Tab");
  });
});

describe("COMMANDS", () => {
  const win = (id: string) => shortcutLabel(commandById(id).binding!, "windows");
  const mac = (id: string) => shortcutLabel(commandById(id).binding!, "mac");

  it("lists the bindings from docs/PLAN.md section 7", () => {
    expect(win("palette")).toBe("Ctrl+Shift+K");
    expect(win("find")).toBe("Ctrl+Shift+F");
    expect(win("launcher")).toBe("Ctrl+Shift+T");
    expect(win("reopen")).toBe("Ctrl+Shift+Alt+T");
    expect(win("close")).toBe("Ctrl+Shift+W");
    expect(COMMANDS.some((c) => c.binding?.code === "KeyF" && c.binding.alt)).toBe(false);
    expect(win("next-waiting")).toBe("Ctrl+Shift+N");
    expect(win("rename")).toBe("F2");
  });

  it("moved the commands whose keys clashed on macOS, with Windows and Linux following so one letter means one thing everywhere", () => {
    // ⌘M is Minimize, ⌘H is Hide, ⌘Z is Undo, and Ctrl+Shift+Z is Redo in a text box.
    expect(mac("focus-prompt")).toBe("⌘L");
    expect(win("focus-prompt")).toBe("Ctrl+Shift+L");
    expect(mac("history")).toBe("⌘Y");
    expect(win("history")).toBe("Ctrl+Shift+Y");
    expect(mac("shell-panel")).toBe("⌘S");
    expect(win("shell-panel")).toBe("Ctrl+Shift+S");
  });

  it("binds Next unread to Ctrl+Shift+Alt+N (⌘⌥N on macOS), beside Next waiting's Ctrl+Shift+N, and clashes with nothing", () => {
    expect(commandById("next-unread")).toMatchObject({ label: "Go to the oldest unread terminal", group: "Terminals" });
    expect(win("next-unread")).toBe("Ctrl+Shift+Alt+N");
    expect(mac("next-unread")).toBe("⌘⌥N");
    expect(shortcutLabel(commandById("next-unread").binding!, "linux")).toBe("Ctrl+Shift+Alt+N");
    for (const os of ["windows", "mac", "linux"] as const) {
      const clash = COMMANDS.filter((c) => c.id !== "next-unread" && c.binding && bindingConflicts(c.binding, commandById("next-unread").binding!, os));
      expect(clash.map((c) => c.id), os).toEqual([]);
      expect(reservedReason(commandById("next-unread").binding!, os), os).toBeNull();
    }
  });

  it("has the three Mark commands, in the copy table's words, with no default key", () => {
    expect(commandById("mark-unread")).toMatchObject({ label: "Mark unread", group: "Terminals" });
    expect(commandById("mark-read")).toMatchObject({ label: "Mark read", group: "Terminals" });
    expect(commandById("mark-all-read")).toMatchObject({ label: "Mark all terminals read", group: "Terminals" });
    for (const id of ["mark-unread", "mark-read", "mark-all-read"]) expect(commandById(id).binding, id).toBeUndefined();
  });

  it("binds Review this task's changes to Ctrl+Shift+R (Cmd+R on macOS) in the Sessions group", () => {
    const c = commandById("review-task");
    expect(c).toMatchObject({ label: "Review this task's changes", group: "Terminals", binding: { code: "KeyR" } });
    expect(win("review-task")).toBe("Ctrl+Shift+R");
    expect(mac("review-task")).toBe("⌘R");
    // The cheat sheet lists every command in COMMANDS, so this one is on it.
    expect(COMMANDS.some((x) => x.id === "review-task")).toBe(true);
  });

  it("uses no punctuation key anywhere, because punctuation sits on different keys (or behind AltGr) on other layouts", () => {
    for (const c of COMMANDS) if (c.binding) expect(c.binding.code, c.id).toMatch(/^(Key[A-Z]|Digit[0-9]|F[0-9]{1,2}|Tab|Space|Backspace|Arrow(Left|Right|Up|Down)|Page(Up|Down))$/);
  });

  it("moves between panes with the navigation chord, not with a bracket key", () => {
    expect(() => commandById("next-pane")).toThrow();
    expect(() => commandById("prev-pane")).toThrow();
    expect(win("nav-next-pane")).toBe("Ctrl+Shift+Tab");
    expect(mac("nav-next-pane")).toBe("⌃⇧Tab");
    expect(commandById("nav-next-pane").label).toBe("Go to the next terminal or panel");
    // The navigation modifier already holds Shift, so Tab cannot also mean "backwards": the arrows go the other way.
    expect(() => commandById("nav-prev-pane")).toThrow();
    expect(win("nav-none")).toBe("Ctrl+Shift+Backspace");
    expect(commandById("nav-none").label).toBe("Select no terminal");
    expect(NAV_COMMAND_IDS).toEqual(["nav-next-pane", "nav-none"]);
  });

  it("moves a session up or down the list with Alt+Shift+Up and Down", () => {
    expect(win("move-up")).toBe("Alt+Shift+↑");
    expect(win("move-down")).toBe("Alt+Shift+↓");
    expect(commandById("move-up").group).toBe("Terminals");
  });

  it("the split commands are gone", () => {
    for (const id of ["split", "unsplit", "layout", "zoom-pane"]) expect(COMMANDS.some((c) => c.id === id), id).toBe(false);
    expect(commandById("nav-next-pane").label).toBe("Go to the next terminal or panel");
    expect(win("cheatsheet")).toBe("Ctrl+Shift+O");
  });
  it("has no bookmark command, and Ctrl+Shift+B is free (#697)", () => {
    expect(COMMANDS.some((c) => c.id === "bookmark" || /bookmark/i.test(c.label))).toBe(false);
    expect(COMMANDS.some((c) => c.binding?.code === "KeyB")).toBe(false);
  });
  it("Ctrl+Shift+P and ⌘P run Go to file…, and Ctrl+Shift+D is the Files panel now", () => {
    const e = (code: string, m: object): KeyEventLike => ({ code, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false, ...m });
    expect(findCommand(e("KeyD", { ctrlKey: true, shiftKey: true }), "windows")?.id).toBe("files-panel");
    expect(findCommand(e("KeyP", { ctrlKey: true, shiftKey: true }), "windows")?.id).toBe("open-file");
    expect(findCommand(e("KeyD", { metaKey: true }), "mac")?.id).toBe("files-panel");
    expect(findCommand(e("KeyP", { metaKey: true }), "mac")?.id).toBe("open-file");
  });

  it("binds the shell panel under Window", () => {
    const c = commandById("shell-panel");
    expect(c.group).toBe("Window");
    expect(c.label).toBe("Show or focus the Sidebar Shell");
  });

  it("jumps between prompts with PageUp and PageDown under Terminal", () => {
    const prev = commandById("prompt-prev");
    const next = commandById("prompt-next");
    expect(prev).toMatchObject({ label: "Jump to the previous prompt", group: "In the terminal", binding: { code: "PageUp" } });
    expect(next).toMatchObject({ label: "Jump to the next prompt", group: "In the terminal", binding: { code: "PageDown" } });
    expect(shortcutLabel(prev.binding!, "windows")).toBe("Ctrl+Shift+PageUp");
    expect(shortcutLabel(next.binding!, "mac")).toBe("⌘PageDown");
  });

  it("gives no two commands the same binding on any system", () => {
    for (const os of ["windows", "mac", "linux"] as const) {
      const seen = COMMANDS.filter((c) => c.binding).map((c) => shortcutLabel(c.binding!, os));
      expect(new Set(seen).size, os).toBe(seen.length);
    }
  });
  it("has unique ids and a label for every command", () => {
    expect(new Set(COMMANDS.map((c) => c.id)).size).toBe(COMMANDS.length);
    for (const c of COMMANDS) expect(c.label.length, c.id).toBeGreaterThan(0);
  });
  it("throws a clear error for an unknown id", () => {
    expect(() => commandById("nope")).toThrow("Unknown command: nope");
  });
});

describe("session numbers", () => {
  it("no command goes to a terminal by number", () => {
    for (const c of COMMANDS) expect(c.id, c.id).not.toMatch(/^focus-session-|^go-to-session$/);
    for (const c of COMMANDS) expect(c.binding?.code ?? "", c.id).not.toMatch(/^Digit[1-9]$/);
  });
});

describe("focus mode key", () => {
  it("Ctrl+Shift+I is focus mode (Cmd+I on macOS), and the sidebar command has no key of its own", () => {
    const c = commandById("focus-mode");
    expect(c.binding).toEqual({ code: "KeyI" });
    expect(shortcutLabel(c.binding!, "windows")).toBe("Ctrl+Shift+I");
    expect(shortcutLabel(c.binding!, "mac")).toBe("⌘I");
    expect(commandById("sidebar").binding).toBeUndefined();
  });
  it("no binding uses U, E, C, V, Z or J, which the platforms or the terminal take", () => {
    for (const c of COMMANDS) expect(["KeyU", "KeyE", "KeyC", "KeyV", "KeyZ", "KeyJ"], c.id).not.toContain(c.binding?.code);
  });
});

describe("capture", () => {
  it("is Capture screen region under Terminal, on Ctrl+Shift+X, and clashes with nothing on any system", () => {
    const c = commandById("capture");
    expect(c.label).toBe("Capture screen region");
    expect(c.group).toBe("In the terminal");
    expect(c.binding?.code).toBe("KeyX");
    expect(shortcutLabel(c.binding!, "windows")).toBe("Ctrl+Shift+X");
    expect(shortcutLabel(c.binding!, "linux")).toBe("Ctrl+Shift+X");
    // Cmd+X is Cut on macOS.
    expect(shortcutLabel(c.binding!, "mac")).toBe("⌘⌥X");
    for (const os of ["windows", "mac", "linux"] as const) expect(problemsIn(COMMANDS, os), os).toEqual([]);
  });
});

describe("diagnostics command", () => {
  it("sits right after agents, in App, with no key of its own", () => {
    const i = COMMANDS.findIndex((c) => c.id === "agents");
    expect(COMMANDS[i + 1]).toMatchObject({ id: "diagnostics", label: "Settings: Diagnostics…", group: "App" });
    expect(commandById("diagnostics")?.binding).toBeUndefined();
  });
});

describe("edit-references command", () => {
  it("is in Tools with no key of its own", () => {
    expect(commandById("edit-references")).toMatchObject({ label: "Edit this project's references", group: "Terminals" });
    expect(commandById("edit-references").binding).toBeUndefined();
  });
});

describe("repo script commands", () => {
  it("are Run and Stop in App, with no key of their own", () => {
    expect(commandById("run-script")).toMatchObject({ label: "Run the repo's run script", group: "Terminals" });
    expect(commandById("stop-script")).toMatchObject({ label: "Stop the repo's run script", group: "Terminals" });
    expect(commandById("run-script").binding).toBeUndefined();
    expect(commandById("stop-script").binding).toBeUndefined();
  });
});

describe("history settings command", () => {
  it("is History settings… in App, with no key of its own", () => {
    expect(commandById("history-settings")).toMatchObject({ label: "Settings: History…", group: "App" });
    expect(commandById("history-settings")?.binding).toBeUndefined();
  });
});

describe("settings command", () => {
  it("is Settings… in App, with no key of its own, and every id is listed once", () => {
    expect(commandById("settings")).toMatchObject({ label: "Settings…", group: "App" });
    expect(commandById("settings")?.binding).toBeUndefined();
    const ids = COMMANDS.map((c) => c.id);
    expect(new Set(ids).size).toBe(ids.length);
  });
});

describe("the four groups", () => {
  it("puts every command in one of the four groups, each group contiguous and in order", () => {
    const order = ["Terminals", "In the terminal", "Window", "App"];
    const seen = COMMANDS.map((c) => order.indexOf(c.group));
    expect(seen.every((g) => g >= 0)).toBe(true);
    expect([...seen].sort((a, b) => a - b)).toEqual(seen);
  });
  it("names the Settings pages so typing a section finds them", () => {
    expect(["appearance", "agents", "profiles", "notifications", "history-settings", "diagnostics"].map((id) => commandById(id).label)).toEqual([
      "Settings: Appearance…", "Settings: Agents…", "Settings: Shell profiles…", "Settings: Notifications…", "Settings: History…", "Settings: Diagnostics…",
    ]);
  });
  it("has no Search all sessions command", () => {
    expect(COMMANDS.some((c) => c.id === "global-search")).toBe(false);
  });
  it("lists the commands the menu holds", () => {
    expect(MOVED_COMMANDS).toEqual(["settings", "appearance", "agents", "profiles", "notifications", "history-settings", "diagnostics", "history", "instructions", "departures"]);
    for (const id of MOVED_COMMANDS) expect(commandById(id).id).toBe(id);
  });
});

describe("the menu command", () => {
  it("reads Ctrl+Shift+M on Windows and Linux and ⌘E on macOS, with no clash", () => {
    const c = commandById("menu");
    expect(c.label).toBe("Open menu");
    expect(c.group).toBe("App");
    expect(shortcutLabel(c.binding!, "windows")).toBe("Ctrl+Shift+M");
    expect(shortcutLabel(c.binding!, "linux")).toBe("Ctrl+Shift+M");
    expect(shortcutLabel(c.binding!, "mac")).toBe("⌘E");
    for (const os of ["windows", "mac", "linux"] as const) expect(problemsIn(COMMANDS, os), os).toEqual([]);
  });
});

describe("browser tab commands", () => {
  it("the three commands exist and have no default key", () => {
    expect(commandById("new-browser-tab")).toMatchObject({ label: "New browser tab", group: "Window" });
    expect(commandById("open-url")).toMatchObject({ label: "Open URL…", group: "Window" });
    expect(commandById("clear-browser-data")).toMatchObject({ label: "Clear the browser's data…", group: "Window" });
    for (const id of ["new-browser-tab", "open-url", "clear-browser-data"]) expect(commandById(id).binding).toBeUndefined();
  });
});
describe("the screenshot and viewport commands", () => {
  it("has the screenshot and viewport commands, with no default key", () => {
    const want: [string, string][] = [
      ["save-screenshot", "Save screenshot"],
      ["save-full-screenshot", "Save full-page screenshot"],
      ["viewport-responsive", "Viewport: Responsive"],
      ["viewport-phone", "Viewport: Phone"],
      ["viewport-tablet", "Viewport: Tablet"],
      ["viewport-laptop", "Viewport: Laptop"],
      ["viewport-desktop", "Viewport: Desktop"],
    ];
    for (const [id, label] of want) {
      expect(commandById(id)).toMatchObject({ label, group: "Window" });
      expect(commandById(id).binding).toBeUndefined();
    }
  });
});
describe("the select region command", () => {
  it("is in the Window group with no default key", () => {
    expect(commandById("select-region")).toMatchObject({ label: "Select region", group: "Window" });
    expect(commandById("select-region").binding).toBeUndefined();
  });
});
describe("the Changes panel's commands", () => {
  it("the palette lists the three Changes commands with no binding", () => {
    expect(commandById("changes-refresh")).toMatchObject({ label: "Refresh changes", group: "Window" });
    expect(commandById("changes-review")).toMatchObject({ label: "Ask the agent to review", group: "Window" });
    expect(commandById("changes-send")).toMatchObject({ label: "Send comments", group: "Window" });
    for (const id of ["changes-refresh", "changes-review", "changes-send"]) expect(commandById(id).binding).toBeUndefined();
  });
});
describe("the pull request commands", () => {
  it("maps the four palette commands, in the Window group with no key", () => {
    expect(commandById("changes-create-pull")).toMatchObject({ label: "Create pull request…", group: "Window" });
    expect(commandById("changes-push")).toMatchObject({ label: "Push commits", group: "Window" });
    expect(commandById("changes-merge")).toMatchObject({ label: "Merge pull request…", group: "Window" });
    expect(commandById("changes-open-pull")).toMatchObject({ label: "Open the pull request on GitHub", group: "Window" });
    for (const id of ["changes-create-pull", "changes-push", "changes-merge", "changes-open-pull"]) expect(commandById(id).binding).toBeUndefined();
  });
  it("lists the two commands for GitHub's review comments, in the Window group with no key", () => {
    expect(commandById("changes-next-comment")).toMatchObject({ label: "Go to the next GitHub comment", group: "Window" });
    expect(commandById("changes-add-comments")).toMatchObject({ label: "Add unresolved GitHub comments to send", group: "Window" });
    for (const id of ["changes-next-comment", "changes-add-comments"]) expect(commandById(id).binding).toBeUndefined();
  });
});
describe("the text tab's commands", () => {
  it("are_in_the_window_group_with_the_plans_names_and_no_default_key", () => {
    expect(commandById("pane-save")).toMatchObject({ label: "Save file", group: "Window" });
    expect(commandById("pane-undo-save")).toMatchObject({ label: "Undo last save", group: "Window" });
    expect(commandById("pane-go-to-line")).toMatchObject({ label: "Go to line…", group: "Window" });
    expect(commandById("pane-word-wrap")).toMatchObject({ label: "Word wrap", group: "Window" });
    expect(commandById("pane-next-conflict")).toMatchObject({ label: "Next conflict", group: "Window" });
    expect(commandById("pane-previous-conflict")).toMatchObject({ label: "Previous conflict", group: "Window" });
    for (const id of ["pane-save", "pane-undo-save", "pane-go-to-line", "pane-word-wrap", "pane-next-conflict", "pane-previous-conflict"]) expect(commandById(id).binding).toBeUndefined();
  });
});
describe("the PDF tab's commands", () => {
  it("are_in_the_window_group_with_the_plans_names_and_no_key", () => {
    expect(commandById("pane-pdf-find")).toMatchObject({ label: "Find in PDF", group: "Window" });
    expect(commandById("pane-pdf-outline")).toMatchObject({ label: "Show PDF outline", group: "Window" });
    expect(commandById("pane-pdf-pages")).toMatchObject({ label: "Show PDF pages", group: "Window" });
    expect(commandById("pane-pdf-notes")).toMatchObject({ label: "Show PDF notes", group: "Window" });
    for (const id of ["pane-pdf-find", "pane-pdf-outline", "pane-pdf-pages", "pane-pdf-notes"]) expect(commandById(id).binding).toBeUndefined();
  });
});

describe("the Changes panel's key", () => {
  it("Changes is Ctrl+Shift+H and ⌘⇧H", () => {
    const b = commandById("changes-panel").binding!;
    expect(shortcutLabel(b, "windows")).toBe("Ctrl+Shift+H");
    expect(shortcutLabel(b, "linux")).toBe("Ctrl+Shift+H");
    expect(shortcutLabel(b, "mac")).toBe("⌘⇧H");
  });
  it("⌘⇧H conflicts with nothing and no reserved chord", () => {
    const b = commandById("changes-panel").binding!;
    for (const os of ["mac", "windows", "linux"] as const) {
      expect(reservedReason(b, os)).toBeNull();
      for (const c of COMMANDS) if (c.id !== "changes-panel" && c.binding) expect(bindingConflicts(b, c.binding, os), `${c.id} on ${os}`).toBe(false);
    }
  });
  it("matches ⌘⇧H on a Mac and Ctrl+Shift+H elsewhere, and not ⌘H", () => {
    const e = (o: Partial<KeyEventLike>): KeyEventLike => ({ code: "KeyH", ctrlKey: false, shiftKey: false, altKey: false, metaKey: false, ...o });
    expect(findCommand(e({ metaKey: true, shiftKey: true }), "mac")?.id).toBe("changes-panel");
    expect(findCommand(e({ metaKey: true }), "mac")).toBeUndefined();
    expect(findCommand(e({ ctrlKey: true, shiftKey: true }), "windows")?.id).toBe("changes-panel");
  });
});
