import { readFileSync } from "node:fs";
import { join } from "node:path";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { ResumePlan } from "../../generated/ResumePlan";
import type { RowModel } from "../sidebar/types";
import { ResumeBar, resumeKeysDrawn, resumeTakesKeyboard } from "./ResumeBar";
import { ENDED_PHRASE } from "./toRow";

const row = (patch: Partial<RowModel> = {}): RowModel => ({ id: "t1", name: "Claude Code", project: "billing", projectKey: "billing", agent: "claude", status: "ended", phrase: ENDED_PHRASE, ...patch });
const harness: ResumePlan = { start: { kind: "harness", harness: "claude", command: "claude --continue", form: "continue_last" }, directory: "C:\\dev\\billing" };
const answer = (plan: ResumePlan) => ({ ok: true, plan }) as const;
const bar = (props: Partial<Parameters<typeof ResumeBar>[0]> = {}) =>
  renderToStaticMarkup(<ResumeBar row={row()} answer={answer(harness)} onResume={() => {}} onCheckAgain={() => {}} {...props} />);

const text = (html: string) => html.replace(/<[^>]*>/g, "").replaceAll("&#x27;", "'").replaceAll("&quot;", '"');
/** The text of everything the Resume button is described by. */
const described = (html: string) => {
  const ids = /<button[^>]*data-primary[^>]*aria-describedby="([^"]+)"/.exec(html)![1]!.split(" ");
  return ids.map((id) => text(new RegExp(`<(p|div)[^>]*id="${id}"[^>]*>(.*?)</\\1>`).exec(html)![2]!)).join(" | ");
};
const disabled = (html: string) => /<button[^>]*data-primary[^>]*aria-disabled="true"/.test(html);

describe("ResumeBar", () => {
  it("shows the harness and the command Resume runs, and where", () => {
    const h = bar();
    expect(h).toContain("Ended last time. Nothing is running.");
    expect(described(h)).toBe("Resume starts Claude Code with claude --continue in C:\\dev\\billing");
    expect(h).toContain(">Resume</button>");
    expect(disabled(h)).toBe(false);
  });
  it("shows the shell and its directory for a shell plan", () => {
    const h = bar({ answer: answer({ start: { kind: "shell", profile: "PowerShell 7" }, directory: "C:\\dev\\billing" }) });
    expect(described(h)).toBe("Resume starts PowerShell 7 in C:\\dev\\billing");
  });
  it("says the core's note before the plan, the directory that is gone included", () => {
    const note = "Its directory C:\\gone no longer exists, so Resume opens the shell in the directory it started in.";
    const h = bar({ answer: answer({ start: { kind: "shell", profile: "PowerShell 7" }, directory: "C:\\dev", gone: "C:\\gone", note }) });
    expect(described(h)).toBe(`${note} | Resume starts PowerShell 7 in C:\\dev`);
    expect(text(h).indexOf(note)).toBeLessThan(text(h).indexOf("Resume starts"));
  });
  it("says Resume will type into a live tab's shell, whose harness has exited", () => {
    const h = bar({ exited: "Claude Code", answer: answer({ start: { kind: "types", harness: "claude", line: "claude --resume a1" } }) });
    expect(text(h)).toContain("Claude Code has exited. Its shell is still running.");
    expect(described(h)).toBe("Resume types claude --resume a1 into this tab's shell");
    expect(h).not.toContain("Ended last time");
  });
  it("shows the core's sentence where there is no plan, Resume disabled and Check again offered", () => {
    const sentence = "Marshell can't type into zsh, fish or a WSL tab yet, only into PowerShell and bash.";
    const h = bar({ answer: { ok: false, reason: sentence } });
    expect(described(h)).toBe(sentence);
    expect(disabled(h)).toBe(true);
    expect(h).toMatch(/<button[^>]*>Check again<\/button>/);
    expect(bar()).not.toContain("Check again");
  });
  // The window finds the keys on this button by it (`checkAgainHasKeys`, #548).
  it("marks Check again with its tab", () => {
    expect(bar({ answer: { ok: false, reason: "A program runs in the terminal." } })).toMatch(/<button[^>]*data-check-again="t1"[^>]*>Check again<\/button>/);
  });
  it("is up before the answer, with nothing to send yet", () => {
    const h = bar({ answer: undefined });
    expect(described(h)).toBe("Checking what Resume will run.");
    expect(disabled(h)).toBe(true);
    expect(h).not.toContain("Check again");
  });
  it("keeps the core's sentence for a refused click beside the plan, once", () => {
    const changed = "The Resume command changed. Check the bar and try again.";
    expect(described(bar({ refusal: changed }))).toBe(`Resume starts Claude Code with claude --continue in C:\\dev\\billing | ${changed}`);
    const h = bar({ answer: { ok: false, reason: "It is already running." }, refusal: "It is already running." });
    expect(text(h).split("It is already running.")).toHaveLength(2);
  });
  it("exited names the code, the row's Title Case phrase read in sentence case", () => {
    expect(bar({ row: row({ phrase: "Exited with Code 3" }) })).toContain("Exited with code 3.");
  });
  it("a removed profile disables Resume and says why, once, with nothing to check again", () => {
    const h = bar({ answer: { ok: false, reason: "Its shell profile was removed." }, disabledReason: "Its shell profile was removed." });
    expect(disabled(h)).toBe(true);
    expect(text(h).split("Its shell profile was removed.")).toHaveLength(2);
    expect(h).not.toContain("Check again");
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
  const k = { selected: true, blocked: false, visible: true, token: 0 };
  it("resumeTakesKeyboard follows the terminal's rule", () => {
    expect(resumeTakesKeyboard(undefined)).toBe(false);
    expect(resumeTakesKeyboard(k)).toBe(true);
    expect(resumeTakesKeyboard({ ...k, visible: false })).toBe(false);
    expect(resumeTakesKeyboard({ ...k, blocked: true })).toBe(false);
    expect(resumeTakesKeyboard({ ...k, selected: false })).toBe(false);
  });
  // Its turning true is when the bar takes the keys, so its sentence is read with Resume (#555).
  it("resumeKeysDrawn is true for the selected tab's drawn bar, under an overlay too, and not while a link holds the keys", () => {
    expect(resumeKeysDrawn(undefined)).toBeUndefined();
    expect(resumeKeysDrawn(k)).toBe(true);
    expect(resumeKeysDrawn({ ...k, blocked: true })).toBe(true);
    expect(resumeKeysDrawn({ ...k, visible: false })).toBe(false);
    expect(resumeKeysDrawn({ ...k, selected: false })).toBe(false);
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
  it("a Check again that finds a plan hands the keys to Resume, since its own button goes", () => {
    const at = source.indexOf("[answer]");
    expect(at).toBeGreaterThan(0);
    expect(source.slice(Math.max(0, at - 300), at)).toMatch(/checking\.current[^]*answer\?\.ok[^]*button\.current\?\.focus\(\)/);
  });
  // The bar asks again by itself (#548), so "Check again" can go while it holds the keys though nobody pressed it.
  it("hands the keys to Resume where Check again goes while it has them, and only then", () => {
    expect(source).toMatch(/return \(\) => \{\s*dropped\.current = document\.activeElement === node;\s*\};/);
    expect(source).toMatch(/if \(\(checking\.current \|\| dropped\.current\) && answer\?\.ok\) button\.current\?\.focus\(\);/);
    expect(source).toContain("dropped.current = false;");
    const check = source.slice(source.lastIndexOf("<button", source.indexOf("Check again\n")), source.indexOf("Check again\n"));
    expect(check).toContain("ref={checkButton}");
  });
});
