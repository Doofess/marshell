import { describe, expect, it } from "vitest";
import { pasteNotice } from "./pasteNotice";

const NET = { path: "\\\\nas\\share\\c.txt", reason: "Ubuntu can't open a file on a network share." };

describe("pasteNotice: what a paste into a terminal says", () => {
  it("names the one file typed, and the paths when there are several", () => {
    expect(pasteNotice(["C:\\a\\one.txt"], [], "api")).toBe("Pasted one.txt into api.");
    expect(pasteNotice(["C:\\a.txt", "C:\\b.txt"], [], "api")).toBe("Pasted 2 paths into api.");
  });
  it("counts only the files that were typed, and says why each skipped one wasn't", () => {
    expect(pasteNotice(["C:\\a.txt", "C:\\b.txt", NET.path], [NET], "api")).toBe("Pasted 2 paths into api. c.txt wasn't pasted. Ubuntu can't open a file on a network share.");
    expect(pasteNotice(["C:\\a\\one.txt", NET.path], [NET], "api")).toBe("Pasted one.txt into api. c.txt wasn't pasted. Ubuntu can't open a file on a network share.");
  });
  it("gives every skipped file its own reason", () => {
    const other = { path: "\\\\wsl$\\Debian\\home\\d.txt", reason: "It's in another distro." };
    expect(pasteNotice(["C:\\a.txt", NET.path, other.path], [NET, other], "api")).toBe(
      "Pasted a.txt into api. c.txt wasn't pasted. Ubuntu can't open a file on a network share. d.txt wasn't pasted. It's in another distro.",
    );
  });
  it("says nothing was pasted when every path was skipped", () => {
    expect(pasteNotice([NET.path], [NET], "api")).toBe("Nothing was pasted into api. c.txt wasn't pasted. Ubuntu can't open a file on a network share.");
  });
});
