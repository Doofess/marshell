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
  it("reads a terminal with no project by its name alone", () => {
    const h = renderToStaticMarkup(<LaneRow request={{ ...twin, session: { ...twin.session, project: undefined, twin: undefined } }} />);
    expect(label(h).startsWith("pwsh ")).toBe(true);
  });
});
