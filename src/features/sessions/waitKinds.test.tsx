import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { Attention } from "../../generated/Attention";
import type { LiveStatus } from "../../generated/LiveStatus";
import type { SessionInfo } from "../../generated/SessionInfo";
import { laneEntries } from "../approval/fromCore";
import { Composer } from "../composer/Composer";
import { LaneRow } from "../lane/LaneRow";
import { Palette } from "../palette/Palette";
import { paletteSessions } from "../palette/sessions";
import { rowLabel } from "../sidebar/labels";
import type { RowModel } from "../sidebar/types";
import { AllSessionsMenu } from "../window/AllSessionsMenu";
import { arrivalAnnouncement, nextAnnouncement, sessionAnnouncement, statusSentence } from "../window/announce";
import { toRow } from "./toRow";

const NOW = 1_000_000;

const info = (patch: Partial<SessionInfo>): SessionInfo => ({
  tab_id: "t1", name: "billing", agent: "codex", harness: "codex", profile_id: "pwsh", cwd: "C:\\dev\\my-app", project: "C:\\dev\\my-app",
  subfolder: "", mode: null, state: { kind: "running" }, command: { kind: "unknown" }, paused: false, elevated: false, foreground: null,
  live: null, activity: null, status_note: null, muted: false, attention: null, stuck: null, ...patch,
});

/** A harness's own report on a tab with no live status (#795): the core's words and the kind it is. */
const reported = (message: string, asked_for: Attention["asked_for"]): RowModel =>
  toRow(info({ attention: { message, since_ms: NOW - 120_000, asked_for } }), [], undefined, NOW);

/** The same wait on a tab whose hooks report: the core folds it into the live status and sends no kind. */
const live = (state: LiveStatus["state"], phrase: string): RowModel =>
  toRow(info({ live: { state, phrase, since_ms: NOW - 120_000, recap: null, model: null, effort: null, context_pct: null, five_hour_pct: null, five_hour_resets_at: null, seven_day_pct: null, subagents: 0 } }), [], undefined, NOW);

/** Everything a person is told or shown of one wait, away from the row's own words. */
function told(row: RowModel) {
  const [entry] = laneEntries([], [row], NOW);
  return {
    name: rowLabel(row),
    palette: renderToStaticMarkup(<Palette view={{ query: "", activeIndex: 0 }} sessions={paletteSessions([row])} />),
    menu: renderToStaticMarkup(<AllSessionsMenu rows={[row]} />),
    oneLiner: renderToStaticMarkup(<LaneRow request={entry!} />),
  };
}

const drawn = (html: string) => [...html.matchAll(/data-kind="(needs-[a-z]+)"/g)].map((m) => m[1]);

// A wait is called what it is (#791 story 51; docs/PLAN.md's status table gives a permission the padlock).
describe("a reported permission is no question", () => {
  it.each([
    ["Needs Permission", "billing is waiting for your approval"],
    // Codex CLI's two startup questions are said in their own words.
    ["Asks to Trust This Folder", "billing, Asks to trust this folder"],
    ["Hooks Need Review", "billing, Hooks need review"],
  ])("%s", (phrase, announced) => {
    for (const row of [reported(phrase, "permission"), live("needs_permission", phrase)]) {
      const all = told(row);
      expect(row.status).toBe("needs-permission");
      expect(all.name).toContain("Needs you: permission, 2m.");
      for (const html of [all.palette, all.menu]) expect(html).toContain("Needs you: permission");
      for (const html of [all.palette, all.menu, all.oneLiner]) expect(drawn(html)).toEqual(["needs-permission"]);
      expect(all.oneLiner).toContain("Needs permission.");
      expect(Object.values(all).join()).not.toMatch(/question/i);
      expect(sessionAnnouncement(row)).toBe(announced);
    }
  });
});

describe("a sign-in is neither a question nor a permission", () => {
  it.each([
    ["reported", reported("Needs Sign-In", "sign_in")],
    ["on a live row", live("needs_question", "Needs Sign-In")],
  ])("%s", (_, row) => {
    const all = told(row);
    expect(all.name).toContain("Needs you, 2m.");
    expect(all.palette).toContain('aria-label="Go to my-app · billing, my-app, Needs you"');
    expect(all.menu).toContain("Codex, Needs you.");
    expect(all.oneLiner).toContain("Needs you.");
    // The padlock: it stays locked until the person signs in.
    for (const html of [all.palette, all.menu, all.oneLiner]) expect(drawn(html)).toEqual(["needs-permission"]);
    for (const text of [all.name, /aria-label="([^"]*)"/.exec(all.oneLiner)![1]!]) expect(text).not.toMatch(/question|permission|approval/i);
    // The composer's glyph is heard, unlike one inside a list's named button.
    expect(renderToStaticMarkup(<Composer row={row} />)).not.toMatch(/Needs you: |has a question|your approval/);
    expect(sessionAnnouncement(row)).toBe("billing, Needs sign-in");
    expect(nextAnnouncement({ key: "t1|", text: "" }, row).text).toBe("my-app · billing, Needs sign-in");
    expect(arrivalAnnouncement(row)).toBe("my-app · billing, Needs sign-in");
    expect(statusSentence(row)).toBe("my-app · billing: Needs you. Needs sign-in");
    expect(renderToStaticMarkup(<Composer row={row} />)).toContain("billing needs sign-in");
  });
});

describe("the other waits are told as before", () => {
  it("a question, reported or on a live row", () => {
    for (const row of [reported("Has a Question", "question"), live("needs_question", "Has a Question")]) {
      expect(row.status).toBe("needs-question");
      expect(told(row).name).toContain("Needs you: question");
      expect(sessionAnnouncement(row)).toBe("billing has a question");
    }
  });
  it("a plan to start waits for your approval", () => {
    expect(sessionAnnouncement(live("needs_permission", "Has a Plan to Start"))).toBe("billing is waiting for your approval");
  });
});
