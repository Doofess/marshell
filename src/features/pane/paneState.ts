import type { ChangesDrafts } from "../../generated/ChangesDrafts";
import type { PaneEntry } from "../../generated/PaneEntry";
import type { PaneTab } from "../../generated/PaneTab";
import type { PaneView } from "../../generated/PaneView";
import type { Panels } from "../../generated/Panels";
import type { RecentFile } from "../../generated/RecentFile";
import type { SessionTabs } from "../../generated/SessionTabs";
import type { TreeState } from "../../generated/TreeState";
import type { TreeView } from "../../generated/TreeView";
import { BLANK, isPageUrl, pageTitle, sameUrl } from "../browser/address";
import type { ViewportId } from "../browser/viewport";
import { DRAFT_PICKED_MAX, DRAFT_SENT_MAX, draftBase, draftCommentOk, pickedOk, sentOk, treeFolderOk } from "./paneRules";
import { type PanelId, PANELS, type Stack, type Weights, activeIn, isPanelId, onScreen, panelOf, panelOfPath, panelTabs, stackOf, stackPanels } from "./panels";

export type { PaneEntry };

/** The pane's limits: tabs per session, history entries per tab, recent files saved and shown, and tabs kept loaded. */
export const PANE_LIMITS = { tabs: 32, history: 50, recent: 200, shownRecent: 10, kept: 4 } as const;

/** The narrowest and widest saved width of the pane, in pixels. */
const WIDTH_MIN = 320;
const WIDTH_MAX = 4096;

export type View = "rendered" | "source";
/** Where a PDF is showing: its page from 1, and how far down it, as a fraction of the page's height from 0 to 1. */
export type Place = { page: number; top: number };
export type OpenTarget = { path: string; line?: number; col?: number; view?: View; place?: Place };
export type PaneAction =
  /**
   * A new tab, or its existing tab; shows the pane. With `preview` (from the file tree) a new tab is the panel's preview tab and
   * replaces the one it has; an existing tab is selected as it is. Without it, a tab shown as a preview is kept.
   */
  | { type: "open"; session: string; project: string; target: OpenTarget; preview?: true }
  /** A preview tab becomes an ordinary one. */
  | { type: "keep"; session: string; paneTab: string }
  /** The session's file tree: its root and open folders (relative folders only, at most 500). */
  | { type: "tree"; session: string; tree: TreeState }
  /** The window's tree view, merged: the width is clamped to 160 to 2048. */
  | { type: "treeView"; view: Partial<TreeView> }
  /** A link inside a tab: pushes its history. */
  | { type: "navigate"; session: string; paneTab: string; project: string; target: OpenTarget }
  | { type: "back" | "forward"; session: string; paneTab: string }
  | { type: "setView"; session: string; paneTab: string; view: View }
  | { type: "viewport"; session: string; paneTab: string; viewport: ViewportId | null }
  | { type: "place"; session: string; paneTab: string; place: Place }
  | { type: "select"; session: string; paneTab: string }
  /** The next or previous tab, wrapping. */
  | { type: "step"; session: string; panel: PanelId; by: 1 | -1 }
  | { type: "close"; session: string; paneTab: string }
  /** The session's Changes drafts: at most 50 comments and 1,000 folded files (the first in key order). Null, or drafts with nothing in them, remove them. */
  | { type: "drafts"; session: string; drafts: ChangesDrafts | null }
  /** `to` is the index the tab ends at among its panel's tabs; the other panel's tabs keep their places in the session's list. */
  | { type: "move"; session: string; paneTab: string; to: number }
  /**
   * A web address: a new browser tab, or the tab already showing it (about:blank always makes a new one); shows the pane with the
   * Browser panel in it. With `background` it never changes `open` or the stack, and selects the tab only when Browser had none.
   */
  | { type: "openPage"; session: string; url: string; background?: true }
  /**
   * `marshell open`: a tab added behind the one on screen, or the tab already showing it, marked as new. It never changes `open`. It
   * selects the tab only in a panel that had none. `onScreen`: the pane is open with this session shown.
   */
  | { type: "openBackground"; session: string; kind: "file" | "browser"; target: string; by: string; project: string; onScreen: boolean }
  /** The panel's selected tab is in front of the person: it loses its "new" mark (`opened_by` stays). */
  | { type: "seen"; session: string; panel: PanelId }
  /** A browser tab's page moved or got a title: the tab's entry follows it. */
  | { type: "page"; session: string; paneTab: string; url: string; title: string | null }
  /** Shows the pane; writes the stack of `session` down when none is saved. */
  | { type: "show"; session: string | null }
  /** Hides the pane; the stack stays. */
  | { type: "hide" }
  | { type: "toggle"; session: string | null }
  /** A panel's own toggle: its key, its button or its x. */
  | { type: "panel"; panel: PanelId; session: string | null }
  /** The panel's expand button: the session's panel expands over the pane and the terminal, or stops. Nothing while the pane is hidden. */
  | { type: "expand"; panel: PanelId; session: string | null }
  /** The divider moved: whole weights, 1 to 100000, merged into the stack's. `session` is the one the drawn stack was derived from. */
  | { type: "weights"; session?: string | null; weights: Weights }
  /** Writes the stack down when none is saved. */
  | { type: "pin"; session: string }
  | { type: "width"; width: number | null }
  /** "Open as a session": the shell's set becomes the new session's; the shell has none after. */
  | { type: "handOver"; from: string; to: string };

const NO_TABS: SessionTabs = { tabs: [], active: null };

/** The session's tabs; an empty set when it has none. */
export function tabsOf(s: PaneView, session: string | null | undefined): SessionTabs {
  return (session != null && s.sessions[session]) || NO_TABS;
}

/** The panel's selected tab in the session. */
export function activeTab(s: PaneView, session: string | null | undefined, panel: PanelId): PaneTab | undefined {
  const t = tabsOf(s, session);
  const id = activeIn(t, panel);
  return id === null ? undefined : t.tabs.find((x) => x.id === id);
}

/** Where the tab is now: the entry its history index points at. */
export function currentEntry(t: PaneTab): PaneEntry {
  return t.history[t.index]!;
}

const isWindowsPath = (p: string) => /^[a-zA-Z]:/.test(p) || p.startsWith("\\\\");

/** Two paths name one file: a Windows path ignores case and the kind of slash; any other path compares exactly. */
export function samePath(a: string, b: string): boolean {
  if (a === b) return true;
  if (!isWindowsPath(a) || !isWindowsPath(b)) return false;
  const norm = (p: string) => p.replace(/\\/g, "/").toLowerCase();
  return norm(a) === norm(b);
}

/** A browser tab: its one history entry holds the page's address. */
export const isBrowserTab = (t: PaneTab): boolean => t.kind === "browser";

/** The panel's preview tab, if it has one. */
export function previewTab(st: SessionTabs, panel: PanelId): PaneTab | undefined {
  return st.tabs.find((t) => t.preview === true && panelOf(t) === panel);
}

/** The tab as an ordinary one: no `preview` property. */
function kept(t: PaneTab): PaneTab {
  if (t.preview === undefined) return t;
  const { preview: _p, ...rest } = t;
  return rest;
}

/** A file tab showing this path; a browser tab never matches a path. */
const tabHas = (t: PaneTab, path: string) => !isBrowserTab(t) && samePath(currentEntry(t).path, path);

/** A browser tab showing this address; about:blank is never "already open". */
const tabShows = (t: PaneTab, url: string) => isBrowserTab(t) && url !== BLANK && sameUrl(currentEntry(t).path, url);

/** True when `open` or `openPage` would be refused: the session has 32 tabs and none shows this path or address. */
export function openRefused(s: PaneView, session: string, path: string): boolean {
  const { tabs } = tabsOf(s, session);
  if (tabs.length < PANE_LIMITS.tabs) return false;
  return isPageUrl(path) ? !tabs.some((t) => tabShows(t, path)) : !tabs.some((t) => tabHas(t, path));
}

export const lastSegment = (p: string) => p.split(/[/\\]/).filter((x) => x !== "").pop() ?? p;
const folderOf = (p: string) => p.split(/[/\\]/).filter((x) => x !== "").slice(-2, -1)[0] ?? "";

/** Each tab's title: a browser tab's page title, else the file's name, plus " — folder" for file tabs that share a name. */
export function tabTitles(tabs: readonly PaneTab[]): Map<string, string> {
  const names = tabs.map((t) => (isBrowserTab(t) ? null : lastSegment(currentEntry(t).path)));
  const out = new Map<string, string>();
  tabs.forEach((t, i) => {
    if (isBrowserTab(t)) {
      out.set(t.id, pageTitle(t.title, currentEntry(t).path));
      return;
    }
    const shared = names.filter((n) => n === names[i]).length > 1;
    const folder = folderOf(currentEntry(t).path);
    out.set(t.id, shared && folder ? `${names[i]} — ${folder}` : names[i]!);
  });
  return out;
}

/**
 * Every recent path of the project the panel could list, newest first, without those open in the session and without any web
 * address. None for a project that isn't known ("").
 */
export function recentCandidates(s: PaneView, project: string, session: string): string[] {
  if (project === "") return [];
  const openPaths = tabsOf(s, session).tabs.filter((t) => !isBrowserTab(t)).map((t) => currentEntry(t).path);
  return s.recent
    .filter((r) => samePath(r.project, project) && !isPageUrl(r.path) && !openPaths.some((p) => samePath(p, r.path)))
    .map((r) => r.path);
}

/** What the panel and the + menu list: at most 10 of `recentCandidates`, without the files known to be `gone`. */
export function recentFor(s: PaneView, project: string, session: string, gone?: ReadonlySet<string>): string[] {
  return recentCandidates(s, project, session)
    .filter((path) => !gone?.has(path))
    .slice(0, PANE_LIMITS.shownRecent);
}

/** The tab ids to keep loaded: `active` first, then the previous ones still open, at most 4. */
export function keptTabs(prev: readonly string[], active: string | null, open: readonly string[]): string[] {
  if (active === null) return [];
  const live = new Set(open);
  return [active, ...prev.filter((id) => id !== active && live.has(id))].slice(0, PANE_LIMITS.kept);
}

/**
 * The kept tabs that are drawn, in the order of the tabs: one for each file. Two tabs can come to show one file (a link followed
 * in one, Back, Forward, a layout saved that way), and a file has one document, one draft and one dot: a second editor on it would
 * write its draft over the first one's and its save would take the dot off both. The selected tab is the one drawn for its file;
 * for any other file it is the first kept tab that shows it. The one left out is drawn when it is selected, and opens on the draft
 * the other left.
 */
export function drawnTabs(tabs: readonly PaneTab[], kept: readonly string[], active: string | null): string[] {
  const held = new Set(kept);
  const fileOf = (t: PaneTab) => (isBrowserTab(t) ? null : currentEntry(t).path);
  const selected = tabs.find((t) => t.id === active);
  const taken: string[] = selected && fileOf(selected) !== null ? [fileOf(selected)!] : [];
  const drawn: string[] = [];
  for (const t of tabs) {
    if (!held.has(t.id)) continue;
    const file = fileOf(t);
    if (file !== null && t.id !== active) {
      if (taken.some((p) => samePath(p, file))) continue;
      taken.push(file);
    }
    drawn.push(t.id);
  }
  return drawn;
}

/** The recent list with this file first; the same array when it is already first, or when its project isn't known (""). */
function recentAfter(list: readonly RecentFile[], project: string, path: string): readonly RecentFile[] {
  if (project === "") return list;
  const first = list[0];
  if (first && first.project === project && first.path === path) return list;
  const rest = list.filter((r) => !(samePath(r.project, project) && samePath(r.path, path)));
  return [{ project, path }, ...rest].slice(0, PANE_LIMITS.recent);
}

function withRecent(s: PaneView, project: string, path: string): PaneView {
  const recent = recentAfter(s.recent, project, path) as RecentFile[];
  return recent === s.recent ? s : { ...s, recent };
}

function nextId(tabs: readonly PaneTab[]): string {
  let top = 0;
  for (const t of tabs) {
    const m = /^t(\d+)$/.exec(t.id);
    if (m) top = Math.max(top, Number(m[1]));
  }
  return `t${top + 1}`;
}

/**
 * Rewrites both selection fields from `activeIn`, so the layout holds what the core accepts: while a session has tabs `active` names
 * one of them (Files' selected tab, else Browser's), and `active_browser` is there only while Browser has a tab, naming its selected
 * one. It runs on a session before a change (an old layout's implied selections are written down before one of them changes) and
 * after every write of its tabs or selection. The same object when nothing changes.
 */
function settle(st: SessionTabs): SessionTabs {
  const files = activeIn(st, "files");
  const browser = activeIn(st, "browser");
  const active = files ?? browser;
  if (st.active === active && "active_browser" in st === (browser !== null) && (browser === null || st.active_browser === browser)) return st;
  const { active_browser: _old, ...rest } = st;
  return browser === null ? { ...rest, active } : { ...rest, active, active_browser: browser };
}

/** The tabs with the panel's selection set to this tab (not yet settled). */
function pick(st: SessionTabs, panel: PanelId, id: string): SessionTabs {
  return panel === "browser" ? { ...st, active_browser: id } : { ...st, active: id };
}

function setTabs(s: PaneView, session: string, next: SessionTabs): PaneView {
  return { ...s, sessions: { ...s.sessions, [session]: settle(next) } };
}

/** A stack as the layout holds it: the shown panels and the weights, for the window. A session's expansion is its own entry's. */
const panelsOf = (stack: Stack): Panels => ({ shown: [...stack.shown], weights: { ...stack.weights } });

/**
 * Takes away the expansions `keep` refuses, in every session. An entry left with no tabs, tree, drafts or expansion goes. The same
 * object when nothing changes.
 */
function pruneExpansions(s: PaneView, keep: (session: string, panel: string) => boolean): PaneView {
  let sessions = s.sessions;
  for (const [id, st] of Object.entries(s.sessions)) {
    if (st.expanded_panel === undefined || keep(id, st.expanded_panel)) continue;
    const { expanded_panel: _gone, ...rest } = st;
    if (rest.tabs.length === 0 && !rest.tree && !rest.changes) {
      const { [id]: _entry, ...others } = sessions;
      sessions = others;
    } else {
      sessions = { ...sessions, [id]: rest };
    }
  }
  return sessions === s.sessions ? s : { ...s, sessions };
}

/**
 * The pane is open with this panel on screen. A hidden pane shows the panel alone, keeping the weights, and no session keeps an
 * expansion of another panel. An open one adds the panel to what it shows (in the stack's order) and ends the session's expansion
 * unless it is of this panel; other sessions keep theirs. The stack is written down.
 */
function reveal(s: PaneView, session: string, panel: PanelId): PaneView {
  const stack = stackOf(s, session);
  if (!s.open) return pruneExpansions({ ...s, open: true, panels: panelsOf({ shown: [panel], weights: stack.weights, expanded: null }) }, (_id, p) => p === panel);
  const shown = stack.shown.includes(panel) ? stack.shown : PANELS.filter((p) => p === panel || stack.shown.includes(p));
  return pruneExpansions({ ...s, panels: panelsOf({ shown, weights: stack.weights, expanded: null }) }, (id, p) => id !== session || p === panel);
}

/**
 * `reveal`, then the session's entry set to `next`, which was built from the entry as it was before. The entry keeps an expansion
 * only of this panel, as `reveal` leaves it.
 */
function revealTabs(s: PaneView, session: string, panel: PanelId, next: SessionTabs): PaneView {
  let entry = next;
  if (entry.expanded_panel !== undefined && entry.expanded_panel !== panel) {
    const { expanded_panel: _ended, ...rest } = entry;
    entry = rest;
  }
  return setTabs(reveal(s, session, panel), session, entry);
}

/** The tabs with this one no longer marked new (the same object when it isn't). */
function seenTab(cur: SessionTabs, id: string): SessionTabs {
  if (!cur.tabs.some((t) => t.id === id && t.unseen)) return cur;
  return { ...cur, tabs: cur.tabs.map((t) => (t.id === id ? { ...t, unseen: false } : t)) };
}

/**
 * A line or column as the layout can hold it (a u32 in the core), or null. Output such as `app.log:1731234567890` reads as a path
 * and a line; a number the core can't hold would make it refuse every save of the layout while the tab is open.
 */
function place(n: number | null | undefined): number | null {
  return typeof n === "number" && Number.isInteger(n) && n >= 0 && n <= 0xffff_ffff ? n : null;
}

const TOP_MAX = 10_000;

/** A place as an entry holds it: the page at least 1 and a whole number, the top in ten-thousandths, clamped. */
function placeFields(p: Place): { page: number; top: number } {
  const page = Number.isFinite(p.page) ? Math.min(Math.max(Math.trunc(p.page), 1), 0xffff_ffff) : 1;
  const top = Number.isFinite(p.top) ? Math.min(Math.max(Math.round(p.top * TOP_MAX), 0), TOP_MAX) : 0;
  return { page, top };
}

/** The place an entry keeps, or null when it has no page. */
export function placeOf(e: PaneEntry): Place | null {
  return e.page == null ? null : { page: e.page, top: (e.top ?? 0) / TOP_MAX };
}

function entryOf(target: OpenTarget): PaneEntry {
  const entry: PaneEntry = { path: target.path, line: place(target.line), col: place(target.col), view: target.view ?? "rendered" };
  return target.place ? { ...entry, ...placeFields(target.place) } : entry;
}

/** Replaces one tab; the same state when `edit` returns the tab it was given. */
function editTab(s: PaneView, session: string, paneTab: string, edit: (t: PaneTab) => PaneTab): PaneView {
  const cur = s.sessions[session];
  const old = cur?.tabs.find((t) => t.id === paneTab);
  if (!cur || !old) return s;
  const next = edit(old);
  if (next === old) return s;
  return setTabs(s, session, { ...settle(cur), tabs: cur.tabs.map((t) => (t === old ? next : t)) });
}

/** Like `editTab`, for a file tab: a browser tab has no history to move through and no view to switch. */
function editFileTab(s: PaneView, session: string, paneTab: string, edit: (t: PaneTab) => PaneTab): PaneView {
  return editTab(s, session, paneTab, (t) => (isBrowserTab(t) ? t : edit(t)));
}

/** A title as the layout keeps it: at most 200 characters. */
const TITLE_MAX = 200;
const cutTitle = (title: string | null): string | null =>
  title === null || title.length <= TITLE_MAX ? title : Array.from(title).slice(0, TITLE_MAX).join("");

function openPage(s: PaneView, session: string, url: string, background: boolean): PaneView {
  if (!isPageUrl(url)) return s;
  const cur = settle(tabsOf(s, session));
  const existing = cur.tabs.find((t) => tabShows(t, url));
  if (existing) {
    if (background) return s;
    const seen = seenTab(cur, existing.id);
    if (seen === cur && onScreen(s, session).includes("browser") && activeIn(cur, "browser") === existing.id) return s;
    return revealTabs(s, session, "browser", pick(seen, "browser", existing.id));
  }
  if (cur.tabs.length >= PANE_LIMITS.tabs) return s;
  const tab: PaneTab = { id: nextId(cur.tabs), kind: "browser", history: [entryOf({ path: url })], index: 0, title: null, opened_by: null, unseen: false };
  const added = { ...cur, tabs: [...cur.tabs, tab] };
  // A background tab is selected only when Browser had none; `settle` does that.
  return background ? setTabs(s, session, added) : revealTabs(s, session, "browser", pick(added, "browser", tab.id));
}

function pageMoved(s: PaneView, session: string, paneTab: string, url: string, title: string | null): PaneView {
  if (!isPageUrl(url)) return s;
  const cut = cutTitle(title);
  return editTab(s, session, paneTab, (t) => {
    if (!isBrowserTab(t)) return t;
    if (currentEntry(t).path === url && t.index === 0 && t.history.length === 1 && t.title === cut) return t;
    return { ...t, history: [entryOf({ path: url })], index: 0, title: cut };
  });
}

function open(s: PaneView, session: string, project: string, target: OpenTarget, preview = false): PaneView {
  const cur = settle(tabsOf(s, session));
  const existing = cur.tabs.find((t) => tabHas(t, target.path));
  let next: PaneView;
  if (existing) {
    let tab = existing.unseen ? { ...existing, unseen: false } : existing;
    // Only the tree previews; any other open of a file in a preview tab keeps it.
    if (!preview) tab = kept(tab);
    const line = place(target.line);
    if (line !== null) {
      const e = currentEntry(existing);
      const col = place(target.col);
      if (e.line !== line || e.col !== col) {
        tab = { ...tab, history: existing.history.map((x, i) => (i === existing.index ? { ...x, line, col } : x)) };
      }
    }
    const panel = panelOf(existing);
    if (tab === existing && onScreen(s, session).includes(panel) && activeIn(cur, panel) === existing.id) {
      next = s;
    } else {
      const tabs = tab === existing ? cur.tabs : cur.tabs.map((t) => (t === existing ? tab : t));
      next = revealTabs(s, session, panel, pick({ ...cur, tabs }, panel, existing.id));
    }
  } else {
    const made: PaneTab = { id: nextId(cur.tabs), kind: "file", history: [entryOf(target)], index: 0, title: null, opened_by: null, unseen: false };
    const panel = panelOf(made);
    const old = preview ? previewTab(cur, panel) : undefined;
    // A preview replaces the panel's preview tab in place, under a new id so the viewer remounts.
    if (!old && cur.tabs.length >= PANE_LIMITS.tabs) return s;
    const tab = preview ? { ...made, preview: true } : made;
    const tabs = old ? cur.tabs.map((t) => (t === old ? tab : t)) : [...cur.tabs, tab];
    next = revealTabs(s, session, panel, pick({ ...cur, tabs }, panel, tab.id));
  }
  return withRecent(next, project, target.path);
}

function openBackground(s: PaneView, a: Extract<PaneAction, { type: "openBackground" }>): PaneView {
  const { session, kind, target, by } = a;
  const cur = settle(tabsOf(s, session));
  const existing = cur.tabs.find((t) => (kind === "browser" ? tabShows(t, target) : tabHas(t, target)));
  let next: PaneView;
  if (existing) {
    // The tab in front of the person needs no mark.
    const front = a.onScreen && activeIn(cur, panelOf(existing)) === existing.id;
    const marked = front ? existing : existing.opened_by === by && existing.unseen ? existing : { ...existing, opened_by: by, unseen: true };
    // A file the agent or `marshell open` shows is kept, even from a preview tab.
    const shown = kind === "file" ? kept(marked) : marked;
    next = shown === existing ? s : setTabs(s, session, { ...cur, tabs: cur.tabs.map((t) => (t === existing ? shown : t)) });
  } else {
    if (cur.tabs.length >= PANE_LIMITS.tabs) return s;
    const tab: PaneTab = { id: nextId(cur.tabs), kind, history: [entryOf({ path: target })], index: 0, title: null, opened_by: by, unseen: true };
    // `settle` selects it when its panel had no tab.
    next = setTabs(s, session, { ...cur, tabs: [...cur.tabs, tab] });
  }
  return kind === "file" ? withRecent(next, a.project, target) : next;
}

function navigate(s: PaneView, session: string, paneTab: string, project: string, target: OpenTarget): PaneView {
  const source = s.sessions[session]?.tabs.find((t) => t.id === paneTab);
  if (!source || isBrowserTab(source)) return s;
  // A link to a file of the other panel opens a tab there and leaves this tab's history alone.
  if (panelOfPath(target.path) !== panelOf(source)) return open(s, session, project, target);
  const moved = editFileTab(s, session, paneTab, (t) => {
    const history = [...t.history.slice(0, t.index + 1), entryOf(target)].slice(-PANE_LIMITS.history);
    return { ...t, history, index: history.length - 1 };
  });
  return moved === s ? s : withRecent(moved, project, target.path);
}

/** Back or Forward: the tab moves through its history, and one that lands on an entry of the other panel goes there, selected. */
function goThrough(s: PaneView, session: string, paneTab: string, by: 1 | -1): PaneView {
  const cur = s.sessions[session];
  const old = cur?.tabs.find((t) => t.id === paneTab);
  if (!cur || !old || isBrowserTab(old)) return s;
  const index = old.index + by;
  if (index < 0 || index >= old.history.length) return s;
  const tab = { ...old, index };
  const panel = panelOf(tab);
  const tabs = cur.tabs.map((t) => (t === old ? tab : t));
  if (panel === panelOf(old)) return setTabs(s, session, { ...settle(cur), tabs });
  return revealTabs(s, session, panel, pick(seenTab({ ...settle(cur), tabs }, paneTab), panel, paneTab));
}

function close(s: PaneView, session: string, paneTab: string): PaneView {
  const cur = s.sessions[session];
  const at = cur ? cur.tabs.findIndex((t) => t.id === paneTab) : -1;
  if (!cur || at < 0) return s;
  const was = settle(cur);
  const panel = panelOf(cur.tabs[at]!);
  const tabs = cur.tabs.filter((_, i) => i !== at);
  if (tabs.length === 0) {
    // A session with a tree, Changes drafts or an expanded panel keeps them, with no tabs.
    if (cur.tree || cur.changes || cur.expanded_panel !== undefined) {
      const kept: SessionTabs = { tabs: [], active: null };
      if (cur.tree) kept.tree = cur.tree;
      if (cur.changes) kept.changes = cur.changes;
      if (cur.expanded_panel !== undefined) kept.expanded_panel = cur.expanded_panel;
      return { ...s, sessions: { ...s.sessions, [session]: kept } };
    }
    const { [session]: _gone, ...sessions } = s.sessions;
    return { ...s, sessions };
  }
  if (activeIn(was, panel) !== paneTab) return setTabs(s, session, { ...was, tabs });
  // The panel's neighbour: the tab that follows it in the panel, else the one before.
  const mine = was.tabs.filter((t) => panelOf(t) === panel);
  const from = mine.findIndex((t) => t.id === paneTab);
  const next = mine[from + 1] ?? mine[from - 1];
  if (!next) return setTabs(s, session, { ...was, tabs });
  return setTabs(s, session, pick(seenTab({ ...was, tabs }, next.id), panel, next.id));
}

const TREE_FOLDERS_MAX = 500;
const TREE_ROOT_MAX = 4096;
const TREE_WIDTH_MIN = 160;
const TREE_WIDTH_MAX = 2048;

const DRAFT_COMMENTS_MAX = 50;
const DRAFT_FOLDS_MAX = 1000;

/**
 * Sets the session's Changes drafts, held to the core's rules: the core refuses the whole layout over one draft it can't keep, so a comment
 * or fold it would refuse is left out and the base is cut. Nothing in them removes them, and a session left with no tabs, tree or drafts goes.
 */
function setDrafts(s: PaneView, session: string, drafts: ChangesDrafts | null): PaneView {
  const cur = s.sessions[session];
  const ids = new Set<string>();
  const kept = (c: ChangesDrafts["comments"][number]) => draftCommentOk(c) && !ids.has(c.id) && ids.add(c.id) !== undefined;
  const comments = drafts ? drafts.comments.filter(kept).slice(0, DRAFT_COMMENTS_MAX) : [];
  const uniq = <T extends { id: string }>(list: T[], ok: (t: T) => boolean, max: number): T[] => {
    const seen = new Set<string>();
    return list.filter((t) => ok(t) && !seen.has(t.id) && seen.add(t.id) !== undefined).slice(0, max);
  };
  const picked = drafts ? uniq(drafts.picked, pickedOk, DRAFT_PICKED_MAX) : [];
  const sent = drafts ? uniq(drafts.sent, sentOk, DRAFT_SENT_MAX) : [];
  const keys = drafts ? Object.keys(drafts.folds).filter(treeFolderOk).sort() : [];
  if (!drafts || (comments.length === 0 && keys.length === 0 && picked.length === 0 && sent.length === 0)) {
    if (!cur || !cur.changes) return s;
    const { changes: _gone, ...rest } = cur;
    if (rest.tabs.length === 0 && !rest.tree && rest.expanded_panel === undefined) {
      const { [session]: _s, ...sessions } = s.sessions;
      return { ...s, sessions };
    }
    return setTabs(s, session, rest);
  }
  const folds: { [key in string]: boolean } = {};
  for (const k of keys.slice(0, DRAFT_FOLDS_MAX)) folds[k] = drafts.folds[k]!;
  return setTabs(s, session, { ...(cur ?? { tabs: [], active: null }), changes: { ...drafts, base: drafts.base === null ? null : draftBase(drafts.base), comments, picked, sent, folds } });
}

/** Sets the session's tree, keeping only the folders the core accepts and the first 500; the session's tabs are untouched. */
function setTree(s: PaneView, session: string, tree: TreeState): PaneView {
  if ([...tree.root].length > TREE_ROOT_MAX) return s;
  const expanded = tree.expanded.filter(treeFolderOk).slice(0, TREE_FOLDERS_MAX);
  const cur = tabsOf(s, session);
  const was = cur.tree;
  if (was && was.root === tree.root && was.expanded.length === expanded.length && was.expanded.every((f, i) => f === expanded[i])) return s;
  return setTabs(s, session, { ...cur, tree: { root: tree.root, expanded } });
}

function setTreeView(s: PaneView, view: Partial<TreeView>): PaneView {
  const was: TreeView = s.tree ?? { hidden: false, width: null };
  const hidden = typeof view.hidden === "boolean" ? view.hidden : was.hidden;
  let width = was.width;
  if (view.width === null) width = null;
  else if (typeof view.width === "number" && Number.isFinite(view.width)) width = Math.round(Math.min(TREE_WIDTH_MAX, Math.max(TREE_WIDTH_MIN, view.width)));
  return hidden === was.hidden && width === was.width && s.tree ? s : { ...s, tree: { hidden, width } };
}

/** The stack as `show` and `toggle` leave it: the saved one, or the one the session's tabs imply, written down. */
function shownWith(s: PaneView, session: string | null): PaneView {
  return { ...s, open: true, panels: s.panels ?? panelsOf(stackOf(s, session)) };
}

function panelToggle(s: PaneView, panel: PanelId, session: string | null): PaneView {
  const stack = stackOf(s, session);
  // From a hidden pane the panel is shown alone: no session keeps an expansion of another panel.
  if (!s.open) return pruneExpansions({ ...s, open: true, panels: panelsOf({ shown: [panel], weights: stack.weights, expanded: null }) }, (_id, p) => p === panel);
  if (stackPanels(stack).includes(panel)) {
    // Hiding a panel ends its expansion in every session. The only panel shown: the pane hides and the panel stays shown.
    const next = stack.shown.length === 1 ? { ...s, open: false, panels: panelsOf(stack) } : { ...s, panels: panelsOf({ shown: stack.shown.filter((p) => p !== panel), weights: stack.weights, expanded: null }) };
    return pruneExpansions(next, (_id, p) => p !== panel);
  }
  // Showing a panel ends the session's own expansion; other sessions keep theirs.
  const shown = PANELS.filter((p) => p === panel || stack.shown.includes(p));
  return pruneExpansions({ ...s, panels: panelsOf({ shown, weights: stack.weights, expanded: null }) }, (id, p) => id !== session || p === panel);
}

/** The session's panel expands over the pane and the terminal, or stops. It works with one panel shown. */
function expand(s: PaneView, panel: PanelId, session: string | null): PaneView {
  if (!s.open || session === null) return s;
  const stack = stackOf(s, session);
  if (!stack.shown.includes(panel)) return s;
  const cur = s.sessions[session];
  if (stack.expanded === panel) return pruneExpansions({ ...s, panels: panelsOf(stack) }, (id) => id !== session);
  return setTabs({ ...s, panels: panelsOf(stack) }, session, { ...(cur ?? NO_TABS), expanded_panel: panel });
}

/** The 1 to 100000 whole weight of a number, or null for one that is not a finite number. */
function weightOf(n: unknown): number | null {
  return typeof n === "number" && Number.isFinite(n) ? Math.min(100_000, Math.max(1, Math.round(n))) : null;
}

/** Merges the divider's weights into the saved stack; with no stack saved, into the one `stackOf` gives for the session, which is then saved. */
function mergeWeights(s: PaneView, weights: Weights, session: string | null): PaneView {
  const stack = stackOf(s, session);
  const merged: Weights = { ...stack.weights };
  let changed = false;
  for (const [key, value] of Object.entries(weights)) {
    const w = weightOf(value);
    if (!isPanelId(key) || w === null) continue;
    if (merged[key] !== w) changed = true;
    merged[key] = w;
  }
  return changed ? { ...s, panels: panelsOf({ ...stack, weights: merged }) } : s;
}

export function paneReducer(s: PaneView, a: PaneAction): PaneView {
  switch (a.type) {
    case "open":
      return open(s, a.session, a.project, a.target, a.preview === true);
    case "keep":
      return editFileTab(s, a.session, a.paneTab, kept);
    case "tree":
      return setTree(s, a.session, a.tree);
    case "drafts":
      return setDrafts(s, a.session, a.drafts);
    case "treeView":
      return setTreeView(s, a.view);
    case "navigate":
      return navigate(s, a.session, a.paneTab, a.project, a.target);
    case "openPage":
      return openPage(s, a.session, a.url, a.background === true);
    case "openBackground":
      return openBackground(s, a);
    case "seen": {
      const cur = settle(tabsOf(s, a.session));
      const id = activeIn(cur, a.panel);
      if (id === null) return s;
      const shown = seenTab(cur, id);
      return shown === cur ? s : setTabs(s, a.session, shown);
    }
    case "page":
      return pageMoved(s, a.session, a.paneTab, a.url, a.title);
    case "back":
      return goThrough(s, a.session, a.paneTab, -1);
    case "forward":
      return goThrough(s, a.session, a.paneTab, 1);
    case "viewport":
      return editTab(s, a.session, a.paneTab, (t) => {
        if (panelOf(t) !== "browser" || t.viewport === (a.viewport ?? undefined)) return t;
        const { viewport: _was, ...rest } = t;
        return a.viewport === null ? rest : { ...rest, viewport: a.viewport };
      });
    case "setView":
      return editFileTab(s, a.session, a.paneTab, (t) =>
        currentEntry(t).view === a.view ? t : { ...t, history: t.history.map((e, i) => (i === t.index ? { ...e, view: a.view } : e)) },
      );
    case "place": {
      const fields = placeFields(a.place);
      return editFileTab(s, a.session, a.paneTab, (t) => {
        const e = currentEntry(t);
        return e.page === fields.page && e.top === fields.top
          ? t
          : { ...t, history: t.history.map((x, i) => (i === t.index ? { ...x, ...fields } : x)) };
      });
    }
    case "select": {
      const raw = s.sessions[a.session];
      const tab = raw?.tabs.find((t) => t.id === a.paneTab);
      if (!raw || !tab) return s;
      const cur = settle(raw);
      const panel = panelOf(tab);
      // Choosing the tab already selected is still the person's first look at it.
      const shown = seenTab(cur, a.paneTab);
      if (activeIn(cur, panel) === a.paneTab && shown === raw) return s;
      return setTabs(s, a.session, pick(shown, panel, a.paneTab));
    }
    case "step": {
      const raw = s.sessions[a.session];
      if (!raw) return s;
      const cur = settle(raw);
      const mine = cur.tabs.filter((t) => panelOf(t) === a.panel);
      if (mine.length === 0) return s;
      const here = activeIn(cur, a.panel);
      const at = mine.findIndex((t) => t.id === here);
      const n = mine.length;
      const id = mine[(((at < 0 ? 0 : at + a.by) % n) + n) % n]!.id;
      return id === here ? s : setTabs(s, a.session, pick(seenTab(cur, id), a.panel, id));
    }
    case "close":
      return close(s, a.session, a.paneTab);
    case "move": {
      const raw = s.sessions[a.session];
      const tab = raw?.tabs.find((t) => t.id === a.paneTab);
      if (!raw || !tab || !Number.isFinite(a.to)) return s;
      const panel = panelOf(tab);
      const mine = raw.tabs.filter((t) => panelOf(t) === panel);
      const from = mine.indexOf(tab);
      const to = Math.min(mine.length - 1, Math.max(0, Math.round(a.to)));
      if (to === from) return s;
      const order = mine.filter((t) => t !== tab);
      order.splice(to, 0, tab);
      // The panel's tabs fill the places the panel held; the other panel's tabs stay where they were.
      let n = 0;
      const tabs = raw.tabs.map((t) => (panelOf(t) === panel ? order[n++]! : t));
      return setTabs(s, a.session, { ...settle(raw), tabs });
    }
    case "handOver": {
      const from = s.sessions[a.from];
      const to = s.sessions[a.to];
      if (!from || (to && to.tabs.length > 0)) return s;
      const { [a.from]: _gone, ...rest } = s.sessions;
      const next: SessionTabs = { tabs: from.tabs, active: from.active };
      if (from.active_browser !== undefined) next.active_browser = from.active_browser;
      const tree = to?.tree ?? from.tree;
      if (tree !== undefined) next.tree = tree;
      const changes = to?.changes ?? from.changes;
      if (changes !== undefined) next.changes = changes;
      const expanded = to?.expanded_panel ?? from.expanded_panel;
      if (expanded !== undefined) next.expanded_panel = expanded;
      return { ...s, sessions: { ...rest, [a.to]: next } };
    }
    case "show":
      return s.open ? s : shownWith(s, a.session);
    case "hide":
      return s.open ? { ...s, open: false } : s;
    case "toggle":
      return s.open ? { ...s, open: false } : shownWith(s, a.session);
    case "panel":
      return panelToggle(s, a.panel, a.session);
    case "expand":
      return expand(s, a.panel, a.session);
    case "weights":
      return mergeWeights(s, a.weights, a.session ?? null);
    case "pin":
      return s.panels ? s : { ...s, panels: panelsOf(stackOf(s, a.session)) };
    case "width": {
      if (a.width === null) return s.width === null ? s : { ...s, width: null };
      if (!Number.isFinite(a.width)) return s;
      const width = Math.round(Math.min(WIDTH_MAX, Math.max(WIDTH_MIN, a.width)));
      return width === s.width ? s : { ...s, width };
    }
  }
}
