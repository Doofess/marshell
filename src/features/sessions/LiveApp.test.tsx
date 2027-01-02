import { readFileSync } from "node:fs";
import { join } from "node:path";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Endpoint } from "../../generated/Endpoint";
import type { SessionInfo } from "../../generated/SessionInfo";
import type { PaneView } from "../../generated/PaneView";
import type { ResumePlan } from "../../generated/ResumePlan";
import type { Task } from "../../generated/Task";
import { EmptyBrowser } from "../pane/EmptyBrowser";
import { EmptyFiles } from "../pane/EmptyFiles";
import { PanelStack } from "../pane/PanelStack";
import { PANEL_LABEL, activeIn, panelTabs, stackOf, stackPanels, type PanelId } from "../pane/panels";
import { PANE_NOT_WITH_HISTORY, paneBody, paneToggleOutcome } from "../pane/paneCommands";
import { SidePane } from "../pane/SidePane";
import { paneReducer, recentFor } from "../pane/paneState";
import { FIXTURES } from "../sidebar/fixtures";
import { ADDRESS_BOX } from "../browser/address";
import { UrlBar } from "../browser/UrlBar";
import { NOT_A_TASK, changesFor, isTextBox, keepsOwnKeys, keyBlocked, markTasks, missingTask, paletteHidden, resolveTarget, reviewAgentName, reviewKeyDown, reviewTarget, taskListFailed, taskRefresher } from "../tasks/reviewOpen";
import { ApiError } from "../../lib/api/client";
import type { RowModel } from "../sidebar/types";
import { CloseBar } from "./CloseBar";
import { SessionActions, agentLabel, closeBarText, needsCloseConfirm, TOAST_MS } from "./sessionActions";
import { Toast } from "./Toast";

const ep: Endpoint = { port: 1, token: "t", platform: "windows" };
const info = (n: number, patch: Partial<SessionInfo> = {}): SessionInfo => ({
  tab_id: `t${n}`,
  name: `Shell ${n}`,
  agent: null,
  profile_id: "pwsh",
  cwd: "C:\\dev\\my-app",
  project: "C:\\dev\\my-app",
  subfolder: "",
  mode: null,
  state: { kind: "running" },
  command: { kind: "unknown" },
  paused: false,
  elevated: false,
  foreground: null,
  live: null,
  activity: null,
  status_note: null,
  muted: false,
  attention: null,
  stuck: null,
  ...patch,
});
const claude = (n: number, patch: Partial<SessionInfo> = {}) => info(n, { name: "Claude Code", agent: "claude", harness: "claude", ...patch });

const plan: ResumePlan = { start: { kind: "harness", harness: "claude", command: "claude --continue", form: "continue_last" } };
const plans = () => ({ resumePlan: vi.fn(async () => ({ ok: true as const, plan })), recheckPlan: vi.fn() });

function setup(infos: SessionInfo[], selectedId: string | undefined = infos[0]?.tab_id) {
  const api = {
    close: vi.fn(async () => {}),
    reopen: vi.fn(async () => ({ tab_id: "new" })),
    rename: vi.fn(async () => {}),
    reorder: vi.fn(async () => {}),
    resume: vi.fn(async (): Promise<{ ok: true } | { ok: false; reason: string }> => ({ ok: true })),
    restart: vi.fn(async (): Promise<{ ok: true }> => ({ ok: true })),
    pause: vi.fn(async (): Promise<{ ok: true }> => ({ ok: true })),
    cont: vi.fn(async (): Promise<{ ok: true }> => ({ ok: true })),
    ...plans(),
  };
  const select = vi.fn();
  const actions = new SessionActions({ api, context: () => ({ endpoint: ep, infos, selectedId }), select });
  return { api, select, actions };
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("LiveApp: close", () => {
  it("close shell asks nothing and offers reopen", async () => {
    const { api, actions } = setup([info(1), info(2)]);
    await actions.requestClose();
    expect(actions.getState().closing).toBeNull();
    expect(api.close).toHaveBeenCalledWith(ep, "t1");
    expect(actions.getState().toast).toMatchObject({ text: "Closed Shell 1.", reopenId: "t1" });
    // The toast goes after 10 seconds.
    vi.advanceTimersByTime(TOAST_MS - 1);
    expect(actions.getState().toast).not.toBeNull();
    vi.advanceTimersByTime(1);
    expect(actions.getState().toast).toBeNull();
  });

  it("closes an exited agent session at once too", async () => {
    const { api, actions } = setup([claude(1, { state: { kind: "exited", code: 0 } })]);
    await actions.requestClose();
    expect(api.close).toHaveBeenCalledWith(ep, "t1");
    expect(actions.getState().closing).toBeNull();
  });

  it("close agent shows bar with cancel focused", async () => {
    const { api, actions } = setup([claude(1)]);
    await actions.requestClose();
    expect(api.close).not.toHaveBeenCalled();
    expect(actions.getState().closing).toBe("t1");
    const text = closeBarText(claude(1));
    expect(text).toBe("Claude Code may be mid-task in my-app.");
    const h = renderToStaticMarkup(<CloseBar text={text} onCancel={() => {}} onCloseNow={() => {}} />);
    expect(h).toContain('role="alert"');
    expect(h).toContain(text);
    // Cancel is the first control and the one marked to take focus; Close now is not.
    expect(h).toMatch(/<button[^>]*data-initial-focus[^>]*>Cancel<\/button>/);
    expect(h).not.toMatch(/data-initial-focus[^>]*>Close now/);
    expect(h.indexOf("Cancel")).toBeLessThan(h.indexOf("Close now"));
  });

  it("names Codex and Antigravity by their display names", () => {
    expect(closeBarText(info(1, { agent: "codex", harness: "codex", cwd: "/home/me/api/" }))).toBe("Codex may be mid-task in api.");
    expect(closeBarText(info(1, { agent: "antigravity", harness: "antigravity" }))).toBe("Antigravity may be mid-task in my-app.");
  });

  it("names an agent for a sentence: the harness's own name, the mark's name, or the id", () => {
    expect(agentLabel("claude")).toBe("Claude Code");
    expect(agentLabel("copilot")).toBe("Copilot CLI");
    expect(agentLabel("cursor")).toBe("Cursor CLI");
    expect(agentLabel("grok")).toBe("Grok Build");
    expect(agentLabel("aider")).toBe("Aider");
    expect(agentLabel("my-cli")).toBe("my-cli");
  });

  it("only a running agent session asks", () => {
    expect(needsCloseConfirm(claude(1))).toBe(true);
    expect(needsCloseConfirm(claude(1, { state: { kind: "exited", code: 1 } }))).toBe(false);
    expect(needsCloseConfirm(info(1))).toBe(false);
  });

  it("Close now closes the session, and Ctrl+Shift+W again while the bar is up does not", async () => {
    const { api, actions } = setup([claude(1)]);
    await actions.requestClose();
    await actions.requestClose();
    expect(api.close).not.toHaveBeenCalled();
    await actions.confirmClose();
    expect(api.close).toHaveBeenCalledTimes(1);
    expect(actions.getState().closing).toBeNull();
    expect(actions.getState().toast?.reopenId).toBe("t1");
  });

  it("escape on close bar keeps the session", async () => {
    const { api, actions } = setup([claude(1)]);
    await actions.requestClose();
    const before = actions.getState().focusToken;
    actions.cancelClose();
    expect(actions.getState().closing).toBeNull();
    expect(api.close).not.toHaveBeenCalled();
    // Focus goes back to the terminal.
    expect(actions.getState().focusToken).toBe(before + 1);
  });

  it("tells the person when the core refuses to close", async () => {
    const { api, actions } = setup([info(1)]);
    api.close.mockRejectedValueOnce(new ApiError(500, "boom"));
    await actions.requestClose();
    expect(actions.getState().toast).toMatchObject({ text: "Couldn't close Shell 1." });
    expect(actions.getState().toast?.reopenId).toBeUndefined();
  });
});

describe("LiveApp: reopen", () => {
  it("the toast's Reopen reopens that tab and clears the toast", async () => {
    const { api, actions } = setup([info(1)]);
    await actions.requestClose();
    await actions.reopenFromToast();
    expect(api.reopen).toHaveBeenCalledWith(ep, "t1", undefined);
    expect(actions.getState().toast).toBeNull();
  });

  it("Ctrl+Shift+Alt+T reopens the most recent, with no id", async () => {
    const { api, actions } = setup([info(1)]);
    await actions.reopenLast();
    expect(api.reopen).toHaveBeenCalledTimes(1);
    expect(api.reopen.mock.calls[0]).toEqual([ep, undefined, undefined]);
    expect(actions.getState().toast).toBeNull();
  });

  it("reopen with nothing closed says so", async () => {
    const { api, actions } = setup([info(1)]);
    api.reopen.mockRejectedValueOnce(new ApiError(404, "nothing to reopen"));
    await actions.reopenLast();
    expect(actions.getState().toast).toMatchObject({ text: "Nothing to reopen." });
    expect(actions.getState().toast?.reopenId).toBeUndefined();
  });

  it("says why when reopening fails for another reason", async () => {
    const { api, actions } = setup([info(1)]);
    api.reopen.mockRejectedValueOnce(new ApiError(500, "no such folder"));
    await actions.reopenLast();
    expect(actions.getState().toast?.text).toBe("Couldn't reopen the terminal: no such folder");
  });
});

describe("LiveApp: go to terminal", () => {
  it("goes to a terminal by its tab id, whatever its place in the list", () => {
    const { select, actions } = setup([info(4), info(3), info(1)]);
    actions.handle({ kind: "goto", tab: "t3" });
    expect(select).toHaveBeenCalledWith("t3");
  });

  it("does nothing when no terminal has that tab id", () => {
    const { select, actions } = setup([info(1), info(3)]);
    actions.handle({ kind: "goto", tab: "t2" });
    expect(select).not.toHaveBeenCalled();
  });
});

describe("LiveApp: rename and reorder", () => {
  it("F2 starts renaming the selected session", () => {
    const { actions } = setup([info(1), info(2)], "t2");
    actions.handle({ kind: "rename" });
    expect(actions.getState().renaming).toBe("t2");
  });

  it("F2 with nothing selected does nothing", () => {
    const { actions } = setup([], undefined);
    actions.handle({ kind: "rename" });
    expect(actions.getState().renaming).toBeNull();
  });

  it("a committed name goes to the core and ends the edit", async () => {
    const { api, actions } = setup([info(1)]);
    actions.startRename();
    await actions.commitRename("t1", "api work");
    expect(api.rename).toHaveBeenCalledWith(ep, "t1", "api work");
    expect(actions.getState().renaming).toBeNull();
  });

  it("cancelling a rename sends nothing; blur does not take focus back from where the person clicked", () => {
    const { api, actions } = setup([info(1)]);
    actions.startRename();
    const before = actions.getState().focusToken;
    actions.cancelRename({ refocus: false });
    expect(actions.getState().renaming).toBeNull();
    expect(actions.getState().focusToken).toBe(before);
    actions.startRename();
    actions.cancelRename();
    expect(actions.getState().focusToken).toBe(before + 1);
    expect(api.rename).not.toHaveBeenCalled();
  });

  it("says so when the core refuses a name", async () => {
    const { api, actions } = setup([info(1)]);
    api.rename.mockRejectedValueOnce(new ApiError(400, "name too long"));
    await actions.commitRename("t1", "x");
    expect(actions.getState().toast?.text).toBe("Couldn't rename the terminal: name too long");
  });

  it("Alt+Shift+arrow sends the new order and changes nothing on screen by itself", async () => {
    const { api, actions } = setup([info(1), info(2), info(3)], "t2");
    actions.handle({ kind: "move", by: -1 });
    expect(api.reorder).toHaveBeenCalledWith(ep, ["t2", "t1", "t3"]);
  });

  it("while grouped, Alt+Shift+arrow moves a session only inside its project and sends the displayed order", () => {
    const infos = [info(1), info(2), info(3), info(4)];
    const groupedRows = [{ id: "t1", project: "a", projectKey: "a" }, { id: "t2", project: "b", projectKey: "b" }, { id: "t3", project: "a", projectKey: "a" }, { id: "t4", project: "b", projectKey: "b" }] as RowModel[];
    const api = { close: vi.fn(async () => {}), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(async () => {}), resume: vi.fn(), restart: vi.fn(), pause: vi.fn(), cont: vi.fn() };
    let selectedId = "t3";
    const actions = new SessionActions({ api, context: () => ({ endpoint: ep, infos, selectedId, groupedRows }), select: vi.fn() });
    actions.handle({ kind: "move", by: -1 });
    expect(api.reorder).toHaveBeenCalledWith(ep, ["t3", "t1", "t2", "t4"]);
    // The group edge: t3 is last of a (displayed t1, t3, t2, t4), so down goes nowhere, and t2 cannot move up into a.
    api.reorder.mockClear();
    actions.handle({ kind: "move", by: 1 });
    selectedId = "t2";
    actions.handle({ kind: "move", by: -1 });
    expect(api.reorder).not.toHaveBeenCalled();
  });

  it("does not send a move past the end of the list", () => {
    const { api, actions } = setup([info(1), info(2)], "t1");
    actions.handle({ kind: "move", by: -1 });
    expect(api.reorder).not.toHaveBeenCalled();
  });

  it("a drag sends the dropped order", () => {
    const { api, actions } = setup([info(1), info(2)]);
    actions.reorder(["t2", "t1"]);
    expect(api.reorder).toHaveBeenCalledWith(ep, ["t2", "t1"]);
  });
});

describe("LiveApp: fix round 1", () => {
  const deferred = () => {
    let resolve!: () => void;
    const promise = new Promise<void>((res) => (resolve = res));
    return { promise, resolve };
  };

  it("Close now hands focus back to the terminal", async () => {
    const { actions } = setup([claude(1)]);
    await actions.requestClose();
    const before = actions.getState().focusToken;
    await actions.confirmClose();
    expect(actions.getState().closing).toBeNull();
    expect(actions.getState().focusToken).toBeGreaterThan(before);
  });

  it("Close now hands focus back even when the close fails", async () => {
    const { api, actions } = setup([claude(1)]);
    api.close.mockRejectedValueOnce(new Error("gone"));
    await actions.requestClose();
    const before = actions.getState().focusToken;
    await actions.confirmClose();
    expect(actions.getState().toast?.text).toBe("Couldn't close Claude Code.");
    expect(actions.getState().focusToken).toBeGreaterThan(before);
  });

  it("a second close press while the first is in flight does nothing", async () => {
    const { api, actions } = setup([info(1), info(2)]);
    const slow = deferred();
    api.close.mockReturnValueOnce(slow.promise);
    const first = actions.requestClose();
    await actions.requestClose();
    expect(api.close).toHaveBeenCalledTimes(1);
    slow.resolve();
    await first;
    expect(actions.getState().toast).toMatchObject({ text: "Closed Shell 1." });
  });

  it("Close now is not sent twice for a tab already being closed", async () => {
    const { api, actions } = setup([claude(1)]);
    await actions.requestClose();
    const slow = deferred();
    api.close.mockReturnValueOnce(slow.promise);
    const first = actions.confirmClose();
    await actions.requestClose();
    expect(api.close).toHaveBeenCalledTimes(1);
    slow.resolve();
    await first;
  });

  it("a tab can be closed again after a failed close", async () => {
    const { api, actions } = setup([info(1)]);
    api.close.mockRejectedValueOnce(new Error("busy"));
    await actions.requestClose();
    await actions.requestClose();
    expect(api.close).toHaveBeenCalledTimes(2);
  });

  it("F2 does nothing when the sidebar is not expanded, so no rename box is left pending", () => {
    const infos = [info(1)];
    const api = { close: vi.fn(async () => {}), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(), restart: vi.fn(), pause: vi.fn(), cont: vi.fn(), ...plans() };
    const actions = new SessionActions({ api, context: () => ({ endpoint: ep, infos, selectedId: "t1", sidebarExpanded: false }), select: vi.fn() });
    actions.startRename();
    expect(actions.getState().renaming).toBeNull();
  });
});

describe("LiveApp: resume", () => {
  const ended = (n: number, patch: Partial<SessionInfo> = {}) => claude(n, { state: { kind: "ended" }, ...patch });
  const deferred = <T,>() => {
    let resolve!: (value: T) => void;
    const promise = new Promise<T>((res) => (resolve = res));
    return { promise, resolve };
  };

  it("sends the last measured size and says Resumed", async () => {
    const infos = [ended(1)];
    const api = { close: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(async (): Promise<{ ok: true }> => ({ ok: true })), restart: vi.fn(), pause: vi.fn(), cont: vi.fn(), ...plans() };
    const actions = new SessionActions({ api, context: () => ({ endpoint: ep, infos, selectedId: "t1" }), select: vi.fn(), size: () => ({ cols: 90, rows: 24 }) });
    await actions.resume("t1");
    expect(api.resume).toHaveBeenCalledWith(ep, "t1", { cols: 90, rows: 24 }, plan);
    expect(actions.getState().toast).toMatchObject({ text: "Resumed" });
    expect(actions.getState().toast?.reopenId).toBeUndefined();
  });

  it("a refused resume announces the reason", async () => {
    const { api, actions } = setup([ended(1)]);
    api.resume.mockResolvedValueOnce({ ok: false, reason: "Claude Code isn't installed or isn't on PATH." });
    await actions.resume("t1");
    // The window's announcer says the toast's text; the reason is the core's own words.
    expect(actions.getState().toast).toMatchObject({ text: "Claude Code isn't installed or isn't on PATH." });
    expect(actions.getState().resuming).toEqual([]);
    expect(actions.getState().resumed).toEqual({});
  });

  it("a failed request says so, and the tab can be resumed again", async () => {
    const { api, actions } = setup([ended(1)]);
    api.resume.mockRejectedValueOnce(new ApiError(500, "boom"));
    await actions.resume("t1");
    expect(actions.getState().toast?.text).toMatch(/^Couldn't resume the session/);
    await actions.resume("t1");
    expect(api.resume).toHaveBeenCalledTimes(2);
  });

  it("is sent once for a tab already being resumed, and a second press shows no error", async () => {
    const { api, actions } = setup([ended(1)]);
    const slow = deferred<{ ok: true }>();
    api.resume.mockReturnValueOnce(slow.promise);
    // As from the bar, whose plan is already in: the request goes out on the first press.
    await actions.loadResumePlan("t1");
    const first = actions.resume("t1");
    await actions.resume("t1");
    expect(api.resume).toHaveBeenCalledTimes(1);
    expect(actions.getState().toast).toBeNull();
    slow.resolve({ ok: true });
    await first;
    expect(actions.getState().toast).toMatchObject({ text: "Resumed" });
  });

  it("lets the terminal attach only once the response is back: the core announces Running before the session exists", async () => {
    const { api, actions } = setup([ended(1)]);
    const slow = deferred<{ ok: true }>();
    api.resume.mockReturnValueOnce(slow.promise);
    const pending = actions.resume("t1");
    // While the request is out, the tab is held back and its terminal key has not moved.
    expect(actions.getState().resuming).toEqual(["t1"]);
    expect(actions.getState().resumed.t1 ?? 0).toBe(0);
    slow.resolve({ ok: true });
    await pending;
    // One state change both frees the tab and moves its key, so the terminal never mounts in between.
    expect(actions.getState().resuming).toEqual([]);
    expect(actions.getState().resumed.t1).toBe(1);
  });

  it("does nothing for a session that is running or gone", async () => {
    const { api, actions } = setup([claude(1)]);
    await actions.resume("t1");
    await actions.resume("nope");
    expect(api.resume).not.toHaveBeenCalled();
  });

  it.each([
    ["a plain tab", {}],
    ["an administrator tab", { elevated: true }],
  ])("does nothing for %s whose harness exited while its shell runs: no request, no tab brought up, no toast (#606)", async (_name, patch) => {
    const { api, actions, select } = setup([claude(1, { ...patch, harness: undefined }), info(2)], "t2");
    await actions.resume("t1");
    await actions.resume("t1", true, true);
    expect([api.resumePlan, api.resume, api.restart, select].flatMap((call) => call.mock.calls)).toEqual([]);
    expect(actions.getState()).toMatchObject({ toast: null, resuming: [] });
  });
});

describe("Toast", () => {
  it("draws the receipt with its own class names", () => {
    expect(renderToStaticMarkup(<Toast text="Closed Shell 1." actionLabel="Reopen" onAction={() => {}} />)).toBe(
      '<div class="window-toast" data-placement="window"><p class="window-toast__text">Closed Shell 1.</p><div class="window-toast__actions"><button type="button" class="window-toast__btn">Reopen</button></div></div>',
    );
  });
  it("shows the text and a Reopen button, and is not a live region (the window's announcer says it)", () => {
    const h = renderToStaticMarkup(<Toast text="Closed Shell 1." actionLabel="Reopen" onAction={() => {}} />);
    expect(h).toContain("Closed Shell 1.");
    expect(h).toContain(">Reopen</button>");
    expect(h).not.toMatch(/role="(status|alert)"|aria-live/);
  });
  it("has no button when there is nothing to do", () => {
    expect(renderToStaticMarkup(<Toast text="Nothing to reopen." />)).not.toContain("<button");
  });
});

const TASK: Task = { id: "k1", name: "fix-login", branch: "stackade/fix-login", base_branch: "main", repo_root: "C:\\dev\\my-app", path: "C:\\dev\\my-app-task", created_ms: 1, folder_missing: false };
const inTask = (n: number, patch: Partial<SessionInfo> = {}) => claude(n, { cwd: "C:\\dev\\my-app-task", ...patch });

/** A key event that records preventDefault, like a real one's defaultPrevented. */
function keydown(init: { code: string; ctrlKey?: boolean; shiftKey?: boolean; metaKey?: boolean; repeat?: boolean }) {
  const e = {
    ctrlKey: false,
    shiftKey: false,
    altKey: false,
    metaKey: false,
    repeat: false,
    ...init,
    defaultPrevented: false,
    preventDefault() {
      e.defaultPrevented = true;
    },
  };
  return e;
}
const CTRL_SHIFT_R = { code: "KeyR", ctrlKey: true, shiftKey: true };

describe("LiveApp: Review this task's changes (Ctrl+Shift+R)", () => {
  const ctx = (infos: SessionInfo[], focusedId: string | undefined, tasks: Task[], blocked = false) => ({ infos, focusedId, tasks, blocked });

  it("opens the sheet for the active session in a task, and prevents the webview's hard reload", () => {
    const e = keydown(CTRL_SHIFT_R);
    const result = reviewKeyDown(e, "windows", ctx([info(1), inTask(2)], "t2", [TASK]));
    expect(result).toEqual({ kind: "open", tabId: "t2", task: TASK });
    expect(e.defaultPrevented).toBe(true);
  });

  it("does nothing for a session that is not a task, says so, and still prevents the hard reload", () => {
    const e = keydown(CTRL_SHIFT_R);
    const result = reviewKeyDown(e, "windows", ctx([info(1), inTask(2)], "t1", [TASK]));
    expect(result).toEqual({ kind: "none", message: "This terminal isn't a task." });
    expect(NOT_A_TASK).toBe("This terminal isn't a task.");
    expect(e.defaultPrevented).toBe(true);
  });

  it("says the same with no session at all", () => {
    expect(reviewTarget([], undefined, [TASK])).toEqual({ kind: "none", message: NOT_A_TASK });
    expect(reviewTarget([info(1)], "gone", [TASK])).toEqual({ kind: "none", message: NOT_A_TASK });
  });

  it("owns the key on every system: Cmd+R on macOS is prevented too", () => {
    const e = keydown({ code: "KeyR", metaKey: true });
    expect(reviewKeyDown(e, "mac", ctx([inTask(1)], "t1", [TASK]))).toMatchObject({ kind: "open" });
    expect(e.defaultPrevented).toBe(true);
  });

  it("is prevented but ignored while something else holds the keys (the launcher, the palette, the sheet, a text box) and on a held key", () => {
    const e = keydown(CTRL_SHIFT_R);
    expect(reviewKeyDown(e, "windows", ctx([inTask(1)], "t1", [TASK], true))).toEqual({ kind: "ignored" });
    expect(e.defaultPrevented).toBe(true);
    const held = keydown({ ...CTRL_SHIFT_R, repeat: true });
    expect(reviewKeyDown(held, "windows", ctx([inTask(1)], "t1", [TASK]))).toEqual({ kind: "ignored" });
    expect(held.defaultPrevented).toBe(true);
  });

  it("leaves every other key alone", () => {
    for (const init of [{ code: "KeyR" }, { code: "KeyR", ctrlKey: true }, { code: "KeyK", ctrlKey: true, shiftKey: true }]) {
      const e = keydown(init);
      expect(reviewKeyDown(e, "windows", ctx([inTask(1)], "t1", [TASK]))).toBeNull();
      expect(e.defaultPrevented).toBe(false);
    }
  });

  it("is blocked by an open launcher, palette, profiles page or review sheet, and by a text box", () => {
    const none = { launcherOpen: false, overlay: null, review: false, inTextBox: false };
    expect(keyBlocked(none)).toBe(false);
    expect(keyBlocked({ ...none, launcherOpen: true })).toBe(true);
    expect(keyBlocked({ ...none, overlay: "palette" })).toBe(true);
    expect(keyBlocked({ ...none, review: true })).toBe(true);
    expect(keyBlocked({ ...none, inTextBox: true })).toBe(true);
  });
});

describe("LiveApp: which sessions are tasks", () => {
  it("marks the rows of sessions that run in a task's folder, and only those", () => {
    const rows = [
      { ...FIXTURES[0]!, id: "t1" },
      { ...FIXTURES[1]!, id: "t2" },
    ];
    const marked = markTasks(rows, [info(1), inTask(2)], [TASK]);
    expect(marked.map((r) => r.task)).toEqual([undefined, true]);
    // A row that is not a task is the very same object, so the sidebar does not redraw it.
    expect(marked[0]).toBe(rows[0]);
    expect(markTasks(rows, [info(1), inTask(2)], [])).toBe(rows);
  });
  it("names the agent only when the harness runs in the task's session now (`harness`, as the core judges it)", () => {
    expect(reviewAgentName(inTask(1, { harness: "claude" }))).toBe("Claude Code");
    // Launched as an agent but back at its shell: the core types nothing into it.
    expect(reviewAgentName(inTask(1, { harness: undefined }))).toBeNull();
    expect(reviewAgentName(inTask(1, { harness: "claude", state: { kind: "exited", code: 0 } }))).toBeNull();
    expect(reviewAgentName(info(1, { cwd: "C:\\dev\\my-app-task" }))).toBeNull();
    expect(reviewAgentName(undefined)).toBeNull();
  });
});

describe("LiveApp: the palette's Review command", () => {
  it("is hidden unless the active session is a task, and Resume is hidden unless it can resume", () => {
    expect(paletteHidden({ resumable: false, isTask: false, missing: true })).toEqual(["resume", "review-task"]);
    expect(paletteHidden({ resumable: false, isTask: true, missing: true })).toEqual(["resume"]);
    expect(paletteHidden({ resumable: true, isTask: false, missing: true })).toEqual(["review-task"]);
    expect(paletteHidden({ resumable: true, isTask: true, missing: true })).toEqual([]);
  });
  it("lists Edit this project's references only when a session is focused", () => {
    expect(paletteHidden({ resumable: true, isTask: true, missing: true, focused: false })).toEqual(["edit-references"]);
    expect(paletteHidden({ resumable: true, isTask: true, missing: true, focused: true })).toEqual([]);
  });
  it("lists only the Mode commands the focused agent offers, as the row menu does", () => {
    const base = { resumable: true, isTask: true, missing: true } as const;
    expect(paletteHidden({ ...base, offered: ["manual", "bypass"] })).toEqual(["mode-plan", "mode-auto-edit", "mode-full-auto"]);
    expect(paletteHidden({ ...base, offered: [] })).toEqual(["mode-manual", "mode-plan", "mode-auto-edit", "mode-full-auto", "mode-bypass"]);
    expect(paletteHidden({ ...base })).toEqual([]);
  });
  it("hides the Mode commands unless the focused session is an agent: a plain shell has no mode to change", () => {
    const modes = ["mode-manual", "mode-plan", "mode-auto-edit", "mode-full-auto", "mode-bypass"];
    expect(paletteHidden({ resumable: true, isTask: true, missing: true, agent: false })).toEqual(modes);
    expect(paletteHidden({ resumable: true, isTask: true, missing: true, agent: true })).toEqual([]);
  });
  it("hides Pause unless the focused session can be paused, and Continue unless it is paused", () => {
    expect(paletteHidden({ resumable: true, isTask: true, missing: true, pausable: false })).toEqual(["pause"]);
    expect(paletteHidden({ resumable: true, isTask: true, missing: true, paused: false })).toEqual(["continue"]);
    expect(paletteHidden({ resumable: true, isTask: true, missing: true, pausable: false, paused: false })).toEqual(["pause", "continue"]);
  });
  it("hides Clean up a missing task unless a task's folder is gone, and gives the same list each time", () => {
    expect(paletteHidden({ resumable: true, isTask: true, missing: false })).toEqual(["clean-up-task"]);
    expect(paletteHidden({ resumable: false, isTask: false, missing: false })).toEqual(["resume", "review-task", "clean-up-task"]);
    expect(paletteHidden({ resumable: false, isTask: true, missing: false })).toBe(paletteHidden({ resumable: false, isTask: true, missing: false }));
  });
});

describe("LiveApp: a task whose folder is gone", () => {
  const gone: Task = { ...TASK, id: "k9", folder_missing: true };
  it("is the one Clean up a missing task opens: the first such task, or none", () => {
    expect(missingTask([TASK, gone, { ...gone, id: "k10" }])).toBe(gone);
    expect(missingTask([TASK])).toBeNull();
    expect(missingTask(null)).toBeNull();
  });
  it("opens without asking for its changes, which can't be read without the folder", async () => {
    const load = vi.fn(async () => ({ files: [], diff: "x", truncated: false, ahead: 1, uncommitted: false }));
    await expect(changesFor(gone, load)).resolves.toEqual({ files: [], diff: "", truncated: false, ahead: 0, uncommitted: false });
    expect(load).not.toHaveBeenCalled();
    await expect(changesFor(TASK, load)).resolves.toMatchObject({ diff: "x" });
  });
});

describe("LiveApp: the task list", () => {
  const other: Task = { ...TASK, id: "k2", branch: "stackade/other" };
  it("asks the core every time it is refreshed (on start, and after every create, merge or remove)", async () => {
    const list = vi.fn(async () => [TASK]);
    const seen: Task[][] = [];
    const refresh = taskRefresher(list, (t) => seen.push(t));
    await refresh();
    await refresh();
    await refresh();
    expect(list).toHaveBeenCalledTimes(3);
    expect(seen).toHaveLength(3);
  });
  it("shows the newest answer: an older, slower one that arrives later is dropped", async () => {
    let slow!: (t: Task[]) => void;
    const answers = [new Promise<Task[]>((r) => (slow = r)), Promise.resolve([other])];
    const seen: Task[][] = [];
    const refresh = taskRefresher(() => answers.shift()!, (t) => seen.push(t));
    const first = refresh();
    await refresh();
    slow([TASK]);
    await first;
    expect(seen).toEqual([[other]]);
  });
  it("keeps the list it has when the core does not answer", async () => {
    const seen: Task[][] = [];
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    await taskRefresher(async () => Promise.reject(new Error("down")), (t) => seen.push(t))();
    expect(seen).toEqual([]);
    warn.mockRestore();
  });
});

describe("LiveApp: the sheet hands the focus to the agent's terminal", () => {
  it("notify shows the receipt as a toast with no action", () => {
    const { actions } = setup([claude(1)]);
    actions.notify("Merged stackade/fix-login into main.");
    expect(actions.getState().toast).toMatchObject({ text: "Merged stackade/fix-login into main." });
    expect(actions.getState().toast?.reopenId).toBeUndefined();
    actions.dispose();
  });
  it("focusTerminal bumps the focus token once", () => {
    const { actions } = setup([claude(1)]);
    const before = actions.getState().focusToken;
    actions.focusTerminal();
    expect(actions.getState().focusToken).toBe(before + 1);
  });
});

describe("LiveApp: what counts as a text box", () => {
  const el = (tagName: string, xterm = false) => ({ tagName, classList: { contains: (c: string) => xterm && c === "xterm-helper-textarea" } });
  it("is an input or a textarea, but not xterm's own hidden textarea (that is the terminal)", () => {
    expect(isTextBox(el("INPUT"))).toBe(true);
    expect(isTextBox(el("TEXTAREA"))).toBe(true);
    expect(isTextBox(el("TEXTAREA", true))).toBe(false);
    expect(isTextBox(el("DIV"))).toBe(false);
    expect(isTextBox(el("BUTTON"))).toBe(false);
    expect(isTextBox(null)).toBe(false);
    expect(isTextBox({})).toBe(false);
  });

  const box = (tagName: string, ...classes: string[]) => ({ tagName, classList: { contains: (c: string) => classes.includes(c) } });
  it("keeps its own keys, so a session shortcut does nothing in the rename box or a launcher field", () => {
    expect(keepsOwnKeys(box("INPUT"))).toBe(true);
    expect(keepsOwnKeys(box("TEXTAREA"))).toBe(true);
    expect(keepsOwnKeys(box("INPUT", "session-row__rename"))).toBe(true);
  });
  it("gives the app's shortcuts up in the browser tab's Address box, as a page does", () => {
    expect(keepsOwnKeys(box("INPUT", ADDRESS_BOX))).toBe(false);
    // Only a box: the class on anything else changes nothing.
    expect(keepsOwnKeys(box("DIV", ADDRESS_BOX))).toBe(false);
    expect(keepsOwnKeys(box("TEXTAREA", "xterm-helper-textarea"))).toBe(false);
    expect(keepsOwnKeys(null)).toBe(false);
  });
  it("leaves a character typed with AltGr in the Address box alone: Windows reports AltGr as Ctrl+Alt, and AltGr+Shift+T types a letter on some layouts", () => {
    expect(keepsOwnKeys(box("INPUT", ADDRESS_BOX), true)).toBe(true);
    expect(keepsOwnKeys(box("INPUT", ADDRESS_BOX), false)).toBe(false);
    expect(keepsOwnKeys(box("INPUT"), true)).toBe(true);
    expect(keepsOwnKeys(box("DIV", ADDRESS_BOX), true)).toBe(false);
  });
  it("is the rule both of the window's key handlers read a text box by", () => {
    const source = readFileSync(join(__dirname, "LiveApp.tsx"), "utf8");
    expect(source).not.toMatch(/\bisTextBox\(/);
    expect(source.split('keepsOwnKeys(e.target as HTMLElement | null, e.getModifierState("AltGraph"))')).toHaveLength(3);
  });
  it("draws the Address box with the class the keys are read by", () => {
    const html = renderToStaticMarkup(<UrlBar page={undefined} onGo={() => {}} onNav={() => {}} onEscape={() => {}} />);
    expect(html).toContain(`class="${ADDRESS_BOX}" aria-label="Address"`);
  });
});

describe("LiveApp: a task list that has not loaded", () => {
  const ctx = (tasks: Task[] | null) => ({ infos: [info(1), inTask(2)], focusedId: "t2", tasks, blocked: false });

  it("is not the same as 'not a task': the review has to load the list first", () => {
    expect(reviewTarget([info(1), inTask(2)], "t2", null)).toEqual({ kind: "load", tabId: "t2" });
    // With no session in focus there is nothing to look up.
    expect(reviewTarget([info(1)], undefined, null)).toEqual({ kind: "none", message: NOT_A_TASK });
  });
  it("still prevents the hard reload on Ctrl+Shift+R, and asks for the list to be loaded", () => {
    const e = keydown(CTRL_SHIFT_R);
    expect(reviewKeyDown(e, "windows", ctx(null))).toEqual({ kind: "load", tabId: "t2" });
    expect(e.defaultPrevented).toBe(true);
  });
  it("marks no row, and the palette's Review stays offered for a session in focus (so choosing it can retry)", () => {
    const rows = [{ ...FIXTURES[0]!, id: "t1" }];
    expect(markTasks(rows, [info(1)], null)).toBe(rows);
    expect(reviewTarget([inTask(2)], "t2", null).kind).not.toBe("none");
  });
  it("reports the core's answer: the list, or why there is none", async () => {
    const seen: Task[][] = [];
    expect(await taskRefresher(async () => [TASK], (t) => seen.push(t))()).toEqual({ kind: "ok", tasks: [TASK] });
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    expect(await taskRefresher(async () => Promise.reject(new ApiError(500, "core is busy")), (t) => seen.push(t))()).toEqual({ kind: "failed", reason: "core is busy" });
    expect(await taskRefresher(async () => Promise.reject(new Error("down")), (t) => seen.push(t))()).toEqual({ kind: "failed", reason: "down" });
    warn.mockRestore();
    expect(seen).toEqual([[TASK]]);
  });
  it("loads the list, then decides: a task opens, anything else says it isn't one", async () => {
    const infos = () => [info(1), inTask(2)];
    const reload = vi.fn(async () => ({ kind: "ok" as const, tasks: [TASK] }));
    expect(await resolveTarget({ kind: "load", tabId: "t2" }, infos, reload)).toEqual({ kind: "open", tabId: "t2", task: TASK });
    expect(await resolveTarget({ kind: "load", tabId: "t1" }, infos, reload)).toEqual({ kind: "none", message: NOT_A_TASK });
    expect(reload).toHaveBeenCalledTimes(2);
  });
  it("says the list could not be loaded, in one sentence with the reason, instead of 'This terminal isn't a task.'", async () => {
    const reload = async () => ({ kind: "failed" as const, reason: "down" });
    const result = await resolveTarget({ kind: "load", tabId: "t2" }, () => [inTask(2)], reload);
    expect(result).toEqual({ kind: "none", message: "Couldn't load the task list. down" });
    expect(taskListFailed("down")).toBe("Couldn't load the task list. down");
  });
  it("leaves an answer that needs no list alone", async () => {
    const reload = vi.fn(async () => ({ kind: "ok" as const, tasks: [] }));
    const open = { kind: "open" as const, tabId: "t2", task: TASK };
    expect(await resolveTarget(open, () => [], reload)).toBe(open);
    expect(reload).not.toHaveBeenCalled();
  });
});

// The harness above has no DOM and does not mount LiveApp, so these two run the decisions LiveApp makes (the pure helpers it calls)
// and render the node it builds from them.
describe("LiveApp: the side pane", () => {
  const closedPane: PaneView = { open: false, width: null, sessions: {}, recent: [] };
  const paneNode = (pane: PaneView, session: string) =>
    renderToStaticMarkup(
      <SidePane panel="files" tabs={[]} activeId={null} plus={{ label: "New tab", menu: true }} expand={{ on: false, others: true }} hideKeys="Ctrl+Shift+Q" onExpand={() => {}} onSelect={() => {}} onClose={() => {}} onMove={() => {}} onHide={() => {}} onPlus={() => {}}>
        {paneBody(pane, session) === "empty" ? <EmptyFiles recent={recentFor(pane, "C:\\dev\\my-app", session)} onOpenFile={() => {}} onBrowse={() => {}} onRecent={() => {}} /> : null}
      </SidePane>,
    );
  it("the title-bar button toggles, and under History says why not", () => {
    expect(paneToggleOutcome(false)).toBe("toggle");
    expect(paneToggleOutcome(true)).toBe("blocked");
    expect(PANE_NOT_WITH_HISTORY).toBe("Close History to show the side pane.");
  });
  it("Ctrl+Shift+Q with no tabs shows the empty pane", () => {
    const next = paneReducer(closedPane, { type: "toggle", session: "t1" });
    expect(paneBody(closedPane, "t1")).toBe("empty");
    expect(next.open).toBe(true);
    const h = paneNode(next, "t1");
    expect(h).toContain("No files open");
    expect(h).toContain("Go to file…");
  });
  it("a session with no tabs shows the empty state while the pane is open", () => {
    const pane = paneReducer(closedPane, { type: "open", session: "t2", project: "C:\\dev\\my-app", target: { path: "C:\\dev\\my-app\\a.md" } });
    expect(pane.open).toBe(true);
    expect(paneBody(pane, "t2")).toBe("tabs");
    expect(paneBody(pane, "t1")).toBe("empty");
    const h = paneNode(pane, "t1");
    expect(h).toContain("No files open");
    expect(h).toContain("Recent in this project");
    expect(h).toContain("a.md");
    expect(h).toContain("Open a file from this project, or drop one here.");
  });
});

describe("LiveApp: the stack of panels", () => {
  const closedPane: PaneView = { open: false, width: null, sessions: {}, recent: [] };
  const withBoth = (): PaneView => {
    let pane = paneReducer(closedPane, { type: "open", session: "t1", project: "p", target: { path: "C:\\p\\a.md" } });
    pane = paneReducer(pane, { type: "openPage", session: "t1", url: "http://localhost:3000/" });
    return pane;
  };
  /** The stack as `LiveApp`'s `renderPanel` composes it: one `SidePane` per panel, with that panel's own tabs. */
  const stackHtml = (pane: PaneView, session: string) => {
    const stack = stackOf(pane, session);
    return renderToStaticMarkup(
      <PanelStack
        panels={stackPanels(stack)}
        weights={stack.weights}
        onWeights={() => {}}
        render={(panel: PanelId) => {
          const st = pane.sessions[session]!;
          return (
            <SidePane
              panel={panel}
              tabs={panelTabs(pane, session, panel).map((t) => ({ id: t.id, title: t.id, path: t.history[t.index]!.path, kind: t.kind === "browser" ? "web" : "text", openedBy: t.opened_by, unseen: t.unseen, unsaved: false }))}
              activeId={activeIn(st, panel)}
              plus={panel === "browser" ? { label: "New tab", menu: false } : { label: "Open a file", menu: true }}
              menu={panel === "browser" ? { label: "Browser menu" } : undefined}
              expand={{ on: stack.expanded === panel, others: stack.shown.length >= 2 }}
              hideKeys="Ctrl+Shift+A"
              onExpand={() => {}}
              onSelect={() => {}}
              onClose={() => {}}
              onMove={() => {}}
              onPlus={() => {}}
              onHide={() => {}}
            >
              <i data-body={panel} />
            </SidePane>
          );
        }}
      />,
    );
  };
  it("the stack draws a section for each panel, Browser first", () => {
    const h = stackHtml(withBoth(), "t1");
    expect(h).toContain(`data-panel="browser"`);
    expect(h).toContain(`data-panel="files"`);
    expect(h.indexOf(`data-panel="browser"`)).toBeLessThan(h.indexOf(`data-panel="files"`));
    expect(h).toContain("Browser menu");
    expect(h).toContain("Open a file");
    expect(h).toContain(PANEL_LABEL.browser);
  });
  it("an expanded panel is drawn alone", () => {
    const pane = paneReducer(withBoth(), { type: "expand", panel: "files", session: "t1" });
    const h = stackHtml(pane, "t1");
    expect(h).toContain(`data-panel="files"`);
    expect(h).not.toContain(`data-panel="browser"`);
  });
  it("an empty Browser panel lists the session's ports", () => {
    const h = renderToStaticMarkup(<EmptyBrowser available ports={[{ port: 3000, url: "http://localhost:3000/" }]} onNewTab={() => {}} onOpenHtml={() => {}} onPort={() => {}} />);
    expect(h).toContain("Local servers");
    expect(h).toContain("localhost:3000");
    expect(renderToStaticMarkup(<EmptyBrowser available ports={[]} onNewTab={() => {}} onOpenHtml={() => {}} onPort={() => {}} />)).not.toContain("Local servers");
  });
});

describe("LiveApp: the Files panel's wiring", () => {
  const source = readFileSync(join(__dirname, "LiveApp.tsx"), "utf8");
  it("draws the Files panel for a session with no tab, whatever its theme", () => {
    expect(source).toContain("<FilesPanel");
    expect(source).not.toMatch(/paneTabs\.tabs\.length > 0 \? resolveTerminalTheme/);
    // The Files panel is drawn for the session, not only when a tab is selected.
    expect(source).toMatch(/panel === "files" && owner\.tabId !== null \? \(\s*<FilesPanel/);
  });
  it("the strip's Files menu opens the Files menu, and a tab's double-click keeps it", () => {
    expect(source).toContain('label: panel === "browser" ? "Browser menu" : "Files menu"');
    expect(source).toContain("onKeep={(id)");
    // A preview tab is drawn in italics and read with ", preview" only when the strip is told (live check 6r-2, finding 1).
    expect(source).toContain("preview: t.preview === true");
    expect(source).toMatch(/<ContextMenu\s+label="Files menu"/);
  });
  it("fills the Changes panel's onSend and onReview and runs its palette commands", () => {
    expect(source).not.toContain("onSend={() => {}}");
    expect(source).not.toContain("onReview={() => {}}");
    expect(source).toContain('case "changes":');
    expect(source).toContain("runSend(");
    expect(source).toContain("runReview(");
  });
  it("runs Show file tree and Collapse all folders from the window's commands", () => {
    expect(source).toContain('case "filesTree":');
    expect(source).toContain('case "filesCollapse":');
    // A mounted panel's tree holds the live state, so the commands go through it (filesCommandSteps) and never hide a panel on screen.
    expect(source).toContain("filesCommandSteps(what, { mounted: panel !== null");
    expect(source).toContain("if (steps.showPanel) togglePanelRef.current(\"files\");");
  });
  it("auto-saves the session on screen's text tabs before another session is selected", () => {
    expect(source).toContain("leavingSession(action, left)");
    expect(source).toMatch(/textTabs\.current\.get\(pageKey\(left, tab\.id\)\)\?\.autoSave\(\)/);
    expect(source).toContain('Pick<PreviewHandle, "text" | "saving" | "autoSave">');
  });
  it("keeps a preview tab on an edit and before a preview open that would replace unsaved text", () => {
    expect(source).toMatch(/if \(dirty && tab\.preview === true\) paneDispatch\(\{ type: "keep"/);
    expect(source).toContain("keepFirst(current,");
  });
  it("gives the Preview the Files settings in the Files panel only", () => {
    expect(source).toContain("previewExtras(panel,");
    expect(source.split("{...extras}")).toHaveLength(2);
  });
  it("pastes a tree's path the way a drop on a terminal does", () => {
    expect(source).toContain("return pasteInto(target.tabId, paths);");
    expect(source).toContain("onPaste={(path) => void pasteInto(owner.tabId!, [path])}");
    // A WSL tab can skip files: only the typed ones are counted, and each skipped one says why (#467).
    expect(source).toContain("skipped = (await pastePaths(ep, tabId, paths))?.skipped ?? [];");
    expect(source).toContain("announce(pasteNotice(paths, skipped, delivery.name));");
    // The path bar starts a file under the home folder at `~` (6r-2 decision 7).
    expect(source).toContain("home={home}");
  });
});

describe("LiveApp: the current directory (#652)", () => {
  const source = readFileSync(join(__dirname, "LiveApp.tsx"), "utf8");
  it("starts Browse…, Open HTML file… and Instructions where the tab is", () => {
    expect(source).toContain("return o.shell ? panelTab?.cwd : startDirOf(stateRef.current.infos.find((i) => i.tab_id === o.key));");
    expect(source.split("pickFile(pickerStartOf(dialogDir())")).toHaveLength(3);
    expect(source).toContain("folder={dialogDir()}");
  });
  it("opens Edit references where the tab is", () => {
    expect(source).toContain('setSettingsCwd(id === "edit-references" ? startDirOf(focusedInfo) : undefined);');
  });
  it("gives the Browser menu's note the harness that runs", () => {
    expect(source).toContain("autoNote: autoOpenNoteOf(focusedInfo, hooks)");
  });
});

describe("LiveApp: collapse through the saved tree", () => {
  it("a collapse through the saved tree announces Collapsed all folders.", () => {
    const source = readFileSync(join(__dirname, "LiveApp.tsx"), "utf8");
    expect(source).toContain("expanded: [] } });\n        announce(COLLAPSED);");
  });
});

describe("LiveApp: tree opens and saves", () => {
  const source = readFileSync(join(__dirname, "LiveApp.tsx"), "utf8");
  it("a tree open works out whether it replaces a preview before the tab-limit check", () => {
    const body = source.slice(source.indexOf("const openFromTree ="));
    expect(body.indexOf("const flag = treeOpen(")).toBeLessThan(body.indexOf("openCheck("));
    expect(body).toContain("flag.preview && current !== undefined && !kept");
  });
  it("a tree save from a session that has closed is dropped", () => {
    expect(source).toContain("stateRef.current.infos.some((i) => i.tab_id === session)");
  });
  it("a file opened by Browse… or a drop is put in front of the narrow tree before the keyboard moves (issue #205)", () => {
    // The keyboard is still in the tree when these open, so the tree would stay up over the file (`treeAfter`).
    const open = source.slice(source.indexOf("const openInPane = "), source.indexOf("const openFromTree = "));
    expect(open).toContain('if (panel === "files") filesPanel.current?.showFile();');
    expect(open.indexOf("showFile()")).toBeLessThan(open.indexOf("focusPane(panel)"));
    const drop = source.slice(source.indexOf("const dropPaths = "), source.indexOf("return pasteInto(target.tabId, paths)"));
    expect(drop).toContain('if (panel === "files") filesPanel.current?.showFile();');
    expect(drop.indexOf("showFile()")).toBeLessThan(drop.indexOf("focusPane(panel)"));
    // The tree's own open has taken the tree down already.
    const fromTree = source.slice(source.indexOf("const openFromTree = "), source.indexOf("const runFilesMenu = "));
    expect(fromTree).not.toContain("showFile");
  });
});

describe("LiveApp: an expanded panel takes the terminal's place", () => {
  const source = readFileSync(join(__dirname, "LiveApp.tsx"), "utf8");
  const body = (name: string) => {
    const start = source.indexOf(`  const ${name} = `);
    expect(start).toBeGreaterThan(-1);
    return source.slice(start, source.indexOf("\n  };", start));
  };
  it("tells the window and both panel frames", () => {
    expect(source).toContain("paneExpanded={stack.expanded !== null}");
    expect(source.split("expand={{ on: stack.expanded === panel, others: stack.shown.length >= 2 }}")).toHaveLength(3);
    expect(source.split('onExpand={() => paneDispatch({ type: "expand", panel, session: owner.key })}')).toHaveLength(3);
    expect(source).not.toContain("onFill=");
  });
  it("a switch that hides the panel under the keyboard ends the expansion, so only a narrow window still covers", () => {
    expect(body("togglePanel")).toContain('[data-pane="cover"]:not([data-expanded])');
  });
  it("a key that leaves the pane for the terminal puts an expanded panel back, and says so", () => {
    const b = body("toTerminalFromPane");
    expect(b).toContain("[data-expanded]");
    expect(b).toContain('"restore"');
    expect(b).toContain('type: "expand"');
    expect(b).toContain("besideAgainText(");
    expect(b).toContain("setTimeout(toOwnerTerminal, 0)");
  });
  it("the cursor's release on the terminal asks [data-expanded] and carries the line in its receipt", () => {
    const at = source.indexOf('case "select-pane"');
    expect(at).toBeGreaterThan(-1);
    const sel = source.slice(at, at + 1800);
    expect(sel).toContain("[data-expanded]");
    expect(sel).toContain("{ restored: panel }");
    // The receipt that follows says it too, as it says a hide.
    expect(source).toContain("`${effect.text}. ${besideAgainText(said.restored)}`");
    expect(source).toContain("receiptWithPaneHidden(effect.text, paneKeys())");
  });
  it("a keyboard left on a covered terminal goes into the expanded panel, however the session was reached", () => {
    // One effect, keyed by the owner and its expansion: no route to a session (its number, the cursor, the palette, the tray) has a rule of its own.
    const helper = body("keyboardIntoExpanded");
    expect(helper).toContain("keyboardLost(document.activeElement, document.body)");
    expect(helper).toContain("focusPane(expanded)");
    // History takes the pane's place: there is no panel to go into.
    expect(helper).toContain('mainViewRef.current !== "sessions"');
    // `focusToken` is every "back to the terminal" (a launcher or a sheet that closed): under an expanded panel that is the panel.
    expect(source).toContain("  }, [owner.key, stack.expanded, view.pane.open, focusToken, focusedId]);");
    // A terminal stays drawn, and takes the keyboard, until the layout's motion ends: the window says when it is covered (live check 6x).
    expect(source).toContain("onTerminalsCovered={keyboardIntoExpanded}");
  });
  it("the cursor's release keeps an expanded panel on the session's own row, and ends it on the terminal", () => {
    const nav = source.slice(source.indexOf('case "select-pane": {'), source.indexOf('case "select-side":'));
    expect(nav).toContain('releaseOutcome({ row: effect.from === "row", inPane, expanded, shellOwner: ownerRef.current.shell })');
    const panel = nav.slice(nav.indexOf('case "panel":'), nav.indexOf('case "leave":'));
    expect(panel).toContain("focusPane(panel)");
    expect(panel).not.toContain("toTerminalFromPane");
    expect(nav.slice(nav.indexOf('case "leave":'))).toContain("toTerminalFromPane(false)");
  });
  it("a tab's terminal asked for from the Sidebar Shell, covered by its expanded panel, sends the keyboard into the panel", () => {
    const at = source.indexOf("tokenSeen.current !== focusToken || sessionSeen.current !== focusedId");
    expect(at).toBeGreaterThan(-1);
    const effect = source.slice(at, source.indexOf("}, [owner.key, stack.expanded, view.pane.open, focusToken, focusedId]);", at));
    expect(effect).toContain("keyboardIntoExpanded(asked && !ownerRef.current.shell && shellTerminalFocused(document));");
    expect(body("keyboardIntoExpanded")).toContain("if (fromShell || keyboardLost(document.activeElement, document.body)) focusPane(expanded);");
    expect(source).not.toContain("enterSession");
  });
});

describe("LiveApp: the shell panel owns the pane", () => {
  const source = readFileSync(join(__dirname, "LiveApp.tsx"), "utf8");
  // A top-level arrow function's text, from its `const` to the `};` that closes it at the component's indent.
  const body = (name: string) => {
    const start = source.indexOf(`  const ${name} = `);
    expect(start).toBeGreaterThan(-1);
    return source.slice(start, source.indexOf("\n  };", start));
  };
  it("picks the owner by the selected tab alone, never by where the keyboard is (#843)", () => {
    expect(source).toContain("const owner = paneOwner({ focusedId, panelTabId: panelTab?.tabId });");
    expect(source).not.toMatch(/focusOwnerOf|ownerPref|setOwnerPref/);
  });
  it("lists the pane owner's folder in the palette's file list, so it works with no session", () => {
    expect(source).toMatch(/<LivePalette [^\n]*tab=\{owner\.tabId\}/);
    expect(source).not.toContain("tab={focusedId ?? null}");
  });
  it("opens a panel folded for lack of room before its terminal takes the keyboard back", () => {
    expect(body("toOwnerTerminal")).toMatch(/if \(shellAutoFolded\(document\)\) setShellForced\(true\);\s*return focusShellTerminal\(document\);/);
  });
  it("leaves the keyboard in the Sidebar Shell when its shortcut hides the side pane (#843)", () => {
    expect(body("paneRun")).toContain("else if (!shellTerminalFocused(document)) setTimeout(toOwnerTerminal, 0);");
  });
  it("with a tab selected, opens nothing for the Sidebar Shell's `stade open` and says why (#843)", () => {
    expect(source).toContain('if (id === panelIdRef.current) return owner.shell ? { key: SHELL_OWNER, project: panelTab?.cwd ?? "" } : "no-pane";');
    expect(source).toContain("if (taken.noPane) actions.notify(SHELL_NO_PANE);");
  });
  it("with a tab selected, opens the Sidebar Shell's web links in the system browser and makes its paths no links (#843)", () => {
    const start = source.indexOf("  const shellTerminal = useMemo(");
    const memo = source.slice(start, source.indexOf("\n  );", start));
    expect(memo).toContain("<PagePaneContext.Provider value={shellHasPane && browserTabs(os) ? pageOpener : null}>");
    expect(memo).toContain("pathLinks={shellHasPane}");
    expect(memo).toContain("shellHasPane, os, pageOpener]");
    expect(source).toContain("const shellHasPane = owner.shell;");
    const terminal = readFileSync(join(__dirname, "../terminal/TerminalView.tsx"), "utf8");
    expect(terminal).toContain("() => pathLinksRef.current");
    expect(terminal).toContain("pathLinksRef.current = pathLinks;");
  });
  it("asks for no shell while the panel shows that the shell didn't start", () => {
    expect(source).toMatch(/\|\| failedFor === endpoint\) return;/);
  });
  it("gives the keyboard back to the owner's terminal, never the session's, from the pane, its commands, a region's add and a typed delivery", () => {
    for (const name of ["toTerminalFromPane", "togglePanel", "paneRun", "addRegion"]) {
      expect(body(name)).toMatch(/toOwnerTerminal/);
      expect(body(name)).not.toContain("actions.focusTerminal()");
    }
    expect(source).toContain("onTyped={() => (owner.shell ? toOwnerTerminal() : focusDelivered(");
  });
});

describe("LiveApp: slice 6y's small faults", () => {
  const source = readFileSync(join(__dirname, "LiveApp.tsx"), "utf8");
  it("a hooks change refreshes the Company pages through settingsRefresh, not companyRefresh", () => {
    const handler = source.match(/onAgentsChanged=\{([^]*?)\}\n/)?.[1] ?? "";
    expect(handler).toContain("refreshSetup()");
    expect(handler).toContain("setSettingsRefresh(");
    expect(handler).not.toContain("setCompanyRefresh(");
    expect(source).toContain("settingsRefresh={settingsRefresh}");
  });
  const openAsSession = source.slice(source.indexOf("const openAsSession"), source.indexOf("useEffect(", source.indexOf("const openAsSession")));
  it("says a failed Open as a session only when the list doesn't show the tab, and a 404 gives the panel a new shell", () => {
    expect(openAsSession).toContain("sayUnlessOpened(() => shellOpened(shellRef.current, stateRef.current.infos, pressed), () => announce(OPEN_AS_SESSION_FAILED));");
    expect(openAsSession.match(/announce\(/g)).toHaveLength(1);
    // Only the shell that was pressed: by the time of the answer the panel may hold the next one (#752).
    expect(openAsSession).toMatch(/404[^]*shellDispatch\(\{ type: "notFound", endpoint, tabId: pressed \}\)/);
  });
  it("changes the panel's shell only through the hand-over's reducer, and takes its next step from handOff.ts (#752)", () => {
    expect(source).toContain("useReducer(shellPanelReducer, NO_SHELL)");
    expect(source).not.toContain("setPanel(");
    expect(source).not.toContain("setAdopted(");
    // The list's own panel shell goes in: it is what ends a wait for a shell that never became a tab.
    expect(source).toMatch(/nextStep\(shell, endpoint, infos, shellPanel\?\.tab_id\)[^]*paneDispatch\(\{ type: "handOver"[^]*shellDispatch\(step\);\s*pick\(id\);/);
  });
  it("keys every page and tab map of the Sidebar Shell's tabs by the one id its pages are under (#752)", () => {
    expect(source).toContain("const pagesId = shellPagesId(shell, endpoint) ?? undefined;");
    expect(source).toContain("shellTabId: pagesId ?? null");
    const calls = source.match(/ownerPageKey\([^()]*\)/g) ?? [];
    expect(calls).toHaveLength(source.split("ownerPageKey(").length - 1);
    expect(calls.filter((call) => !/, pagesId(Ref\.current)?\)$/.test(call))).toEqual([]);
  });
  it("holds back a second press on the same shell only, so a request never answered leaves the next shell's button alive (#752)", () => {
    expect(openAsSession).toContain("adopting.current === panelTab.tabId) return;");
    expect(openAsSession).toContain("if (adopting.current === pressed) adopting.current = null;");
  });
  it("an ended session's Resume bar gets the terminal's keyboard state", () => {
    const at = source.indexOf("keyboard={hasTerminal ? undefined : {");
    expect(at).toBeGreaterThan(0);
    const body = source.slice(at, at + 300);
    expect(body).toContain("selected: focus.autoFocus");
    expect(body).toContain("blocked: focus.focusBlocked");
    expect(body).toContain("token: focusToken");
    expect(body).toContain("visible: shown");
    expect(source).toContain("const focus = terminalFocusProps(");
  });
  it("holds the Hooks off undo offer and gives it to the settings page", () => {
    expect(source).toContain("const [hooksUndo, setHooksUndo] = useState<HooksUndo | null>(null)");
    const element = source.slice(source.indexOf("<LiveSettings"), source.indexOf("onClose={", source.indexOf("<LiveSettings")));
    expect(element).toContain("hooksUndo={hooksUndo}");
    expect(element).toContain("onHooksUndo={setHooksUndo}");
  });
});

describe("LiveApp: Resume that only shows a tab's bar (#541)", () => {
  const source = readFileSync(join(__dirname, "LiveApp.tsx"), "utf8");
  const frame = readFileSync(join(__dirname, "../window/MainWindow.tsx"), "utf8");
  it("holds the row only once a request is out, so the bar's own press gets through", () => {
    const start = source.indexOf("  const startResume = ");
    expect(start).toBeGreaterThan(-1);
    const body = source.slice(start, source.indexOf("\n  );", start));
    const press = body.indexOf("void actions.resume(row.id, acknowledged, fromBar);");
    const hold = body.indexOf("resumeRows.current.set(");
    expect(press).toBeGreaterThan(-1);
    expect(hold).toBeGreaterThan(press);
    expect(body.slice(press, hold)).toContain("actions.getState().resuming.includes(row.id)");
  });
  // No dead end after a press that only shows the bar: the bar that comes up, or stayed up hidden, asks for its own plan.
  it("draws a Resume bar wherever a tab has one, and it asks for its plan on coming up and when the tab stops", () => {
    const bar = source.slice(source.indexOf("function SessionResumeBar("));
    expect(bar.slice(0, bar.indexOf("\n}"))).toMatch(/useEffect\(\(\) => \{\s*if \(!held\) void actions\.loadResumePlan\(info\.tab_id\);\s*\}, \[[^\]]*info\.state\.kind[^\]]*\]\);/);
    const draw = source.slice(source.indexOf("  const renderTerminal = "));
    expect(draw.slice(0, draw.indexOf("\n  );"))).toMatch(/\{bar && info && \(\s*<SessionResumeBar/);
  });
  // #548: the actions decide what a return to the screen means; the bar only says when it may have changed.
  it("shows the actions the bar coming on or off screen", () => {
    const bar = source.slice(source.indexOf("function SessionResumeBar("));
    const body = bar.slice(0, bar.indexOf("\n}"));
    expect(body).toMatch(/useEffect\(\(\) => actions\.seeResumeBar\(info\.tab_id, onScreen, takesKeys\), \[[^\]]*onScreen[^\]]*held[^\]]*takesKeys\]\);/);
    // The window's own rule for who gets the keys, which `renderTerminal` gives the bar only where there is no terminal (#556).
    expect(body).toContain("const takesKeys = props.keyboard && resumeTakesKeyboard(props.keyboard);");
    // After the effect that loads, so the bar is up when the first look comes.
    expect(body.indexOf("actions.seeResumeBar(")).toBeGreaterThan(body.indexOf("actions.loadResumePlan("));
    const draw = source.slice(source.indexOf("  const renderTerminal = "));
    // All three facts go into the one value the effect watches, so a change of any of them runs it.
    expect(draw.slice(0, draw.indexOf("\n  );"))).toContain("onScreen={resumeBarOnScreen({ shown, tabId: row.id, focusedId, terminalsHidden: terminalsHiddenRef.current })}");
  });
  // #559: a press waits for a bar's answer only while its tab offers that Resume, and a bar may never have been drawn.
  it("tells the actions as the tabs change, so a press's wait can end", () => {
    expect(source).toContain("useEffect(() => actions.endPresses(), [actions, infos]);");
  });
  // A bar's own changed sentence goes to the window's announcer, not through the toast or the notice (#548).
  it("gives the actions a way to the window's announcer, past the toast", () => {
    const at = source.indexOf("const actions = useMemo(");
    expect(source.slice(at, source.indexOf("\n", at))).toContain("say: (key, text, turn, atOnce) => void (sayRef.current ? sayRef.current(key, text, turn, atOnce) : turn())");
    expect(source).toContain("sayRef={sayRef}");
    expect(frame).toContain("<SessionAnnouncer row={selected} needsYou={waiting} notice={notice} sayRef={sayRef} />");
  });
  // The bar gives Resume the keys once its own "Check again" brings a plan, so that note is read there and not said (#555).
  it("tells the actions a recheck is the bar's own button", () => {
    expect(source).toContain("onCheckAgain={() => void actions.recheckResumePlan(info.tab_id, true)}");
  });
  // Where a reload moves the keys from "Check again" to Resume, its description says the note and nothing else does (#548).
  it("tells the actions whether the keyboard is on a tab's Check again", () => {
    const at = source.indexOf("const actions = useMemo(");
    expect(source.slice(at, source.indexOf("\n", at))).toContain(`checkAgainHasKeys: (id) => barButtonHasKeys("data-check-again", id)`);
    // Focus already on Resume doesn't move there, so nothing reads a new note (#556): the bar marks its button.
    expect(source.slice(at, source.indexOf("\n", at))).toContain(`resumeHasKeys: (id) => barButtonHasKeys("data-resume", id)`);
    expect(readFileSync(join(__dirname, "ResumeBar.tsx"), "utf8")).toContain("data-resume={row.id}");
    // The focus guard's own list of open popups, which is what would take the keys back from Resume (#555).
    expect(source.slice(at, source.indexOf("\n", at))).toContain("popupHoldsKeys, say: ");
  });
  it("brings a bar into view by selecting the tab and, once drawn, leaving a pane that covers the terminals", () => {
    const at = source.indexOf("const actions = useMemo(");
    const made = source.slice(at, source.indexOf("\n", at));
    expect(made).toContain("reveal: (id) => revealRef.current(id)");
    const start = source.indexOf("  revealRef.current = ");
    expect(start).toBeGreaterThan(-1);
    const body = source.slice(start, source.indexOf("\n  };", start));
    expect(body).toContain("pickRef.current(id);");
    expect(body).toContain(`const covered = () => document.querySelector('[data-pane="cover"]') !== null;`);
    expect(body.indexOf("if (!covered()) return;")).toBeGreaterThan(body.indexOf("setTimeout("));
    expect(body.indexOf("toTerminalFromPaneRef.current();")).toBeGreaterThan(body.indexOf("if (!covered()) return;"));
    expect(source).toContain("toTerminalFromPaneRef.current = toTerminalFromPane;");
  });
  it("lets go of a keyboard in the Sidebar Shell before leaving a covering pane, so the next Enter doesn't go to the shell", () => {
    const start = source.indexOf("  revealRef.current = ");
    const body = source.slice(start, source.indexOf("\n  };", start));
    const letGo = body.indexOf("if (shellTerminalFocused(document) && document.activeElement instanceof HTMLElement) document.activeElement.blur();");
    expect(letGo).toBeGreaterThan(body.indexOf("if (!covered()) return;"));
    expect(body.indexOf("toTerminalFromPaneRef.current();")).toBeGreaterThan(letGo);
  });
  it("tells the actions whether anything hides the terminals, by the rule the view report uses", () => {
    expect(source).toContain("terminalsHiddenRef.current = mainAreaHidden(viewFacts);");
    expect(source).toContain("context: () => ({ ...context.current, terminalsHidden: terminalsHiddenRef.current })");
  });
});

describe("LiveApp: Ask <agent> to fix them", () => {
  const source = readFileSync(join(__dirname, "LiveApp.tsx"), "utf8");
  it("types through askAgentText with the tab's own row, so an administrator tab running a recognised harness is refused, and never through typeText", () => {
    const start = source.indexOf("  const askAgent = ");
    expect(start).toBeGreaterThan(-1);
    const body = source.slice(start, source.indexOf("\n  };", start));
    expect(body).toContain("askAgentText(info, r.tabId, text,");
    expect(body).toContain("stateRef.current.infos.find((i) => i.tab_id === r.tabId)");
    expect(source).not.toContain("typeText(");
  });
});
