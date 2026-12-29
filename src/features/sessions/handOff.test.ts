import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Endpoint } from "../../generated/Endpoint";
import type { SessionInfo } from "../../generated/SessionInfo";
import { handedOff, NO_SHELL, nextStep, OPEN_FAILED_WAIT_MS, sayUnlessOpened, shellOpened, shellPagesId, shellPanelReducer, type ShellPanelAction, type ShellPanelState } from "./handOff";

const infos = (...ids: string[]) => ids.map((tab_id) => ({ tab_id }) as SessionInfo);

const endpoint = {} as Endpoint;
const started = (tabId: string): ShellPanelAction => ({ type: "started", shell: { endpoint, tabId, cwd: "C:\\work" } });
/** The core's answer to the press, or its event through `handedOff`: both say the same thing. */
const adopt = (tabId: string): ShellPanelAction => ({ type: "adopted", endpoint, tabId });
/** The press answered with a 404. */
const notFound = (tabId: string): ShellPanelAction => ({ type: "notFound", endpoint, tabId });

/** The shell panel as LiveApp drives it: after each step the reducer's state takes `nextStep` until there is nothing left to do. */
function drivenPanel() {
  let state: ShellPanelState = NO_SHELL;
  const listed: string[] = [];
  const handOvers: string[] = [];
  const send = (action: ShellPanelAction) => void (state = shellPanelReducer(state, action));
  const settle = () => {
    for (let step = nextStep(state, endpoint, infos(...listed)); step !== null; step = nextStep(state, endpoint, infos(...listed))) {
      if (step.type === "handedOver") handOvers.push(step.tabId);
      send(step);
    }
  };
  return {
    handOvers,
    do: (...actions: ShellPanelAction[]) => {
      actions.forEach(send);
      settle();
    },
    lists: (tabId: string) => {
      listed.push(tabId);
      settle();
    },
    closes: (tabId: string) => {
      listed.splice(listed.indexOf(tabId), 1);
      settle();
    },
    opened: (tabId: string) => shellOpened(state, infos(...listed), tabId),
    pages: () => shellPagesId(state, endpoint),
    panel: () => state.panel?.tabId,
    state: () => state,
  };
}

describe("the shell panel's hand-over", () => {
  it("runs once when the event comes before the answer, and keeps the new shell", () => {
    const w = drivenPanel();
    w.do(started("a"));
    w.lists("a");
    w.do(started("b"));
    w.do(adopt("a"));
    expect(w.handOvers).toEqual(["a"]);
    expect(w.panel()).toBe("b");
  });

  it("runs once when the answer comes before the event, and lets go of the shell only when the list holds it", () => {
    const w = drivenPanel();
    w.do(started("a"));
    w.do(adopt("a"));
    expect(w.handOvers).toEqual([]);
    expect(w.panel()).toBe("a");
    w.lists("a");
    expect(w.handOvers).toEqual(["a"]);
    expect(w.panel()).toBeUndefined();
    w.do(started("b"));
    expect(w.panel()).toBe("b");
  });

  it("runs once when the answer comes after the hand-over but before the new shell", () => {
    const w = drivenPanel();
    w.do(started("a"));
    w.lists("a");
    w.do(adopt("a"));
    w.do(started("b"));
    expect(w.handOvers).toEqual(["a"]);
    expect(w.panel()).toBe("b");
  });

  it("keeps the new shell when it and the late answer are taken in one step, in either order", () => {
    for (const step of [[started("b"), adopt("a")], [adopt("a"), started("b")]]) {
      const w = drivenPanel();
      w.do(started("a"));
      w.lists("a");
      w.do(...step);
      expect(w.handOvers).toEqual(["a"]);
      expect(w.panel()).toBe("b");
    }
  });

  it("hands over once when the answer never comes", () => {
    const w = drivenPanel();
    w.do(started("a"));
    w.lists("a");
    w.do(started("b"));
    expect(w.handOvers).toEqual(["a"]);
    expect(w.panel()).toBe("b");
  });

  it("ignores a late answer for an earlier shell after the core has handed over the next one", () => {
    const w = drivenPanel();
    w.do(started("a"));
    w.lists("a");
    w.do(started("b"));
    w.lists("b");
    w.do(started("c"), adopt("a"));
    expect(w.handOvers).toEqual(["a", "b"]);
    expect(w.panel()).toBe("c");
  });

  it("drops only the shell that is named: one that ended, or one the core answers it doesn't have", () => {
    const w = drivenPanel();
    w.do(started("a"));
    w.lists("a");
    w.do(started("b"));
    w.do({ type: "dropped", tabId: "a" });
    expect(w.panel()).toBe("b");
    w.do({ type: "dropped", tabId: "b" });
    expect(w.panel()).toBeUndefined();
    w.do(started("c"), { type: "dropped", tabId: "b" }, notFound("b"));
    expect(w.panel()).toBe("c");
  });

  it("still hands over a shell that ended before the list showed it as a tab", () => {
    const w = drivenPanel();
    w.do(started("a"));
    w.do({ type: "dropped", tabId: "a" });
    w.do(started("b"));
    w.do(adopt("a"));
    w.lists("a");
    expect(w.handOvers).toEqual(["a"]);
    expect(w.panel()).toBe("b");
  });

  it("still hands over after a second press, between the answer and the list, was told there is no shell", () => {
    const w = drivenPanel();
    w.do(started("a"));
    w.do(adopt("a"));
    w.do(notFound("a"));
    w.do(started("b"));
    w.lists("a");
    expect(w.handOvers).toEqual(["a"]);
    expect(w.panel()).toBe("b");
  });

  it("hands over a shell the page took up from the core when the list already holds it as a tab", () => {
    const w = drivenPanel();
    w.lists("a");
    w.do(started("a"));
    expect(w.handOvers).toEqual(["a"]);
    expect(w.panel()).toBeUndefined();
    w.do(started("b"));
    expect(w.panel()).toBe("b");
  });

  it("hands over a shell a harness moved at the moment of the press, whose 404 came before the list", () => {
    const w = drivenPanel();
    w.do(started("a"));
    w.do(notFound("a"));
    expect(w.panel()).toBeUndefined();
    w.do(started("b"));
    w.lists("a");
    expect(w.handOvers).toEqual(["a"]);
    expect(w.panel()).toBe("b");
  });

  it("gives the panel a new shell for one that ended, and waits on it for nothing: a press on the next one hands that over", () => {
    const w = drivenPanel();
    w.do(started("a"), notFound("a"));
    expect(w.panel()).toBeUndefined();
    w.do(started("b"));
    w.do(adopt("b"));
    w.lists("b");
    expect(w.handOvers).toEqual(["b"]);
    expect(w.panel()).toBeUndefined();
    expect(w.state().adopted).toBeNull();
  });

  it("ignores a 404 that comes after the hand-over", () => {
    const w = drivenPanel();
    w.do(started("a"));
    w.lists("a");
    w.do(started("b"));
    w.do(notFound("a"));
    expect(w.handOvers).toEqual(["a"]);
    expect(w.panel()).toBe("b");
    expect(w.state().adopted).toBeNull();
  });

  it("stops waiting for a shell that wasn't found once its core is replaced", () => {
    const w = drivenPanel();
    w.do(started("a"), notFound("a"));
    expect(nextStep(w.state(), {} as Endpoint, infos("a"))).toEqual({ type: "coreReplaced" });
  });

  it("forgets an adopt that belongs to a core that has been replaced", () => {
    const w = drivenPanel();
    w.do(started("a"));
    w.do(adopt("a"));
    w.do({ type: "coreReplaced" });
    expect(w.state().adopted).toBeNull();
    expect(w.state().panel?.tabId).toBe("a");
  });
});

// Slice 6v decision 10: a page open in the shell's tabs is not loaded again by the hand-over.
describe("the tab id the Sidebar Shell's pages are under", () => {
  it("stays the pressed shell's after its 404, until the list shows it, so no page is unloaded on the way", () => {
    const w = drivenPanel();
    w.do(started("a"));
    expect(w.pages()).toBe("a");
    w.do(notFound("a"));
    expect(w.pages()).toBe("a");
    w.lists("a");
    expect(w.pages()).toBeNull();
    w.do(started("b"));
    expect(w.pages()).toBe("b");
  });

  it("is the new shell's as soon as there is one, and none under another core", () => {
    const w = drivenPanel();
    w.do(started("a"), notFound("a"));
    expect(shellPagesId(w.state(), {} as Endpoint)).toBeNull();
    w.do(started("b"));
    expect(w.pages()).toBe("b");
  });
});

// The owner's ruling on #752: nothing is said when the tab opened after all.
describe("a press whose request failed", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());

  const press = (w: ReturnType<typeof drivenPanel>) => {
    const say = vi.fn();
    sayUnlessOpened(() => w.opened("a"), say);
    return say;
  };

  it("says nothing when the list showed the shell as a tab before the failure", () => {
    const w = drivenPanel();
    w.do(started("a"));
    w.lists("a");
    w.do(notFound("a"));
    const say = press(w);
    vi.advanceTimersByTime(OPEN_FAILED_WAIT_MS);
    expect(say).not.toHaveBeenCalled();
  });

  it("says nothing when the list shows it shortly after, whatever the failure", () => {
    for (const failure of [[notFound("a")], []]) {
      const w = drivenPanel();
      w.do(started("a"), ...failure);
      const say = press(w);
      vi.advanceTimersByTime(OPEN_FAILED_WAIT_MS - 1);
      w.lists("a");
      vi.advanceTimersByTime(1);
      expect(w.handOvers).toEqual(["a"]);
      expect(say).not.toHaveBeenCalled();
    }
  });

  it("says nothing when the tab it opened is closed again within the wait", () => {
    const w = drivenPanel();
    w.do(started("a"), notFound("a"));
    const say = press(w);
    w.lists("a");
    w.closes("a");
    vi.advanceTimersByTime(OPEN_FAILED_WAIT_MS);
    expect(say).not.toHaveBeenCalled();
  });

  it("says so once, after the wait, when the list never shows it", () => {
    const w = drivenPanel();
    w.do(started("a"), notFound("a"), started("b"));
    const say = press(w);
    vi.advanceTimersByTime(OPEN_FAILED_WAIT_MS - 1);
    expect(say).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(say).toHaveBeenCalledTimes(1);
  });
});

describe("handedOff", () => {
  it("is null while the panel's tab isn't listed", () => {
    expect(handedOff("p", undefined, infos("a", "b"))).toBeNull();
  });

  it("is null when there is no panel", () => {
    expect(handedOff(undefined, undefined, infos("a"))).toBeNull();
  });

  it("returns the id once the list holds it", () => {
    expect(handedOff("p", undefined, infos("a", "p"))).toBe("p");
  });

  it("is null when Open as a session is already completing it", () => {
    expect(handedOff("p", "p", infos("p"))).toBeNull();
  });
});
