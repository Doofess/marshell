import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { commandShortcut } from "../../lib/appShortcuts";
import { PALETTE_SESSIONS } from "../palette/fixtures";
import { LIVE_COMMANDS, LivePalette, escapeCloses } from "./LivePalette";

describe("LivePalette", () => {
  it("lists only commands the window runs", () => {
    const ids = LIVE_COMMANDS.map((c) => c.id);
    for (const id of ["launcher", "close", "reopen", "rename", "move-up", "move-down", "profiles", "appearance", "settings", "resume", "nav-next-pane", "nav-none", "focus-mode", "sidebar", "group-by-project", "copy-recording-path", "pause", "continue"]) expect(ids, id).toContain(id);
    // Every other row would do nothing when chosen. (Resume has no key shortcut; the window runs it from the palette.)
    for (const id of ids) expect(["settings", "profiles", "appearance", "agents", "diagnostics", "notifications", "history-settings", "pause-notifications", "departures", "doctor", "instructions", "nav-next-pane", "resume", "group-by-project", "clean-up-task", "copy-recording-path", "run-script", "stop-script", "edit-references", "pause", "continue", "change-mode", "new-session-admin", "dismiss-typed-notice"].includes(id) || id.startsWith("mode-") || commandShortcut(id) !== null, id).toBe(true);
    for (const id of ["run-script", "stop-script", "edit-references", "pause-notifications", "mode-manual", "mode-plan", "mode-auto-edit", "mode-full-auto", "mode-bypass"]) expect(ids, id).toContain(id);
    expect(ids).toContain("doctor");
    expect(ids).toContain("instructions");
    expect(ids).not.toContain("go-to-session");
    for (const id of ["history", "change-mode"]) expect(ids, id).toContain(id);
  });
  it("offers Settings… in Tools, with no shortcut", () => {
    const h = renderToStaticMarkup(<LivePalette sessions={PALETTE_SESSIONS} os="windows" onRun={() => {}} onClose={() => {}} />);
    expect(h).toContain("Settings…");
    expect(commandShortcut("settings")).toBeNull();
  });
  it("offers the Departures board", () => {
    expect(LIVE_COMMANDS.map((c) => c.id)).toContain("departures");
    const h = renderToStaticMarkup(<LivePalette sessions={PALETTE_SESSIONS} os="windows" onRun={() => {}} onClose={() => {}} />);
    expect(h).toContain("Open Departures board");
  });
  it("offers Resume only when the window does not hide it", () => {
    const show = (hidden?: string[]) => renderToStaticMarkup(<LivePalette sessions={PALETTE_SESSIONS} os="windows" hidden={hidden} onRun={() => {}} onClose={() => {}} />);
    expect(show()).toContain("Resume this session");
    expect(show(["resume"])).not.toContain("Resume this session");
  });
  it("offers dismissing the typing notice from the keyboard, hidden where the window says there is none", () => {
    const show = (hidden?: string[]) => renderToStaticMarkup(<LivePalette sessions={PALETTE_SESSIONS} os="windows" hidden={hidden} onRun={() => {}} onClose={() => {}} />);
    expect(LIVE_COMMANDS.map((c) => c.id)).toContain("dismiss-typed-notice");
    expect(show()).toContain("Dismiss this tab&#x27;s typing notice");
    expect(show(["dismiss-typed-notice"])).not.toContain("Dismiss this tab&#x27;s typing notice");
  });
  it("offers Review this task's changes unless the window hides it (the active session is not a task)", () => {
    const show = (hidden?: string[]) => renderToStaticMarkup(<LivePalette sessions={PALETTE_SESSIONS} os="windows" hidden={hidden} onRun={() => {}} onClose={() => {}} />);
    expect(show()).toContain("Review this task");
    expect(show(["review-task"])).not.toContain("Review this task");
    expect(LIVE_COMMANDS.map((c) => c.id)).toContain("review-task");
  });
  it("offers Next unread and the three Mark commands, each hidden where the window says it would do nothing", () => {
    const show = (hidden?: string[]) => renderToStaticMarkup(<LivePalette sessions={PALETTE_SESSIONS} os="windows" hidden={hidden} onRun={() => {}} onClose={() => {}} />);
    const all = ["next-unread", "mark-unread", "mark-read", "mark-all-read"];
    expect(LIVE_COMMANDS.map((c) => c.id)).toEqual(expect.arrayContaining(all));
    for (const label of ["Go to the oldest unread terminal", "Mark unread", "Mark read", "Mark all terminals read"]) expect(show(), label).toContain(label);
    expect(show(all)).not.toContain("Go to the oldest unread terminal");
    expect(show(all)).not.toContain("Mark all terminals read");
    expect(show(["mark-unread", "mark-all-read"])).toContain("Mark read");
  });
  it("offers Clean up a missing task unless the window hides it (no task's folder is gone)", () => {
    const show = (hidden?: string[]) => renderToStaticMarkup(<LivePalette sessions={PALETTE_SESSIONS} os="windows" hidden={hidden} onRun={() => {}} onClose={() => {}} />);
    expect(show()).toContain("Clean up a missing task…");
    expect(show(["clean-up-task"])).not.toContain("Clean up a missing task");
  });
  it("shows those commands and not the inert ones", () => {
    const h = renderToStaticMarkup(<LivePalette sessions={PALETTE_SESSIONS} os="windows" onRun={() => {}} onClose={() => {}} />);
    expect(h).toContain("Shell profiles");
    expect(h).toContain("New terminal");
    expect(h).toContain("Open Doctor");
    expect(h).toContain("Go to the next terminal or panel");
  });
  it("shows the label the window gives a command, and the keymap's own when it gives none", () => {
    const show = (labels?: Record<string, string>) => renderToStaticMarkup(<LivePalette sessions={PALETTE_SESSIONS} os="windows" labels={labels} onRun={() => {}} onClose={() => {}} />);
    expect(show()).toContain("Collapse sidebar to the rail");
    const h = show({ sidebar: "Expand the sidebar" });
    expect(h).toContain("Expand the sidebar");
    expect(h).not.toContain("Collapse sidebar to the rail");
  });
  it("names the grouping command for what it does next", () => {
    const show = (labels?: Record<string, string>) => renderToStaticMarkup(<LivePalette sessions={PALETTE_SESSIONS} os="windows" labels={labels} onRun={() => {}} onClose={() => {}} />);
    expect(show()).toContain("Group terminals by project");
    const h = show({ "group-by-project": "Stop grouping by project" });
    expect(h).toContain("Stop grouping by project");
    expect(h).not.toContain("Group terminals by project");
  });
});

describe("LivePalette: Esc", () => {
  const press = (key: string) => {
    const calls: string[] = [];
    escapeCloses(() => calls.push("closed"))({ key, preventDefault: () => calls.push("prevented"), stopPropagation: () => calls.push("stopped") });
    return calls;
  };
  it("closes the palette wherever the keys are, before the window hears it", () => {
    expect(press("Escape")).toEqual(["prevented", "stopped", "closed"]);
  });
  it("leaves every other key alone", () => {
    expect(press("ArrowDown")).toEqual([]);
  });
});
