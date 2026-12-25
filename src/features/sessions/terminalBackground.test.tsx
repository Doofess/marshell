import { createElement, type ComponentProps } from "react";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { SessionInfo } from "../../generated/SessionInfo";
import type { SessionsSnapshot } from "../../generated/SessionsSnapshot";
import { installFakeDom } from "../../test/fakeDom";
import { DEFAULT_APPEARANCE } from "../appearance/rootState";
import type { HistoryView } from "../history/HistoryView";
import type { Launcher } from "../launcher/Launcher";
import { resolveTerminalTheme } from "../terminal/terminalTheme";
import type { TerminalThemeProp } from "../terminal/TerminalView";
import type { MainWindow } from "../window/MainWindow";

// The whole window, mounted as `liveResume.test.tsx` mounts it, with each place a terminal is started from read off what
// the window hands it, and what it then sends read off the core's requests (#344).
const socket = vi.hoisted(() => ({ sessions: undefined as ((s: SessionsSnapshot) => void) | undefined }));
const seen = vi.hoisted(() => ({
  window: undefined as ComponentProps<typeof MainWindow> | undefined,
  palette: undefined as ((id: string) => void) | undefined,
  launcher: undefined as ComponentProps<typeof Launcher> | undefined,
  history: undefined as ComponentProps<typeof HistoryView> | undefined,
  signIn: undefined as ((agent: "claude") => void) | undefined,
  themes: new Map<string, TerminalThemeProp | undefined>(),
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
vi.mock("./LivePalette", async () => ({
  ...(await vi.importActual<object>("./LivePalette")),
  LivePalette: ({ onRun }: { onRun: (id: string) => void }) => {
    seen.palette = onRun;
    return null;
  },
}));
vi.mock("../launcher/Launcher", async () => ({
  ...(await vi.importActual<object>("../launcher/Launcher")),
  Launcher: (props: ComponentProps<typeof Launcher>) => {
    seen.launcher = props;
    return null;
  },
}));
vi.mock("../history/HistoryView", async () => ({
  ...(await vi.importActual<object>("../history/HistoryView")),
  HistoryView: (props: ComponentProps<typeof HistoryView>) => {
    seen.history = props;
    return null;
  },
}));
vi.mock("../settings/LiveSettings", async () => ({
  ...(await vi.importActual<object>("../settings/LiveSettings")),
  LiveSettings: ({ onSignIn }: { onSignIn: (agent: "claude") => void }) => {
    seen.signIn = onSignIn;
    return null;
  },
}));
vi.mock("../terminal/TerminalView", () => ({
  TerminalView: (props: { tabId: string; theme?: TerminalThemeProp }) => {
    seen.themes.set(props.tabId, props.theme);
    return null;
  },
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: () => new Promise(() => {}), convertFileSrc: (path: string) => path }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {}, emit: async () => {} }));
vi.mock("@tauri-apps/api/path", () => ({ homeDir: () => new Promise(() => {}) }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => new Proxy({}, { get: () => async () => () => {} }) }));

// Three themes, so that each start shows whose it sent: the app's terminal theme is dark, the default profile's is light,
// and the `solar` profile's is an imported one.
const APP = "#242424";
const DEFAULT_PROFILE = "#f6f5f3";
const SOLAR = "#002b36";
const appearance = {
  ...DEFAULT_APPEARANCE,
  terminal_theme: "dark",
  imported_themes: [{ id: "wt:x", name: "Solar", source: "windows-terminal", colors: { foreground: "#93a1a1", background: SOLAR, cursor: "#93a1a1", selection: "#073642", ansi: [] } }],
};
const profile = (id: string, terminal_theme: string) => ({ id, name: id, command: [id], family: "power_shell", cwd: null, env: [], shell_integration: true, detected: false, terminal_theme });
const PROFILES = { default_id: "pwsh", profiles: [profile("pwsh", "light"), profile("solar", "wt:x")] };
const SCRIPTS = { root: "C:\\dev\\repo", file: "C:\\dev\\repo\\marshell.json", hash: "h1", setup: "pnpm install", run: "pnpm dev", teardown: null, trusted: true, problem: null };

const tab = (tab_id: string, patch: Partial<SessionInfo> = {}): SessionInfo => ({
  tab_id,
  name: `Tab ${tab_id}`,
  agent: null,
  profile_id: "solar",
  cwd: "C:\\dev\\repo",
  project: "C:\\dev\\repo",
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

const SLOW_MS = 30_000;
type Sent = { path: string; body: Record<string, unknown> };
const posted: Sent[] = [];
/** How long the settings take to be read, and whether they can be. */
const settings = { delay: 0, fails: false, contrast: DEFAULT_APPEARANCE.contrast };
const settle = (ms = 30) => new Promise((resolve) => setTimeout(resolve, ms));
let doc: any;

function answer(path: string): unknown {
  if (path === "/v1/settings")
    return { appearance: { ...appearance, contrast: settings.contrast }, pause_warned: true, onboarded: true, close_to_tray: false, status_off: [], notifications: {}, history_import: false, history_limit_gb: 0, history_limit_days: 0, history_backup_dir: null, default_folder: null, default_folder_asked: true, browser: {}, files: {}, changes: {} };
  if (path === "/v1/profiles") return PROFILES;
  if (path === "/v1/projects") return [{ path: "C:\\dev\\repo", name: "repo", branch: "main", last_used_ms: 1 }];
  if (path === "/v1/shell-panel") return { tab_id: "panel", cwd: "C:\\dev\\repo" };
  if (path.startsWith("/v1/scripts?")) return SCRIPTS;
  if (path === "/v1/history/claude/s1") return { agent: "claude", session_id: "s1", title: "Fix it", cwd: "C:\\dev\\repo", project: "C:\\dev\\repo", turns: [] };
  if (path === "/v1/scripts/run") return { tab_id: "script-tab" };
  if (path === "/v1/tasks/plan") return { commands: ["git worktree add ..."] };
  if (path === "/v1/tasks") return { id: "k1", name: "fix", path: "C:\\dev\\repo-fix", branch: "fix", project: "C:\\dev\\repo" };
  if (path === "/v1/sessions" || path.startsWith("/v1/history/") || path.endsWith("/resume")) return { tab_id: "new" };
  if (path.endsWith("/resume-plan")) return { start: { kind: "shell", profile: "solar" }, directory: "C:\\dev\\repo" };
  return undefined;
}

beforeAll(() => {
  doc = installFakeDom();
  vi.stubGlobal("fetch", async (url: unknown, init?: RequestInit) => {
    const path = String(url).replace("http://127.0.0.1:1", "");
    const method = init?.method ?? "GET";
    if (method === "POST") posted.push({ path, body: typeof init?.body === "string" ? JSON.parse(init.body) : {} });
    if (path === "/v1/settings") {
      await settle(settings.delay);
      if (settings.fails) throw new Error("no core");
    }
    const body = method === "GET" && path === "/v1/tasks" ? [] : answer(path);
    if (body === undefined) throw new Error("no core");
    return Response.json(body);
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
});
afterAll(() => vi.unstubAllGlobals());

async function frame(...sessions: SessionInfo[]): Promise<void> {
  socket.sessions!({ sessions, closed: [] });
  await settle();
}

/** Mounts the window over `first`, runs `body` and takes the window down. */
async function withWindow(first: SessionInfo[], body: () => Promise<void>, { delay = 0, fails = false, contrast = DEFAULT_APPEARANCE.contrast } = {}): Promise<void> {
  const { createRoot } = await import("react-dom/client");
  const { LiveApp } = await import("./LiveApp");
  const { AppearanceProvider } = await import("../appearance/AppearanceProvider");
  const container = doc.createElement("div");
  doc.body.appendChild(container);
  const root = createRoot(container);
  Object.assign(seen, { window: undefined, palette: undefined, launcher: undefined, history: undefined, signIn: undefined });
  seen.themes.clear();
  posted.length = 0;
  Object.assign(settings, { delay, fails, contrast });
  socket.sessions = undefined;
  root.render(createElement(AppearanceProvider, null, createElement(LiveApp)));
  try {
    await vi.waitFor(() => expect(socket.sessions).toBeDefined(), { timeout: SLOW_MS });
    await frame(...first);
    await body();
  } finally {
    root.unmount();
    await settle();
  }
}

/** The bodies posted to `path`, once there is at least one. */
async function sentTo(path: string): Promise<Record<string, unknown>[]> {
  await vi.waitFor(() => expect(posted.map((p) => p.path)).toContain(path), { timeout: SLOW_MS, interval: 10 });
  return posted.filter((p) => p.path === path).map((p) => p.body);
}

/** Opens the palette and runs one of its commands. */
async function run(id: string): Promise<void> {
  seen.palette = undefined;
  seen.window!.onPalette!();
  await settle();
  seen.palette!(id);
  await settle();
}

/** Opens the launcher and waits until it has read its lists. */
async function openLauncher(): Promise<void> {
  await run("launcher");
  await vi.waitFor(() => expect(seen.launcher?.busy).toBe(false), { timeout: SLOW_MS, interval: 10 });
}

describe("each start from the window says the background its terminal is drawn with (#344)", () => {
  it(
    "the Sidebar Shell: the app's terminal theme, once the settings are read, and what it is then drawn with",
    () =>
      withWindow(
        [tab("a")],
        async () => {
          const [body] = await sentTo("/v1/shell-panel");
          expect(body).toMatchObject({ terminal_background: APP });
          await vi.waitFor(() => expect(seen.themes.has("panel")).toBe(true), { timeout: SLOW_MS, interval: 10 });
          expect(resolveTerminalTheme({ ...seen.themes.get("panel")!, app: "light", highContrast: false }).theme.background).toBe(APP);
        },
        { delay: 100 },
      ),
    SLOW_MS,
  );

  it(
    "the Sidebar Shell still starts when the settings can't be read, with the default theme it is drawn with",
    () =>
      withWindow(
        [tab("a")],
        async () => {
          const [body] = await sentTo("/v1/shell-panel");
          expect(body).toMatchObject({ terminal_background: DEFAULT_PROFILE });
        },
        { fails: true },
      ),
    SLOW_MS,
  );

  it(
    "with High contrast on, the High contrast theme's",
    () =>
      withWindow(
        [tab("a")],
        async () => {
          const [body] = await sentTo("/v1/shell-panel");
          expect(body).toMatchObject({ terminal_background: "#000000" });
        },
        { contrast: "on" },
      ),
    SLOW_MS,
  );

  it(
    "a new tab from the launcher: its profile's, which is what the tab is drawn with",
    () =>
      withWindow([tab("a")], async () => {
        await openLauncher();
        seen.launcher!.onChange!({ shell: "solar" });
        await settle();
        seen.launcher!.onStart!();
        const [body] = await sentTo("/v1/sessions");
        expect(body).toMatchObject({ profile_id: "solar", color_scheme: "dark", terminal_background: SOLAR });
        expect(resolveTerminalTheme({ ...seen.themes.get("a")!, app: "light", highContrast: false }).theme.background).toBe(SOLAR);
      }),
    SLOW_MS,
  );

  it(
    "a task's setup script takes the default profile's, and the agent after it its own",
    () =>
      withWindow([tab("a")], async () => {
        await openLauncher();
        seen.launcher!.onChange!({ shell: "solar", projectId: "C:\\dev\\repo", worktree: true });
        await settle();
        seen.launcher!.onStart!();
        await vi.waitFor(() => expect(seen.launcher!.view.confirm?.state).toBe("ready"), { timeout: SLOW_MS, interval: 10 });
        seen.launcher!.onConfirm!();
        const [setup] = await sentTo("/v1/scripts/run");
        expect(setup).toMatchObject({ script: "setup", terminal_background: DEFAULT_PROFILE });
        await frame(tab("a"), tab("script-tab", { profile_id: "pwsh", state: { kind: "exited", code: 0 } }));
        const [after] = await sentTo("/v1/sessions");
        expect(after).toMatchObject({ profile_id: "solar", setup: { tab_id: "script-tab" }, color_scheme: "dark", terminal_background: SOLAR });
      }),
    SLOW_MS,
  );

  it(
    "Run: the default profile's",
    () =>
      withWindow([tab("a")], async () => {
        await settle(100);
        seen.window!.onRunScript!();
        const [body] = await sentTo("/v1/scripts/run");
        expect(body).toMatchObject({ script: "run", terminal_background: DEFAULT_PROFILE });
      }),
    SLOW_MS,
  );

  it(
    "a sign-in tab: the app's terminal theme",
    () =>
      withWindow([tab("a")], async () => {
        await run("agents");
        seen.signIn!("claude");
        const [body] = await sentTo("/v1/sessions");
        expect(body).toMatchObject({ cli_task: { agent: "claude", kind: "sign_in" }, terminal_background: APP });
      }),
    SLOW_MS,
  );

  it(
    "Resume: the tab's own profile's",
    () =>
      withWindow([tab("a", { agent: "claude", state: { kind: "ended" } })], async () => {
        await run("resume");
        const [body] = await sentTo("/v1/sessions/a/resume");
        expect(body).toMatchObject({ terminal_background: SOLAR });
      }),
    SLOW_MS,
  );

  it.each(["onResume", "onFork"] as const)(
    "History's %s: the default profile's, which the core starts it with",
    (which) =>
      withWindow([tab("a")], async () => {
        await run("history");
        await vi.waitFor(() => expect(seen.history).toBeDefined(), { timeout: SLOW_MS, interval: 10 });
        const target = { agent: "claude", session_id: "s1" };
        if (which === "onResume") seen.history!.onResume!(target as never);
        else {
          seen.history!.onOpen!(target as never);
          await settle();
          seen.history!.onFork!();
        }
        const [body] = await sentTo(`/v1/history/claude/s1/${which === "onResume" ? "resume" : "fork"}`);
        expect(body).toMatchObject({ terminal_background: DEFAULT_PROFILE });
      }),
    SLOW_MS,
  );
});
