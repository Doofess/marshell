import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { APPROVALS } from "../approval/fixtures";
import type { ApprovalRequest } from "../approval/types";
import { LaneRow } from "./LaneRow";

const twin: ApprovalRequest = { ...APPROVALS.safeBash, session: { ...APPROVALS.safeBash.session, name: "pwsh", project: "billing", twin: { index: 2, of: 3 } } };
const label = (h: string) => h.match(/aria-label="([^"]*)"/)?.[1] ?? "";
const drawn = (h: string) => h.replace(/<[^>]+>/g, "");

describe("LaneRow", () => {
  it("names the terminal by project and name, and a screen reader hears a repeated name's place", () => {
    const h = renderToStaticMarkup(<LaneRow request={twin} />);
    expect(label(h).startsWith("billing · pwsh, 2 of 3 ")).toBe(true);
    expect(drawn(h).startsWith("billing · pwsh ")).toBe(true);
    expect(drawn(h)).not.toContain(" of 3");
    expect(label(h)).toContain("Run a command");
  });
  // Departures still draws this line, for a terminal that asks in its own terminal.
  it("says a terminal's own wait for permission as a permission, with the row's phrase", () => {
    const asking: ApprovalRequest = { ...twin, terminalOnly: true, asks: "permission", detail: { kind: "question", question: "Wants to run `New-Item a.txt`", options: [] } };
    const h = renderToStaticMarkup(<LaneRow request={asking} />);
    expect(label(h)).toMatch(/Wants to run `New-Item a\.txt` 1m\. Needs permission\.$/);
    expect(h).toContain('data-kind="needs-permission"');
    expect(h).not.toContain("Has a question");
    // With no phrase it still says what it waits for.
    const bare = renderToStaticMarkup(<LaneRow request={{ ...asking, detail: { kind: "question", question: "", options: [] } }} />);
    expect(label(bare)).toMatch(/Needs permission 1m\. Needs permission\.$/);
  });
  // #801: a command's end asks nothing, so its line draws no "?" and says none.
  it("says a command's end in its own words, with no question mark", () => {
    const ended: ApprovalRequest = { ...twin, terminalOnly: true, asks: "question", commandEnded: true, detail: { kind: "question", question: "Command Finished", options: [] } };
    const h = renderToStaticMarkup(<LaneRow request={ended} />);
    expect(h).not.toContain('data-kind="needs-question"');
    expect(h).not.toContain('data-kind="needs-permission"');
    expect(drawn(h)).toContain("Command Finished");
    expect(label(h)).toMatch(/Command Finished .*\. Needs you\.$/);
    expect(h).not.toMatch(/has a question/i);
  });
  it("reads a terminal with no project by its name alone", () => {
    const h = renderToStaticMarkup(<LaneRow request={{ ...twin, session: { ...twin.session, project: undefined, twin: undefined } }} />);
    expect(label(h).startsWith("pwsh ")).toBe(true);
  });
});
