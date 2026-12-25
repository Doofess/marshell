import { createElement } from "react";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { PermissionView } from "../../generated/PermissionView";
import type { SessionInfo } from "../../generated/SessionInfo";
import type { SessionsSnapshot } from "../../generated/SessionsSnapshot";
import { installFakeDom } from "../../test/fakeDom";

// The whole window on React's own renderer, as `main.tsx` mounts it, with the core, the shell and the terminal stood in for.
const socket = vi.hoisted(() => ({ sessions: undefined as ((s: SessionsSnapshot) => void) | undefined, permissions: undefined as ((p: PermissionView[]) => void) | undefined }));
vi.mock("../../lib/api/events", () => ({
  EventSocket: class {
    constructor(_endpoint: unknown, sessions: (s: SessionsSnapshot) => void, permissions: (p: PermissionView[]) => void) {
      socket.sessions = sessions;
      socket.permissions = permissions;
    }
    close() {}
  },
}));
vi.mock("../../lib/api/client", async () => ({
  ...(await vi.importActual<object>("../../lib/api/client")),
  getEndpoint: async () => ({ port: 1, token: "t", platform: "windows" }),
}));
// The cards' own sync renders once more after every frame, which takes up whatever the window's own effects set in it. So a
// window without the cards (they are due to go, #238) is what shows that those effects set nothing on their own.
const approval = vi.hoisted(() => ({ gone: false }));
vi.mock("../approval/LiveCard", async () => {
  const actual = await vi.importActual<typeof import("../approval/LiveCard")>("../approval/LiveCard");
  return {
    ...actual,
    // `gone` holds for as long as a window stands, so the hooks it draws with never change.
    useCards: (...args: Parameters<typeof actual.useCards>) => (approval.gone ? { requests: [], answer: () => {} } : actual.useCards(...args)),
  };
});
vi.mock("../terminal/TerminalView", () => ({ TerminalView: () => null }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: () => new Promise(() => {}), convertFileSrc: (path: string) => path }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {}, emit: async () => {} }));
vi.mock("@tauri-apps/api/path", () => ({ homeDir: () => new Promise(() => {}) }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => new Proxy({}, { get: () => async () => () => {} }) }));

const tab = (patch: Partial<SessionInfo>): SessionInfo => ({
  tab_id: "t1",
  name: "First tab",
  agent: null,
  profile_id: "cmd",
  cwd: "C:\\dev\\app",
  project: "C:\\dev\\app",
  subfolder: "",
  mode: null,
  state: { kind: "running" },
  command: { kind: "unknown" },
  paused: false,
  elevated: false,
  foreground: null,
  live: null,
  activity: null,
  status_note: null,
  muted: false,
  attention: null,
  stuck: null,
  ...patch,
});

const WAITING: SessionInfo["live"] = {
  state: "needs_permission",
  phrase: "Waiting for Permission",
  since_ms: Date.now(),
  recap: null,
  model: null,
  effort: null,
  context_pct: null,
  five_hour_pct: null,
  five_hour_resets_at: null,
  seven_day_pct: null,
  subagents: 0,
};

/**
 * A frame as a shell at its `number`th prompt makes it: the selected tab has a Resume bar up, the second a request held,
 * and the third waits with none held, so its card's age is new in every frame.
 */
const frame = (number: number, name = "First tab"): SessionsSnapshot => ({
  sessions: [
    tab({ name, agent: "claude", state: { kind: "exited", code: 0 }, command: { kind: "prompt", last_exit: 0, number } }),
    tab({ tab_id: "t2", name: "Second tab", agent: "claude", harness: "claude" }),
    tab({ tab_id: "t3", name: "Third tab", agent: "claude", harness: "claude", live: WAITING }),
  ],
  closed: [],
});

/** A frame of one plain shell, as the live check had it (finding 3 of the second one). */
const shellFrame = (number: number, name: string): SessionsSnapshot => ({ sessions: [tab({ name, command: { kind: "prompt", last_exit: 0, number } })], closed: [] });

/** The whole window is imported and mounted here, which a full run's load can make slow. */
const SLOW_MS = 30_000;
const uncaught: unknown[] = [];
const logged: string[] = [];
let shown: { textContent: string };
let unmount: () => void;
const settle = () => new Promise((resolve) => setTimeout(resolve, 30));
/** React renders a frame's update in a microtask, and what its scheduler holds waits for a later turn of the event loop. */
const microtasks = async () => {
  await null;
  await null;
};

let doc: any;

beforeAll(async () => {
  doc = installFakeDom();
  vi.stubGlobal("fetch", () => Promise.reject(new Error("no core")));
  vi.spyOn(console, "error").mockImplementation((...args) => void logged.push(String(args[0])));
  vi.spyOn(console, "warn").mockImplementation(() => {});
});

/** Mounts the window and hands it its first frame. */
async function openWindow(first: SessionsSnapshot): Promise<void> {
  const { createRoot } = await import("react-dom/client");
  const { LiveApp } = await import("./LiveApp");
  const container = doc.createElement("div");
  doc.body.appendChild(container);
  const root = createRoot(container, { onUncaughtError: (e) => uncaught.push(e) });
  socket.sessions = undefined;
  root.render(createElement(LiveApp));
  shown = container;
  unmount = () => root.unmount();
  await vi.waitFor(() => expect(socket.sessions).toBeDefined(), { timeout: SLOW_MS });
  socket.sessions!(first);
  await settle();
}

async function closeWindow(): Promise<void> {
  unmount();
  await settle();
}

// Numbers go on from the frame before: a shell's count of prompts only rises.
let number = 1;

/** Hands the window 500 frames, a `between` apart or all in one tick, and holds it to showing the last with no error. */
async function burst(make: (number: number, name: string) => SessionsSnapshot, between?: () => Promise<void>): Promise<void> {
  expect(uncaught).toEqual([]);
  logged.length = 0;
  const last = `Last ${number + 500}`;
  for (let i = 1; i <= 500; i++) {
    socket.sessions!(make(++number, i === 500 ? last : "First tab"));
    if (between) await between();
  }
  await settle();
  expect(shown.textContent).toContain(last);
  expect(logged.filter((line) => line.includes("Maximum update depth"))).toEqual([]);
  expect(uncaught).toEqual([]);
}

describe("a burst of sessions frames (#558)", () => {
  beforeAll(async () => {
    await openWindow(frame(number));
    socket.permissions!([{ rid: "r1", tab: "t2", agent: "claude", at_ms: Date.now(), detail: { kind: "bash", command: "npm test", cwd: null }, risk: null, always_rule: null, deadline_ms: null }]);
    await settle();
    // The window the burst below runs over: the held request's card, and the selected tab's Resume bar.
    expect(shown.textContent).toContain("npm test");
    expect(shown.textContent).toContain("Exited with code 0.");
  }, SLOW_MS);
  afterAll(closeWindow);

  it("shows a frame that comes alone before the next turn of the event loop", async () => {
    socket.sessions!(frame(++number, "Alone"));
    await microtasks();
    expect(shown.textContent).toContain("Alone");
    await settle();
  });

  it.each([
    ["in one tick", undefined],
    ["a microtask apart", microtasks],
  ])("throws no update-depth error for 500 frames %s, and ends on the last", (_apart, between) => burst(frame, between), SLOW_MS);
});

describe("a burst of sessions frames on a tab with no card (#558)", () => {
  beforeAll(async () => {
    approval.gone = true;
    await openWindow(shellFrame(number, "First tab"));
  }, SLOW_MS);
  afterAll(closeWindow);

  it("throws no update-depth error for 500 frames a microtask apart, and ends on the last", () => burst(shellFrame, microtasks), SLOW_MS);
});
