import { describe, expect, it } from "vitest";
import { GLYPHS } from "../../components/StatusGlyph/glyphs";
import type { LiveStatus } from "../../generated/LiveStatus";
import type { Profile } from "../../generated/Profile";
import type { ResumePlan } from "../../generated/ResumePlan";
import type { SessionInfo } from "../../generated/SessionInfo";
import type { RowModel } from "../sidebar/types";
import { holdsResume, offersModeChange, offersResume, planHarness, resumeBarFor, resumeDisabledReason, sessionRunning } from "./resumeState";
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

describe("planHarness", () => {
  it("names the harness a plan starts, and none for a shell", () => {
    const harness: ResumePlan = { start: { kind: "harness", harness: "claude", command: "claude --resume a1", form: "by_id" } };
    expect(planHarness(harness)).toBe("claude");
    expect(planHarness({ start: { kind: "shell", profile: "PowerShell 7" } })).toBeNull();
  });
});

describe("resumeBarFor", () => {
  const stopped = info({ state: { kind: "ended" } });
  // The launched harness has returned to its shell: the core clears `harness` while the shell stays.
  const back = info({ harness: undefined });
  const row = toRow(info(), []);
  it("gives a stopped tab's row its bar", () => {
    expect(resumeBarFor(toRow(stopped, []), stopped, undefined)).toEqual(toRow(stopped, []));
    const exited = info({ state: { kind: "exited", code: 1 } });
    expect(resumeBarFor(toRow(exited, []), exited, undefined)).toEqual(toRow(exited, []));
  });
  it.each(["claude", "my-cli", "aider", null])("gives a tab whose shell runs no bar, its launched harness gone (%s, #606)", (agent) => {
    const session = info({ agent, harness: undefined });
    expect(resumeBarFor(toRow(session, []), session, undefined)).toBeUndefined();
    expect(resumeBarFor(toRow({ ...session, elevated: true }, []), { ...session, elevated: true }, undefined)).toBeUndefined();
  });
  it("gives a running harness's tab no bar", () => {
    expect(resumeBarFor(row, info(), undefined)).toBeUndefined();
  });
  it("keeps the held row while Resume is out, though the tab already reads as a live shell", () => {
    const held = toRow(stopped, []);
    expect(resumeBarFor(row, back, held)).toEqual(held);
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
