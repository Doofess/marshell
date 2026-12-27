import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import * as stories from "./Palette.stories";

type Story = { render: () => React.ReactElement };
const names = Object.keys(stories).filter((k) => k !== "default") as Array<keyof typeof stories>;
const render = (name: keyof typeof stories) => renderToStaticMarkup((stories[name] as unknown as Story).render());

describe("the palette stories", () => {
  it("render, each in a dark and a light panel", () => {
    expect(names.length).toBeGreaterThanOrEqual(8);
    for (const n of names) expect((render(n).match(/class="theme-pair__panel"/g) ?? []).length, n).toBe(n === "Interactive" ? 0 : 2);
  });
  it("treat a number as text, and never list the numbers that exist", () => {
    expect(render("NumberIsText")).not.toContain("Go to session");
    expect(render("NumberIsText")).not.toContain("Open terminals:");
  });
  it("show a shell tab by its shell's mark and its name", () => {
    const h = render("SessionByName");
    expect(h).toContain('data-agent="gitbash"');
  });
  it("show the plain command list when no sessions are open", () => {
    expect(render("CommandsOnly")).not.toContain("Open terminals");
  });
});
