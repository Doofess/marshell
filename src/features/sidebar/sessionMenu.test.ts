import { describe, expect, it } from "vitest";
import { commandById, shortcutLabel } from "../../lib/keymap";
import type { SessionInfo } from "../../generated/SessionInfo";
import { menuFacts } from "../sessions/sessionMenuRun";
import { FIXTURES } from "./fixtures";
import { modeMenuItems, resumeLabel, sessionMenuItems, type SessionMenuFacts } from "./sessionMenu";

const all: SessionMenuFacts = { agent: true, modeChangeable: true, resumable: true, task: true, pausable: true, paused: false, muted: false, bookmarkable: true, setupOutput: false };
const none: SessionMenuFacts = { agent: false, modeChangeable: true, resumable: false, task: false, pausable: false, paused: false, muted: false, bookmarkable: false, setupOutput: false };

const ids = (facts: SessionMenuFacts) =>
  sessionMenuItems(facts, "windows").map((i) => ("separator" in i ? "-" : i.id));

describe("sessionMenuItems", () => {
  it("shows every item in order with its shortcut", () => {
    const items = sessionMenuItems(all, "windows");
    expect(ids(all)).toEqual(["rename", "resume", "copy-resume", "open-outside", "mode", "pause", "bookmark", "mute", "review-task", "-", "close"]);
    expect(items.map((i) => ("separator" in i ? undefined : i.shortcut))).toEqual([
      "F2",
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      "Ctrl+Shift+B",
      undefined,
      "Ctrl+Shift+R",
      undefined,
      "Ctrl+Shift+W",
    ]);
  });
  it("agent_sessions_get_both_items: after Resume and before Mode, running or not, and a plain shell has neither", () => {
    for (const facts of [all, { ...all, resumable: false, pausable: false }]) {
      const got = ids(facts);
      expect(got.indexOf("copy-resume")).toBeGreaterThan(-1);
      expect(got.indexOf("open-outside")).toBe(got.indexOf("copy-resume") + 1);
      expect(got.indexOf("mode")).toBe(got.indexOf("open-outside") + 1);
    }
    expect(ids({ ...all, modeChangeable: false })).toEqual(expect.arrayContaining(["copy-resume", "open-outside"]));
    expect(ids(none)).not.toContain("copy-resume");
    expect(ids(none)).not.toContain("open-outside");
    const labels = sessionMenuItems(all, "windows").flatMap((i) => ("separator" in i ? [] : [i.label]));
    expect(labels).toEqual(expect.arrayContaining(["Copy resume command", "Open in system terminal"]));
  });
  it("no row menu offers Split into a pane", () => {
    for (const facts of [all, none, { ...all, resumable: false }, { ...all, paused: true, pausable: false }]) {
      expect(ids(facts)).not.toContain("split");
      expect(sessionMenuItems(facts, "windows").flatMap((i) => ("separator" in i ? [] : [i.label]))).not.toContain("Split into a pane");
    }
  });
  it("hides Resume when the session is not resumable", () => {
    expect(ids({ ...all, resumable: false })).not.toContain("resume");
  });
  it("hides Review changes without a task", () => {
    expect(ids({ ...all, task: false })).not.toContain("review-task");
  });
  it("keeps only Rename, Mute and Close with minimal facts", () => {
    expect(ids(none)).toEqual(["rename", "mute", "-", "close"]);
  });
  it("uses the platform's close shortcut", () => {
    const close = sessionMenuItems(all, "mac").find((i) => "id" in i && i.id === "close");
    expect(close).toMatchObject({ shortcut: shortcutLabel(commandById("close").binding!, "mac") });
  });
});

describe("Mode ▸", () => {
  it("hides Mode for an ended agent in a running shell, then restores it when the shell exits", () => {
    const row = { ...FIXTURES[0]!, status: "ended" as const };
    const info = { tab_id: row.id, agent: "claude", harness: "claude", state: { kind: "running" }, paused: false } as SessionInfo;
    const ctx = { infos: [info], rows: [row], profiles: [] };
    expect(ids(menuFacts(row.id, ctx))).not.toContain("mode");
    expect(ids(menuFacts(row.id, { ...ctx, infos: [{ ...info, state: { kind: "exited", code: 0 } }] }))).toContain("mode");
    expect(ids(menuFacts(row.id, { ...ctx, rows: [{ ...row, status: "working" }] }))).toContain("mode");
  });
  it("is offered for an agent session and not for a plain shell", () => {
    const labels = sessionMenuItems(all, "windows").map((i) => ("separator" in i ? "-" : i.label));
    expect(labels).toContain("Mode ▸");
    expect(ids({ ...all, agent: false })).not.toContain("mode");
  });
  it("modeMenuItems never offers Don't ask", () => {
    expect(modeMenuItems("dont-ask").map((i) => ("separator" in i ? "-" : i.id))).not.toContain("mode-dont-ask");
  });
  it("modeMenuItems lists the five modes and marks the one it started in", () => {
    const items = modeMenuItems("plan");
    expect(items.map((i) => ("separator" in i ? "-" : i.id))).toEqual(["mode-manual", "mode-plan", "mode-auto-edit", "mode-full-auto", "mode-bypass"]);
    expect(items.map((i) => ("separator" in i ? "-" : i.label))).toEqual(["Manual", "Plan (current)", "Auto-edit", "Full auto", "Bypass"]);
  });
  it("marks none as current when the mode is unknown", () => {
    expect(modeMenuItems(undefined).map((i) => ("separator" in i ? "-" : i.label)).join()).not.toContain("current");
  });
});

describe("Pause and Continue", () => {
  it("a running session lists Pause and not Continue", () => {
    expect(ids(all)).toContain("pause");
    expect(ids(all)).not.toContain("continue");
  });
  it("a paused session lists Continue and not Pause", () => {
    const paused = { ...all, pausable: false, paused: true };
    expect(ids(paused)).toContain("continue");
    expect(ids(paused)).not.toContain("pause");
  });
  it("an ended session lists neither", () => {
    expect(ids(none)).not.toContain("pause");
    expect(ids(none)).not.toContain("continue");
  });
  it("they sit after Mode and before Review changes", () => {
    const list = ids({ ...all, paused: true, pausable: false });
    expect(list.indexOf("continue")).toBe(list.indexOf("mode") + 1);
    expect(list.indexOf("continue")).toBeLessThan(list.indexOf("review-task"));
  });
});

describe("Mute notifications", () => {
  const labelOf = (facts: SessionMenuFacts, id: string) => {
    const item = sessionMenuItems(facts, "windows").find((i) => "id" in i && i.id === id);
    return item && "label" in item ? item.label : undefined;
  };
  it("a session that is not muted lists Mute notifications and not Unmute", () => {
    expect(labelOf(all, "mute")).toBe("Mute notifications");
    expect(ids(all)).not.toContain("unmute");
  });
  it("a muted session lists Unmute notifications and not Mute", () => {
    expect(labelOf({ ...all, muted: true }, "unmute")).toBe("Unmute notifications");
    expect(ids({ ...all, muted: true })).not.toContain("mute");
  });
  it("an ended session offers it too", () => {
    expect(ids(none)).toContain("mute");
  });
});

describe("Mark read and Mark unread", () => {
  const unread = (finished: number, oldest: number | null) => ({ finished, seen: oldest === null ? finished : 0, oldest_unread_ms: oldest });
  const agent = (turns?: SessionInfo["turns"]) => ({ tab_id: "x", agent: "claude", state: { kind: "running" }, paused: false, ...(turns ? { turns } : {}) }) as SessionInfo;
  const itemsFor = (info: SessionInfo, status: "done-seen" | "limited" | "working" = "done-seen", statusNote?: string) =>
    sessionMenuItems(menuFacts("x", { infos: [info], rows: [{ ...FIXTURES[0]!, id: "x", status, ...(statusNote ? { statusNote } : {}) }], profiles: [] }), "windows").flatMap((i) => ("separator" in i ? [] : [i.id === "mark-read" || i.id === "mark-unread" ? i.label : i.id]));
  const marks = (xs: string[]) => xs.filter((x) => x.startsWith("Mark"));

  it("shows Mark read on an unread terminal and not Mark unread, as mail does", () => {
    expect(marks(itemsFor(agent(unread(1, 100))))).toEqual(["Mark read"]);
  });
  it("shows Mark unread on a read terminal with a finished turn, and not Mark read", () => {
    expect(marks(itemsFor(agent(unread(2, null))))).toEqual(["Mark unread"]);
  });
  it("shows neither on an agent with no finished turn, or a plain shell", () => {
    expect(marks(itemsFor(agent()))).toEqual([]);
    expect(marks(itemsFor(agent(unread(0, null))))).toEqual([]);
    expect(marks(itemsFor({ ...agent(), agent: null }))).toEqual([]);
  });
  it("hides Mark unread where the status is limited, but a terminal that is already unread still offers Mark read", () => {
    expect(marks(itemsFor(agent(unread(1, null)), "limited"))).toEqual([]);
    expect(marks(itemsFor(agent(unread(1, null)), "working", "Status limited"))).toEqual([]);
    expect(marks(itemsFor(agent(unread(1, 100)), "limited"))).toEqual(["Mark read"]);
  });
  it("puts the item right after Rename, and leaves it out of a menu whose facts say nothing", () => {
    expect(ids({ ...none, unread: true }).slice(0, 2)).toEqual(["rename", "mark-read"]);
    expect(ids({ ...none, markableUnread: true }).slice(0, 2)).toEqual(["rename", "mark-unread"]);
    expect(ids(none)).not.toContain("mark-read");
    expect(ids(none)).not.toContain("mark-unread");
  });
  it("has no key of its own", () => {
    const item = sessionMenuItems({ ...none, unread: true }, "windows").find((i) => "id" in i && i.id === "mark-read");
    expect(item).toEqual({ id: "mark-read", label: "Mark read" });
  });
});

describe("Bookmark", () => {
  it("the row menu shows Bookmark for a Claude tab only", () => {
    expect(ids(all)).toContain("bookmark");
    expect(ids({ ...all, bookmarkable: false })).not.toContain("bookmark");
    expect(ids(none)).not.toContain("bookmark");
  });
  it("it carries the key it runs on and sits after Pause and before Mute", () => {
    const items = sessionMenuItems(all, "windows");
    const item = items.find((i) => "id" in i && i.id === "bookmark");
    expect(item && "label" in item ? [item.label, item.shortcut] : null).toEqual(["Bookmark", "Ctrl+Shift+B"]);
    const list = ids(all);
    expect(list.indexOf("bookmark")).toBeGreaterThan(list.indexOf("pause"));
    expect(list.indexOf("bookmark")).toBeLessThan(list.indexOf("mute"));
  });
});

describe("Peek", () => {
  it("is an item right after Rename with the hint Space, as Rename has F2", () => {
    const facts = { ...all, peekable: true };
    expect(ids(facts).slice(0, 2)).toEqual(["rename", "peek"]);
    expect(sessionMenuItems(facts, "windows")[1]).toEqual({ id: "peek", label: "Peek", shortcut: "Space" });
  });
  it("is left out of a menu whose facts do not offer it, and offered by the window's facts", () => {
    expect(ids(all)).not.toContain("peek");
    expect(ids(none)).not.toContain("peek");
    const row = FIXTURES[0]!;
    const infos = [{ tab_id: row.id, state: { kind: "running" } } as SessionInfo];
    expect(menuFacts(row.id, { infos, rows: [row], profiles: [], peekable: true }).peekable).toBe(true);
    // No way to read the screen (no endpoint): the item is hidden, as PLAN says of an item that does not apply.
    expect(menuFacts(row.id, { infos, rows: [row], profiles: [], peekable: false }).peekable).toBe(false);
    expect(menuFacts(row.id, { infos, rows: [row], profiles: [] }).peekable).toBe(false);
  });
});

describe("modeMenuItems for an agent that maps only some modes", () => {
  it("lists only the offered ones, in MODES order", () => {
    const items = modeMenuItems("manual", ["manual", "plan", "bypass"]);
    expect(items.map((i) => ("separator" in i ? "-" : i.id))).toEqual(["mode-manual", "mode-plan", "mode-bypass"]);
  });
});

describe("Open setup output", () => {
  it("is offered only when the row has a setup tab to open, just before Review changes", () => {
    expect(ids(all)).not.toContain("setup-output");
    const list = ids({ ...all, setupOutput: true });
    expect(list).toContain("setup-output");
    expect(list.indexOf("setup-output")).toBe(list.indexOf("review-task") - 1);
    const item = sessionMenuItems({ ...none, setupOutput: true }, "windows").find((i) => "id" in i && i.id === "setup-output");
    expect(item).toMatchObject({ label: "Open setup output" });
    expect(ids({ ...none, setupOutput: true })).toContain("setup-output");
  });
});

describe("a session running as administrator", () => {
  const find = (facts: SessionMenuFacts, id: string) => sessionMenuItems(facts, "windows").find((i) => "id" in i && i.id === id);
  it("an_ended_elevated_row_offers_reopen_as_administrator: in the row menu and the palette", () => {
    expect(find({ ...all, elevated: true }, "resume")).toMatchObject({ label: "Reopen as administrator" });
    expect(find(all, "resume")).toMatchObject({ label: "Resume" });
    expect(resumeLabel(true)).toBe("Reopen as administrator");
    expect(resumeLabel(false)).toBeUndefined();
  });
  it("pause_is_unavailable_on_an_elevated_row: listed, disabled, with the reason", () => {
    const facts = { ...all, pausable: false, pauseUnavailable: true };
    expect(find(facts, "pause")).toEqual({ id: "pause", label: "Pause", disabled: "Pause isn't available for a terminal running as administrator." });
    expect(find(all, "pause")).not.toHaveProperty("disabled");
  });
  it("the window's facts say it from the session", () => {
    const info = { tab_id: "a", agent: "claude", state: { kind: "running" }, paused: false, elevated: true, mode: "manual", profile_id: "pwsh" } as SessionInfo;
    const facts = menuFacts("a", { infos: [info], profiles: [], rows: [] });
    expect(facts).toMatchObject({ pausable: false, pauseUnavailable: true, elevated: true });
  });
});
