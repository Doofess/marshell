import { readFileSync } from "node:fs";
import { join } from "node:path";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeAll, describe, expect, it, vi } from "vitest";
import type { ResumePlan } from "../../generated/ResumePlan";
import type { ResumePlanAnswer } from "../../lib/api/sessions";
import { installFakeDom } from "../../test/fakeDom";
import { dispatchPage, focusedPage } from "../browser/pageStore";
import type { RowModel } from "../sidebar/types";
import { ResumeBar, resumeTakesKeyboard } from "./ResumeBar";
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
  it("shows the core's sentence where there is no plan, Resume disabled and Check again offered", () => {
    const sentence = "Its directory no longer exists: C:\\gone";
    const h = bar({ answer: { ok: false, reason: sentence } });
    expect(described(h)).toBe(sentence);
    expect(disabled(h)).toBe(true);
    expect(h).toMatch(/<button[^>]*>Check again<\/button>/);
    expect(bar()).not.toContain("Check again");
  });
  // The window finds the keys on this button by it (`checkAgainHasKeys`, #548).
  it("marks Check again with its tab", () => {
    expect(bar({ answer: { ok: false, reason: "Its shell profile was removed." } })).toMatch(/<button[^>]*data-check-again="t1"[^>]*>Check again<\/button>/);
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

// The bar mounted by React with the keyboard it is given, and then another: as when the window hides an expanded panel.
describe("a Resume bar that is drawn again (#843)", () => {
  let doc: any;
  beforeAll(() => void (doc = installFakeDom()));

  const settle = () => new Promise((resolve) => setTimeout(resolve, 30));
  const find = (node: any, attribute: string): any =>
    node.getAttribute?.(attribute) === "t1" ? node : node.childNodes.map((child: any) => find(child, attribute)).find(Boolean);
  const shellInput = () =>
    Object.assign(doc.createElement("textarea"), { classList: { contains: (c: string) => c === "xterm-helper-textarea" }, closest: (s: string) => (s === ".shell-panel" ? {} : null) });
  const hidden = { selected: true, blocked: false, visible: false, token: 0 };
  const drawn = { ...hidden, visible: true };

  /** How often Resume was focused by the change from `first` to `next`, with the keys on `keys`. */
  async function focused(first: typeof hidden, next: typeof hidden, keys: () => unknown) {
    const { createRoot } = await import("react-dom/client");
    const container = doc.createElement("div");
    const root = createRoot(container);
    const draw = async (keyboard: typeof hidden) => {
      root.render(<ResumeBar row={row()} answer={answer(harness)} keyboard={keyboard} onResume={() => {}} onCheckAgain={() => {}} />);
      await settle();
    };
    doc.activeElement = doc.body;
    await draw(first);
    const focus = vi.spyOn(find(container, "data-resume"), "focus");
    doc.activeElement = keys();
    await draw(next);
    const times = focus.mock.calls.length;
    root.unmount();
    doc.activeElement = doc.body;
    return times;
  }

  it("leaves the keyboard in the Sidebar Shell, so an Enter meant for the shell resumes nothing", async () => {
    expect(await focused(hidden, drawn, shellInput)).toBe(0);
  });

  it("takes the keys where they are on nothing", async () => {
    expect(await focused(hidden, drawn, () => doc.body)).toBe(1);
  });

  it("takes them from the Sidebar Shell when its tab is picked, and when asked for", async () => {
    expect(await focused({ ...hidden, selected: false }, drawn, shellInput)).toBe(1);
    expect(await focused(drawn, { ...drawn, token: 1 }, shellInput)).toBe(1);
  });
});

// The bar mounted by React, so that its effect on the answer runs: where the keys are is the document's `activeElement`.
describe("an answer that takes Check again away", () => {
  let doc: any;
  beforeAll(() => void (doc = installFakeDom()));

  const refused: ResumePlanAnswer = { ok: false, reason: "Its directory no longer exists: C:\\gone" };
  const settle = () => new Promise((resolve) => setTimeout(resolve, 30));
  const find = (node: any, attribute: string): any =>
    node.getAttribute?.(attribute) === "t1" ? node : node.childNodes.map((child: any) => find(child, attribute)).find(Boolean);
  /** React keeps an element's props on its node, which is how a press reaches it with no events. */
  const click = (node: any) => node[Object.keys(node).find((key) => key.startsWith("__reactProps"))!].onClick();

  /** A refused bar is up. `keys` are moved to where the test says they are as the good answer lands. */
  async function answered(keys: (checkAgain: unknown) => unknown, { press = true } = {}) {
    const { createRoot } = await import("react-dom/client");
    const container = doc.createElement("div");
    const root = createRoot(container);
    const draw = async (next: ResumePlanAnswer) => {
      root.render(<ResumeBar row={row()} answer={next} onResume={() => {}} onCheckAgain={() => {}} />);
      await settle();
    };
    await draw(refused);
    const checkAgain = find(container, "data-check-again");
    const focus = vi.spyOn(find(container, "data-resume"), "focus");
    doc.activeElement = checkAgain;
    if (press) click(checkAgain);
    doc.activeElement = keys(checkAgain);
    await draw(answer(harness));
    root.unmount();
    doc.activeElement = doc.body;
    return focus;
  }

  it("gives Resume the keys where Check again still has them", async () => {
    expect(await answered((checkAgain) => checkAgain)).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["the body", () => doc.body],
    ["no element", () => null],
  ])("gives Resume the keys where a press left them on %s", async (_name, keys) => {
    expect(await answered(keys)).toHaveBeenCalledTimes(1);
  });

  it("leaves the keys where the person has moved on to (#669)", async () => {
    expect(await answered(() => doc.createElement("textarea"))).not.toHaveBeenCalled();
  });

  // A page is a webview of its own: the document goes on naming the button, and the keys aren't there (#556).
  it("leaves the keys in a browser page (#669)", async () => {
    dispatchPage({ type: "opening", key: "p1" });
    dispatchPage({ type: "focus", key: "p1", focused: true });
    try {
      expect(focusedPage()).toBe("p1");
      expect(await answered((checkAgain) => checkAgain)).not.toHaveBeenCalled();
    } finally {
      dispatchPage({ type: "closed", key: "p1" });
    }
  });

  // The bar asks again by itself (#548), so "Check again" can go while it holds the keys though nobody pressed it.
  it("hands the keys to Resume where Check again goes with them unpressed, and only then", async () => {
    expect(await answered((checkAgain) => checkAgain, { press: false })).toHaveBeenCalledTimes(1);
    expect(await answered(() => doc.body, { press: false })).not.toHaveBeenCalled();
  });
});
