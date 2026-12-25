import { describe, expect, it } from "vitest";
import type { GithubReply } from "../../generated/GithubReply";
import { displayPath, nameAndFolder, separatorFor, signedInTo } from "./displayPath";

describe("signedInTo", () => {
  const reply = (kind: GithubReply["kind"]) => ({ kind }) as GithubReply;
  // Signed in means signed in through gh, not GitHub being reachable: each kind that comes from a signed-in gh counts, so the slash never flips while GitHub is down.
  it.each(["ready", "default_branch", "unreachable", "not_found", "rate_limited"] as const)("is true for %s, which comes from a signed-in gh", (kind) => {
    expect(signedInTo(reply(kind))).toBe(true);
  });
  it.each(["no_gh", "signed_out"] as const)("is false for %s: gh is missing or signed out", (kind) => {
    expect(signedInTo(reply(kind))).toBe(false);
  });
  it.each(["off", "none"] as const)("is false for %s, which says nothing, and for no reply", (kind) => {
    expect(signedInTo(reply(kind))).toBe(false);
    expect(signedInTo(null)).toBe(false);
  });
});

describe("separatorFor", () => {
  it("keeps git's slash when the person is signed in to GitHub", () => {
    expect(separatorFor({ signedIn: true, folder: "C:\\dev\\app" })).toBe("/");
  });
  it("is the backslash for a checkout on a Windows drive when signed out", () => {
    expect(separatorFor({ signedIn: false, folder: "C:\\dev\\app" })).toBe("\\");
    expect(separatorFor({ signedIn: false, folder: "d:/dev/app" })).toBe("\\");
  });
  it("keeps the slash for a WSL or ssh checkout, whose paths are Linux paths", () => {
    expect(separatorFor({ signedIn: false, folder: "/home/me/app" })).toBe("/");
    expect(separatorFor({ signedIn: false, folder: "\\\\wsl.localhost\\Ubuntu\\home\\me\\app" })).toBe("/");
  });
  it("keeps the slash when the checkout is not known", () => {
    expect(separatorFor({ signedIn: false, folder: null })).toBe("/");
  });
});

describe("displayPath", () => {
  it("writes git's path with the separator", () => {
    expect(displayPath(".claude/agents/marshell-reviewer.md", "\\")).toBe(".claude\\agents\\marshell-reviewer.md");
    expect(displayPath(".claude/agents/marshell-reviewer.md", "/")).toBe(".claude/agents/marshell-reviewer.md");
  });
});

describe("nameAndFolder", () => {
  it("splits the file's name from its folder, the folder in the separator", () => {
    expect(nameAndFolder("src/features/a.ts", "\\")).toEqual({ name: "a.ts", folder: "src\\features" });
    expect(nameAndFolder("src/features/a.ts", "/")).toEqual({ name: "a.ts", folder: "src/features" });
  });
  it("has no folder for a file at the root", () => {
    expect(nameAndFolder("README.md", "\\")).toEqual({ name: "README.md", folder: "" });
  });
});
