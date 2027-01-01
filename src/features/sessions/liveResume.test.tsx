import { createElement, type ComponentProps } from "react";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { SessionInfo } from "../../generated/SessionInfo";
import type { SessionsSnapshot } from "../../generated/SessionsSnapshot";
import { installFakeDom } from "../../test/fakeDom";
import type { MainWindow } from "../window/MainWindow";
import type { useNavigation } from "./useNavigation";

// The whole window, mounted as `frameBurst.test.tsx` mounts it, with the three places Resume is offered in read from what
// the window hands them: the bar it draws itself, the row menu's items and the palette's hidden commands (#606).
const socket = vi.hoisted(() => ({ sessions: undefined as ((s: SessionsSnapshot) => void) | undefined }));
const seen = vi.hoisted(() => ({
  window: undefined as ComponentProps<typeof MainWindow> | undefined,
  hidden: undefined as readonly string[] | undefined,
  terminals: new Map<string, { autoFocus?: boolean; focusBlocked?: boolean; focusToken?: number }>(),
  mounts: [] as string[],
  /** Each terminal made, and the number of the process it was made for. */
  madeFor: [] as [string, number | undefined][],
  /** Each tab's terminal's way to say that it reached a later process. */
  reached: new Map<string, ((generation: number) => void) | undefined>(),
  /** What runs an effect of the Ctrl+Shift cursor, whose keys and layout a node test has no way to make. */
  nav: undefined as Parameters<typeof useNavigation>[0]["apply"] | undefined,
}));
vi.mock("./useNavigation", async () => {
  const actual = await vi.importActual<typeof import("./useNavigation")>("./useNavigation");
  return {
    ...actual,
    useNavigation: (options: Parameters<typeof actual.useNavigation>[0]) => {
      seen.nav = options.apply;
      return actual.useNavigation(options);
    },
  };
});
vi.mock("../../lib/api/events", () => ({
  EventSocket: class {
    constructor(_endpoint: unknown, sessions: (s: SessionsSnapshot) => void) {
      socket.sessions = sessions;
    }
    close() {}
  },
}));
vi.mock("../../lib/api/client", async () => ({
  ...(await vi.importActual<object>("../../lib/api/client")),
  getEndpoint: async () => ({ port: 1, token: "t", platform: "windows" }),
}));
vi.mock("../window/MainWindow", async () => {
  const actual = await vi.importActual<typeof import("../window/MainWindow")>("../window/MainWindow");
  const react = await vi.importActual<typeof import("react")>("react");
  return {
    ...actual,
    MainWindow: (props: ComponentProps<typeof actual.MainWindow>) => {
      seen.window = props;
      return react.createElement(actual.MainWindow, props);
    },
  };
});
vi.mock("./LivePalette", async () => ({
  ...(await vi.importActual<object>("./LivePalette")),
  LivePalette: ({ hidden }: { hidden?: readonly string[] }) => {
    seen.hidden = hidden;
    return null;
  },
}));
vi.mock("../terminal/TerminalView", async () => {
  const react = await vi.importActual<typeof import("react")>("react");
  return {
    TerminalView: (props: { tabId: string; generation?: number; autoFocus?: boolean; focusBlocked?: boolean; focusToken?: number; onOtherProcess?: (generation: number) => void }) => {
      seen.reached.set(props.tabId, props.onOtherProcess);
      seen.terminals.set(props.tabId, { autoFocus: props.autoFocus, focusBlocked: props.focusBlocked, focusToken: props.focusToken });
      react.useEffect(() => void (seen.mounts.push(props.tabId), seen.madeFor.push([props.tabId, props.generation])), []);
      return null;
    },
  };
});
// The core, for the one test that presses Resume: `plan` makes its routes answer, and each start waits in `started`.
const answer = vi.hoisted(() => ({ plan: false, started: [] as (() => void)[], panels: 0 }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (command: string) =>
    command === "elevated_resume" ? new Promise<void>((resolve) => answer.started.push(() => resolve())) : new Promise(() => {}),
  convertFileSrc: (path: string) => path,
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {}, emit: async () => {} }));
vi.mock("@tauri-apps/api/path", () => ({ homeDir: () => new Promise(() => {}) }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => new Proxy({}, { get: () => async () => () => {} }) }));

const tab = (tab_id: string, patch: Partial<SessionInfo> = {}): SessionInfo => ({
  tab_id,
  name: `Tab ${tab_id}`,
  agent: "claude",
  harness: "claude",
  profile_id: "pwsh",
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

/** The harness has returned to its shell: the core clears `harness` while the shell stays. */
const back = (tab_id: string, patch: Partial<SessionInfo> = {}) => tab(tab_id, { harness: undefined, command: { kind: "prompt", last_exit: 0, number: 2 }, ...patch });
const ended = (tab_id: string, patch: Partial<SessionInfo> = {}) => back(tab_id, { state: { kind: "exited", code: 0 }, ...patch });

const SLOW_MS = 30_000;
const fetched: string[] = [];
const settle = () => new Promise((resolve) => setTimeout(resolve, 30));
let doc: any;

beforeAll(async () => {
  doc = installFakeDom();
  vi.stubGlobal("fetch", (url: unknown) => {
    const path = String(url);
    fetched.push(path);
    if (answer.plan && path.endsWith("/resume-plan"))
      return Promise.resolve(Response.json({ start: { kind: "shell", profile: "PowerShell 7" }, directory: "C:\\dev\\app" }));
    if (answer.plan && path.endsWith("/resume"))
      return new Promise((resolve) => answer.started.push(() => resolve(Response.json({ tab_id: "a", generation: 12 }))));
    if (answer.plan && path.endsWith("/shell-panel")) return Promise.resolve(Response.json({ tab_id: `panel${++answer.panels}`, cwd: "C:\\dev\\app", generation: 4 + answer.panels }));
    return Promise.reject(new Error("no core"));
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
});

async function frame(...sessions: SessionInfo[]): Promise<void> {
  socket.sessions!({ sessions, closed: [] });
  await settle();
}

/** Mounts the window over `first`, runs `body` and takes the window down. With `plan`, the core answers for Resume. */
async function withWindow(first: SessionInfo[], body: (shown: { textContent: string }) => Promise<void>, { plan = false } = {}): Promise<void> {
  const { createRoot } = await import("react-dom/client");
  const { LiveApp } = await import("./LiveApp");
  const container = doc.createElement("div");
  doc.body.appendChild(container);
  const root = createRoot(container);
  Object.assign(seen, { window: undefined, hidden: undefined, mounts: [], madeFor: [] });
  seen.terminals.clear();
  fetched.length = 0;
  Object.assign(answer, { plan, started: [], panels: 0 });
  socket.sessions = undefined;
  root.render(createElement(LiveApp));
  try {
    await vi.waitFor(() => expect(socket.sessions).toBeDefined(), { timeout: SLOW_MS });
    await frame(...first);
    await body(container);
  } finally {
    root.unmount();
    await settle();
  }
}

const select = async (id: string) => {
  seen.window!.onSelect!(id);
  await settle();
};
const menuResume = (id: string) => seen.window!.menuItems!(id).some((item) => "id" in item && item.id === "resume");
/** Opens the palette over the selected tab and says whether it lists "Resume this session". */
const paletteResume = async () => {
  seen.window!.onPalette!();
  await settle();
  return !seen.hidden!.includes("resume");
};
const askedForAPlan = () => fetched.filter((url) => url.includes("resume-plan"));

describe("the process each terminal is made for (#754)", () => {
  const madeFor = (id: string) => seen.madeFor.filter(([tabId]) => tabId === id).map(([, generation]) => generation);

  it(
    "is its row's for a tab, and after a Resume the one the answer names, where the row is still behind it",
    () =>
      withWindow([ended("a", { generation: 11 }), tab("b", { generation: 3 })], async () => {
        await select("b");
        expect(madeFor("b")).toEqual([3]);
        await select("a");
        expect(madeFor("a")).toEqual([11]);
        seen.window!.onMenuRun!("a", "resume", { x: 0, y: 0 });
        await vi.waitFor(() => expect(answer.started).toHaveLength(1));
        answer.started[0]!();
        await settle();
        await vi.waitFor(() => expect(madeFor("a")).toEqual([11, 12]));
      }, { plan: true }),
    SLOW_MS,
  );

  it(
    "is the later one a terminal says it reached: it is made anew once, with the row still behind and with the row caught up",
    () =>
      withWindow([tab("b", { generation: 3 })], async () => {
        await select("b");
        seen.reached.get("b")!(9);
        await settle();
        expect(madeFor("b")).toEqual([3, 9]);
        await frame(tab("b", { generation: 9 }));
        expect(madeFor("b")).toEqual([3, 9]);
      }),
    SLOW_MS,
  );

  it(
    "is the panel's own shell for the Sidebar Shell, and the same one for the tab it is opened as",
    () =>
      withWindow([tab("b")], async () => {
        await vi.waitFor(() => expect(madeFor("panel1")).toEqual([5]));
        await frame(tab("b"), tab("panel1", { agent: null, harness: undefined, generation: 5 }));
        expect(madeFor("panel1")).toEqual([5, 5]);
        // The panel's next shell.
        await vi.waitFor(() => expect(madeFor("panel2")).toEqual([6]));
        expect(madeFor("panel1")).toEqual([5, 5]);
      }, { plan: true }),
    SLOW_MS,
  );
});

describe.each([
  ["a harness's tab", {}],
  ["an own agent's tab", { agent: "my-cli", harness: "my-cli" }],
  ["a recognised harness's tab", { agent: "grok", harness: "grok" }],
  ["an administrator tab", { elevated: true }],
] as const)("%s whose harness exited while its shell runs offers no Resume (#606)", (_name, patch) => {
  const running = (id: string) => tab(id, patch);
  const exited = (id: string) => back(id, { ...patch, harness: undefined });
  const stopped = (id: string) => ended(id, { ...patch, harness: undefined });

  it(
    "in the front: nothing under the terminal, nothing said, and the keyboard stays where it was",
    () =>
      withWindow([running("a"), tab("b")], async (shown) => {
        const keys = seen.terminals.get("a");
        const mounts = [...seen.mounts];
        await frame(exited("a"), tab("b"));
        expect(shown.textContent).not.toMatch(/Resume|Reopen|has exited/);
        expect(askedForAPlan()).toEqual([]);
        expect(seen.terminals.get("a")).toEqual(keys);
        expect(seen.mounts).toEqual(mounts);
        expect(keys).toMatchObject({ autoFocus: true, focusBlocked: false });
      }),
    SLOW_MS,
  );

  it(
    "in the background: no bar, and nothing on coming to it",
    () =>
      withWindow([running("a"), tab("b")], async (shown) => {
        await select("b");
        await frame(exited("a"), tab("b"));
        expect(shown.textContent).not.toMatch(/Resume|Reopen|has exited/);
        await select("a");
        expect(shown.textContent).not.toMatch(/Resume|Reopen|has exited/);
        expect(askedForAPlan()).toEqual([]);
      }),
    SLOW_MS,
  );

  it(
    "has no row menu entry, in the front or in the background",
    () =>
      withWindow([exited("a"), tab("b")], async () => {
        expect(menuResume("a")).toBe(false);
        await select("b");
        expect(menuResume("a")).toBe(false);
      }),
    SLOW_MS,
  );

  it(
    "has no palette entry",
    () =>
      withWindow([running("a"), tab("b")], async () => {
        await select("b");
        await frame(exited("a"), tab("b"));
        await select("a");
        expect(await paletteResume()).toBe(false);
      }),
    SLOW_MS,
  );

  // A tab on hold: the bar keeps the row it had when Resume was pressed until the tab is seen to have moved on.
  it(
    "keeps the bar while its Resume is out, and drops it where the new shell's harness has already gone by the answer",
    () =>
      withWindow([stopped("a"), tab("b")], async (shown) => {
        seen.window!.onMenuRun!("a", "resume", { x: 0, y: 0 });
        await settle();
        expect(answer.started).toHaveLength(1);
        await frame(exited("a"), tab("b"));
        expect(shown.textContent).toContain("Resume starts");
        answer.started[0]!();
        await settle();
        // The bar's plan line, not every "Resume": the toast still says "Resumed".
        expect(shown.textContent).not.toMatch(/Resume starts|has exited/);
        expect(menuResume("a")).toBe(false);
        expect(await paletteResume()).toBe(false);
      }, { plan: true }),
    SLOW_MS,
  );

  it(
    "has the bar, the menu entry and the palette entry once its shell ends",
    () =>
      withWindow([exited("a"), tab("b")], async (shown) => {
        await frame(stopped("a"), tab("b"));
        expect(shown.textContent).toContain("elevated" in patch ? "Reopen as administrator" : "Resume");
        expect(askedForAPlan().length).toBeGreaterThan(0);
        expect(menuResume("a")).toBe(true);
        expect(await paletteResume()).toBe(true);
      }),
    SLOW_MS,
  );
});

// The owner's "until you click it" (#801): the row of the tab already selected, under a side pane that covers its terminal.
describe("a step to the tab that is already selected", () => {
  const done = tab("a", {
    turns: { finished: 1, seen: 0, oldest_unread_ms: 1 },
    live: { state: "done", phrase: "", since_ms: 1, recap: null, model: null, effort: null, context_pct: null, five_hour_pct: null, five_hour_resets_at: null, seven_day_pct: null, subagents: 0 },
  });
  const heeded = () => seen.window!.rows!.find((r) => r.id === "a")!.heeded === true;

  it.each<[string, () => void]>([
    ["a click on its row", () => seen.window!.onSelect!("a")],
    // The tab is on screen, so the release picks nothing.
    ["Ctrl+Shift released on its row", () => seen.nav!({ type: "select-pane", index: 0, from: "row" })],
  ])(
    "ends its Done's pulse: %s",
    (_, step) => {
      // In front from the window's first render, so that only the pane keeps the Done from counting on its own.
      doc.visibilityState = "visible";
      return withWindow([tab("a"), tab("b")], async () => {
        await select("a");
        seen.window!.onPaneMode!("cover");
        await settle();
        await frame(done, tab("b"));
        expect(heeded()).toBe(false);
        step();
        await settle();
        expect(heeded()).toBe(true);
      });
    },
    SLOW_MS,
  );
});
