import { describe, expect, it } from "vitest";
import type { SessionInfo } from "../../generated/SessionInfo";
import { autoOpenList, autoOpenNote, autoOpenNoteOf, AUTO_OPEN_OK } from "./autoOpen";

describe("autoOpenNote", () => {
  it("says nothing for a plain shell or a CLI whose hooks are in", () => {
    expect(autoOpenNote(null, {})).toBeNull();
    expect(autoOpenNote("claude", { claude: "installed" })).toBeNull();
  });
  it("says whose hooks aren't set up", () => {
    for (const state of ["none", "partial", "orphaned", undefined] as const) expect(autoOpenNote("codex", { codex: state })).toBe("Not in this terminal: Codex's hooks aren't set up.");
  });
  it("says an agent that reports no file writes", () => {
    expect(autoOpenNote("my-agent", {})).toBe("Not in this terminal: my-agent reports no file writes.");
  });
  it("Copilot CLI (#359) and Qwen Code (#360), recognised harnesses, report no file writes", () => {
    expect(autoOpenNote("copilot", {})).toBe("Not in this terminal: Copilot CLI reports no file writes.");
    expect(autoOpenNote("qwen", {})).toBe("Not in this terminal: Qwen Code reports no file writes.");
    expect(autoOpenList(["qwen"], {})).toEqual([{ agent: "qwen", label: "Qwen Code", text: "Reports no file writes" }]);
  });

});

describe("autoOpenNoteOf", () => {
  const info = (patch: Partial<SessionInfo>) => ({ agent: null, ...patch }) as SessionInfo;
  it("names the harness that runs in the tab, never the one it was launched as (#652)", () => {
    expect(autoOpenNoteOf(info({ agent: "claude", harness: "codex" }), {})).toBe("Not in this terminal: Codex's hooks aren't set up.");
    expect(autoOpenNoteOf(info({ harness: "qwen" }), {})).toBe("Not in this terminal: Qwen Code reports no file writes.");
  });
  it("says nothing for a launched harness back at its shell, and no tab", () => {
    expect(autoOpenNoteOf(info({ agent: "codex" }), {})).toBeNull();
    expect(autoOpenNoteOf(undefined, {})).toBeNull();
  });
});

describe("autoOpenList", () => {
  it("lists each CLI found with what it does", () => {
    expect(AUTO_OPEN_OK).toBe("Opens its HTML files");
    expect(autoOpenList(["claude", "codex"], { claude: "installed" })).toEqual([
      { agent: "claude", label: "Claude Code", text: "Opens its HTML files" },
      { agent: "codex", label: "Codex", text: "Its hooks aren't set up" },
    ]);
  });
  it("says an agent that reports no file writes", () => {
    expect(autoOpenList(["my-agent"], {})).toEqual([{ agent: "my-agent", label: "my-agent", text: "Reports no file writes" }]);
  });
});
