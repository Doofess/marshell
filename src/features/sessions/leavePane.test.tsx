import { createElement, type ComponentProps } from "react";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { SessionInfo } from "../../generated/SessionInfo";
import type { SessionsSnapshot } from "../../generated/SessionsSnapshot";
import { FakeNode, installFakeDom } from "../../test/fakeDom";
import type { SidePane } from "../pane/SidePane";
import type { MainWindow } from "../window/MainWindow";

// The whole window, mounted as `liveResume.test.tsx` mounts it, to see where the keyboard ends up when the side pane is left
// while it was last read in the Sidebar Shell (#843). A browser page is a webview of its own, so while it has the keys
// `document.activeElement` goes on naming the shell's input (S12 finding 8): that is all the Esc from a page sees.
const socket = vi.hoisted(() => ({ sessions: undefined as ((s: SessionsSnapshot) => void) | undefined }));
const seen = vi.hoisted(() => ({
  window: undefined as ComponentProps<typeof MainWindow> | undefined,
  panels: new Map<string, ComponentProps<typeof SidePane>>(),
  terminals: new Map<string, number | undefined>(),
  /** What Esc in a browser page runs. */
  leave: undefined as (() => void) | undefined,
}));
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
vi.mock("../pane/SidePane", async () => ({
  ...(await vi.importActual<object>("../pane/SidePane")),
  SidePane: (props: ComponentProps<typeof SidePane>) => {
    seen.panels.set(props.panel, props);
    return null;
  },
}));
vi.mock("../browser/useBrowserKeys", () => ({
  useBrowserKeys: ({ focusTerminal }: { focusTerminal(): void }) => {
    seen.leave = focusTerminal;
  },
}));
vi.mock("../terminal/TerminalView", () => ({
  TerminalView: (props: { tabId: string; focusToken?: number }) => {
    seen.terminals.set(props.tabId, props.focusToken);
    return null;
  },
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: () => new Promise(() => {}), convertFileSrc: (path: string) => path }));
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
/** "Ended last time": a stopped tab with no terminal, so its Resume button is what takes the keyboard. */
const ended = (tab_id: string, patch: Partial<SessionInfo> = {}) => tab(tab_id, { harness: undefined, state: { kind: "ended" }, ...patch });

const SLOW_MS = 30_000;
const settle = () => new Promise((resolve) => setTimeout(resolve, 60));
let doc: any;
/** A window so narrow that the side pane covers the terminal. An expanded panel covers it in any window. */
const layout = { narrow: false };
const paneShown = () => seen.window!.paneShown === true;
const expanded = () => paneShown() && seen.window!.paneExpanded === true;

beforeAll(async () => {
  doc = installFakeDom();
  doc.querySelector = (selector: string) => {
    // The window's own marks, from what it was last given.
    if (selector === '[data-pane="cover"]') return expanded() || (paneShown() && layout.narrow) ? {} : null;
    if (selector === "[data-expanded]") return expanded() ? {} : null;
    // The Files panel's editor, which is where the panel takes the keyboard.
    if (selector.startsWith('[data-nav-side="files"]') && selector.includes(".cm-content")) return editor;
    return null;
  };
  vi.spyOn(FakeNode.prototype, "focus").mockImplementation(function (this: FakeNode) {
    // A tab's bar under an expanded panel is hidden, and a hidden element takes no focus.
    if (this.getAttribute("data-resume") !== null && expanded()) return;
    doc.activeElement = this;
  });
  vi.spyOn(FakeNode.prototype, "blur").mockImplementation(function (this: FakeNode) {
    if (doc.activeElement === this) doc.activeElement = doc.body;
  });
  vi.stubGlobal("fetch", (url: unknown) =>
    String(url).endsWith("/resume-plan")
      ? Promise.resolve(Response.json({ start: { kind: "shell", profile: "PowerShell 7" }, directory: "C:\\dev\\app" }))
      : Promise.reject(new Error("no core")),
  );
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
});
afterAll(() => vi.restoreAllMocks());

let editor: FakeNode;
/** The Sidebar Shell's terminal input, as `shellTerminalFocused` knows it. */
function shellInput(): FakeNode {
  // A "div", so that React doesn't try to keep a text selection on it across a commit.
  const input: FakeNode = doc.createElement("div");
  Object.assign(input, {
    classList: { contains: (name: string) => name === "xterm-helper-textarea" },
    closest: (selector: string) => (selector === ".shell-panel" ? {} : null),
  });
  return input;
}

async function frame(...sessions: SessionInfo[]): Promise<void> {
  socket.sessions!({ sessions, closed: [] });
  await settle();
}

async function withWindow(first: SessionInfo[], body: () => Promise<void>): Promise<void> {
  const { createRoot } = await import("react-dom/client");
  const { LiveApp } = await import("./LiveApp");
  const container = doc.createElement("div");
  doc.body.appendChild(container);
  const root = createRoot(container);
  Object.assign(seen, { window: undefined, leave: undefined });
  seen.panels.clear();
  seen.terminals.clear();
  layout.narrow = false;
  editor = doc.createElement("div");
  doc.activeElement = doc.body;
  socket.sessions = undefined;
  root.render(createElement(LiveApp));
  try {
    await vi.waitFor(() => expect(socket.sessions).toBeDefined(), { timeout: SLOW_MS });
    await frame(...first);
    await body();
  } finally {
    root.unmount();
    await settle();
  }
}

const select = async (id: string) => {
  seen.window!.onSelect!(id);
  await settle();
};
const showFiles = async () => {
  seen.window!.onTogglePanel!("files");
  await settle();
};

describe("Resume that only shows another tab's bar, the keyboard in the Sidebar Shell (#843)", () => {
  // An administrator tab off screen: Resume from its row's menu starts nothing and shows its bar (#541).
  const admin = ended("c", { elevated: true });
  const resumeFromMenu = async (id: string) => {
    seen.window!.onMenuRun!(id, "resume", { x: 0, y: 0 });
    await settle();
  };

  it(
    "ends on the bar where the tab's Files is expanded, and not in the file",
    () =>
      withWindow([tab("a"), admin], async () => {
        await select("c");
        await showFiles();
        seen.panels.get("files")!.onExpand();
        await settle();
        expect(expanded()).toBe(true);
        await select("a");
        doc.activeElement = shellInput();

        await resumeFromMenu("c");

        expect(expanded()).toBe(false);
        expect(doc.activeElement === editor).toBe(false);
        expect(doc.activeElement.getAttribute("data-resume")).toBe("c");
      }),
    SLOW_MS,
  );

  it(
    "ends on the bar where the pane covers the terminal with no panel expanded, and is hidden",
    () =>
      withWindow([tab("a"), admin], async () => {
        await select("c");
        await showFiles();
        await select("a");
        layout.narrow = true;
        doc.activeElement = shellInput();

        await resumeFromMenu("c");

        expect(paneShown()).toBe(false);
        expect(doc.activeElement.getAttribute("data-resume")).toBe("c");
      }),
    SLOW_MS,
  );
});

describe("Esc in a browser page, the keyboard last read in the Sidebar Shell (#843)", () => {
  it(
    "hides a covering pane and goes to the selected tab's terminal",
    () =>
      withWindow([tab("a")], async () => {
        await select("a");
        await showFiles();
        layout.narrow = true;
        const shell = shellInput();
        doc.activeElement = shell;
        const before = seen.terminals.get("a")!;
        expect(paneShown()).toBe(true);

        seen.leave!();
        await settle();

        expect(paneShown()).toBe(false);
        // A boolean: chai can't print a fake node.
        expect(doc.activeElement === shell).toBe(false);
        expect(seen.terminals.get("a")).toBeGreaterThan(before);
      }),
    SLOW_MS,
  );

  it(
    "hides a covering pane and goes to a stopped tab's Resume button",
    () =>
      withWindow([ended("a")], async () => {
        await select("a");
        await showFiles();
        layout.narrow = true;
        doc.activeElement = shellInput();

        seen.leave!();
        await settle();

        expect(paneShown()).toBe(false);
        expect(doc.activeElement.getAttribute("data-resume")).toBe("a");
      }),
    SLOW_MS,
  );
});
