import { describe, expect, it, vi } from "vitest";
import type { Endpoint } from "../../generated/Endpoint";
import type { Profile } from "../../generated/Profile";
import type { SessionInfo } from "../../generated/SessionInfo";
import type { RowModel } from "../sidebar/types";
import { canPeek, focusAfterMenu, menuFacts, modeOfItem, runResumeItem } from "./sessionMenuRun";
import { toastFor } from "./resumeActions";

const info = (tab_id: string, running = true, profile_id = "pwsh"): SessionInfo =>
  ({ tab_id, profile_id, state: running ? { kind: "running" } : { kind: "exited", code: 0 } }) as SessionInfo;
const row = (id: string, task = false, setupTab?: string) => ({ id, task, ...(setupTab ? { setupNote: { text: "Setup failed (exit 2).", tabId: setupTab } } : {}) }) as RowModel;
const ctx = (over: Partial<Parameters<typeof menuFacts>[1]> = {}) => ({
  infos: [info("x")],
  profiles: [{ id: "pwsh" }] as Profile[],
  rows: [row("x")],
  ...over,
});

describe("menuFacts", () => {
  it("a running session is not resumable", () => {
    expect(menuFacts("x", ctx()).resumable).toBe(false);
  });
  it("a running one whose harness exited into its shell is not, whatever the harness (#606)", () => {
    const shell = (agent: string) => menuFacts("x", ctx({ infos: [{ ...info("x", true), agent, harness: undefined }] })).resumable;
    for (const agent of ["claude", "my-cli", "aider"]) expect(shell(agent), agent).toBe(false);
  });
  it("an exited one is", () => {
    expect(menuFacts("x", ctx({ infos: [info("x", false)] })).resumable).toBe(true);
  });
  it("Peek is offered for a session with a live pty (running or exited) and not for an ended one, whose peek route answers 404", () => {
    const ended = { ...info("x"), state: { kind: "ended" } } as SessionInfo;
    expect(menuFacts("x", ctx({ peekable: true })).peekable).toBe(true);
    expect(menuFacts("x", ctx({ infos: [info("x", false)], peekable: true })).peekable).toBe(true);
    expect(menuFacts("x", ctx({ infos: [ended], peekable: true })).peekable).toBe(false);
    expect(menuFacts("x", ctx({ infos: [], peekable: true })).peekable).toBe(false);
    expect(menuFacts("x", ctx({ peekable: false })).peekable).toBe(false);
  });
  it("canPeek is the same rule, for Space on a row", () => {
    const ended = { ...info("x"), state: { kind: "ended" } } as SessionInfo;
    expect(canPeek(info("x"), true)).toBe(true);
    expect(canPeek(ended, true)).toBe(false);
    expect(canPeek(undefined, true)).toBe(false);
    expect(canPeek(info("x"), false)).toBe(false);
  });
  it("task follows the row", () => {
    expect(menuFacts("x", ctx()).task).toBe(false);
    expect(menuFacts("x", ctx({ rows: [row("x", true)] })).task).toBe(true);
  });
});

describe("menuFacts: Resume is offered only where the Resume bar would let it run", () => {
  const exited = (profile: string, profiles: Profile[]) => menuFacts("x", ctx({ infos: [info("x", false, profile)], profiles }));
  it("is not resumable when its shell profile was removed", () => {
    expect(exited("gone", [{ id: "pwsh" }] as Profile[]).resumable).toBe(false);
  });
  it("a custom command has no profile to lose", () => {
    expect(exited("custom", [{ id: "pwsh" }] as Profile[]).resumable).toBe(true);
  });
  it("an empty profile list is unknown, not removed", () => {
    expect(exited("gone", []).resumable).toBe(true);
  });
});

describe("setupOutput fact", () => {
  it("is true only when the row's setup note still has its tab", () => {
    expect(menuFacts("x", ctx()).setupOutput).toBe(false);
    expect(menuFacts("x", ctx({ rows: [row("x", false, "t-s")] })).setupOutput).toBe(true);
    expect(menuFacts("x", ctx({ rows: [{ id: "x", setupNote: { text: "Setup was closed before it finished." } } as RowModel] })).setupOutput).toBe(false);
  });
  it("leaves focus to the setup tab it selects", () => {
    expect(focusAfterMenu("setup-output", false)).toBeNull();
  });
});

describe("focusAfterMenu", () => {
  it("leaves focus to rename's box and the review sheet, which take it themselves", () => {
    expect(focusAfterMenu("rename", false)).toBeNull();
    expect(focusAfterMenu("review-task", false)).toBeNull();
  });
  it("puts focus back on the row after Resume, as Esc does", () => {
    expect(focusAfterMenu("resume", false)).toBe("row");
  });
  it("puts focus back on the row after Mark read and Mark unread, as after Mute: the item that had it is gone", () => {
    expect(focusAfterMenu("mark-read", false)).toBe("row");
    expect(focusAfterMenu("mark-unread", false)).toBe("row");
  });
  it("puts focus in the terminal after a Close that goes straight through", () => {
    expect(focusAfterMenu("close", false)).toBe("terminal");
  });
  it("leaves it to the close bar when Close needs the bar, which focuses Cancel itself", () => {
    expect(focusAfterMenu("close", true)).toBeNull();
  });
});

describe("Mode ▸ facts and focus", () => {
  it("an agent session offers Mode, a plain shell does not", () => {
    const agent = { ...info("x"), agent: "claude" } as SessionInfo;
    expect(menuFacts("x", ctx({ infos: [agent] })).agent).toBe(true);
    expect(menuFacts("x", ctx()).agent).toBe(false);
  });

  it("a recognised harness's tab offers no Mode, no Copy resume command and no Open in system terminal: it has no resume", () => {
    const grok = { ...info("x"), agent: "grok" } as SessionInfo;
    expect(menuFacts("x", ctx({ infos: [grok] })).agent).toBe(false);
  });

  it("a shell promoted to an agent by its foreground has no Mode", () => {
    const promoted = { ...info("x"), agent: null, foreground: { program: "claude", command_line: "claude", agent: "claude" } } as SessionInfo;
    expect(menuFacts("x", ctx({ infos: [promoted] })).agent).toBe(false);
  });
  it("the Mode item and a picked mode leave focus to the menu or the bar", () => {
    expect(focusAfterMenu("mode", false)).toBeNull();
    expect(focusAfterMenu("mode-plan", false)).toBeNull();
  });
  it("modeOfItem reads a mode from a menu item or palette command id", () => {
    expect(modeOfItem("mode-auto-edit")).toBe("auto-edit");
    expect(modeOfItem("mode-bypass")).toBe("bypass");
    expect(modeOfItem("mode")).toBeNull();
    expect(modeOfItem("mode-nope")).toBeNull();
    expect(modeOfItem("rename")).toBeNull();
  });
});

describe("Bookmark fact", () => {
  it("is true for a Claude Code tab only", () => {
    const claude = { ...info("x"), agent: "claude" } as SessionInfo;
    const codex = { ...info("x"), agent: "codex" } as SessionInfo;
    expect(menuFacts("x", ctx({ infos: [claude] })).bookmarkable).toBe(true);
    expect(menuFacts("x", ctx({ infos: [codex] })).bookmarkable).toBe(false);
    expect(menuFacts("x", ctx()).bookmarkable).toBe(false);
  });
  it("leaves focus on the row, where the menu was", () => {
    expect(focusAfterMenu("bookmark", false)).toBe("row");
  });
});

describe("menuFacts for an agent's modes", () => {
  const agentInfo = (mode: string) => ({ ...info("x"), agent: "cursor", harness: "cursor", mode }) as SessionInfo;
  it("Mode ▸ is left out when the agent offers no other mode", () => {
    expect(menuFacts("x", ctx({ infos: [agentInfo("manual")], offered: () => [] })).modeChangeable).toBe(false);
    expect(menuFacts("x", ctx({ infos: [agentInfo("manual")], offered: () => ["manual"] })).modeChangeable).toBe(false);
  });
  it("Mode ▸ stays when another mode is offered", () => {
    expect(menuFacts("x", ctx({ infos: [agentInfo("manual")], offered: () => ["manual", "plan"] })).modeChangeable).toBe(true);
  });
  it("Mode ▸ is left out of a launched tab whose harness has gone and its shell stays: a Restart would replace that shell (#413)", () => {
    const back = { ...agentInfo("manual"), harness: undefined } as SessionInfo;
    expect(menuFacts("x", ctx({ infos: [back], offered: () => ["manual", "plan"] })).modeChangeable).toBe(false);
  });
});

describe("runResumeItem", () => {
  const endpoint = { port: 9, token: "t", platform: "windows" } as Endpoint;
  const setup = () => {
    const api = {
      resumeCommand: vi.fn().mockResolvedValue({ ok: true, command: "cd x; claude --resume 1", form: "by_id" }),
      openOutside: vi.fn().mockResolvedValue({ ok: true }),
    };
    const announce = vi.fn();
    const write = vi.fn().mockResolvedValue(undefined);
    return { api, announce, write, deps: { endpoint, announce, write, api } };
  };
  it("open_outside_on_a_running_session_toasts and calls no API", async () => {
    const s = setup();
    await runResumeItem("open-outside", { tabId: "t1", running: true }, s.deps);
    expect(s.announce).toHaveBeenCalledWith("End the terminal first.");
    expect(s.api.openOutside).not.toHaveBeenCalled();
  });
  it("open-outside on an ended session asks the core and says so", async () => {
    const s = setup();
    await runResumeItem("open-outside", { tabId: "t1", running: false }, s.deps);
    expect(s.api.openOutside).toHaveBeenCalledWith(endpoint, "t1");
    expect(s.announce).toHaveBeenCalledWith("Opened in a system terminal.");
  });
  it("copy works on a running session: copies the command and toasts its form", async () => {
    const s = setup();
    await runResumeItem("copy-resume", { tabId: "t1", running: true }, s.deps);
    expect(s.write).toHaveBeenCalledWith("cd x; claude --resume 1");
    expect(s.announce).toHaveBeenCalledWith("Copied the resume command.");
  });
  it("a refused copy shows the core's reason and copies nothing", async () => {
    const s = setup();
    s.api.resumeCommand.mockResolvedValue({ ok: false, reason: "Codex has no resume command." });
    await runResumeItem("copy-resume", { tabId: "t1", running: false }, s.deps);
    expect(s.announce).toHaveBeenCalledWith("Codex has no resume command.");
    expect(s.write).not.toHaveBeenCalled();
  });
  it("a refused open shows the core's reason", async () => {
    const s = setup();
    s.api.openOutside.mockResolvedValue({ ok: false, reason: "Open in system terminal works on Windows only for now." });
    await runResumeItem("open-outside", { tabId: "t1", running: false }, s.deps);
    expect(s.announce).toHaveBeenCalledWith("Open in system terminal works on Windows only for now.");
  });
  it("a failed request is announced, not thrown", async () => {
    const s = setup();
    s.api.resumeCommand.mockRejectedValue(new Error("down"));
    await runResumeItem("copy-resume", { tabId: "t1", running: false }, s.deps);
    expect(s.announce).toHaveBeenCalledWith("Couldn't copy the resume command: down");
  });
});

describe("toastFor", () => {
  it("toastFor_maps_forms: by_id", () => expect(toastFor("by_id")).toBe("Copied the resume command."));
  it("toastFor_maps_forms: continue_last", () => expect(toastFor("continue_last")).toBe("Copied. It continues the last conversation in this folder."));
  it("toastFor_maps_forms: fresh", () => expect(toastFor("fresh")).toBe("Copied. It starts a new conversation: this one was never saved."));
});
