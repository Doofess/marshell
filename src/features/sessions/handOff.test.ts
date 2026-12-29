import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Endpoint } from "../../generated/Endpoint";
import type { PaneView } from "../../generated/PaneView";
import type { SessionInfo } from "../../generated/SessionInfo";
import { openKeys } from "../browser/useBrowserPages";
import { SHELL_OWNER } from "../pane/paneOwner";
import { paneReducer } from "../pane/paneState";
import { handedOff, NO_SHELL, nextStep, OPEN_FAILED_WAIT_MS, sayUnlessOpened, shellOpened, shellPagesId, shellPanelReducer, type ShellPanelAction, type ShellPanelState } from "./handOff";

const infos = (...ids: string[]) => ids.map((tab_id) => ({ tab_id }) as SessionInfo);

const NO_PANE: PaneView = { open: true, width: null, sessions: {}, recent: [] };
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
  let corePanel: string | undefined;
  const next = () => nextStep(state, endpoint, infos(...listed), corePanel);
  const handOvers: string[] = [];
  // The side pane, with one page open in the Sidebar Shell's tabs, and the pages the app loads for it, in order (useBrowserPages).
  let pane: PaneView = paneReducer(NO_PANE, { type: "openPage", session: SHELL_OWNER, url: "https://shell.example/" });
  let live = new Set<string>();
  const loads: string[] = [];
  const draw = () => {
    const open = openKeys(pane, new Set(listed), shellPagesId(state, endpoint));
    loads.push(...[...open].filter((key) => !live.has(key)));
    live = open;
  };
  const send = (action: ShellPanelAction) => {
    state = shellPanelReducer(state, action);
    draw();
  };
  const settle = () => {
    for (let step = next(); step !== null; step = next()) {
      if (step.type === "handedOver") {
        handOvers.push(step.tabId);
        pane = paneReducer(pane, { type: "handOver", from: SHELL_OWNER, to: step.tabId });
      }
      send(step);
    }
  };
  return {
    handOvers,
    loads,
    /** The person opens another page in the Sidebar Shell. */
    opensPage: (url: string) => {
      pane = paneReducer(pane, { type: "openPage", session: SHELL_OWNER, url });
      draw();
    },
    do: (...actions: ShellPanelAction[]) => {
      actions.forEach(send);
      settle();
    },
    lists: (tabId: string) => {
      listed.push(tabId);
      draw();
      settle();
    },
    /** A list frame that names the core's panel shell (`shell_panel`). */
    holds: (tabId: string) => {
      corePanel = tabId;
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
    expect(w.state().waiting).toEqual([]);
  });

  it("ignores a 404 that comes after the hand-over", () => {
    const w = drivenPanel();
    w.do(started("a"));
    w.lists("a");
    w.do(started("b"));
    w.do(notFound("a"));
    expect(w.handOvers).toEqual(["a"]);
    expect(w.panel()).toBe("b");
    expect(w.state().waiting).toEqual([]);
  });

  it("hands over both, oldest first, when the new shell is pressed before the list shows the old one, whatever that press got", () => {
    for (const second of [adopt("b"), notFound("b")]) {
      const w = drivenPanel();
      w.do(started("a"), notFound("a"), started("b"));
      w.do(second);
      expect(w.pages()).toBe("a");
      w.lists("a");
      w.lists("b");
      expect(w.handOvers).toEqual(["a", "b"]);
      expect(w.loads).toEqual(["a/t1"]);
    }
  });

  it("hands over the new shell alone when the pressed one before it had really ended", () => {
    const w = drivenPanel();
    w.do(started("a"), notFound("a"), started("b"));
    w.do(adopt("b"));
    w.lists("b");
    expect(w.handOvers).toEqual(["b"]);
    expect(w.loads).toEqual(["a/t1", "b/t1"]);
    expect(w.state().waiting).toEqual([]);
  });

  it("stops waiting for a shell once its core is replaced, though the new core lists nothing of it", () => {
    for (const answer of [adopt("a"), notFound("a")]) {
      const w = drivenPanel();
      w.do(started("a"), answer);
      expect(nextStep(w.state(), {} as Endpoint, infos("a"), undefined)).toEqual({ type: "neverListed", tabId: "a" });
    }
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

  it("is none under another core", () => {
    const w = drivenPanel();
    w.do(started("a"), notFound("a"));
    expect(shellPagesId(w.state(), {} as Endpoint)).toBeNull();
  });

  // The other side: nothing is lost when the shell really ended. The list names the panel's shell in the same frame as the tabs.
  it("goes to the new shell for good once the list shows that one and not the old, and a press on it loads nothing", () => {
    const w = drivenPanel();
    w.do(started("a"), notFound("a"), started("b"));
    expect(w.pages()).toBe("a");
    w.holds("b");
    expect(w.pages()).toBe("b");
    expect(w.loads).toEqual(["a/t1", "b/t1"]);
    w.do(adopt("b"));
    w.lists("b");
    expect(w.handOvers).toEqual(["b"]);
    expect(w.loads).toEqual(["a/t1", "b/t1"]);
  });

  // The live check of #752: the page was loaded twice more when the list came after the new shell had started.
  it("stays the pressed shell's when the new shell starts before the list shows it, so its page is loaded once", () => {
    const w = drivenPanel();
    w.do(started("a"));
    w.do(notFound("a"));
    w.do(started("b"));
    w.lists("a");
    expect(w.handOvers).toEqual(["a"]);
    expect(w.loads).toEqual(["a/t1"]);
  });
});

describe("the Sidebar Shell's pages in the other orders", () => {
  it("takes a page the person opens while the old shell is waited for along with it, without loading anything again", () => {
    const w = drivenPanel();
    w.do(started("a"), notFound("a"), started("b"));
    w.opensPage("https://later.example/");
    w.lists("a");
    w.holds("b");
    expect(w.loads).toEqual(["a/t1", "a/t2"]);
  });

  it("loads once when the answer comes before the list, as it always did", () => {
    const w = drivenPanel();
    w.do(started("a"), adopt("a"));
    w.lists("a");
    w.do(started("b"));
    w.holds("b");
    expect(w.loads).toEqual(["a/t1"]);
  });

  it("goes to the new shell with a shell that exits by itself", () => {
    const w = drivenPanel();
    w.do(started("a"), { type: "dropped", tabId: "a" });
    expect(w.pages()).toBeNull();
    w.do(started("b"));
    expect(w.loads).toEqual(["a/t1", "b/t1"]);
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
