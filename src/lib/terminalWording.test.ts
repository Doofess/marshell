import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ShortcutSheet } from "../features/shortcuts/ShortcutSheet";
import { COMMANDS } from "./keymap";

describe("terminal wording", () => {
  it("has no command label that says session, except Resume this session", () => {
    const hits = COMMANDS.filter((c) => /\bsessions?\b/i.test(c.label)).map((c) => `${c.id}: ${c.label}`);
    expect(hits).toEqual(["resume: Resume this session"]);
  });
  it("has no command in a Session or Terminal group", () => {
    expect(COMMANDS.filter((c) => ["Session", "Terminal"].includes(c.group as string)).map((c) => c.id)).toEqual([]);
  });
  it("splits the terminal commands into Terminals and In the terminal", () => {
    const group = (id: string) => COMMANDS.find((c) => c.id === id)?.group;
    for (const id of ["find", "capture", "prompt-next", "prompt-prev", "bookmark"]) expect(group(id), id).toBe("In the terminal");
    for (const id of ["close", "rename", "move-up", "move-down", "launcher", "nav-next-pane", "nav-none"]) expect(group(id), id).toBe("Terminals");
  });
  it("has one Terminals and one In the terminal heading in the shortcut sheet", () => {
    const html = renderToStaticMarkup(createElement(ShortcutSheet, { os: "windows" }));
    expect(html.match(/<h3 [^>]*>Terminals<\/h3>/g)?.length).toBe(1);
    expect(html.match(/<h3 [^>]*>In the terminal<\/h3>/g)?.length).toBe(1);
    expect(html).not.toContain(">Session</h3>");
    expect(html).not.toContain(">Terminal</h3>");
  });
});
