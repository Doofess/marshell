import { readFileSync } from "node:fs";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { Conversation } from "../../generated/Conversation";
import type { HistoryEntry } from "../../generated/HistoryEntry";
import type { TabConversation } from "../../generated/TabConversation";
import { ApiError } from "../../lib/api/client";
import { NO_ARCHIVE_COPY } from "./ConversationView";
import { EMPTY_LIST_COPY, HistoryView } from "./HistoryView";
import { failureText } from "./historyActions";
import { NO_FILTER_MATCH_COPY, conversationFailure, listEmptyText, liveTabFor, playableTurns } from "./LiveHistory";

const entry = (tab_id: string): HistoryEntry => ({
  agent: "claude",
  session_id: "s1",
  tab_id,
  cwd: "C:\dev\a",
  title: "t",
  limited: false,
  tags: [],
  pinned: false,
  archived: false,
  bookmarks: 0,
  named: false,
  client: "marshell",
  turns: 1,
  started_ms: 0,
  updated_ms: 0,
});
const F = { when: "any", bookmarked: false, archived: false, place: "any", headless: false } as const;

// #647: the core says which conversations still run, and in which tab. A tab's shell says nothing about them.
describe("liveTabFor", () => {
  it("gives the tab the core says the conversation runs in", () => {
    const f = liveTabFor([{ agent: "claude", session_id: "s1", tab_id: "t1" }]);
    expect(f(entry("t1"))).toBe("t1");
    expect(f({ ...entry("t1"), agent: "codex" })).toBeNull();
  });
  it("gives null for a conversation whose harness left, also while another one runs in its terminal", () => {
    expect(liveTabFor([])(entry("t1"))).toBeNull();
    const f = liveTabFor([{ agent: "claude", session_id: "s2", tab_id: "t1" }]);
    expect(f(entry("t1"))).toBeNull();
    expect(f({ ...entry("t1"), session_id: "s2" })).toBe("t1");
  });
  it("decides the open conversation's buttons: Resume and Fork once its harness left, Go to terminal while it runs", () => {
    const conversation: Conversation = {
      ...entry("t1"),
      turns: [{ index: 0, at_ms: 0, prompt: "hello", items: [] }],
      marks: { tags: [], pinned: false, archived: false, bookmarked_turns: [] },
    };
    const noop = () => {};
    const html = (running: TabConversation[]) =>
      renderToStaticMarkup(
        <HistoryView
          entries={[entry("t1")]}
          filters={F}
          query=""
          hits={null}
          selectedId={null}
          conversation={conversation}
          liveTabFor={liveTabFor(running)}
          now={0}
          os="windows"
          onQuery={noop}
          onFilter={noop}
          onToggle={noop}
          onSelect={noop}
          onOpen={noop}
          onResume={noop}
          onGoTo={noop}
          onEscape={noop}
        />,
      );
    const left = html([]);
    expect(left).toContain(">Resume<");
    expect(left).toContain(">Fork<");
    expect(left).not.toContain("Go to terminal");
    const runs = html([{ agent: "claude", session_id: "s1", tab_id: "t1" }]);
    expect(runs).toContain("Go to terminal");
    expect(runs).not.toContain(">Resume<");
  });
  it("is asked with the core's own list, which the window passes on", () => {
    expect(readFileSync(new URL("./LiveHistory.tsx", import.meta.url), "utf8")).toContain("liveTabFor={liveTabFor(conversations)}");
    const app = readFileSync(new URL("../sessions/LiveApp.tsx", import.meta.url), "utf8");
    const mount = app.slice(app.indexOf("<LiveHistory"), app.indexOf("/>", app.indexOf("<LiveHistory")));
    expect(mount).toContain("conversations={conversations}");
  });
});

describe("listEmptyText", () => {
  it("says loading until the list has loaded, and the error when it failed", () => {
    expect(listEmptyText(F, false, null)).toBe("Loading conversations…");
    expect(listEmptyText(F, true, "disk full")).toBe("disk full");
  });
  it("says there is nothing yet only when no filter is set", () => {
    expect(listEmptyText(F, true, null)).toBe(EMPTY_LIST_COPY);
  });
  it("names the shortcut when Bookmarked is on and nothing is bookmarked", () => {
    expect(listEmptyText({ ...F, bookmarked: true }, true, null, "Ctrl+Shift+B")).toBe(
      "No bookmarks yet. Press Ctrl+Shift+B in a Claude Code terminal, or bookmark a turn here.",
    );
  });
  it("says nothing matches when a filter or a time range is set", () => {
    expect(listEmptyText({ ...F, when: "today" }, true, null)).toBe(NO_FILTER_MATCH_COPY);
    expect(listEmptyText({ ...F, project: "x" }, true, null)).toBe(NO_FILTER_MATCH_COPY);
    expect(NO_FILTER_MATCH_COPY).toBe("No conversations match these filters.");
  });
});

describe("failure text", () => {
  it("says the core's words, or the error's, and never an empty message", () => {
    expect(failureText(new ApiError(500, "disk full"))).toBe("disk full");
    expect(failureText(new ApiError(503, " "))).toBe("The core answered 503.");
    expect(failureText(new Error("offline"))).toBe("offline");
  });
  it("shows the view's own copy for a 404 that says there is no archive, and the core's words for anything else", () => {
    expect(conversationFailure(new ApiError(404, "Marshell has no copy of this conversation yet."))).toBe(NO_ARCHIVE_COPY);
    expect(conversationFailure(new ApiError(404, "No such conversation."))).toBe("No such conversation.");
    expect(conversationFailure(new ApiError(500, "boom"))).toBe("boom");
  });
});

// These tests have no DOM, so effects never run here; the source is checked instead.
describe("LiveHistory: search effect", () => {
  it("runs again after a delete, archive or rename (reload), like the list effects", () => {
    const src = readFileSync(new URL("./LiveHistory.tsx", import.meta.url), "utf8");
    const effect = /SEARCH_DELAY_MS\);\s*return \(\) => \{[^}]*\};\s*\}, \[([^\]]*)\]\);/.exec(src);
    expect(effect).not.toBeNull();
    expect(effect![1]!.split(",").map((d) => d.trim())).toContain("reload");
  });
});

describe("LiveHistory: the core's note is seen, not only heard", () => {
  const src = readFileSync(new URL("./LiveHistory.tsx", import.meta.url), "utf8");
  it("gives all four actions the window's receipt", () => {
    expect(src).toMatch(/await run\(endpoint, target, \{ \.\.\.size\(\), terminal_background: background\(\) \}, \{\s*onResumed,\s*onNote,/);
    expect(src).toMatch(/copyResumeCommand\(.*, announce, onNote\);/);
    expect(src).toMatch(/openInSystemTerminal\(.*, announce, onNote\);/);
  });
  it("which the window shows as a toast, so it outlives History", () => {
    const app = readFileSync(new URL("../sessions/LiveApp.tsx", import.meta.url), "utf8");
    const mount = app.slice(app.indexOf("<LiveHistory"), app.indexOf("/>", app.indexOf("<LiveHistory")));
    expect(mount).toContain("onNote={(text) => actions.notify(text)}");
    expect(mount).toContain("agents={catalog?.agents}");
  });
});

describe("playableTurns", () => {
  const part = (started_ms: number, ended_ms: number) => ({ started_ms, ended_ms }) as never;
  const turns = [0, 500, 1500, 9000].map((at_ms, index) => ({ index, at_ms }));
  it("keeps the turns whose time falls inside a part, and never one without a time", () => {
    expect([...playableTurns([part(0, 2000)], turns)]).toEqual([1, 2]);
    expect([...playableTurns([part(400, 600), part(8000, 9000)], turns)]).toEqual([1, 3]);
  });
  it("is empty when there are no parts", () => {
    expect(playableTurns([], turns).size).toBe(0);
  });
});
