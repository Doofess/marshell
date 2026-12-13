import { readFileSync } from "node:fs";
import { join } from "node:path";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { RowModel } from "../sidebar/types";
import { ResumeBar, resumeTakesKeyboard } from "./ResumeBar";
import { ENDED_PHRASE } from "./toRow";

const row = (patch: Partial<RowModel> = {}): RowModel => ({ id: "t1", name: "Claude Code", project: "billing", projectKey: "billing", agent: "claude", status: "ended", phrase: ENDED_PHRASE, ...patch });
const bar = (props: Partial<Parameters<typeof ResumeBar>[0]> = {}) =>
  renderToStaticMarkup(<ResumeBar row={row()} command="claude --continue" folder={"C:\\dev\\billing"} onResume={() => {}} {...props} />);

const text = (html: string) => html.replace(/<[^>]*>/g, "");

describe("ResumeBar", () => {
  it("ended shows the command it will run", () => {
    const h = bar();
    expect(h).toContain("Ended last time. Nothing is running.");
    expect(text(h)).toContain("Resume runs claude --continue in C:\\dev\\billing");
    expect(h).toContain(">Resume</button>");
    // The button is described by the command line.
    const id = /aria-describedby="([^"]+)"/.exec(h)![1]!.split(" ")[0]!;
    expect(h).toMatch(new RegExp(`id="${id}"[^>]*>Resume runs`));
    expect(h).not.toContain("aria-disabled");
  });
  it("exited names the code, the row's Title Case phrase read in sentence case", () => {
    expect(bar({ row: row({ phrase: "Exited with Code 3" }) })).toContain("Exited with code 3.");
  });
  it("a removed profile disables Resume and says why", () => {
    const h = bar({ disabledReason: "Its shell profile was removed." });
    expect(h).toContain('aria-disabled="true"');
    expect(h).toContain("Its shell profile was removed.");
  });
  it("is not a live region", () => {
    expect(bar()).not.toMatch(/role="(alert|status)"|aria-live/);
  });
});

describe("ResumeBar: an administrator row", () => {
  it("requires the Bypass confirmation before reopening an administrator agent", () => {
    const h = bar({ row: row({ elevated: true, agent: "antigravity" }), needsAck: true });
    expect(h).toContain("I understand this agent runs as administrator and Bypass lets it run admin commands without asking.");
    expect(h).toMatch(/<label[^>]*class="close-bar__ack"[^>]*for="[^"]+"/);
    expect(h).toMatch(/<input[^>]*type="checkbox"/);
    expect(h).toMatch(/aria-disabled="true"[^>]*>Reopen as administrator<\/button>/);
    expect(h).not.toMatch(/type="checkbox"[^>]*(?:disabled|tabindex="-1")/);
  });
  it("an_ended_elevated_row_offers_reopen_as_administrator", () => {
    expect(bar({ row: row({ elevated: true }) })).toMatch(/<button[^>]*>Reopen as administrator<\/button>/);
    expect(bar({ row: row({ elevated: true }) })).not.toMatch(/>Resume<\/button>/);
    expect(bar()).toMatch(/<button[^>]*>Resume<\/button>/);
  });
});

describe("the Resume button takes the keyboard", () => {
  const k = { selected: true, blocked: false, visible: true };
  it("resumeTakesKeyboard follows the terminal's rule", () => {
    expect(resumeTakesKeyboard(undefined)).toBe(false);
    expect(resumeTakesKeyboard(k)).toBe(true);
    expect(resumeTakesKeyboard({ ...k, visible: false })).toBe(false);
    expect(resumeTakesKeyboard({ ...k, blocked: true })).toBe(false);
    expect(resumeTakesKeyboard({ ...k, selected: false })).toBe(false);
  });
  const source = readFileSync(join(__dirname, "ResumeBar.tsx"), "utf8");
  it("the first effect focuses the button when the keyboard is free", () => {
    const at = source.indexOf("[keyboard?.selected, keyboard?.visible, keyboard?.token]");
    expect(at).toBeGreaterThan(0);
    expect(source.slice(Math.max(0, at - 400), at)).toMatch(/resumeTakesKeyboard\([^]*\.focus\(\)/);
  });
  it("the second effect gives it back when an overlay lifts", () => {
    const at = source.indexOf("[keyboard?.blocked]");
    expect(at).toBeGreaterThan(0);
    expect(source.slice(Math.max(0, at - 600), at)).toContain("focusOnUnblock(");
  });
});
