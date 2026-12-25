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
import { RESUME_HOLD_MS, SessionActions } from "./sessionActions";

// The Resume bar's note as it is heard (#548): the real actions and the real announcer, joined as LiveApp joins them.
vi.mock("react", async () => ({ ...await vi.importActual("react"), ...(await import("../../test/hooks")).hooks }));

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

const NOTE = "Claude Code recorded no conversation here, so Resume starts a new one.";
const REFUSED = "Its shell profile was removed.";
const plain: ResumePlan = { start: { kind: "harness", harness: "claude", command: "claude --continue", form: "by_id", mode: "plan" }, directory: "C:/x" };
const noted: ResumePlan = { start: { kind: "harness", harness: "claude", command: "claude --resume a1", form: "by_id", mode: "plan" }, directory: "C:/x", note: NOTE };
/** The same words about another command: a plan that changed, whose note did not. */
const renoted: ResumePlan = { ...noted, start: { kind: "harness", harness: "claude", command: "claude --resume a2", form: "by_id", mode: "plan" } };
const ok = (plan: ResumePlan): ResumePlanAnswer => ({ ok: true, plan });
/** Tab a has stopped with its terminal kept; tab b is a plain shell. */
const tab = (tab_id: string): SessionInfo => ({ tab_id, name: tab_id, agent: tab_id === "a" ? "claude" : null, mode: "plan", profile_id: "pwsh", cwd: "C:/x", project: "C:/x", state: tab_id === "a" ? { kind: "exited", code: 0 } : { kind: "running" }, command: { kind: "unknown" } }) as SessionInfo;
const row = (id: string): RowModel => ({ ...SCENARIO_ROWS[0]!, id, name: id, status: "idle" });
const switchTo = (id: string) => switchAnnouncement(row(id));

/** Tab a has a Resume bar, up and on screen; tab b is a plain shell. */
async function window({ elevated = false } = {}) {
  const context = { endpoint: { port: 1, token: "t", platform: "windows" } as Endpoint, infos: [{ ...tab("a"), elevated }, tab("b")], selectedId: "a", terminalsHidden: false };
  const core: { plan: ResumePlanAnswer; planLag: number; closeLag: number; refusal?: string } = { plan: ok(plain), planLag: 8, closeLag: 4 };
  const keys = { onCheckAgain: false, onResume: false };
  const later = <T>(ms: number, value: () => T) => new Promise<T>((done, fail) => setTimeout(() => { try { done(value()); } catch (e) { fail(e); } }, ms));
  const resume = vi.fn(() => later(5, () => (core.refusal === undefined ? { ok: true } : { ok: false, reason: core.refusal })));
  const ask = vi.fn(() => later(5, () => undefined));
  const sayRef: { current: ((...args: any[]) => void) | null } = { current: null };
  const actions = new SessionActions({
    api: { close: () => later(core.closeLag, () => undefined), resumePlan: () => later(core.planLag, () => core.plan), recheckPlan: () => later(core.planLag, () => core.plan), restart: vi.fn(), resume, reopen: vi.fn(), rename: vi.fn(), reorder: vi.fn(), pause: vi.fn(), cont: vi.fn() } as any,
    context: () => context,
    // As LiveApp's `reveal`: the tab is chosen, and the window draws it with whatever else the press changed.
    select: (id: string) => {
      context.selectedId = id;
      queueMicrotask(() => redraw());
    },
    settings: { pauseWarned: true, markPauseWarned: async () => {} },
    ask: ask as any,
    say: (...args: any[]) => sayRef.current?.(...args),
    checkAgainHasKeys: () => keys.onCheckAgain,
    resumeHasKeys: () => keys.onResume,
  });
  // ResumeBar's effect on its answer: "Check again" goes with its refusal, and Resume takes the keys it had.
  actions.subscribe(() => {
    if (keys.onCheckAgain && actions.getState().resumePlans.a?.ok) Object.assign(keys, { onCheckAgain: false, onResume: true });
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
  /** The bar says whether tab a is on screen, as its effect does. */
  const see = () => actions.seeResumeBar("a", context.selectedId === "a");
  const select = (id: string) => {
    context.selectedId = id;
    redraw();
    see();
  };
  /** Tab a's bar asks again, as its effect does when the tab or the core changes. */
  const reload = () => void actions.loadResumePlan("a");
  reload();
  see();
  await run(2000);
  /** A press on the bar's Resume: one that counts is done only once time has passed, so it isn't waited for. */
  const press = () => void actions.resume("a", false, true);
  return { actions, context, core, keys, ask, resume, heard, run, see, select, reload, press };
}

/** Tab b is in front, and tab a's bar has had a plan with a note behind it. */
async function behindTabB() {
  const w = await window();
  w.select("b");
  w.core.plan = ok(noted);
  w.reload();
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
    w.core.refusal = REFUSED;
    w.core.plan = ok(noted);
    w.press();
    await w.run(6000);
    expect(w.heard).toEqual([switchTo("a"), REFUSED, NOTE]);
  });

  /** A press that must only say the note, and then the press that runs it. */
  async function saysThenRuns(w: Awaited<ReturnType<typeof window>>) {
    w.heard.length = 0;
    w.press();
    await w.run(50);
    expect(w.heard).toEqual([NOTE]);
    expect(w.resume).not.toHaveBeenCalled();
    // A double-click's second press, or a held Enter's.
    w.press();
    await w.run(RESUME_HOLD_MS);
    expect(w.resume).not.toHaveBeenCalled();
    w.press();
    await w.run(100);
    expect(w.resume).toHaveBeenCalledTimes(1);
  }

  /** Tab a's bar turned to a plan with a note, and the person left for tab b before the note's turn. */
  async function leftUnheard() {
    const w = await window();
    w.actions.notify("Merged.");
    await w.run(10);
    w.core.plan = ok(noted);
    w.reload();
    await w.run(400);
    w.select("b");
    await w.run(6000);
    expect(w.heard).not.toContain(NOTE);
    return w;
  }

  it.each([700, 1615, 2500])("says the note at a press %i ms after the front tab closes and it comes back, and resumes at the next one", async (after) => {
    const w = await leftUnheard();
    await closeTabB(w, 30);
    await w.run(after);
    expect(w.heard).not.toContain(NOTE);
    await saysThenRuns(w);
    await w.run(6000);
    // Said by the press: the waiting copy isn't said a second time.
    expect(w.heard.filter((text) => text === NOTE)).toEqual([NOTE]);
  });

  it("says the note at a press while the plan of coming back is still out", async () => {
    const w = await leftUnheard();
    w.core.planLag = 2000;
    w.select("a");
    await w.run(1700);
    await saysThenRuns(w);
  });

  it("still says the note where the plan was loaded again while the tab was away", async () => {
    const w = await leftUnheard();
    void w.actions.loadResumePlan("a");
    await w.run(3000);
    w.select("a");
    await w.run(5000);
    expect(w.heard).toContain(NOTE);
  });

  it("says the note at a press while something else keeps it waiting", async () => {
    const w = await window();
    let n = 0;
    const talk = () => w.actions.notify(`Merged ${n++}.`);
    talk();
    const busy = setInterval(talk, 1000);
    w.core.plan = ok(noted);
    w.reload();
    await w.run(6000);
    expect(w.heard).not.toContain(NOTE);
    await saysThenRuns(w);
    clearInterval(busy);
  });

  it("ignores a press while the hold is on, though the note is still unheard", async () => {
    const w = await window();
    w.actions.notify("Merged.");
    await w.run(10);
    w.core.plan = ok(noted);
    w.reload();
    await w.run(100);
    w.heard.length = 0;
    w.press();
    await w.run(50);
    expect(w.heard).toEqual([]);
    expect(w.resume).not.toHaveBeenCalled();
  });

  const PRESS_AGAIN = "Press Resume to run what the bar shows.";

  /** Tab a's bar shows a refusal that has been said, and the core has a plan with a note for the next look. */
  async function refusedBar() {
    const w = await window();
    w.core.plan = { ok: false, reason: REFUSED };
    w.reload();
    await w.run(20_000);
    expect(w.heard).toEqual([REFUSED]);
    w.core.plan = ok(noted);
    w.heard.length = 0;
    return w;
  }

  // The announcer is idle, so a note handed over with the toast still unsaid would start ahead of it (#555).
  it("says the note after the toast of a palette Resume on a refused bar", async () => {
    const w = await refusedBar();
    void w.actions.resume("a");
    await w.run(4000);
    expect(w.heard).toEqual([PRESS_AGAIN, NOTE]);
    expect(w.resume).not.toHaveBeenCalled();
  });

  // The second live check's row (#559): the tab's bar had never been on screen. An administrator tab is the one whose
  // menu Resume only shows its bar.
  it("says the tab, the toast and then the note for a menu's Resume of a tab whose bar never loaded", async () => {
    const w = await window({ elevated: true });
    w.select("b");
    w.actions.forgetResumePlan("a");
    w.core.plan = ok(noted);
    await w.run(3000);
    w.heard.length = 0;
    void w.actions.resume("a");
    void w.actions.loadResumePlan("a");
    w.see();
    await w.run(4000);
    expect(w.heard).toEqual([switchTo("a"), PRESS_AGAIN, NOTE]);
    expect(w.ask).not.toHaveBeenCalled();
  });

  it("says the tab, the toast and then the note again for a menu's Resume of a bar that had loaded", async () => {
    const w = await window({ elevated: true });
    w.core.plan = ok(noted);
    w.reload();
    await w.run(3000);
    w.select("b");
    await w.run(3000);
    w.heard.length = 0;
    void w.actions.resume("a");
    w.see();
    await w.run(4000);
    expect(w.heard).toEqual([switchTo("a"), PRESS_AGAIN, NOTE]);
  });

  // The switch line is long said by then, so nothing but the bar's own turn keeps the note behind the toast.
  it("says the toast ahead of the note where the plan lands after the switch line is said", async () => {
    const w = await window({ elevated: true });
    w.select("b");
    w.actions.forgetResumePlan("a");
    w.core.plan = ok(noted);
    w.core.planLag = 2000;
    await w.run(3000);
    w.heard.length = 0;
    void w.actions.resume("a");
    void w.actions.loadResumePlan("a");
    w.see();
    await w.run(5000);
    expect(w.heard).toEqual([switchTo("a"), PRESS_AGAIN, NOTE]);
  });

  it("says the tab and the reason, and no toast, for a menu's Resume of a tab whose first answer is a refusal", async () => {
    const w = await window({ elevated: true });
    w.select("b");
    w.actions.forgetResumePlan("a");
    w.core.plan = { ok: false, reason: REFUSED };
    await w.run(3000);
    w.heard.length = 0;
    void w.actions.resume("a");
    void w.actions.loadResumePlan("a");
    w.see();
    await w.run(20_000);
    expect(w.heard).toEqual([switchTo("a"), REFUSED]);
  });

  it("says that note at a press made before its turn, and not again", async () => {
    const w = await refusedBar();
    void w.actions.resume("a");
    await w.run(100);
    expect(w.heard).toEqual([PRESS_AGAIN]);
    await saysThenRuns(w);
  });

  /** Tab a's refusal has been said, and the next look finds it gone, with no note to say. */
  async function clears() {
    const w = await refusedBar();
    w.core.plan = ok(plain);
    return w;
  }

  it("says Resume can be pressed, after what answers the person, where the refusal has cleared by itself", async () => {
    const w = await clears();
    w.actions.notify("Merged.");
    await w.run(10);
    w.reload();
    await w.run(6000);
    expect(w.heard).toEqual(["Merged.", PRESS_AGAIN]);
  });

  it("says it once, however often the bar asks again after the refusal is gone", async () => {
    const w = await clears();
    for (let n = 1; n < 20; n++) {
      w.reload();
      await w.run(200);
    }
    await w.run(6000);
    expect(w.heard).toEqual([PRESS_AGAIN]);
  });

  it("says the tab and then that, to a tab that left before the clearing's turn", async () => {
    const w = await clears();
    w.actions.notify("Merged.");
    await w.run(10);
    w.reload();
    await w.run(100);
    w.select("b");
    await w.run(5000);
    expect(w.heard).not.toContain(PRESS_AGAIN);
    w.heard.length = 0;
    w.select("a");
    await w.run(5000);
    expect(w.heard).toEqual([switchTo("a"), PRESS_AGAIN]);
  });

  it("says no note after Check again, whose Resume takes the keys and is read with it", async () => {
    const w = await refusedBar();
    w.keys.onCheckAgain = true;
    void w.actions.recheckResumePlan("a", true);
    await w.run(4000);
    expect(w.heard).toEqual([]);
  });

  // Round 5's row: the plan of coming up lands after the close, so the wait is on too.
  it("ignores a press in the wait after the closed tab's bar changes, says the note at the next, and runs the one after", async () => {
    const w = await behindTabB();
    w.core.plan = ok(renoted);
    await closeTabB(w, 30);
    await w.run(700);
    w.heard.length = 0;
    w.press();
    await w.run(50);
    expect(w.heard).toEqual([]);
    await w.run(865);
    await saysThenRuns(w);
  });

  it("says the note of a plan that took 2 s to land at a press after the wait", async () => {
    const w = await behindTabB();
    w.core.plan = ok(renoted);
    w.core.planLag = 2000;
    w.select("a");
    await w.run(1900);
    // Sentences the person's own actions bring keep the note waiting.
    let n = 0;
    const talk = () => w.actions.notify(`Merged ${n++}.`);
    talk();
    const busy = setInterval(talk, 1000);
    await w.run(100 + RESUME_HOLD_MS);
    expect(w.heard).not.toContain(NOTE);
    await saysThenRuns(w);
    clearInterval(busy);
  });

  // The note's words have only begun: a press already on its way was aimed at what the bar said before (#555).
  it("ignores a press 100 ms into a note that started in its turn, and runs one after the wait", async () => {
    // Left unheard and come back to, so the wait from the change itself is long over.
    const w = await leftUnheard();
    w.select("a");
    for (let i = 0; i < 100 && !w.heard.includes(NOTE); i++) await w.run(50);
    expect(w.heard).toContain(NOTE);
    await w.run(100);
    w.press();
    await w.run(50);
    expect(w.resume).not.toHaveBeenCalled();
    await w.run(RESUME_HOLD_MS);
    w.press();
    await w.run(100);
    expect(w.resume).toHaveBeenCalledTimes(1);
  });

  it("runs a press made once the wait from the note's start is over", async () => {
    const w = await window();
    w.core.plan = ok(noted);
    w.reload();
    await w.run(RESUME_HOLD_MS + 50);
    expect(w.heard).toContain(NOTE);
    w.press();
    await w.run(100);
    expect(w.resume).toHaveBeenCalledTimes(1);
  });

  /** The note waits: a toast has just been said. */
  async function noteWaiting() {
    const w = await window();
    w.actions.notify("Merged.");
    await w.run(10);
    w.core.plan = ok(noted);
    w.reload();
    await w.run(100);
    expect(w.heard).not.toContain(NOTE);
    return w;
  }

  // The note comes back and takes the keys to Resume, whose description is that note.
  it.each([
    ["a reload", (actions: SessionActions) => void actions.loadResumePlan("a")],
    ["Check again", (actions: SessionActions) => void actions.recheckResumePlan("a")],
  ])("doesn't say a waiting note once %s has moved the keys to Resume", async (_name, askAgain) => {
    const w = await noteWaiting();
    w.core.plan = { ok: false, reason: REFUSED };
    w.reload();
    await w.run(100);
    w.keys.onCheckAgain = true;
    w.core.plan = ok(noted);
    askAgain(w.actions);
    await w.run(5000);
    expect(w.heard).not.toContain(NOTE);
  });

  // Nobody heard the note a newer one replaced, so it isn't what was last said.
  it("says a note that was replaced while it waited, when the bar brings it back", async () => {
    const w = await noteWaiting();
    w.core.plan = ok({ ...noted, note: "Another note." });
    w.reload();
    await w.run(100);
    w.select("b");
    await w.run(5000);
    w.core.plan = ok(noted);
    w.select("a");
    await w.run(5000);
    expect(w.heard.filter((text) => text === NOTE)).toEqual([NOTE]);
  });

  it("says each of two tabs' notes once, though they are the same words", async () => {
    const w = await window();
    w.context.infos = w.context.infos.map((info) => ({ ...info, state: { kind: "exited", code: 0 } }));
    const seeB = () => w.actions.seeResumeBar("b", w.context.selectedId === "b");
    void w.actions.loadResumePlan("b");
    seeB();
    await w.run(100);
    w.actions.notify("Merged.");
    await w.run(10);
    w.core.plan = ok(noted);
    w.reload();
    await w.run(100);
    w.select("b");
    seeB();
    void w.actions.loadResumePlan("b");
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
    w.core.plan = ok(plain);
    w.reload();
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
