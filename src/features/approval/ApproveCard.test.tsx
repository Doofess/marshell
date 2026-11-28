import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { APPROVALS } from "./fixtures";
import type { PermissionView } from "../../generated/PermissionView";
import type { RowModel } from "../sidebar/types";
import { terminalLabel } from "../sidebar/labels";
import { ApproveCard } from "./ApproveCard";
import { keyAction } from "./arming";
import { toRequest } from "./fromCore";
import type { ApprovalRequest } from "./types";

const html = (r: ApprovalRequest, p: Partial<Parameters<typeof ApproveCard>[0]> = {}) => renderToStaticMarkup(<ApproveCard request={r} {...p} />);

describe("ApproveCard: a safe request", () => {
  const h = html(APPROVALS.safeBash);
  it("says who, what and for how long", () => {
    expect(h).toContain("billing");
    expect(h).toContain("Run a command");
    expect(h).toContain("1m");
    expect(h).toContain("npm test");
  });
  it("offers Deny, Allow once, the exact Always rule and Answer in terminal, each with its key", () => {
    expect(h).toContain("Deny");
    expect(h).toContain("Allow once");
    expect(h).toContain("Bash(npm test:*)");
    expect(h).toContain("in this project");
    expect(h).toContain("Answer in terminal");
    for (const k of ["N", "Y", "A", "T"]) expect(h).toContain(`<kbd class="approve-card__kbd" aria-hidden="true">${k}</kbd>`);
  });
  it("is a labelled group a screen reader can find", () => {
    expect(h).toContain('role="group"');
    expect(h).toContain(`aria-label="${terminalLabel(APPROVALS.safeBash.session)}: Run a command`);
    expect(h).not.toContain("session-number");
    expect(html({ ...APPROVALS.safeBash, session: { ...APPROVALS.safeBash.session, project: "my-app" } })).toContain('aria-label="my-app · billing: Run a command');
    expect(h).toContain('tabindex="0"');
  });
  it("does not show the cwd when it matches the session's", () => {
    expect(h).not.toContain("approve-card__cwd");
  });
});

describe("ApproveCard: an Antigravity request", () => {
  const agy: ApprovalRequest = { ...APPROVALS.safeBash, session: { ...APPROVALS.safeBash.session, agent: "antigravity" } };
  it("an_antigravity_card_shows_its_command", () => {
    const h = html(agy);
    expect(h).toContain("Run a command");
    expect(h).toContain("npm test");
    expect(h).toContain('data-agent="antigravity"');
  });
  it("an_antigravity_card_offers_allow_and_deny_only: no Always allow, even with a rule, and no Answer in terminal", () => {
    const h = html(agy);
    expect(agy.alwaysRule).toBeDefined();
    expect(h).toContain("Allow once");
    expect(h).toContain("Deny");
    expect(h).not.toContain("Always allow");
    expect(h).not.toContain("Answer in terminal");
    expect(h).not.toContain('aria-keyshortcuts="A"');
    expect(h).not.toContain('aria-keyshortcuts="T"');
    // Both answers are buttons, so Tab reaches them.
    expect(h).toMatch(/<button[^>]*data-kind="deny"/);
    expect(h).toMatch(/<button[^>]*data-kind="allow"/);
    const risky = html({ ...agy, risk: { level: "risky", reason: "Deletes files recursively" } });
    expect(risky).toContain("Hold to allow");
    expect(risky).not.toContain("Answer in terminal");
  });
  it("an_antigravity_card_says_it_denies_when_it_runs_out", () => {
    // The core's hold (120 s by default) less the 65 s it has waited.
    expect(html({ ...agy, holdMs: 120_000 })).toContain("Denies in 55 s");
    expect(html({ ...agy, holdMs: 120_000, waitingMs: 119_100 })).toContain("Denies in 1 s");
    expect(html({ ...agy, holdMs: 120_000, waitingMs: 200_000 })).toContain("Denies in 0 s");
    // No deadline from the core: no number is guessed.
    expect(html(agy)).not.toContain("Denies in");
    expect(html({ ...APPROVALS.safeBash, holdMs: 120_000 })).not.toContain("Denies in");
  });
});

describe("ApproveCard: a Qwen request", () => {
  const qwen: ApprovalRequest = { ...APPROVALS.safeBash, session: { ...APPROVALS.safeBash.session, agent: "qwen" } };
  it("a Qwen card has Allow and Deny and no Always allow", () => {
    const h = html(qwen);
    expect(qwen.alwaysRule).toBeDefined();
    expect(h).toContain('data-agent="qwen"');
    expect(h).toContain("Allow once");
    expect(h).toContain("Deny");
    expect(h).not.toContain("Always allow");
    expect(h).not.toContain('aria-keyshortcuts="A"');
    // Its own class, so the lane shows the whole sentence instead of clipping it to one line as it does a path.
    // A sentence, not a path: it doesn't take the folder line's class (monospace, cut to one line in the lane).
    expect(h).toContain('<p class="approve-card__note">Qwen Code can&#x27;t keep an always-allow rule from Marshell. Allow this once instead.</p>');
    expect(keyAction("a", { risky: false, armed: true, truncated: false, expanded: false, hasAlways: false, noTerminal: false })).not.toBe("always");
  });
  it("a released Qwen card says it is asking in its own terminal now", () => {
    const h = html({ ...qwen, state: { phase: "released", afterMs: 120_000 } });
    expect(h).toContain("asking in its own terminal now");
    expect(h).not.toContain("denied it");
  });
});

describe("ApproveCard: a Codex request", () => {
  it("a Codex card offers no Always allow", () => {
    const { alwaysRule: _rule, ...rest } = APPROVALS.safeBash;
    const h = html({ ...rest, session: { ...rest.session, agent: "codex" } });
    expect(h).toContain("Allow once");
    expect(h).not.toContain("Always allow");
    expect(h).not.toContain('<kbd class="approve-card__kbd" aria-hidden="true">A</kbd>');
  });
});

describe("ApproveCard: a risky request", () => {
  const h = html(APPROVALS.riskyBash);
  it("states the plain reason, with a warning glyph", () => {
    expect(h).toContain("Deletes files recursively outside this project");
    expect(h).toContain('data-kind="caution"');
    expect(h).toContain('data-risk="risky"');
  });
  it("turns Allow into a hold with a progress ring, and hides Always", () => {
    expect(h).toContain("Hold to allow");
    expect(h).toContain("approve-card__ring");
    expect(h).not.toContain("Always allow");
  });
  it("shows the cwd when it differs from the session's", () => {
    expect(h).toContain("approve-card__cwd");
    expect(h).toContain("C:/dev/my-app/packages/web");
  });
  it("draws the hold progress", () => {
    expect(html(APPROVALS.riskyBash, { holdProgress: 0.5 })).toContain('stroke-dasharray="18.84955592153876 37.69911184307752"');
  });
});

describe("ApproveCard: payloads", () => {
  it("collapses a 40-line command and offers the real total", () => {
    const h = html(APPROVALS.longCommand);
    expect(h).toContain("data-collapsed");
    expect(h).toContain("Show all 40 lines (Space)");
  });
  it("shows everything once expanded", () => {
    const h = html(APPROVALS.longCommand, { expanded: true });
    expect(h).not.toContain("data-collapsed");
    expect(h).not.toContain("Show all");
  });
  it("marks diff lines with a sign as well as a colour", () => {
    const h = html(APPROVALS.edit);
    expect(h).toContain('data-kind="add"');
    expect(h).toContain('data-kind="del"');
    expect(h).toContain("+ ");
    expect(h).toContain("- ");
    expect(h).toContain("Edit src/auth.ts (+12 \u22123)");
  });
  it("shows MCP arguments as key: value", () => {
    expect(html(APPROVALS.mcp)).toContain("title: Upgrade aws provider to 6.x");
  });
  it("labels a new file as Create", () => {
    expect(html(APPROVALS.writeNew)).toContain("Create .env.example");
  });
  it("renders hostile text as text, never as markup (review focus 1)", () => {
    const evil: ApprovalRequest = { ...APPROVALS.safeBash, detail: { kind: "bash", command: `echo "<img src=x onerror=alert(1)>" ${"A".repeat(300)} \u8a8d\u8a3c \u062e\u0627\u062f\u0645` } };
    const h = html(evil);
    expect(h).not.toContain("<img");
    expect(h).toContain("&lt;img");
    expect(h).toContain('dir="auto"');
  });
});

describe("ApproveCard: a question", () => {
  const h = html(APPROVALS.question);
  it("shows the question and one button per answer, with no Allow", () => {
    expect(h).toContain("Which AWS region should the new provider config target?");
    for (const o of ["us-east-1", "eu-west-1", "ap-southeast-2"]) expect(h).toContain(o);
    expect(h).not.toContain("Allow once");
  });
  it("still offers the terminal", () => {
    expect(h).toContain("Answer in terminal");
  });
});

describe("ApproveCard: after the request", () => {
  it("shows a one-line receipt, no buttons and no undo", () => {
    const h = html(APPROVALS.receipt);
    expect(h).not.toContain('role="status"');
    expect(h).toContain("Allowed \u00b7 npm test");
    expect(h).not.toContain("<button");
    expect(h.toLowerCase()).not.toContain("undo");
  });
  it("shows a denied receipt", () => {
    const denied: ApprovalRequest = { ...APPROVALS.receipt, state: { phase: "decided", verdict: "denied" } };
    expect(html(denied)).toContain("Denied \u00b7 npm test");
  });
  it("says it was answered in the terminal", () => {
    expect(html(APPROVALS.answeredInTerminal)).toContain("Answered in terminal \u00b7 npm test");
  });
  it("says a timed-out request moved to the terminal, naming the agent and the wait", () => {
    const h = html(APPROVALS.released);
    expect(h).toContain("Timed out after 2m");
    expect(h).toContain("Claude is asking in its own terminal now");
  });
  it("can mark the receipt as leaving", () => {
    expect(html(APPROVALS.receipt, { exiting: true })).toContain("data-exiting");
  });
});

describe("ApproveCard: arming", () => {
  it("marks every action as inert before the delay ends", () => {
    const h = html(APPROVALS.safeBash, { armed: false });
    expect((h.match(/aria-disabled="true"/g) ?? []).length).toBeGreaterThanOrEqual(4);
  });
  it("is live once armed", () => {
    expect(html(APPROVALS.safeBash)).not.toContain('aria-disabled="true"');
  });
});

describe("ApproveCard: markup hygiene", () => {
  it("never puts a literal colour in markup", () => {
    for (const r of Object.values(APPROVALS)) expect(html(r)).not.toMatch(/#[0-9a-f]{3,8}\b|rgb\(|oklch\(/i);
  });
  it("never uses clever copy", () => {
    for (const r of Object.values(APPROVALS)) {
      const h = html(r).toLowerCase();
      expect(h).not.toContain("successfully");
      expect(h).not.toContain("oops");
    }
  });
});

describe("ApproveCard: the vendor's colour", () => {
  it("carries the session's agent, so its badge and receipt glyphs take the vendor's colour like the rows do", () => {
    expect(html(APPROVALS.safeBash)).toContain('data-agent="claude"');
    expect(html(APPROVALS.longCommand)).toContain('data-agent="antigravity"');
    expect(html(APPROVALS.writeNew)).toContain('data-agent="codex"');
    for (const r of [APPROVALS.receipt, APPROVALS.answeredInTerminal, APPROVALS.released]) expect(html(r)).toContain(`data-agent="${r.session.agent}"`);
  });
});

describe("ApproveCard: a session running as administrator", () => {
  it("an_elevated_card_has_the_shield_and_no_always_allow", () => {
    const h = html({ ...APPROVALS.safeBash, elevated: true });
    expect(h).toContain('data-kind="elevated"');
    expect(h.indexOf('data-kind="elevated"')).toBeLessThan(h.indexOf("approve-card__name"));
    expect(h).not.toContain("Always allow");
    expect(h).not.toContain('aria-keyshortcuts="A"');
    expect(h).toContain("Allow once");
    const plain = html(APPROVALS.safeBash);
    expect(plain).toContain("Always allow");
    expect(plain).not.toContain('data-kind="elevated"');
  });
  it("the key map drops the Always key", () => {
    const ctx = { risky: false, armed: true, truncated: false, expanded: false, noTerminal: false };
    expect(keyAction("a", { ...ctx, hasAlways: true })).toBe("always");
    expect(keyAction("a", { ...ctx, hasAlways: false })).toBeNull();
  });
  it("comes from the row", () => {
    const view = { rid: "r", tab: "t", agent: "claude", at_ms: 0, deadline_ms: null, risk: null, always_rule: "Bash(ls:*)", detail: { kind: "other", tool: "X", args: [] } } as unknown as PermissionView;
    const row = { id: "t", name: "infra", project: "p", projectKey: "p", agent: "claude", status: "idle", phrase: "", elevated: true } as RowModel;
    const r = toRequest(view, row, 10);
    expect(r.elevated).toBe(true);
    expect(r.alwaysRule).toBeUndefined();
    expect(toRequest(view, { ...row, elevated: undefined }, 10).alwaysRule).toBe("Bash(ls:*)");
  });
});
