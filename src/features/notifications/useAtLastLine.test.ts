import { afterEach, expect, it, vi } from "vitest";
import { mountHook } from "../../test/hooks";
import { registerTerminal, type TerminalHandle } from "../terminal/terminals";
import { useAtLastLine } from "./useAtLastLine";

vi.mock("react", async () => ({ ...await vi.importActual("react"), ...(await import("../../test/hooks")).hooks }));

const terminal = (state: { atLastLine: boolean }): TerminalHandle => ({
  buffer: () => ({ lines: [] }) as never,
  atLastLine: () => state.atLastLine,
  scrollToLastLine: () => {},
});
const undo: Array<() => void> = [];
afterEach(() => {
  while (undo.length) undo.pop()!();
});

it("reads null for a tab with no terminal, and for no tab", () => {
  expect(mountHook(() => useAtLastLine("nowhere")).current).toBeNull();
  expect(mountHook(() => useAtLastLine(null)).current).toBeNull();
});

it("follows the tab's terminal as it registers, scrolls and goes away", () => {
  const state = { atLastLine: true };
  const h = mountHook(() => useAtLastLine("t1"));
  expect(h.current).toBeNull();

  const reg = registerTerminal("t1", terminal(state));
  expect(h.flush()).toBe(true);

  state.atLastLine = false;
  reg.changed();
  expect(h.flush()).toBe(false);

  state.atLastLine = true;
  reg.changed();
  expect(h.flush()).toBe(true);

  reg.unregister();
  expect(h.flush()).toBeNull();
  h.unmount();
});

it("takes the new tab's state when the tab changes", () => {
  const a = { atLastLine: true };
  const b = { atLastLine: false };
  undo.push(registerTerminal("a", terminal(a)).unregister, registerTerminal("b", terminal(b)).unregister);
  let tab = "a";
  const h = mountHook(() => useAtLastLine(tab));
  expect(h.current).toBe(true);
  tab = "b";
  expect(h.rerender()).toBe(false);
  h.unmount();
});

it("stops listening on unmount", () => {
  const state = { atLastLine: true };
  const reg = registerTerminal("t2", terminal(state));
  undo.push(reg.unregister);
  const h = mountHook(() => useAtLastLine("t2"));
  h.unmount();
  state.atLastLine = false;
  reg.changed();
  expect(h.flush()).toBe(true);
});
