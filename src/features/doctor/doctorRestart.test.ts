import { describe, expect, it } from "vitest";
import type { SessionInfo } from "../../generated/SessionInfo";
import { midTurn, planRestarts, skippedReceipt } from "./doctorRestart";

const info = (n: number, patch: Partial<SessionInfo> = {}): SessionInfo =>
  ({ tab_id: `t${n}`, name: `Claude ${n}`, project: "C:/dev/billing", agent: "claude", mode: "manual", elevated: false, state: { kind: "running" }, ...patch }) as SessionInfo;

describe("planRestarts", () => {
  const never = () => false;
  it("restarts each open tab in its current mode and drops one that is gone, silently", () => {
    const p = planRestarts(["t1", "t9", "t2"], [info(1), info(2, { mode: "plan" })], never, never);
    expect(p.go.map((g) => [g.tabId, g.mode, g.elevated])).toEqual([["t1", "manual", false], ["t2", "plan", false]]);
    expect(p.skipped).toEqual([]);
  });
  it("skips a working session and one that needs the administrator acknowledgement, and names them by project and name", () => {
    const p = planRestarts(["t3", "t5", "t7"], [info(3), info(5, { elevated: true }), info(7)], (id) => id === "t7" || id === "t3", (i) => i.tab_id === "t5");
    expect(p.go).toEqual([]);
    expect(p.skipped).toEqual(["billing · Claude 3", "billing · Claude 5", "billing · Claude 7"]);
  });
  it("skips a session with no mode to restart in", () => {
    expect(planRestarts(["t1"], [info(1, { mode: null })], never, never).skipped).toEqual(["billing · Claude 1"]);
    expect(planRestarts(["t1"], [info(1, { mode: null, project: "" })], never, never).skipped).toEqual(["Claude 1"]);
  });
});

// Found in the 7a final review: only "working" was skipped, so a restart cut off a session waiting on an approval or a question.
describe("midTurn", () => {
  it("holds a session that is working or waiting on the person, so a restart can't cut its turn short", () => {
    for (const s of ["working", "needs-permission", "needs-question"]) expect(midTurn(s), s).toBe(true);
    for (const s of ["idle", "done-seen", "error", "ended", "paused", undefined]) expect(midTurn(s), String(s)).toBe(false);
  });
});

describe("skippedReceipt", () => {
  it("says nothing when nothing was skipped", () => {
    expect(skippedReceipt([])).toBeNull();
  });
  it("words one terminal", () => {
    expect(skippedReceipt(["billing · claude"])).toBe("billing · claude wasn't restarted. Restart it from its terminal.");
  });
  it("words several, joined with and", () => {
    expect(skippedReceipt(["billing · claude", "web · codex"])).toBe("billing · claude and web · codex weren't restarted. Restart them from their terminals.");
    expect(skippedReceipt(["a", "b", "c"])).toBe("a, b and c weren't restarted. Restart them from their terminals.");
  });
});
