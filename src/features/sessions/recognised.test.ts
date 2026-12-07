import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { isRecognised, RECOGNISED, RECOGNISED_IDS, recognisedEntry } from "./recognised";
import { agentLabel } from "./sessionActions";

// Read from disk: the core's table is the truth, and the row model must not drift from it.
const table = readFileSync(new URL("../../../crates/core/src/agents/recognised.rs", import.meta.url), "utf8");

describe("the recognised harness table", () => {
  it("is the core's RECOGNISED table: ids, display names and CLI names, in its order", () => {
    const rows = [...table.matchAll(/\.\.harness\("([a-z]+)", "([^"]+)", "([^"]+)"/g)].map((m) => ({ id: m[1], name: m[2], cli: m[3] }));
    expect(rows.length).toBe(9);
    expect(RECOGNISED.map((r) => ({ ...r }))).toEqual(rows);
  });
  it("names no supported harness and no own agent", () => {
    for (const id of ["claude", "codex", "antigravity", "my-own", "deepseek", "", null, undefined]) expect(isRecognised(id), String(id)).toBe(false);
    for (const id of RECOGNISED_IDS) expect(isRecognised(id), id).toBe(true);
  });
  it("is what a sentence calls each harness (agentLabel): the core's CLI name, never a bare id", () => {
    for (const m of table.matchAll(/\.\.harness\("([a-z]+)", "([^"]+)", "([^"]+)"/g)) expect(agentLabel(m[1]!), m[1]).toBe(m[3]);
    expect(agentLabel("claude")).toBe("Claude Code");
  });
  it("finds an entry by id", () => {
    expect(recognisedEntry("grok")).toMatchObject({ name: "Grok", cli: "Grok Build" });
    expect(recognisedEntry("claude")).toBeUndefined();
  });
});
