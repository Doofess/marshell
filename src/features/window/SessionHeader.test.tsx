import type { ComponentProps } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { FIXTURES } from "../sidebar/fixtures";
import { terminalLabel } from "../sidebar/labels";
import { SessionHeader, headerDanger, modeLabel } from "./SessionHeader";

const row = (id: string) => FIXTURES.find((f) => f.id === id)!;

describe("modeLabel / headerDanger", () => {
  it("names each mode", () => {
    expect(modeLabel("manual")).toBe("Manual");
    expect(modeLabel("plan")).toBe("Plan");
    expect(modeLabel("auto-edit")).toBe("Auto-edit");
    expect(modeLabel("full-auto")).toBe("Full auto");
    expect(modeLabel("bypass")).toBe("Bypass");
    expect(modeLabel(undefined)).toBe("–");
  });
  it("names Don't ask, a mode Claude Code reports, without the danger outline", () => {
    expect(modeLabel("dont-ask")).toBe("Don't ask");
    expect(headerDanger("dont-ask")).toBe(false);
    const html = renderToStaticMarkup(<SessionHeader row={{ ...row("working"), mode: "dont-ask" }} />);
    expect(html).toContain("Don&#x27;t ask");
    expect(html).not.toContain("data-danger");
  });
  it("outlines the header in red only for bypass and auto", () => {
    expect(headerDanger("bypass")).toBe(true);
    expect(headerDanger("full-auto")).toBe(true);
    expect(headerDanger("auto-edit")).toBe(false);
    expect(headerDanger("plan")).toBe(false);
    expect(headerDanger(undefined)).toBe(false);
  });
});

describe("SessionHeader: Run and Stop", () => {
  const w = (control?: ComponentProps<typeof SessionHeader>["scriptControl"]) =>
    renderToStaticMarkup(<SessionHeader row={row("working")} ports={[{ port: 3000, url: "http://localhost:3000/" }]} {...(control === undefined ? {} : { scriptControl: control })} onRun={() => {}} onStop={() => {}} />);
  it("shows no button without a run script", () => {
    const out = w();
    expect(out).not.toContain(">Run<");
    expect(out).not.toContain(">Stop<");
  });
  it("shows Run after the port chips, with the script as its title", () => {
    const out = w({ kind: "run", script: "pnpm dev" });
    expect(out).toMatch(/<button[^>]*title="pnpm dev"[^>]*>Run<\/button>/);
    expect(out.indexOf("localhost:3000")).toBeLessThan(out.indexOf(">Run<"));
  });
  it("shows Stop, not Run, when the repo's run session is going", () => {
    const out = w({ kind: "stop", script: "pnpm dev", tabId: "r1" });
    expect(out).toContain(">Stop<");
    expect(out).not.toContain(">Run<");
  });
  it("shows no button when the window gives no handler", () => {
    expect(renderToStaticMarkup(<SessionHeader row={row("working")} scriptControl={{ kind: "run", script: "pnpm dev" }} />)).not.toContain(">Run<");
  });
});

describe("SessionHeader", () => {
  const h = renderToStaticMarkup(<SessionHeader row={row("working")} ports={[{ port: 3000, url: "http://localhost:3000/" }]} />);
  it("says one subagent in the singular", () => {
    const one = renderToStaticMarkup(<SessionHeader row={{ ...row("working"), subagents: 1 }} />);
    expect(one).toContain("1 subagent<");
  });
  it("shows name, project and branch, mode, model and effort, subagents, context and ports in one bar", () => {
    for (const s of ["api-server", "my-app", "feat/auth-flow", "Plan", "Opus 5.5", "high", "2 subagents", "Context 42% used", "localhost:3000"]) expect(h, s).toContain(s);
  });
  it("leaves out what is unknown: no dash, no guess (the user's rule for every unknown value)", () => {
    const u = renderToStaticMarkup(<SessionHeader row={row("unknown")} />);
    expect(u).not.toContain("–");
    expect(u).not.toContain("subagents");
    expect(u).not.toContain("session-header__meta");
    expect(u).not.toContain('class="chip"');
  });
  it("shows a model alone, or an effort alone, without a dangling separator", () => {
    const m = renderToStaticMarkup(<SessionHeader row={{ ...row("unknown"), model: "Opus 5.5" }} />);
    expect(m).toContain("Opus 5.5");
    expect(m).not.toContain("Opus 5.5 ·");
    const e = renderToStaticMarkup(<SessionHeader row={{ ...row("unknown"), effort: "high" }} />);
    expect(e).toContain(">high<");
    expect(e).not.toContain("· high");
  });
  it("says a Claude Code session's mode is the one it last reported, since the row follows it", () => {
    expect(h).toContain('aria-label="Mode: Plan, as Claude Code last reported."');
    expect(h).toContain('title="Mode: Plan, as Claude Code last reported."');
  });
  it("says a Qwen Code terminal's mode is the one it started in: a recognised harness since #360, it reports none", () => {
    const q = renderToStaticMarkup(<SessionHeader row={{ ...row("idle"), agent: "qwen", mode: "full-auto" }} />);
    expect(q).toContain("Started in Full auto.");
    expect(q).not.toContain("as Qwen Code last reported");
  });

  it("says another agent's mode is the one the session started in, since a change inside that harness is not tracked", () => {
    const c = renderToStaticMarkup(<SessionHeader row={{ ...row("idle"), mode: "plan" }} />);
    expect(c).toContain('aria-label="Started in Plan. A change made inside the harness isn&#x27;t shown yet."');
    expect(c).toContain('title="Started in Plan. A change made inside the harness isn&#x27;t shown yet."');
  });
  it("is a button that opens the mode menu when the window can restart, so its label is announced", () => {
    const b = renderToStaticMarkup(<SessionHeader row={row("working")} onMode={() => {}} />);
    expect(b).toMatch(/<button[^>]*aria-label="Mode: Plan, as Claude Code last reported\."/);
    expect(b).toContain('aria-haspopup="menu"');
  });
  it("is marked red for a bypass session", () => {
    expect(renderToStaticMarkup(<SessionHeader row={row("bypass")} />)).toContain("data-danger");
    expect(h).not.toContain("data-danger");
  });
  it("labels an elevated session for the whole header", () => {
    expect(renderToStaticMarkup(<SessionHeader row={row("elevated")} />)).toContain("Administrator");
  });
  it("is a labelled banner-level region", () => {
    expect(h).toContain('role="group"');
    expect(h).toContain(`aria-label="${terminalLabel(row("working"))}"`);
    expect(h).not.toMatch(/session-number/);
  });
});
