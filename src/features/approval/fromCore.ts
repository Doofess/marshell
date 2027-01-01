import type { PermissionDetail } from "../../generated/PermissionDetail";
import type { PermissionDecision } from "../../generated/PermissionDecision";
import type { PermissionView } from "../../generated/PermissionView";
import { isAgentId, type AgentId } from "../../components/AgentMark/agents";
import type { RowModel } from "../sidebar/types";
import type { Answer } from "./LiveCard";
import type { ApprovalRequest, ToolDetail } from "./types";

const record = (pairs: Array<[string, string]>): Record<string, string> => Object.fromEntries(pairs);

/** The core's description of what a request asks to do, in the card's own shape. */
export function toDetail(d: PermissionDetail): ToolDetail {
  switch (d.kind) {
    case "bash":
      return { kind: "bash", command: d.command, cwd: d.cwd ?? undefined };
    case "edit":
      return { kind: "edit", path: d.path, add: d.add, del: d.del, hunk: d.hunk };
    case "write":
      return { kind: "write", path: d.path, preview: d.preview, isNew: d.is_new };
    case "fetch":
      return { kind: "fetch", url: d.url };
    case "mcp":
      return { kind: "mcp", server: d.server, tool: d.tool, args: record(d.args) };
    case "other":
      return { kind: "other", tool: d.tool, args: record(d.args) };
  }
}

const agentOf = (row: RowModel | undefined, view: PermissionView): AgentId => (row && isAgentId(row.agent) ? row.agent : isAgentId(view.agent) ? view.agent : "claude");

/**
 * A held request as the lane shows it. `now` is the clock the wait counts from. A request whose row isn't listed is
 * named "Terminal": its tab id is the terminal's id, which the app never shows.
 */
export function toRequest(v: PermissionView, row: RowModel | undefined, now: number): ApprovalRequest {
  return {
    id: v.rid,
    tab: v.tab,
    session: { name: row?.name ?? "Terminal", agent: agentOf(row, v), ...(row ? { project: row.project } : {}), ...(row?.twin ? { twin: row.twin } : {}) },
    sessionCwd: "",
    waitingMs: Math.max(0, now - v.at_ms),
    ...(v.deadline_ms !== null && { holdMs: Math.max(0, v.deadline_ms - v.at_ms) }),
    detail: toDetail(v.detail),
    risk: { level: v.risk ? "risky" : "normal", reason: v.risk ?? undefined },
    // A session running as administrator never keeps an always-allow rule from StackADE (the core refuses it too).
    alwaysRule: row?.elevated ? undefined : (v.always_rule ?? undefined),
    ...(row?.elevated ? { elevated: true } : {}),
    state: { phase: "pending" },
  };
}

const WAITING = new Set(["needs-permission", "needs-question"]);

/**
 * Everything that needs the person, oldest first: every held request, plus an entry for each session that is waiting with no
 * held request (its CLI asks in its own terminal). This list is the needs-you count everywhere.
 */
export function laneEntries(views: PermissionView[], rows: RowModel[], now: number, sendingTabs: ReadonlySet<string> = new Set()): ApprovalRequest[] {
  const byTab = new Map(rows.map((r) => [r.id, r]));
  const held = new Set(views.map((v) => v.tab));
  const entries = views.map((v) => toRequest(v, byTab.get(v.tab), now));
  for (const row of rows) {
    if (!WAITING.has(row.status) || held.has(row.id) || sendingTabs.has(row.id)) continue;
    entries.push({
      id: `terminal-${row.id}`,
      tab: row.id,
      session: { name: row.name, agent: isAgentId(row.agent) ? row.agent : "claude", project: row.project, ...(row.twin ? { twin: row.twin } : {}) },
      sessionCwd: "",
      waitingMs: row.waitingMs ?? 0,
      detail: { kind: "question", question: row.detail === undefined ? row.phrase : `${row.phrase}: ${row.detail}`, options: [] },
      risk: { level: "normal" },
      state: { phase: "pending" },
      terminalOnly: true,
      asks: row.status === "needs-permission" ? "permission" : "question",
      ...(row.commandEnded ? { commandEnded: true } : {}),
      ...(row.signIn ? { signIn: true } : {}),
    });
  }
  // Array.sort is stable, so equal waits keep the core's order.
  return entries.sort((a, b) => b.waitingMs - a.waitingMs);
}

/** What the core is told for a card's answer; "terminal" is a release, not a decision, so it has none. */
export function decisionFor(a: Exclude<Answer, "terminal">): PermissionDecision {
  switch (a) {
    case "allow":
      return { behavior: "allow", scope: "once", message: null };
    case "always":
      return { behavior: "allow", scope: "project", message: null };
    case "deny":
      return { behavior: "deny", scope: "once", message: null };
  }
}
