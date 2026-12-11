import { describe, expect, it } from "vitest";
import type { GithubReply } from "../../generated/GithubReply";
import { displayPath, nameAndFolder, separatorFor, signedInTo } from "./displayPath";

describe("signedInTo", () => {
  const reply = (kind: GithubReply["kind"]) => ({ kind }) as GithubReply;
  it("is true once GitHub answered for the person's account", () => {
    expect(signedInTo(reply("ready"))).toBe(true);
    expect(signedInTo(reply("default_branch"))).toBe(true);
  });
  it("is false with no answer, no gh, a sign-in to do, or the setting off", () => {
    expect(signedInTo(null)).toBe(false);
    for (const kind of ["off", "none", "no_gh", "signed_out"] as const) expect(signedInTo(reply(kind)), kind).toBe(false);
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
