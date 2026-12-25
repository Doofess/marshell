import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ANNOUNCE_INTERVAL_MS } from "../../components/a11y/announce-policy";
import { mountHook } from "../../test/hooks";
import type { RowModel } from "../sidebar/types";
import { laneAnnouncement, statusSentence, switchAnnouncement, type Notice, type SayInTurn } from "./announce";
import { SCENARIO_ROWS } from "./scenario";
import { SessionAnnouncer } from "./SessionAnnouncer";

vi.mock("react", async () => ({ ...await vi.importActual("react"), ...(await import("../../test/hooks")).hooks }));

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

const NOTE = "This shell doesn't offer Marshell a way to type its line, so Resume restarts the tab with this command.";
const closed: Notice = { id: 1, text: "Closed front." };

/** The window's live region, and the way in the app says a sentence through it (#548). */
function mount(first: { row?: RowModel | null; notice?: Notice | null; needsYou?: number } = {}) {
  const sayRef: { current: SayInTurn | null } = { current: null };
  let props = { row: null as RowModel | null, notice: null as Notice | null, needsYou: 0, statusRequest: 0, ...first, sayRef };
  const h = mountHook(() => SessionAnnouncer(props));
  const read = () => (h.flush() as { props: { message: { text: string; seq: number } } }).props.message;
  return {
    say: (text: string, key = "a", turn = () => true) => sayRef.current?.(key, text, turn),
    sayAtOnce: (text: string, key = "a") => sayRef.current?.(key, text, () => true, true),
    sayRef,
    show(next: { row?: RowModel | null; notice?: Notice | null; needsYou?: number; statusRequest?: number }) {
      props = { ...props, ...next };
      h.rerender();
    },
    heard: () => read().text,
    count: () => read().seq,
    unmount: () => h.unmount(),
  };
}

describe("a sentence said past the toast and the notice (#548)", () => {
  it("reaches the window's announcer", () => {
    const w = mount();
    w.say(NOTE);
    expect(w.heard()).toBe(NOTE);
  });

  it("is said after the toast that is up, which doesn't hide it, when the interval ends", () => {
    const w = mount();
    w.show({ notice: closed });
    expect(w.heard()).toBe(closed.text);
    w.say(NOTE);
    vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS - 1);
    expect(w.heard()).toBe(closed.text);
    vi.advanceTimersByTime(1);
    expect(w.heard()).toBe(NOTE);
  });

  it("doesn't hide a toast that comes right after it", () => {
    const w = mount();
    w.say(NOTE);
    w.show({ notice: closed });
    expect(w.heard()).toBe(NOTE);
    vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS);
    expect(w.heard()).toBe(closed.text);
  });

  it("isn't said twice running", () => {
    const w = mount();
    w.say(NOTE);
    const first = w.count();
    vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS);
    w.say(NOTE);
    vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS);
    expect(w.count()).toBe(first);
  });

  // The announcer holds one message and the latest wins: a note held there would be lost to the next one.
  it("waits behind what is held, and behind what comes while it waits", () => {
    const w = mount({ notice: { id: 1, text: "Merged." } });
    w.show({ notice: { id: 2, text: "Pushed." } });
    w.say(NOTE);
    vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS - 1);
    w.show({ notice: closed });
    vi.advanceTimersByTime(1);
    expect(w.heard()).toBe(closed.text);
    vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS - 1);
    expect(w.heard()).toBe(closed.text);
    vi.advanceTimersByTime(1);
    expect(w.heard()).toBe(NOTE);
  });

  it("says the newest of each key that waits, once, and drops the ones whose turn says no", () => {
    const w = mount({ notice: closed });
    w.show({ notice: { id: 2, text: "Merged." } });
    const turns: string[] = [];
    const turn = (name: string, due = true) => () => {
      turns.push(name);
      return due;
    };
    w.say("The first of a.", "a", turn("a1"));
    w.say("Of b.", "b", turn("b"));
    w.say("The second of a.", "a", turn("a2"));
    w.say("Of c, gone.", "c", turn("c", false));
    const heard = [w.heard()];
    for (let i = 0; i < 4; i++) {
      vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS);
      heard.push(w.heard());
    }
    expect([...new Set(heard)]).toEqual([closed.text, "Merged.", "The second of a.", "Of b."]);
    expect(turns).toEqual(["a2", "b", "c"]);
  });

  // The announcer drops a held message that repeats the last one, and says nothing to anyone when it does.
  it("is said after a held message the announcer drops as a repeat", () => {
    const w = mount();
    w.show({ needsYou: 1 });
    w.show({ needsYou: 0 });
    w.show({ needsYou: 1 });
    w.say(NOTE);
    vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS);
    expect(w.heard()).toBe(NOTE);
  });

  describe("at once, for a press that asked for it", () => {
    it("starts inside the interval, ahead of what waits", () => {
      const w = mount({ notice: closed });
      w.say("Of b.", "b");
      w.sayAtOnce(NOTE);
      expect(w.heard()).toBe(NOTE);
      vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS);
      expect(w.heard()).toBe("Of b.");
    });

    it("drops the copy that waits under its key, so it isn't said twice", () => {
      const w = mount({ notice: closed });
      w.say(NOTE);
      w.sayAtOnce(NOTE);
      const first = w.count();
      vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS * 3);
      expect(w.heard()).toBe(NOTE);
      expect(w.count()).toBe(first);
    });

    it("is said though the words were just said", () => {
      const w = mount();
      w.say(NOTE);
      const first = w.count();
      vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS);
      w.sayAtOnce(NOTE);
      expect(w.count()).toBe(first + 1);
    });

    // The announcer drops what it holds when an assertive message starts.
    it("doesn't lose the sentence that was held for someone else", () => {
      const w = mount({ notice: { id: 2, text: "Merged." } });
      w.show({ notice: closed });
      w.sayAtOnce(NOTE);
      expect(w.heard()).toBe(NOTE);
      vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS - 1);
      expect(w.heard()).toBe(NOTE);
      vi.advanceTimersByTime(1);
      expect(w.heard()).toBe(closed.text);
    });

    // Each of the announcer's own lines can be the one it holds, and each must come back (#555).
    it.each<[string, () => { show: (w: ReturnType<typeof mount>) => void; line: string; first?: Parameters<typeof mount>[0] }]>([
      ["a switch line", () => ({ first: { row: from }, show: (w) => w.show({ row: to }), line: switchAnnouncement(to) })],
      ["a lane line", () => ({ show: (w) => w.show({ needsYou: 2 }), line: laneAnnouncement(0, 2) })],
      ["a status line", () => ({ first: { row: from }, show: (w) => w.show({ statusRequest: 1 }), line: statusSentence(from) })],
    ])("doesn't lose %s it was holding", (_name, make) => {
      const { first, show, line } = make();
      const w = mount(first);
      vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS);
      w.show({ notice: closed });
      show(w);
      expect(w.heard()).toBe(closed.text);
      w.sayAtOnce(NOTE);
      expect(w.heard()).toBe(NOTE);
      vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS);
      expect(w.heard()).toBe(line);
    });

    it("doesn't bring back a held sentence that has been said since", () => {
      const w = mount({ notice: { id: 2, text: "Merged." } });
      w.show({ notice: closed });
      vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS);
      w.sayAtOnce(NOTE);
      vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS);
      expect(w.heard()).toBe(NOTE);
    });
  });

  const [from, to] = [SCENARIO_ROWS[0]!, SCENARIO_ROWS[1]!];

  it("leaves a switch to a navigation receipt that covers it, as before", () => {
    const w = mount({ row: from });
    vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS);
    w.show({ row: to, notice: { id: -1, text: "Selected billing.", navigation: true } });
    expect(w.heard()).toBe("Selected billing.");
    vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS);
    expect(w.heard()).toBe("Selected billing.");
    expect(w.count()).toBe(1);
  });

  it("says a switch's own line beside a plain receipt, as before", () => {
    const w = mount({ row: from });
    vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS);
    w.show({ row: to, notice: closed });
    expect(w.heard()).toBe(switchAnnouncement(to));
    vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS);
    expect(w.heard()).toBe(closed.text);
  });

  it("has no way in once the window has gone", () => {
    const w = mount();
    w.unmount();
    expect(w.sayRef.current).toBeNull();
  });
});
