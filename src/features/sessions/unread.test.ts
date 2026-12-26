import { describe, expect, it, vi } from "vitest";
import type { Endpoint } from "../../generated/Endpoint";
import type { LiveStatus } from "../../generated/LiveStatus";
import type { Profile } from "../../generated/Profile";
import type { SessionInfo } from "../../generated/SessionInfo";
import { toRow } from "./toRow";
import { MARKED_ALL_READ, NOTHING_UNREAD, anyUnread, canMarkUnread, goToNextUnread, isUnread, markedRead, markedUnread, runMark } from "./unread";

const ep = { port: 1, token: "t", platform: "windows" } as Endpoint;
const turns = (finished: number, oldest: number | null) => ({ finished, seen: oldest === null ? finished : 0, oldest_unread_ms: oldest });
const info = (tab_id: string, t?: SessionInfo["turns"]) => ({ tab_id, ...(t ? { turns: t } : {}) }) as SessionInfo;

describe("the copy table", () => {
  it("says each result in the words spec #284 gives", () => {
    expect(NOTHING_UNREAD).toBe("Nothing unread");
    expect(markedUnread("claude")).toBe("claude marked unread.");
    expect(markedRead("claude")).toBe("claude marked read.");
    expect(MARKED_ALL_READ).toBe("All terminals marked read.");
  });
});

describe("what is unread, and what can be marked unread", () => {
  it("a terminal is unread while its turns say when the oldest unread one finished", () => {
    expect(isUnread(info("a", turns(2, 500)))).toBe(true);
    expect(isUnread(info("a", turns(2, null)))).toBe(false);
    expect(isUnread(info("a"))).toBe(false);
    expect(isUnread(undefined)).toBe(false);
  });
  it("Mark unread applies to a read terminal with a finished turn and a status the CLI reported", () => {
    expect(canMarkUnread(info("a", turns(1, null)), { status: "done-seen" })).toBe(true);
  });
  it("it does not apply to a plain shell, an agent with no finished turn, an unread terminal or a limited status", () => {
    expect(canMarkUnread(info("a"), { status: "done-seen" })).toBe(false);
    expect(canMarkUnread(info("a", turns(0, null)), { status: "idle" })).toBe(false);
    expect(canMarkUnread(info("a", turns(1, 5)), { status: "done-unseen" })).toBe(false);
    expect(canMarkUnread(info("a", turns(1, null)), { status: "limited" })).toBe(false);
    expect(canMarkUnread(info("a", turns(1, null)), { status: "working", statusNote: "Status limited" })).toBe(false);
    expect(canMarkUnread(undefined, undefined)).toBe(false);
  });
  it("any terminal is unread when a list terminal is, or only the shell panel is", () => {
    expect(anyUnread([info("a", turns(1, null))], null)).toBe(false);
    expect(anyUnread([info("a", turns(1, 5))], null)).toBe(true);
    expect(anyUnread([info("a", turns(1, null))], { tab_id: "p", turns: turns(1, 9) })).toBe(true);
    expect(anyUnread([], { tab_id: "p", turns: turns(1, null) })).toBe(false);
    expect(anyUnread([], undefined)).toBe(false);
  });
});

describe("Mark unread on the rows the row mapper really builds", () => {
  const profile = { id: "pwsh", name: "pwsh", command: ["pwsh"], family: "power_shell", cwd: null, env: [], shell_integration: true, detected: true } as Profile;
  const liveStatus = { state: "done", phrase: "Done", since_ms: 0, recap: null, model: null, effort: null, context_pct: null, five_hour_pct: null, five_hour_resets_at: null, seven_day_pct: null, subagents: 0 } as LiveStatus;
  const agent = (patch: Partial<SessionInfo>): SessionInfo =>
    ({ tab_id: "t1", name: "claude", agent: "claude", harness: "claude", profile_id: "pwsh", cwd: "C:\\a", project: "C:\\a", subfolder: "", mode: null, state: { kind: "running" }, command: { kind: "unknown" }, paused: false, elevated: false, foreground: null, live: null, activity: null, status_note: null, muted: false, attention: null, stuck: null, turns: turns(2, null), ...patch }) as SessionInfo;
  const offered = (patch: Partial<SessionInfo>, setup?: Parameters<typeof toRow>[2]) => {
    const i = agent(patch);
    return canMarkUnread(i, toRow(i, [profile], setup));
  };

  it("is offered on a live row with a finished turn", () => {
    expect(offered({ live: liveStatus })).toBe(true);
    expect(offered({ live: { ...liveStatus, state: "idle" } })).toBe(true);
    // The agent's own prompt beside live status: the row isn't limited (#711).
    expect(offered({ live: liveStatus, attention: { message: "Waiting", since_ms: 1, limited: true } })).toBe(true);
  });
  it("is not offered where the row says its status is limited, however the mapper marks it", () => {
    // A limited Needs you with no live status: marked by `note`, with no `statusNote`.
    expect(offered({ attention: { message: "Waiting", since_ms: 1, limited: true } })).toBe(false);
    // The pty fallback: Working or Idle from output, noted "Status limited".
    expect(offered({ activity: "working" }, { claude: "installed" })).toBe(false);
    expect(offered({ activity: "idle", status_note: "Hooks not trusted yet" }, { claude: "installed" })).toBe(false);
    // An agent whose hooks aren't set up, and one with no activity at all: the glyph itself is "limited".
    expect(offered({}, { claude: "none" })).toBe(false);
    expect(offered({})).toBe(false);
  });
});

describe("Next unread's arrival", () => {
  const arrival = () => {
    const calls: string[] = [];
    return {
      calls,
      to: {
        select: (t: string) => calls.push(`select ${t}`),
        settle: (then: () => void) => {
          calls.push("settle");
          then();
        },
        focus: () => calls.push("focus"),
        scrollToLastLine: (t: string) => calls.push(`scroll ${t}`),
        announce: (s: string) => calls.push(`say ${s}`),
        arrive: (t: string) => calls.push(`arrive ${t}`),
      },
    };
  };
  it("selects and focuses the oldest unread terminal first, then scrolls it to its last line", () => {
    const { calls, to } = arrival();
    expect(goToNextUnread([info("b", turns(1, 20)), info("a", turns(1, 10))], null, to)).toBe("a");
    expect(calls).toEqual(["select a", "arrive a", "settle", "focus", "scroll a"]);
  });
  it("skips the terminal on screen", () => {
    const { calls, to } = arrival();
    expect(goToNextUnread([info("a", turns(1, 10)), info("b", turns(1, 20))], "a", to)).toBe("b");
    expect(calls).toEqual(["select b", "arrive b", "settle", "focus", "scroll b"]);
  });
  // From History nothing is on screen, so the oldest unread terminal may be the one already selected: no switch announces it (#289).
  it("announces the arrival itself, so a landing on the terminal already selected is heard too", () => {
    const { calls, to } = arrival();
    expect(goToNextUnread([info("a", turns(1, 10))], null, to)).toBe("a");
    expect(calls).toContain("arrive a");
  });
  it("says Nothing unread, and moves nothing, when there is nowhere to go", () => {
    const { calls, to } = arrival();
    expect(goToNextUnread([info("a", turns(1, 10)), info("r", turns(1, null))], "a", to)).toBeNull();
    expect(calls).toEqual(["say Nothing unread"]);
  });
});

describe("runMark", () => {
  const api = () => ({
    markUnread: vi.fn().mockResolvedValue({ ok: true }),
    markRead: vi.fn().mockResolvedValue({ ok: true }),
    markAllRead: vi.fn().mockResolvedValue(undefined),
  });
  const target = { endpoint: ep, tab: "t1", name: "claude" };

  it("announces each result as an action does", async () => {
    const say = vi.fn();
    const fake = api();
    await runMark("unread", target, say, fake);
    await runMark("read", target, say, fake);
    await runMark("all", target, say, fake);
    expect(fake.markUnread).toHaveBeenCalledWith(ep, "t1");
    expect(fake.markRead).toHaveBeenCalledWith(ep, "t1");
    expect(fake.markAllRead).toHaveBeenCalledWith(ep);
    expect(say.mock.calls.map((c) => c[0])).toEqual(["claude marked unread.", "claude marked read.", "All terminals marked read."]);
  });
  it("says the copy table's words when the core refuses or the call fails, never the core's reason", async () => {
    const say = vi.fn();
    const fake = api();
    fake.markUnread.mockResolvedValue({ ok: false, reason: "This terminal has no finished turn." });
    await runMark("unread", target, say, fake);
    fake.markRead.mockRejectedValue(new Error("No such terminal."));
    await runMark("read", target, say, fake);
    expect(say.mock.calls.map((c) => c[0])).toEqual(["Couldn't mark claude unread.", "Couldn't mark claude read."]);
  });
  it("says the copy table's words when a refusal comes for Mark read", async () => {
    const say = vi.fn();
    const fake = api();
    fake.markRead.mockResolvedValue({ ok: false, reason: "No such terminal." });
    await runMark("read", target, say, fake);
    expect(say).toHaveBeenCalledWith("Couldn't mark claude read.");
  });
  it("says the copy table's words when Mark all terminals read fails", async () => {
    const say = vi.fn();
    const fake = api();
    fake.markAllRead.mockRejectedValue(new Error("down"));
    await runMark("all", target, say, fake);
    expect(say).toHaveBeenCalledWith("Couldn't mark the terminals read.");
  });
});
