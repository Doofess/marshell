import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { terminalLabel } from "../sidebar/labels";
import { hasPromptLine } from "../sidebar/promptLine";
import { SessionRow } from "../sidebar/SessionRow";
import { FIXTURES } from "../sidebar/fixtures";
import { APPROVALS } from "../approval/fixtures";
import { ApproveCard } from "../approval/ApproveCard";
import { AllSessionsMenu } from "./AllSessionsMenu";
import { MainWindow } from "./MainWindow";
import { Rail } from "./Rail";
import { StatusBar } from "../composer/StatusBar";
import { SCENARIO_PORTS, SCENARIO_ROWS, SCENARIO_ROWS_WITH_TOOLS } from "./scenario";
import { SessionHeader } from "./SessionHeader";

const row = (id: string) => FIXTURES.find((f) => f.id === id)!;
const docker = row("tool-docker");
const pwsh = row("tool-powershell");
const ssh = row("tool-ssh");
const claude = row("working");
const count = (s: string, re: RegExp) => (s.match(re) ?? []).length;

describe("no surface draws a number: each names the terminal itself", () => {
  for (const density of ["comfortable", "expanded"] as const)
    it(`the sidebar row (${density}) draws no number and names itself by its name`, () => {
      const h = renderToStaticMarkup(<SessionRow row={claude} density={density} />);
      expect(h).not.toContain("session-number");
      expect(h).not.toContain("data-number");
      expect(h).toContain(`aria-label="${claude.name}, `);
      expect(h).toContain(`data-nav-row="${claude.id}"`);
    });
  it("the rail item carries the tab id and no number", () => {
    const h = renderToStaticMarkup(<Rail rows={SCENARIO_ROWS} needsYou={2} />);
    expect(h).not.toContain("rail__number");
    expect(h).not.toContain("session-number");
    expect(h).toContain(`data-nav-row="${claude.id}"`);
  });
  it("the session header names the terminal by project and name", () => {
    const h = renderToStaticMarkup(<SessionHeader row={claude} />);
    expect(h).not.toContain("session-number");
    expect(h).toContain(`aria-label="${terminalLabel(claude)}"`);
  });
  it("the lane card leads with the terminal's label, so a request says which terminal it is from", () => {
    const h = renderToStaticMarkup(<ApproveCard request={APPROVALS.safeBash} />);
    expect(h).not.toContain("session-number");
    expect(h).toContain(`aria-label="${terminalLabel(APPROVALS.safeBash.session)}: Run a command`);
  });
  it("the all-terminals menu names each row by its label", () => {
    const h = renderToStaticMarkup(<AllSessionsMenu rows={SCENARIO_ROWS_WITH_TOOLS} />);
    expect(h).not.toContain("session-number");
    expect(h).toContain(`aria-label="${terminalLabel(ssh)}, `);
  });
  it("the window draws no number in the sidebar or the header", () => {
    const h = renderToStaticMarkup(<MainWindow width={1500} height={900} rows={SCENARIO_ROWS_WITH_TOOLS} />);
    expect(h).not.toContain("session-number");
  });
});

describe("manual CLIs have no prompt line: the terminal is where you type", () => {
  const forms = (h: string) => count(h, /<form class="composer"/g);
  it("a single manual CLI hides the full prompt line but keeps the status bar", () => {
    const h = renderToStaticMarkup(<MainWindow width={1400} height={800} rows={SCENARIO_ROWS_WITH_TOOLS} selectedId="tool-docker" />);
    expect(h).not.toContain("window__composer");
    expect(forms(h)).toBe(0);
    expect(h).toContain("window__status");
  });
  it("the window gives a plain terminal no plan meters, since they are the AI plan's", () => {
    const h = renderToStaticMarkup(<MainWindow width={1400} height={800} rows={SCENARIO_ROWS_WITH_TOOLS} selectedId="tool-docker" />);
    const bar = h.slice(h.indexOf("window__status"));
    expect(bar).not.toMatch(/5h|7d/);
    const agent = renderToStaticMarkup(<MainWindow width={1400} height={800} rows={SCENARIO_ROWS_WITH_TOOLS} selectedId="working" />);
    expect(agent.slice(agent.indexOf("window__status"))).toMatch(/5h/);
  });
  it("a single agent keeps its prompt line", () => {
    const h = renderToStaticMarkup(<MainWindow width={1400} height={800} rows={SCENARIO_ROWS_WITH_TOOLS} selectedId="working" />);
    expect(h).toContain("window__composer");
    expect(forms(h)).toBe(1);
  });
});