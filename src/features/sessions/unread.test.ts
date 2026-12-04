import { describe, expect, it, vi } from "vitest";
import type { Endpoint } from "../../generated/Endpoint";
import type { SessionInfo } from "../../generated/SessionInfo";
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
      },
    };
  };
  it("selects and focuses the oldest unread terminal first, then scrolls it to its last line", () => {
    const { calls, to } = arrival();
    expect(goToNextUnread([info("b", turns(1, 20)), info("a", turns(1, 10))], null, to)).toBe("a");
    expect(calls).toEqual(["select a", "settle", "focus", "scroll a"]);
  });
  it("skips the terminal on screen", () => {
    const { calls, to } = arrival();
    expect(goToNextUnread([info("a", turns(1, 10)), info("b", turns(1, 20))], "a", to)).toBe("b");
    expect(calls).toEqual(["select b", "settle", "focus", "scroll b"]);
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
  it("says the core's reason when it refuses, and that it failed when the call does", async () => {
    const say = vi.fn();
    const fake = api();
    fake.markUnread.mockResolvedValue({ ok: false, reason: "This terminal has no finished turn." });
    await runMark("unread", target, say, fake);
    fake.markRead.mockRejectedValue(new Error("No such terminal."));
    await runMark("read", target, say, fake);
    expect(say.mock.calls.map((c) => c[0])).toEqual(["This terminal has no finished turn.", "Couldn't mark claude read."]);
  });
});
