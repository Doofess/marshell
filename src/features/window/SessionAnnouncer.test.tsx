import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ANNOUNCE_INTERVAL_MS } from "../../components/a11y/announce-policy";
import { mountHook } from "../../test/hooks";
import type { RowModel } from "../sidebar/types";
import type { Notice } from "./announce";
import { SessionAnnouncer } from "./SessionAnnouncer";

vi.mock("react", async () => ({ ...await vi.importActual("react"), ...(await import("../../test/hooks")).hooks }));

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

const NOTE = "This shell doesn't offer Marshell a way to type its line, so Resume restarts the tab with this command.";
const closed: Notice = { id: 1, text: "Closed front." };

/** The window's live region, and the way in the app says a sentence through it (#548). */
function mount(first: { row?: RowModel | null; notice?: Notice | null } = {}) {
  const sayRef: { current: ((text: string) => void) | null } = { current: null };
  let props = { row: null as RowModel | null, notice: null as Notice | null, ...first, sayRef };
  const h = mountHook(() => SessionAnnouncer(props));
  const read = () => (h.flush() as { props: { message: { text: string; seq: number } } }).props.message;
  return {
    say: (text: string) => sayRef.current?.(text),
    sayRef,
    show(next: { row?: RowModel | null; notice?: Notice | null }) {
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

  // The actions decide what is new: another tab's bar can bring the same words.
  it("is said again though it is what was just said", () => {
    const w = mount();
    w.say(NOTE);
    const first = w.count();
    vi.advanceTimersByTime(ANNOUNCE_INTERVAL_MS);
    w.say(NOTE);
    expect(w.count()).toBe(first + 1);
  });

  it("has no way in once the window has gone", () => {
    const w = mount();
    w.unmount();
    expect(w.sayRef.current).toBeNull();
  });
});
