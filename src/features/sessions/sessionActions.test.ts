import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ANNOUNCE_INTERVAL_MS } from "../../components/a11y/announce-policy";
import type { Endpoint } from "../../generated/Endpoint";
import type { ResumePlan } from "../../generated/ResumePlan";
import type { SessionInfo } from "../../generated/SessionInfo";
import { ApiError } from "../../lib/api/client";
import type { ResumePlanAnswer } from "../../lib/api/sessions";
import { fetchSessionCommand } from "./resumeCommand";
import { dispatchPage } from "../browser/pageStore";
import { barButtonHasKeys, resumeTakesKeyboard } from "./ResumeBar";
import { resumeBarOnScreen } from "./resumeState";
import { BYPASS_ACK_TEXT, PAUSE_UNAVAILABLE, RESUME_HOLD_MS, RESUME_KEYS_STAY_MS, SessionActions,TOAST_MS, closeBarText, needsBypassAck, closeBarStale, needsCloseConfirm, pauseBarStale, pauseBarText, reopenBarText, restartBarStale, restartBarText } from "./sessionActions";

const endpoint = { port: 1, token: "t", platform: "windows" } as Endpoint;
const info = (tab_id: string): SessionInfo => ({ tab_id, name: tab_id, agent: null, profile_id: "pwsh", cwd: "C:/x", project: "C:/x", state: { kind: "running" } }) as SessionInfo;

describe("the core's session command", () => {
  const row = { ...info("a"), agent: "claude", mode: "manual" } as SessionInfo;
  it("the restart bar shows the command it was given", async () => {
    const resumeCommand = vi.fn().mockResolvedValue({ ok: true, command: "claude --resume chat-123 --permission-mode plan", form: "by_id" });
    const actions = new SessionActions({
      api: { close: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(), restart: vi.fn(), pause: vi.fn(), cont: vi.fn(), resumeCommand },
      context: () => ({ endpoint, infos: [row], selectedId: "a" }),
      select: vi.fn(),
    });
    expect(actions.askRestart("a", "plan")).toBe(true);
    expect(actions.getState().restarting).toBeNull();
    await vi.waitFor(() => expect(actions.getState().restarting?.command).toBe("claude --resume chat-123 --permission-mode plan"));
    expect(resumeCommand).toHaveBeenCalledWith(endpoint, "a", { for: "restart", mode: "plan" });
    expect(restartBarText(row, "plan", false, false, actions.getState().restarting?.command)).toBe("Restart x · a in Plan? It ends and runs claude --resume chat-123 --permission-mode plan.");
  });
  it("falls back to the local text", async () => {
    const request = vi.fn().mockRejectedValue(new Error("offline"));
    const command = await fetchSessionCommand(endpoint, "a", { for: "restart", mode: "plan" }, request);
    expect(restartBarText(row, "plan", false, false, command)).toBe("Restart x · a in Plan? It ends and runs claude --continue --permission-mode plan.");
  });
  it("falls back to the local text when the core does not answer in time", async () => {
    const request = vi.fn().mockReturnValue(new Promise(() => {}));
    expect(await fetchSessionCommand(endpoint, "a", { for: "restart", mode: "plan" }, request, 20)).toBeUndefined();
  });
  it("an unanswered fetch still opens the restart bar after two seconds", async () => {
    vi.useFakeTimers();
    try {
      const actions = new SessionActions({
        api: { close: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(), restart: vi.fn(), pause: vi.fn(), cont: vi.fn(), resumeCommand: vi.fn().mockReturnValue(new Promise(() => {})) },
        context: () => ({ endpoint, infos: [row], selectedId: "a" }),
        select: vi.fn(),
      });
      actions.askRestart("a", "plan");
      await vi.advanceTimersByTimeAsync(1999);
      expect(actions.getState().restarting).toBeNull();
      await vi.advanceTimersByTimeAsync(1);
      expect(actions.getState().restarting).toEqual({ id: "a", mode: "plan", command: undefined });
    } finally {
      vi.useRealTimers();
    }
  });
  it("a failed fetch still opens the restart bar", async () => {
    const actions = new SessionActions({
      api: { close: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(), restart: vi.fn(), pause: vi.fn(), cont: vi.fn(), resumeCommand: vi.fn().mockRejectedValue(new Error("offline")) },
      context: () => ({ endpoint, infos: [row], selectedId: "a" }),
      select: vi.fn(),
    });
    actions.askRestart("a", "plan");
    await vi.waitFor(() => expect(actions.getState().restarting).toEqual({ id: "a", mode: "plan", command: undefined }));
  });
  it.each(["cancel", "dispose"])("a %s while the command is loading cannot reopen the restart bar", async (action) => {
    let finish!: (answer: { ok: true; command: string; form: "by_id" }) => void;
    const result = new Promise<{ ok: true; command: string; form: "by_id" }>((resolve) => { finish = resolve; });
    const actions = new SessionActions({
      api: { close: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(), restart: vi.fn(), pause: vi.fn(), cont: vi.fn(), resumeCommand: vi.fn().mockReturnValue(result) },
      context: () => ({ endpoint, infos: [row], selectedId: "a" }),
      select: vi.fn(),
    });
    actions.askRestart("a", "plan");
    expect(actions.getState().restartLoading).toBe("a");
    if (action === "cancel") actions.cancelRestart();
    else actions.dispose();
    finish({ ok: true, command: "claude --resume stale", form: "by_id" });
    await result;
    await Promise.resolve();
    expect(actions.getState().restarting).toBeNull();
    expect(actions.getState().restartLoading).toBeNull();
  });
  it("a command from the previous core cannot open the restart bar", async () => {
    let finish!: (answer: { ok: true; command: string; form: "by_id" }) => void;
    const result = new Promise<{ ok: true; command: string; form: "by_id" }>((resolve) => { finish = resolve; });
    let currentEndpoint = endpoint;
    const actions = new SessionActions({
      api: { close: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(), restart: vi.fn(), pause: vi.fn(), cont: vi.fn(), resumeCommand: vi.fn().mockReturnValue(result) },
      context: () => ({ endpoint: currentEndpoint, infos: [row], selectedId: "a" }),
      select: vi.fn(),
    });
    actions.askRestart("a", "plan");
    currentEndpoint = { ...endpoint, port: 2 };
    finish({ ok: true, command: "claude --resume stale", form: "by_id" });
    await result;
    await Promise.resolve();
    expect(actions.getState().restarting).toBeNull();
    expect(actions.getState().restartLoading).toBeNull();
  });
});

describe("reopenBarText", () => {
  const row = { ...info("closed"), number: 3, cwd: "C:/dev/billing", project: "C:/dev/billing", name: "claude", agent: "antigravity", elevated: true } as SessionInfo;
  const detection = { cli: "antigravity", installed: true, configPath: "settings.json", configState: "ok", skipsAll: { setting: "dangerouslySkipPermissions" } } as const;

  it("names the closed row and the setting that makes it Bypass", () => {
    expect(reopenBarText(row, detection)).toBe("Reopen billing · claude as administrator? Antigravity's own dangerouslySkipPermissions setting skips every prompt, so it runs in Bypass.");
  });
  it("explains a pending settings read", () => {
    expect(reopenBarText(row)).toBe("Reopen billing · claude as administrator? StackADE couldn't read Antigravity's settings, so it may skip every prompt.");
  });
  it("explains a failed read even when an older detection says the setting is on", () => {
    expect(reopenBarText(row, detection, true)).toBe("Reopen billing · claude as administrator? StackADE couldn't read Antigravity's settings, so it may skip every prompt.");
  });
  it("keeps the conservative copy when the closed row is unknown", () => {
    expect(reopenBarText(undefined, detection)).toBe("Reopen the closed terminal as administrator? Antigravity may skip every prompt, so this terminal may run in Bypass.");
  });
});

function setup(selectedId: string | undefined) {
  const close = vi.fn().mockResolvedValue(undefined);
  const actions = new SessionActions({
    api: { close, reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(), restart: vi.fn(), pause: vi.fn(), cont: vi.fn() },
    context: () => ({ endpoint, infos: [info("a"), info("b")], selectedId }),
    select: vi.fn(),
  });
  return { actions, close };
}

describe("an explicit tab id", () => {
  it("requestClose closes that session, not the selected one", async () => {
    const { actions, close } = setup("a");
    await actions.requestClose("b");
    expect(close).toHaveBeenCalledWith(endpoint, "b");
  });
  it("startRename renames that session", () => {
    const { actions } = setup("a");
    actions.startRename("b");
    expect(actions.getState().renaming).toBe("b");
  });
  it("a call with no id still acts on the selected session", async () => {
    const { actions, close } = setup("a");
    actions.startRename();
    expect(actions.getState().renaming).toBe("a");
    await actions.requestClose();
    expect(close).toHaveBeenCalledWith(endpoint, "a");
  });
  it("an id that is not a session does nothing", async () => {
    const { actions, close } = setup("a");
    actions.startRename("gone");
    await actions.requestClose("gone");
    expect(actions.getState().renaming).toBeNull();
    expect(close).not.toHaveBeenCalled();
  });
});

describe("restart in another mode", () => {
  const agentInfo = { ...info("a"), number: 3, cwd: "C:/dev/billing", project: "C:/dev/billing", name: "claude", agent: "claude", mode: "plan" } as SessionInfo;
  function restartSetup(restart = vi.fn().mockResolvedValue({ ok: true })) {
    const actions = new SessionActions({
      api: { close: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(), restart, pause: vi.fn(), cont: vi.fn() },
      context: () => ({ endpoint, infos: [agentInfo, info("b")], selectedId: "a" }),
      select: vi.fn(),
      size: () => ({ cols: 100, rows: 40 }),
    });
    return { actions, restart };
  }
  it("askRestart puts the bar up for an agent session and refuses a shell, an unknown tab and the mode it is in", () => {
    const { actions } = restartSetup();
    expect(actions.askRestart("b", "bypass")).toBe(false);
    expect(actions.askRestart("gone", "bypass")).toBe(false);
    expect(actions.askRestart("a", "plan")).toBe(false);
    expect(actions.getState().restarting).toBeNull();
    expect(actions.askRestart("a", "bypass")).toBe(true);
    expect(actions.getState().restarting).toEqual({ id: "a", mode: "bypass" });
  });
  it("confirmRestart sends the mode and size, bumps resumed and hands the focus back", async () => {
    const { actions, restart } = restartSetup();
    actions.askRestart("a", "bypass");
    const before = actions.getState().focusToken;
    await actions.confirmRestart();
    expect(restart).toHaveBeenCalledWith(endpoint, "a", "bypass", { cols: 100, rows: 40 });
    expect(actions.getState().resumed).toEqual({ a: 1 });
    expect(actions.getState().restarting).toBeNull();
    expect(actions.getState().focusToken).toBeGreaterThan(before);
  });
  it("keeps the number of the process a Restart or Resume started, in the change that moves the key, and of none that was refused (#754)", async () => {
    const start = vi.fn().mockResolvedValueOnce({ ok: true, generation: 42 }).mockResolvedValueOnce({ ok: true, generation: 43 }).mockResolvedValue({ ok: false, reason: "No." });
    const resumePlan = vi.fn().mockResolvedValue({ ok: true, plan: { start: { kind: "shell", profile: "PowerShell 7" } } });
    const row = { ...agentInfo };
    const actions = new SessionActions({
      api: { close: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: start, restart: start, pause: vi.fn(), cont: vi.fn(), resumePlan },
      context: () => ({ endpoint, infos: [row], selectedId: "a" }),
      select: vi.fn(),
    });
    const seen: [number | undefined, number | undefined][] = [];
    actions.subscribe(() => seen.push([actions.getState().resumed.a, actions.getState().startedProcess.a]));
    actions.askRestart("a", "bypass");
    await actions.confirmRestart();
    expect(seen.at(-1)).toEqual([1, 42]);
    row.state = { kind: "exited", code: 0 };
    await actions.resume("a");
    expect(actions.getState()).toMatchObject({ resumed: { a: 2 }, startedProcess: { a: 43 } });
    await actions.resume("a");
    expect(actions.getState()).toMatchObject({ resumed: { a: 2 }, startedProcess: { a: 43 } });
    expect(new Set(seen.map(([count, process]) => `${count} ${process}`))).toEqual(new Set(["undefined undefined", "1 42", "2 43"]));
  });
  it("a terminal that reached a later process is made anew for it at once, and not again by the answer that names it (#754)", async () => {
    let answer!: (result: { ok: true; generation: number }) => void;
    const restart = vi.fn().mockReturnValue(new Promise((resolve) => (answer = resolve)));
    const { actions } = restartSetup(restart);
    actions.askRestart("a", "bypass");
    const done = actions.confirmRestart();
    // The connection was down as the Restart went out: the terminal comes back to the new process ahead of the answer.
    actions.reachedProcess("a", 42);
    expect(actions.getState()).toMatchObject({ resumed: { a: 1 }, startedProcess: { a: 42 } });
    answer({ ok: true, generation: 42 });
    await done;
    expect(actions.getState()).toMatchObject({ resumed: { a: 1 }, startedProcess: { a: 42 } });
    // With no answer, or one that failed, it stays the one that is there; a process after that one has its own.
    actions.reachedProcess("a", 42);
    expect(actions.getState().resumed).toEqual({ a: 1 });
    actions.reachedProcess("a", 43);
    expect(actions.getState()).toMatchObject({ resumed: { a: 2 }, startedProcess: { a: 43 } });
  });
  it("the late answer of an earlier start doesn't put the tab back (#754)", async () => {
    const { actions } = restartSetup(vi.fn().mockResolvedValue({ ok: true, generation: 42 }));
    actions.reachedProcess("a", 43);
    actions.askRestart("a", "bypass");
    await actions.confirmRestart();
    expect(actions.getState()).toMatchObject({ resumed: { a: 1 }, startedProcess: { a: 43 } });
  });
  it("a refusal shows the core's reason in the toast and leaves resumed alone", async () => {
    const { actions } = restartSetup(vi.fn().mockResolvedValue({ ok: false, reason: "It is already starting." }));
    actions.askRestart("a", "bypass");
    await actions.confirmRestart();
    expect(actions.getState().toast?.text).toBe("It is already starting.");
    expect(actions.getState().resumed).toEqual({});
  });
  it("a failed request says so", async () => {
    const { actions } = restartSetup(vi.fn().mockRejectedValue(new Error("down")));
    actions.askRestart("a", "bypass");
    await actions.confirmRestart();
    expect(actions.getState().toast?.text).toContain("Couldn't restart the terminal");
    expect(actions.getState().resumed).toEqual({});
  });
  it("cancelRestart closes the bar, sends nothing and returns the focus", () => {
    const { actions, restart } = restartSetup();
    actions.askRestart("a", "bypass");
    const before = actions.getState().focusToken;
    actions.cancelRestart();
    expect(actions.getState().restarting).toBeNull();
    expect(actions.getState().focusToken).toBeGreaterThan(before);
    expect(restart).not.toHaveBeenCalled();
  });
  it("confirmRestart with no bar up does nothing", async () => {
    const { actions, restart } = restartSetup();
    await actions.confirmRestart();
    expect(restart).not.toHaveBeenCalled();
  });
  it("restartBarText names the session, the mode and the command, and warns when it is working", () => {
    expect(restartBarText(agentInfo, "bypass", false)).toBe("Restart billing · claude in Bypass? It ends and runs claude --continue --permission-mode bypassPermissions.");
    expect(restartBarText(agentInfo, "bypass", true)).toBe("Restart billing · claude in Bypass? It ends and runs claude --continue --permission-mode bypassPermissions. Claude Code may be mid-task.");
  });
});

describe("restartBarStale", () => {
  const ids = ["a", "b"];
  it("keeps the bar while its off-screen session is still being shown, before it is focused", () => {
    expect(restartBarStale({ id: "b", closing: null, focusedId: "a", ids, showing: "b" })).toBe(false);
  });
  it("keeps the bar on the focused session", () => {
    expect(restartBarStale({ id: "b", closing: null, focusedId: "b", ids, showing: null })).toBe(false);
  });
  it("drops the bar when the focus moved to another session", () => {
    expect(restartBarStale({ id: "b", closing: null, focusedId: "a", ids, showing: null })).toBe(true);
  });
  it("drops the bar when the session is gone or a close question is up", () => {
    expect(restartBarStale({ id: "c", closing: null, focusedId: "c", ids, showing: "c" })).toBe(true);
    expect(restartBarStale({ id: "b", closing: "b", focusedId: "b", ids, showing: null })).toBe(true);
  });
});

describe("pause and continue", () => {
  const running = { ...info("a"), number: 3, cwd: "C:/dev/billing", project: "C:/dev/billing", name: "claude", paused: false } as SessionInfo;
  const frozen = { ...info("p"), number: 4, name: "api", paused: true } as SessionInfo;
  const ended = { ...info("e"), state: { kind: "ended" }, paused: false } as SessionInfo;
  function pauseSetup(warned: boolean, pause = vi.fn().mockResolvedValue({ ok: true })) {
    const cont = vi.fn().mockResolvedValue({ ok: true });
    const markPauseWarned = vi.fn().mockResolvedValue(undefined);
    const actions = new SessionActions({
      api: { close: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(), restart: vi.fn(), pause, cont },
      context: () => ({ endpoint, infos: [running, frozen, ended], selectedId: "a" }),
      select: vi.fn(),
      settings: { pauseWarned: warned, markPauseWarned },
    });
    return { actions, pause, cont, markPauseWarned };
  }
  const CONFIRM = "Pause billing · claude? It freezes the program and everything it started. Network connections can time out while it's paused.";

  it("the first pause sends nothing and puts the confirm bar up with the exact copy", () => {
    const { actions, pause } = pauseSetup(false);
    expect(actions.pause("a")).toBe("asked");
    expect(pause).not.toHaveBeenCalled();
    expect(actions.getState().pauseBar).toEqual({ id: "a", kind: "confirm" });
    expect(pauseBarText(running)).toBe(CONFIRM);
  });
  it("confirmPause saves pause_warned first, then calls the API, and hands the focus back", async () => {
    const { actions, pause, markPauseWarned } = pauseSetup(false);
    actions.pause("a");
    const before = actions.getState().focusToken;
    await actions.confirmPause();
    expect(markPauseWarned).toHaveBeenCalledTimes(1);
    expect(pause).toHaveBeenCalledWith(endpoint, "a");
    expect(markPauseWarned.mock.invocationCallOrder[0]).toBeLessThan(pause.mock.invocationCallOrder[0]!);
    expect(actions.getState().pauseBar).toBeNull();
    expect(actions.getState().focusToken).toBeGreaterThan(before);
  });
  it("a settings write that fails still pauses: the person confirmed", async () => {
    const { actions, pause, markPauseWarned } = pauseSetup(false);
    markPauseWarned.mockRejectedValue(new Error("down"));
    actions.pause("a");
    await actions.confirmPause();
    expect(pause).toHaveBeenCalledWith(endpoint, "a");
  });
  it("pause after the warning was shown calls the API at once", async () => {
    const { actions, pause } = pauseSetup(true);
    expect(actions.pause("a")).toBe("sent");
    await Promise.resolve();
    expect(pause).toHaveBeenCalledWith(endpoint, "a");
    expect(actions.getState().pauseBar).toBeNull();
  });
  it("pause does nothing for a paused, an ended or an unknown session", () => {
    const { actions, pause } = pauseSetup(true);
    expect(actions.pause("p")).toBeNull();
    expect(actions.pause("e")).toBeNull();
    expect(actions.pause("gone")).toBeNull();
    expect(pause).not.toHaveBeenCalled();
  });
  it("a 409 shows the core's reason in the toast", async () => {
    const { actions } = pauseSetup(true, vi.fn().mockResolvedValue({ ok: false, reason: "Only a running session can be paused." }));
    actions.pause("a");
    await vi.waitFor(() => expect(actions.getState().toast?.text).toBe("Couldn't pause the terminal: Only a running session can be paused."));
  });
  it("cont calls the API for a paused session and shows a refusal", async () => {
    const { actions, cont } = pauseSetup(true);
    await actions.cont("p");
    expect(cont).toHaveBeenCalledWith(endpoint, "p");
    cont.mockResolvedValue({ ok: false, reason: "No." });
    await actions.cont("p");
    expect(actions.getState().toast?.text).toBe("Couldn't continue the terminal: No.");
  });
  it("cont does nothing for a session that is not paused", async () => {
    const { actions, cont } = pauseSetup(true);
    await actions.cont("a");
    expect(cont).not.toHaveBeenCalled();
  });
  it("showPausedBar puts the typing bar up for a paused session only, and Continue on it calls the API", async () => {
    const { actions, cont } = pauseSetup(true);
    actions.showPausedBar("a");
    expect(actions.getState().pauseBar).toBeNull();
    actions.showPausedBar("p");
    expect(actions.getState().pauseBar).toEqual({ id: "p", kind: "typing" });
    await actions.continueFromBar();
    expect(cont).toHaveBeenCalledWith(endpoint, "p");
  });
  it("cancelPause closes the bar, sends nothing, and returns the focus", () => {
    const { actions, pause } = pauseSetup(false);
    actions.pause("a");
    const before = actions.getState().focusToken;
    actions.cancelPause();
    expect(actions.getState().pauseBar).toBeNull();
    expect(actions.getState().focusToken).toBeGreaterThan(before);
    expect(pause).not.toHaveBeenCalled();
  });
  it("one bar at a time: a close question replaces the pause bar, and a pause bar replaces a restart", async () => {
    const agent = { ...running, agent: "claude", harness: "claude", mode: "plan" } as SessionInfo;
    const actions = new SessionActions({
      api: { close: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(), restart: vi.fn(), pause: vi.fn(), cont: vi.fn() },
      context: () => ({ endpoint, infos: [agent], selectedId: "a" }),
      select: vi.fn(),
    });
    actions.pause("a");
    await actions.requestClose("a");
    expect(actions.getState().pauseBar).toBeNull();
    expect(actions.getState().closing).toBe("a");
    actions.pause("a");
    expect(actions.getState().closing).toBeNull();
  });
  it("the typing bar does not replace a question that is already up", () => {
    const agent = { ...running, agent: "claude", mode: "plan" } as SessionInfo;
    const actions = new SessionActions({
      api: { close: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(), restart: vi.fn(), pause: vi.fn(), cont: vi.fn() },
      context: () => ({ endpoint, infos: [agent, frozen], selectedId: "a" }),
      select: vi.fn(),
    });
    actions.askRestart("a", "bypass");
    actions.showPausedBar("p");
    expect(actions.getState().pauseBar).toBeNull();
    actions.cancelRestart();
    actions.pause("a");
    actions.askRestart("a", "bypass");
    expect(actions.getState().pauseBar).toBeNull();
    expect(actions.getState().restarting).not.toBeNull();
  });
  it("pauseBarStale: the session is gone, a close question is up, focus moved, or the snapshot already agrees", () => {
    const base = { id: "a", closing: null, focusedId: "a", ids: ["a"], showing: null };
    expect(pauseBarStale({ ...base, kind: "confirm", paused: false })).toBe(false);
    expect(pauseBarStale({ ...base, kind: "confirm", paused: true })).toBe(true);
    expect(pauseBarStale({ ...base, kind: "typing", paused: true })).toBe(false);
    expect(pauseBarStale({ ...base, kind: "typing", paused: false })).toBe(true);
    expect(pauseBarStale({ ...base, kind: "typing", paused: true, closing: "a" })).toBe(true);
    expect(pauseBarStale({ ...base, kind: "typing", paused: true, ids: [] })).toBe(true);
  });
});

describe("a session running as administrator", () => {
  const resumed: ResumePlan = { start: { kind: "harness", harness: "claude", command: "claude --resume a1", form: "by_id" } };
  const admin = { ...info("a"), number: 3, name: "infra", agent: "claude", mode: "manual", elevated: true } as SessionInfo;
  const plain = { ...admin, tab_id: "p", elevated: false } as SessionInfo;
  function adminSetup(infos: SessionInfo[] = [admin, plain]) {
    const pause = vi.fn().mockResolvedValue({ ok: true });
    const restart = vi.fn().mockResolvedValue({ ok: true });
    const resume = vi.fn().mockResolvedValue({ ok: true });
    const reopen = vi.fn().mockResolvedValue({ tab_id: "n", number: 9 });
    const ask = vi.fn().mockResolvedValue({ tab_id: "n", number: 9 });
    const actions = new SessionActions({
      api: { close: vi.fn(), reopen, rename: vi.fn(), reorder: vi.fn(), resume, restart, pause, cont: vi.fn(), resumePlan: vi.fn().mockResolvedValue({ ok: true, plan: resumed }), recheckPlan: vi.fn() },
      context: () => ({ endpoint, infos, selectedId: "a", detections: [{ cli: "antigravity", installed: false, configPath: "settings.json", configState: "missing" }] }),
      select: vi.fn(),
      settings: { pauseWarned: true, markPauseWarned: vi.fn() },
      ask,
    });
    return { actions, pause, restart, resume, reopen, ask };
  }
  it("pause_is_unavailable_on_an_elevated_row: nothing is asked or sent, and the copy is the core's", () => {
    const { actions, pause } = adminSetup();
    expect(actions.pause("a")).toBeNull();
    expect(actions.getState().pauseBar).toBeNull();
    expect(pause).not.toHaveBeenCalled();
    expect(actions.pause("p")).toBe("sent");
    expect(PAUSE_UNAVAILABLE).toBe("Pause isn't available for a terminal running as administrator.");
  });
  it("bypass_on_an_elevated_row_needs_the_checkbox: the bar asks for it, and Restart does nothing until it is ticked", async () => {
    const { actions, restart, ask } = adminSetup();
    expect(actions.askRestart("a", "bypass")).toBe(true);
    expect(actions.restartNeedsAck()).toBe(true);
    await actions.confirmRestart(false);
    expect(ask).not.toHaveBeenCalled();
    expect(actions.getState().restarting).toEqual({ id: "a", mode: "bypass" });
    await actions.confirmRestart(true);
    // The token API refuses an administrator restart: it goes through the window.
    expect(ask).toHaveBeenCalledWith("elevated_restart", { tabId: "a", req: { mode: "bypass", cols: 120, rows: 30 } });
    expect(restart).not.toHaveBeenCalled();
  });
  it("starting_an_elevated_row_goes_through_the_window: resume and restart use the Tauri commands, a plain row the API", async () => {
    const { actions, resume, restart, ask } = adminSetup([{ ...admin, state: { kind: "ended" } } as SessionInfo, { ...plain, state: { kind: "ended" } } as SessionInfo]);
    // An administrator row starts only on the plan its bar shows (#541).
    await actions.loadResumePlan("a");
    await actions.resume("a");
    expect(ask).toHaveBeenCalledWith("elevated_resume", { tabId: "a", cols: 120, rows: 30, shown: resumed });
    expect(resume).not.toHaveBeenCalled();
    await actions.resume("p");
    expect(resume).toHaveBeenCalledWith(endpoint, "p", { cols: 120, rows: 30 }, resumed);
    expect(ask).toHaveBeenCalledTimes(1);
    actions.askRestart("p", "plan");
    await actions.confirmRestart();
    expect(restart).toHaveBeenCalledWith(endpoint, "p", "plan", { cols: 120, rows: 30 });
    expect(ask).toHaveBeenCalledTimes(1);
  });
  it("reopen_of_a_closed_administrator_row_goes_through_the_window: the API's 409 sends the same reopen to the window", async () => {
    const { actions, reopen, ask } = adminSetup();
    reopen.mockRejectedValueOnce(new ApiError(409, "This session runs as administrator, so only StackADE's own window can start it."));
    await actions.reopenLast();
    expect(ask).toHaveBeenCalledWith("elevated_reopen", { tabId: null });
    expect(actions.getState().toast).toBeNull();
  });
  it("a switch to another mode, or any switch on a plain agent, needs no checkbox", () => {
    const { actions } = adminSetup();
    actions.askRestart("a", "plan");
    expect(actions.restartNeedsAck()).toBe(false);
    actions.askRestart("p", "bypass");
    expect(actions.restartNeedsAck()).toBe(false);
  });
  it("an_instant_switch_to_bypass_on_an_elevated_row_uses_the_bar: also when the CLI's own settings make the effective mode Bypass", () => {
    expect(needsBypassAck(admin, "bypass")).toBe(true);
    expect(needsBypassAck(admin, "plan")).toBe(false);
    expect(needsBypassAck(admin, "manual", true)).toBe(true);
    expect(needsBypassAck(admin, "plan", true)).toBe(true);
    expect(needsBypassAck(plain, "bypass")).toBe(false);
    expect(needsBypassAck({ ...admin, agent: null }, "bypass")).toBe(false);
    expect(BYPASS_ACK_TEXT).toBe("I understand this agent runs as administrator and Bypass lets it run admin commands without asking.");
  });
});

describe("Resume sends what the bar showed", () => {
  const harnessPlan: ResumePlan = { start: { kind: "harness", harness: "claude", command: "claude --resume a1", form: "by_id", mode: "plan" }, directory: "C:\\dev\\billing" };
  const shellPlan: ResumePlan = { start: { kind: "shell", profile: "PowerShell 7" }, directory: "C:\\dev\\billing" };
  const stopped = { ...info("a"), agent: "claude", harness: "claude", mode: "plan", state: { kind: "ended" } } as SessionInfo;

  // Antigravity's settings read as "no skip"; `detected: []` leaves them unread, so it may skip every prompt.
  function planSetup(row: SessionInfo, plan: ResumePlan = harnessPlan, detected = [{ cli: "antigravity", installed: false, configPath: "settings.json", configState: "missing" }] as const, selectedId = "a", terminalsHidden = false) {
    const resume = vi.fn().mockResolvedValue({ ok: true });
    const resumePlan = vi.fn().mockResolvedValue({ ok: true, plan });
    const recheckPlan = vi.fn().mockResolvedValue({ ok: true, plan });
    const ask = vi.fn().mockResolvedValue(undefined);
    // The window puts the tab it is told to in front.
    const select = vi.fn((tabId: string) => void (selectedId = tabId));
    const actions = new SessionActions({
      api: { close: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume, restart: vi.fn(), pause: vi.fn(), cont: vi.fn(), resumePlan, recheckPlan },
      context: () => ({ endpoint, infos: [row], selectedId, terminalsHidden, detections: [...detected] }),
      select,
      ask,
    });
    return { actions, resume, resumePlan, recheckPlan, ask, select };
  }

  it("asks the core for the plan of a tab, a shell tab's included, and keeps it as it came", async () => {
    const { actions, resumePlan } = planSetup({ ...stopped, agent: null, harness: undefined }, shellPlan);
    await actions.loadResumePlan("a");
    expect(resumePlan).toHaveBeenCalledWith(endpoint, "a");
    expect(actions.getState().resumePlans).toEqual({ a: { ok: true, plan: shellPlan } });
  });

  it("sends the shown plan, the very object the route answered, with a stopped tab's Resume", async () => {
    const { actions, resume, resumePlan } = planSetup(stopped);
    await actions.loadResumePlan("a");
    await actions.resume("a");
    expect(resume).toHaveBeenCalledWith(endpoint, "a", { cols: 120, rows: 30 }, harnessPlan);
    expect(resume.mock.lastCall![3]).toBe(harnessPlan);
    expect(resumePlan).toHaveBeenCalledTimes(1);
    expect(actions.getState().resumed).toEqual({ a: 1 });
  });

  it("asks first where no bar holds a plan (the menu, the palette), and sends that answer", async () => {
    const { actions, resume, resumePlan } = planSetup(stopped);
    await actions.resume("a");
    expect(resumePlan).toHaveBeenCalledTimes(1);
    expect(resume).toHaveBeenCalledWith(endpoint, "a", { cols: 120, rows: 30 }, harnessPlan);
  });

  it("sends an administrator tab's shown plan through the window", async () => {
    const { actions, resume, ask } = planSetup({ ...stopped, elevated: true });
    await actions.loadResumePlan("a");
    await actions.resume("a");
    expect(ask).toHaveBeenCalledWith("elevated_resume", { tabId: "a", cols: 120, rows: 30, shown: harnessPlan });
    expect(resume).not.toHaveBeenCalled();
  });

  it("starts nothing where the core has no plan, and says its reason", async () => {
    const { actions, resume, resumePlan } = planSetup(stopped);
    resumePlan.mockResolvedValue({ ok: false, reason: "Its shell profile was removed." });
    await actions.resume("a");
    expect(resume).not.toHaveBeenCalled();
    expect(actions.getState().toast?.text).toBe("Its shell profile was removed.");
    expect(actions.getState().resuming).toEqual([]);
  });

  it("checks again when the bar shows a refusal, the keyboard's way to it, and starts nothing unseen", async () => {
    const { actions, resume, resumePlan, recheckPlan, ask } = planSetup(stopped);
    resumePlan.mockResolvedValue({ ok: false, reason: "Its directory no longer exists: C:\\gone" });
    await actions.loadResumePlan("a");
    await actions.resume("a");
    expect(recheckPlan).toHaveBeenCalledWith(endpoint, "a");
    expect(actions.getState().resumePlans.a).toEqual({ ok: true, plan: harnessPlan });
    expect(actions.getState().toast?.text).toBe("Press Resume to run what the bar shows.");
    expect(resume).not.toHaveBeenCalled();
    expect(ask).not.toHaveBeenCalled();
  });

  it("keeps the core's sentence for a refused click, and asks for the plan again", async () => {
    const { actions, resume, resumePlan } = planSetup(stopped);
    const changed = "The Resume command changed. Check the bar and try again.";
    await actions.loadResumePlan("a");
    resume.mockResolvedValue({ ok: false, reason: changed });
    const fresh = { ...harnessPlan, directory: "C:\\dev\\other" };
    resumePlan.mockResolvedValue({ ok: true, plan: fresh });
    await actions.resume("a");
    expect(actions.getState().toast?.text).toBe(changed);
    expect(actions.getState().resumeRefusals).toEqual({ a: changed });
    await vi.waitFor(() => expect(actions.getState().resumePlans.a).toEqual({ ok: true, plan: fresh }));
  });

  it("holds the tab while a menu's Resume checks again, and frees it after", async () => {
    const { actions, resumePlan, recheckPlan } = planSetup(stopped);
    resumePlan.mockResolvedValue({ ok: false, reason: "Its directory no longer exists: C:\\gone" });
    let finish!: (answer: unknown) => void;
    recheckPlan.mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    await actions.loadResumePlan("a");
    const pending = actions.resume("a");
    expect(actions.getState().resuming).toEqual(["a"]);
    await actions.resume("a");
    expect(recheckPlan).toHaveBeenCalledTimes(1);
    finish({ ok: true, plan: harnessPlan });
    await pending;
    expect(actions.getState().resuming).toEqual([]);
    expect(actions.getState().resumed).toEqual({});
  });

  it("asks for the administrator confirmation by the harness the plan starts, not the one launched", async () => {
    const shellTab = { ...info("a"), agent: null, elevated: true, state: { kind: "ended" } } as SessionInfo;
    const antigravity: ResumePlan = { start: { kind: "harness", harness: "antigravity", command: "agy --conversation a1", form: "by_id" } };
    const { actions, ask, select } = planSetup(shellTab, antigravity, [] as never);
    await actions.loadResumePlan("a");
    expect(actions.resumeNeedsAck("a")).toBe(true);
    await actions.resume("a");
    expect(ask).not.toHaveBeenCalled();
    expect(select).toHaveBeenCalledWith("a");
    // A shell starts no harness, so there is nothing to confirm.
    const shellOnly = planSetup({ ...shellTab, agent: "antigravity" }, shellPlan, [] as never);
    await shellOnly.actions.loadResumePlan("a");
    expect(shellOnly.actions.resumeNeedsAck("a")).toBe(false);
  });

  it("checks again through the API, or through the window for an administrator tab, and says a reason that stays", async () => {
    const { actions, recheckPlan, ask } = planSetup(stopped);
    recheckPlan.mockResolvedValue({ ok: false, reason: "Its directory no longer exists: C:\\gone" });
    await actions.recheckResumePlan("a");
    expect(recheckPlan).toHaveBeenCalledWith(endpoint, "a");
    expect(actions.getState().resumePlans.a).toEqual({ ok: false, reason: "Its directory no longer exists: C:\\gone" });
    expect(actions.getState().toast?.text).toBe("Its directory no longer exists: C:\\gone");
    expect(ask).not.toHaveBeenCalled();
    const admin = planSetup({ ...stopped, elevated: true });
    admin.ask.mockResolvedValue(harnessPlan);
    await admin.actions.recheckResumePlan("a");
    expect(admin.ask).toHaveBeenCalledWith("elevated_recheck", { tabId: "a" });
    expect(admin.recheckPlan).not.toHaveBeenCalled();
    expect(admin.actions.getState().resumePlans.a).toEqual({ ok: true, plan: harnessPlan });
  });

  it("says so when the plan can't be fetched at all", async () => {
    const { actions, resumePlan } = planSetup(stopped);
    resumePlan.mockRejectedValue(new Error("offline"));
    await actions.loadResumePlan("a");
    expect(actions.getState().resumePlans.a).toEqual({ ok: false, reason: "Couldn't resume the session: Error: offline" });
  });

  it("forgets a tab's plan when its bar goes, and an answer that comes after is dropped", async () => {
    const { actions, resumePlan } = planSetup(stopped);
    let finish!: (answer: unknown) => void;
    resumePlan.mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    const loading = actions.loadResumePlan("a");
    actions.forgetResumePlan("a");
    finish({ ok: true, plan: harnessPlan });
    await loading;
    expect(actions.getState().resumePlans).toEqual({});
  });

  it("shows a stopped tab's bar where it holds a refusal History is over, and starts nothing", async () => {
    const { actions, resume, resumePlan, recheckPlan, ask, select } = planSetup(stopped, harnessPlan, undefined, "a", true);
    resumePlan.mockResolvedValue({ ok: false, reason: "Its directory no longer exists: C:\\gone" });
    await actions.loadResumePlan("a");
    await actions.resume("a");
    expect(select).toHaveBeenCalledWith("a");
    expect(recheckPlan).toHaveBeenCalledTimes(1);
    expect(ask).not.toHaveBeenCalled();
    expect(resume).not.toHaveBeenCalled();
  });

  it("brings the bar into view by the window's own way where it has one, which can uncover what a bare selection leaves", async () => {
    const select = vi.fn();
    const reveal = vi.fn();
    const ask = vi.fn();
    const actions = new SessionActions({
      api: { close: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(), restart: vi.fn(), pause: vi.fn(), cont: vi.fn(), resumePlan: vi.fn(), recheckPlan: vi.fn() },
      context: () => ({ endpoint, infos: [{ ...stopped, elevated: true } as SessionInfo], selectedId: "a", terminalsHidden: true }),
      select, reveal, ask,
    });
    await actions.resume("a");
    expect(reveal).toHaveBeenCalledExactlyOnceWith("a");
    expect(select).not.toHaveBeenCalled();
    expect(ask).not.toHaveBeenCalled();
  });

  describe("a Resume in one press says the note no bar has shown (#669)", () => {
    const note = "Its directory C:\\gone no longer exists, so Resume opens the shell in the directory it started in.";
    const noted: ResumePlan = { ...shellPlan, note };
    const ordinary = { ...stopped, agent: null, harness: undefined } as SessionInfo;

    it("says it with Resumed, and still resumes in that one press", async () => {
      const { actions, resume } = planSetup(ordinary, noted, undefined, "other");
      await actions.resume("a");
      expect(resume).toHaveBeenCalledTimes(1);
      expect(actions.getState().toast?.text).toBe(`Resumed. ${note}`);
    });

    it("says it where a bar is up and its plan is still on the way", async () => {
      const { actions, resumePlan } = planSetup(ordinary, noted);
      resumePlan.mockReturnValueOnce(new Promise(() => {}));
      void actions.loadResumePlan("a");
      await actions.resume("a");
      expect(actions.getState().toast?.text).toBe(`Resumed. ${note}`);
    });

    it("says Resumed alone for a plan with no note", async () => {
      const { actions } = planSetup(ordinary, shellPlan);
      await actions.resume("a");
      expect(actions.getState().toast?.text).toBe("Resumed");
    });

    it("says it where the only bar to get it was out of sight", async () => {
      // A tab that ended in the background: its kept terminal's bar asks, hidden.
      const { actions, resume } = planSetup(ordinary, noted, undefined, "other");
      await actions.loadResumePlan("a");
      await actions.resume("a");
      expect(resume).toHaveBeenCalledTimes(1);
      expect(actions.getState().toast?.text).toBe(`Resumed. ${note}`);
    });

    it("doesn't repeat a note that was on the bar", async () => {
      const { actions } = planSetup(ordinary, noted);
      await actions.loadResumePlan("a");
      await actions.resume("a", false, true);
      expect(actions.getState().toast?.text).toBe("Resumed");
    });

    it("doesn't repeat it from a menu once the person has left the bar that showed it", async () => {
      const { actions, select } = planSetup(ordinary, noted);
      await actions.loadResumePlan("a");
      select("other");
      await actions.resume("a");
      expect(actions.getState().toast?.text).toBe("Resumed");
    });

    it("doesn't repeat a note that Check again put on the bar", async () => {
      const { actions, resumePlan, select } = planSetup(ordinary, noted);
      resumePlan.mockResolvedValueOnce({ ok: false, reason: "Its shell profile was removed." });
      await actions.loadResumePlan("a");
      await actions.recheckResumePlan("a");
      select("other");
      await actions.resume("a");
      expect(actions.getState().toast?.text).toBe("Resumed");
    });

    it("doesn't repeat a note whose hidden bar has since come on screen", async () => {
      const { actions, select } = planSetup(ordinary, noted, undefined, "other");
      await actions.loadResumePlan("a");
      select("a");
      actions.seeResumeBar("a", true);
      select("other");
      actions.seeResumeBar("a", false);
      await actions.resume("a");
      expect(actions.getState().toast?.text).toBe("Resumed");
    });
  });

  describe("a stopped administrator tab shows its bar before it starts (#541)", () => {
    const admin = { ...stopped, elevated: true } as SessionInfo;

    it("brings the tab into view from its row's menu, and starts nothing", async () => {
      const { actions, resume, resumePlan, ask, select } = planSetup(admin, harnessPlan, undefined, "other");
      await actions.resume("a");
      expect(select).toHaveBeenCalledWith("a");
      expect(resumePlan).not.toHaveBeenCalled();
      expect(ask).not.toHaveBeenCalled();
      expect(resume).not.toHaveBeenCalled();
      expect(actions.getState().resuming).toEqual([]);
    });

    it("starts on the bar's press, with the very plan the bar showed", async () => {
      // The palette, on the tab in focus, before any bar has a plan.
      const { actions, ask, select } = planSetup(admin);
      await actions.resume("a");
      expect(select).toHaveBeenCalledWith("a");
      expect(ask).not.toHaveBeenCalled();
      await actions.loadResumePlan("a");
      await actions.resume("a", false, true);
      expect(ask.mock.calls).toEqual([["elevated_resume", { tabId: "a", cols: 120, rows: 30, shown: harnessPlan }]]);
      expect(ask.mock.lastCall![1].shown).toBe(harnessPlan);
    });

    it("starts nothing from a menu on a tab out of view, though its hidden bar holds a plan; its own bar's button does", async () => {
      const { actions, ask, select } = planSetup(admin, harnessPlan, undefined, "other");
      await actions.loadResumePlan("a");
      await actions.resume("a");
      expect(select).toHaveBeenCalledWith("a");
      expect(ask).not.toHaveBeenCalled();
      // A pane beside the focused one shows its bar: that button is a press on what is on screen.
      await actions.resume("a", false, true);
      expect(ask).toHaveBeenCalledTimes(1);
    });

    it("shows the bar from the palette while History is over the terminals, though the bar there holds a plan", async () => {
      // The palette resumes the tab in focus. History keeps every terminal and its bar mounted, with none on screen.
      const { actions, ask, select } = planSetup(admin, harnessPlan, undefined, "a", true);
      await actions.loadResumePlan("a");
      await actions.resume("a");
      expect(select).toHaveBeenCalledWith("a");
      expect(ask).not.toHaveBeenCalled();
      expect(actions.getState().resuming).toEqual([]);
    });

    it("brings the tab into view where its bar out of view shows a refusal, checks again and starts nothing", async () => {
      const { actions, resumePlan, ask, select } = planSetup(admin, harnessPlan, undefined, "other");
      resumePlan.mockResolvedValue({ ok: false, reason: "Its directory no longer exists: C:\\gone" });
      await actions.loadResumePlan("a");
      ask.mockResolvedValue(harnessPlan);
      await actions.resume("a");
      expect(select).toHaveBeenCalledWith("a");
      expect(ask.mock.calls).toEqual([["elevated_recheck", { tabId: "a" }]]);
      expect(actions.getState().toast?.text).toBe("Press Resume to run what the bar shows.");
    });
  });
});

describe("resuming an administrator Antigravity session", () => {
  const agy: ResumePlan = { start: { kind: "harness", harness: "antigravity", command: "agy --conversation a1", form: "by_id" } };
  function resumeSetup({ failed = false, pending = false, elevated = true, wsl = false, exited = false } = {}) {
    const ask = vi.fn().mockResolvedValue({ ok: true });
    const resume = vi.fn().mockResolvedValue({ ok: true });
    const select = vi.fn();
    const ended = { ...info("a"), agent: "antigravity", elevated, mode: "plan", state: exited ? { kind: "exited", code: 0 } : { kind: "ended" } } as SessionInfo;
    const actions = new SessionActions({
      api: { close: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume, restart: vi.fn(), pause: vi.fn(), cont: vi.fn(), resumePlan: vi.fn().mockResolvedValue({ ok: true, plan: agy }), recheckPlan: vi.fn() },
      context: () => ({ endpoint, infos: [ended], selectedId: "other", profiles: [{ id: "pwsh", family: wsl ? "wsl" : "power_shell" }], detectionFailed: new Set(failed ? ["antigravity"] : []), detections: failed || pending ? [] : [{ cli: "antigravity", installed: true, configPath: "settings.json", configState: "ok", skipsAll: { setting: "dangerouslySkipPermissions" } }] }),
      select, ask,
    });
    return { actions, ask, resume, select };
  }
  it.each([false, true])("requires the box for known skip settings (setup failed: %s)", async (failed) => {
    const { actions, ask, resume, select } = resumeSetup({ failed });
    expect(actions.resumeNeedsAck("a")).toBe(true);
    // The box is on the bar, so each press is the bar's own: unticked, then ticked.
    await actions.loadResumePlan("a");
    await actions.resume("a", false, true);
    expect(ask).not.toHaveBeenCalled();
    expect(resume).not.toHaveBeenCalled();
    expect(actions.getState().resuming).toEqual([]);
    expect(select).toHaveBeenCalledWith("a");
    await actions.resume("a", true, true);
    expect(ask).toHaveBeenCalledWith("elevated_resume", { tabId: "a", cols: 120, rows: 30, shown: agy });
    expect(resume).not.toHaveBeenCalled();
  });
  it("also holds an exited row", async () => {
    const { actions, ask } = resumeSetup({ exited: true });
    await actions.loadResumePlan("a");
    await actions.resume("a", false, true);
    expect(ask).not.toHaveBeenCalled();
    await actions.resume("a", true, true);
    expect(ask).toHaveBeenCalledTimes(1);
  });
  it("holds an administrator Resume before settings detection arrives", async () => {
    const { actions, ask } = resumeSetup({ pending: true });
    expect(actions.resumeNeedsAck("a")).toBe(true);
    await actions.loadResumePlan("a");
    await actions.resume("a", false, true);
    expect(ask).not.toHaveBeenCalled();
  });
  it("leaves ordinary rows unchanged", async () => {
    const { actions, resume } = resumeSetup({ elevated: false, failed: true });
    expect(actions.resumeNeedsAck("a")).toBe(false);
    await actions.resume("a");
    expect(resume).toHaveBeenCalledWith(endpoint, "a", { cols: 120, rows: 30 }, agy);
  });
  it("does not apply Windows settings to a WSL row", async () => {
    const { actions, ask } = resumeSetup({ wsl: true, failed: true });
    expect(actions.resumeNeedsAck("a")).toBe(false);
    await actions.loadResumePlan("a");
    await actions.resume("a", false, true);
    expect(ask).toHaveBeenCalledTimes(1);
  });
  it("holds a restart when the settings read failed", async () => {
    const { actions, ask } = resumeSetup({ failed: true });
    actions.askRestart("a", "manual");
    expect(actions.restartNeedsAck()).toBe(true);
    await actions.confirmRestart();
    expect(ask).not.toHaveBeenCalled();
    await actions.confirmRestart(true);
    expect(ask).toHaveBeenCalledWith("elevated_restart", { tabId: "a", req: { mode: "manual", cols: 120, rows: 30 } });
  });
});

describe("a Resume bar asks for its plan again (#548)", () => {
  /** A plan with nothing to hear: it says no note. */
  const plain: ResumePlan = { start: { kind: "harness", harness: "claude", command: "claude --resume a1", form: "by_id", mode: "plan" }, directory: "C:\\x" };
  const note = "Its directory C:\\gone no longer exists, so Resume opens the shell in the directory it started in.";
  /** The same command, with a note that has to be heard. */
  const restarts: ResumePlan = { ...plain, note };
  const noDirectory = "Its directory no longer exists: D:\\work";
  const plan = (p: ResumePlan): ResumePlanAnswer => ({ ok: true, plan: p });
  const refused = (reason: string): ResumePlanAnswer => ({ ok: false, reason });

  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());

  /**
   * A tab whose shell has ended, which keeps its terminal unless `row` says it is Ended: the core answers `answers` in turn,
   * then the last of them for good.
   */
  function barSetup(answers: ResumePlanAnswer[], row: Partial<SessionInfo> = {}) {
    const context = { endpoint, infos: [{ ...info("a"), agent: "claude", mode: "plan", state: { kind: "exited", code: 0 }, ...defaultRow, ...row } as SessionInfo], selectedId: "a", terminalsHidden: false };
    const resumePlan = vi.fn().mockResolvedValue(answers[answers.length - 1]);
    answers.slice(0, -1).forEach((answer) => resumePlan.mockResolvedValueOnce(answer));
    const recheckPlan = vi.fn().mockResolvedValue(answers[answers.length - 1]);
    const resume = vi.fn().mockResolvedValue({ ok: true });
    const ask = vi.fn().mockResolvedValue(undefined);
    /**
     * Whether the keyboard is on the bar's "Check again", which is there only while the bar shows a refusal, and whether it
     * is on its Resume. `elsewhere`: something else has the keys, so the window gives Resume none as it might.
     */
    const keys = { onCheckAgain: false, onResume: false, elsewhere: false, real: false };
    /** Whether a popup (the palette, a menu, a dialog, a sheet) holds the keys. */
    const popup = { open: false };
    /** Whether the window keeps the keys from the bar: the launcher, the Reopen bar, a full-window sheet or Review. */
    const overlay = { blocked: false };
    const close = vi.fn().mockResolvedValue(undefined);
    const select = vi.fn();
    const aloud: string[] = [];
    // `busy` keeps a sentence waiting for its turn, which `turns` then gives it.
    const speech = { busy: false, waiting: [] as (() => void)[], turns: () => speech.waiting.splice(0).forEach((turn) => turn()) };
    const actions: SessionActions = new SessionActions({
      // An announcer with nothing else to say: a sentence's turn comes at once, and a press's note whatever it has to say.
      say: (_tab, text, turn, atOnce) => {
        const start = () => void (turn() && aloud.push(atOnce ? `at once: ${text}` : text));
        if (speech.busy && !atOnce) speech.waiting.push(start);
        else start();
      },
      api: { close, reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume, restart: vi.fn(), pause: vi.fn(), cont: vi.fn(), resumePlan, recheckPlan },
      context: () => context,
      select,
      settings: { pauseWarned: true, markPauseWarned: vi.fn() },
      ask,
      // `real`: both are asked of the page, as LiveApp asks them.
      checkAgainHasKeys: (tabId) => (keys.real ? barButtonHasKeys("data-check-again", tabId) : keys.onCheckAgain && actions.getState().resumePlans[tabId]?.ok === false),
      popupHoldsKeys: () => popup.open,
      resumeHasKeys: (tabId) => (keys.real ? barButtonHasKeys("data-resume", tabId) : keys.onResume),
    });
    const flush = () => vi.advanceTimersByTimeAsync(0);
    /** What LiveApp gives the bar, `drawn` being MainWindow's word on its terminal. */
    const onScreen = (drawn: boolean) => resumeBarOnScreen({ shown: drawn, tabId: "a", focusedId: context.selectedId, terminalsHidden: context.terminalsHidden });
    /** A link that has shown a tab holds the keys back from it until it is picked. */
    const link = { held: false };
    /** The window draws no terminal for an Ended tab, so its bar is given the keyboard, as LiveApp gives it. */
    const keyboard = (drawn: boolean) =>
      context.infos[0]!.state.kind === "ended" ? { visible: drawn, selected: context.selectedId === "a" && !link.held, blocked: overlay.blocked, token: 0 } : undefined;
    let taking: boolean | undefined;
    /**
     * ResumeBar's own effects, which run before the one that tells the actions: the keys land as the window gives them.
     * Under a popup they land all the same, and its focus guard takes them back on the next frame.
     */
    const giveKeys = (drawn: boolean) => {
      const k = keyboard(drawn);
      const now = k && resumeTakesKeyboard(k);
      if (now && taking === false) {
        keys.onResume = !keys.elsewhere;
        if (popup.open) setTimeout(() => (keys.onResume = false), 16);
      }
      if (now === false) keys.onResume = false;
      taking = now;
    };
    const look = (drawn: boolean) => {
      giveKeys(drawn);
      const k = keyboard(drawn);
      actions.seeResumeBar("a", onScreen(drawn), k && resumeTakesKeyboard(k));
    };
    /** `drawn` can be ahead of the context: MainWindow draws first what the window's own count says later. */
    const see = async (drawn = true) => {
      look(drawn);
      await flush();
    };
    /** The bar loads again, as it does where something it depends on changes. */
    const reload = async (drawn = true) => {
      void actions.loadResumePlan("a");
      await see(drawn);
    };
    /** The bar coming up, as LiveApp's effects do it. */
    const up = () => reload();
    /**
     * A render of the window and the bar's effect after it, which React runs only when what it watches has changed.
     * MainWindow draws the first tab of the list while the one in focus has gone from it.
     */
    let watched: string | undefined;
    const render = async (tabs: string[], focused: string) => {
      context.selectedId = focused;
      const value = onScreen((tabs.includes(focused) ? focused : tabs[0]) === "a");
      const watching = String(value);
      if (watching !== watched) actions.seeResumeBar("a", value);
      watched = watching;
      await flush();
    };
    const shown = () => actions.getState().resumePlans.a;
    logs.set(actions, aloud);
    return { actions, context, keys, popup, overlay, link, speech, aloud, resumePlan, recheckPlan, resume, close, select, ask, flush, up, see, reload, render, shown };
  }
  /** What each `barSetup`'s actions were asked to say aloud. */
  const logs = new WeakMap<SessionActions, string[]>();
  /** What a describe's every tab is beside `barSetup`'s own. */
  let defaultRow: Partial<SessionInfo> = {};

  // The person asked for these: the refusal is shown as it comes.
  it.each([
    ["a load", async (s: ReturnType<typeof barSetup>) => void (await s.actions.loadResumePlan("a"))],
    ["Check again", (s: ReturnType<typeof barSetup>) => s.actions.recheckResumePlan("a")],
  ])("shows at once the refusal that answers %s", async (_name, asked) => {
    const s = barSetup([plan(plain), refused(noDirectory)]);
    await s.up();
    await asked(s);
    expect(s.shown()).toEqual(refused(noDirectory));
  });

  /** From here each of the core's answers is held, and given in any order by hand: one entry per request. */
  const holdEach = (s: ReturnType<typeof barSetup>) => {
    const answers: ((answer: ResumePlanAnswer) => void)[] = [];
    s.resumePlan.mockImplementation(() => new Promise<ResumePlanAnswer>((done) => answers.push(done)));
    return answers;
  };

  /** Tab a's bar is refused, "Check again" is out, and the tab has left and come back: the bar's own ask is owed to the check. */
  const oneOwed = async () => {
    const s = barSetup([refused(noDirectory)]);
    await s.up();
    let answer: (a: ResumePlanAnswer) => void = () => {};
    s.recheckPlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
    void s.actions.recheckResumePlan("a");
    s.context.selectedId = "b";
    await s.see(false);
    s.context.selectedId = "a";
    await s.see();
    s.resumePlan.mockClear();
    const checked = async (fresh: ResumePlanAnswer) => {
      answer(fresh);
      await s.flush();
    };
    return { ...s, checked };
  };

  it("owes one ask to Check again, made once its answer is in", async () => {
    const s = await oneOwed();
    s.resumePlan.mockResolvedValue(plan(restarts));
    await s.see();
    expect(s.resumePlan).not.toHaveBeenCalled();
    await s.checked(plan(plain));
    expect(s.resumePlan).toHaveBeenCalledTimes(1);
    expect(s.shown()).toEqual(plan(restarts));
  });

  it("makes no owed ask once Resume has gone out, which keeps what the bar showed (#557)", async () => {
    const s = await oneOwed();
    await s.actions.loadResumePlan("a");
    s.resumePlan.mockResolvedValue(plan(plain));
    await s.actions.loadResumePlan("a");
    await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
    s.resumePlan.mockClear();
    s.resume.mockReturnValue(new Promise(() => {}));
    void s.actions.resume("a", false, true);
    expect(s.resume).toHaveBeenCalledTimes(1);
    await s.checked(plan(restarts));
    expect(s.resumePlan).not.toHaveBeenCalled();
    expect(s.shown()).toEqual(plan(plain));
  });

  it("makes no owed ask once the window has gone (#557)", async () => {
    const s = await oneOwed();
    s.actions.dispose();
    await s.checked(plan(restarts));
    expect(s.resumePlan).not.toHaveBeenCalled();
  });

  it("holds the owed ask of a bar that has left the screen until it is back (#557)", async () => {
    const s = await oneOwed();
    s.context.selectedId = "b";
    await s.see(false);
    await s.checked(plan(restarts));
    expect(s.resumePlan).not.toHaveBeenCalled();
    s.context.selectedId = "a";
    await s.see();
    expect(s.resumePlan).toHaveBeenCalledTimes(1);
  });

  it("never starts anything, and a click after it sends the reloaded plan as shown", async () => {
    const { actions, up, reload, resume, ask } = barSetup([plan(plain), plan(restarts)]);
    await up();
    await reload();
    expect(resume).not.toHaveBeenCalled();
    expect(ask).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
    await actions.resume("a", false, true);
    expect(ask).not.toHaveBeenCalled();
    expect(resume).toHaveBeenCalledWith(endpoint, "a", { cols: 120, rows: 30 }, restarts);
  });

  const otherLine: ResumePlan = { start: { kind: "harness", harness: "claude", command: "claude --resume b2", form: "by_id", mode: "plan" }, directory: "C:\\x" };
  const elsewhere: ResumePlan = { ...restarts, directory: "C:\\y" };

  it.each([
    ["a refusal to a plan", refused(noDirectory), restarts],
    ["a shell to a harness", plan({ start: { kind: "shell", profile: "PowerShell" }, directory: "C:\\x" }), restarts],
    ["one command to another", plan(plain), otherLine],
    ["one folder to another", plan(restarts), elsewhere],
  ])("does nothing for a press right after a change nobody asked for: %s", async (_name, first, next) => {
    const { actions, up, reload, resume } = barSetup([first, plan(next)]);
    await up();
    await reload();
    const before = actions.getState();
    await actions.resume("a", false, true);
    await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS - 1);
    await actions.resume("a", false, true);
    // From a menu or the palette too: the press is Resume's, wherever it was made.
    await actions.resume("a");
    expect(resume).not.toHaveBeenCalled();
    expect(actions.getState()).toBe(before);
    await vi.advanceTimersByTimeAsync(1);
    await actions.resume("a", false, true);
    expect(resume).toHaveBeenCalledWith(endpoint, "a", { cols: 120, rows: 30 }, next);
  });

  // The announcer holds a note until its interval since the last one is over: a press before then acts on words unheard.
  it("waits at least as long as a note can take to start, and never less than a second", () => {
    expect(RESUME_HOLD_MS).toBeGreaterThanOrEqual(ANNOUNCE_INTERVAL_MS);
    expect(RESUME_HOLD_MS).toBeGreaterThanOrEqual(1000);
  });

  it.each([
    ["the first plan", [plan(restarts)]],
    ["the same plan again", [plan(restarts), plan(restarts)]],
    ["only its note went", [plan(restarts), plan({ ...restarts, note: undefined })]],
  ])("takes a press at once where what Resume does didn't change: %s", async (_name, answers) => {
    const { actions, up, reload, resume } = barSetup(answers);
    await up();
    if (answers.length > 1) await reload();
    await actions.resume("a", false, true);
    expect(resume).toHaveBeenCalledTimes(1);
  });

  // The change itself arms no wait, so a press before the note's turn isn't swallowed: it says the note. The wait a note
  // arms is from its start (#555).
  it("arms no wait at a change of the note alone, whose press says it", async () => {
    const { actions, up, reload, speech, aloud, resume } = barSetup([plan(restarts), plan({ ...restarts, note: "Another note." })]);
    await up();
    speech.busy = true;
    await reload();
    await actions.resume("a", false, true);
    expect(aloud).toEqual(["at once: Another note."]);
    expect(resume).not.toHaveBeenCalled();
  });

  it.each([
    ["Check again", (actions: SessionActions) => actions.recheckResumePlan("a")],
    ["a menu's Resume of a refused bar", (actions: SessionActions) => actions.resume("a")],
  ])("takes a press at once after a change the person asked for: %s", async (_name, asked) => {
    const { actions, up, resume, recheckPlan } = barSetup([refused(noDirectory)]);
    await up();
    // With no note: one the announcer starts arms the wait from its start (#555).
    recheckPlan.mockResolvedValue(plan(plain));
    await asked(actions);
    await actions.resume("a", false, true);
    expect(resume).toHaveBeenCalledTimes(1);
  });

  it("ends the wait at Check again, whose answer the person asked for", async () => {
    const { actions, up, reload, resume, recheckPlan } = barSetup([plan(plain), plan(otherLine), refused(noDirectory)]);
    await up();
    await reload();
    await reload();
    recheckPlan.mockResolvedValue(plan(plain));
    await actions.recheckResumePlan("a");
    await actions.resume("a", false, true);
    expect(resume).toHaveBeenCalledTimes(1);
  });

  it("holds a press after a click the core refused changed what Resume runs", async () => {
    const { actions, up, resume, flush } = barSetup([plan(plain), plan(otherLine)]);
    await up();
    resume.mockResolvedValueOnce({ ok: false, reason: "Its shell profile was removed." });
    await actions.resume("a", false, true);
    await flush();
    await actions.resume("a", false, true);
    expect(resume).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["an exited tab", {} as Partial<SessionInfo>],
    ["an ended tab", { state: { kind: "ended" } } as Partial<SessionInfo>],
    ["an administrator tab", { elevated: true }],
  ])("asks only once at a refusal: %s", async (_name, row) => {
    const { up, resumePlan } = barSetup([refused("Its shell profile was removed.")], row);
    await up();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(resumePlan).toHaveBeenCalledTimes(1);
  });

  it("keeps what the bar shows where an automatic ask fails, and asks no more", async () => {
    const { context, up, see, shown, resumePlan } = barSetup([refused(noDirectory)]);
    await up();
    resumePlan.mockRejectedValue(new Error("offline"));
    context.selectedId = "b";
    await see(false);
    context.selectedId = "a";
    await see();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(shown()).toEqual(refused(noDirectory));
    expect(resumePlan).toHaveBeenCalledTimes(2);
  });

  it.each([
    ["another tab is selected", { selectedId: "b" }],
    ["the terminals are hidden", { terminalsHidden: true }],
  ])("asks nothing again while %s, and asks afresh when the tab comes back", async (_name, away) => {
    const { context, up, see, resumePlan } = barSetup([refused(noDirectory)]);
    await up();
    Object.assign(context, away);
    await see();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(resumePlan).toHaveBeenCalledTimes(1);
    Object.assign(context, { selectedId: "a", terminalsHidden: false });
    await see();
    expect(resumePlan).toHaveBeenCalledTimes(2);
  });

  // With reduced motion the bar hears a pane covers it, and uncovers it, before the window's own count does.
  it("asks again on coming back from under a pane the window still counted as drawn", async () => {
    const { context, up, see, shown, resumePlan } = barSetup([refused(noDirectory), plan(restarts)]);
    await up();
    await see(false);
    context.terminalsHidden = true;
    await vi.advanceTimersByTimeAsync(60_000);
    expect(resumePlan).toHaveBeenCalledTimes(1);
    context.terminalsHidden = false;
    await see(true);
    expect(resumePlan).toHaveBeenCalledTimes(2);
    expect(shown()).toEqual(plan(restarts));
  });

  it("asks again on coming on screen for a bar that was refused off screen, and only for a refused one", async () => {
    const hidden = barSetup([refused(noDirectory)]);
    hidden.context.selectedId = "b";
    await hidden.up();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(hidden.resumePlan).toHaveBeenCalledTimes(1);
    hidden.context.selectedId = "a";
    await hidden.see();
    expect(hidden.resumePlan).toHaveBeenCalledTimes(2);

    const fine = barSetup([plan(plain)]);
    await fine.up();
    fine.context.selectedId = "b";
    await fine.see();
    fine.context.selectedId = "a";
    await fine.see();
    expect(fine.resumePlan).toHaveBeenCalledTimes(1);
  });

  // Tabs a and front: closing the front one draws a, the first of the list, a render before the window's focus says so.
  it("asks once, on coming up, for a bar that closing the front tab brings up refused", async () => {
    const { actions, render, shown, resumePlan } = barSetup([refused(noDirectory)]);
    void actions.loadResumePlan("a");
    await render(["a", "front"], "a");
    await render(["a", "front"], "front");
    expect(resumePlan).toHaveBeenCalledTimes(1);
    await render(["a"], "front");
    await render(["a"], "a");
    expect(resumePlan).toHaveBeenCalledTimes(2);
    expect(shown()).toEqual(refused(noDirectory));
  });

  it("asks nothing for a tab with no bar, nor for one whose bar has gone", async () => {
    const { actions, context, up, see, resumePlan } = barSetup([refused(noDirectory)]);
    await see();
    expect(resumePlan).not.toHaveBeenCalled();
    await up();
    context.selectedId = "b";
    await see(false);
    actions.forgetResumePlan("a");
    context.selectedId = "a";
    await see();
    expect(resumePlan).toHaveBeenCalledTimes(1);
    expect(actions.getState().resumePlans).toEqual({});
  });

  // The window loads again during a Resume (the harness it started is seen): the bar asks nothing more of its own.
  it("asks nothing on coming back while a Resume is out", async () => {
    const { actions, context, up, see, reload, resume, resumePlan } = barSetup([plan(plain), refused(noDirectory)]);
    await up();
    resume.mockReturnValue(new Promise(() => {}));
    void actions.resume("a", false, true);
    await reload();
    context.selectedId = "b";
    await see(false);
    context.selectedId = "a";
    await see();
    expect(resumePlan).toHaveBeenCalledTimes(2);
  });

  // A load the window makes is nobody's press: its own failure isn't news to say (#555).
  it("says nothing for a load that fails on an exited tab, nor repeats the note at the good load after it", async () => {
    const { actions, up, resumePlan, shown, aloud } = barSetup([plan(restarts)]);
    await up();
    resumePlan.mockRejectedValueOnce(new Error("offline"));
    await actions.loadResumePlan("a");
    expect(shown()).toEqual(refused("Couldn't resume the session: Error: offline"));
    expect(aloud).toEqual([]);
    await actions.loadResumePlan("a");
    expect(shown()).toEqual(plan(restarts));
    expect(aloud).toEqual([]);
  });

  it("says a refusal the core gives at a stopped tab's load, which is no failed load", async () => {
    const gone = "Its directory no longer exists: C:\\gone";
    const { actions, up, resumePlan, aloud } = barSetup([plan(restarts)], { elevated: true });
    await up();
    resumePlan.mockResolvedValueOnce(refused(gone));
    await actions.loadResumePlan("a");
    expect(aloud).toEqual([gone]);
  });

  it("sets nothing when an unasked answer is the one the bar shows", async () => {
    const s = barSetup([refused(noDirectory)]);
    s.resumePlan.mockImplementation(async () => structuredClone(refused(noDirectory)));
    await s.up();
    const before = s.actions.getState();
    const listener = vi.fn();
    s.actions.subscribe(listener);
    // The bar's own ask, on coming back to a refused bar.
    await leaveAndReturn(s);
    expect(s.resumePlan).toHaveBeenCalledTimes(2);
    expect(listener).not.toHaveBeenCalled();
    expect(s.actions.getState()).toBe(before);
  });

  /** Tab a left the screen, and came back. */
  const leaveAndReturn = async (s: Pick<ReturnType<typeof barSetup>, "context" | "see">) => {
    s.context.selectedId = "b";
    await s.see(false);
    s.context.selectedId = "a";
    await s.see();
  };

  it("drops what a click was refused for at the ask that had to wait, though that one refuses too", async () => {
    const s = barSetup([plan(plain), plan(plain), refused(noDirectory)]);
    const why = "Its shell profile was removed.";
    s.resume.mockResolvedValueOnce({ ok: false, reason: why });
    await s.up();
    await s.actions.resume("a", false, true);
    await s.flush();
    // A load off screen brings another sentence, so the bar asks once more when the tab is back.
    s.context.selectedId = "b";
    await s.reload(false);
    expect(s.actions.getState().resumeRefusals).toEqual({ a: why });
    s.context.selectedId = "a";
    await s.see();
    expect(s.actions.getState().resumeRefusals).toEqual({});
  });

  it("drops a click's refusal once an ask of the bar's own finds it cleared", async () => {
    const s = barSetup([plan(plain), refused(noDirectory), plan(plain)]);
    s.resume.mockResolvedValueOnce({ ok: false, reason: noDirectory });
    await s.up();
    await s.actions.resume("a", false, true);
    await s.flush();
    expect(s.actions.getState().resumeRefusals).toEqual({ a: noDirectory });
    await leaveAndReturn(s);
    expect(s.actions.getState().resumeRefusals).toEqual({});
  });

  it.each([
    ["Check again", (actions: SessionActions) => actions.recheckResumePlan("a")],
    ["a menu's Resume of the refused bar", (actions: SessionActions) => actions.resume("a")],
  ])("lets %s finish before the bar's own ask", async (_name, press) => {
    const s = barSetup([refused(noDirectory), plan(restarts)]);
    await s.up();
    let answer: (a: ResumePlanAnswer) => void = () => {};
    s.recheckPlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
    void press(s.actions);
    await leaveAndReturn(s);
    expect(s.resumePlan).toHaveBeenCalledTimes(1);
    answer(refused("Its directory no longer exists: C:\\gone"));
    await s.flush();
    expect(s.resumePlan).toHaveBeenCalledTimes(2);
    expect(s.shown()).toEqual(plan(restarts));
  });

  /** What the actions say aloud and, from now on, every toast (marked so), in the order they arise. */
  const said = (actions: SessionActions): string[] => {
    const texts = logs.get(actions)!;
    let last = actions.getState().toast?.id;
    actions.subscribe(() => {
      const toast = actions.getState().toast;
      if (toast && toast.id !== last) texts.push(`toast: ${toast.text}`);
      last = toast?.id;
    });
    return texts;
  };

  it("says a sentence a later load changed, once", async () => {
    const { actions, up, reload } = barSetup([plan(plain), plan(restarts)]);
    const log = said(actions);
    await up();
    await reload();
    await reload();
    expect(log).toEqual([note]);
  });

  // The plan takes "Check again" away, and Resume, which gets the keys, is described by the note and the plan.
  it.each([
    ["on Check again, which goes: Resume is read with the note", true, []],
    ["elsewhere: the note is said once", false, [note]],
  ])("says a later load's note once, with the keys %s", async (_name, onCheckAgain, heard) => {
    const { actions, keys, up, reload, shown } = barSetup([refused(noDirectory), plan(restarts)]);
    const log = said(actions);
    await up();
    keys.onCheckAgain = onCheckAgain;
    await reload();
    expect(shown()).toEqual(plan(restarts));
    expect(log).toEqual(heard);
    // Heard either way, so the next load has nothing new to say.
    keys.onCheckAgain = false;
    await reload();
    expect(log).toEqual(heard);
  });

  it("says a refusal a later load brings though the keys are on Check again, which stays", async () => {
    const { actions, keys, up, reload } = barSetup([plan(plain), refused(noDirectory)]);
    const log = said(actions);
    await up();
    keys.onCheckAgain = true;
    await reload();
    expect(log).toEqual([noDirectory]);
  });

  it("doesn't repeat a note because a refusal landed once the tab had left", async () => {
    const { actions, context, up, see, resumePlan, flush } = barSetup([plan(restarts)]);
    const log = said(actions);
    await up();
    let answer: (a: ResumePlanAnswer) => void = () => {};
    resumePlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
    void actions.loadResumePlan("a");
    context.selectedId = "b";
    await see(false);
    answer(refused(noDirectory));
    await flush();
    context.selectedId = "a";
    await see();
    expect(log).toEqual([]);
  });

  // A load the next one overtakes showed nothing: nobody saw what it would have.
  it("takes the first answer the bar gets as said already", async () => {
    const { actions, reload, shown } = barSetup([plan(plain), plan(restarts)]);
    const log = said(actions);
    void actions.loadResumePlan("a");
    await reload();
    expect(shown()).toEqual(plan(restarts));
    expect(log).toEqual([]);
  });

  it("an ask still out when Resume is pressed changes nothing on the bar, and the click sends what it showed", async () => {
    const { actions, up, reload, shown, resumePlan, resume, flush } = barSetup([plan(plain)]);
    await up();
    let answer: (a: ResumePlanAnswer) => void = () => {};
    resumePlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
    await reload();
    resume.mockReturnValue(new Promise(() => {}));
    const log = said(actions);
    void actions.resume("a", false, true);
    answer(plan(restarts));
    await flush();
    expect(shown()).toEqual(plan(plain));
    expect(log).toEqual([]);
    expect(resume).toHaveBeenCalledWith(endpoint, "a", { cols: 120, rows: 30 }, plain);
  });

  it("asks again where a Resume fails outright, since an ask it overtook is lost", async () => {
    const { actions, up, resumePlan, resume, flush } = barSetup([plan(restarts)]);
    await up();
    resume.mockRejectedValue(new Error("offline"));
    await actions.resume("a", false, true);
    await flush();
    expect(resumePlan).toHaveBeenCalledTimes(2);
  });

  it("keeps what the bar showed where the ask after a failed Resume fails too", async () => {
    const { actions, up, resumePlan, resume, shown, flush } = barSetup([plan(restarts)]);
    await up();
    resume.mockRejectedValue(new Error("offline"));
    resumePlan.mockRejectedValue(new Error("offline"));
    await actions.resume("a", false, true);
    await flush();
    expect(shown()).toEqual(plan(restarts));
  });

  it("says nothing for a bar off screen, and what changed once it is back", async () => {
    const { actions, context, up, see, reload } = barSetup([plan(plain), plan(restarts)]);
    const log = said(actions);
    await up();
    context.selectedId = "b";
    await see(false);
    await reload(false);
    expect(log).toEqual([]);
    context.selectedId = "a";
    await see();
    expect(log).toEqual([note]);
  });

  it("says on coming back the note that landed once the tab had left", async () => {
    const { actions, context, up, see, reload, resumePlan, flush } = barSetup([plan(plain), plan(restarts)]);
    const log = said(actions);
    await up();
    let answer: (a: ResumePlanAnswer) => void = () => {};
    resumePlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
    await reload();
    context.selectedId = "b";
    await see(false);
    answer(plan(restarts));
    await flush();
    expect(log).toEqual([]);
    context.selectedId = "a";
    await see();
    expect(log).toEqual([note]);
  });

  /** Tab a's bar waits off screen with its plan changed, and the tab in front is `front`. */
  async function behindAnotherTab() {
    const setup = barSetup([plan(plain), plan(restarts)]);
    await setup.up();
    setup.context.infos = [setup.context.infos[0]!, info("front")];
    setup.context.selectedId = "front";
    await setup.see(false);
    await setup.reload(false);
    return setup;
  }
  const closedToast = { text: "Closed front.", reopenId: "front" };

  // There is one toast, and it is for Reopen: the bar's note is for the ear only, since the bar shows it.
  it("keeps Closed and its Reopen where the close answers before the note, and says both", async () => {
    const { actions, context, see, flush } = await behindAnotherTab();
    const log = said(actions);
    await actions.requestClose();
    await flush();
    context.selectedId = "a";
    await see();
    expect(actions.getState().toast).toMatchObject(closedToast);
    expect(log).toEqual(["toast: Closed front.", note]);
  });

  it("keeps Closed and its Reopen where the note lands before the close answers, and says both", async () => {
    const { actions, context, see, close, flush } = await behindAnotherTab();
    const log = said(actions);
    let done: () => void = () => {};
    close.mockReturnValue(new Promise<void>((answer) => (done = answer)));
    void actions.requestClose();
    context.selectedId = "a";
    await see();
    done();
    await flush();
    expect(actions.getState().toast).toMatchObject(closedToast);
    expect(log).toEqual([note, "toast: Closed front."]);
  });

  it("leaves a toast that is up as it was, and for as long, when a note is said", async () => {
    const { actions, up, reload } = barSetup([plan(plain), plan(restarts)]);
    const log = said(actions);
    await up();
    actions.notify("Merged.");
    const toast = actions.getState().toast;
    await vi.advanceTimersByTimeAsync(TOAST_MS - 1);
    await reload();
    expect(log).toEqual(["toast: Merged.", note]);
    expect(actions.getState().toast).toBe(toast);
    await vi.advanceTimersByTimeAsync(1);
    expect(actions.getState().toast).toBeNull();
  });

  const notReady = "The Resume command changed. Check the bar and try again.";

  // The window loads again when a Resume ends, and that ask overtakes the one the refusal made.
  it.each([
    ["its own reload lands", false],
    ["the window's load overtakes it", true],
  ])("says the note a refused click turns the bar to, once, after the refusal's toast: %s", async (_name, overtaken) => {
    const { actions, up, reload, resume, resumePlan, flush } = barSetup([plan(plain), plan(restarts)]);
    resume.mockResolvedValue({ ok: false, reason: notReady });
    await up();
    const log = said(actions);
    if (overtaken) resumePlan.mockReturnValueOnce(new Promise(() => {}));
    await actions.resume("a", false, true);
    if (overtaken) void actions.loadResumePlan("a");
    await flush();
    expect(log).toEqual([`toast: ${notReady}`, note]);
    expect(actions.getState().toast?.text).toBe(notReady);
    expect(actions.getState().resumeRefusals).toEqual({ a: notReady });
    await reload();
    expect(log).toEqual([`toast: ${notReady}`, note]);
    expect(resume).toHaveBeenCalledTimes(1);
  });

  it("says no note after a refused click where the bar had it already", async () => {
    const { actions, up, resume, flush } = barSetup([plan(restarts)]);
    resume.mockResolvedValue({ ok: false, reason: notReady });
    await up();
    const log = said(actions);
    await actions.resume("a", false, true);
    await flush();
    expect(log).toEqual([`toast: ${notReady}`]);
  });

  it("doesn't say a refusal again that the refused click's toast has just said", async () => {
    const { actions, up, resume, flush } = barSetup([plan(plain), refused(noDirectory)]);
    resume.mockResolvedValue({ ok: false, reason: noDirectory });
    await up();
    const log = said(actions);
    await actions.resume("a", false, true);
    await flush();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(log).toEqual([`toast: ${noDirectory}`]);
  });

  // The click's toast said the refusal, so the person has heard it, and that it is over is news to them (#568).
  it("says the note again once the refusal a click's toast said has cleared", async () => {
    const s = barSetup([plan(restarts), refused(noDirectory), plan(restarts)]);
    s.resume.mockResolvedValue({ ok: false, reason: noDirectory });
    await s.up();
    const log = said(s.actions);
    await s.actions.resume("a", false, true);
    await s.flush();
    await leaveAndReturn(s);
    expect(s.shown()).toEqual(plan(restarts));
    expect(log).toEqual([`toast: ${noDirectory}`, note]);
  });

  it("says once a refusal other than the one the click's toast said", async () => {
    const { actions, up, resume, flush } = barSetup([plan(plain), refused(noDirectory)]);
    resume.mockResolvedValue({ ok: false, reason: notReady });
    await up();
    const log = said(actions);
    await actions.resume("a", false, true);
    await flush();
    expect(log).toEqual([`toast: ${notReady}`, noDirectory]);
  });

  // An Exited tab keeps its terminal, so a later load says what it changed; an Ended tab's is silent, unless a refused
  // click brought it.
  const stoppedShell: ResumePlan = { start: { kind: "shell", profile: "PowerShell" }, directory: "C:\\x" };
  const noted: ResumePlan = { ...stoppedShell, note: "Claude Code no longer has this conversation, so Resume opens the shell." };

  it("is silent at a stopped tab's later load where a second press went out before the refused click's reload", async () => {
    const { actions, up, resume, resumePlan, flush } = barSetup([plan(stoppedShell)], { state: { kind: "ended" } } as Partial<SessionInfo>);
    resume.mockResolvedValueOnce({ ok: false, reason: notReady });
    await up();
    resumePlan.mockReturnValueOnce(new Promise(() => {}));
    await actions.resume("a", false, true);
    await actions.resume("a", false, true);
    await flush();
    const log = said(actions);
    resumePlan.mockResolvedValue(plan(noted));
    await actions.loadResumePlan("a");
    expect(log).toEqual([]);
  });

  it.each([
    ["once that reload has landed", false],
    ["where Check again took over from it", true],
  ])("is silent at a stopped tab's later load after a refused click, %s", async (_name, checkedAgain) => {
    const { actions, up, resume, resumePlan, recheckPlan, flush } = barSetup([plan(stoppedShell)], { state: { kind: "ended" } } as Partial<SessionInfo>);
    resume.mockResolvedValue({ ok: false, reason: notReady });
    await up();
    if (checkedAgain) resumePlan.mockReturnValueOnce(new Promise(() => {}));
    await actions.resume("a", false, true);
    await flush();
    if (checkedAgain) {
      recheckPlan.mockResolvedValue(plan(stoppedShell));
      await actions.recheckResumePlan("a");
    }
    const log = said(actions);
    resumePlan.mockResolvedValue(plan(noted));
    await actions.loadResumePlan("a");
    expect(log).toEqual([]);
  });

  type Setup = ReturnType<typeof barSetup>;
  const other: ResumePlan = { ...restarts, note: "Another note." };
  /** The bar up with its first plan, then another from a later load whose note waits its turn. */
  const waiting = async (s: Setup) => {
    await s.up();
    s.speech.busy = true;
    await s.reload();
  };
  /** The tab left the screen, and `whileAway` ran, before it came back. */
  const away = async (s: Setup, whileAway: () => unknown) => {
    s.context.selectedId = "b";
    await s.see(false);
    await whileAway();
    s.context.selectedId = "a";
    await s.see();
  };

  it("waits from the start of a note said in its turn, as from a press that says it", async () => {
    const s = barSetup([plan(plain), plan(restarts)]);
    await waiting(s);
    // The wait of the change itself is over.
    await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
    s.speech.turns();
    await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS - 1);
    await s.actions.resume("a", false, true);
    expect(s.resume).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    await s.actions.resume("a", false, true);
    expect(s.resume).toHaveBeenCalledTimes(1);
  });

  // Each row: what happened to the sentence of the bar's plan, and whether a press after it says it first or runs.
  it.each<[string, "says" | "runs", ResumePlanAnswer[], (s: Setup) => Promise<unknown>]>([
    ["a later load brought it, and it waits its turn", "says", [plan(plain), plan(restarts)], waiting],
    [
      "a load after a refusal brought it",
      "says",
      [plan(plain), refused(noDirectory), plan(restarts)],
      async (s) => {
        await waiting(s);
        await s.reload();
      },
    ],
    [
      "the reload after a refused click brought it",
      "says",
      [plan(plain), plan(restarts)],
      async (s) => {
        await s.up();
        s.speech.busy = true;
        s.resume.mockResolvedValueOnce({ ok: false, reason: "Refused." });
        await s.actions.resume("a", false, true);
        await s.flush();
      },
    ],
    [
      "only the note changed",
      "says",
      [plan(restarts), plan(other)],
      waiting,
    ],
    [
      "its turn came off screen and was dropped",
      "says",
      [plan(plain), plan(restarts)],
      async (s) => {
        await waiting(s);
        await away(s, s.speech.turns);
      },
    ],
    [
      "a load landed while it waited",
      "says",
      [plan(plain), plan(restarts)],
      async (s) => {
        await waiting(s);
        await s.actions.loadResumePlan("a");
      },
    ],
    [
      "a load landed while the tab was away",
      "says",
      [plan(plain), plan(restarts)],
      async (s) => {
        await waiting(s);
        await away(s, () => s.actions.loadResumePlan("a"));
      },
    ],
    [
      "a load brought it with the tab on screen",
      "says",
      [plan(plain), plan(restarts)],
      async (s) => {
        await s.up();
        s.speech.busy = true;
        await s.actions.loadResumePlan("a");
      },
    ],
    [
      "a load brought it while the tab was away",
      "says",
      [plan(plain), plan(restarts)],
      async (s) => {
        await s.up();
        s.speech.busy = true;
        await away(s, () => s.actions.loadResumePlan("a"));
      },
    ],
    [
      "the first load showed it",
      "runs",
      [plan(restarts)],
      async (s) => {
        s.speech.busy = true;
        await s.up();
      },
    ],
    [
      "its turn came",
      "runs",
      [plan(plain), plan(restarts)],
      async (s) => {
        await waiting(s);
        s.speech.turns();
      },
    ],
    [
      "a press said it",
      "runs",
      [plan(plain), plan(restarts)],
      async (s) => {
        await waiting(s);
        await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
        await s.actions.resume("a", false, true);
      },
    ],
    [
      "the keys moved to Resume",
      "runs",
      [plan(plain), refused(noDirectory), plan(restarts)],
      async (s) => {
        await waiting(s);
        s.keys.onCheckAgain = true;
        await s.reload();
        // The redraw gives Resume the keys "Check again" had.
        s.keys.onResume = true;
      },
    ],
    [
      "Check again brought it, with the keys elsewhere",
      "says",
      [plan(plain), refused(noDirectory)],
      async (s) => {
        await waiting(s);
        s.recheckPlan.mockResolvedValue(plan(restarts));
        await s.actions.recheckResumePlan("a");
      },
    ],
    [
      "a menu's Resume of the refused bar brought it",
      "says",
      [plan(plain), refused(noDirectory)],
      async (s) => {
        await waiting(s);
        s.recheckPlan.mockResolvedValue(plan(restarts));
        await s.actions.resume("a");
      },
    ],
    [
      "the plan lost its note",
      "runs",
      [plan(plain), plan(restarts), plan(plain)],
      async (s) => {
        await waiting(s);
        await s.reload();
      },
    ],
    [
      "the plan went back to the note last heard",
      "runs",
      [plan(restarts), plan(other), plan(restarts)],
      async (s) => {
        await waiting(s);
        await s.reload();
      },
    ],
  ])("%s: a press %s", async (_name, outcome, answers, happen) => {
    const s = barSetup(answers);
    await happen(s);
    await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
    const runs = () => s.resume.mock.calls.length;
    const before = runs();
    s.aloud.length = 0;
    await s.actions.resume("a", false, true);
    if (outcome === "says") {
      expect(runs()).toBe(before);
      expect(s.aloud).toEqual([`at once: ${s.shown()?.ok ? (s.shown() as { plan: ResumePlan }).plan.note : ""}`]);
      await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
      await s.actions.resume("a", false, true);
    } else expect(s.aloud).toEqual([]);
    expect(runs()).toBe(before + 1);
  });

  const pressAgain = "toast: Press Resume to run what the bar shows.";
  const checkAgain = (s: Setup) => s.actions.recheckResumePlan("a");
  const menuResume = (s: Setup) => s.actions.resume("a");

  /** Tab a's bar is up on a refusal, and the next look brings a plan with a note. */
  const onRefusal = async (row: Partial<SessionInfo> = {}) => {
    const s = barSetup([refused(noDirectory)], row);
    await s.up();
    s.recheckPlan.mockResolvedValue(plan(restarts));
    s.resumePlan.mockResolvedValue(plan(restarts));
    return s;
  };

  it.each([
    ["Check again with the keys elsewhere", checkAgain, [note]],
    ["a menu's Resume, after its toast", menuResume, [pressAgain, note]],
  ])("says a rechecked plan's note once, in its turn: %s", async (_name, ask, heard) => {
    const s = await onRefusal();
    const log = said(s.actions);
    await ask(s);
    await vi.advanceTimersByTimeAsync(0);
    expect(log).toEqual(heard);
    // Heard, so a later load of the same plan adds nothing.
    await s.actions.loadResumePlan("a");
    expect(log).toEqual(heard);
  });

  it.each([
    ["the bar's own Check again", false, (s: Setup) => s.actions.recheckResumePlan("a", true), []],
    ["a menu's Resume with the keys on Check again", true, menuResume, [pressAgain]],
  ])("says no rechecked note where the keys move to Resume, and the next press runs: %s", async (_name, onCheckAgain, ask, heard) => {
    const s = await onRefusal();
    const log = said(s.actions);
    s.keys.onCheckAgain = onCheckAgain;
    await ask(s);
    // The redraw gives Resume the keys "Check again" had.
    s.keys.onResume = true;
    await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
    expect(log).toEqual(heard);
    await s.actions.resume("a", false, true);
    expect(s.resume).toHaveBeenCalledTimes(1);
  });

  // The redraw gives Resume the keys, and a command takes them on before they have stayed: one rule for both ways (#556).
  describe("the keys that Check again moved to Resume", () => {
    const moved = async () => {
      const s = await onRefusal();
      await s.actions.recheckResumePlan("a", true);
      return s;
    };

    it("have the note said, in its turn, where they have gone a quarter of a second later", async () => {
      const s = await moved();
      expect(RESUME_KEYS_STAY_MS).toBe(250);
      await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS - 1);
      expect(s.aloud).toEqual([]);
      await vi.advanceTimersByTimeAsync(1);
      expect(s.aloud).toEqual([note]);
    });

    it("leave the note unheard until then, so a press says it and runs nothing", async () => {
      const s = await moved();
      s.keys.onResume = true;
      await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS - 1);
      await s.actions.resume("a", false, true);
      expect(s.resume).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
      expect(s.aloud).toEqual([`at once: ${note}`]);
    });

    // What the keys do on a bar nobody sees reads nothing: the note is said as the tab comes back.
    it("are asked nothing of a bar that has left the screen", async () => {
      const s = await moved();
      s.keys.onResume = true;
      s.context.selectedId = "b";
      await s.see(false);
      await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
      expect(s.aloud).toEqual([]);
      s.context.selectedId = "a";
      await s.see();
      expect(s.aloud).toEqual([note]);
    });

    it("are asked nothing once the window has gone", async () => {
      const s = await moved();
      s.actions.dispose();
      await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
      expect(s.aloud).toEqual([]);
    });
  });

  // A browser page is a webview of its own: `document.activeElement` goes on naming the bar's button while a page has the
  // keys, and nothing reads it there (#556).
  describe("a browser page and the bar's buttons", () => {
    /** The button of tab a's bar that `document.activeElement` names. */
    let named: "data-resume" | "data-check-again" | undefined;
    const clickIntoPage = () => dispatchPage({ type: "focus", key: "b/p", focused: true });
    beforeEach(() => {
      named = undefined;
      vi.stubGlobal("document", { get activeElement() { return { getAttribute: (name: string) => (name === named ? "a" : null) }; } });
      dispatchPage({ type: "opening", key: "b/p" });
    });
    afterEach(() => {
      vi.unstubAllGlobals();
      dispatchPage({ type: "gone" });
    });
    const onPage = async () => {
      const s = await onRefusal();
      s.keys.real = true;
      return s;
    };

    it.each([
      ["a page has them at the quarter second", true, [note]],
      ["no page has them", false, []],
    ])("says a rechecked note only where Resume was not read with it: %s", async (_name, clicked, heard) => {
      const s = await onPage();
      await s.actions.recheckResumePlan("a", true);
      named = "data-resume";
      if (clicked) clickIntoPage();
      await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
      expect(s.aloud).toEqual(heard);
    });

    // The keys aren't on "Check again" to move to Resume with it.
    it("says a note at once where a page has the keys as a load's answer lands, Check again still named", async () => {
      const s = await onPage();
      named = "data-check-again";
      clickIntoPage();
      await s.reload();
      expect(s.aloud).toEqual([note]);
    });
  });

  // The keys' time on Resume is the sentence's that was on the bar: once the plan says something else, it counts for nothing.
  describe("a plan that changes while the keys are still to be asked after", () => {
    /** "Check again" brought a plan with a note, and the keys moved to Resume and stay there. */
    const moved = async (row: Partial<SessionInfo> = {}) => {
      const s = await onRefusal(row);
      await s.actions.recheckResumePlan("a", true);
      s.keys.onResume = true;
      return s;
    };
    const load = async (s: Setup, answer: ResumePlanAnswer) => {
      s.resumePlan.mockResolvedValue(answer);
      await s.actions.loadResumePlan("a");
    };

    it("says the note again where it comes back after another, and no press runs it after the other was last heard", async () => {
      const s = await moved();
      await load(s, plan(other));
      await load(s, plan(restarts));
      await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
      expect(s.aloud).toEqual([other.note, note]);
    });

    it.each([
      ["a tab with no terminal", { state: { kind: "ended" } } as Partial<SessionInfo>],
      ["an exited tab", {} as Partial<SessionInfo>],
    ])("says the refusal the bar showed before, as a refusal is said: %s", async (_name, row) => {
      const s = await moved(row);
      await load(s, refused(noDirectory));
      await vi.advanceTimersByTimeAsync(60_000);
      expect(s.aloud).toEqual([noDirectory]);
    });
  });

  // A refusal has no note for the keys to read, so nothing waits on them.
  it("asks again for a refused ended tab that comes back on screen, where the keys land on Resume", async () => {
    const s = barSetup([refused(noDirectory)], { state: { kind: "ended" } } as Partial<SessionInfo>);
    await s.up();
    s.context.selectedId = "b";
    await s.see(false);
    s.context.selectedId = "a";
    await s.see();
    expect(s.resumePlan).toHaveBeenCalledTimes(2);
  });

  // The new bar's own note waits its turn under the same key: a turn the old bar asked for would take its place.
  it("asks nothing of the keys for a bar that has gone, though another has come", async () => {
    const s = await onRefusal();
    await s.actions.recheckResumePlan("a", true);
    s.speech.busy = true;
    s.actions.forgetResumePlan("a");
    await s.actions.loadResumePlan("a");
    await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
    expect(s.speech.waiting).toEqual([]);
  });

  it("asks after the keys from their last landing, not an earlier one", async () => {
    const s = await onRefusal({ state: { kind: "ended" } } as Partial<SessionInfo>);
    let answer: (a: ResumePlanAnswer) => void = () => {};
    s.recheckPlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
    const checked = s.actions.recheckResumePlan("a", true);
    /** An overlay goes up, and as it goes the keys come back to Resume. */
    const land = async () => {
      s.overlay.blocked = true;
      await s.see();
      s.overlay.blocked = false;
      await s.see();
    };
    s.overlay.blocked = true;
    await s.see();
    answer(plan(restarts));
    await checked;
    s.overlay.blocked = false;
    await s.see();
    await vi.advanceTimersByTimeAsync(100);
    await land();
    // The first landing's time is up, and the keys are there.
    await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS - 50);
    s.keys.onResume = false;
    await vi.advanceTimersByTimeAsync(50);
    expect(s.aloud).toEqual([note]);
  });

  // Its note waits for the keys' timer, so the bar has no reason to ask the core again.
  it("asks the core nothing more on coming back to a tab whose keys land on Resume", async () => {
    const s = await onRefusal({ state: { kind: "ended" } } as Partial<SessionInfo>);
    s.speech.busy = true;
    await s.actions.recheckResumePlan("a");
    await away(s, s.speech.turns);
    await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
    expect(s.resumePlan).toHaveBeenCalledTimes(1);
    expect(s.aloud).toEqual([]);
  });

  it("says a rechecked refusal in its toast only, though a load that follows brings it again", async () => {
    const s = barSetup([refused(noDirectory)]);
    await s.up();
    const log = said(s.actions);
    s.recheckPlan.mockResolvedValue(refused(notReady));
    s.resumePlan.mockResolvedValue(refused(notReady));
    await s.actions.recheckResumePlan("a");
    await s.reload();
    expect(log).toEqual([`toast: ${notReady}`]);
  });

  // The ask that waited for the recheck can land before the handover, with a refusal: the plan's note is gone by then.
  it("hands over nothing where the bar has gone back to a refusal", async () => {
    const s = barSetup([refused(noDirectory)]);
    await s.up();
    let answer: (a: ResumePlanAnswer) => void = () => {};
    s.recheckPlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
    const pressed = s.actions.resume("a");
    await leaveAndReturn(s);
    s.resumePlan.mockResolvedValue(refused(notReady));
    answer(plan(restarts));
    await pressed;
    await vi.advanceTimersByTimeAsync(0);
    expect(s.shown()).toEqual(refused(notReady));
    expect(s.aloud).toEqual([notReady]);
  });

  // A popup over the bar takes the keys straight back from Resume, so its description is not what says the note.
  it.each([
    ["its turn has come", false, note],
    ["it still waits", true, `at once: ${note}`],
  ])("says the note and restarts nothing where a popup holds the keys as Check again is answered: %s", async (_name, busy, heard) => {
    const s = await onRefusal();
    s.speech.busy = busy;
    let answer: (a: ResumePlanAnswer) => void = () => {};
    s.recheckPlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
    const checked = s.actions.recheckResumePlan("a", true);
    s.popup.open = true;
    answer(plan(restarts));
    await checked;
    s.popup.open = false;
    await s.actions.resume("a");
    expect(s.aloud).toEqual([heard]);
    expect(s.resume).not.toHaveBeenCalled();
  });

  // Focus doesn't move onto a button that has it, so nothing reads the note it now describes (#556).
  it.each([
    ["an exited tab", {} as Partial<SessionInfo>],
    ["a tab with no terminal", { state: { kind: "ended" } } as Partial<SessionInfo>],
  ])("says the note of the bar's own Check again where the keys are already on Resume as it is answered: %s", async (_name, row) => {
    const s = await onRefusal(row);
    let answer: (a: ResumePlanAnswer) => void = () => {};
    s.recheckPlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
    const checked = s.actions.recheckResumePlan("a", true);
    s.keys.onResume = true;
    answer(plan(restarts));
    await checked;
    expect(s.aloud).toEqual([note]);
  });

  // The keys didn't come to Resume just now, so seeing the bar again reads nothing with them.
  it("says a note that waited its turn where the bar is seen again with the keys already on Resume", async () => {
    const s = await onRefusal({ state: { kind: "ended" } } as Partial<SessionInfo>);
    s.speech.busy = true;
    s.keys.onResume = true;
    await s.actions.recheckResumePlan("a", true);
    await s.see();
    await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
    s.speech.turns();
    expect(s.aloud).toEqual([note]);
  });

  // The palette and Settings give the keys back to Resume as they go, where it is read with the note (#556).
  describe("an ended tab's Check again answered under a popup that keeps the keys from Resume", () => {
    /** Its button was pressed, and the popup was up before the answer. `hides`: it hides the terminals too. */
    const underPopup = async (hides: boolean) => {
      const s = await onRefusal({ state: { kind: "ended" } } as Partial<SessionInfo>);
      let answer: (a: ResumePlanAnswer) => void = () => {};
      s.recheckPlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
      const checked = s.actions.recheckResumePlan("a", true);
      s.popup.open = true;
      s.overlay.blocked = true;
      s.context.terminalsHidden = hides;
      await s.see();
      answer(plan(restarts));
      await checked;
      return s;
    };
    const goes = async (s: Setup) => {
      s.popup.open = false;
      s.overlay.blocked = false;
      s.context.terminalsHidden = false;
      await s.see();
    };

    it.each([
      ["the palette", false],
      ["Settings, which hides the terminals", true],
    ])("says nothing beside Resume read with it as the keys come back from %s", async (_name, hides) => {
      const s = await underPopup(hides);
      await goes(s);
      await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
      expect(s.aloud).toEqual([]);
      await s.actions.resume("a", false, true);
      expect(s.resume).toHaveBeenCalledTimes(1);
    });

    it("says it once, in its turn, where the keys stay elsewhere as the popup goes", async () => {
      const s = await underPopup(false);
      expect(s.aloud).toEqual([]);
      s.keys.elsewhere = true;
      await goes(s);
      await s.see();
      expect(s.aloud).toEqual([note]);
    });

    // A palette command that shows a panel takes them on from Resume within a frame: not a word of it was read (#556).
    it("says it, in its turn, where the keys leave Resume as soon as they come back to it", async () => {
      const s = await underPopup(false);
      await goes(s);
      s.keys.onResume = false;
      await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
      expect(s.aloud).toEqual([note]);
      await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
      await s.actions.resume("a", false, true);
      expect(s.resume).toHaveBeenCalledTimes(1);
    });

    it("says it at a press made before the keys have stayed there, which starts nothing", async () => {
      const s = await underPopup(false);
      await goes(s);
      await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS - 1);
      await s.actions.resume("a", false, true);
      expect(s.resume).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
      expect(s.aloud).toEqual([`at once: ${note}`]);
    });

    it("says nothing where the plan is loaded again before the keys have stayed, and they do", async () => {
      const s = await underPopup(false);
      await goes(s);
      await s.actions.loadResumePlan("a");
      await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
      expect(s.aloud).toEqual([]);
      await s.actions.resume("a", false, true);
      expect(s.resume).toHaveBeenCalledTimes(1);
    });

    it("says only the new note where the plan changes before the keys have stayed", async () => {
      const s = await underPopup(false);
      await goes(s);
      s.speech.busy = true;
      s.resumePlan.mockResolvedValue(plan(other));
      await s.actions.loadResumePlan("a");
      await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
      s.speech.turns();
      expect(s.aloud).toEqual([other.note]);
    });

    // A request that failed says nothing (#555), and the popup's going is no press.
    it("says nothing as the popup goes where a load has failed while the note waited", async () => {
      const s = await underPopup(false);
      s.resumePlan.mockRejectedValueOnce(new Error("offline"));
      await s.actions.loadResumePlan("a");
      s.keys.elsewhere = true;
      await goes(s);
      await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
      expect(s.shown()).toEqual(refused("Couldn't resume the session: Error: offline"));
      expect(s.aloud).toEqual([]);
    });

    it("says it at a press made while the popup is up, which starts nothing", async () => {
      const s = await underPopup(false);
      await s.actions.resume("a");
      expect(s.aloud).toEqual([`at once: ${note}`]);
      expect(s.resume).not.toHaveBeenCalled();
      await goes(s);
      expect(s.aloud).toEqual([`at once: ${note}`]);
    });
  });

  // The bar showed a refusal since, so what it shows now is news, though its words were heard before.
  it("says the note of a rechecked plan though it was heard before the refusal", async () => {
    const s = barSetup([plan(restarts), refused(noDirectory)]);
    const log = said(s.actions);
    await s.up();
    await s.reload();
    log.length = 0;
    s.recheckPlan.mockResolvedValue(plan(restarts));
    await s.actions.resume("a");
    await vi.advanceTimersByTimeAsync(0);
    expect(log).toEqual([pressAgain, note]);
  });

  it("says the note at a press made before the recheck has handed it over, and hands over nothing more", async () => {
    const s = await onRefusal();
    await s.actions.resume("a");
    await s.actions.resume("a", false, true);
    await vi.advanceTimersByTimeAsync(0);
    expect(s.aloud).toEqual([`at once: ${note}`]);
    expect(s.resume).not.toHaveBeenCalled();
  });

  // The window loads again once a Resume is no longer out.
  it.each([
    ["an exited tab", {} as Partial<SessionInfo>],
    ["a tab with no terminal", { state: { kind: "ended" } } as Partial<SessionInfo>],
  ])("says a rechecked plan's note once where a load follows before its turn: %s", async (_name, row) => {
    const s = await onRefusal(row);
    s.speech.busy = true;
    await s.actions.resume("a");
    await s.actions.loadResumePlan("a");
    await vi.advanceTimersByTimeAsync(0);
    s.speech.turns();
    expect(s.aloud).toEqual([note]);
  });

  it("says a menu's rechecked note to a tab off screen once it is back, where the tab keeps its terminal", async () => {
    const s = await onRefusal(exited);
    s.context.selectedId = "b";
    await s.see(false);
    await s.actions.resume("a");
    await vi.advanceTimersByTimeAsync(0);
    expect(s.aloud).toEqual([]);
    s.context.selectedId = "a";
    await s.see();
    expect(s.aloud).toEqual([note]);
  });

  it("leaves it to Resume's description where coming to the tab puts the keys there", async () => {
    const s = await onRefusal({ state: { kind: "ended" } } as Partial<SessionInfo>);
    s.context.selectedId = "b";
    await s.see(false);
    await s.actions.resume("a");
    await vi.advanceTimersByTimeAsync(0);
    s.context.selectedId = "a";
    await s.see();
    await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
    expect(s.aloud).toEqual([]);
    await s.actions.resume("a", false, true);
    expect(s.resume).toHaveBeenCalledTimes(1);
  });

  // A press from a menu or the palette that only spoke would show nothing of the tab (#541, #555).
  describe("Resume from a menu, on a tab whose bar is off screen with its sentence unheard, shows the bar", () => {
    const leaves = async (s: Setup) => {
      s.context.selectedId = "b";
      await s.see(false);
    };
    const comes = async (s: Setup) => {
      s.context.selectedId = "a";
      await s.see();
    };
    const nothingYet = (s: Setup) => {
      expect(s.select).toHaveBeenCalledExactlyOnceWith("a");
      expect(s.aloud).toEqual([]);
      expect(s.resume).not.toHaveBeenCalled();
      expect(s.actions.getState().resuming).toEqual([]);
    };

    it.each([
      ["once its turn and the wait are over", false],
      ["saying it first where its turn has not come", true],
    ])("on an exited tab a load has brought a note, whose next press there runs %s", async (_name, busy) => {
      const s = barSetup([plan(stoppedShell), plan(noted)], exited);
      await s.up();
      await leaves(s);
      await s.actions.loadResumePlan("a");
      await s.actions.resume("a");
      nothingYet(s);
      s.speech.busy = busy;
      await comes(s);
      expect(s.aloud).toEqual(busy ? [] : [noted.note]);
      await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
      if (busy) {
        await s.actions.resume("a", false, true);
        expect(s.aloud).toEqual([`at once: ${noted.note}`]);
        expect(s.resume).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
      }
      await s.actions.resume("a", false, true);
      expect(s.resume).toHaveBeenCalledTimes(1);
    });
  });

  // Its toast is about that tab, and "Press Resume to run what the bar shows." is only true of a bar in sight (#555).
  describe("Resume from a menu, on a refused bar off screen, shows the bar at that press", () => {
    /** A tab with no terminal, refused, with another tab in front of it. */
    const elsewhere = async () => {
      const s = await onRefusal({ state: { kind: "ended" } } as Partial<SessionInfo>);
      s.context.selectedId = "b";
      await s.see(false);
      // The window puts the tab it is told to in front, ahead of the bar being drawn.
      s.select.mockImplementation(() => void (s.context.selectedId = "a"));
      return s;
    };
    const comes = async (s: Setup) => {
      s.context.selectedId = "a";
      await s.see();
    };

    it("checks and starts nothing, and Resume read with the plan that landed first runs at the next press", async () => {
      const s = await elsewhere();
      const log = said(s.actions);
      await s.actions.resume("a");
      await vi.advanceTimersByTimeAsync(0);
      expect(s.select).toHaveBeenCalledExactlyOnceWith("a");
      expect(s.recheckPlan).toHaveBeenCalledTimes(1);
      expect(s.resume).not.toHaveBeenCalled();
      await comes(s);
      await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
      expect(log).toEqual([pressAgain]);
      await s.actions.resume("a", false, true);
      expect(s.resume).toHaveBeenCalledTimes(1);
    });

    it.each([
      ["said in its turn", false, note],
      ["said by a press made before its turn, which runs nothing", true, `at once: ${note}`],
    ])("says the plan's note where the bar is drawn before the plan lands: %s", async (_name, busy, heard) => {
      const s = await elsewhere();
      let answer: (a: ResumePlanAnswer) => void = () => {};
      s.recheckPlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
      const pressed = s.actions.resume("a");
      expect(s.select).toHaveBeenCalledExactlyOnceWith("a");
      await comes(s);
      s.speech.busy = busy;
      answer(plan(restarts));
      await pressed;
      await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
      if (busy) {
        await s.actions.resume("a", false, true);
        expect(s.resume).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
      }
      expect(s.aloud).toEqual([heard]);
      await s.actions.resume("a", false, true);
      expect(s.resume).toHaveBeenCalledTimes(1);
    });

    it("with the refusal's toast where the check refuses again", async () => {
      const s = await elsewhere();
      s.recheckPlan.mockResolvedValue(refused(noDirectory));
      await s.actions.resume("a");
      expect(s.select).toHaveBeenCalledExactlyOnceWith("a");
      expect(s.actions.getState().toast?.text).toBe(noDirectory);
      expect(s.resume).not.toHaveBeenCalled();
    });
  });

  // The window gives Resume the keys as it draws the tab again: after a covering pane or History as after another tab. A
  // full-window sheet leaves it drawn and keeps the keys from it: what its going reads is where they land (#556).
  it.each([
    ["a covering pane or History, which stops drawing it", { drawn: false, sheet: false, elsewhere: false }, []],
    ["a full-window sheet that leaves the keys on nothing, so Resume takes them", { drawn: true, sheet: true, elsewhere: false }, []],
    ["a full-window sheet that gives them back elsewhere", { drawn: true, sheet: true, elsewhere: true }, [note]],
  ])("says a rechecked note on coming back only where the keys don't come to Resume: %s", async (_name, under, heard) => {
    const s = await onRefusal({ state: { kind: "ended" } } as Partial<SessionInfo>);
    s.context.terminalsHidden = true;
    s.overlay.blocked = under.sheet;
    await s.see(under.drawn);
    await s.actions.resume("a");
    await vi.advanceTimersByTimeAsync(0);
    s.keys.elsewhere = under.elsewhere;
    s.overlay.blocked = false;
    s.context.terminalsHidden = false;
    await s.see();
    expect(s.aloud).toEqual(heard);
  });

  /** A tab with no terminal, rechecked from a menu while it was away: its note hasn't been said. */
  const rechecked = async () => {
    const s = await onRefusal({ state: { kind: "ended" } } as Partial<SessionInfo>);
    s.context.selectedId = "b";
    await s.see(false);
    await s.actions.resume("a");
    await vi.advanceTimersByTimeAsync(0);
    return s;
  };

  // The guard is not only for exited tabs, which keep a terminal: an ended tab's press would start it unseen (#556).
  it("shows the bar, and starts nothing, for a menu's Resume of an ended tab off screen with its plan unheard", async () => {
    const s = await rechecked();
    s.select.mockClear();
    await s.actions.resume("a");
    expect(s.select).toHaveBeenCalledExactlyOnceWith("a");
    expect(s.aloud).toEqual([]);
    expect(s.resume).not.toHaveBeenCalled();
    expect(s.actions.getState().resuming).toEqual([]);
  });

  it("says a rechecked note to a tab a link has shown, where Resume has no keys to be read with", async () => {
    const s = await rechecked();
    s.link.held = true;
    s.context.selectedId = "a";
    await s.see();
    expect(s.aloud).toEqual([note]);
  });

  it("says a rechecked note to a tab drawn again under a popup, which keeps the keys from Resume", async () => {
    const s = await rechecked();
    s.popup.open = true;
    s.context.selectedId = "a";
    await s.see();
    expect(s.aloud).toEqual([note]);
    await s.actions.resume("a");
    expect(s.resume).not.toHaveBeenCalled();
  });

  // The Reopen bar is in no focus guard's list, and the window keeps the keys from Resume under it (#556).
  it.each([
    ["said in its turn", false, note],
    ["said by a press made before its turn, which runs nothing", true, `at once: ${note}`],
  ])("says a rechecked note to a tab drawn again under the Reopen bar: %s", async (_name, busy, heard) => {
    const s = await rechecked();
    s.speech.busy = busy;
    s.overlay.blocked = true;
    s.context.selectedId = "a";
    await s.see();
    await s.actions.resume("a", false, true);
    expect(s.aloud).toEqual([heard]);
    expect(s.resume).not.toHaveBeenCalled();
  });

  // The Departures board keeps the keys from Resume and hides the terminals (#556).
  // A menu's Resume under Departures puts the bar in sight, so its note is said whatever the keys read (#559).
  it.each([
    ["read with Resume where the keys come there as it goes", false, false, []],
    ["said where they stay elsewhere", true, true, [note]],
    ["said though they come there, where a menu's Resume waits for it", false, true, [note]],
  ])("counts a rechecked note unheard while a tab is drawn under Departures: %s", async (_name, elsewhere, pressed, heard) => {
    const s = await rechecked();
    s.overlay.blocked = true;
    s.context.terminalsHidden = true;
    s.context.selectedId = "a";
    await s.see();
    if (pressed) await s.actions.resume("a");
    expect(s.resume).not.toHaveBeenCalled();
    expect(s.aloud).toEqual([]);
    s.keys.elsewhere = elsewhere;
    s.overlay.blocked = false;
    s.context.terminalsHidden = false;
    await s.see();
    expect(s.aloud).toEqual(heard);
  });

  it("says a note that waited its turn once, where the keys leave Resume as soon as they land", async () => {
    const s = await rechecked();
    s.speech.busy = true;
    s.link.held = true;
    s.context.selectedId = "a";
    await s.see();
    s.link.held = false;
    await s.see();
    s.keys.onResume = false;
    // Its first turn comes while the keys are still to be asked after.
    s.speech.turns();
    await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
    s.speech.turns();
    expect(s.aloud).toEqual([note]);
  });

  it("counts it heard where the link's hold ends and Resume takes the keys, before its turn", async () => {
    const s = await rechecked();
    s.speech.busy = true;
    s.link.held = true;
    s.context.selectedId = "a";
    await s.see();
    s.link.held = false;
    await s.see();
    s.speech.turns();
    await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
    expect(s.aloud).toEqual([]);
    await s.actions.resume("a", false, true);
    expect(s.resume).toHaveBeenCalledTimes(1);
  });

  // The bar was given the keys once already: that is not this time, when a sheet goes and gives them back elsewhere.
  it("doesn't lose a note rechecked under a sheet on a tab that had been left and come back to", async () => {
    const s = await onRefusal({ state: { kind: "ended" } } as Partial<SessionInfo>);
    // The refusal stays through the leaving and the coming back, whose own ask would otherwise bring the plan.
    s.resumePlan.mockResolvedValue(refused(noDirectory));
    s.context.selectedId = "b";
    await s.see(false);
    s.context.selectedId = "a";
    await s.see();
    s.context.terminalsHidden = true;
    s.overlay.blocked = true;
    await s.see();
    await s.actions.recheckResumePlan("a");
    s.resumePlan.mockResolvedValue(plan(restarts));
    expect(s.aloud).toEqual([]);
    s.keys.elsewhere = true;
    s.overlay.blocked = false;
    s.context.terminalsHidden = false;
    await s.see();
    expect(s.aloud).toEqual([note]);
  });

  it.each([
    ["the window goes away", (s: Setup) => s.actions.dispose()],
    ["its bar goes", (s: Setup) => s.actions.forgetResumePlan("a")],
  ])("leaves no timer of that handover when %s", async (_name, go) => {
    const s = await onRefusal();
    await s.actions.resume("a");
    s.actions.dismissToast();
    expect(vi.getTimerCount()).toBe(1);
    go(s);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("says an unheard note at a press from a menu or the palette, and runs at the next", async () => {
    const s = barSetup([plan(plain), plan(restarts)]);
    await waiting(s);
    await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
    s.aloud.length = 0;
    await s.actions.resume("a");
    expect(s.aloud).toEqual([`at once: ${note}`]);
    expect(s.resume).not.toHaveBeenCalled();
    expect(s.actions.getState().resuming).toEqual([]);
    await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
    await s.actions.resume("a");
    expect(s.resume).toHaveBeenCalledTimes(1);
  });

  it("says a note again after a plan with none that landed once the tab had left", async () => {
    const s = barSetup([plan(plain), plan(restarts)]);
    await s.up();
    await s.reload();
    let answer: (a: ResumePlanAnswer) => void = () => {};
    s.resumePlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
    await s.reload();
    s.resumePlan.mockResolvedValue(plan(plain));
    await away(s, async () => {
      answer(plan(plain));
      await s.flush();
    });
    s.resumePlan.mockResolvedValue(plan(restarts));
    await s.reload();
    expect(s.aloud).toEqual([note, note]);
  });

  const exited = { state: { kind: "exited", code: 1 } } as Partial<SessionInfo>;

  // An exited tab keeps its terminal, so coming to it never puts the keys on Resume: only the announcer says its note (#555).
  it.each([
    ["on screen", (s: Setup) => s.actions.loadResumePlan("a")],
    ["off screen, once it is back", (s: Setup) => away(s, () => s.actions.loadResumePlan("a"))],
  ])("says once, in its turn, the note a later load brings an exited tab %s", async (_name, load) => {
    const s = barSetup([plan(stoppedShell), plan(noted)], exited);
    await s.up();
    s.speech.busy = true;
    await load(s);
    expect(s.aloud).toEqual([]);
    s.speech.turns();
    await s.actions.loadResumePlan("a");
    s.speech.turns();
    expect(s.aloud).toEqual([noted.note]);
  });

  it("says nothing for a later load's note on a tab with no terminal, whose one press still resumes it", async () => {
    const s = barSetup([plan(stoppedShell), plan(noted)], { state: { kind: "ended" } } as Partial<SessionInfo>);
    await s.up();
    await away(s, () => s.actions.loadResumePlan("a"));
    await s.actions.resume("a", false, true);
    expect(s.aloud).toEqual([]);
    expect(s.resume).toHaveBeenCalledTimes(1);
  });

  it("says once, in its turn, the note a load brings an exited tab on screen, and nothing for the same one again", async () => {
    const s = barSetup([plan(plain), plan(restarts)]);
    await s.up();
    s.speech.busy = true;
    await s.actions.loadResumePlan("a");
    expect(s.aloud).toEqual([]);
    s.speech.turns();
    await s.actions.loadResumePlan("a");
    s.speech.turns();
    expect(s.aloud).toEqual([note]);
  });

  /** A press has just said the waiting note. */
  async function justSaid(answers: ResumePlanAnswer[]) {
    const s = barSetup(answers);
    await waiting(s);
    await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
    await s.actions.resume("a", false, true);
    expect(s.aloud).toEqual([`at once: ${note}`]);
    return s;
  }

  // A double-click, or Enter held down, must not say the sentence and run it.
  it("runs nothing and says nothing more for a press right after the one that said the note", async () => {
    const s = await justSaid([plan(plain), plan(restarts)]);
    await vi.advanceTimersByTimeAsync(200);
    await s.actions.resume("a", false, true);
    await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS - 201);
    await s.actions.resume("a");
    expect(s.resume).not.toHaveBeenCalled();
    expect(s.aloud).toEqual([`at once: ${note}`]);
    await vi.advanceTimersByTimeAsync(1);
    await s.actions.resume("a", false, true);
    expect(s.resume).toHaveBeenCalledTimes(1);
  });

  it("ends that wait at Check again", async () => {
    const s = await justSaid([plan(plain), plan(restarts)]);
    s.recheckPlan.mockResolvedValue(plan(restarts));
    await s.actions.recheckResumePlan("a");
    await s.actions.resume("a", false, true);
    expect(s.resume).toHaveBeenCalledTimes(1);
  });

  it("starts that wait again where the bar changes by itself", async () => {
    const s = await justSaid([plan(plain), plan(restarts), plan(otherLine)]);
    await vi.advanceTimersByTimeAsync(1000);
    await s.reload();
    await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS - 1000);
    await s.actions.resume("a", false, true);
    expect(s.resume).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1000);
    await s.actions.resume("a", false, true);
    expect(s.resume).toHaveBeenCalledTimes(1);
  });

  it("leaves no timer of that wait when the window goes away", async () => {
    const s = await justSaid([plan(plain), plan(restarts)]);
    expect(vi.getTimerCount()).toBe(1);
    s.actions.dispose();
    expect(vi.getTimerCount()).toBe(0);
  });

  const lost = "Claude Code no longer has this conversation, so Resume opens the shell.";
  const shell: ResumePlan = { start: { kind: "shell", profile: "PowerShell" }, directory: "C:\\x" };
  const stoppedTab = { state: { kind: "ended" } } as Partial<SessionInfo>;

  // A stopped tab's own loads are silent: what a refused click's reload brings is not, and stays unheard under the next.
  it.each([
    ["in its turn", false],
    ["though the window loads again while it waits", true],
  ])("says the note a stopped tab's refused click brings, %s", async (_name, loadedAgain) => {
    const s = barSetup([plan(shell), plan({ ...shell, note: lost })], stoppedTab);
    await s.up();
    s.speech.busy = true;
    s.resume.mockResolvedValueOnce({ ok: false, reason: notReady });
    await s.actions.resume("a", false, true);
    await s.flush();
    if (loadedAgain) await s.actions.loadResumePlan("a");
    s.speech.turns();
    expect(s.aloud).toEqual([lost]);
  });

  it("says a dropped note on coming back though a load overtakes that ask", async () => {
    const s = barSetup([plan(plain), plan(restarts)]);
    await waiting(s);
    await away(s, s.speech.turns);
    await s.actions.loadResumePlan("a");
    s.speech.turns();
    expect(s.aloud).toEqual([note]);
  });

  // A stopped tab has no terminal: coming to it puts the keys on Resume, whose description reads the note, and a menu
  // resumes it from another tab. Its plan changes only by the window's own load.
  it.each([
    ["the bar, once the tab is back", true],
    ["a menu, from another tab", false],
  ])("runs a stopped tab's Resume at one press after a load off screen brought a note: %s", async (_name, fromBar) => {
    const shell: ResumePlan = { start: { kind: "shell", profile: "PowerShell" }, directory: "C:\\x" };
    const lost = "Claude Code no longer has this conversation, so Resume opens the shell.";
    const { actions, context, up, see, resume, aloud } = barSetup([plan(shell), plan({ ...shell, note: lost })], { state: { kind: "ended" } } as Partial<SessionInfo>);
    await up();
    context.selectedId = "b";
    await see(false);
    await actions.loadResumePlan("a");
    if (fromBar) {
      context.selectedId = "a";
      await see();
    }
    await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
    await actions.resume("a", false, fromBar);
    expect(aloud).toEqual([]);
    expect(resume).toHaveBeenCalledTimes(1);
  });

  it("never lets an older answer that lands last replace the newer one", async () => {
    const s = barSetup([plan(plain)]);
    const { actions, shown, flush } = s;
    await s.up();
    const answers = holdEach(s);
    const log = said(actions);
    await s.reload();
    await s.reload();
    answers[1]!(plan(plain));
    answers[0]!(plan(restarts));
    await flush();
    expect(shown()).toEqual(plan(plain));
    expect(log).toEqual([]);
  });

  // The second live check's row (#559): a harness launched in a tab that was never in front, left, then Resume from its row's menu.
  // Only an administrator tab's press waits for its bar (#541): any other stopped tab's starts at once.
  describe("Resume from a menu, on an administrator tab off screen whose bar never loaded, shows the bar and says so (#559)", () => {
    beforeEach(() => void (defaultRow = { elevated: true }));
    afterEach(() => void (defaultRow = {}));

    /** The press made with tab b in front, which shows the tab. Its bar is not up yet. */
    const press = async (s: Setup) => {
      s.context.selectedId = "b";
      await s.actions.resume("a");
      s.context.selectedId = "a";
    };
    /** How many Resumes went out: an administrator row's go through the window. */
    const runs = (s: Setup) => s.ask.mock.calls.filter(([command]) => command === "elevated_resume").length;
    const startsNothing = (s: Setup) => {
      expect(s.resume).not.toHaveBeenCalled();
      expect(runs(s)).toBe(0);
    };

    it("shows the tab, starts nothing, and says the note once, in its turn, after the toast", async () => {
      const s = barSetup([plan(restarts)]);
      const log = said(s.actions);
      await press(s);
      expect(s.select).toHaveBeenCalledExactlyOnceWith("a");
      startsNothing(s);
      // No toast until there is a plan to run.
      expect(log).toEqual([]);
      s.speech.busy = true;
      await s.up();
      expect(log).toEqual([pressAgain]);
      s.speech.turns();
      await s.actions.loadResumePlan("a");
      s.speech.turns();
      expect(log).toEqual([pressAgain, note]);
    });

    it("says the note at a press made before its turn, which runs nothing, and runs at the next", async () => {
      const s = barSetup([plan(restarts)]);
      await press(s);
      s.speech.busy = true;
      await s.up();
      await s.actions.resume("a", false, true);
      expect(s.aloud).toEqual([`at once: ${note}`]);
      startsNothing(s);
      await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
      await s.actions.resume("a", false, true);
      expect(runs(s)).toBe(1);
    });

    it("runs at the next press where the plan has no note", async () => {
      const s = barSetup([plan(plain)]);
      const log = said(s.actions);
      await press(s);
      await s.up();
      await s.actions.resume("a", false, true);
      expect(runs(s)).toBe(1);
      expect(log).toEqual([pressAgain, "toast: Resumed"]);
    });

    // React's StrictMode, and a bar keyed on a fact that changes, put the bar up, take it down and put it up again.
    it("says the note though the bar is made again before its plan lands", async () => {
      const s = barSetup([plan(restarts)]);
      await press(s);
      void s.actions.loadResumePlan("a");
      s.actions.forgetResumePlan("a");
      await s.up();
      expect(s.aloud).toEqual([note]);
    });

    // "Press Resume..." is only true of a bar in sight.
    it("says the note on return, and no toast, where the tab leaves before the plan lands", async () => {
      const s = barSetup([plan(restarts)]);
      const log = said(s.actions);
      await press(s);
      void s.actions.loadResumePlan("a");
      s.context.selectedId = "b";
      await s.see(false);
      expect(log).toEqual([]);
      s.context.selectedId = "a";
      await s.see();
      expect(log).toEqual([note]);
    });

    // A press is told of nothing once its tab has left: a later look is no answer to it. The note stays unheard.
    it.each([
      ["with a note", restarts, [note]],
      ["with none", plain, []],
    ])("says nothing of a press at a later look where its tab left before the answer, a plan %s", async (_name, loaded, heard) => {
      const s = barSetup([plan(loaded)]);
      const log = said(s.actions);
      await s.up();
      s.context.selectedId = "b";
      await s.see(false);
      await s.actions.resume("a");
      let answer!: (answer: ResumePlanAnswer) => void;
      s.resumePlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
      s.context.selectedId = "a";
      await s.see();
      // The tab has left again before the press's answer is in.
      s.context.selectedId = "b";
      await s.see(false);
      answer(plan(loaded));
      await s.flush();
      s.context.selectedId = "a";
      await s.see();
      await vi.advanceTimersByTimeAsync(1);
      expect(log).toEqual(heard);
    });

    // Another tab selected is the one way of leaving, and it ends the press with no toast. The note stays unheard.
    it("ends a press whose bar reports while another tab is still selected", async () => {
      const s = barSetup([plan(restarts)]);
      const log = said(s.actions);
      await s.up();
      s.context.selectedId = "b";
      await s.see(false);
      await s.actions.resume("a");
      await s.see(false);
      s.context.selectedId = "a";
      await s.see();
      await vi.advanceTimersByTimeAsync(1);
      expect(log).toEqual([note]);
    });

    it("gives no toast where the plan lands while the tab is still behind, and says the note on return", async () => {
      const s = barSetup([plan(restarts)]);
      const log = said(s.actions);
      await s.up();
      s.context.selectedId = "b";
      await s.see(false);
      await s.actions.resume("a");
      await s.actions.loadResumePlan("a");
      await vi.advanceTimersByTimeAsync(1);
      expect(log).toEqual([]);
      s.context.selectedId = "a";
      await s.see();
      expect(log).toEqual([note]);
    });

    // The bar's first plan lands behind: coming back to a tab with no terminal gives its keys nothing to read it from here.
    it.each([
      ["an exited tab", {} as Partial<SessionInfo>],
      ["a tab with no terminal", { state: { kind: "ended" } } as Partial<SessionInfo>],
    ])("says the note on return where %s left before its bar's first plan came", async (_name, row) => {
      const s = barSetup([plan(restarts)], row);
      const log = said(s.actions);
      await press(s);
      let answer!: (answer: ResumePlanAnswer) => void;
      s.resumePlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
      await s.up();
      s.context.selectedId = "b";
      await s.see(false);
      answer(plan(restarts));
      await s.flush();
      expect(log).toEqual([]);
      s.keys.elsewhere = true;
      s.context.selectedId = "a";
      await s.see();
      expect(log).toEqual([note]);
    });

    // The window can draw the pressed tab under a covering pane first, or cover it for a draw: its bar then reports from
    // off screen, though nobody has left the tab.
    describe("a tab the press is still uncovering has not been left", () => {
      const lag = 25;
      /** The core takes `lag` to answer, so the bar reports before there is an answer. */
      const slowly = (s: Setup, answer: ResumePlanAnswer) =>
        s.resumePlan.mockImplementation(() => new Promise<ResumePlanAnswer>((done) => setTimeout(() => done(answer), lag)));

      it.each([
        ["off, then on, with a note", [false, true], restarts, [pressAgain, note]],
        ["off, then on, with none", [false, true], plain, [pressAgain]],
        ["on, off, on, with a note", [true, false, true], restarts, [pressAgain, note]],
        ["on, off, on, with none", [true, false, true], plain, [pressAgain]],
      ])("gives the toast, then any note, where the bar reports %s", async (_name, reports, loaded, heard) => {
        const s = barSetup([plan(loaded)]);
        const log = said(s.actions);
        slowly(s, plan(loaded));
        await press(s);
        void s.actions.loadResumePlan("a");
        for (const drawn of reports) await s.see(drawn);
        await vi.advanceTimersByTimeAsync(lag + 1);
        expect(log).toEqual(heard);
        startsNothing(s);
      });

      /** The press, and its bar's first answer while the tab is still covered. */
      const answeredCovered = async (s: Setup) => {
        await press(s);
        void s.actions.loadResumePlan("a");
        await s.see(false);
        await vi.advanceTimersByTimeAsync(1);
      };

      it("toasts an answer that lands before the uncover, and says the note once the bar is on screen", async () => {
        const s = barSetup([plan(restarts)]);
        const log = said(s.actions);
        await answeredCovered(s);
        expect(log).toEqual([pressAgain]);
        await s.see();
        expect(log).toEqual([pressAgain, note]);
      });

      it("says that note at a press made before the uncover, which runs nothing", async () => {
        const s = barSetup([plan(restarts)]);
        const log = said(s.actions);
        await answeredCovered(s);
        await s.actions.resume("a", false, true);
        expect(log).toEqual([pressAgain, `at once: ${note}`]);
        startsNothing(s);
      });

      it("toasts a recheck answered before the uncover, and says the note once the bar is on screen", async () => {
        const s = barSetup([refused(notReady)]);
        const log = said(s.actions);
        await s.up();
        log.length = 0;
        // The window checks again for an administrator row, and is answered the plan itself.
        let answer!: (checked: ResumePlan) => void;
        s.ask.mockReturnValueOnce(new Promise<ResumePlan>((done) => (answer = done)));
        // The core has the plan from here on.
        s.resumePlan.mockResolvedValue(plan(restarts));
        s.context.selectedId = "b";
        await s.see(false);
        const pressed = s.actions.resume("a");
        s.context.selectedId = "a";
        s.context.terminalsHidden = true;
        await s.see(false);
        answer(restarts);
        await pressed;
        await vi.advanceTimersByTimeAsync(1);
        expect(log).toEqual([pressAgain]);
        s.context.terminalsHidden = false;
        await s.see();
        expect(log).toEqual([pressAgain, note]);
      });

      // The bar was off before the press and stays off: what it reports next is the first word of the other tab.
      it("gives no toast where another tab is selected from the cover, and says the note on return", async () => {
        const s = barSetup([plan(restarts)]);
        const log = said(s.actions);
        await s.up();
        s.context.selectedId = "b";
        await s.see(false);
        await s.actions.resume("a");
        s.context.selectedId = "a";
        await s.see(false);
        s.context.selectedId = "b";
        await s.see(false);
        s.context.selectedId = "a";
        await s.see();
        await vi.advanceTimersByTimeAsync(1);
        expect(log).toEqual([note]);
      });
    });

    // A request that failed is no refusal, but a bar with no plan has nothing else to show.
    it("says a first request that failed, and no toast then or later", async () => {
      const s = barSetup([plan(restarts)]);
      s.resumePlan.mockRejectedValueOnce(new Error("offline"));
      const log = said(s.actions);
      await press(s);
      await s.up();
      expect(log).toEqual(["Couldn't resume the session: Error: offline"]);
      await s.actions.loadResumePlan("a");
      await s.flush();
      expect(log.filter((line) => line === pressAgain)).toEqual([]);
    });

    // A refusal leaves Resume disabled, so nothing says to press it.
    it("says a first answer that is a refusal as it lands, once, with no toast", async () => {
      const s = barSetup([refused(notReady)]);
      const log = said(s.actions);
      await press(s);
      await s.up();
      expect(log).toEqual([notReady]);
      await s.reload();
      expect(log).toEqual([notReady]);
    });

    it("says a first request that failed as it lands, with no toast", async () => {
      const s = barSetup([plan(restarts)]);
      s.resumePlan.mockRejectedValueOnce(new Error("offline"));
      const log = said(s.actions);
      await press(s);
      await s.up();
      expect(log).toEqual(["Couldn't resume the session: Error: offline"]);
    });

    describe("a bar that had loaded", () => {
      /** The bar up with its plan, on screen or behind tab b, and then a menu's press from tab b. */
      const pressedAway = async (s: Setup, hidden: boolean) => {
        if (hidden) {
          s.context.selectedId = "b";
          void s.actions.loadResumePlan("a");
          await s.see(false);
        } else {
          await s.up();
          s.context.selectedId = "b";
          await s.see(false);
        }
        await s.actions.resume("a");
      };
      /** The window draws the tab, and time enough for its bar's answer, the toast and then the note. */
      const comes = async (s: Setup) => {
        s.context.selectedId = "a";
        await s.see();
        await vi.advanceTimersByTimeAsync(1);
      };

      it.each([
        ["on screen, and left", false],
        ["while its tab was hidden", true],
      ])("says the note once, after the toast, where it loaded %s", async (_name, hidden) => {
        const s = barSetup([plan(restarts)]);
        const log = said(s.actions);
        await pressedAway(s, hidden);
        // What is said follows the plan the bar asks as it comes into sight.
        expect(log).toEqual([]);
        startsNothing(s);
        await comes(s);
        await s.actions.loadResumePlan("a");
        expect(log).toEqual([pressAgain, note]);
        await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
        await s.actions.resume("a", false, true);
        expect(runs(s)).toBe(1);
      });

      it("says the note at a press made before its turn, which runs nothing", async () => {
        const s = barSetup([plan(restarts)]);
        await pressedAway(s, false);
        s.speech.busy = true;
        await comes(s);
        await s.actions.resume("a", false, true);
        expect(s.aloud).toEqual([`at once: ${note}`]);
        startsNothing(s);
        await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
        await s.actions.resume("a", false, true);
        expect(runs(s)).toBe(1);
      });

      it("says no more than the toast where the plan has no note, and the next press runs", async () => {
        const s = barSetup([plan(plain)]);
        const log = said(s.actions);
        await pressedAway(s, false);
        await comes(s);
        expect(log).toEqual([pressAgain]);
        await s.actions.resume("a", false, true);
        expect(runs(s)).toBe(1);
      });

      it("asks the plan afresh, and tells of the one that comes back", async () => {
        const s = barSetup([plan(plain), plan(restarts)]);
        const log = said(s.actions);
        await pressedAway(s, false);
        expect(s.resumePlan).toHaveBeenCalledTimes(1);
        await comes(s);
        expect(s.resumePlan).toHaveBeenCalledTimes(2);
        expect(s.shown()).toEqual(plan(restarts));
        expect(log).toEqual([pressAgain, note]);
      });

      // "Press Resume..." over a disabled Resume is what the toast must never be.
      it.each([
        ["with a note", restarts],
        ["with none", plain],
      ])("says only the reason, and no toast, where a plan %s is a refusal by now", async (_name, loaded) => {
        const s = barSetup([plan(loaded), refused(notReady)]);
        const log = said(s.actions);
        await pressedAway(s, false);
        await comes(s);
        expect(log).toEqual([notReady]);
        await s.reload();
        expect(log).toEqual([notReady]);
      });

      // A click's refusal is on the bar already: the answer to this press is said all the same.
      it("says the reason of the fresh answer though a click was refused for it before", async () => {
        const s = barSetup([plan(plain), plan(plain), refused(notReady)]);
        s.ask.mockRejectedValueOnce({ kind: "not_ready", message: notReady });
        const log = said(s.actions);
        await s.up();
        await s.actions.resume("a", false, true);
        await s.flush();
        log.length = 0;
        s.context.selectedId = "b";
        await s.see(false);
        await s.actions.resume("a");
        await comes(s);
        expect(log).toEqual([notReady]);
      });

      it("takes no answer to an ask made before the press", async () => {
        const s = barSetup([plan(restarts)]);
        const log = said(s.actions);
        await s.up();
        let late!: (answer: ResumePlanAnswer) => void;
        s.resumePlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (late = done)));
        void s.actions.loadResumePlan("a");
        s.context.selectedId = "b";
        await s.see(false);
        await s.actions.resume("a");
        late(plan(restarts));
        await s.flush();
        expect(log).toEqual([]);
        await comes(s);
        expect(log).toEqual([pressAgain, note]);
      });

      it("says the note once where Resume is pressed again before the fresh answer, which runs nothing", async () => {
        const s = barSetup([plan(restarts)]);
        const log = said(s.actions);
        await pressedAway(s, false);
        let answer!: (answer: ResumePlanAnswer) => void;
        s.resumePlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
        await comes(s);
        await s.actions.resume("a", false, true);
        answer(plan(restarts));
        await s.flush();
        startsNothing(s);
        expect(log).toEqual([`at once: ${note}`, pressAgain]);
      });

      // A request that failed is no refusal: the plan on the bar stays, and it is what the press is told of.
      it.each([
        ["with a note", restarts, [pressAgain, note]],
        ["with none", plain, [pressAgain]],
      ])("keeps a plan %s on the bar where the fresh request fails, and tells the press of it", async (_name, loaded, heard) => {
        const s = barSetup([plan(loaded)]);
        const log = said(s.actions);
        await pressedAway(s, false);
        s.resumePlan.mockRejectedValueOnce(new Error("offline"));
        await comes(s);
        expect(s.shown()).toEqual(plan(loaded));
        expect(log).toEqual(heard);
        await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
        await s.actions.resume("a", false, true);
        expect(runs(s)).toBe(1);
      });

      // Nothing is given while a Resume is out.
      it("says nothing of the press where a Resume goes out before the fresh answer", async () => {
        const s = barSetup([plan(plain)]);
        const log = said(s.actions);
        await pressedAway(s, false);
        let answer!: (answer: ResumePlanAnswer) => void;
        s.resumePlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
        await comes(s);
        let started!: () => void;
        s.ask.mockReturnValueOnce(new Promise<void>((done) => (started = done)));
        void s.actions.resume("a", false, true);
        answer(plan(plain));
        await s.flush();
        expect(log).toEqual([]);
        started();
        await s.flush();
        // Nor of the next one: the press ended with the Resume.
        await s.reload();
        expect(log).toEqual(["toast: Resumed"]);
      });
    });

    // #541's press runs nothing and shows the bar, so it says so like the others.
    describe("a stopped administrator tab", () => {
      const ended = { state: { kind: "ended" }, elevated: true } as Partial<SessionInfo>;
      const finished = { state: { kind: "exited", code: 1 }, elevated: true } as Partial<SessionInfo>;

      // Its keys may go to Resume before there is a plan, and Enter there would run it unread: the note is said.
      it.each([
        ["once", false],
        ["once, though the bar is made again before its plan lands", true],
      ])("gives the toast and the note with its first plan, %s", async (_name, again) => {
        const s = barSetup([plan(restarts)], ended);
        const log = said(s.actions);
        await press(s);
        expect(log).toEqual([]);
        if (again) {
          void s.actions.loadResumePlan("a");
          s.actions.forgetResumePlan("a");
        }
        await s.up();
        expect(log).toEqual([pressAgain, note]);
        startsNothing(s);
      });

      // The window gives Resume the keys as the tab comes into sight, ahead of the fresh answer.
      it.each([
        ["the answer is in at once", 0],
        ["the keys have stayed past their time", RESUME_KEYS_STAY_MS + 50],
      ])("says the note after the toast for a bar that had loaded, where %s", async (_name, lag) => {
        const s = barSetup([plan(restarts)], ended);
        const log = said(s.actions);
        await s.up();
        s.context.selectedId = "b";
        await s.see(false);
        await s.actions.resume("a");
        expect(log).toEqual([]);
        s.resumePlan.mockImplementationOnce(() => new Promise<ResumePlanAnswer>((done) => setTimeout(() => done(plan(restarts)), lag)));
        s.context.selectedId = "a";
        await s.see();
        expect(s.keys.onResume).toBe(true);
        await vi.advanceTimersByTimeAsync(lag + 1);
        await vi.advanceTimersByTimeAsync(1);
        expect(log).toEqual([pressAgain, note]);
        await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
        await s.actions.resume("a", false, true);
        expect(runs(s)).toBe(1);
      });

      it("says the toast ahead of a note that was waiting for a popup to go", async () => {
        const s = barSetup([plan(plain), plan(restarts)], ended);
        const log = said(s.actions);
        await s.up();
        s.overlay.blocked = true;
        s.popup.open = true;
        await s.see();
        await s.reload();
        expect(log).toEqual([]);
        s.context.selectedId = "b";
        await s.see(false);
        await s.actions.resume("a");
        s.overlay.blocked = false;
        s.popup.open = false;
        s.context.selectedId = "a";
        await s.see();
        await vi.advanceTimersByTimeAsync(1);
        expect(log).toEqual([pressAgain, note]);
      });

      // An Exited tab keeps its terminal, so the keys never read its note.
      it("says an Exited one's note after the toast", async () => {
        const s = barSetup([plan(restarts)], finished);
        const log = said(s.actions);
        await press(s);
        await s.up();
        expect(log).toEqual([pressAgain, note]);
      });
    });

    // Resume is disabled until the box is ticked (ruling 3).
    it("gives no toast where Resume waits for the administrator checkbox", async () => {
      const skips: ResumePlan = { start: { kind: "harness", harness: "antigravity", command: "agy -c", form: "by_id", mode: "manual" }, directory: "C:\\x", note };
      const s = barSetup([plan(skips)], { elevated: true, agent: "antigravity" });
      const log = said(s.actions);
      await press(s);
      await s.up();
      expect(log).toEqual([note]);
      s.context.selectedId = "b";
      await s.see(false);
      await s.actions.resume("a");
      s.context.selectedId = "a";
      await s.see();
      // Unheard again until it is said.
      expect(log).toEqual([note, note]);
    });

    it("gives the toast too where an Exited tab's unheard note is all that stops the press", async () => {
      const s = barSetup([plan(stoppedShell), plan(noted)], { ...exited, elevated: false });
      const log = said(s.actions);
      await s.up();
      s.context.selectedId = "b";
      await s.see(false);
      await s.actions.loadResumePlan("a");
      await s.actions.resume("a");
      s.context.selectedId = "a";
      await s.see();
      await vi.advanceTimersByTimeAsync(1);
      expect(log).toEqual([pressAgain, noted.note]);
    });

    // #555's recheck says to press Resume, which is only true of a tab in sight.
    it("gives no toast for a recheck whose tab left before its answer, and says the note on return", async () => {
      const s = barSetup([refused(notReady)], { elevated: false });
      const log = said(s.actions);
      await s.up();
      log.length = 0;
      let answer!: (answer: ResumePlanAnswer) => void;
      s.recheckPlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
      // The core has the plan from here on.
      s.resumePlan.mockResolvedValue(plan(restarts));
      s.context.selectedId = "b";
      await s.see(false);
      const pressed = s.actions.resume("a");
      s.context.selectedId = "a";
      await s.see();
      s.context.selectedId = "b";
      await s.see(false);
      answer(plan(restarts));
      await pressed;
      await vi.advanceTimersByTimeAsync(1);
      expect(log).toEqual([]);
      s.context.selectedId = "a";
      await s.see();
      expect(log).toEqual([note]);
    });

    // #555's recheck: Resume can't run there until the box is ticked.
    it.each([
      ["behind another tab", true],
      ["in front", false],
    ])("gives no toast for a recheck that leaves Resume waiting for the checkbox, %s", async (_name, away) => {
      const skips: ResumePlan = { start: { kind: "harness", harness: "antigravity", command: "agy -c", form: "by_id", mode: "manual" }, directory: "C:\\x", note };
      const s = barSetup([refused(notReady)], { elevated: true, agent: "antigravity" });
      s.ask.mockResolvedValue(skips);
      const log = said(s.actions);
      await s.up();
      log.length = 0;
      s.resumePlan.mockResolvedValue(plan(skips));
      s.select.mockImplementation(() => void (s.context.selectedId = "a"));
      if (away) {
        s.context.selectedId = "b";
        await s.see(false);
      }
      await s.actions.resume("a");
      s.context.selectedId = "a";
      await s.see();
      await vi.advanceTimersByTimeAsync(1);
      expect(s.shown()).toEqual(plan(skips));
      expect(log).toEqual([note]);
    });

    // The mark is for that press's Resume: one the tab stopped offering, though no bar was ever drawn, ends it.
    it("says nothing for a later bar where the harness started again before the first one was drawn", async () => {
      const s = barSetup([plan(restarts)]);
      const log = said(s.actions);
      await press(s);
      const stopped = s.context.infos[0]!;
      s.context.infos = [{ ...stopped, state: { kind: "running" }, harness: "claude" }];
      s.actions.endPresses();
      s.context.infos = [stopped];
      s.actions.endPresses();
      await s.up();
      expect(log).toEqual([]);
      await s.actions.resume("a", false, true);
      expect(runs(s)).toBe(1);
    });

    // The mark is for the bar that press brought up, not for one of a later harness.
    it("says nothing for a later bar where the harness started again before the plan landed", async () => {
      const s = barSetup([plan(restarts)]);
      await press(s);
      const stopped = s.context.infos[0]!;
      void s.actions.loadResumePlan("a");
      s.context.infos = [{ ...stopped, state: { kind: "running" }, harness: "claude" }];
      s.actions.forgetResumePlan("a");
      s.context.infos = [stopped];
      await s.up();
      expect(s.aloud).toEqual([]);
      await s.actions.resume("a", false, true);
      expect(runs(s)).toBe(1);
    });

    it("says nothing for a press on a tab on screen whose plan is still out, nor for the plan", async () => {
      const s = barSetup([plan(restarts)]);
      const log = said(s.actions);
      void s.actions.loadResumePlan("a");
      await s.actions.resume("a");
      await s.up();
      expect(log).toEqual([]);
    });

    it("says nothing where the tab is come to by a click", async () => {
      const s = barSetup([plan(restarts)]);
      const log = said(s.actions);
      s.context.selectedId = "b";
      s.context.selectedId = "a";
      await s.up();
      await s.actions.resume("a", false, true);
      expect(log).toEqual(["toast: Resumed"]);
      expect(runs(s)).toBe(1);
    });
  });

  describe("a bar whose refusal clears by itself says Resume can be pressed (#568)", () => {
    const canPress = "Press Resume to run what the bar shows.";
    const gone = "Its directory no longer exists: C:\\gone";
    /** Time enough for anything a timer still holds to be said. */
    const settled = () => vi.advanceTimersByTimeAsync(20_000);
    /** The bar up with a plan, then refused by a later load, and that refusal said. */
    const refusedAloud = async (answers: ResumePlanAnswer[] = [], row: Partial<SessionInfo> = {}) => {
      const s = barSetup([plan(plain), refused(gone)], row);
      const log = said(s.actions);
      await s.up();
      await s.reload();
      await settled();
      expect(log).toEqual([gone]);
      log.length = 0;
      s.resumePlan.mockResolvedValue(plan(plain));
      answers.forEach((answer) => s.resumePlan.mockResolvedValueOnce(answer));
      return { s, log };
    };

    it("says it once, with no toast, where a later load clears it", async () => {
      const { s, log } = await refusedAloud();
      await s.reload();
      await s.reload();
      await settled();
      expect(log).toEqual([canPress]);
      expect(s.actions.getState().toast).toBeNull();
    });

    it("says it once for a refusal that took another's place", async () => {
      const s = barSetup([refused(gone)]);
      const log = said(s.actions);
      await s.up();
      // The first answer is never said, so the refusal of a later load is what the person hears.
      s.resumePlan.mockResolvedValue(refused(noDirectory));
      await s.reload();
      await settled();
      expect(log).toEqual([noDirectory]);
      s.resumePlan.mockResolvedValueOnce(refused(noDirectory)).mockResolvedValue(plan(plain));
      await s.reload();
      await s.reload();
      await settled();
      expect(log).toEqual([noDirectory, canPress]);
    });

    it("says the note only where the clearing brings one", async () => {
      const { s, log } = await refusedAloud([plan(restarts)]);
      await s.reload();
      await settled();
      expect(log).toEqual([note]);
    });

    it("says it at the clearing that follows the same refusal at another load", async () => {
      const { s, log } = await refusedAloud([refused(gone)]);
      s.resumePlan.mockReset().mockResolvedValue(refused(gone));
      await s.reload();
      await settled();
      s.resumePlan.mockResolvedValue(plan(plain));
      await s.reload();
      await settled();
      expect(log).toEqual([canPress]);
    });

    // Each row: a refusal nobody heard, which the next answer clears.
    it.each<[string, (s: Setup) => Promise<unknown>]>([
      [
        "it was the bar's first answer",
        async (s) => {
          s.resumePlan.mockResolvedValue(refused(gone));
          await s.up();
          await s.reload();
          await settled();
        },
      ],
      [
        "it landed on a tab off screen",
        async (s) => {
          await s.up();
          let answer: (a: ResumePlanAnswer) => void = () => {};
          s.resumePlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
          await s.reload();
          s.context.selectedId = "b";
          await s.see(false);
          answer(refused(gone));
          await s.flush();
          s.context.selectedId = "a";
        },
      ],
      [
        "it was a failed first load",
        async (s) => {
          s.resumePlan.mockRejectedValueOnce(new Error("offline"));
          await s.up();
        },
      ],
    ])("clears in silence where %s", async (_name, unheard) => {
      const s = barSetup([plan(plain)]);
      const log = said(s.actions);
      await unheard(s);
      s.resumePlan.mockResolvedValue(plan(plain));
      await s.reload();
      await s.reload();
      await settled();
      expect(s.shown()).toEqual(plan(plain));
      expect(log).toEqual([]);
    });

    it("says it where a click's toast said the refusal a later load then clears", async () => {
      const s = barSetup([plan(plain)]);
      const log = said(s.actions);
      await s.up();
      s.resume.mockResolvedValueOnce({ ok: false, reason: gone });
      s.resumePlan.mockResolvedValueOnce(refused(gone));
      await s.actions.resume("a", false, true);
      await s.flush();
      await s.reload();
      await settled();
      expect(log).toEqual([`toast: ${gone}`, canPress]);
    });

    it("says it too where the click's reload refuses in other words than its toast", async () => {
      const s = barSetup([plan(plain)]);
      const log = said(s.actions);
      await s.up();
      s.resume.mockResolvedValueOnce({ ok: false, reason: "The Resume command changed. Check the bar and try again." });
      s.resumePlan.mockResolvedValueOnce(refused(gone));
      await s.actions.resume("a", false, true);
      await s.flush();
      await s.reload();
      await settled();
      expect(s.shown()).toEqual(plan(plain));
      expect(log).toEqual(["toast: The Resume command changed. Check the bar and try again.", gone, canPress]);
    });

    // The click was refused in other words than the refusal before it, which is then news again as it comes back.
    it("says the refusal that comes back after a refused click said another", async () => {
      const { s, log } = await refusedAloud();
      s.speech.busy = true;
      // Gone, its sentence still waiting its turn, so the refusal is the last the person heard.
      await s.reload();
      s.speech.busy = false;
      await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
      s.resume.mockResolvedValueOnce({ ok: false, reason: "The Resume command changed. Check the bar and try again." });
      s.resumePlan.mockResolvedValue(refused(gone));
      await s.actions.resume("a", false, true);
      s.speech.turns();
      await settled();
      expect(log).toEqual(["toast: The Resume command changed. Check the bar and try again.", gone]);
    });

    // As above, but the click's reload brings a plan with a note, whose sentence is still waiting as the refusal is back.
    it("says the refusal that comes back before the note of a refused click's reload is said", async () => {
      const { s, log } = await refusedAloud();
      s.speech.busy = true;
      await s.reload();
      await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
      s.resume.mockResolvedValueOnce({ ok: false, reason: "The Resume command changed. Check the bar and try again." });
      s.resumePlan.mockResolvedValue(plan(restarts));
      await s.actions.resume("a", false, true);
      await s.flush();
      expect(s.shown()).toEqual(plan(restarts));
      s.resumePlan.mockResolvedValue(refused(gone));
      await s.reload();
      s.speech.busy = false;
      s.speech.turns();
      await settled();
      expect(log).toEqual(["toast: The Resume command changed. Check the bar and try again.", gone]);
    });

    it("says it where Check again's toast said the refusal a later load then clears", async () => {
      const s = barSetup([refused(gone)]);
      const log = said(s.actions);
      await s.up();
      s.recheckPlan.mockResolvedValue(refused(gone));
      await s.actions.recheckResumePlan("a", true);
      s.resumePlan.mockResolvedValue(plan(plain));
      await s.reload();
      await settled();
      expect(log).toEqual([`toast: ${gone}`, canPress]);
    });

    it.each<[string, (s: Setup) => Promise<unknown>, string[]]>([
      ["the Check again button", async (s) => void (await s.actions.recheckResumePlan("a", true)), []],
      ["a menu's Resume", async (s) => void (await s.actions.resume("a")), [`toast: ${canPress}`]],
    ])("adds no sentence to what %s gives", async (_name, press, expected) => {
      const { s, log } = await refusedAloud();
      s.recheckPlan.mockResolvedValue(plan(plain));
      await press(s);
      await s.see();
      await settled();
      expect(log).toEqual(expected);
    });

    it("gives a menu press that waits for the bar's answer its toast and no sentence", async () => {
      // Only an administrator tab's press waits for its bar (#541).
      const { s, log } = await refusedAloud([plan(plain)], { elevated: true });
      s.speech.busy = true;
      // The plan is back, its sentence still waiting its turn, and the person has left the tab.
      await s.reload();
      s.context.selectedId = "b";
      await s.see(false);
      await s.actions.resume("a");
      s.context.selectedId = "a";
      await s.see();
      s.speech.turns();
      await settled();
      s.speech.turns();
      expect(log).toEqual([`toast: ${canPress}`]);
    });

    it("says nothing where the press's own request failed and was said, then a plan comes", async () => {
      const s = barSetup([plan(plain)], { elevated: true });
      const log = said(s.actions);
      s.context.selectedId = "b";
      await s.actions.resume("a");
      s.context.selectedId = "a";
      s.resumePlan.mockRejectedValueOnce(new Error("offline"));
      await s.up();
      await s.reload();
      await settled();
      expect(log).toEqual(["Couldn't resume the session: Error: offline"]);
    });

    it("keeps a refusal's debt through a Check again whose request fails", async () => {
      const { s, log } = await refusedAloud();
      s.resumePlan.mockResolvedValue(refused(gone));
      await s.reload();
      await settled();
      log.length = 0;
      s.recheckPlan.mockRejectedValueOnce(new Error("offline"));
      await s.actions.recheckResumePlan("a", true);
      s.resumePlan.mockResolvedValue(plan(plain));
      await s.reload();
      await settled();
      expect(log).toEqual(["toast: Couldn't resume the session: Error: offline", canPress]);
    });

    /** The refusal said and gone, its sentence waiting for its turn. */
    const queued = async (answers: ResumePlanAnswer[] = []) => {
      const made = await refusedAloud(answers);
      made.s.speech.busy = true;
      await made.s.reload();
      return made;
    };

    it("drops the sentence where the refusal is back before its turn, and says it once when that clears", async () => {
      const { s, log } = await queued([plan(plain), refused(gone)]);
      s.resumePlan.mockResolvedValue(refused(gone));
      await s.reload();
      s.speech.turns();
      await settled();
      s.speech.turns();
      expect(log).toEqual([]);
      s.resumePlan.mockResolvedValue(plan(plain));
      await s.reload();
      s.speech.turns();
      expect(log).toEqual([canPress]);
    });

    it("says the note that replaced it before its turn, and not the sentence", async () => {
      const { s, log } = await queued([plan(plain)]);
      s.resumePlan.mockResolvedValue(plan(restarts));
      await s.reload();
      s.speech.turns();
      expect(log).toEqual([note]);
    });

    it("says nothing to a tab that left before its turn, and says it once when the tab is back", async () => {
      const { s, log } = await queued();
      s.context.selectedId = "b";
      await s.see(false);
      s.speech.turns();
      expect(log).toEqual([]);
      s.context.selectedId = "a";
      await s.see();
      s.speech.turns();
      expect(log).toEqual([canPress]);
    });

    it("keeps one that lands off screen for the tab's return", async () => {
      const { s, log } = await refusedAloud();
      let answer: (a: ResumePlanAnswer) => void = () => {};
      s.resumePlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
      await s.reload();
      s.context.selectedId = "b";
      await s.see(false);
      answer(plan(plain));
      await s.flush();
      expect(log).toEqual([]);
      s.context.selectedId = "a";
      await s.see();
      expect(log).toEqual([canPress]);
    });

    // It is no note: it never holds a press back.
    it("runs a press made before its turn, and says it no more", async () => {
      const { s, log } = await queued();
      await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
      await s.actions.resume("a", false, true);
      expect(s.resume).toHaveBeenCalledTimes(1);
      s.speech.turns();
      expect(log).toEqual(["toast: Resumed"]);
    });

    it("holds no press from its turn", async () => {
      const { s } = await queued();
      await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
      s.speech.turns();
      await s.actions.resume("a", false, true);
      expect(s.resume).toHaveBeenCalledTimes(1);
    });

    it("leaves it to Resume where the keys move there from Check again and stay", async () => {
      const { s, log } = await refusedAloud();
      s.keys.onCheckAgain = true;
      await s.reload();
      Object.assign(s.keys, { onCheckAgain: false, onResume: true });
      await settled();
      s.keys.onResume = false;
      await s.reload();
      expect(log).toEqual([]);
    });

    it("leaves it there through a load that brings the same plan while the keys stay", async () => {
      const { s, log } = await refusedAloud();
      s.keys.onCheckAgain = true;
      await s.reload();
      Object.assign(s.keys, { onCheckAgain: false, onResume: true });
      await s.reload();
      await settled();
      expect(log).toEqual([]);
    });

    // The sentence waits its turn, and the keys come to Resume first, as a popup over a tab with no terminal goes.
    it("is dropped where the keys have just come to Resume as its turn comes", async () => {
      const s = barSetup([refused(gone)], { state: { kind: "ended" } });
      const log = said(s.actions);
      await s.up();
      await s.actions.recheckResumePlan("a", true);
      s.context.selectedId = "b";
      await s.see(false);
      s.overlay.blocked = true;
      s.speech.busy = true;
      s.resumePlan.mockResolvedValue(plan(plain));
      s.context.selectedId = "a";
      await s.see();
      expect(s.speech.waiting.length).toBeGreaterThan(0);
      s.overlay.blocked = false;
      await s.see();
      s.speech.turns();
      await settled();
      expect(log).toEqual([`toast: ${gone}`]);
    });

    // Its failure is what was said, which is no refusal.
    it("owes nothing for a Check again whose request fails over a refusal nobody heard", async () => {
      const s = barSetup([refused(gone), plan(plain)]);
      const log = said(s.actions);
      await s.up();
      s.recheckPlan.mockRejectedValueOnce(new Error("offline"));
      await s.actions.recheckResumePlan("a", true);
      await s.reload();
      await settled();
      expect(s.shown()).toEqual(plan(plain));
      expect(log).toEqual(["toast: Couldn't resume the session: Error: offline"]);
    });

    it("owes nothing once a press has said the note the clearing brought", async () => {
      const { s, log } = await refusedAloud([plan(restarts)]);
      s.speech.busy = true;
      await s.reload();
      await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
      await s.actions.resume("a", false, true);
      await s.reload();
      await settled();
      s.speech.turns();
      expect(log).toEqual([`at once: ${note}`]);
    });

    it("says it in its turn where those keys don't stay on Resume", async () => {
      const { s, log } = await refusedAloud();
      s.keys.onCheckAgain = true;
      await s.reload();
      s.keys.onCheckAgain = false;
      expect(log).toEqual([]);
      await vi.advanceTimersByTimeAsync(RESUME_KEYS_STAY_MS);
      expect(log).toEqual([canPress]);
    });

    it("says nothing of a plan whose Resume waits for the administrator checkbox", async () => {
      const bypass: ResumePlan = { start: { kind: "harness", harness: "antigravity", command: "anti", form: "by_id", mode: "manual" }, directory: "C:\\x" };
      const s = barSetup([refused(gone)], { agent: "antigravity", elevated: true });
      Object.assign(s.context, { detections: [{ cli: "antigravity", installed: true, skipsAll: "always" }] });
      const log = said(s.actions);
      await s.up();
      s.ask.mockRejectedValueOnce(gone);
      await s.actions.recheckResumePlan("a", true);
      s.resumePlan.mockResolvedValue(plan(bypass));
      await s.reload();
      await settled();
      expect(s.actions.resumeNeedsAck("a")).toBe(true);
      expect(log).toEqual([`toast: ${gone}`]);
    });

    // "Press Resume" isn't true of a Resume the bar has turned off: its shell profile is gone.
    it("says nothing where the tab's shell profile has been removed", async () => {
      const { s, log } = await refusedAloud();
      Object.assign(s.context, { profiles: [{ id: "cmd", family: "cmd" }] });
      await s.reload();
      await settled();
      expect(log).toEqual([]);
    });

    // A setting's change loads the bar while the press's own check is out, and that check's answer goes unused.
    it("gives a menu's Resume its toast only where a load clears the refusal before it answers", async () => {
      const { s, log } = await refusedAloud();
      let answer: (a: ResumePlanAnswer) => void = () => {};
      s.recheckPlan.mockReturnValue(new Promise<ResumePlanAnswer>((done) => (answer = done)));
      void s.actions.resume("a");
      await s.actions.loadResumePlan("a");
      answer(plan(plain));
      await settled();
      expect(log).toEqual([`toast: ${canPress}`]);
    });

    // The same from another tab, the load landing before the bar says it is drawn: the check's toast is all the press gets.
    it("gives a menu's Resume its toast only where a load clears the refusal before the bar is drawn", async () => {
      const { s, log } = await refusedAloud();
      let answer: (a: ResumePlanAnswer) => void = () => {};
      s.recheckPlan.mockReturnValue(new Promise<ResumePlanAnswer>((done) => (answer = done)));
      s.context.selectedId = "b";
      await s.see(false);
      void s.actions.resume("a");
      s.context.selectedId = "a";
      await s.actions.loadResumePlan("a");
      await s.see();
      answer(plan(plain));
      await settled();
      expect(log).toEqual([`toast: ${canPress}`]);
    });

    // Its refusal clears on the tab's return, with no prompt to come.
    it("says it for a tab with no terminal once a popup that keeps the keys from Resume has gone", async () => {
      const s = barSetup([refused(gone)], { state: { kind: "ended" } });
      const log = said(s.actions);
      await s.up();
      s.context.selectedId = "b";
      await s.see(false);
      await s.actions.resume("a");
      s.context.selectedId = "a";
      await s.see();
      await settled();
      expect(log).toEqual([`toast: ${gone}`]);
      log.length = 0;
      s.context.selectedId = "b";
      await s.see(false);
      s.popup.open = true;
      s.overlay.blocked = true;
      s.resumePlan.mockResolvedValue(plan(plain));
      s.context.selectedId = "a";
      await s.see();
      // A load while it waits doesn't count it heard, as it wouldn't a note (#548).
      await s.actions.loadResumePlan("a");
      expect(log).toEqual([]);
      s.popup.open = false;
      s.overlay.blocked = false;
      s.keys.elsewhere = true;
      await s.see();
      expect(log).toEqual([canPress]);
    });

    /** A menu's press from another tab, then its tab, whose bar gets `answer` while a sentence has to wait its turn. */
    const pressedInto = async (answer: Promise<ResumePlanAnswer>) => {
      // Only an administrator tab's press waits for its bar (#541).
      const s = barSetup([plan(plain)], { elevated: true });
      const log = said(s.actions);
      s.context.selectedId = "b";
      await s.actions.resume("a");
      s.context.selectedId = "a";
      s.speech.busy = true;
      s.resumePlan.mockReturnValueOnce(answer);
      await s.up();
      return { s, log };
    };
    const comeTurns = async (s: Setup) => {
      s.speech.turns();
      await settled();
      s.speech.turns();
    };

    // Whoever pressed has heard only the tab's name: without this, nothing tells them Resume is there again.
    it("says it where the refusal that answered a menu's press went before anything of it was said", async () => {
      const { s, log } = await pressedInto(Promise.resolve(refused(noDirectory)));
      await s.reload();
      await s.reload();
      await comeTurns(s);
      await s.reload();
      await comeTurns(s);
      expect(log).toEqual([canPress]);
      expect(s.actions.getState().toast).toBeNull();
    });

    // As the press's toast goes once another tab is selected (#559).
    it("owes a press nothing once another tab is selected", async () => {
      const { s, log } = await pressedInto(Promise.resolve(refused(noDirectory)));
      s.context.selectedId = "b";
      await s.see(false);
      s.context.selectedId = "a";
      await s.see();
      await comeTurns(s);
      expect(s.shown()).toEqual(plan(plain));
      expect(log).toEqual([]);
    });

    // A second press there says the note the bar still shows, before the first one's answer is in.
    it("owes it nothing either where a second press said the bar's note before that answer", async () => {
      const s = barSetup([plan(restarts)], { elevated: true });
      const log = said(s.actions);
      await s.up();
      s.speech.busy = true;
      s.resumePlan.mockResolvedValue(plan(other));
      await s.reload();
      s.context.selectedId = "b";
      await s.see(false);
      await s.actions.resume("a");
      s.context.selectedId = "a";
      let answer: (a: ResumePlanAnswer) => void = () => {};
      s.resumePlan.mockReturnValueOnce(new Promise<ResumePlanAnswer>((done) => (answer = done)));
      await s.see();
      await vi.advanceTimersByTimeAsync(RESUME_HOLD_MS);
      await s.actions.resume("a");
      answer(refused(noDirectory));
      await s.flush();
      s.context.selectedId = "b";
      await s.see(false);
      s.context.selectedId = "a";
      s.resumePlan.mockResolvedValue(plan(plain));
      await s.see();
      await comeTurns(s);
      expect(s.shown()).toEqual(plan(plain));
      expect(log).not.toContain(canPress);
    });

    it("says nothing where what answered the press was a failed request, gone before its turn", async () => {
      const { s, log } = await pressedInto(Promise.reject(new Error("offline")));
      await s.reload();
      await comeTurns(s);
      expect(s.shown()).toEqual(plan(plain));
      expect(log).toEqual([]);
    });

    it("clears in silence where nobody pressed and the refusal's turn never came", async () => {
      const s = barSetup([plan(plain), refused(gone)]);
      const log = said(s.actions);
      await s.up();
      s.speech.busy = true;
      await s.reload();
      await settled();
      expect(s.speech.waiting.length).toBeGreaterThan(0);
      s.resumePlan.mockResolvedValue(plan(plain));
      await s.reload();
      await comeTurns(s);
      expect(log).toEqual([]);
    });
  });
});

describe("reopening a closed administrator row when Antigravity may bypass", () => {
  function reopenSetup(failed = false, pending = false, closed: SessionInfo[] = [], wsl = false) {
    const ask = vi.fn().mockResolvedValue({ tab_id: "new", number: 2 });
    const reopen = vi.fn().mockRejectedValue(new ApiError(409, "This session runs as administrator."));
    const actions = new SessionActions({
      api: { close: vi.fn(), reopen, rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(), restart: vi.fn(), pause: vi.fn(), cont: vi.fn() },
      context: () => ({ endpoint, infos: [{ ...info("a"), agent: "claude", mode: "manual" } as SessionInfo], closed, profiles: [{ id: "pwsh", family: wsl ? "wsl" : "power_shell" }], selectedId: "a", detectionFailed: new Set(failed ? ["antigravity"] : []), detections: failed || pending ? [] : [{ cli: "antigravity", installed: true, configPath: "settings.json", configState: "ok", skipsAll: { setting: "dangerouslySkipPermissions" } }] }),
      select: vi.fn(), ask,
    });
    return { actions, ask, reopen };
  }
  it.each(["claude", "codex"])("reopens a known elevated %s row without Antigravity's confirmation", async (agent) => {
    const { actions, ask } = reopenSetup(false, false, [{ ...info("closed"), agent, elevated: true } as SessionInfo]);
    await actions.reopenLast();
    expect(actions.getState().reopening).toBeNull();
    expect(ask).toHaveBeenCalledExactlyOnceWith("elevated_reopen", { tabId: null });
  });
  it.each([[false, false], [true, false], [false, true]])("asks for a known elevated Antigravity row (failed: %s, pending: %s)", async (failed, pending) => {
    const { actions, ask } = reopenSetup(failed, pending, [{ ...info("closed"), agent: "antigravity", elevated: true } as SessionInfo]);
    await actions.reopenLast();
    expect(actions.getState().reopening).toEqual({ tabId: undefined });
    expect(ask).not.toHaveBeenCalled();
    await actions.confirmReopen(false);
    expect(ask).not.toHaveBeenCalled();
    await actions.confirmReopen(true);
    expect(ask).toHaveBeenCalledExactlyOnceWith("elevated_reopen", { tabId: null });
  });
  it("uses the toast's closed row rather than the most recent one", async () => {
    const { actions, ask } = reopenSetup(false, false, [
      { ...info("other"), agent: "antigravity", elevated: true } as SessionInfo,
      { ...info("a"), agent: "claude", elevated: true } as SessionInfo,
    ]);
    await actions.requestClose("a");
    await actions.confirmClose();
    await actions.reopenFromToast();
    expect(actions.getState().reopening).toBeNull();
    expect(ask).toHaveBeenCalledExactlyOnceWith("elevated_reopen", { tabId: "a" });
  });
  it("keeps asking when the toast's row is missing from closed", async () => {
    const { actions, ask } = reopenSetup(false, false, [{ ...info("other"), agent: "claude", elevated: true } as SessionInfo]);
    await actions.requestClose("a");
    await actions.confirmClose();
    await actions.reopenFromToast();
    expect(actions.getState().reopening).toEqual({ tabId: "a" });
    expect(ask).not.toHaveBeenCalled();
  });
  it("does not apply Windows Antigravity settings to a WSL closed row", async () => {
    const { actions, ask } = reopenSetup(false, false, [{ ...info("closed"), agent: "antigravity", elevated: true } as SessionInfo], true);
    await actions.reopenLast();
    expect(actions.getState().reopening).toBeNull();
    expect(ask).toHaveBeenCalledExactlyOnceWith("elevated_reopen", { tabId: null });
  });
  it.each([false, true])("defers the window command until acknowledgement (failed: %s)", async (failed) => {
    const { actions, ask, reopen } = reopenSetup(failed);
    await actions.reopenLast();
    expect(reopen).toHaveBeenCalledWith(endpoint, undefined, undefined);
    expect(actions.getState().reopening).toEqual({ tabId: undefined });
    expect(ask).not.toHaveBeenCalled();
    await actions.confirmReopen();
    expect(ask).not.toHaveBeenCalled();
    await actions.confirmReopen(true);
    expect(ask).toHaveBeenCalledWith("elevated_reopen", { tabId: null });
    expect(actions.getState().reopening).toBeNull();
  });
  it("cancel sends nothing and restores focus", async () => {
    const { actions, ask } = reopenSetup();
    await actions.reopenLast();
    const before = actions.getState().focusToken;
    actions.cancelReopen();
    expect(actions.getState().reopening).toBeNull();
    expect(actions.getState().focusToken).toBeGreaterThan(before);
    expect(ask).not.toHaveBeenCalled();
    await actions.confirmReopen(true);
    expect(ask).not.toHaveBeenCalled();
  });
  it("also defers while Antigravity's setup read is still pending", async () => {
    const { actions, ask } = reopenSetup(false, true);
    await actions.reopenLast();
    expect(actions.getState().reopening).toEqual({ tabId: undefined });
    expect(ask).not.toHaveBeenCalled();
  });
  it.each(["close", "restart", "pause"])("a %s question replaces the Reopen confirmation", async (next) => {
    const { actions, ask } = reopenSetup();
    await actions.reopenLast();
    if (next === "close") await actions.requestClose("a");
    else if (next === "restart") actions.askRestart("a", "plan");
    else actions.pause("a");
    expect(actions.getState().reopening).toBeNull();
    await actions.confirmReopen(true);
    expect(ask).not.toHaveBeenCalled();
  });
  it("an ordinary closed row still reopens through the API immediately", async () => {
    const { actions, reopen, ask } = reopenSetup();
    reopen.mockResolvedValue({ tab_id: "new", number: 2 });
    await actions.reopenLast();
    expect(actions.getState().reopening).toBeNull();
    expect(ask).not.toHaveBeenCalled();
  });
});


it("restart reads the agent detection before allowing an administrator Manual start", async () => {
  const ask = vi.fn().mockResolvedValue({ ok: true });
  const actions = new SessionActions({
    api: { close: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(), restart: vi.fn(), pause: vi.fn(), cont: vi.fn() },
    context: () => ({ endpoint, infos: [{ ...info("a"), agent: "antigravity", elevated: true, mode: "plan" } as SessionInfo], selectedId: "a", detections: [{ cli: "antigravity", installed: true, configPath: "settings.json", configState: "ok", skipsAll: { setting: "dangerouslySkipPermissions" } }] }),
    select: vi.fn(), ask,
  });
  actions.askRestart("a", "manual");
  expect(actions.restartNeedsAck()).toBe(true);
  await actions.confirmRestart();
  expect(ask).not.toHaveBeenCalled();
  await actions.confirmRestart(true);
  expect(ask).toHaveBeenCalledWith("elevated_restart", { tabId: "a", req: { mode: "manual", cols: 120, rows: 30 } });
});


it("the restart question calls a skip-every-prompt Manual launch Bypass but keeps its actual command", () => {
  expect(restartBarText({ ...info("a"), agent: "antigravity" } as SessionInfo, "manual", false, true)).toBe("Restart x · a in Bypass? It ends and runs agy --continue.");
});


it("does not use Windows settings to request acknowledgement for a WSL Manual restart", () => {
  const actions = new SessionActions({
    api: { close: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(), restart: vi.fn(), pause: vi.fn(), cont: vi.fn() },
    context: () => ({ endpoint, infos: [{ ...info("a"), agent: "antigravity", elevated: true, profile_id: "wsl", mode: "plan" } as SessionInfo], selectedId: "a", profiles: [{ id: "wsl", family: "wsl" }], detections: [{ cli: "antigravity", installed: true, configPath: "settings.json", configState: "ok", skipsAll: { setting: "dangerouslySkipPermissions" } }] }),
    select: vi.fn(),
  });
  actions.askRestart("a", "manual");
  expect(actions.restartNeedsAck()).toBe(false);
});

describe("the close prompt reads the harness running now (#413)", () => {
  const tab = (patch: Partial<SessionInfo>): SessionInfo => ({ ...info("a"), ...patch }) as SessionInfo;
  it("asks for a shell tab that started a harness, naming it and the folder it is in", () => {
    const running = tab({ harness: "codex", cwd: "C:\\Users\\Home Office\\StackADE", current_dir: "C:\\dev\\claude-setup" });
    expect(needsCloseConfirm(running)).toBe(true);
    expect(closeBarText(running)).toBe("Codex may be mid-task in claude-setup.");
  });
  it("closes at once a tab launched as a harness once that harness has gone and its shell stays", () => {
    expect(needsCloseConfirm(tab({ agent: "claude" }))).toBe(false);
  });
  it("names the harness that took a launched tab's place, not the one it was launched as", () => {
    expect(closeBarText(tab({ agent: "claude", harness: "codex" }))).toBe("Codex may be mid-task in x.");
  });
  it("closes at once what is not running, whatever ran in it", () => {
    expect(needsCloseConfirm(tab({ harness: "claude", state: { kind: "ended" } }))).toBe(false);
    expect(needsCloseConfirm(tab({ harness: "claude", state: { kind: "exited", code: 0 } }))).toBe(false);
  });
  it("asks for a recognised harness typed into a shell too, as for a launched one, and names it (ruling 52)", () => {
    expect(needsCloseConfirm(tab({ harness: "aider" }))).toBe(true);
    expect(needsCloseConfirm(tab({ agent: "claude", harness: "grok" }))).toBe(true);
    expect(closeBarText(tab({ harness: "aider" }))).toBe("Aider may be mid-task in x.");
  });
  it("still asks for a launched harness that runs, and a recognised one", () => {
    expect(needsCloseConfirm(tab({ agent: "claude", harness: "claude" }))).toBe(true);
    expect(needsCloseConfirm(tab({ agent: "grok", harness: "grok" }))).toBe(true);
  });
  it("takes the question down once the harness it asks about has gone and the shell stays, so it never asks about nothing", () => {
    const asking = (infos: SessionInfo[], focusedId = "a") => closeBarStale({ id: "a", focusedId, infos });
    expect(asking([tab({ harness: "claude" })])).toBe(false);
    expect(asking([tab({ agent: "claude", harness: "codex" })])).toBe(false);
    expect(asking([tab({ agent: "claude" })])).toBe(true);
    expect(asking([tab({})])).toBe(true);
    // A tab whose process ended keeps the harness that ran, and its bar.
    expect(asking([tab({ harness: "claude", state: { kind: "exited", code: 0 } })])).toBe(false);
  });
  it("takes the question down when its tab is gone or is not the one in focus", () => {
    expect(closeBarStale({ id: "a", focusedId: "a", infos: [] })).toBe(true);
    expect(closeBarStale({ id: "a", focusedId: "b", infos: [tab({ harness: "claude" })] })).toBe(true);
  });
  it("requestClose puts the question up for a shell tab running a harness, and closes a plain shell", async () => {
    const close = vi.fn().mockResolvedValue(undefined);
    const actions = new SessionActions({
      api: { close, reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), resume: vi.fn(), restart: vi.fn(), pause: vi.fn(), cont: vi.fn() },
      context: () => ({ endpoint, infos: [tab({ harness: "claude" }), { ...tab({ agent: "claude" }), tab_id: "b" }], selectedId: "a" }),
      select: vi.fn(),
    });
    await actions.requestClose("a");
    expect(actions.getState().closing).toBe("a");
    expect(close).not.toHaveBeenCalled();
    await actions.requestClose("b");
    expect(close).toHaveBeenCalledWith(endpoint, "b");
  });
});

describe("a terminal named in a bar is named as its row is (#413)", () => {
  it("by the folder it is in now, not the one it was launched in", () => {
    const moved = { ...info("a"), cwd: "C:/x", project: "C:/x", current_dir: "C:/dev/claude-setup" } as SessionInfo;
    expect(pauseBarText(moved)).toContain("Pause claude-setup · a?");
    expect(restartBarText({ ...moved, agent: "claude" } as SessionInfo, "plan", false, false, "claude --continue")).toContain("Restart claude-setup · a in Plan?");
  });
});

describe("every start says the background its terminal is drawn with (#344)", () => {
  const plan: ResumePlan = { start: { kind: "harness", harness: "claude", command: "claude --resume a1", form: "by_id" } };
  const refusal = () => new ApiError(409, "This session runs as administrator, so only StackADE's own window can start it.");
  /** A tab of a profile with a theme of its own, and one that follows the app. */
  const row = (tab_id: string, profile_id: string, elevated = false) =>
    ({ ...info(tab_id), profile_id, agent: "claude", mode: "manual", elevated, state: { kind: "ended" } }) as SessionInfo;
  const background = (profileId: string | undefined) => (profileId === "solar" ? "#002b36" : "#242424");
  function drawnSetup({ infos = [] as SessionInfo[], closed = [] as SessionInfo[], antigravityUnread = false } = {}) {
    const restart = vi.fn().mockResolvedValue({ ok: true });
    const resume = vi.fn().mockResolvedValue({ ok: true });
    const reopen = vi.fn().mockResolvedValue({ tab_id: "n" });
    const ask = vi.fn().mockResolvedValue({ tab_id: "n" });
    const actions = new SessionActions({
      api: { close: vi.fn(), reopen, rename: vi.fn(), reorder: vi.fn(), resume, restart, pause: vi.fn(), cont: vi.fn(), resumePlan: vi.fn().mockResolvedValue({ ok: true, plan }), recheckPlan: vi.fn() },
      context: () => ({ endpoint, infos, closed, selectedId: "a", ...(antigravityUnread ? { detectionFailed: new Set(["antigravity"]), detections: [] } : { detections: [{ cli: "antigravity", installed: false, configPath: "settings.json", configState: "missing" }] }) }),
      select: vi.fn(),
      size: () => ({ cols: 100, rows: 40 }),
      background,
      ask,
    });
    return { actions, restart, resume, reopen, ask };
  }

  it("Restart sends its own tab's profile's", async () => {
    const { actions, restart } = drawnSetup({ infos: [row("a", "solar")] });
    actions.askRestart("a", "plan");
    await actions.confirmRestart();
    expect(restart).toHaveBeenCalledWith(endpoint, "a", "plan", { cols: 100, rows: 40, terminal_background: "#002b36" });
  });
  it("an administrator Restart carries it inside the request", async () => {
    const { actions, ask } = drawnSetup({ infos: [row("a", "solar", true)] });
    actions.askRestart("a", "plan");
    await actions.confirmRestart();
    expect(ask).toHaveBeenCalledWith("elevated_restart", { tabId: "a", req: { mode: "plan", cols: 100, rows: 40, terminal_background: "#002b36" } });
  });
  it("Resume sends its own tab's profile's", async () => {
    const { actions, resume } = drawnSetup({ infos: [row("a", "solar")] });
    await actions.resume("a");
    expect(resume).toHaveBeenCalledWith(endpoint, "a", { cols: 100, rows: 40, terminal_background: "#002b36" }, plan);
  });
  it("an administrator Resume takes it as a flat argument", async () => {
    const { actions, ask } = drawnSetup({ infos: [row("a", "solar", true)] });
    await actions.loadResumePlan("a");
    await actions.resume("a");
    expect(ask).toHaveBeenCalledWith("elevated_resume", { tabId: "a", cols: 100, rows: 40, terminalBackground: "#002b36", shown: plan });
  });
  it("Reopen of the latest sends the newest closed row's profile's", async () => {
    const { actions, reopen } = drawnSetup({ closed: [row("x", "solar"), row("y", "pwsh")] });
    await actions.reopenLast();
    expect(reopen.mock.calls).toEqual([[endpoint, undefined, "#002b36"]]);
  });
  it("Reopen from the toast sends that row's, and nothing for a row the window doesn't know", async () => {
    const known = drawnSetup({ infos: [info("a")], closed: [row("x", "pwsh"), row("a", "solar")] });
    await known.actions.requestClose("a");
    await known.actions.confirmClose();
    await known.actions.reopenFromToast();
    expect(known.reopen.mock.calls).toEqual([[endpoint, "a", "#002b36"]]);
    const unknown = drawnSetup({ infos: [info("a")], closed: [row("x", "solar")] });
    await unknown.actions.requestClose("a");
    await unknown.actions.confirmClose();
    await unknown.actions.reopenFromToast();
    expect(unknown.reopen.mock.calls).toEqual([[endpoint, "a", undefined]]);
  });
  it("an administrator Reopen takes it as a flat argument", async () => {
    const { actions, reopen, ask } = drawnSetup({ closed: [row("x", "solar", true)] });
    reopen.mockRejectedValueOnce(refusal());
    await actions.reopenLast();
    expect(ask).toHaveBeenCalledWith("elevated_reopen", { tabId: null, terminalBackground: "#002b36" });
  });
  it("so does one that waited for the Bypass acknowledgement", async () => {
    const { actions, reopen, ask } = drawnSetup({ closed: [{ ...row("x", "solar", true), agent: "antigravity" } as SessionInfo], antigravityUnread: true });
    reopen.mockRejectedValueOnce(refusal());
    // Antigravity's settings weren't read, so the question comes first.
    await actions.reopenLast();
    expect(actions.getState().reopening).toEqual({ tabId: undefined });
    expect(ask).not.toHaveBeenCalled();
    await actions.confirmReopen(true);
    expect(ask).toHaveBeenCalledExactlyOnceWith("elevated_reopen", { tabId: null, terminalBackground: "#002b36" });
  });
});
