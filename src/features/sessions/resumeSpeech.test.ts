import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Endpoint } from "../../generated/Endpoint";
import type { ResumePlan } from "../../generated/ResumePlan";
import type { SessionInfo } from "../../generated/SessionInfo";
import type { ResumePlanAnswer } from "../../lib/api/sessions";
import { mountHook } from "../../test/hooks";
import type { RowModel } from "../sidebar/types";
import { switchAnnouncement } from "../window/announce";
import { SCENARIO_ROWS } from "../window/scenario";
import { SessionAnnouncer } from "../window/SessionAnnouncer";
import { RESUME_HOLD_MAX_MS, SessionActions } from "./sessionActions";

// The Resume bar's note as it is heard (#548): the real actions and the real announcer, joined as LiveApp joins them.
vi.mock("react", async () => ({ ...await vi.importActual("react"), ...(await import("../../test/hooks")).hooks }));

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

const NOTE = "This shell doesn't offer Marshell a way to type its line, so Resume restarts the tab with this command.";
const REFUSED = "PSReadLine isn't loaded in this PowerShell.";
const types: ResumePlan = { start: { kind: "types", harness: "claude", line: "claude --resume a1" } };
const restarts: ResumePlan = { start: { kind: "harness", harness: "claude", command: "claude --resume a1", form: "by_id", mode: "plan" }, directory: "C:/x", note: NOTE };
const ok = (plan: ResumePlan): ResumePlanAnswer => ({ ok: true, plan });
const tab = (tab_id: string): SessionInfo => ({ tab_id, name: tab_id, agent: tab_id === "a" ? "claude" : null, mode: "plan", profile_id: "pwsh", cwd: "C:/x", project: "C:/x", state: { kind: "running" }, command: { kind: "unknown" } }) as SessionInfo;
const row = (id: string): RowModel => ({ ...SCENARIO_ROWS[0]!, id, name: id, status: "idle" });
const switchTo = (id: string) => switchAnnouncement(row(id));

/** Tab a has a Resume bar, up and on screen; tab b is a plain shell. */
async function window() {
  const context = { endpoint: { port: 1, token: "t", platform: "windows" } as Endpoint, infos: [tab("a"), tab("b")], selectedId: "a", terminalsHidden: false };
  const core: { plan: ResumePlanAnswer; closeLag: number } = { plan: ok(types), closeLag: 4 };
  const keys = { onCheckAgain: false };
  const later = <T>(ms: number, value: () => T) => new Promise<T>((done, fail) => setTimeout(() => { try { done(value()); } catch (e) { fail(e); } }, ms));
  const restart = vi.fn(() => later(5, () => ({ ok: true })));
  const typed = { answer: (): void => undefined };
  const sayRef: { current: ((...args: any[]) => void) | null } = { current: null };
  const actions = new SessionActions({
    api: { close: () => later(core.closeLag, () => undefined), resumePlan: () => later(8, () => core.plan), recheckPlan: () => later(8, () => core.plan), restart, resume: vi.fn(), reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), pause: vi.fn(), cont: vi.fn() } as any,
    context: () => context,
    select: () => {},
    settings: { pauseWarned: true, markPauseWarned: async () => {}, allowInput: true },
    ask: (() => later(5, typed.answer)) as any,
    say: (...args: any[]) => sayRef.current?.(...args),
    checkAgainHasKeys: () => keys.onCheckAgain,
  });
  const h = mountHook(() => {
    const toast = actions.getState().toast;
    return SessionAnnouncer({ row: row(context.selectedId), notice: toast ? { id: toast.id, text: toast.text } : null, sayRef });
  });
  const heard: string[] = [];
  let seq = 0;
  const read = () => {
    const message = (h.flush() as { props: { message: { text: string; seq: number } } }).props.message;
    if (message.seq !== seq) heard.push(message.text);
    seq = message.seq;
  };
  const redraw = () => {
    h.rerender();
    read();
  };
  actions.subscribe(() => queueMicrotask(redraw));
  /** Lets `ms` pass, hearing what is said meanwhile. */
  const run = async (ms: number) => {
    for (let left = ms; left > 0; left -= 50) {
      await vi.advanceTimersByTimeAsync(Math.min(left, 50));
      read();
    }
  };
  /** The bar sees tab a's shell, as its effect does. */
  const see = (command: SessionInfo["command"] = context.infos[0]!.command) => {
    context.infos = context.infos.map((info) => (info.tab_id === "a" ? { ...info, command } : info));
    actions.seeResumeBar("a", command, context.selectedId === "a");
  };
  const select = (id: string) => {
    context.selectedId = id;
    redraw();
    see();
  };
  const prompt = (last_exit: number | null = null) => see({ kind: "prompt", last_exit });
  void actions.loadResumePlan("a");
  see();
  await run(2000);
  /** A press on the bar's Resume: one that counts is done only once time has passed, so it isn't waited for. */
  const press = () => void actions.resume("a", false, true);
  return { actions, context, core, keys, typed, restart, heard, run, see, select, prompt, press };
}

/** Tab b is in front, and tab a's shell has reached a prompt behind it, where Resume restarts. */
async function behindTabB() {
  const w = await window();
  w.select("b");
  w.core.plan = ok(restarts);
  w.prompt();
  await w.run(3000);
  w.heard.length = 0;
  return w;
}

/** The front tab b is closed: the core's next list is drawn after `drawn` ms, bringing tab a up, and the close answers after `closeLag`. */
async function closeTabB(w: Awaited<ReturnType<typeof window>>, closeLag: number, drawn = 2) {
  w.core.closeLag = closeLag;
  void w.actions.requestClose("b");
  setTimeout(() => {
    w.context.infos = w.context.infos.filter((info) => info.tab_id !== "b");
    w.select("a");
  }, drawn);
}

describe("the bar's note beside what answers the person (#548)", () => {
  it.each([
    ["the close answers after the list and before the plan", 4, 2, [switchTo("a"), "Closed b."]],
    ["the plan answers before the close", 30, 2, [switchTo("a"), "Closed b."]],
    ["the close answers before the list", 1, 5, ["Closed b.", switchTo("a")]],
  ])("is heard last when the front tab closes and %s", async (_name, closeLag, drawn, first) => {
    const w = await behindTabB();
    await closeTabB(w, closeLag, drawn);
    await w.run(6000);
    expect(w.heard).toEqual([...first, NOTE]);
    expect(w.actions.getState().toast).toMatchObject({ text: "Closed b.", reopenId: "b" });
  });

  it("is heard after the refusal of a click made just after a switch", async () => {
    const w = await window();
    w.select("b");
    await w.run(2000);
    w.heard.length = 0;
    w.select("a");
    await w.run(700);
    w.typed.answer = () => {
      throw { kind: "not_ready", message: REFUSED };
    };
    w.core.plan = ok(restarts);
    w.press();
    await w.run(6000);
    expect(w.heard).toEqual([switchTo("a"), REFUSED, NOTE]);
  });

  it("ignores a press until the note has been said", async () => {
    const w = await behindTabB();
    await closeTabB(w, 30);
    await w.run(1615);
    w.press();
    await w.run(1000);
    w.press();
    await w.run(100);
    expect(w.heard).not.toContain(NOTE);
    expect(w.restart).not.toHaveBeenCalled();
    await w.run(400);
    expect(w.heard).toContain(NOTE);
    w.press();
    await w.run(100);
    expect(w.restart).toHaveBeenCalledTimes(1);
  });

  it("stops holding a press at the bound where the note is kept from being said", async () => {
    const w = await window();
    let n = 0;
    const talk = () => w.actions.notify(`Merged ${n++}.`);
    talk();
    const busy = setInterval(talk, 1000);
    w.core.plan = ok(restarts);
    w.prompt();
    // The plan lands, and the bar changes, 8 ms after the prompt.
    await w.run(8 + RESUME_HOLD_MAX_MS - 1);
    w.press();
    expect(w.actions.getState().resuming).toEqual([]);
    await w.run(1);
    w.press();
    await w.run(100);
    clearInterval(busy);
    expect(w.restart).toHaveBeenCalledTimes(1);
    expect(w.heard).not.toContain(NOTE);
    expect(RESUME_HOLD_MAX_MS).toBe(4600);
  });

  /** The note waits: a toast has just been said. */
  async function noteWaiting() {
    const w = await window();
    w.actions.notify("Merged.");
    await w.run(10);
    w.core.plan = ok(restarts);
    w.prompt();
    await w.run(100);
    expect(w.heard).not.toContain(NOTE);
    return w;
  }

  // The note comes back and takes the keys to Resume, whose description is that note.
  it.each([
    ["a retry", () => undefined],
    ["Check again", (actions: SessionActions) => void actions.recheckResumePlan("a")],
  ])("doesn't say a waiting note once %s has moved the keys to Resume", async (_name, ask) => {
    const w = await noteWaiting();
    w.core.plan = { ok: false, reason: "A program runs in the terminal." };
    w.prompt(1);
    await w.run(100);
    w.keys.onCheckAgain = true;
    w.core.plan = ok(restarts);
    ask(w.actions);
    await w.run(5000);
    expect(w.heard).not.toContain(NOTE);
  });

  // Nobody heard the note a newer one replaced, so it isn't what was last said.
  it("says a note that was replaced while it waited, when the bar brings it back", async () => {
    const w = await noteWaiting();
    w.core.plan = ok({ ...restarts, note: "Another note." });
    w.prompt(1);
    await w.run(100);
    w.select("b");
    await w.run(5000);
    w.core.plan = ok(restarts);
    w.select("a");
    await w.run(5000);
    expect(w.heard.filter((text) => text === NOTE)).toEqual([NOTE]);
  });

  it("says each of two tabs' notes once, though they are the same words", async () => {
    const w = await window();
    const seeB = (command: SessionInfo["command"]) => w.actions.seeResumeBar("b", command, w.context.selectedId === "b");
    void w.actions.loadResumePlan("b");
    seeB({ kind: "unknown" });
    await w.run(100);
    w.actions.notify("Merged.");
    await w.run(10);
    w.core.plan = ok(restarts);
    w.prompt();
    await w.run(100);
    w.select("b");
    seeB({ kind: "prompt", last_exit: null });
    await w.run(6000);
    w.select("a");
    await w.run(6000);
    expect(w.heard).toEqual(["Merged.", switchTo("b"), NOTE, switchTo("a"), NOTE]);
  });

  it("doesn't say a waiting note once its bar has gone", async () => {
    const w = await noteWaiting();
    w.actions.forgetResumePlan("a");
    await w.run(5000);
    expect(w.heard).not.toContain(NOTE);
  });

  it("doesn't say a waiting note once the plan has changed again", async () => {
    const w = await noteWaiting();
    w.core.plan = ok(types);
    w.prompt(1);
    await w.run(5000);
    expect(w.heard).not.toContain(NOTE);
  });

  it("doesn't say a waiting note once its tab has left, and says it when the tab is back", async () => {
    const w = await noteWaiting();
    w.select("b");
    await w.run(5000);
    expect(w.heard).not.toContain(NOTE);
    w.select("a");
    await w.run(5000);
    expect(w.heard.filter((text) => text === NOTE)).toEqual([NOTE]);
  });
});
