import { describe, expect, it } from "vitest";
import { ADDRESS_BOX } from "../browser/address";
import type { SessionInfo } from "../../generated/SessionInfo";
import type { Task } from "../../generated/Task";
import { APP_KEYS_BOX, keepsOwnKeys, reviewAgentName, reviewTarget } from "./reviewOpen";

const tab = (patch: Partial<SessionInfo>) => ({ tab_id: "t1", name: "one", agent: null, profile_id: "p", cwd: "C:\\dev\\app", project: "C:\\dev\\app", state: { kind: "running" }, ...patch }) as unknown as SessionInfo;

describe("reviewTarget", () => {
  it("opens the review of the task's folder for a tab in a folder inside it", () => {
    const task: Task = { id: "a", name: "a", branch: "marshell/a", base_branch: "main", repo_root: "C:\\dev\\app", path: "C:\\dev\\worktrees\\a", created_ms: 1, folder_missing: false };
    expect(reviewTarget([tab({ current_dir: "C:\\dev\\worktrees\\a\\src" })], "t1", [task])).toEqual({ kind: "open", tabId: "t1", task });
  });
});

describe("reviewAgentName", () => {
  it("names the harness running now, so a shell with Claude Code typed in front is asked, as the core would accept", () => {
    expect(reviewAgentName(tab({ harness: "claude" }))).toBe("Claude Code");
  });
  it("names no one for a launched agent that is back at its shell, a plain shell, an ended tab or no tab", () => {
    expect(reviewAgentName(tab({ agent: "claude" }))).toBeNull();
    expect(reviewAgentName(tab({}))).toBeNull();
    expect(reviewAgentName(tab({ harness: "claude", state: { kind: "ended" } }))).toBeNull();
    expect(reviewAgentName(undefined)).toBeNull();
  });
  it("names no one for a recognised harness, which the core is copied to and never typed into", () => {
    expect(reviewAgentName(tab({ agent: "aider", harness: "aider" }))).toBeNull();
  });
});

const box = (tagName: string, ...classes: string[]) => ({ tagName, classList: { contains: (c: string) => classes.includes(c) } });

describe("keepsOwnKeys", () => {
  it("an_app_keys_box_gives_up_the_apps_shortcuts", () => {
    expect(APP_KEYS_BOX).toBe("app-keys");
    // The editor's content element is a div with role="textbox", so it is a box through its class.
    expect(keepsOwnKeys(box("DIV", APP_KEYS_BOX))).toBe(false);
    expect(keepsOwnKeys(box("TEXTAREA", APP_KEYS_BOX))).toBe(false);
    expect(keepsOwnKeys(box("INPUT", APP_KEYS_BOX))).toBe(false);
    // Unchanged: an ordinary box keeps its keys; the Address box gives them up.
    expect(keepsOwnKeys(box("INPUT"))).toBe(true);
    expect(keepsOwnKeys(box("INPUT", ADDRESS_BOX))).toBe(false);
  });
  it("an_app_keys_box_keeps_an_altgr_key", () => {
    expect(keepsOwnKeys(box("DIV", APP_KEYS_BOX), true)).toBe(true);
    expect(keepsOwnKeys(box("TEXTAREA", APP_KEYS_BOX), true)).toBe(true);
    expect(keepsOwnKeys(box("INPUT", APP_KEYS_BOX), true)).toBe(true);
    // The class on a button or a link does nothing.
    expect(keepsOwnKeys(box("BUTTON", APP_KEYS_BOX), true)).toBe(false);
  });
});
