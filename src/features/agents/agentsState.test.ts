import { describe, expect, it, vi } from "vitest";
import type { AgentSetup } from "../../generated/AgentSetup";
import { actions, consentProps, consentQueue, DEFAULT_WANT, hooksOffNotice, hooksUndoFailed, hooksUndoLine, hooksUndone, hooksUndoRefused, installRequest, liveStatusOn, rowSetupStart, setupLine, setupWant, startsOpen } from "./agentsState";
import type { ConfigPreview } from "../../generated/ConfigPreview";
import type { FilePreview } from "../../generated/FilePreview";
import { AGY_SETUP, CODEX_SETUP, PREVIEW, SETUP } from "./fixtures";

const s = (patch: Partial<AgentSetup>): AgentSetup => ({ ...SETUP, ...patch });

describe("installRequest for a distro", () => {
  it("sends the distro and no skill, and sends neither key's value otherwise", () => {
    expect(installRequest(DEFAULT_WANT, "claude", "Ubuntu")).toEqual({ status: true, statusline: true, approve: true, skill: false, distro: "Ubuntu" });
    expect(installRequest(DEFAULT_WANT, "claude")).toEqual({ status: true, statusline: true, approve: true, skill: true });
  });
});

describe("setupLine", () => {
  it("says each state in the plan's words", () => {
    expect(setupLine(s({ hooks: "none" }))).toBe("Not set up. Terminals show limited status.");
    expect(setupLine(s({ hooks: "installed" }))).toBe("Hooks on in C:/h/.claude/settings.json. New terminals report status.");
    expect(setupLine(s({ hooks: "partial" }))).toBe("Some hooks are missing in C:/h/.claude/settings.json. Set up again to repair them.");
    expect(setupLine(s({ hooks: "orphaned" }))).toBe(
      "Marshell's hooks are in C:/h/.claude/settings.json, but the bridge at C:/m/bin/marshell-hook.exe is missing, so Claude Code reports a failing hook each time one fires. Turn the hooks off, or set up again.",
    );
  });
  it("gives the consent headline for a file that does not parse", () => {
    expect(setupLine(s({ settings_state: "unparsable", parse_error: { line: 4, message: "x" } }))).toBe("C:/h/.claude/settings.json does not parse (line 4), so Marshell will not edit it.");
  });
  it("says when Claude Code was not found", () => {
    expect(setupLine(s({ found: false }))).toBe("Claude Code was not found on this computer.");
  });
  it("says when Marshell's hooks outlive the CLI, naming the hooks file", () => {
    expect(setupLine(s({ found: false, hooks: "installed" }))).toBe(
      "Claude Code was not found on this computer, but Marshell's hooks are still in C:/h/.claude/settings.json. Turn them off to remove them.",
    );
    expect(setupLine(s({ found: false, hooks: "partial", hooks_path: "C:/h/.gemini/config/hooks.json" }))).toBe(
      "Claude Code was not found on this computer, but Marshell's hooks are still in C:/h/.gemini/config/hooks.json. Turn them off to remove them.",
    );
  });
});

describe("actions", () => {
  it("offers what each state allows", () => {
    expect(actions(s({ hooks: "none" }))).toEqual(["setup"]);
    expect(actions(s({ hooks: "installed", approve_installed: true }))).toEqual(["hooksOff"]);
    expect(actions(s({ hooks: "partial" }))).toEqual(["setup", "hooksOff"]);
    expect(actions(s({ hooks: "orphaned" }))).toEqual(["setup", "hooksOff"]);
  });
  it("offers nothing when Claude Code is not found or its file does not parse", () => {
    expect(actions(s({ found: false }))).toEqual([]);
    expect(actions(s({ settings_state: "unparsable" }))).toEqual([]);
  });
  it("offers only Hooks off while Marshell's hooks outlive the CLI (#62)", () => {
    for (const hooks of ["installed", "partial", "orphaned"] as const) expect(actions(s({ found: false, hooks }))).toEqual(["hooksOff"]);
    expect(actions(s({ found: false, hooks: "installed", settings_state: "unparsable" }))).toEqual([]);
  });
});

describe("hooksOffNotice", () => {
  it("adds the status line sentence only when it was left", () => {
    expect(hooksOffNotice(false)).toBe("Hooks off. Terminals started from now show limited status.");
    expect(hooksOffNotice(true)).toBe("Hooks off. Terminals started from now show limited status. Your status line was changed since setup, so it was left as it is.");
  });
});

describe("consentProps for a preview that cannot be applied", () => {
  const withFiles = (files: Array<{ path: string; status: FilePreview["status"] }>, can_apply: boolean): ConfigPreview => ({
    ...PREVIEW,
    can_apply,
    files: files.map((f) => ({ ...PREVIEW.files[0]!, diff: "", ...f })),
  });
  const flow = (preview: ConfigPreview) => ({ preview, open: false, busy: false });
  it("names the first refused file and offers no Allow", () => {
    const p = consentProps(SETUP, flow(withFiles([{ path: "C:/x/a.json", status: { kind: "refused", reason: "tooLarge", detail: "it is over 1 MB" } }, { path: "C:/h/.claude/settings.json", status: { kind: "changes" } }], false)));
    expect(p.scenario.plan.headline).toBe("Marshell will not edit C:/x/a.json: it is over 1 MB");
    expect(p.allow).toBe(false);
    expect(p.done).toBe(false);
  });
  it("says it is already set up when nothing changes, and turns Skip into Done", () => {
    const installed = s({ hooks: "installed" });
    const p = consentProps(installed, flow(withFiles([{ path: "C:/h/.claude/settings.json", status: { kind: "noChange" } }], false)));
    expect(p.scenario.plan.headline).toBe("Already set up. Nothing in C:/h/.claude/settings.json changes.");
    expect(p.allow).toBe(false);
    expect(p.done).toBe(true);
    expect(consentProps(installed, flow(withFiles([], false))).done).toBe(true);
  });
  it("keeps Skip and says nothing will change on a fresh setup with every switch off", () => {
    const p = consentProps(SETUP, { ...flow(withFiles([], false)), want: { status: false, statusline: false, approve: false, skill: false } });
    expect(p.scenario.plan.headline).toBe("Nothing will change: status is off.");
    expect(p.done).toBe(false);
    expect(p.allow).toBe(false);
  });
  it("offers Allow for a preview that can apply", () => {
    const p = consentProps(SETUP, flow(PREVIEW));
    expect(p.allow).toBe(true);
    expect(p.done).toBe(false);
    expect(p.scenario.plan.headline).toBeUndefined();
  });
  // Set up again on a Partial install changes only what is missing or wrong, so the whole install's count would mislead.
  it("calls Set up again on a Partial install a repair, not the whole install", () => {
    const p = consentProps(s({ hooks: "partial" }), flow(PREVIEW));
    expect(p.scenario.plan.headline).toBe("Repair the hook entries Marshell added in C:/h/.claude/settings.json.");
    expect(p.allow).toBe(true);
  });
  it("offers no Allow without a preview", () => {
    expect(consentProps(SETUP, { preview: null, open: false, busy: false }).allow).toBe(false);
  });
});

describe("consentProps", () => {
  it("builds the card's input from the core's setup and preview", () => {
    const p = consentProps(SETUP, { preview: PREVIEW, open: true, busy: false });
    expect(p.scenario.detection.configPath).toBe("C:/h/.claude/settings.json");
    expect(p.scenario.plan.diff).toContain('"hooks": {}');
    expect(p.scenario.plan.backupPath).toBe("C:/m/snapshots");
    expect(p.scenario.plan.chainPath).toBe("C:/m/agents/claude/statusline-chain.json");
    expect(p.offer).toEqual(["status", "approve", "statusline", "skill"]);
    expect(p.on).toEqual({ status: true, approve: true, statusline: true, skill: true });
  });
  it("never describes a refused file as about to change", () => {
    const p = consentProps(SETUP, { preview: null, open: false, busy: false, error: "hooks is not an object" });
    expect(p.error).toBe("hooks is not an object");
    expect(p.scenario.plan.headline).toBe("Marshell will not edit C:/h/.claude/settings.json, so nothing will change.");
    expect(p.scenario.plan.diff).toBe("");
  });
});

describe("the switches the person sets", () => {
  it("starts an upgrade with only approval requested", () => {
    expect(setupWant(s({ hooks: "installed", approve_installed: false, skill: "none" }))).toEqual({ status: false, statusline: false, approve: true, skill: true });
    expect(installRequest(setupWant(s({ hooks: "installed", approve_installed: false, skill: "none" })))).toEqual({ status: false, statusline: false, approve: true, skill: true });
    expect(setupWant(SETUP)).toEqual(DEFAULT_WANT);
    expect(setupWant(s({ skill: "installed" }))).toEqual({ ...DEFAULT_WANT, skill: false });
    expect(setupWant(s({ hooks: "installed", skill: "installed" })).skill).toBe(false);
    expect(setupWant(s({ hooks: "installed", skill: "edited" })).skill).toBe(true);
    // A skill Marshell can't touch is never asked for.
    expect(setupWant(s({ skill: "unavailable", skill_problem: "No." })).skill).toBe(false);
    expect(setupWant(s({ hooks: "installed", skill: "unavailable" })).skill).toBe(false);
  });
  it("carries the skill problem to the consent card and offers no diff, undo or sentence for it", () => {
    const p = consentProps(s({ skill: "unavailable", skill_problem: "Marshell will not edit X: No." }), { preview: PREVIEW, open: false, busy: false });
    expect(p.scenario.detection.skill).toBe("unavailable");
    expect(p.scenario.detection.skillProblem).toBe("Marshell will not edit X: No.");
    expect(p.on.skill).toBe(false);
    expect(p.scenario.plan.removal).not.toContain("skill");
    expect(startsOpen({ ...DEFAULT_WANT, skill: true }, "unavailable")).toBe(false);
  });
  it("sends the approval switch in the hook plan request", () => {
    expect(installRequest({ ...DEFAULT_WANT, approve: true, skill: false }).approve).toBe(true);
    expect(installRequest({ ...DEFAULT_WANT, approve: false, skill: false }).approve).toBe(false);
  });
  it("offers only approval for an existing status install", () => {
    const p = consentProps(s({ hooks: "installed", approve_installed: false }), {
      preview: PREVIEW, open: true, busy: false,
      want: { status: false, statusline: false, approve: true, skill: false },
    });
    expect(p.offer).toEqual(["approve", "skill"]);
    expect(p.on).toEqual({ status: false, statusline: false, approve: true, skill: false });
    expect(p.scenario.plan.diff).toContain('"hooks": {}');
  });
  it("start with status and the status line on", () => {
    expect(installRequest(DEFAULT_WANT)).toEqual({ status: true, statusline: true, approve: true, skill: true });
  });
  it("send statusline:false when that switch is off, so the status line is never touched", () => {
    expect(installRequest({ status: true, statusline: false, approve: false, skill: false })).toEqual({ status: true, statusline: false, approve: false, skill: false });
  });
  it("never ask for the status line when status is off", () => {
    expect(installRequest({ status: false, statusline: true, approve: false, skill: false })).toEqual({ status: false, statusline: false, approve: false, skill: false });
  });
  it("show the card's switches as the person set them", () => {
    const p = consentProps(SETUP, { preview: PREVIEW, open: false, busy: false, want: { status: true, statusline: false, approve: false, skill: false } });
    expect(p.on).toEqual({ status: true, approve: false, statusline: false, skill: false });
    expect(p.scenario.plan.headline).toBeUndefined();
    expect(p.scenario.plan.chainPath).toBe("C:/m/agents/claude/statusline-chain.json");
  });
  it("wait for a preview when both capabilities are off", () => {
    const p = consentProps(SETUP, { preview: null, open: false, busy: false, want: { status: false, statusline: true, approve: false, skill: false } });
    expect(p.on.status).toBe(false);
    expect(p.scenario.plan.headline).toBe("Checking C:/h/.claude/settings.json…");
  });
});

describe("rowSetupStart", () => {
  it("opens the setup of the agent whose row was clicked", () => {
    expect(rowSetupStart("codex")).toEqual({ setup: "codex" });
    expect(rowSetupStart("claude")).toEqual({ setup: "claude" });
  });
});

describe("liveStatusOn", () => {
  it("is on unless the agent is in status_off", () => {
    expect(liveStatusOn([], "claude")).toBe(true);
    expect(liveStatusOn(["codex"], "claude")).toBe(true);
    expect(liveStatusOn(["codex", "claude"], "claude")).toBe(false);
  });
});

describe("Codex", () => {
  const flow = { preview: PREVIEW, open: false, busy: false };
  it("consentProps for Codex asks for trust, names Codex and offers no status line", () => {
    const p = consentProps(CODEX_SETUP, flow);
    expect(p.scenario.detection.cli).toBe("codex");
    expect(p.scenario.plan.cli).toBe("codex");
    expect(p.scenario.plan.needsTrust).toBe(true);
    expect(p.scenario.plan.configPath).toBe("C:/h/.codex/hooks.json");
    expect(p.offer).toEqual(["status", "approve", "skill"]);
    expect(p.on.statusline).toBe(false);
    expect(p.scenario.plan.removal).toBe("Marshell removes the hook entries it added and removes the marshell skill it added; the rest of the file stays as it is.");
    expect(consentProps(SETUP, flow).scenario.plan.needsTrust).toBe(false);
  });
  it("an installed Codex offers approval only", () => {
    expect(consentProps({ ...CODEX_SETUP, hooks: "installed" }, flow).offer).toEqual(["approve", "skill"]);
  });
  it("a repair names Codex's hooks.json, which the core sends as its settings file", () => {
    const preview = { ...PREVIEW, files: [{ ...PREVIEW.files[0]!, path: "C:/h/.codex/hooks.json" }] };
    expect(consentProps({ ...CODEX_SETUP, hooks: "partial" }, { ...flow, preview }).scenario.plan.headline).toBe("Repair the hook entries Marshell added in C:/h/.codex/hooks.json.");
  });
  it("installRequest never asks Codex for a status line", () => {
    expect(installRequest(DEFAULT_WANT, "codex")).toEqual({ status: true, statusline: false, approve: true, skill: true });
    expect(installRequest(DEFAULT_WANT)).toEqual({ status: true, statusline: true, approve: true, skill: true });
  });
  it("setupLine names Codex", () => {
    expect(setupLine(CODEX_SETUP)).toBe("Not set up. Terminals show limited status.");
    expect(setupLine({ ...CODEX_SETUP, found: false })).toBe("Codex was not found on this computer.");
    expect(setupLine({ ...CODEX_SETUP, hooks: "orphaned" })).toContain("so Codex reports a failing hook each time one fires");
  });
  it("setupLine claims status for Codex only once the hooks are trusted", () => {
    const on = { ...CODEX_SETUP, hooks: "installed" as const };
    const path = on.settings_path;
    expect(setupLine({ ...on, trust: "trusted" })).toBe(`Hooks on in ${path}. New terminals report status.`);
    expect(setupLine(on)).toBe(`Hooks on in ${path}. New terminals report status.`);
    expect(setupLine({ ...on, trust: "untrusted" })).toBe(`Hooks on in ${path}. New terminals report status once Codex trusts them.`);
    expect(setupLine({ ...on, trust: "changed" })).toBe(`Hooks on in ${path}. New terminals report status once Codex trusts them.`);
  });
  it("onboarding offers one card per found agent with hooks, Claude first", () => {
    expect(consentQueue([SETUP, CODEX_SETUP]).map((x) => x.agent)).toEqual(["claude", "codex"]);
    expect(consentQueue([SETUP, { ...CODEX_SETUP, found: false }]).map((x) => x.agent)).toEqual(["claude"]);
    expect(consentQueue([{ ...SETUP, found: false }, CODEX_SETUP]).map((x) => x.agent)).toEqual(["codex"]);
    expect(consentQueue([{ ...SETUP, hooks: "installed", approve_installed: true }, CODEX_SETUP]).map((x) => x.agent)).toEqual(["codex"]);
  });
});

describe("Antigravity", () => {
  const flow = { preview: PREVIEW, open: false, busy: false };
  it("onboarding_offers_antigravity_when_agy_is_found: its card comes after Claude's and Codex's, and only when it is found", () => {
    expect(consentQueue([SETUP, CODEX_SETUP, AGY_SETUP]).map((x) => x.agent)).toEqual(["claude", "codex", "antigravity"]);
    expect(consentQueue([SETUP, { ...AGY_SETUP, found: false }]).map((x) => x.agent)).toEqual(["claude"]);
    expect(consentQueue([{ ...AGY_SETUP, settings_state: "unparsable" }])).toEqual([]);
  });
  it("consentProps names both files, offers all three switches and no hand-over, and asks for no trust", () => {
    const p = consentProps({ ...AGY_SETUP, skips_all: "dangerouslySkipPermissions" }, flow);
    expect(p.scenario.detection.cli).toBe("antigravity");
    // hooks.json is new unless the preview read one (a file with a hash before).
    expect(p.scenario.detection.hooks).toEqual({ path: "C:/h/.gemini/config/hooks.json", exists: false });
    const existing = { ...PREVIEW, files: [{ ...PREVIEW.files[0]!, path: "C:/h/.gemini/config/hooks.json" }] };
    expect(consentProps(AGY_SETUP, { ...flow, preview: existing }).scenario.detection.hooks?.exists).toBe(true);
    expect(p.scenario.detection.skipsAll).toEqual({ setting: "dangerouslySkipPermissions" });
    expect(p.scenario.plan.configPath).toBe("C:/h/.gemini/antigravity-cli/settings.json");
    expect(p.scenario.plan.needsTrust).toBe(false);
    expect(p.offer).toEqual(["status", "approve", "statusline", "skill"]);
    expect(consentProps(AGY_SETUP, { preview: null, open: false, busy: true }).scenario.detection.hooks?.exists).toBe(false);
  });
  it("installRequest asks Antigravity for a status line like Claude Code", () => {
    expect(installRequest(DEFAULT_WANT, "antigravity")).toEqual({ status: true, statusline: true, approve: true, skill: true });
  });
  it("setupLine names hooks.json, not settings.json, for the hooks", () => {
    const on = { ...AGY_SETUP, hooks: "installed" as const };
    expect(setupLine(on)).toBe("Hooks on in C:/h/.gemini/config/hooks.json. New terminals report status.");
    expect(setupLine({ ...on, hooks: "partial" })).toContain("Some hooks are missing in C:/h/.gemini/config/hooks.json.");
    expect(setupLine({ ...on, hooks: "orphaned" })).toContain("Marshell's hooks are in C:/h/.gemini/config/hooks.json");
  });
  it("setupLine says orphaned hooks stop every Antigravity tool call", () => {
    // agy blocks a tool call whose PreToolUse command can't start (6d research, A3), outside Marshell too.
    expect(setupLine({ ...AGY_SETUP, hooks: "orphaned" })).toBe(
      "Marshell's hooks are in C:/h/.gemini/config/hooks.json, but the bridge at C:/m/bin/marshell-hook.exe is missing, so Antigravity CLI blocks every tool call, outside Marshell too. Turn the hooks off, or set up again.",
    );
  });
  const previewOf = (path: string): ConfigPreview => ({ ...PREVIEW, files: [{ ...PREVIEW.files[0]!, path }] });
  it("a repair names hooks.json, the file whose hook entries change (#537)", () => {
    const p = consentProps({ ...AGY_SETUP, hooks: "partial" }, { ...flow, preview: previewOf("C:/h/.gemini/config/hooks.json") });
    expect(p.scenario.plan.headline).toBe("Repair the hook entries Marshell added in C:/h/.gemini/config/hooks.json.");
  });
  // The hooks can be exact while Marshell's status line is stale: the core reports that as partial too, and changes settings.json only.
  it("a repair that changes only settings.json names settings.json", () => {
    const p = consentProps({ ...AGY_SETUP, hooks: "partial" }, { ...flow, preview: previewOf("C:/h/.gemini/antigravity-cli/settings.json") });
    expect(p.scenario.plan.headline).toBe("Repair the hook entries Marshell added in C:/h/.gemini/antigravity-cli/settings.json.");
  });
  it("already set up names hooks.json, the only file a rerun on installed hooks could change (#537)", () => {
    const p = consentProps({ ...AGY_SETUP, hooks: "installed" }, { ...flow, preview: { ...PREVIEW, files: [], can_apply: false } });
    expect(p.scenario.plan.headline).toBe("Already set up. Nothing in C:/h/.gemini/config/hooks.json changes.");
  });
  it("rowSetupStart opens Antigravity's setup", () => {
    expect(rowSetupStart("antigravity")).toEqual({ setup: "antigravity" });
  });
});

describe("the skill in the consent card", () => {
  const flow = { preview: PREVIEW, open: false, busy: false };
  it("undoes an update by putting the earlier skill back, and says nothing for an installed one", () => {
    expect(consentProps({ ...SETUP, skill: "edited" }, flow).scenario.plan.removal).toContain("puts the earlier marshell skill back");
    expect(consentProps({ ...SETUP, skill: "installed" }, flow).scenario.plan.removal).not.toContain("skill");
  });
  it("opens the diff first only for an edited skill that is switched on", () => {
    expect(startsOpen({ ...DEFAULT_WANT, skill: true }, "edited")).toBe(true);
    expect(startsOpen({ ...DEFAULT_WANT, skill: false }, "edited")).toBe(false);
    expect(startsOpen({ ...DEFAULT_WANT, skill: true }, "none")).toBe(false);
  });
});

describe("Copilot CLI, a recognised harness since #359", () => {
  it("a session row's set up link never opens a Copilot setup", () => {
    expect(rowSetupStart("copilot")).toEqual({ setup: "claude" });
  });
  it("installed hooks with the approve hook missing offer Set up again", () => {
    expect(actions({ ...AGY_SETUP, hooks: "installed", approve_installed: false })).toEqual(["setup", "hooksOff"]);
  });
});

describe("the Hooks off undo copy", () => {
  it("hooksUndoLine names where, and adds the status line sentence only when it was left", () => {
    expect(hooksUndoLine("Codex", false)).toBe("Hooks off for Codex. Terminals started from now show limited status.");
    expect(hooksUndoLine("Claude Code in Ubuntu", false)).toBe("Hooks off for Claude Code in Ubuntu. Terminals started from now show limited status.");
    expect(hooksUndoLine("Claude Code", true)).toBe("Hooks off for Claude Code. Terminals started from now show limited status. Your status line was changed since setup, so it was left as it is.");
    expect(hooksUndoLine("Claude Code in Ubuntu", true)).toBe(
      "Hooks off for Claude Code in Ubuntu. Terminals started from now show limited status. Your status line was changed since setup, so it was left as it is.",
    );
  });
  it("hooksUndone says the hooks are back", () => {
    expect(hooksUndone("Codex")).toBe("Hooks are back for Codex, as they were before Hooks off.");
    expect(hooksUndone("Claude Code in Ubuntu")).toBe("Hooks are back for Claude Code in Ubuntu, as they were before Hooks off.");
  });
  it("hooksUndoRefused names the files, and says a file when none is named", () => {
    expect(hooksUndoRefused([])).toBe("Nothing was undone: a file changed since Hooks off, so undo would overwrite it.");
    expect(hooksUndoRefused(["C:/h/.claude/settings.json"])).toBe("Nothing was undone: C:/h/.claude/settings.json changed since Hooks off, so undo would overwrite it.");
    expect(hooksUndoRefused(["C:/a.json", "C:/b.json"])).toBe("Nothing was undone: C:/a.json and C:/b.json changed since Hooks off, so undo would overwrite them.");
    expect(hooksUndoRefused(["C:/a.json", "C:/b.json", "C:/c.json"])).toBe("Nothing was undone: C:/a.json, C:/b.json and C:/c.json changed since Hooks off, so undo would overwrite them.");
  });
  it("hooksUndoFailed gives the message", () => {
    expect(hooksUndoFailed("boom")).toBe("Couldn't undo Hooks off: boom");
  });
});
