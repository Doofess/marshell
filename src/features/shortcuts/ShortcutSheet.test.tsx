import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { COMMANDS } from "../../lib/keymap";
import { ShortcutSheet, sheetGroups } from "./ShortcutSheet";

const html = (os: "windows" | "mac" | "linux") => renderToStaticMarkup(<ShortcutSheet os={os} />);

describe("ShortcutSheet", () => {
  it("lists every command that has a key, with the key written for the system", () => {
    const w = html("windows");
    const m = html("mac");
    for (const c of COMMANDS.filter((c) => c.binding)) {
      const escaped = c.label.replace(/'/g, "&#x27;");
      expect(w, c.id).toContain(escaped);
      expect(m, c.id).toContain(escaped);
    }
    expect(w).toContain("Ctrl+Shift+K");
    expect(m).toContain("⌘K");
    expect(m).not.toContain("Ctrl+Shift+K");
  });
  it("lists the three Mark commands with no key, saying so, and no other command without one", () => {
    const rows = sheetGroups("windows").flatMap((g) => g.rows);
    for (const label of ["Mark unread", "Mark read", "Mark all terminals read"]) expect(rows.find((r) => r.label === label)?.keys, label).toBe("Not bound");
    expect(rows.find((r) => r.label === "Go to the oldest unread terminal")?.keys).toBe("Ctrl+Shift+Alt+N");
    expect(rows.map((r) => r.label)).not.toContain("Pause terminal");
    expect(html("mac")).toContain("⌘⌥N");
    expect(html("windows")).toMatch(/Mark all terminals read<\/span><span class="shortcuts__keys[^"]*">Not bound</);
  });
  it("has no row that goes to a terminal by number", () => {
    expect(html("windows")).not.toContain("Go to session");
  });
  it("teaches the navigation layer in its own words and says plain keys still reach the terminal", () => {
    const w = html("windows");
    expect(w).toContain("Hold Ctrl+Shift, then press Tab or an arrow key. Release to select.");
    expect(w).toContain("Plain Tab, Esc and the arrow keys always go to the program in the terminal.");
    expect(html("mac")).toContain("Hold ⌃⇧, then press Tab or an arrow key.");
  });
  it("puts navigation first, and writes its chords with the navigation modifier", () => {
    const groups = sheetGroups("windows").map((g) => g.title);
    expect(groups).toEqual(["Navigation", "Terminals", "In the terminal", "Window", "App"]);
    const w = html("windows");
    expect(w).toContain("Go to the next terminal or panel");
    expect(w).toContain("Ctrl+Shift+Tab");
    expect(w).toContain("Ctrl+Shift+Backspace");
    expect(w).toContain("Ctrl+Shift+←↑↓→");
    expect(html("mac")).toContain("⌃⇧Tab");
  });
  it("gives the whole sheet an accessible name and each group a heading", () => {
    const w = html("linux");
    const id = /aria-labelledby="([^"]+)"/.exec(w)![1]!;
    expect(w).toContain(`id="${id}"`);
    expect((w.match(/<h3/g) ?? []).length).toBe(5);
  });
  it("names the navigation modifier that is set", () => {
    expect(renderToStaticMarkup(<ShortcutSheet os="linux" nav="ctrl+alt" />)).toContain("Hold Ctrl+Alt, then");
  });
  it("says what copies and pastes in a terminal, with the system's keys, as rows like the others", () => {
    for (const [os, copy, paste] of [["windows", "Ctrl+C", "Ctrl+V"], ["linux", "Ctrl+C", "Ctrl+V"], ["mac", "⌘C", "⌘V"]] as const) {
      const rows = sheetGroups(os).find((g) => g.title === "In the terminal")!.rows;
      expect(rows.filter((r) => r.label === "Copy" || r.label === "Paste").map((r) => [r.label, r.keys]), os).toEqual([["Copy", copy], ["Paste", paste]]);
      const w = html(os);
      expect(w, os).toContain(`<li class="shortcuts__row"><span class="shortcuts__label">Copy</span><kbd class="shortcuts__keys">${copy}</kbd></li>`);
      expect(w, os).toContain(`<li class="shortcuts__row"><span class="shortcuts__label">Paste</span><kbd class="shortcuts__keys">${paste}</kbd></li>`);
    }
  });
  it("lists only the commands that run, when told which do", () => {
    const off = ["history", "find", "next-waiting"];
    const labels = sheetGroups("windows", undefined, (id) => !off.includes(id)).flatMap((g) => g.rows.map((r) => r.label));
    for (const id of off) expect(labels).not.toContain(COMMANDS.find((c) => c.id === id)!.label);
    expect(labels).toContain("Command palette");
    expect(labels).toContain("Keyboard shortcuts");
  });
  it("drops a group with nothing left in it, and the rows that stand for commands that do not run", () => {
    const groups = sheetGroups("windows", undefined, (id) => COMMANDS.find((c) => c.id === id)?.group === "App");
    expect(groups.map((g) => g.title)).toEqual(["In the terminal", "App"]);
    // Copy and Paste are no commands, so they stand whatever the window runs.
    const none = sheetGroups("windows", undefined, () => false);
    expect(none.map((g) => [g.title, g.rows.map((r) => r.label)])).toEqual([["In the terminal", ["Copy", "Paste"]]]);
  });
});
