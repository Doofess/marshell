import { describe, expect, it } from "vitest";
import type { Endpoint } from "../../generated/Endpoint";
import type { SessionInfo } from "../../generated/SessionInfo";
import { handedOff, NO_SHELL, shellPanelReducer, type ShellPanelAction, type ShellPanelState } from "./handOff";

const infos = (...ids: string[]) => ids.map((tab_id) => ({ tab_id }) as SessionInfo);

const endpoint = {} as Endpoint;
const started = (tabId: string): ShellPanelAction => ({ type: "started", shell: { endpoint, tabId, cwd: "C:\\work" } });
/** The core's answer to the press, or its event through `handedOff`: both say the same thing. */
const adopt = (tabId: string): ShellPanelAction => ({ type: "adopted", endpoint, tabId });

/** The window as LiveApp drives the reducer: after each step the list's event and the hand-over effect run. */
function window_() {
  let state: ShellPanelState = NO_SHELL;
  const listed: string[] = [];
  const handOvers: string[] = [];
  const send = (action: ShellPanelAction) => void (state = shellPanelReducer(state, action));
  const settle = () => {
    for (;;) {
      const event = handedOff(state.panel?.tabId, state.adopted?.tabId, infos(...listed));
      if (event !== null) send(adopt(event));
      const due = state.adopted?.tabId;
      if (due === undefined || !listed.includes(due)) return;
      handOvers.push(due);
      send({ type: "handedOver", tabId: due });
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
    panel: () => state.panel?.tabId,
    state: () => state,
  };
}

describe("the shell panel's hand-over", () => {
  it("runs once when the event comes before the answer, and keeps the new shell", () => {
    const w = window_();
    w.do(started("a"));
    w.lists("a");
    w.do(started("b"));
    w.do(adopt("a"));
    expect(w.handOvers).toEqual(["a"]);
    expect(w.panel()).toBe("b");
  });

  it("runs once when the answer comes before the event, and lets go of the shell only when the list holds it", () => {
    const w = window_();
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
    const w = window_();
    w.do(started("a"));
    w.lists("a");
    w.do(adopt("a"));
    w.do(started("b"));
    expect(w.handOvers).toEqual(["a"]);
    expect(w.panel()).toBe("b");
  });

  it("keeps the new shell when it and the late answer are taken in one step, in either order", () => {
    for (const step of [[started("b"), adopt("a")], [adopt("a"), started("b")]]) {
      const w = window_();
      w.do(started("a"));
      w.lists("a");
      w.do(...step);
      expect(w.handOvers).toEqual(["a"]);
      expect(w.panel()).toBe("b");
    }
  });

  it("hands over once when the answer never comes", () => {
    const w = window_();
    w.do(started("a"));
    w.lists("a");
    w.do(started("b"));
    expect(w.handOvers).toEqual(["a"]);
    expect(w.panel()).toBe("b");
  });

  it("ignores a late answer for an earlier shell after the core has handed over the next one", () => {
    const w = window_();
    w.do(started("a"));
    w.lists("a");
    w.do(started("b"));
    w.lists("b");
    w.do(started("c"), adopt("a"));
    expect(w.handOvers).toEqual(["a", "b"]);
    expect(w.panel()).toBe("c");
  });

  it("drops only the shell that is named: one that ended, or one the core answers it doesn't have", () => {
    const w = window_();
    w.do(started("a"));
    w.lists("a");
    w.do(started("b"));
    w.do({ type: "dropped", tabId: "a" });
    expect(w.panel()).toBe("b");
    w.do({ type: "dropped", tabId: "b" });
    expect(w.panel()).toBeUndefined();
    w.do(started("c"), { type: "dropped", tabId: "b" });
    expect(w.panel()).toBe("c");
  });

  it("still hands over a shell that ended before the list showed it as a tab", () => {
    const w = window_();
    w.do(started("a"));
    w.do({ type: "dropped", tabId: "a" });
    w.do(started("b"));
    w.do(adopt("a"));
    w.lists("a");
    expect(w.handOvers).toEqual(["a"]);
    expect(w.panel()).toBe("b");
  });

  it("still hands over after a second press, between the answer and the list, was told there is no shell", () => {
    const w = window_();
    w.do(started("a"));
    w.do(adopt("a"));
    w.do({ type: "dropped", tabId: "a" });
    w.do(started("b"));
    w.lists("a");
    expect(w.handOvers).toEqual(["a"]);
    expect(w.panel()).toBe("b");
  });

  it("hands over a shell the page took up from the core when the list already holds it as a tab", () => {
    const w = window_();
    w.lists("a");
    w.do(started("a"));
    expect(w.handOvers).toEqual(["a"]);
    expect(w.panel()).toBeUndefined();
    w.do(started("b"));
    expect(w.panel()).toBe("b");
  });

  it("forgets an adopt that belongs to a core that has been replaced", () => {
    const w = window_();
    w.do(started("a"));
    w.do(adopt("a"));
    w.do({ type: "forget" });
    expect(w.state().adopted).toBeNull();
    expect(w.state().panel?.tabId).toBe("a");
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
