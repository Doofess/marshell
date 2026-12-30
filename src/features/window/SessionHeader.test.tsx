import type { ComponentProps } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { Profile } from "../../generated/Profile";
import type { SessionInfo } from "../../generated/SessionInfo";
import { SessionRow } from "../sidebar/SessionRow";
import { toRow } from "../sessions/toRow";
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
  it("shows name, project and branch, mode, model and effort, subagents and ports in one bar", () => {
    for (const s of ["api-server", "my-app", "feat/auth-flow", "Plan", "Opus 5.5", "high", "2 subagents", "localhost:3000"]) expect(h, s).toContain(s);
  });
  it("draws no context ring for a terminal whose context use is known, while its row still does (#784)", () => {
    expect(row("working").contextPct).toBe(42);
    expect(h).not.toContain("context-ring");
    expect(h).not.toContain("Context 42% used");
    expect(renderToStaticMarkup(<SessionRow row={row("working")} density="comfortable" />)).toContain("context-ring");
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

describe("the row and the header follow the tab's harness and directory (#413)", () => {
  const launch = "C:\\Users\\Home Office\\StackADE";
  const profile = { id: "pwsh", name: "PowerShell 7", command: ["pwsh"], family: "power_shell", cwd: null, env: [], shell_integration: true, detected: true } as Profile;
  const tab = (patch: Partial<SessionInfo>): SessionInfo =>
    ({ tab_id: "t1", name: "PowerShell 7", agent: null, profile_id: "pwsh", cwd: launch, project: launch, subfolder: "", mode: null, state: { kind: "running" }, command: { kind: "unknown" }, paused: false, elevated: false, foreground: null, live: null, activity: null, status_note: null, muted: false, attention: null, stuck: null, ...patch }) as SessionInfo;

  it("the owner's case: Claude Code in claude-setup reads Claude Code and claude-setup in the header and the row", () => {
    const m = toRow(tab({ name: "Claude Code", harness: "claude", current_dir: "C:\\dev\\claude-setup" }), [profile]);
    const header = renderToStaticMarkup(<SessionHeader row={m} />);
    expect(header).toContain('data-agent="claude"');
    expect(header).toContain(">Claude Code<");
    expect(header).toContain(">claude-setup<");
    expect(header).not.toContain("StackADE");
    const line = renderToStaticMarkup(<SessionRow row={m} density="comfortable" />);
    expect(line).toContain('data-agent="claude"');
    expect(line).toContain(">claude-setup<");
  });
  it("the row's second line says SSH : user@host → path, and goes back to the shell's own when ssh exits", () => {
    const ssh = tab({ ssh: { target: { user: "me", host: "box" }, directory: "/srv/app" } });
    expect(renderToStaticMarkup(<SessionRow row={toRow(ssh, [profile])} density="comfortable" />)).toContain("SSH : me@box → /srv/app");
    expect(renderToStaticMarkup(<SessionRow row={toRow(tab({}), [profile])} density="comfortable" />)).not.toContain("SSH");
    expect(renderToStaticMarkup(<SessionRow row={toRow(tab({ ssh: { target: { user: "me", host: "box" } } }), [profile])} density="comfortable" />)).toMatch(/SSH : me@box</);
  });
  it("shows no mode chip on a launched tab whose harness has gone while its shell stays (ruling 51)", () => {
    const header = (patch: Partial<SessionInfo>) => renderToStaticMarkup(<SessionHeader row={toRow(tab({ agent: "claude", mode: "plan", ...patch }), [profile])} onMode={() => {}} />);
    expect(header({ harness: "claude" })).toContain(">Plan<");
    expect(header({})).not.toContain(">Plan<");
  });
  it("a name the person typed stays on both the row and the header while a harness runs", () => {
    const m = toRow(tab({ name: "api work", harness: "codex" }), [profile]);
    expect(renderToStaticMarkup(<SessionHeader row={m} />)).toContain(">api work<");
    expect(renderToStaticMarkup(<SessionRow row={m} density="comfortable" />)).toContain(">api work<");
  });
});
