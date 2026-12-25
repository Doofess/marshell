import { describe, expect, it } from "vitest";
import type { RepoScripts } from "../../generated/RepoScripts";
import { heldFor, reread, type HeldScripts } from "./heldScripts";

const scripts = (root: string, patch: Partial<RepoScripts> = {}): RepoScripts => ({ root, file: `${root}\\marshell.json`, hash: "h", setup: null, run: "pnpm dev", teardown: null, trusted: false, problem: null, ...patch });
const held: HeldScripts = { id: "t1", dir: "C:\\dev\\app", scripts: scripts("C:\\dev\\app") };

describe("heldFor", () => {
  it("is the scripts read for where the tab in front is now", () => {
    expect(heldFor(held, "t1", "C:\\dev\\app")).toBe(held.scripts);
  });
  it("drops them on a cd, so the old repository's Run doesn't stay up while the new one is read, or where there is none to read", () => {
    expect(heldFor(held, "t1", "C:\\dev\\other")).toBeNull();
    expect(heldFor(held, "t1", undefined)).toBeNull();
  });
  it("is none for another tab, or before any read", () => {
    expect(heldFor(held, "t2", "C:\\dev\\app")).toBeNull();
    expect(heldFor(null, "t1", "C:\\dev\\app")).toBeNull();
  });
});

describe("reread", () => {
  it("replaces what is held for the same repository", () => {
    const allowed = scripts("C:\\dev\\app", { trusted: true });
    expect(reread(held, allowed)).toEqual({ ...held, scripts: allowed });
  });
  it("never puts one repository's scripts under another's directory: a card answered after a cd changes nothing held", () => {
    expect(reread(held, scripts("C:\\dev\\old"))).toBe(held);
    expect(reread(null, scripts("C:\\dev\\app"))).toBeNull();
  });
});
