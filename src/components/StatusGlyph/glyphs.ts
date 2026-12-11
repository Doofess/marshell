export type GlyphKind =
  | "idle"
  | "working"
  | "running"
  | "needs-permission"
  | "needs-question"
  | "done-unseen"
  | "done-seen"
  | "error"
  | "stuck"
  | "ended"
  | "limited"
  | "paused";
/** The glyphs that are drawn: every status but Idle, whose hollow circle the owner removed on 2026-12-11 (#495). Idle keeps its words in `GLYPHS`. */
export type DrawnKind = Exclude<GlyphKind, "idle">;
/** Whether a status draws a glyph. An idle tab and a recognised harness's row ("none") draw none; the words still say Idle. */
export const drawsGlyph = (status: GlyphKind | "none"): status is DrawnKind => status !== "idle" && status !== "none";
export type AuxKind = "muted" | "elevated" | "caution";
export type Motion = "pulse" | "bounce" | "draw" | "flash" | null;
export type GlyphSpec = { label: string; motion: Motion; reduced: string | null };

/** docs/PLAN.md "Sidebar rows" table: shape, motion and its reduced-motion form. */
export const GLYPHS: Record<GlyphKind, GlyphSpec> = {
  idle: { label: "Idle", motion: null, reduced: null },
  working: { label: "Working", motion: "pulse", reduced: "Static dot with a three-quarter arc" },
  // A manual CLI is running a command. Nothing thinks, so nothing moves.
  running: { label: "Running a command", motion: null, reduced: null },
  "needs-permission": { label: "Needs you: permission", motion: "bounce", reduced: "No bounce" },
  "needs-question": { label: "Needs you: question", motion: "bounce", reduced: "No bounce" },
  // Both checks read "Done": whether the terminal is unread is the row's dot and its accessible name's "unread", never the glyph's.
  "done-unseen": { label: "Done", motion: "draw", reduced: "Check shown complete" },
  "done-seen": { label: "Done", motion: null, reduced: null },
  error: { label: "Error", motion: "flash", reduced: "No flash" },
  stuck: { label: "Might be stuck", motion: null, reduced: null },
  ended: { label: "Ended", motion: null, reduced: null },
  limited: { label: "Status limited", motion: null, reduced: null },
  // A frozen process tree (Pause): two bars, nothing moves.
  paused: { label: "Paused", motion: null, reduced: null },
};

export const AUX_LABELS: Record<AuxKind, string> = {
  muted: "Muted",
  elevated: "Administrator",
  caution: "Runs without asking",
};
