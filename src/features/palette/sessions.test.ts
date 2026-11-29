import { describe, expect, it } from "vitest";
import { FIXTURES } from "../sidebar/fixtures";
import { paletteSessions } from "./sessions";

describe("paletteSessions: the sidebar's rows, as the palette lists them", () => {
  const out = paletteSessions(FIXTURES);
  it("keeps one entry per row, with the row's own name, folder, mark and state", () => {
    expect(out).toHaveLength(FIXTURES.length);
    FIXTURES.forEach((r, i) =>
      expect(out[i]).toEqual({ id: r.id, name: r.name, project: r.project, branch: r.branch, kind: r.agent, status: r.status }),
    );
  });
  it("keeps the sidebar's order and carries no number", () => {
    expect(out.map((s) => s.id)).toEqual(FIXTURES.map((r) => r.id));
    for (const s of out) expect(s).not.toHaveProperty("number");
  });
});
