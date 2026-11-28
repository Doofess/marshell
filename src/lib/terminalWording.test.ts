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
  it("has no command in a Session group", () => {
    expect(COMMANDS.filter((c) => (c.group as string) === "Session").map((c) => c.id)).toEqual([]);
  });
  it("has one Terminal heading in the shortcut sheet", () => {
    const html = renderToStaticMarkup(createElement(ShortcutSheet, { os: "windows" }));
    expect(html.match(/<h3 [^>]*>Terminal<\/h3>/g)?.length).toBe(1);
    expect(html).not.toContain(">Session</h3>");
  });
});
