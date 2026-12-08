import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { AgentMark } from "../components/AgentMark/AgentMark";
import { AGENT_NAMES } from "../components/AgentMark/agents";
import { renderReview } from "../design/review/renderReview";
import { rewriteNote, runningNote } from "../features/companies/companyText";
import { skippedReceipt } from "../features/doctor/doctorRestart";
import { DOCTOR_REPORT } from "../features/doctor/fixtures";
import { readOnlyLine } from "../features/editor/TextTab";
import { ConversationView } from "../features/history/ConversationView";
import { HISTORY_IMPORT_HINT, HISTORY_IMPORT_LABEL } from "../features/history/HistorySection";
import { ConsentCard } from "../features/onboarding/ConsentCard";
import { Detected } from "../features/onboarding/Detected";
import { CONSENT, DETECTIONS } from "../features/onboarding/fixtures";
import { perfLines } from "../features/perf/perfLines";
import { SCOPE_LABEL } from "../features/settings/scope";
import { cliTaskOpenFailure } from "../features/settings/cliTasks";
import { ShortcutSheet } from "../features/shortcuts/ShortcutSheet";
import type { Conversation } from "../generated/Conversation";
import { history as historyApi } from "./api/history";
import { COMMANDS } from "./keymap";

// history.ts reaches the core through the Tauri bridge, which a node test has no window for.
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
// The review page parses the Colours story's CSS with ?raw, which Vitest hands over empty; the real page is built by `pnpm review:build`.
vi.mock("../design/Colours.stories", () => ({ default: { title: "Design / Colours" }, Palette: { render: () => null } }));
vi.setConfig({ testTimeout: 30_000 });

/**
 * The words GLOSSARY.md avoids for terminals, own agents and policy settings, and what each is guarded against.
 * ADR 0006 flips the glossary's words for terminals and tabs, but the screen keeps its wording until #397, the rename
 * slice, which updates this list.
 */
const AVOIDED: Array<[string, RegExp]> = [
  ["Custom agent", /custom agent/i],
  ["tab for a terminal", /\btabs?\b/i],
  ["Go to session", /go to session/i],
  ["Managed for policy settings", /\bmanaged\b/i],
];

/** What a person reads or hears from markup: its text, and the aria-label and title values. A file name is not copy. */
function copyOf(markup: string): string {
  const named = [...markup.matchAll(/\b(?:aria-label|title)="([^"]*)"/g)].map((m) => m[1]);
  return [markup.replace(/<[^>]*>/g, " "), ...named].join(" ").replace(/managed-settings\.json/g, "");
}

const MB = 1_048_576;
const usage = (processes: number) => ({ processes, memory_bytes: 10 * MB, cpu_percent: 1 });
const conversation: Conversation = {
  agent: "claude",
  session_id: "a",
  tab_id: "t1",
  title: "Fix the invoice rounding",
  cwd: "C:\\dev\\billing",
  branch: "main",
  model: "opus",
  version: "2.1.300",
  limited: false,
  marks: { tags: [], pinned: false, archived: false, bookmarked_turns: [] },
  turns: [],
};
const noop = () => {};
const ON = { status: true, approve: true, statusline: true, skill: false };
const history = (liveTab: string | null) =>
  renderToStaticMarkup(
    createElement(ConversationView, {
      conversation,
      onResume: noop,
      onGoTo: noop,
      liveTab,
      onFork: noop,
      onPatch: noop,
      onBookmark: noop,
      onExport: noop,
      onCopyMarkdown: noop,
      onCopyResume: noop,
      onOpenOutside: noop,
      onDelete: noop,
      editor: null,
      onEditor: noop,
    }),
  );

/** What resume says when the core starts a terminal but names none: the one reason the history client writes itself. */
const missingTerminal = await (async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(null, { status: 204 })));
  try {
    const resumed = await historyApi.resume({ port: 9, token: "t", platform: "windows" }, "claude", "s", { cols: 80, rows: 24 });
    return resumed.ok ? "" : resumed.reason;
  } finally {
    vi.unstubAllGlobals();
  }
})();

/** Every string the four on-screen-words tickets changed (#256 to #258, and this one), by where a person meets it. */
const CHANGED_COPY: Array<[string, string]> = [
  ["the own agent's mark name", AGENT_NAMES.generic],
  ["the own agent's mark, announced", copyOf(renderToStaticMarkup(createElement(AgentMark, { agent: "generic" })))],
  ...Object.entries(SCOPE_LABEL).map(([scope, label]): [string, string] => [`the ${scope} scope badge`, label]),
  ["the policy-settings read-only line", readOnlyLine("managed", "settings.json")],
  ["the consent card's policy-settings line", copyOf(renderToStaticMarkup(createElement(ConsentCard, { scenario: CONSENT.claudeManaged, on: ON })))],
  ["the detection card's policy-settings line", copyOf(renderToStaticMarkup(createElement(Detected, { detections: DETECTIONS.managedPresent })))],
  ...DOCTOR_REPORT.items.map((i): [string, string] => [`the Doctor row ${i.id}`, `${i.title} ${i.detail}`]),
  ["one terminal running the update", runningNote("Claude Code", 1) ?? ""],
  ["terminals running the update", runningNote("Claude Code", 2) ?? ""],
  ["one terminal running Antigravity", rewriteNote("antigravity", 1) ?? ""],
  ["terminals running Antigravity", rewriteNote("antigravity", 2) ?? ""],
  ["one terminal not restarted", skippedReceipt(["billing · claude"]) ?? ""],
  ["terminals not restarted", skippedReceipt(["billing · claude", "api · codex"]) ?? ""],
  ["the history import label", HISTORY_IMPORT_LABEL],
  ["the history import hint", HISTORY_IMPORT_HINT],
  ["a conversation with no terminal", copyOf(history(null))],
  ["a conversation held by a live terminal", copyOf(history("t1"))],
  ["resume when the core names no terminal", missingTerminal],
  ["the sign-in and update terminal's error",cliTaskOpenFailure("the core is down")],
  ...[0, 1, 2].map((n): [string, string] => [
    `the perf overlay with ${n} terminals`,
    perfLines({ startup_ms: 5, core: usage(1), sessions: Array.from({ length: n }, (_, i) => ({ tab_id: String.fromCharCode(97 + i), usage: usage(2) })), sampled_at_ms: 0 }, "a", { p50: 1, p95: 2, n: 3 }, "dom").join(" "),
  ]),
];

describe("avoided words in the copy the on-screen-words tickets changed", () => {
  it("covers the strings, so an empty list cannot pass", () => {
    expect(CHANGED_COPY.length).toBeGreaterThan(20);
    for (const [where, copy] of CHANGED_COPY) expect(copy.trim().length, where).toBeGreaterThan(0);
  });
  for (const [avoided, pattern] of AVOIDED) {
    it(`has no "${avoided}"`, () => {
      const hits = CHANGED_COPY.filter(([, copy]) => pattern.test(copy.replace(/managed-settings\.json/g, ""))).map(([where]) => where);
      expect(hits).toEqual([]);
    });
  }
  it("says Own agent, Go to terminal and Couldn't open the terminal", () => {
    expect(AGENT_NAMES.generic).toBe("Own agent");
    expect(renderToStaticMarkup(createElement(AgentMark, { agent: "generic" }))).toContain('aria-label="Own agent"');
    expect(history("t1")).toContain(">Go to terminal<");
    expect(cliTaskOpenFailure("the core is down")).toBe("Couldn't open the terminal: the core is down");
  });
  it("calls an organisation's file policy settings in the consent and detection cards", () => {
    expect(renderToStaticMarkup(createElement(ConsentCard, { scenario: CONSENT.claudeManaged, on: ON }))).toContain("policy settings");
    expect(renderToStaticMarkup(createElement(Detected, { detections: DETECTIONS.managedPresent }))).toContain("policy settings");
  });
  it("says terminal in the perf overlay where it means one", () => {
    const lines = perfLines({ startup_ms: 5, core: usage(1), sessions: [{ tab_id: "a", usage: usage(2) }], sampled_at_ms: 0 }, "a", { p50: 1, p95: 2, n: 3 }, "dom");
    expect(lines.some((l) => l.startsWith("this terminal "))).toBe(true);
    expect(lines.some((l) => l.startsWith("all terminals "))).toBe(true);
  });
});

describe("avoided words in the stories and the design-review page", () => {
  // The review page keeps the story titles and the humanized story names (identifiers, ADR 0002), so only the copy written beside them is checked.
  const html = renderReview("3c").replace(/<h[23]>.*?<\/h[23]>/g, "");
  it("says plain terminal, not manual CLI", () => {
    expect(html).not.toMatch(/manual CLIs?/i);
  });
  it("says policy settings, not managed settings, and names the Policy scope", () => {
    expect(html).not.toMatch(/managed settings/i);
    expect(html).not.toContain("Managed, Marshell");
  });
  it("labels a list of terminals Terminals, not Sessions", () => {
    expect(html).not.toContain('aria-label="Sessions"');
  });
  it("says terminals in the window stories' captions", () => {
    expect(html).not.toMatch(/no sessions yet|first session appears|session list scrolls|two sessions|session header/);
  });
});

describe("terminal wording", () => {
  it("has no command label that says session, except Resume this session", () => {
    const hits = COMMANDS.filter((c) => /\bsessions?\b/i.test(c.label)).map((c) => `${c.id}: ${c.label}`);
    expect(hits).toEqual(["resume: Resume this session"]);
  });
  it("has no command in a Session or Terminal group", () => {
    expect(COMMANDS.filter((c) => ["Session", "Terminal"].includes(c.group as string)).map((c) => c.id)).toEqual([]);
  });
  it("splits the terminal commands into Terminals and In the terminal", () => {
    const group = (id: string) => COMMANDS.find((c) => c.id === id)?.group;
    for (const id of ["find", "capture", "prompt-next", "prompt-prev", "bookmark"]) expect(group(id), id).toBe("In the terminal");
    for (const id of ["close", "rename", "move-up", "move-down", "launcher", "nav-next-pane", "nav-none"]) expect(group(id), id).toBe("Terminals");
  });
  it("has one Terminals and one In the terminal heading in the shortcut sheet", () => {
    const html = renderToStaticMarkup(createElement(ShortcutSheet, { os: "windows" }));
    expect(html.match(/<h3 [^>]*>Terminals<\/h3>/g)?.length).toBe(1);
    expect(html.match(/<h3 [^>]*>In the terminal<\/h3>/g)?.length).toBe(1);
    expect(html).not.toContain(">Session</h3>");
    expect(html).not.toContain(">Terminal</h3>");
  });
});
