import { describe, expect, it } from "vitest";
import type { SessionInfo } from "../../generated/SessionInfo";
import { copiesOnlyOf, currentDirOf, placeKeyOf, placeMoved, scriptsDirOf, sshNameOf, typedAgentOf } from "./place";

const info = (patch: Partial<SessionInfo> = {}): SessionInfo =>
  ({ tab_id: "t1", name: "one", agent: null, profile_id: "p", cwd: "C:\\dev\\app", project: "C:\\dev\\app", subfolder: "", state: { kind: "running" }, ...patch }) as unknown as SessionInfo;

describe("currentDirOf", () => {
  it("is the current directory the core reports, exactly as reported", () => {
    expect(currentDirOf(info({ current_dir: "/mnt/c/dev/app" }))).toBe("/mnt/c/dev/app");
  });
  it("is the launch directory while the core has none, and for a core from before it", () => {
    expect(currentDirOf(info())).toBe("C:\\dev\\app");
    expect(currentDirOf(info({ current_dir: "" }))).toBe("C:\\dev\\app");
  });
});

describe("sshNameOf", () => {
  it("names user@host, the host alone, or says another machine", () => {
    expect(sshNameOf({ target: { user: "me", host: "box" } })).toBe("me@box");
    expect(sshNameOf({ target: { host: "box" } })).toBe("box");
    expect(sshNameOf({})).toBe("another machine");
  });
});

describe("placeKeyOf", () => {
  it("changes when the current directory changes, and only then", () => {
    const a = placeKeyOf(info({ current_dir: "C:\\dev\\app" }));
    expect(placeKeyOf(info({ current_dir: "C:\\dev\\app", name: "renamed", state: { kind: "running" } }))).toBe(a);
    expect(placeKeyOf(info({ current_dir: "C:\\dev\\other" }))).not.toBe(a);
  });
  it("reads the launch directory as the current one until the core reports another", () => {
    expect(placeKeyOf(info())).toBe(placeKeyOf(info({ current_dir: "C:\\dev\\app" })));
  });
  it("changes when ssh starts, when its target changes and when it ends, but not when the remote directory moves", () => {
    const local = placeKeyOf(info());
    const box = placeKeyOf(info({ ssh: { target: { user: "me", host: "box" } } }));
    expect(box).not.toBe(local);
    expect(placeKeyOf(info({ ssh: { target: { user: "me", host: "other" } } }))).not.toBe(box);
    expect(placeKeyOf(info({ ssh: { target: { user: "me", host: "box" }, directory: "/srv" } }))).toBe(box);
    expect(placeKeyOf(info())).toBe(local);
  });
  it("is null with no tab", () => {
    expect(placeKeyOf(undefined)).toBeNull();
  });
});

describe("placeMoved", () => {
  it("is true when a tab seen before is now in another place, and records the place", () => {
    const seen = new Map<string, string | null>();
    expect(placeMoved(seen, "t1", "dir:C:\\a")).toBe(false);
    expect(placeMoved(seen, "t1", "dir:C:\\a")).toBe(false);
    expect(placeMoved(seen, "t1", "dir:C:\\b")).toBe(true);
    expect(placeMoved(seen, "t1", "dir:C:\\b")).toBe(false);
  });
  it("keeps each tab's place apart, so focusing another tab moves nothing", () => {
    const seen = new Map<string, string | null>();
    placeMoved(seen, "t1", "dir:C:\\a");
    expect(placeMoved(seen, "t2", "dir:C:\\b")).toBe(false);
    expect(placeMoved(seen, "t1", "dir:C:\\a")).toBe(false);
  });
});

describe("copiesOnlyOf", () => {
  it("is true while a recognised harness is in front, which the core answers with a copy and never types into", () => {
    expect(copiesOnlyOf(info({ harness: "aider" }))).toBe(true);
    // A launched Claude Code tab with a recognised harness started inside it.
    expect(copiesOnlyOf(info({ agent: "claude", harness: "grok" }))).toBe(true);
  });
  it("is false for a typed harness, a plain shell, a tab launched as an agent that is back at its shell, and no tab", () => {
    expect(copiesOnlyOf(info({ harness: "claude" }))).toBe(false);
    expect(copiesOnlyOf(info())).toBe(false);
    expect(copiesOnlyOf(info({ agent: "claude" }))).toBe(false);
    expect(copiesOnlyOf(undefined)).toBe(false);
  });
});

describe("typedAgentOf", () => {
  it("is the harness running now, never the one the tab was launched as", () => {
    expect(typedAgentOf(info({ agent: "claude" }))).toBeNull();
    expect(typedAgentOf(info({ agent: "claude", harness: "codex" }))).toBe("codex");
    expect(typedAgentOf(info({ agent: null, harness: "claude" }))).toBe("claude");
  });
  it("is null for a tab that is back at its shell, or whose process ended", () => {
    expect(typedAgentOf(info({ agent: "claude" }))).toBeNull();
    expect(typedAgentOf(info({ harness: "claude", state: { kind: "ended" } }))).toBeNull();
  });
  it("is null for a recognised harness, which the core answers with a copy and never types into", () => {
    expect(typedAgentOf(info({ harness: "aider" }))).toBeNull();
    expect(typedAgentOf(info({ agent: "grok", harness: "grok" }))).toBeNull();
  });
  it("is null with no tab", () => {
    expect(typedAgentOf(undefined)).toBeNull();
  });
});

describe("scriptsDirOf", () => {
  it("is the tab's current directory, so a cd into another repository reads that repository's scripts", () => {
    expect(scriptsDirOf(info({ current_dir: "C:\\dev\\claude-setup" }))).toBe("C:\\dev\\claude-setup");
  });
  it("is the launch directory while nothing has reported one", () => {
    expect(scriptsDirOf(info())).toBe("C:\\dev\\app");
  });
  it("keeps the launch directory where the core can't read the reported one: a Linux path in a tab launched on a Windows one", () => {
    expect(scriptsDirOf(info({ current_dir: "/mnt/c/dev/app" }))).toBe("C:\\dev\\app");
    expect(scriptsDirOf(info({ cwd: "/home/me/app", current_dir: "/home/me/other" }))).toBe("/home/me/other");
  });
  it("keeps the local directory while the tab runs ssh: the remote shell's directory never moves it", () => {
    expect(scriptsDirOf(info({ current_dir: "C:\\dev\\claude-setup", ssh: { target: { host: "box" }, directory: "/srv" } }))).toBe("C:\\dev\\claude-setup");
  });
  it("is none for no tab", () => {
    expect(scriptsDirOf(undefined)).toBeUndefined();
  });
});
