import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef } from "react";
import type { GlyphKind } from "../../components/StatusGlyph/glyphs";
import type { ApprovalRequest } from "../approval/types";
import { lastSegment } from "../sessions/toRow";
import type { RowModel, RowStatus } from "../sidebar/types";
import { trayItems, trayTooltip, type TrayItem, type TraySession, type TrayState } from "./trayItems";

const WAITING = new Set<GlyphKind>(["needs-permission", "needs-question"]);
/** A row status that waits for you. A row with no status (a recognised harness's) never does. */
const waits = (status: RowStatus): status is "needs-permission" | "needs-question" => status !== "none" && WAITING.has(status);

/** What the shell is sent: the menu, the tooltip, and how many are waiting (all of them, not only the ones the menu lists). */
export type TrayModel = { items: TrayItem[]; tooltip: string; waiting: number };

/**
 * The needs-you list as the tray shows it, in the lane's order (oldest first), one per session like the count. A row that is
 * waiting gives the status and the phrase; a held request whose row is missing, or no longer reads as waiting, is still a
 * request for permission, so it stays in the menu the count is made of.
 */
export function traySessions(entries: ApprovalRequest[], rows: RowModel[]): TraySession[] {
  const byTab = new Map(rows.map((r) => [r.id, r]));
  const seen = new Set<string>();
  const out: TraySession[] = [];
  for (const e of entries) {
    if (seen.has(e.tab)) continue;
    seen.add(e.tab);
    const row = byTab.get(e.tab);
    const status: GlyphKind = row && waits(row.status) ? row.status : "needs-permission";
    out.push({
      id: e.tab,
      project: row ? row.project : lastSegment(e.session.project ?? ""),
      projectKey: row ? row.projectKey : (e.session.project ?? ""),
      ...(row?.subfolder ? { subfolder: row.subfolder } : {}),
      name: row?.name ?? e.session.name,
      status,
      phrase: (row && waits(row.status) && row.phrase.trim()) || (status === "needs-question" ? "Has a question" : "Needs your permission"),
      agent: row?.agent ?? e.session.agent,
    });
  }
  // The other rows are in the list so a same-named twin makes a waiting terminal add its folder. They never count as waiting:
  // only a held request does, so a row that reads as waiting without one is listed as idle.
  for (const r of rows) {
    if (seen.has(r.id)) continue;
    out.push({ id: r.id, project: r.project, projectKey: r.projectKey, ...(r.subfolder ? { subfolder: r.subfolder } : {}), name: r.name, status: r.status === "none" || waits(r.status) ? "idle" : r.status, phrase: "", agent: r.agent });
  }
  return out;
}

export function trayModel(state: TrayState): TrayModel {
  return { items: trayItems(state), tooltip: trayTooltip(state), waiting: state.sessions.filter((s) => WAITING.has(s.status)).length };
}

/** What a tray menu choice does in the window. Open and Quit are the shell's own and never get here. */
export type TrayAction = { kind: "goto"; tab: string } | { kind: "nextWaiting" } | { kind: "overlay"; overlay: "settings" | "departures" | "doctor" } | { kind: "togglePause" };

/**
 * A jump to a session from outside the window (a tray choice, a banner) closes the board, the Settings page or the palette over it,
 * so the selection never changes behind a full-window page. Settings drops an unsaved form with it, as closing it does.
 */
export function jumpCloses(overlay: string | null): boolean {
  return overlay === "departures" || overlay === "settings" || overlay === "palette";
}

export function trayClosesOverlay(action: TrayAction, overlay: string | null): boolean {
  return jumpCloses(overlay) && (action.kind === "goto" || action.kind === "nextWaiting");
}

/** The tray's `pause` is the notifications pause, not the palette's Pause session. */
export function actionFor(id: string): TrayAction | null {
  const n = /^session-(.+)$/.exec(id);
  if (n) return { kind: "goto", tab: n[1]! };
  switch (id) {
    case "next-waiting":
    case "more":
      return { kind: "nextWaiting" };
    case "settings":
      return { kind: "overlay", overlay: "settings" };
    case "doctor":
      return { kind: "overlay", overlay: "doctor" };
    case "departures":
      return { kind: "overlay", overlay: "departures" };
    case "pause":
      return { kind: "togglePause" };
    default:
      return null;
  }
}

/** Keeps the shell's tray in step with `state`, sending the model only when it changes. `null` until the state is known. */
export function useTray(state: TrayState | null): void {
  const json = state ? JSON.stringify(trayModel(state)) : null;
  useEffect(() => {
    if (json === null) return;
    // No Tauri here (tests, a plain browser), or the shell has no tray: the tray is only a courtesy.
    Promise.resolve(invoke("set_tray", { model: JSON.parse(json) })).catch(() => {});
  }, [json]);
}

/** Calls `onAction` for each tray menu choice the shell passes on. */
export function useTrayActions(onAction: (action: TrayAction) => void): void {
  const latest = useRef(onAction);
  latest.current = onAction;
  useEffect(() => {
    let gone = false;
    let stop: (() => void) | undefined;
    listen<{ id: string }>("tray-action", (e) => {
      const action = actionFor(e.payload.id);
      if (action) latest.current(action);
    })
      .then((s) => (gone ? s() : (stop = s)))
      .catch(() => {}); // Outside Tauri (tests, a plain browser) there are no events.
    return () => {
      gone = true;
      stop?.();
    };
  }, []);
}
