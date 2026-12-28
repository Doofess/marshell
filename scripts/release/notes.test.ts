import { describe, expect, it } from "vitest";
import { releaseNotes } from "./notes.mjs";

const SHA = "AB".repeat(32);

describe("the release notes", () => {
  const notes = releaseNotes({ version: "0.1.0-alpha.4", sha256: SHA });

  it("carry the commands, the warning and the checksum", () => {
    for (const text of [
      "winget install Doofess.StackADE",
      "winget upgrade Doofess.StackADE",
      "winget uninstall Doofess.StackADE",
      "winget settings --enable LocalManifestFiles",
      "SmartScreen",
      "https://github.com/Doofess/stackade/issues",
      "%USERPROFILE%\\.stackade",
      "winget-manifest-0.1.0-alpha.4.zip",
      "StackADE_0.1.0-alpha.4_x64-setup.exe",
      SHA,
    ]) {
      expect(notes, text).toContain(text);
    }
  });

  it("are plain ASCII, so the workflow's shell pipe can't garble them", () => {
    expect(notes).toMatch(/^[\x09\x0a\x20-\x7e]*$/);
  });

  it("say how a friend who installed from the release page updates and uninstalls", () => {
    expect(notes).toContain("winget uninstall --manifest");
    expect(notes).toContain("install the new version from its release page the same way");
  });

  it("say what an uninstall closes and what it leaves", () => {
    for (const text of [
      "close StackADE and the sessions running in it",
      "QWEN_HOME",
      "%LOCALAPPDATA%\\dev.stackade.app",
      "%USERPROFILE%\\.stackade\\bin\\stade.exe uninstall",
    ]) {
      expect(notes, text).toContain(text);
    }
  });

  it("say what to do when an update stops because a program is still running", () => {
    expect(notes).toContain(
      "so finish what your agents are doing first. If an update stops because one of StackADE's programs is still running, run it again; its message says whether the earlier version is still installed.",
    );
  });

  // What alpha.1's winget-check showed: winget starts the unsigned installer through the shell, and SmartScreen's
  // dialog holds it until someone answers.
  it("say that winget from the manifest folder meets SmartScreen too", () => {
    expect(notes).toContain("when winget starts it for an install from the manifest folder, SmartScreen shows");
    expect(notes).toContain('winget looks stuck at "Starting package install..."');
  });

  // The page is written before anything is submitted, and a submission can be closed or refused (alpha.1's was
  // closed within a minute), so the notes must hold in every state.
  it("don't say that Microsoft is reviewing the version", () => {
    expect(notes).toContain("If winget can't find this version, it isn't in winget's repository yet.");
    expect(notes).not.toContain("reviewing");
  });

  // Slice 9a decision 15. The caveat and this test go when THIRD_PARTY_NOTICES.md lists every crate and
  // package (phase 9). That the installer carries both files is checked by smoke.ps1, not here.
  it("say the third-party notices aren't complete yet", () => {
    expect(notes).toContain("THIRD_PARTY_NOTICES.md");
    expect(notes).toContain("The notices file isn't complete yet");
    expect(notes).toContain("JavaScript packages");
    expect(notes).toContain("`Cargo.lock` and `pnpm-lock.yaml`");
  });

  it("name no other version", () => {
    const other = releaseNotes({ version: "0.1.0-alpha.5", sha256: SHA });
    expect(other).toContain("StackADE_0.1.0-alpha.5_x64-setup.exe");
    expect(other).not.toContain("alpha.4");
  });
});
