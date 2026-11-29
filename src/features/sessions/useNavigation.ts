import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import { inMenu } from "../../components/ContextMenu/menuKeys";
import type { KeyEventLike } from "../../lib/bindings";
import type { Os } from "../../lib/keymap";
import { interpretBlur, interpretKeyDown, interpretKeyUp, interpretMissedRelease, type FocusKind } from "../../lib/navigation/keys";
import { run, type Result } from "../../lib/navigation/machine";
import { topName } from "../../lib/navigation/names";
import { DEFAULT_NAV_MODIFIER, isNavModifierHeld } from "../../lib/navigation/modifier";
import { INITIAL_NAV, sameTarget, type NavContext, type NavEffect, type NavEvent, type NavLayout, type NavState, type Rect, type SideStop, type Target } from "../../lib/navigation/types";
import { focusedPage } from "../browser/pageStore";
import { spokenLabel, terminalLabel, type Twin } from "../sidebar/labels";
import { isTextBox } from "../tasks/reviewOpen";
import { measureNavLayout } from "./navLayout";

/**
 * The navigation state of the one live window. It lives outside React because the terminal's key handler (TerminalView) asks
 * `claimsKey` synchronously, between the window's capture listener and xterm, and must see the state that listener just made.
 */
let current: NavState = INITIAL_NAV;
const watchers = new Set<() => void>();

/** Replaces the window's navigation state (the hook does; tests reset it) and tells whoever watches it. */
export function setNavState(state: NavState): void {
  current = state;
  watchers.forEach((w) => w());
}

/** Calls `watcher` after every change of the navigation state: a page's list of claimed keys depends on it. Returns the unsubscribe function. */
export function subscribeNav(watcher: () => void): () => void {
  watchers.add(watcher);
  return () => void watchers.delete(watcher);
}

/** True when the navigation layer takes this key from the terminal or the page: a chord it acts on, never a plain program key. */
export function claimsKey(e: KeyEventLike, os: Os, focus: FocusKind): boolean {
  return interpretKeyDown(e, { os, nav: DEFAULT_NAV_MODIFIER, focus, state: current })?.preventDefault === true;
}

/** Where the keyboard is: in a terminal, in a text box, on a control, or on nothing (the page, or the main area made focusable). */
export function focusKindOf(el: Element | null): FocusKind {
  // A page that has the keyboard is in the side pane, never in a terminal, whatever `document.activeElement` still names (S12 finding 8).
  if (focusedPage() !== null) return "control";
  if (!el) return "none";
  if (el.closest(".xterm")) return "terminal";
  // The editor's text is an editable element, not an input: its Esc, Tab and Ctrl+Shift+arrows are its own, as a text box's are.
  if (isTextBox(el as HTMLElement) || (el as HTMLElement).isContentEditable === true) return "editable";
  if (el.matches("button, a, select, summary, [role=option], [tabindex]") && !el.matches(".window__main")) return "control";
  return "none";
}

/** The navigation model run over a batch of events: what the hook does on each key, without React or a DOM. */
export function step(state: NavState, events: NavEvent[], ctx: NavContext): Result {
  return run(state, events, ctx);
}

export { topName };

export type TopAction = "palette" | "launcher" | "sidebar" | "panel-browser" | "panel-files" | "panel-changes";

/** What releasing the cursor on a top-bar control does: the same as clicking it. Null for an id with no action. */
export function topAction(id: string): TopAction | null {
  return id === "palette" || id === "launcher" || id === "sidebar" || id === "panel-browser" || id === "panel-files" || id === "panel-changes" ? id : null;
}

/**
 * Each row's two names for the navigation: `spoken` for the receipts a screen reader hears ("Selected billing · pwsh, 2 of 3"),
 * and `drawn` for the cursor's hint, which never shows a repeated name's place.
 */
export function navNames(rows: ReadonlyArray<{ id: string; project?: string; name: string; twin?: Twin }>): { spoken: Record<string, string>; drawn: Record<string, string> } {
  return {
    spoken: Object.fromEntries(rows.map((r) => [r.id, spokenLabel(r)])),
    drawn: Object.fromEntries(rows.map((r) => [r.id, terminalLabel(r)])),
  };
}

/** What the hint under the cursor draws: "billing · api", "Empty slot 2", "Command palette". A row's name comes from `drawn`. */
export function labelOf(t: Target, ctx: NavContext, drawn: Record<string, string>): string {
  const session = (id: string) => drawn[id] || "Terminal";
  if (t.kind === "row") return session(t.id);
  if (t.kind === "top") return topName(t.id);
  if (t.kind === "side") return ctx.side?.find((p) => p.id === t.panel)?.name ?? t.panel;
  const n = ctx.panes[t.index] ?? null;
  return n === null ? `Empty slot ${t.index + 1}` : session(n);
}

export type NavCursorView = { rect: Rect; label: string };

type Options = {
  os: Os;
  /** Off while the launcher, an overlay or the Review sheet has the keys. */
  enabled: boolean;
  /** The tab id in each pane on screen, in pane order (`null` for an empty one). */
  panes: Array<string | null>;
  /** The view's focused pane. */
  selectedPane: number | null;
  /** Each row's spoken name, for the receipts (`navNames(rows).spoken`). */
  names: Record<string, string>;
  /** Each row's drawn name, for the cursor's hint (`navNames(rows).drawn`): no repeated name's place. */
  drawn: Record<string, string>;
  /** The panels of the side pane that are drawn, in Tab's order, each with its spoken name; empty: Tab never stops in the pane. */
  side: readonly SideStop[];
  /** The id of the panel that has focus right now, or null when focus is in none of them. */
  sideFocused: string | null;
  /** The window, which the cursor's rects are measured against. */
  root: RefObject<HTMLElement | null>;
  apply: (effect: NavEffect) => void;
};

/**
 * Keyboard navigation for the live window: hold Ctrl+Shift and Tab through the terminals, or press an arrow to move a cursor over
 * the panes, the session list and the top bar; releasing selects what it is on. Ctrl+Shift+Backspace selects nothing.
 * `send` runs the same events from elsewhere (the palette's rows).
 */
export function useNavigation(opts: Options): { cursor: NavCursorView | null; noneSelected: boolean; send: (events: NavEvent[]) => void } {
  const [cursor, setCursor] = useState<NavCursorView | null>(null);
  const [noneSelected, setNoneSelected] = useState(false);
  const optsRef = useRef(opts);
  optsRef.current = opts;
  const noneRef = useRef(noneSelected);
  noneRef.current = noneSelected;
  const layout = useRef<NavLayout>([]);

  const send = useCallback((events: NavEvent[]) => {
    if (events.length === 0) return;
    const o = optsRef.current;
    // Measured on the key press, never on render: the window may have changed since the last one.
    if (o.root.current && events.some((e) => e.type !== "modifier-down")) layout.current = measureNavLayout(o.root.current);
    const ctx: NavContext = { panes: o.panes, layout: layout.current, names: o.names, side: o.side };
    const from: NavState = { ...current, selectedPane: noneRef.current ? null : o.selectedPane, selectedSide: o.sideFocused !== null && o.side.some((p) => p.id === o.sideFocused) ? o.sideFocused : null };
    const { state, effects } = step(from, events, ctx);
    setNavState(state);
    const at = state.cursor;
    const rect = at ? layout.current.find((l) => sameTarget(l.target, at))?.rect : undefined;
    setCursor(at && rect ? { rect, label: labelOf(at, ctx, o.drawn) } : null);
    for (const effect of effects) {
      if (effect.type === "deselect") setNoneSelected((noneRef.current = true));
      else if (effect.type === "select-pane" || effect.type === "bring-into-view") setNoneSelected((noneRef.current = false));
      o.apply(effect);
    }
  }, []);

  useEffect(() => {
    if (!opts.enabled) return;
    const keyDown = (chordPhase: boolean) => (e: KeyboardEvent) => {
      // Chords are read first (capture), so neither the terminal nor a list sees them; a plain key comes last (bubble), so a menu's
      // own Esc or Tab, which stops the key, wins.
      if (isNavModifierHeld(e, DEFAULT_NAV_MODIFIER) !== chordPhase || (!chordPhase && e.defaultPrevented)) return;
      // An open row menu owns its keys: a chord there is not navigation.
      if (inMenu(e.target)) return;
      const result = interpretKeyDown(e, { os: optsRef.current.os, nav: DEFAULT_NAV_MODIFIER, focus: focusKindOf(document.activeElement), state: current });
      if (!result) return;
      if (result.preventDefault) {
        e.preventDefault();
        e.stopPropagation();
      }
      send(result.events);
    };
    // First of all: a hold whose release went to a page ends at the next key without the modifier.
    const missed = (e: KeyboardEvent) => send(interpretMissedRelease(e, { nav: DEFAULT_NAV_MODIFIER, state: current }));
    const capture = keyDown(true);
    const bubble = keyDown(false);
    const keyUp = (e: KeyboardEvent) => send(interpretKeyUp(e, { nav: DEFAULT_NAV_MODIFIER, state: current }));
    const blur = () => send(interpretBlur(current));
    // A click into a terminal selects it again.
    const focusIn = (e: FocusEvent) => {
      if (noneRef.current && e.target instanceof Element && focusKindOf(e.target) === "terminal") setNoneSelected((noneRef.current = false));
    };
    window.addEventListener("keydown", missed, true);
    window.addEventListener("keydown", capture, true);
    window.addEventListener("keydown", bubble);
    window.addEventListener("keyup", keyUp, true);
    window.addEventListener("blur", blur);
    window.addEventListener("focusin", focusIn);
    return () => {
      window.removeEventListener("keydown", missed, true);
      window.removeEventListener("keydown", capture, true);
      window.removeEventListener("keydown", bubble);
      window.removeEventListener("keyup", keyUp, true);
      window.removeEventListener("blur", blur);
      window.removeEventListener("focusin", focusIn);
      // A sheet opening mid-hold takes the keys, and the key-up goes to it: the hold ends here, cancelled.
      setNavState({ ...current, held: false, engaged: false, cursor: null });
      setCursor(null);
    };
  }, [opts.enabled, send]);

  return { cursor, noneSelected, send };
}
