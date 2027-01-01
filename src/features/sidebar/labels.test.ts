import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { nameContainsLabel } from "../../lib/labelInName";
import { labelAmong, rowLabel, rowTitle, spokenLabel, terminalLabel, withTwins } from "./labels";
import { SessionRow } from "./SessionRow";
import type { RowModel } from "./types";

const base: RowModel = {
  id: "1",
  name: "api-server",
  project: "my-app", projectKey: "my-app",
  branch: "feat/auth-flow",
  agent: "claude",
  status: "needs-permission",
  phrase: "Wants to run `npm test`",
  waitingMs: 65_000,
  contextPct: 42,
};

describe("terminalLabel", () => {
  it("names a terminal away from its row by project and name", () => {
    expect(terminalLabel({ project: "billing", name: "claude" })).toBe("billing · claude");
    expect(terminalLabel({ project: "", name: "claude" })).toBe("claude");
  });
});

describe("labelAmong", () => {
  const r = (id: string, name: string, projectKey: string, subfolder: string) => ({ id, name, project: projectKey.split(/[/\\]/).pop()!, projectKey, subfolder });
  const root = r("a", "pwsh", "C:\\w\\billing", "");
  const api = r("b", "pwsh", "C:\\w\\billing", "src\\api");
  it("adds the folder of a repeated name", () => {
    expect(labelAmong(api, [root, api])).toBe("billing · pwsh (src\\api)");
  });
  it("adds nothing at the project's own folder", () => {
    expect(labelAmong(root, [root, api])).toBe("billing · pwsh");
  });
  it("reads twins in one folder the same", () => {
    const twin = r("c", "pwsh", "C:\\w\\billing", "src\\api");
    expect(labelAmong(api, [api, twin])).toBe("billing · pwsh");
  });
  it("ignores the same name in another project", () => {
    expect(labelAmong(api, [api, r("d", "pwsh", "C:\\w\\site", "")])).toBe("billing · pwsh");
  });
  it("counts a twin whatever its separators and case", () => {
    expect(labelAmong(api, [api, r("e", "pwsh", "c:/W/Billing/", "")])).toBe("billing · pwsh (src\\api)");
  });
});

describe("rowLabel", () => {
  it("leads with the name and the title with the name, never a number", () => {
    expect(rowLabel(base).startsWith(`${base.name}, `)).toBe(true);
    expect(rowTitle(base).split("\n")[0]).toBe(base.name);
  });
  it("starts with the name, then the text on screen in order, so the name contains the visible label", () => {
    // A waiting row draws no wait time (#801), so it follows the status, after the drawn text.
    expect(rowLabel(base)).toBe("api-server, my-app · feat/auth-flow Wants to run npm test. Claude, Needs you: permission, 1m. Context 42% used.");
  });
  it("puts the model and its separator where they are drawn, before the phrase", () => {
    expect(rowLabel({ ...base, model: "Opus 5.5" })).toContain("feat/auth-flow Opus 5.5 · Wants to run npm test.");
  });
  it("leaves the separator out when there is no phrase after the model", () => {
    const l = rowLabel({ ...base, status: "idle", phrase: "", waitingMs: undefined, model: "Opus 5.5" });
    expect(l).toContain("feat/auth-flow Opus 5.5. Claude Opus 5.5, Idle.");
    expect(l).not.toContain("·.");
  });
  it("reads a setup note where the row draws it, after the phrase", () => {
    const l = rowLabel({ ...base, muted: false, setupNote: { text: "Setup failed (exit 2).", tabId: "t9" } });
    expect(l).toContain("npm test · Setup failed (exit 2).");
    expect(l).not.toContain("..");
    expect(rowLabel({ ...base, phrase: "", muted: false, setupNote: { text: "Setup failed (exit 2)." } })).toContain("Setup failed (exit 2).");
  });

  it("adds what only the glyphs say (agent, state, elevated, mode, muted, context) after the visible text", () => {
    const l = rowLabel({ ...base, muted: true, elevated: true, mode: "full-auto" });
    expect(l).toContain("Administrator. Full auto. Muted.");
    expect(l.indexOf("Wants to run npm test")).toBeLessThan(l.indexOf("Administrator."));
    expect(l).toContain("npm test · muted.");
  });
  it("leaves out what is unknown", () => {
    const l = rowLabel({ ...base, branch: undefined, waitingMs: undefined, contextPct: undefined });
    expect(l).not.toContain("branch");
    expect(l).not.toContain("Context");
    expect(l).not.toContain("Waiting");
    expect(l).not.toContain("–");
  });
  it("shows the age of a finished session as the row does", () => {
    expect(rowLabel({ ...base, status: "done-seen", waitingMs: undefined, ageMs: 720_000, phrase: "Done" })).toContain("my-app · feat/auth-flow 12m Done.");
  });
  it("names the agent and the model when the CLI reports one", () => {
    expect(rowLabel({ ...base, model: "Opus 5.5" })).toContain("Claude Opus 5.5, Needs you");
    expect(rowTitle({ ...base, model: "Opus 5.5" })).toContain("\nClaude Opus 5.5\n");
  });
  it("keeps names that are not Latin", () => {
    expect(rowLabel({ ...base, name: "認証サーバー \u{1F680}" }).startsWith("認証サーバー \u{1F680}, my-app")).toBe(true);
  });
  it("reads the subagent count where a comfortable row draws it, after the phrase", () => {
    const l = rowLabel({ ...base, model: "Opus 5.5", phrase: "Thinking", muted: false, subagents: 2 });
    expect(l).toContain("Opus 5.5 · Thinking · 2 subagents");
    expect(rowLabel({ ...base, model: "Opus 5.5", phrase: "Thinking", muted: false, subagents: 2 }, "expanded").split("2 subagents").length - 1).toBe(1);
  });
  it("in the expanded row also starts with the extra lines shown there", () => {
    const l = rowLabel({ ...base, model: "Opus 5.5", effort: "high", subagents: 2, recap: { text: "Fixed the retry loop", ageMs: 120_000 } }, "expanded");
    expect(l).toContain("Opus 5.5 high 2 subagents Fixed the retry loop 2m ago");
  });
});

describe("rowLabel and an unread terminal", () => {
  const done: RowModel = { ...base, name: "claude", branch: undefined, model: "Opus 5.5", status: "done-unseen", unread: true, waitingMs: undefined, phrase: "", contextPct: undefined };

  it("says unread once, right after the name, before the agent and the glyph", () => {
    expect(rowLabel(done)).toBe("claude, unread, my-app Opus 5.5. Claude Opus 5.5, Done.");
    expect(rowLabel(done).split("unread").length - 1).toBe(1);
  });
  it.each<[RowModel["status"], string]>([
    ["done-unseen", "Done"],
    ["error", "Error"],
    ["working", "Working"],
    ["ended", "Ended"],
  ])("says it after the name on a %s row, and keeps the glyph's own label", (status, label) => {
    const l = rowLabel({ ...done, status });
    expect(l.startsWith("claude, unread, ")).toBe(true);
    expect(l).toContain(`, ${label}.`);
  });
  it("says nothing of it on a read row", () => {
    const { unread: _unread, ...read } = done;
    expect(rowLabel({ ...read, status: "done-seen" })).not.toContain("unread");
  });
  it("puts it after a twin's place, so the name and its place stay together", () => {
    expect(rowLabel({ ...done, twin: { index: 2, of: 3 } }).startsWith("claude, 2 of 3, unread, ")).toBe(true);
  });
  it("calls both checks Done, and never unseen", () => {
    expect(rowLabel({ ...done, status: "done-seen" })).toContain(", Done.");
    expect(rowLabel(done)).not.toMatch(/unseen/i);
  });
});

describe("rowLabel and the age", () => {
  it("says <1m while the age is under a minute, so a focused row is not re-announced every second", () => {
    const l = rowLabel({ ...base, waitingMs: 12_000 });
    expect(l).not.toContain("12s");
    expect(l).toContain("Needs you: permission, <1m.");
    expect(rowLabel({ ...base, waitingMs: 65_000 })).toContain("Needs you: permission, 1m.");
    expect(rowLabel({ ...base, status: "done-seen", waitingMs: undefined, ageMs: 59_999, phrase: "Done" })).toContain("<1m Done.");
  });
  it("says the recap's age as <1m ago while it is under a minute", () => {
    const l = rowLabel({ ...base, recap: { text: "Fixed it", ageMs: 7000 } }, "expanded");
    expect(l).toContain("Fixed it <1m ago");
    expect(rowLabel({ ...base, recap: { text: "Fixed it", ageMs: 120_000 } }, "expanded")).toContain("Fixed it 2m ago");
  });
  it("says the recap as the expanded row draws it, even when the phrase has it too (label in name)", () => {
    const r: RowModel = { ...base, status: "done-seen", waitingMs: undefined, ageMs: 120_000, phrase: "Done · Fixed it", recap: { text: "Fixed it", ageMs: 120_000 } };
    expect(rowLabel(r, "expanded")).toContain("Fixed it 2m ago");
    expect(nameContainsLabel(renderToStaticMarkup(createElement(SessionRow, { row: r, density: "expanded" })))).toBe(true);
  });
  it("adds the core's limited-status note as a trailing part", () => {
    expect(rowLabel({ ...base, statusNote: "Live status is off for Claude Code" })).toContain("Needs you: permission, 1m. Status limited: Live status is off for Claude Code.");
  });
});

describe("rowTitle", () => {
  it("has the untruncated text on separate lines", () => {
    expect(rowTitle(base)).toBe("api-server\nmy-app · feat/auth-flow\nClaude\nWants to run `npm test`");
  });
});

describe("shell tabs", () => {
  const docker: RowModel = { id: "d", name: "compose", project: "my-app", projectKey: "my-app", branch: "main", agent: "gitbash", status: "running", phrase: "Running docker compose up" };
  it("are named by their shell and say what they are doing, with no context or model", () => {
    const l = rowLabel(docker);
    expect(l).toBe("compose, my-app · main Running docker compose up. Git Bash, Running a command.");
    expect(l).not.toContain("Context");
  });
});

describe("rowLabel and a plain shell (#539)", () => {
  const shell: RowModel = { id: "p", name: "pwsh", project: "my-app", projectKey: "my-app", agent: "powershell", status: "idle", phrase: "" };
  it("says nothing about idleness at its prompt: its name, its folder and its mark", () => {
    expect(rowLabel(shell)).toBe("pwsh, my-app. PowerShell.");
  });
  it("keeps its second line after a failed command, with no Idle", () => {
    expect(rowLabel({ ...shell, phrase: "Last Command Failed (Exit 2)" })).toBe("pwsh, my-app Last Command Failed (Exit 2). PowerShell.");
  });
  it("says any other status word", () => {
    expect(rowLabel({ ...shell, status: "working", phrase: "Running node" })).toContain("PowerShell, Working.");
    expect(rowLabel({ ...shell, status: "ended", phrase: "Exited with Code 1" })).toContain("PowerShell, Ended.");
    expect(rowLabel({ ...shell, status: "needs-question", phrase: "Build done" })).toContain("PowerShell, Needs you: question.");
  });
});

describe("withTwins and spokenLabel: a repeated name is heard with its place", () => {
  const t = (id: string, name: string, projectKey: string, status: RowModel["status"] = "idle"): RowModel => ({ ...base, id, name, project: projectKey.split("/").pop()!, projectKey, status, waitingMs: undefined, phrase: "At the prompt" });
  it("gives two of the same name in one project 1 of 2 and 2 of 2, in list order", () => {
    const rows = withTwins([t("a", "pwsh", "C:/w/billing"), t("b", "claude", "C:/w/billing"), t("c", "pwsh", "C:/w/billing")]);
    expect(rows.map((r) => r.twin)).toEqual([{ index: 1, of: 2 }, undefined, { index: 2, of: 2 }]);
  });
  it("gives nothing to a unique name or to the same name in another project", () => {
    const rows = withTwins([t("a", "pwsh", "C:/w/billing"), t("b", "pwsh", "C:/w/infra")]);
    expect(rows.every((r) => r.twin === undefined)).toBe(true);
    expect("twin" in rows[0]!).toBe(false);
  });
  it("counts a row that ended", () => {
    const rows = withTwins([t("a", "pwsh", "C:/w/billing", "ended"), t("b", "pwsh", "C:/w/billing"), t("c", "pwsh", "C:/w/billing")]);
    expect(rows.map((r) => r.twin)).toEqual([{ index: 1, of: 3 }, { index: 2, of: 3 }, { index: 3, of: 3 }]);
  });
  it("reads the place right after the name, and the visible label stays the same", () => {
    const [, b] = withTwins([t("a", "pwsh", "C:/w/billing"), t("b", "pwsh", "C:/w/billing"), t("c", "pwsh", "C:/w/billing")]);
    expect(spokenLabel(b!)).toBe("billing · pwsh, 2 of 3");
    expect(spokenLabel({ ...b!, twin: undefined })).toBe("billing · pwsh");
    expect(rowLabel(b!)).toMatch(/^pwsh, 2 of 3, billing/);
    expect(rowLabel({ ...b!, twin: undefined })).toMatch(/^pwsh, billing/);
  });
  it("never draws the place: the row's text has no ' of '", () => {
    const [, b] = withTwins([t("a", "pwsh", "C:/w/billing"), t("b", "pwsh", "C:/w/billing")]);
    const h = renderToStaticMarkup(createElement(SessionRow, { row: b!, density: "comfortable" }));
    expect(h).toContain("2 of 2");
    expect(h.replace(/aria-label="[^"]*"/g, "").replace(/<[^>]*>/g, "")).not.toContain(" of ");
  });
});
