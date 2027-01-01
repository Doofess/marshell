import { describe, expect, it } from "vitest";
import { FIXTURES } from "../sidebar/fixtures";
import { paletteSessions } from "./sessions";

describe("paletteSessions: the sidebar's rows, as the palette lists them", () => {
  const out = paletteSessions(FIXTURES);
  it("keeps one entry per row, with the row's own name, folder, mark and state", () => {
    expect(out).toHaveLength(FIXTURES.length);
    FIXTURES.forEach((r, i) =>
      expect(out[i]).toEqual({ id: r.id, name: r.name, project: r.project, branch: r.branch, kind: r.agent, status: r.status, ...(r.muted ? { muted: true } : {}) }),
    );
  });
  it("carries a muted row's mute, so the palette's check does not play its draw", () => {
    const muted = paletteSessions([{ ...FIXTURES[0]!, muted: true }, { ...FIXTURES[1]!, muted: false }]);
    expect(muted[0]).toMatchObject({ muted: true });
    expect(muted[1]).not.toHaveProperty("muted");
  });
  it("carries a marked row's mark, so the palette's check does not redraw after Mark unread", () => {
    const marked = paletteSessions([{ ...FIXTURES[0]!, marked: true }, { ...FIXTURES[1]! }]);
    expect(marked[0]).toMatchObject({ marked: true });
    expect(marked[1]).not.toHaveProperty("marked");
  });
  it("carries a row's note, which tells an agent's Idle from a plain shell's (#539)", () => {
    const noted = paletteSessions([{ ...FIXTURES[0]!, note: "Status Limited" }, { ...FIXTURES[1]!, note: undefined }]);
    expect(noted[0]).toMatchObject({ note: "Status Limited" });
    expect(noted[1]).not.toHaveProperty("note");
  });
  it("carries a command's end, which is Needs you and no question (#801)", () => {
    const ended = paletteSessions([{ ...FIXTURES[0]!, status: "needs-question", commandEnded: true }, { ...FIXTURES[1]! }]);
    expect(ended[0]).toMatchObject({ commandEnded: true });
    expect(ended[1]).not.toHaveProperty("commandEnded");
  });
  it("keeps the sidebar's order and carries no number", () => {
    expect(out.map((s) => s.id)).toEqual(FIXTURES.map((r) => r.id));
    for (const s of out) expect(s).not.toHaveProperty("number");
  });
});
