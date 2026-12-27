import { describe, expect, it } from "vitest";
import type { InstalledFonts } from "../../generated/InstalledFonts";
import { filterFontRows, fontRows, fontStack, resolveTerminalFont } from "./terminalFont";

const font = (name: string, other_names: string[] = [], fixed_width = true) => ({ name, other_names, fixed_width });
const PC: InstalledFonts = {
  listed: true,
  families: [font("Arial", [], false), font("Cascadia Mono", ["Cascadia Mono Roman"]), font("Consolas"), font("JetBrainsMono Nerd Font", ["JetBrainsMono NF"])],
};
const names = (saved: string | null, fonts: InstalledFonts | null = PC) => fontRows(saved, fonts).rows.map((r) => r.name);
const chosen = (saved: string | null, fonts: InstalledFonts | null = PC) => fontRows(saved, fonts).chosen;

describe("fontRows", () => {
  it("lists the bundled fonts first, then the installed fixed-width ones, a bundled font that is installed too once", () => {
    expect(names(null)).toEqual(["JetBrains Mono", "Cascadia Mono", "Atkinson Hyperlegible Mono", "Consolas", "JetBrainsMono Nerd Font"]);
  });

  it("has JetBrains Mono chosen when no font is saved", () => {
    for (const saved of [null, "", "  "]) expect(chosen(saved).name).toBe("JetBrains Mono");
  });

  it("chooses the row a saved name answers to, by any of its names and ignoring case", () => {
    expect(chosen("cascadia mono ").name).toBe("Cascadia Mono");
    expect(chosen("jetbrainsmono nf").name).toBe("JetBrainsMono Nerd Font");
    expect(chosen("Cascadia Mono Roman").name).toBe("Cascadia Mono");
    expect(chosen("jetbrainsmono nf").missing).toBeFalsy();
  });

  it("gives a saved font that isn't installed its own row, first and marked missing", () => {
    expect(chosen("JetBrains Mono Nerd")).toEqual({ name: "JetBrains Mono Nerd", aliases: [], missing: true });
    expect(names("JetBrains Mono Nerd")[0]).toBe("JetBrains Mono Nerd");
    expect(names("JetBrains Mono Nerd")).toHaveLength(6);
  });

  it("keeps a saved font that is installed but not fixed-width in the list, only while it is saved", () => {
    expect(names("Arial")).toContain("Arial");
    expect(chosen("arial").name).toBe("Arial");
    expect(chosen("arial").missing).toBeFalsy();
    expect(names("Consolas")).not.toContain("Arial");
  });

  it("offers the bundled fonts while the list is read and where it can't be, without calling a saved font missing", () => {
    for (const fonts of [null, { listed: false, families: [] }]) {
      expect(names(null, fonts)).toEqual(["JetBrains Mono", "Cascadia Mono", "Atkinson Hyperlegible Mono"]);
      expect(names("Fira Code", fonts)[0]).toBe("Fira Code");
      expect(chosen("Fira Code", fonts).name).toBe("Fira Code");
      expect(chosen("Fira Code", fonts).missing).toBeFalsy();
    }
  });
});

describe("filterFontRows", () => {
  const rows = fontRows(null, PC).rows;
  const found = (q: string) => filterFontRows(rows, q).map((r) => r.name);

  it("keeps every row, in order, for an empty query", () => {
    expect(found("  ")).toEqual(rows.map((r) => r.name));
  });

  it("finds a font by any name it answers to, every word of the query in one name", () => {
    expect(found("MONO")).toEqual(["JetBrains Mono", "Cascadia Mono", "Atkinson Hyperlegible Mono", "JetBrainsMono Nerd Font"]);
    expect(found("mono nf")).toEqual(["JetBrainsMono Nerd Font"]);
    expect(found("jetbrains nerd")).toEqual(["JetBrainsMono Nerd Font"]);
    expect(found("roman")).toEqual(["Cascadia Mono"]);
  });

  it("finds nothing when no name holds every word", () => {
    expect(found("fira")).toEqual([]);
    // Words split between two names don't count: each is part of a different name.
    expect(found("cascadia mono roman consolas")).toEqual([]);
  });
});

describe("resolveTerminalFont", () => {
  it("yours, at your size", () => {
    expect(resolveTerminalFont({ family: " Fira Code ", size: 15 })).toEqual({ family: "Fira Code", size: 15 });
  });
  it("the bundled JetBrains Mono when none is saved", () => {
    expect(resolveTerminalFont({ family: null, size: 14 })).toEqual({ family: "JetBrains Mono", size: 14 });
    expect(resolveTerminalFont({ family: "  ", size: 13 }).family).toBe("JetBrains Mono");
  });
});

describe("fontStack with a Windows Terminal family", () => {
  it("appends it after monospace", () => {
    expect(fontStack("Cascadia Mono", "CaskaydiaCove NF")).toBe('"Cascadia Mono", "JetBrains Mono", monospace, "CaskaydiaCove NF"');
    expect(fontStack("JetBrains Mono")).toBe('"JetBrains Mono", monospace');
  });
  it("strips quotes and backslashes in both names", () => {
    expect(fontStack('A\\"b', 'C"\\d')).toBe('"Ab", "JetBrains Mono", monospace, "Cd"');
  });
  it("does not repeat the chosen family", () => {
    expect(fontStack("Cascadia Mono", "cascadia mono")).toBe('"Cascadia Mono", "JetBrains Mono", monospace');
    expect(fontStack("JetBrains Mono", "JetBrains Mono")).toBe('"JetBrains Mono", monospace');
  });
});

describe("fontStack", () => {
  it("family stack always ends in JetBrains Mono, monospace", () => {
    expect(fontStack("Cascadia Mono")).toBe('"Cascadia Mono", "JetBrains Mono", monospace');
    expect(fontStack("JetBrains Mono")).toBe('"JetBrains Mono", monospace');
  });
  it("strips quotes a family name can't hold", () => {
    expect(fontStack('Bad"Name')).toBe('"BadName", "JetBrains Mono", monospace');
  });
});
