import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { FOCUSABLE } from "../../lib/dialogFocus";
import { focusOrder } from "../../lib/focusOrder";
import { nameContainsLabel } from "../../lib/labelInName";
import { DoctorPage } from "./DoctorPage";
import { RUN_STOPPED, showProgress } from "./doctorUi";
import * as fixtures from "./fixtures";
import { DOCTOR_CLEAR, DOCTOR_CLI, DOCTOR_DRIFT, DOCTOR_FINDINGS, DOCTOR_LOADS, DOCTOR_PROBLEMS, DOCTOR_REPORT, UNDO_FIXED } from "./fixtures";
import { initialSelection } from "./report";
import type { DoctorReport } from "./types";

const noop = () => {};
type Props = Parameters<typeof DoctorPage>[0];
const page = (report: DoctorReport | null, phase: Props["phase"], extra: Partial<Props> = {}) =>
  renderToStaticMarkup(
    <DoctorPage report={report} phase={phase} selected={report ? initialSelection(report) : new Set()} nowMs={(report?.checked_at_ms ?? 0) + 12_000} onToggle={noop} onFix={noop} onRunAgain={noop} onUndo={noop} onShowDifferences={noop} onOpenAgents={noop} cliRunning={false} onRunCliDoctors={noop} measuring={false} onMeasure={noop} {...extra} />,
  );
const at = (ms: number) => UNDO_FIXED.fixed_at_ms + ms;

describe("DoctorPage", () => {
  it("groups under Broken, Waste and Info headings with counts, in that order, leaving out an empty one", () => {
    const h = page(DOCTOR_REPORT, "ready");
    const heads = [...h.matchAll(/<h2[^>]*class="doctor__group-title"[^>]*>(.*?)<\/h2>/g)].map((m) => m[1]!.replace(/<[^>]+>/g, ""));
    expect(heads).toEqual(["Broken 3", "Info 2"]);
  });
  it("drops empty groups", () => {
    const h = page(DOCTOR_PROBLEMS, "ready");
    expect(h).toContain("Broken");
    expect(h).not.toContain("Waste");
    expect(h).not.toContain(">Info<");
  });
  it("has a checkbox for fixable rows only, checked per selected, labelled by the title", () => {
    const h = page(DOCTOR_REPORT, "ready", { selected: new Set(["hooks.claude"]) });
    expect((h.match(/type="checkbox"/g) ?? []).length).toBe(3);
    expect(h).toMatch(/<label[^>]*><input[^>]*type="checkbox"[^>]*checked=""[^>]*\/>[\s\S]*?Approve from anywhere is not installed/);
    expect((h.match(/checked=""/g) ?? []).length).toBe(1);
    expect(h).not.toMatch(/Antigravity&#x27;s settings file does not parse[\s\S]{0,40}type="checkbox"/);
  });
  it("says why a row cannot be fixed and offers Open Agents on rows that ask for it", () => {
    const h = page(DOCTOR_REPORT, "ready");
    expect(h).toContain("The file does not parse (line 14).");
    expect((h.match(/>Open Agents</g) ?? []).length).toBe(1);
  });
  it("counts the selected fixable items in the fix button", () => {
    expect(page(DOCTOR_REPORT, "ready", { selected: new Set(["hooks.claude", "retention.claude"]) })).toContain("Fix 2 issues");
    expect(page(DOCTOR_REPORT, "ready", { selected: new Set(["hooks.claude"]) })).toContain("Fix 1 issue<");
  });
  it("disables the fix button at 0 selected", () => {
    const h = page(DOCTOR_REPORT, "ready", { selected: new Set() });
    expect(h).toMatch(/<button[^>]*disabled=""[^>]*>Fix 0 issues<\/button>/);
  });
  // Found in the 7a final review: with only Codex trust and the retention item left, the page offered no fix at all.
  it("offers the fix button when only an Info item can be fixed", () => {
    const retention = DOCTOR_REPORT.items.find((i) => i.id === "retention.claude")!;
    const r: DoctorReport = { ...DOCTOR_PROBLEMS, items: [...DOCTOR_PROBLEMS.items, retention] };
    const h = page(r, "ready");
    expect(h).toMatch(/<button[^>]*disabled=""[^>]*>Fix 0 issues<\/button>/);
    expect(h).not.toContain("Nothing to fix");
    expect(page(r, "ready", { selected: new Set(["retention.claude"]) })).toContain("Fix 1 issue<");
  });
  it("offers no fix button when nothing can be fixed", () => {
    const h = page(DOCTOR_PROBLEMS, "ready");
    expect(h).not.toContain("Fix 0");
    expect(h).toContain("Nothing to fix");
  });
  it("uses no severity words", () => {
    const h = page(DOCTOR_REPORT, "ready").replace(/<code[\s\S]*?<\/code>/g, "");
    expect(h).not.toMatch(/\bError\b|\bWarning\b|\bInformation\b/);
  });
  it("summarises the issues and what can be fixed", () => {
    const h = page(DOCTOR_REPORT, "ready");
    expect(h).toContain("3 issues");
    expect(h).toContain("2 can be fixed");
    expect(h).toContain("Run again");
  });
  it("running: says what is being checked and is busy, with no live region", () => {
    const h = page(null, "running", { elapsedMs: 400 });
    expect(h).toContain("Checking Claude Code, Codex and Antigravity…");
    expect(h).toContain('aria-busy="true"');
    expect(h).not.toMatch(/aria-live|role="status"|role="alert"/);
  });
  // Issue #309: opening the page showed only "Checked –" until the check it started had ended, about 50 s.
  it("running with a last report: shows its time and rows, read-only, under Checking…", () => {
    const h = page(DOCTOR_DRIFT, "running", { elapsedMs: 400, onAction: noop });
    expect(h).toContain("Checked 12 s ago");
    expect(h).toContain("Checking Claude Code, Codex and Antigravity…");
    expect(h).toContain("Broken");
    expect(h).toMatch(/<input type="checkbox"[^>]*disabled=""/);
    expect(h).not.toMatch(/<input type="checkbox"(?![^>]*disabled="")/);
    expect(h).toMatch(/<button type="button"[^>]*aria-disabled="true"[^>]*>Use this copy&#x27;s text<\/button>/);
    expect(h).not.toContain("Fix ");
    // The rows stay readable: only the first check, with nothing to show, marks the page busy.
    expect(h).not.toContain("aria-busy");
    expect(h).not.toMatch(/aria-live|role="status"|role="alert"/);
  });
  // Review of #309: the last report can be hours or days old, and "Checked 93784 s ago" read as noise.
  it("counts an older report's time in minutes, hours and days", () => {
    const checked = (ageMs: number) => page(DOCTOR_DRIFT, "running", { nowMs: DOCTOR_DRIFT.checked_at_ms + ageMs }).match(/Checked [^<]*/)![0];
    expect(checked(59_000)).toBe("Checked 59 s ago");
    expect(checked(60_000)).toBe("Checked 1 min ago");
    expect(checked(59 * 60_000 + 59_000)).toBe("Checked 59 min ago");
    expect(checked(2 * 3_600_000 + 5 * 60_000)).toBe("Checked 2 h ago");
    expect(checked(23 * 3_600_000 + 59 * 60_000)).toBe("Checked 23 h ago");
    expect(checked(26 * 3_600_000)).toBe("Checked 1 d ago");
    expect(checked(3 * 86_400_000 + 1_000)).toBe("Checked 3 d ago");
  });
  // Review of #309: when a check ends and the focused row is gone, the focus goes to the report's status line.
  it("marks each row with its item and gives the status line a focus target out of the Tab order", () => {
    const h = page(DOCTOR_REPORT, "ready");
    expect(h).toContain('<li class="doctor__row" data-doctor-item="hooks.claude"');
    expect(h).toMatch(/<p class="doctor__summary" tabindex="-1" data-doctor-status="">\d+ issues/);
    // An all-clear report's status is its empty state.
    expect(page(DOCTOR_CLEAR, "ready")).toMatch(/<div class="doctor__status" tabindex="-1" data-doctor-status=""><div class="empty-state"><p class="empty-state__title">All clear/);
    // Tab never stops on it: only the page moves the focus there.
    expect(focusOrder(h)).not.toContain("doctor__summary");
    expect(focusOrder(page(DOCTOR_CLEAR, "ready"))).not.toContain("doctor__status");
  });
  // Pre-merge review of #327, round 2: pressing Run again took the button away while the check ran, and the focus fell to
  // the body. It stays, in the same place, unavailable until the check ends.
  it("running: keeps Run again focusable and unavailable, as the only header button", () => {
    for (const report of [null, DOCTOR_DRIFT]) {
      const h = page(report, "running", { elapsedMs: 400 });
      expect(h).toContain('<button type="button" class="doctor__btn" aria-disabled="true">Run again</button>');
      expect(h).not.toMatch(/<button[^>]*disabled=""[^>]*>Run again/);
      expect(h).not.toContain("Run harness doctors");
      expect(h).not.toContain("Measure MCP servers");
    }
    expect(page(DOCTOR_DRIFT, "ready")).toContain('<button type="button" class="doctor__btn">Run again</button>');
  });
  it("running with an all-clear last report says All clear", () => {
    expect(page(DOCTOR_CLEAR, "running", { elapsedMs: 400 })).toContain("All clear");
  });
  // Pre-merge review of #327: a failed check after an all-clear report said "0 issues" instead.
  it("failed with an all-clear last report says All clear beside the reason", () => {
    const h = page(DOCTOR_CLEAR, "failed", { failure: RUN_STOPPED });
    expect(h).toContain("The doctor could not run:");
    expect(h).toMatch(/data-doctor-status=""><div class="empty-state"><p class="empty-state__title">All clear/);
    expect(h).not.toContain("0 issues");
  });
  // #353: the Doctor checks only the supported harnesses; a recognised one (Copilot CLI, Qwen Code) has no row.
  it("names only the three supported harnesses, in every report it shows", () => {
    const reports = Object.values(fixtures).filter((f): f is DoctorReport => typeof f === "object" && f !== null && "items" in f);
    expect(reports.length).toBeGreaterThan(5);
    for (const report of reports) {
      const h = page(report, "running", { elapsedMs: 400 });
      expect(h).toContain("Checking Claude Code, Codex and Antigravity…");
      expect(h).not.toMatch(/Copilot|Qwen/);
      for (const item of report.items) if (item.agent) expect(["claude", "codex", "antigravity"]).toContain(item.agent);
      // The page says harness; a product name ("Codex CLI") keeps its own word.
      for (const phase of ["ready", "running", "failed"] as const) {
        const text = page(report, phase, { elapsedMs: 400, failure: RUN_STOPPED, cliRunning: phase === "ready" }).replace(/(Codex|Antigravity) CLI/g, "");
        expect(text).not.toMatch(/\bCLIs?\b/);
      }
    }
    expect(page(DOCTOR_REPORT, "ready")).toContain(">Run harness doctors<");
  });
  it("shows nothing for the first 150 ms", () => {
    expect(showProgress(150)).toBe(false);
    expect(showProgress(151)).toBe(true);
    expect(page(null, "running", { elapsedMs: 100 })).not.toContain("Checking Claude Code");
  });
  it("all clear: says so and offers only Run again", () => {
    const h = page(DOCTOR_CLEAR, "ready");
    expect(h).toContain("All clear");
    expect(h).not.toContain("Fix ");
  });
  it("failed: gives the reason and a way to run it again", () => {
    const h = page(null, "failed", { failure: "The core is not running." });
    expect(h).toContain("The doctor could not run: The core is not running.");
    expect(h).toContain("Run again");
  });
  // Issue #309: a check that failed in the core left the page on "Checking…" for good.
  it("failed with a last report: says why beside its rows, read-only, and offers Run again", () => {
    const h = page(DOCTOR_DRIFT, "failed", { failure: RUN_STOPPED, onAction: noop });
    expect(h).toContain("Checked 12 s ago");
    expect(h).toContain("The doctor could not run: the check couldn&#x27;t finish. Marshell&#x27;s log says why.");
    expect(h).toContain(">Run again<");
    expect(h).toContain("Broken");
    expect(h).not.toMatch(/<input type="checkbox"(?![^>]*disabled="")/);
    expect(h).toMatch(/<button type="button"[^>]*aria-disabled="true"[^>]*>Use this copy&#x27;s text<\/button>/);
    expect(h).not.toContain("Fix ");
    expect(h).not.toContain("aria-busy");
  });
  it("fixed: marks the fixed rows, shows the receipt, then keeps Undo last fix in the header", () => {
    const toast = page(DOCTOR_REPORT, "fixed", { undo: UNDO_FIXED, nowMs: at(2_000) });
    expect(toast).toContain("Fixed 3 issues. 2 terminals pick this up after a restart.");
    expect(toast).toContain("Restart them");
    expect((toast.match(/data-state="fixed"/g) ?? []).length).toBe(3);
    expect(toast).toContain("3 issues · 2 fixed · 1 remains");
    const later = page(DOCTOR_REPORT, "fixed", { undo: UNDO_FIXED, nowMs: at(60_000) });
    expect(later).not.toContain("Restart them");
    expect(later).toContain("Undo last fix");
  });
  it("a stale undo says why and offers Show differences, with no undo button", () => {
    const h = page(DOCTOR_REPORT, "fixed", { undo: { ...UNDO_FIXED, files_match: false }, nowMs: at(60_000) });
    expect(h).toContain("A file changed since the fix");
    expect(h).toContain(">Show differences<");
    expect(h).not.toContain("Undo last fix");
  });
  it("names its buttons from the text they show", () => {
    for (const b of page(DOCTOR_REPORT, "ready").match(/<button[\s\S]*?<\/button>/g) ?? []) expect(nameContainsLabel(b)).toBe(true);
  });

  describe("Harness doctors", () => {
    it("shows the button before Run again and the status line under the summary, in ready", () => {
      const h = page(DOCTOR_REPORT, "ready");
      expect(h).toMatch(/>Run harness doctors<\/button>[\s\S]*>Run again</);
      expect(h).toContain(`<p class="doctor__cli">Harness doctors haven&#x27;t run. Codex&#x27;s doctor contacts OpenAI.</p>`);
      expect(h.indexOf("doctor__summary")).toBeLessThan(h.indexOf("doctor__cli"));
    });
    it("says when they ran, from the report", () => {
      const h = page({ ...DOCTOR_REPORT, cli_checked_at_ms: DOCTOR_REPORT.checked_at_ms + 2_000 }, "ready");
      expect(h).toContain("Harness doctors ran 10 s ago.");
    });
    it("while running, reads Running harness doctors… with aria-disabled and stays focusable", () => {
      const h = page(DOCTOR_REPORT, "ready", { cliRunning: true });
      expect(h).toMatch(/<button[^>]*aria-disabled="true"[^>]*>Running harness doctors…<\/button>/);
      expect(h).not.toMatch(/<button[^>]*disabled=""[^>]*>Running harness doctors/);
    });
    it("is absent while fixing", () => {
      const h = page(DOCTOR_REPORT, "fixing");
      expect(h).not.toContain("harness doctors…");
      expect(h).not.toContain(">Run harness doctors<");
    });
  });

  describe("Measure MCP servers", () => {
    it("sits between Run harness doctors and Run again", () => {
      expect(page(DOCTOR_REPORT, "ready")).toMatch(/>Run harness doctors<\/button>[\s\S]*>Measure MCP servers<\/button>[\s\S]*>Run again</);
    });
    it("while measuring, reads Measuring MCP servers… with aria-disabled", () => {
      const h = page(DOCTOR_REPORT, "ready", { measuring: true });
      expect(h).toMatch(/<button[^>]*aria-disabled="true"[^>]*>Measuring MCP servers…<\/button>/);
    });
    it("is absent while fixing", () => {
      const h = page(DOCTOR_REPORT, "fixing");
      expect(h).not.toContain("Measure MCP servers");
      expect(h).not.toContain("Measuring MCP servers");
    });
    it("shows its line below the harness doctors' line", () => {
      const h = page(DOCTOR_REPORT, "ready");
      expect(h).toContain(`<p class="doctor__cli">MCP servers haven&#x27;t been measured.`);
      expect(h.indexOf("Harness doctors haven")).toBeLessThan(h.indexOf("MCP servers haven"));
    });
  });

  describe("CLI items", () => {
    it("renders a CLI item with no checkbox and its cannot_fix text", () => {
      const h = page(DOCTOR_CLI, "ready");
      expect((h.match(/type="checkbox"/g) ?? []).length).toBe(0);
      expect(h).toContain("Antigravity has no doctor command");
      expect(h).toContain("Reinstall Codex to restore the sandbox helpers.");
    });
    it("a CLI with no doctor command says so under Info", () => {
      const h = page(DOCTOR_CLI, "ready");
      expect(h).toMatch(/>Info <span class="doctor__group-count">/);
      const info = h.slice(h.search(/>Info <span class="doctor__group-count">/));
      expect(info).toContain("Antigravity has no doctor command.");
    });

  });

  describe("Use this copy's text", () => {
    it("a row with action useCopy has the button after its checkbox and text, named with the title", () => {
      const h = page(DOCTOR_DRIFT, "ready", { onAction: noop });
      expect(h).toMatch(/<button type="button" class="doctor__btn" aria-label="Use this copy&#x27;s text: \.claude\/rules\/marshell-security\.md changed outside Marshell">Use this copy&#x27;s text<\/button>/);
      expect(h.indexOf(`type="checkbox"`)).toBeLessThan(h.indexOf(">Use this copy&#x27;s text<"));
      expect(h.indexOf("loads text the doc")).toBeLessThan(h.indexOf(">Use this copy&#x27;s text<"));
    });
    it("rows without an action have no such button", () => {
      expect(page(DOCTOR_REPORT, "ready")).not.toContain("Use this copy");
    });
    // #362: Keep my file and Stop keeping went with Copilot CLI's hooks file.
    it("offers no Keep my file or Stop keeping", () => {
      for (const report of Object.values(fixtures).filter((f): f is DoctorReport => typeof f === "object" && f !== null && "items" in f)) {
        const h = page(report, "ready", { onAction: noop });
        expect(h).not.toContain("Keep my file");
        expect(h).not.toContain("Stop keeping");
      }
    });
    it("the busy row's button keeps the focus (aria-disabled) and reads Preparing…, and the unchecked row stays unchecked", () => {
      const h = page(DOCTOR_DRIFT, "ready", { onAction: noop, acting: DOCTOR_DRIFT.items[0]!.id });
      expect(h).toMatch(/<button type="button"[^>]*aria-disabled="true"[^>]*>Preparing…<\/button>/);
      expect(h).not.toMatch(/<button[^>]*disabled=""[^>]*>Preparing…/);
      expect((h.match(/checked=""/g) ?? []).length).toBe(0);
    });
    it("while a fix is applied the button is aria-disabled, as the checkboxes are disabled", () => {
      expect(page(DOCTOR_DRIFT, "fixing", { onAction: noop })).toMatch(/<button type="button"[^>]*aria-disabled="true"[^>]*>Use this copy&#x27;s text<\/button>/);
      for (const phase of ["ready", "fixed"] as const) {
        expect(page(DOCTOR_DRIFT, phase, { onAction: noop })).not.toMatch(/<button type="button"[^>]*aria-disabled="true"[^>]*>Use this copy&#x27;s text<\/button>/);
      }
    });
  });
  describe("instruction files", () => {
    const rows = (h: string) => h.split('<li class="doctor__row"').slice(1);
    it("a row with loads has a closed disclosure", () => {
      const row = rows(page(DOCTOR_LOADS, "ready"))[0]!;
      expect(row).toMatch(/<details class="doctor__loads"><summary[^>]*>Show the files<\/summary>/);
      expect(row).not.toMatch(/<details[^>]*\sopen/);
      expect(row).toContain('<p class="doctor__load-cli">Claude Code: about 2.4k tokens at start</p>');
      expect(row).toContain('<p class="doctor__load-cli">Codex: about 600 tokens at start</p>');
      expect(row).toContain('<li data-when="notLoaded" style="--depth:0"><code dir="ltr">AGENTS.md</code> <span>not loaded: AGENTS.override.md is here</span></li>');
      expect(row).toContain('<li data-when="start" style="--depth:1"><code dir="ltr">AGENTS.md</code> <span>about 600 tokens, imported by CLAUDE.md</span></li>');
    });
    it("the page's focus trap walks the disclosure, so Tab reaches it", () => {
      expect(focusOrder(page(DOCTOR_LOADS, "ready"))).toContain("Show the files");
      // The trap's query and the helper that mirrors it name the same element.
      expect(FOCUSABLE.split(", ")).toContain("summary");
    });
    it("a row without loads has no disclosure", () => {
      expect(rows(page(DOCTOR_LOADS, "ready"))[1]).not.toContain("<details");
      expect(page(DOCTOR_REPORT, "ready")).not.toContain("<details");
    });
    it("the summary is described by its row's title", () => {
      const row = rows(page(DOCTOR_LOADS, "ready"))[0]!;
      const titleId = /<p class="doctor__title" id="([^"]+)"/.exec(row)?.[1];
      expect(titleId).toBeTruthy();
      expect(/<summary aria-describedby="([^"]+)"/.exec(row)?.[1]).toBe(titleId);
    });
    it("a load's notes show under its heading", () => {
      const row = rows(page(DOCTOR_LOADS, "ready"))[0]!;
      expect(row).toContain('Codex: about 600 tokens at start</p><p class="doctor__load-note">Marshell stopped looking for files in subfolders after 10,000 entries.</p><ul class="doctor__load-files">');
    });
  });
  describe("instruction findings", () => {
    const rowOf = (h: string, id: string) => {
      const title = DOCTOR_FINDINGS.items.find((i) => i.id.startsWith(id))!.title.replace(/'/g, "&#x27;");
      return h.split('<li class="doctor__row"').find((r) => r.includes(title))!;
    };
    const h = page(DOCTOR_FINDINGS, "ready");
    it("a finding's row has a button for each file it names, in the finding's order", () => {
      const row = rowOf(h, "instrrepeat.");
      expect(row).toMatch(/<button type="button" class="doctor__btn"[^>]*>Open CLAUDE\.md<\/button><button type="button" class="doctor__btn"[^>]*>Open AGENTS\.md<\/button>/);
    });
    it("each Open button is described by its row's title, so two of the same name tell apart", () => {
      const row = rowOf(h, "instrrepeat.");
      const titleId = /<p class="doctor__title" id="([^"]+)"/.exec(row)?.[1];
      expect(titleId).toBeTruthy();
      const buttons = [...row.matchAll(/<button type="button" class="doctor__btn"([^>]*)>Open [^<]*<\/button>/g)];
      expect(buttons.length).toBeGreaterThan(0);
      for (const [, attrs] of buttons) expect(attrs).toBe(` aria-describedby="${titleId}"`);
    });
    it("a row with no file to open has no such button", () => {
      expect(rowOf(h, "refnotes.3f2a9c1e")).not.toContain(">Open ");
      expect(page(DOCTOR_LOADS, "ready")).not.toContain(">Open CLAUDE.md<");
    });
    it("the buttons come after the row's words, and Tab reaches them", () => {
      const row = rowOf(h, "instrimport.");
      expect(row.indexOf(">Open CLAUDE.md<")).toBeGreaterThan(row.indexOf('class="doctor__detail"'));
      const order = focusOrder(h);
      expect(order.filter((n) => n === "Open CLAUDE.md")).toHaveLength(3);
      expect(order.filter((n) => n === "Open AGENTS.md")).toHaveLength(4);
    });
    it("a finding Marshell can fix starts unticked, and a report-only one has no checkbox", () => {
      expect(rowOf(h, "instrimport.")).toMatch(/<input type="checkbox"(?! checked)/);
      expect(rowOf(h, "instrcut.codex.")).toMatch(/<input type="checkbox"(?! checked)/);
      expect(rowOf(h, "instrstale.")).not.toContain("<input");
      expect(h).toContain("Shorten or remove aliases in Settings, Projects.");
    });
  });
});
