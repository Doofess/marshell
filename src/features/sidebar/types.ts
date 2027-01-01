import type { PortChip } from "../../generated/PortChip";
import type { ReferenceNote } from "../../generated/ReferenceNote";
import type { AgentId } from "../../components/AgentMark/agents";
import type { SessionKind } from "../../components/AgentMark/kinds";
import type { GlyphKind } from "../../components/StatusGlyph/glyphs";

export type { AgentId, SessionKind };
export type Density = "comfortable" | "expanded";
/** The five modes StackADE offers, and "dont-ask", a mode Claude Code can report that StackADE never offers. */
export type Mode = "manual" | "plan" | "auto-edit" | "full-auto" | "bypass" | "dont-ask";
export type Usage = { inContext?: number; window?: number; tokensIn?: number; tokensOut?: number; costUsd?: number };

/**
 * A row's status: one of the glyphs, or `none` for a recognised harness's terminal, which StackADE never reads a status of
 * (docs/PLAN.md: no guessed status values). `none` draws no glyph and says nothing in the row's accessible name.
 */
export type RowStatus = GlyphKind | "none";

/** Phase 0 view model for one sidebar row; phase 3 maps the core's generated session types onto it. */
export type RowModel = {
  id: string;
  name: string;
  /** The label: the last folder of the repository (or of the folder, outside git). */
  project: string;
  /** What groups rows: the repository root, so two repositories that share a folder name stay apart. */
  projectKey: string;
  /** The terminal's folder below its project ("" at the project's own folder), as the core gives it. Banners, notifications and the tray add it to a repeated name. */
  subfolder?: string;
  /** Its place among terminals of the same project and exactly the same name, set by `withTwins` over the list. Heard by a screen reader, never drawn. */
  twin?: { index: number; of: number };
  branch?: string;
  /** The session runs in a task's worktree: the row says "Task" and offers its review. Set by the window from the core's task list. */
  task?: boolean;
  /** An AI agent, or a manual CLI (a plain terminal: no animation, ring, model or prompt line). */
  agent: SessionKind;
  /** The agent's own name, when its mark is the generic one (a manifest agent such as Crush): the mark and the row say it instead of "Own agent". */
  agentName?: string;
  status: RowStatus;
  /** A turn finished while the terminal wasn't seen and it hasn't been seen since: the name is bold and a dot shows, whatever the glyph. */
  unread?: boolean;
  /** The core's count of the terminal's finished turns (`turns.finished`). A rise is a cycle that finished, whatever the stream showed of it; Mark unread leaves it alone. Absent while none has. */
  finished?: number;
  /** Line 2, e.g. "Wants to run `npm test`". */
  phrase: string;
  /** What `phrase` leaves out, from the core's live status: a command's first line or a file. The row never draws it; a wait's one-liner in Departures shows it. */
  detail?: string;
  /** The row offers "set up": a Claude Code session whose hooks are not installed, so its status is limited. */
  setupLink?: boolean;
  /** A setup that failed or was closed before the agent started: said beside the status. `tabId` is the setup tab; absent when that tab is gone, and then there is no link. */
  setupNote?: { text: string; tabId?: string };
  /** Said in the row's tooltip, not on its lines: why a Working or Idle row is only as sure as the pty's output (no live status). */
  note?: string;
  /** The core's reason for the limited status, when it gave one: the accessible name says it, since the tooltip is not read. */
  statusNote?: string;
  /** Needs-you only: how long it has waited. */
  waitingMs?: number;
  /**
   * Needs-you only: no program called, a command ended in a shell tab the person left (#800). Nothing asked, so no page
   * calls it a question (#801): its name says "Needs you" and its glyph is the check.
   */
  commandEnded?: boolean;
  /** Needs-you only: the harness waits for the person to sign in. Neither a question nor a permission: the padlock, and "Needs you" in its name. */
  signIn?: boolean;
  /** Done or ended: time since. */
  ageMs?: number;
  /** Undefined hides the ring. */
  contextPct?: number;
  muted?: boolean;
  /** Its unread check came from Mark unread, not from a cycle finishing: the glyph does not draw it in. */
  marked?: boolean;
  /** An unread Done the person has clicked: it was selected with StackADE in front and its terminal not covered, so it neither tints nor pulses (#801). The check and the dot stay. */
  heeded?: boolean;
  elevated?: boolean;
  mode?: Mode;
  model?: string;
  effort?: string;
  subagents?: number;
  recap?: { text: string; ageMs: number };
  usage?: Usage;
  /** One-shot attention flash on the row. */
  flash?: boolean;
  /** The prompt bar's status strip: connected MCP servers, and a named problem when one is failing. Unknown leaves the item out. */
  mcp?: { connected: number; total: number; problem?: string };
  /** Skills available to the session. */
  skills?: number;
  /** The active Python environment's name. */
  venv?: string;
  /** How long the session has been running. */
  sessionMs?: number;
  /** Uncommitted changes in the session's working tree. */
  dirty?: number;
  /** The CLI's version, e.g. "2.1.296". */
  version?: string;
  /** The ports the session listens on, as chips that open in the browser. Absent when there are none. */
  ports?: PortChip[];
  /** The aliases the last prompt named and the note it got. Absent when it named none. */
  references?: ReferenceNote;
};
