import { describe, expect, it } from "vitest";
import { atLastLine, trackLastLine, type LastLineTerminal } from "./lastLine";

/** A stand-in for xterm: a buffer that tests move by hand, and the four events the tracker listens to. */
function fakeTerminal() {
  const listeners = { scroll: new Set<() => void>(), buffer: new Set<() => void>(), resize: new Set<() => void>(), parsed: new Set<() => void>() };
  const on = (set: Set<() => void>) => (fn: () => void) => {
    set.add(fn);
    return { dispose: () => set.delete(fn) };
  };
  const active = { type: "normal" as "normal" | "alternate", viewportY: 100, baseY: 100 };
  const term: LastLineTerminal = {
    buffer: { get active() { return active; }, onBufferChange: on(listeners.buffer) },
    onScroll: on(listeners.scroll),
    onResize: on(listeners.resize),
    onWriteParsed: on(listeners.parsed),
  };
  const fire = (kind: keyof typeof listeners) => listeners[kind].forEach((fn) => fn());
  const count = () => Object.values(listeners).reduce((n, s) => n + s.size, 0);
  return { term, active, fire, count };
}

describe("atLastLine", () => {
  it("is false for a normal buffer scrolled up into its history", () => {
    expect(atLastLine({ type: "normal", viewportY: 40, baseY: 120 })).toBe(false);
  });
  it("is true for a normal buffer at its bottom, and for one with no history yet", () => {
    expect(atLastLine({ type: "normal", viewportY: 120, baseY: 120 })).toBe(true);
    expect(atLastLine({ type: "normal", viewportY: 0, baseY: 0 })).toBe(true);
  });
  it("is true on the alternate screen, whatever the viewport says", () => {
    expect(atLastLine({ type: "alternate", viewportY: 0, baseY: 0 })).toBe(true);
    expect(atLastLine({ type: "alternate", viewportY: 3, baseY: 9 })).toBe(true);
  });
});

describe("trackLastLine", () => {
  it("reports scrolling up and back down, once per change", () => {
    const t = fakeTerminal();
    const heard: boolean[] = [];
    const tracker = trackLastLine(t.term, (at) => heard.push(at));
    expect(tracker.current()).toBe(true);
    t.active.viewportY = 60;
    t.fire("scroll");
    t.fire("scroll");
    t.active.viewportY = 100;
    t.fire("scroll");
    expect(heard).toEqual([false, true]);
    expect(tracker.current()).toBe(true);
  });
  it("says nothing while output arrives at the bottom, or while it arrives under a terminal scrolled up", () => {
    const t = fakeTerminal();
    const heard: boolean[] = [];
    trackLastLine(t.term, (at) => heard.push(at));
    t.active.viewportY = t.active.baseY = 140;
    t.fire("parsed");
    t.active.viewportY = 90;
    t.fire("scroll");
    t.active.baseY = 200;
    t.fire("parsed");
    expect(heard).toEqual([false]);
  });
  it("reports the switch to the alternate screen and back, and a reset or a resize that lands at the bottom", () => {
    const t = fakeTerminal();
    const heard: boolean[] = [];
    trackLastLine(t.term, (at) => heard.push(at));
    t.active.viewportY = 10;
    t.fire("scroll");
    t.active.type = "alternate";
    t.fire("buffer");
    t.active.type = "normal";
    t.fire("buffer");
    t.active.viewportY = t.active.baseY = 0;
    t.fire("parsed");
    t.active.viewportY = 5;
    t.active.baseY = 9;
    t.fire("scroll");
    t.active.viewportY = 9;
    t.fire("resize");
    expect(heard).toEqual([false, true, false, true, false, true]);
  });
  it("stops listening when disposed", () => {
    const t = fakeTerminal();
    const heard: boolean[] = [];
    const tracker = trackLastLine(t.term, (at) => heard.push(at));
    tracker.dispose();
    expect(t.count()).toBe(0);
    t.active.viewportY = 0;
    t.fire("scroll");
    expect(heard).toEqual([]);
  });
});
