import { isTool } from "../../components/AgentMark/kinds";
import type { RowModel, RowStatus } from "./types";

/** A row that needs the person: a permission or an answer, a program's call, or a shell command that ended. */
export const needsYou = (status: RowStatus): boolean => status === "needs-permission" || status === "needs-question";

/**
 * Whether a tab calls the person, and so takes the tint (#801): it needs them, or its turn is done and they haven't clicked
 * it (`heeded`, useHeededDones). `done-unseen` is the core's seen rule (`toRow`); one they marked unread themselves is a
 * mark, not news.
 */
export const calls = (row: Pick<RowModel, "status" | "marked" | "heeded">): boolean =>
  needsYou(row.status) || (row.status === "done-unseen" && !row.marked && !row.heeded);

/**
 * Whether a tab's fill pulses (#801): it calls, it isn't muted, and it isn't a shell tab that is the selected one, which
 * keeps a steady tint for its bell. A waiting session tab pulses whether it is selected or not.
 */
export const pulses = (row: Pick<RowModel, "status" | "agent" | "muted" | "marked" | "heeded">, selectedTab: boolean): boolean =>
  calls(row) && !row.muted && !(selectedTab && isTool(row.agent));
