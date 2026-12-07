import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { isRecognised, RECOGNISED_IDS } from "./recognised";

// Read from disk: the core's table is the truth, and the row model must not drift from it.
const table = readFileSync(new URL("../../../crates/core/src/agents/recognised.rs", import.meta.url), "utf8");

describe("the recognised harness ids", () => {
  it("are the ids of the core's RECOGNISED table, in its order", () => {
    const ids = [...table.matchAll(/\.\.harness\("([a-z]+)"/g)].map((m) => m[1]);
    expect([...RECOGNISED_IDS]).toEqual(ids);
  });
  it("name no supported harness and no own agent", () => {
    for (const id of ["claude", "codex", "antigravity", "my-own", "deepseek", "", null, undefined]) expect(isRecognised(id), String(id)).toBe(false);
    for (const id of RECOGNISED_IDS) expect(isRecognised(id), id).toBe(true);
  });
});
