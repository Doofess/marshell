import { describe, expect, it } from "vitest";
import { FIXTURES } from "../sidebar/fixtures";
import { SCENARIO_ROWS_WITH_TOOLS } from "../window/scenario";
import { withTwins } from "../sidebar/labels";
import { boardHeight, boardRowLabel, boardRows, CARD_PX, fitRows, GROUP_PX, HEAD_PX, holdGroups, MORE_PX, ROW_PX, splitGroups, statusText, waitingText } from "./board";

describe("statusText and waitingText", () => {
  it("writes status in capitals, and says RUNNING / EXITED for a plain terminal", () => {
    expect(statusText("needs-permission", false)).toBe("NEEDS YOU");
    expect(statusText("needs-question", false)).toBe("NEEDS YOU");
    expect(statusText("working", false)).toBe("WORKING");
    expect(statusText("idle", true)).toBe("AT PROMPT");
    expect(statusText("running", true)).toBe("RUNNING");
    expect(statusText("ended", true)).toBe("EXITED");
    expect(statusText("ended", false)).toBe("ENDED");
  });
  it("writes waiting time in whole minutes, and an en dash when unknown", () => {
    expect(waitingText(undefined)).toBe("–");
    expect(waitingText(30_000)).toBe("<1 MIN");
    expect(waitingText(120_000)).toBe("2 MIN");
    expect(waitingText(3_900_000)).toBe("1 H 05 M");
  });
});

describe("boardRows", () => {
  const rows = boardRows(SCENARIO_ROWS_WITH_TOOLS);
  it("keeps the mark's name and an en dash where a value is unknown", () => {
    const docker = rows.find((r) => r.id === "tool-docker")!;
    expect(docker).not.toHaveProperty("number");
    expect(docker.ctxText).toBe("–");
    expect(docker.statusText).toBe("RUNNING");
    expect(rows.find((r) => r.id === "working")!.ctxText).toMatch(/%$/);
  });
  it("puts only sessions that need you in the gate group, oldest waiting first", () => {
    const g = splitGroups(rows);
    expect(g.gate.every((r) => r.gate)).toBe(true);
    expect(g.gate.map((r) => r.id)).toEqual(
      FIXTURES.filter((f) => f.status === "needs-permission" || f.status === "needs-question")
        .filter((f) => SCENARIO_ROWS_WITH_TOOLS.some((s) => s.id === f.id))
        .sort((a, b) => (b.waitingMs ?? 0) - (a.waitingMs ?? 0))
        .map((f) => f.id),
    );
    expect(g.others.map((r) => r.id)).toEqual(SCENARIO_ROWS_WITH_TOOLS.filter((s) => !g.gate.some((r) => r.id === s.id)).map((s) => s.id));
  });
  it("keeps the rows that are not gate calls in the order they came in, and ties gate calls by that order", () => {
    const at = (id: string, status: "working" | "needs-permission", waitingMs?: number) => ({ ...FIXTURES[2]!, id, status, waitingMs });
    const g = splitGroups(boardRows([at("z", "working"), at("b", "needs-permission", 5000), at("a", "working"), at("c", "needs-permission", 5000), at("d", "needs-permission", 9000)]));
    expect(g.others.map((r) => r.id)).toEqual(["z", "a"]);
    expect(g.gate.map((r) => r.id)).toEqual(["d", "b", "c"]);
  });
  it("names a row with its name first and everything it shows", () => {
    const r = rows[0]!;
    const label = boardRowLabel(r);
    expect(label.startsWith(`${r.name}, `)).toBe(true);
    expect(label).toContain(r.statusText.toLowerCase());
  });
  it("names a repeated name with its place right after the name, as the sidebar row does, and draws nothing new", () => {
    const pwsh = { ...FIXTURES[2]!, name: "pwsh", project: "billing", projectKey: "billing" };
    const [, second] = boardRows(withTwins([{ ...pwsh, id: "a" }, { ...pwsh, id: "b" }, { ...pwsh, id: "c" }]));
    expect(boardRowLabel(second!).startsWith("pwsh, 2 of 3, ")).toBe(true);
    expect(second!.name).toBe("pwsh");
    const [only] = boardRows([{ ...pwsh, id: "a" }]);
    expect(boardRowLabel(only!).startsWith("pwsh, ")).toBe(true);
    expect(boardRowLabel(only!)).not.toContain(" of ");
  });
});

describe("holdGroups", () => {
  const rows = boardRows([
    { ...FIXTURES[2]!, id: "became-gate", status: "needs-permission" },
    { ...FIXTURES[2]!, id: "stopped-gate", status: "working" },
    { ...FIXTURES[2]!, id: "other", status: "working" },
    { ...FIXTURES[2]!, id: "gate", status: "needs-question" },
  ]);
  const hold = { order: ["gate", "stopped-gate", "other", "became-gate"], gate: ["stopped-gate", "gate"] };
  it("keeps held order and group membership even when gate flags change", () => {
    const held = holdGroups(splitGroups(rows), hold);
    expect(held.gate).toEqual([rows[3], rows[1]]);
    expect(held.others).toEqual([rows[2], rows[0]]);
    expect(held.gate[1]!.gate).toBe(false);
    expect(held.others[1]!.gate).toBe(true);
  });
  it("appends new ids to the end of the group their own gate flag picks", () => {
    const newGate = { ...rows[0]!, id: "new-gate", waitingMs: 600_000 };
    const newOther = { ...rows[1]!, id: "new-other" };
    const held = holdGroups(splitGroups([...rows, newGate, newOther]), hold);
    expect(held.gate).toEqual([rows[3], rows[1], newGate]);
    expect(held.others).toEqual([rows[2], rows[0], newOther]);
  });
});

describe("fitRows", () => {
  const twelve = boardRows(Array.from({ length: 12 }, (_, i) => ({ ...FIXTURES[2]!, id: `s${i}`, status: "working" as const, waitingMs: undefined })));
  it("shows as many rows as fit and counts the rest, never leaving a partial row", () => {
    const room = HEAD_PX + GROUP_PX + 5 * ROW_PX + 10;
    const f = fitRows(room, splitGroups(twelve));
    // One row of the room is the "+N more" line, so five rows' worth of room shows four.
    expect(f.others).toHaveLength(4);
    expect(f.hidden).toBe(8);
  });
  it("counts the '+N more' row: twelve sessions in 520 px stay inside 520 px", () => {
    const g = splitGroups(twelve);
    expect(boardHeight(fitRows(520, g), false)).toBeLessThanOrEqual(520);
    expect(fitRows(520, g).hidden).toBeGreaterThan(0);
  });
  it("never renders taller than the height it was given, at any height that has room for a row", () => {
    const gateRow = FIXTURES.find((f) => f.id === "needs-permission")!;
    const mixed = splitGroups(boardRows([{ ...gateRow, id: "g", waitingMs: 60_000 }, ...twelve.map((t) => ({ ...FIXTURES[2]!, status: "working" as const, waitingMs: undefined, id: t.id }))]));
    for (let h = HEAD_PX + 2 * GROUP_PX + MORE_PX + ROW_PX; h <= 1400; h += 7) expect(boardHeight(fitRows(h, mixed), false), `height ${h}`).toBeLessThanOrEqual(h);
  });
  it("counts an open inline request, which is taller than a row", () => {
    const g = splitGroups(twelve);
    const withCard = fitRows(700, g, true);
    expect(boardHeight(withCard, true)).toBeLessThanOrEqual(700);
    expect(withCard.others.length).toBeLessThan(fitRows(700, g).others.length);
    expect(CARD_PX).toBeGreaterThan(ROW_PX);
  });
  it("keeps gate calls before anything else", () => {
    const gateRow = FIXTURES.find((f) => f.id === "needs-permission")!;
    const rows = boardRows([{ ...gateRow, id: "g" }, ...twelve.map((t) => ({ ...FIXTURES[2]!, status: "working" as const, waitingMs: undefined, id: t.id }))]);
    const f = fitRows(HEAD_PX + 2 * GROUP_PX + 3 * ROW_PX, splitGroups(rows));
    expect(f.gate.map((r) => r.id)).toEqual(["g"]);
    // Three rows of room, one of them the "+N more" line.
    expect(f.others).toHaveLength(1);
  });
  it("shows everything when there is room, and nothing hidden for zero sessions", () => {
    expect(fitRows(2000, splitGroups(twelve)).hidden).toBe(0);
    expect(fitRows(2000, { gate: [], others: [] })).toEqual({ gate: [], others: [], hidden: 0 });
  });
});

describe("a recognised harness on the board", () => {
  const r = { id: "r1", name: "api", project: "my-app", projectKey: "my-app", agent: "grok", status: "none", phrase: "" } as const;
  it("shows a dash for its status and the accessible name leaves the status out", () => {
    const [b] = boardRows([r]);
    expect(b!.statusText).toBe("–");
    expect(boardRowLabel(b!)).toBe("api, my-app, Grok, waiting –, context –, –");
  });
});
