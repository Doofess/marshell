import { describe, expect, it } from "vitest";
import { registerTerminal, scrollToLastLine, subscribeLastLine, terminalAtLastLine, terminalBuffer } from "./terminals";

/** A terminal's handle as TerminalView registers it, with its state set by the test. */
function handle(atLast = true) {
  const h = { at: atLast, scrolls: 0, buffer: () => ({ length: 0, getLine: () => undefined }) };
  return {
    h,
    handle: { buffer: h.buffer, atLastLine: () => h.at, scrollToLastLine: () => void h.scrolls++ },
  };
}

describe("the terminals' last line, by tab", () => {
  it("reads null for a tab with no terminal, and the terminal's state once it registers", () => {
    expect(terminalAtLastLine("none")).toBeNull();
    const a = handle(false);
    const reg = registerTerminal("t1", a.handle);
    expect(terminalAtLastLine("t1")).toBe(false);
    a.h.at = true;
    expect(terminalAtLastLine("t1")).toBe(true);
    reg.unregister();
    expect(terminalAtLastLine("t1")).toBeNull();
  });

  it("tells subscribers which tab changed: on register, on each change, and on unregister", () => {
    const heard: string[] = [];
    const stop = subscribeLastLine((tab) => heard.push(tab));
    const a = handle();
    const reg = registerTerminal("t2", a.handle);
    a.h.at = false;
    reg.changed();
    reg.unregister();
    stop();
    registerTerminal("t2", handle().handle).unregister();
    expect(heard).toEqual(["t2", "t2", "t2"]);
  });

  it("scrolls the tab's terminal to its last line, and says false for a tab with no terminal", () => {
    const a = handle(false);
    const reg = registerTerminal("t3", a.handle);
    expect(scrollToLastLine("t3")).toBe(true);
    expect(a.h.scrolls).toBe(1);
    reg.unregister();
    expect(scrollToLastLine("t3")).toBe(false);
  });

  it("keeps a newer terminal for the tab when the older one goes, and ignores the older one's notices", () => {
    const heard: string[] = [];
    const older = handle(false);
    const newer = handle(true);
    const first = registerTerminal("t4", older.handle);
    const second = registerTerminal("t4", newer.handle);
    const stop = subscribeLastLine((tab) => heard.push(tab));
    first.changed();
    first.unregister();
    stop();
    expect(heard).toEqual([]);
    expect(terminalAtLastLine("t4")).toBe(true);
    expect(terminalBuffer("t4")).not.toBeNull();
    second.unregister();
    expect(terminalBuffer("t4")).toBeNull();
  });
});
