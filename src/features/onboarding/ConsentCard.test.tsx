import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { nameContainsLabel } from "../../lib/labelInName";
import { ConsentCard } from "./ConsentCard";
import { CONSENT } from "./fixtures";
import { elements } from "../../test/hooks";
import { Switch } from "../../components/Switch/Switch";
import type { Capability } from "./consent";

const on = { status: true, approve: true, statusline: true, skill: false };

describe("ConsentCard", () => {
  function switches(value: typeof on, offer?: Capability[]) {
    let tree: ReturnType<typeof ConsentCard>;
    const changes: Array<[Capability, boolean]> = [];
    function Capture() {
      tree = ConsentCard({ scenario: CONSENT.claude, on: value, offer, onSwitch: (c, v) => changes.push([c, v]) });
      return tree;
    }
    const html = renderToStaticMarkup(<Capture />);
    return { html, changes, toggle: (label: string, checked: boolean) => elements(tree).find((e) => e.type === Switch && e.props.label === label)!.props.onChange(checked) };
  }
  it("turns live status on when approval is enabled", () => {
    const card = switches({ status: false, approve: false, statusline: false, skill: false });
    card.toggle("Approve from anywhere", true);
    expect(card.changes).toEqual([["status", true], ["approve", true]]);
    expect(card.html).toContain("Approve from anywhere needs live status to know when a request is answered.");
  });
  it("turns approval off when live status is disabled", () => {
    const card = switches(on);
    card.toggle("Show status and context", false);
    expect(card.changes).toEqual([["approve", false], ["status", false]]);
  });
  it("leaves the approval-only upgrade request intact", () => {
    const card = switches({ status: false, approve: false, statusline: false, skill: false }, ["approve"]);
    card.toggle("Approve from anywhere", true);
    expect(card.changes).toEqual([["approve", true]]);
  });
  it("says under the diff when a one-line file is laid out over several lines", () => {
    const sentence = "This file was on one line. Marshell lays it out over several lines.";
    const spread = { ...CONSENT.claude, plan: { ...CONSENT.claude.plan, oneLineSpread: true } };
    expect(renderToStaticMarkup(<ConsentCard scenario={spread} on={on} open />)).toContain(sentence);
    expect(renderToStaticMarkup(<ConsentCard scenario={CONSENT.claude} on={on} open />)).not.toContain(sentence);
  });
  it("says what will change in plain words, with the backup and the way out", () => {
    const h = renderToStaticMarkup(<ConsentCard scenario={CONSENT.claude} on={on} />);
    expect(h).toContain("Add 11 hook entries and chain your status line");
    expect(h).toContain("A backup is saved first");
    expect(h).toContain(".marshell\\snapshots");
    expect(h).toContain("removes the hook entries it added and puts your own status line back from statusline-chain.json and deletes that file");
    expect(h).toContain("Skip: use limited status");
  });
  it("says what Copilot CLI's row loses when the person keeps their own status line as it is", () => {
    const copilot = { ...CONSENT.claude, detection: { ...CONSENT.claude.detection, cli: "copilot" as const } };
    const note = "With your own status line left as it is, a Copilot CLI row reads Ended after /clear until your next prompt.";
    const card = (scenario: typeof CONSENT.claude, value: typeof on) => renderToStaticMarkup(<ConsentCard scenario={scenario} on={value} />);
    expect(card(copilot, { ...on, approve: false, statusline: false })).toContain(note);
    expect(card(copilot, { ...on, approve: false })).not.toContain(note);
    expect(card(copilot, { ...on, approve: false, status: false, statusline: false })).not.toContain(note);
    expect(card(CONSENT.claude, { ...on, statusline: false })).not.toContain(note);
  });
  it("Copilot's card has no approve-needs-status line", () => {
    const line = "Approve from anywhere needs live status to know when a request is answered.";
    const copilot = { ...CONSENT.claude, detection: { ...CONSENT.claude.detection, cli: "copilot" as const } };
    expect(renderToStaticMarkup(<ConsentCard scenario={copilot} on={on} />)).not.toContain(line);
    // Claude Code's approve switch works, so its card still says what it needs.
    expect(renderToStaticMarkup(<ConsentCard scenario={CONSENT.claude} on={on} />)).toContain(line);
  });
  it("has a switch for each capability and explains an unavailable one", () => {
    const h = renderToStaticMarkup(<ConsentCard scenario={CONSENT.codex} on={on} />);
    expect(h.match(/role="switch"/g)).toHaveLength(4);
    expect(h).toContain("Codex has no status line to chain.");
  });
  it("shows the skill problem in place of the switch for a skill Marshell can't touch", () => {
    const d = { ...CONSENT.claude.detection, skill: "unavailable" as const, skillPath: "C:\h\SKILL.md", skillProblem: "Marshell will not edit C:\h\SKILL.md: No." };
    const h = renderToStaticMarkup(<ConsentCard scenario={{ ...CONSENT.claude, detection: d }} on={{ ...on, skill: true }} open />);
    expect(h).not.toContain("Install the marshell skill");
    expect(h).not.toContain("Teaches");
    expect(h).toContain("Marshell will not edit C:\h\SKILL.md: No.");
    expect(h).toContain('class="consent__meta"');
    expect(h).not.toContain(`Exact changes to ${d.configPath} and`);
  });
  it("names the skill file in the diff label when the skill is added or updated", () => {
    const skill = { ...CONSENT.claude.detection, skill: "none" as const, skillPath: "C:\h\.claude\skills\marshell\SKILL.md" };
    const one = renderToStaticMarkup(<ConsentCard scenario={{ ...CONSENT.claude, detection: skill }} on={{ ...on, skill: true }} open />);
    expect(one).toContain(`Exact changes to ${skill.configPath} and ${skill.skillPath}`);
    const agy = { ...CONSENT.antigravity.detection, skill: "outdated" as const, skillPath: "C:\h\skills\SKILL.md" };
    const three = renderToStaticMarkup(<ConsentCard scenario={{ ...CONSENT.antigravity, detection: agy }} on={{ ...on, skill: true }} open />);
    expect(three).toContain(`Exact changes to ${agy.hooks!.path}, ${agy.configPath} and ${agy.skillPath}`);
    const installed = renderToStaticMarkup(<ConsentCard scenario={{ ...CONSENT.claude, detection: { ...skill, skill: "installed" } }} on={{ ...on, skill: true }} open />);
    expect(installed).not.toContain(skill.skillPath);
    expect(renderToStaticMarkup(<ConsentCard scenario={{ ...CONSENT.claude, detection: skill }} on={on} open />)).not.toContain(skill.skillPath);
  });
  it("names both Antigravity files: hooks in its shared hooks.json, the status line in its own settings", () => {
    const h = renderToStaticMarkup(<ConsentCard scenario={CONSENT.antigravity} on={on} open />);
    expect(h).toContain("Add 5 hook entries in C:\\Users\\Home Office\\.gemini\\config\\hooks.json (a new file) and chain your status line in C:\\Users\\Home Office\\.gemini\\antigravity-cli\\settings.json.");
    expect(h).toContain("Exact changes to C:\\Users\\Home Office\\.gemini\\config\\hooks.json and C:\\Users\\Home Office\\.gemini\\antigravity-cli\\settings.json");
    expect(h).toContain("<code>hooks.json</code> is a new file, so it needs no backup.");
    expect(h).not.toContain("verified when the adapter is built");
    expect(h).not.toContain("/hooks");
  });
  it("backs up an existing hooks.json too, and names files the same way with either slash", () => {
    const d = CONSENT.antigravity.detection;
    const h = renderToStaticMarkup(<ConsentCard scenario={{ ...CONSENT.antigravity, detection: { ...d, hooks: { path: "/home/u/.gemini/config/hooks.json", exists: true } } }} on={on} />);
    expect(h).toContain("Backups of both files are saved first, in <code>C:\\Users\\Home Office\\.marshell\\snapshots\\2026-10-10T20-15</code>.");
    expect(h).not.toContain("is a new file");
    const fresh = renderToStaticMarkup(<ConsentCard scenario={{ ...CONSENT.antigravity, detection: { ...d, hooks: { path: "/home/u/.gemini/config/hooks.json", exists: false } } }} on={on} />);
    expect(fresh).toContain("<code>hooks.json</code> is a new file, so it needs no backup.");
  });
  it("offers to hand the mode to Marshell when the CLI's own settings skip every prompt, and says what that setting does", () => {
    const h = renderToStaticMarkup(<ConsentCard scenario={CONSENT.antigravityHandOver} on={on} />);
    expect(h).toContain("Let Marshell set the mode");
    expect(h).toContain("Antigravity CLI is set to skip every permission prompt (<code>dangerouslySkipPermissions</code>), so Marshell can&#x27;t ask you about anything.");
    expect(h).toContain("Turning it off lets each terminal&#x27;s mode decide; Bypass keeps today&#x27;s behaviour.");
    expect(h.match(/role="switch"/g)).toHaveLength(5);
    // The switch shows the plan's choice: on here, so the headline and the diff turn the setting off.
    const handOver = /<input([^>]*)>(?:(?!<input)[\s\S])*?Let Marshell set the mode/.exec(h)![1]!;
    expect(handOver).toContain('checked=""');
    // Without such a setting there is nothing to hand over.
    expect(renderToStaticMarkup(<ConsentCard scenario={CONSENT.antigravity} on={on} />)).not.toContain("Let Marshell set the mode");
    expect(renderToStaticMarkup(<ConsentCard scenario={CONSENT.claude} on={on} />)).not.toContain("Let Marshell set the mode");
  });
  it("a_deleted_file_is_named_as_deleted", () => {
    const plan = { ...CONSENT.antigravity.plan, deleted: ["C:\\Users\\Home Office\\.gemini\\config\\hooks.json"] };
    const h = renderToStaticMarkup(<ConsentCard scenario={{ ...CONSENT.antigravity, plan }} on={on} open />);
    expect(h).toContain("<code>hooks.json</code> will be deleted");
    expect(h.indexOf("will be deleted")).toBeLessThan(h.indexOf("diff__lines"));
    expect(renderToStaticMarkup(<ConsentCard scenario={CONSENT.antigravity} on={on} open />)).not.toContain("will be deleted");
  });
  it("hides the diff until asked, then shows the exact change", () => {
    expect(renderToStaticMarkup(<ConsentCard scenario={CONSENT.claude} on={on} />)).not.toContain("diff__lines");
    const h = renderToStaticMarkup(<ConsentCard scenario={CONSENT.claude} on={on} open />);
    expect(h).toContain("diff__lines");
    expect(h).toContain("marshell-hook.exe");
  });
  it("adds the trust step for Codex", () => {
    const h = renderToStaticMarkup(<ConsentCard scenario={CONSENT.codex} on={on} />);
    expect(h).toContain("Trust all and continue");
  });
  it("replaces the controls with the reason when the file cannot be edited", () => {
    const h = renderToStaticMarkup(<ConsentCard scenario={CONSENT.unparsableAntigravity} on={on} />);
    expect(h).toContain("does not parse");
    expect(h).not.toContain('role="switch"');
    expect(h).toContain("Skip: use limited status");
  });
  it("lists a managed file read-only and offers no control for it", () => {
    const h = renderToStaticMarkup(<ConsentCard scenario={CONSENT.claudeManaged} on={on} />);
    expect(h).toContain("managed-settings.json");
    expect(h).toContain("Marshell can&#x27;t change it");
  });
  it("names its buttons from the text they show", () => {
    const h = renderToStaticMarkup(<ConsentCard scenario={CONSENT.claude} on={on} />);
    for (const b of h.match(/<button[\s\S]*?<\/button>/g) ?? []) expect(nameContainsLabel(b)).toBe(true);
  });
  it("leaves out a capability that is not offered", () => {
    const h = renderToStaticMarkup(<ConsentCard scenario={CONSENT.claude} on={on} offer={["status", "statusline"]} />);
    expect(h).not.toContain("Approve from anywhere");
    expect(h.match(/role="switch"/g)).toHaveLength(2);
  });
  it("offers no status line switch when the user has none", () => {
    const d = { ...CONSENT.claude.detection, hasOwnStatusLine: false };
    const h = renderToStaticMarkup(<ConsentCard scenario={{ ...CONSENT.claude, detection: d }} on={on} offer={["status", "statusline"]} />);
    expect(h).not.toContain("Keep my status line working");
    expect(h).toContain("and a status line in");
  });
  it("on a conflict offers Review the difference and Reload, and no apply button", () => {
    const h = renderToStaticMarkup(<ConsentCard scenario={CONSENT.claude} on={on} onApply={() => {}} conflict={{ onReload: () => {} }} />);
    expect(h).toContain("Review the difference");
    expect(h).toContain(">Reload<");
    expect(h).not.toContain("consent__apply");
  });
  it("has an apply button that busy disables, and an error that is an alert", () => {
    const idle = renderToStaticMarkup(<ConsentCard scenario={CONSENT.claude} on={on} onApply={() => {}} />);
    expect(idle).toContain("consent__apply");
    expect(idle).not.toContain('role="alert"');
    const busy = renderToStaticMarkup(<ConsentCard scenario={CONSENT.claude} on={on} onApply={() => {}} busy error="Disk full" />);
    expect(/<button[^>]*consent__apply[^>]*disabled/.test(busy)).toBe(true);
    expect(busy).toMatch(/role="alert"[^>]*>Disk full/);
  });
});
