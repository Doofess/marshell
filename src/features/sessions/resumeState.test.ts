import { describe, expect, it } from "vitest";
import { GLYPHS } from "../../components/StatusGlyph/glyphs";
import type { LiveStatus } from "../../generated/LiveStatus";
import type { Profile } from "../../generated/Profile";
import type { ResumePlan } from "../../generated/ResumePlan";
import type { SessionInfo } from "../../generated/SessionInfo";
import type { RowModel } from "../sidebar/types";
import { holdsResume, offersLiveResume, offersModeChange, offersResume, planHarness, resumeBarFor, resumeDisabledReason, resumeStepOf, sessionRunning } from "./resumeState";
import { toRow } from "./toRow";

const profile = (id: string) => ({ id }) as Profile;
const info = (patch: Partial<SessionInfo> = {}): SessionInfo => ({
  tab_id: "t1",
  name: "Claude Code",
  agent: "claude",
  harness: "claude",
  profile_id: "pwsh",
  cwd: "C:\\dev\\my-app",
  project: "C:\\dev\\my-app",
  subfolder: "",
  mode: null,
  state: { kind: "running" },
  command: { kind: "unknown" },
  paused: false,
  elevated: false,
  foreground: null,
  live: null,
  activity: null,
  status_note: null,
  muted: false,
  attention: null,
  stuck: null,
  ...patch,
});

describe("offersResume", () => {
  it.each<SessionInfo["state"]>([{ kind: "exited", code: 0 }, { kind: "ended" }])("offers Resume when the process is $kind", (state) => {
    const session = info({ state });
    expect(offersResume(toRow(session, []), session)).toBe(true);
  });
  it("hides Resume when the agent ended but its shell is still running", () => {
    const session = info({ live: { state: "ended", phrase: "Ended", since_ms: 0, recap: null } as LiveStatus });
    const row = toRow(session, []);
    expect(row.status).toBe("ended");
    expect(offersResume(row, session)).toBe(false);
    expect(offersResume(row, { ...session, state: { kind: "exited", code: 0 } })).toBe(true);
  });
  it("keeps Resume for an ended row whose info is unavailable", () => {
    expect(offersResume(toRow(info({ state: { kind: "ended" } }), []), undefined)).toBe(true);
  });
  it.each((Object.keys(GLYPHS) as RowModel["status"][]).filter((status) => status !== "ended"))("never offers Resume for status %s, whatever the process state", (status) => {
    const row = { ...toRow(info(), []), status };
    for (const session of [info(), info({ state: { kind: "exited", code: 0 } }), info({ state: { kind: "ended" } }), undefined]) {
      expect(offersResume(row, session)).toBe(false);
    }
  });
});

describe("offersLiveResume", () => {
  // The launched harness has returned to its shell: the core clears `harness` while the shell stays.
  const exited = info({ harness: undefined });

  it("offers Resume on a live tab whose launched harness exited", () => {
    expect(offersLiveResume(exited)).toBe(true);
    expect(offersLiveResume(info({ harness: undefined, elevated: true }))).toBe(true);
  });
  it("offers none while a harness runs in the tab, the launched one or another", () => {
    expect(offersLiveResume(info())).toBe(false);
    expect(offersLiveResume(info({ harness: "codex" }))).toBe(false);
  });
  it("offers none on a shell tab, or on a tab that is not running, which is the stopped tab's bar", () => {
    expect(offersLiveResume(info({ agent: null, harness: undefined }))).toBe(false);
    expect(offersLiveResume(info({ harness: undefined, state: { kind: "exited", code: 0 } }))).toBe(false);
    expect(offersLiveResume(info({ harness: undefined, state: { kind: "ended" } }))).toBe(false);
    expect(offersLiveResume(undefined)).toBe(false);
  });
  it.each(["copilot", "cursor", "opencode", "grok", "qwen"])("offers a recognised harness (%s) no resume", (agent) => {
    expect(offersLiveResume(info({ agent, harness: undefined }))).toBe(false);
  });
});

describe("resumeStepOf", () => {
  const harness: ResumePlan = { start: { kind: "harness", harness: "claude", command: "claude --resume a1", form: "by_id" } };
  const shell: ResumePlan = { start: { kind: "shell", profile: "PowerShell 7" } };
  const types: ResumePlan = { start: { kind: "types", harness: "claude", line: "claude --resume a1" } };
  const stopped = info({ state: { kind: "ended" } });
  const live = info({ harness: undefined });

  it("starts a stopped tab again, whatever the plan starts", () => {
    expect(resumeStepOf(stopped, harness)).toBe("resume");
    expect(resumeStepOf(stopped, shell)).toBe("resume");
    expect(resumeStepOf(info({ state: { kind: "exited", code: 1 } }), harness)).toBe("resume");
  });
  it("on a live tab types a `types` plan and restarts a `harness` one, and does nothing with a shell one", () => {
    expect(resumeStepOf(live, types)).toBe("type");
    expect(resumeStepOf(live, harness)).toBe("restart");
    expect(resumeStepOf(live, shell)).toBeUndefined();
  });
  it("names the harness a plan starts or types, and none for a shell", () => {
    expect(planHarness(harness)).toBe("claude");
    expect(planHarness(types)).toBe("claude");
    expect(planHarness(shell)).toBeNull();
  });
});

describe("resumeBarFor", () => {
  const stopped = info({ state: { kind: "ended" } });
  const exited = info({ harness: undefined });
  const row = toRow(info(), []);
  it("gives a stopped tab's row its bar, and a live one's whose harness exited, and no other", () => {
    expect(resumeBarFor(toRow(stopped, []), stopped, undefined)).toEqual({ bar: toRow(stopped, []), live: false });
    expect(resumeBarFor(row, exited, undefined)).toEqual({ bar: row, live: true });
    expect(resumeBarFor(row, info(), undefined)).toBeUndefined();
    expect(resumeBarFor(row, info({ agent: "aider", harness: undefined }), undefined)).toBeUndefined();
  });
  it("keeps the held row while Resume is out, though the tab already reads as a live shell", () => {
    const held = toRow(stopped, []);
    expect(resumeBarFor(row, exited, held)).toEqual({ bar: held, live: false });
  });
});

describe("offersModeChange", () => {
  it("hides Mode only while the ended agent's shell still runs", () => {
    const session = info({ live: { state: "ended", phrase: "Ended", since_ms: 0, recap: null } as LiveStatus });
    const row = toRow(session, []);
    expect(row.status).toBe("ended");
    expect(offersModeChange(row, session)).toBe(false);
    for (const state of [{ kind: "exited", code: 0 }, { kind: "ended" }] as const) {
      expect(offersModeChange(row, { ...session, state })).toBe(true);
    }
    expect(offersModeChange(row, undefined)).toBe(true);
  });
  it.each((Object.keys(GLYPHS) as RowModel["status"][]).filter((status) => status !== "ended"))("keeps Mode for status %s, whatever the process state", (status) => {
    const row = { ...toRow(info(), []), status };
    for (const session of [info(), info({ state: { kind: "exited", code: 0 } }), info({ state: { kind: "ended" } }), undefined]) {
      expect(offersModeChange(row, session)).toBe(true);
    }
  });
  it("hides Mode on a launched tab whose harness has gone while its shell runs: Restart would replace that shell (#413)", () => {
    const shellRow = info({ harness: undefined });
    expect(toRow(shellRow, [])).toMatchObject({ agent: "program", status: "idle" });
    expect(offersModeChange(toRow(shellRow, []), shellRow)).toBe(false);
    // Another harness took the launched one's place: its mode is not the one Restart would set.
    const taken = info({ harness: "codex" });
    expect(offersModeChange(toRow(taken, []), taken)).toBe(false);
    // Not running, nothing is replaced; and a shell tab that never was an agent has no Mode to offer, but nothing to protect either.
    const stopped = info({ harness: undefined, state: { kind: "exited", code: 0 } });
    expect(offersModeChange(toRow(stopped, []), stopped)).toBe(true);
    const plain = info({ agent: null, harness: undefined });
    expect(offersModeChange(toRow(plain, []), plain)).toBe(true);
  });
});

describe("resumeDisabledReason", () => {
  it("names a profile that is missing from a loaded list", () => {
    expect(resumeDisabledReason("gone", [profile("pwsh")])).toBe("Its shell profile was removed.");
  });
  it("is silent for a profile that is in the list", () => {
    expect(resumeDisabledReason("pwsh", [profile("pwsh")])).toBeUndefined();
  });
  it("treats an empty list as unknown: a failed fetch is not a removed profile", () => {
    expect(resumeDisabledReason("pwsh", [])).toBeUndefined();
  });
});

describe("holdsResume", () => {
  const pressed = "Ended last time";
  it("holds while the request is out, whatever the live state says", () => {
    expect(holdsResume(pressed, pressed, "pending")).toBe(true);
    expect(holdsResume(pressed, "live", "pending")).toBe(true);
  });
  it("the ok response before the Running frame keeps holding, so a second press finds the strip", () => {
    expect(holdsResume(pressed, pressed, "ok")).toBe(true);
  });
  it("the ok response after the Running frame lets the live row decide", () => {
    expect(holdsResume(pressed, "live", "ok")).toBe(false);
  });
  it("a refusal drops the hold at once, and a rollback frame after it changes nothing", () => {
    expect(holdsResume(pressed, "live", "refused")).toBe(false);
    expect(holdsResume(pressed, pressed, "refused")).toBe(false);
  });
});

describe("sessionRunning", () => {
  const live = (state: LiveStatus["state"]) => ({ state, phrase: "", since_ms: 0, recap: null }) as LiveStatus;
  it("follows the process, except for an agent that has ended", () => {
    expect(sessionRunning(info())).toBe(true);
    expect(sessionRunning(info({ live: live("idle") }))).toBe(true);
    expect(sessionRunning(info({ live: live("ended") }))).toBe(false);
    expect(sessionRunning(info({ agent: null, live: live("ended") }))).toBe(true);
    expect(sessionRunning(info({ state: { kind: "exited", code: 0 } }))).toBe(false);
    expect(sessionRunning(info({ state: { kind: "ended" } }))).toBe(false);
  });
});
