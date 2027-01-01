import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BREATH_MS, createPulseClock, PAINTS_PER_SECOND, type PulseHost } from "./pulseClock";

beforeEach(() => { vi.useFakeTimers(); vi.setSystemTime(0); });
afterEach(() => { vi.useRealTimers(); });

/** A window the test can hide, reduce or scroll, which hands the clock's timer to Vitest's. */
function fakeWindow() {
  const listeners = new Set<() => void>();
  const changed = () => listeners.forEach((fn) => fn());
  const media: Record<string, boolean> = { "(prefers-reduced-motion: reduce)": false, "(forced-colors: active)": false };
  const document = { visibilityState: "visible", documentElement: { dataset: {} as Record<string, string | undefined> }, addEventListener: (_: string, fn: () => void) => { listeners.add(fn); } };
  let sight: (entries: { target: unknown; isIntersecting: boolean }[]) => void = () => {};
  const watched = new Set<unknown>();
  const host = {
    document,
    matchMedia: (query: string) => ({ get matches() { return media[query]!; }, addEventListener: (_: string, fn: () => void) => { listeners.add(fn); } }),
    setInterval: (fn: () => void, ms: number) => setInterval(fn, ms),
    clearInterval: (id: ReturnType<typeof setInterval>) => clearInterval(id),
    MutationObserver: class { constructor(private fn: () => void) {} observe() { listeners.add(this.fn); } },
    IntersectionObserver: class {
      constructor(fn: typeof sight) { sight = fn; }
      observe(el: unknown) { watched.add(el); }
      unobserve(el: unknown) { watched.delete(el); }
    },
  };
  return {
    host: host as unknown as PulseHost,
    watched,
    see(element: unknown, inSight = true) { sight([{ target: element, isIntersecting: inSight }]); },
    hide(hidden: boolean) { document.visibilityState = hidden ? "hidden" : "visible"; changed(); },
    media(query: string, matches: boolean) { media[query] = matches; changed(); },
    appMotion(value: string | undefined) { document.documentElement.dataset.motion = value; changed(); },
  };
}

function fakeRow() {
  const style = new Map<string, string>();
  let writes = 0;
  return {
    style: {
      getPropertyValue: (name: string) => style.get(name) ?? "",
      setProperty: (name: string, value: string) => { style.set(name, value); writes++; },
      removeProperty: (name: string) => { style.delete(name); },
    },
    at: () => style.get("--pulse-at"),
    writes: () => writes,
  } as unknown as Element & ElementCSSInlineStyle & { at(): string | undefined; writes(): number };
}

describe("the pulse's clock (#801)", () => {
  it("paints each row in sight at the clock's place in the breath, easing in and out, rows in step", () => {
    const window = fakeWindow();
    const attach = createPulseClock(window.host);
    const [one, two] = [fakeRow(), fakeRow()];
    attach(one);
    window.see(one);
    vi.advanceTimersByTime(300);
    attach(two);
    window.see(two);
    // A quarter of the breath is halfway up, half of it the top, three quarters halfway down; within one tick's travel.
    for (const [ms, at] of [[500, 0.5], [1000, 1], [1500, 0.5], [2000, 0]] as const) {
      vi.advanceTimersByTime(ms - Date.now());
      expect(Math.abs(Number(one.at()) - at), String(ms)).toBeLessThan(0.06);
      expect(two.at(), String(ms)).toBe(one.at());
    }
  });

  it(`paints ${PAINTS_PER_SECOND} times a second and no more`, () => {
    expect(PAINTS_PER_SECOND).toBe(30);
    const window = fakeWindow();
    const row = fakeRow();
    createPulseClock(window.host)(row);
    window.see(row);
    const before = row.writes();
    vi.advanceTimersByTime(2000);
    expect(row.writes() - before).toBeGreaterThan(55);
    expect(row.writes() - before).toBeLessThanOrEqual(61);
  });

  it("runs no timer with nothing pulsing, and leaves a row that stops with its steady fill", () => {
    const window = fakeWindow();
    const attach = createPulseClock(window.host);
    expect(vi.getTimerCount()).toBe(0);
    const row = fakeRow();
    const detach = attach(row);
    window.see(row);
    expect(vi.getTimerCount()).toBe(1);
    detach();
    expect(vi.getTimerCount()).toBe(0);
    expect(row.at()).toBeUndefined();
    expect(window.watched.size).toBe(0);
  });

  it("paints no row scrolled out of sight, and runs no timer while none is in sight", () => {
    const window = fakeWindow();
    const attach = createPulseClock(window.host);
    const [shown, away] = [fakeRow(), fakeRow()];
    attach(shown);
    attach(away);
    window.see(shown);
    window.see(away, false);
    const before = away.writes();
    vi.advanceTimersByTime(1000);
    expect(away.writes()).toBe(before);
    window.see(shown, false);
    expect(vi.getTimerCount()).toBe(0);
    window.see(away);
    expect(away.at()).toBe("1.000");
    expect(vi.getTimerCount()).toBe(1);
  });

  it.each<[string, (w: ReturnType<typeof fakeWindow>, on: boolean) => void]>([
    ["the window is hidden", (w, on) => w.hide(on)],
    ["Windows reduces motion", (w, on) => w.media("(prefers-reduced-motion: reduce)", on)],
    ["the app reduces motion", (w, on) => w.appMotion(on ? "reduce" : undefined)],
    ["forced colors are on", (w, on) => w.media("(forced-colors: active)", on)],
  ])("runs no timer and leaves the steady fill while %s", (_, set) => {
    const window = fakeWindow();
    const attach = createPulseClock(window.host);
    const row = fakeRow();
    attach(row);
    window.see(row);
    set(window, true);
    expect(vi.getTimerCount()).toBe(0);
    expect(row.at()).toBeUndefined();
    // A row that starts pulsing meanwhile is left alone too.
    const late = fakeRow();
    attach(late);
    window.see(late);
    expect(late.writes()).toBe(0);
    set(window, false);
    expect(vi.getTimerCount()).toBe(1);
    expect(row.at()).toBeDefined();
  });

  it("breathes for the time the token names", () => {
    const tokens = readFileSync(resolve(process.cwd(), "src/styles/tokens.css"), "utf8");
    expect([...tokens.matchAll(/--dur-needs-you:\s*([\d.]+)s;/g)].map((m) => Number(m[1]) * 1000)).toEqual([BREATH_MS]);
  });
});
