import { ContextMenu, type MenuItem } from "../../components/ContextMenu/ContextMenu";
import { ContextRing } from "../../components/ContextRing/ContextRing";
import { AuxGlyph, StatusGlyph } from "../../components/StatusGlyph/StatusGlyph";
import type { ApprovalRequest } from "../approval/types";
import { Lane } from "../lane/Lane";
import { laneLayout, nextWaiting, pending } from "../lane/laneLayout";
import { SessionRow, type RowDrag } from "../sidebar/SessionRow";
import { dragOver, dragStarted, dropOrder, edgeAt, rowIdAt, type DragState } from "../sidebar/reorder";
import { inRenameBox, menuStillValid, sameMenuItems } from "../sidebar/rowMenu";
import type { RowModel } from "../sidebar/types";
import { groupBounds, groupedOrder, groupRows } from "../sidebar/grouping";
import { Peek } from "../peek/Peek";
import { peekFromMenu, rowPeek, usePeek } from "../peek/usePeek";
import { Fragment, useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { commandById, shortcutLabel, type Os } from "../../lib/keymap";
import type { ShellName } from "../terminal/scriptedShell";
import { shellLayout } from "./shellLayout";
import { ShellPanel } from "./ShellPanel";
import { MenuIcon } from "./MenuIcon";
import "./Sidebar.css";

/** Height of a comfortable row: the `--row-comfortable` token (a test keeps the two equal). */
export const ROW_HEIGHT = 56;

export type SidebarFooter = { planPct?: number; fiveHourPct?: number; doctorIssues?: number };

/** The plain shell under the list. Left out, the sidebar is just the lane, the list and the footer. */
export type SidebarShell = { shellName?: ShellName; headerName?: string; cwd?: string; collapsed?: boolean; os?: Os; terminal?: ReactNode; failed?: boolean; onRetry?: () => void; openDisabled?: boolean; forceOpen?: boolean; onToggle?: () => void; onOpenAsSession?: () => void };

/**
 * The expanded sidebar: the needs-you lane, the session list, an optional plain shell, and a 40 px footer with plan use
 * and the doctor (left out when `footer` is). The list scrolls (wheel, touch, keys) with no scrollbar drawn, and every session is in it; the selected
 * row is the one tab stop and scrolls into view when it takes focus. Unknown plan usage is left out of the footer.
 */
export function Sidebar({
  rows,
  requests,
  height,
  width,
  selectedId,
  visibleIds,
  os,
  footer,
  onOpenDoctor,
  onOpenMenu,
  menuOpen,
  shell,
  renamingId,
  onRename,
  onRenameCancel,
  onReorder,
  onSelect,
  onReview,
  onSetup,
  menuItems,
  onMenuRun,
  grouped = false,
  renderCard,
  onJumpRequest,
  readScreen,
  canPeek,
  peekFont,
  onPeekClose,
}: {
  rows: RowModel[];
  requests: ApprovalRequest[];
  /** The lane's full card. Left out it is the static one (stories). */
  renderCard?: (request: ApprovalRequest) => ReactNode;
  /** A one-liner in the lane was chosen: go to its session. */
  onJumpRequest?: (request: ApprovalRequest) => void;
  /** A session's last rows as text, for Peek. Left out, rows have no Peek. */
  readScreen?: (id: string) => Promise<string[]>;
  /** Whether a row's screen can be read (an ended tab has no pty): Space on a row that can't does nothing. Left out, every row can. */
  canPeek?: (id: string) => boolean;
  /** The terminal's font stack, which Peek's text is drawn in. Left out, the app's mono font. */
  peekFont?: string;
  /** Esc closed Peek: put focus back in the terminal. */
  onPeekClose?: () => void;
  height: number;
  width: number;
  /** The session on screen. */
  selectedId?: string;
  /** The session on screen, which is marked selected (none while History is shown). Left out, `selectedId` is marked. */
  visibleIds?: readonly string[];
  /** The platform, for the modifier key a click or a drag checks. Defaults to Windows. */
  os?: Os;
  footer?: SidebarFooter;
  /** A click on the footer's Doctor count opens the Doctor. Left out, the count is only read. */
  onOpenDoctor?: () => void;
  /** The Menu button at the footer's left; left out, there is none. Gets the button, to anchor the menu on. */
  onOpenMenu?: (button: HTMLElement) => void;
  /** The menu is open: the button says so. */
  menuOpen?: boolean;
  shell?: SidebarShell;
  /** F2: the row whose name is a text box, and what its Enter and its Escape or blur do. */
  renamingId?: string | null;
  onRename?: (id: string, name: string) => void;
  onRenameCancel?: (opts: { refocus: boolean }) => void;
  /** Dragging a row to a new place gives the whole new order. Left out, rows are not draggable. */
  onReorder?: (ids: string[]) => void;
  /** A click on a row gives its session id. */
  onSelect?: (id: string) => void;
  /** Opens the review of a task row's session (its Review changes button). */
  onReview?: (id: string) => void;
  /** Opens the hooks setup from a Claude Code row that says "Status limited". */
  onSetup?: (id: string) => void;
  /** The items of a row's right-click menu. Left out, rows have no menu. */
  menuItems?: (id: string) => MenuItem[];
  /** A menu item was chosen: the row's session id and the item's id. */
  onMenuRun?: (id: string, itemId: string, anchor: { x: number; y: number }) => void;
  /** Rows under a heading per project (name and count); a drag moves a row only inside its group. Off by default. */
  grouped?: boolean;
}) {
  const issues = footer?.doctorIssues ?? 0;
  const [drag, setDrag] = useState<DragState | null>(null);
  // The open menu keeps the items it opened with, so they stay the same objects while it is open.
  const [menu, setMenu] = useState<{ id: string; anchor: { x: number; y: number }; items: MenuItem[] } | null>(null);
  const root = useRef<HTMLElement>(null);
  const peek = usePeek(readScreen);
  const closePeek = () => {
    peek.close();
    onPeekClose?.();
  };
  // Grouped, the list is the groups one after another, and a move or a drop stays inside the dragged row's group.
  const groups = grouped ? groupRows(rows) : null;
  const shown = groups ? groupedOrder(groups) : rows;
  const ids = shown.map((r) => r.id);
  // The row's state moving under it (a resume, an exit) changes what it offers: the menu closes rather than show a stale item.
  const menuValid = menuStillValid(menu?.id ?? null, ids) && (!menu || !menuItems || sameMenuItems(menu.items, menuItems(menu.id)));
  // The row closed, went away or changed while its menu was open: the menu goes too, and never acts on it.
  useEffect(() => {
    if (menu && !menuValid) setMenu(null);
  }, [menu, menuValid]);
  // The window listeners of a drag in progress read the current rows and groups through this, since the render that started it is stale.
  const live = useRef({ ids, groups, onReorder });
  live.current = { ids, groups, onReorder };
  const endDrag = useRef<(() => void) | null>(null);
  const dropClick = useRef<(() => void) | null>(null);
  // Leaving mid-drag removes the listeners.
  useEffect(
    () => () => {
      endDrag.current?.();
      dropClick.current?.();
    },
    [],
  );
  // The click that follows a real drag's release is ignored, once: the next click or a short timeout clears this, so it never leaks to a later click.
  const swallowNextClick = () => {
    dropClick.current?.();
    const clear = () => {
      window.removeEventListener("click", swallow, true);
      clearTimeout(timer);
      dropClick.current = null;
    };
    const swallow = (e: MouseEvent) => {
      e.stopPropagation();
      e.preventDefault();
      clear();
    };
    const timer = setTimeout(clear, 100);
    window.addEventListener("click", swallow, true);
    dropClick.current = clear;
  };
  const startPress = (id: string, startX: number, startY: number) => {
    endDrag.current?.();
    let state: DragState | null = null;
    let cancelled = false;
    const finish = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("keydown", onKey);
      endDrag.current = null;
      setDrag(null);
    };
    const onMove = (e: PointerEvent) => {
      if (cancelled) return;
      if (!state) {
        if (!dragStarted(e.clientX - startX, e.clientY - startY)) return;
        state = { id };
        setDrag(state);
      }
      const { ids, groups } = live.current;
      const hit = document.elementFromPoint(e.clientX, e.clientY);
      const overId = rowIdAt(hit);
      const bounds = groups ? groupBounds(groups, id) : undefined;
      let next: DragState = { id };
      // Not over a row, or over another project's row, is no place to drop: no indicator.
      if (overId !== null && !(bounds && (ids.indexOf(overId) < bounds.start || ids.indexOf(overId) >= bounds.end))) {
        const box = hit!.closest("[data-row-id]")!.getBoundingClientRect();
        next = dragOver(state, overId, edgeAt(e.clientY, box.top, box.height));
      }
      if (next.over?.id !== state.over?.id || next.over?.edge !== state.over?.edge) {
        state = next;
        setDrag(next);
      }
    };
    const onUp = () => {
      const moved = state !== null;
      const { ids, groups, onReorder } = live.current;
      const over = (state as DragState | null)?.over;
      const order = !cancelled && over ? dropOrder(ids, id, over.id, over.edge, groups ? groupBounds(groups, id) : undefined) : null;
      finish();
      if (moved) swallowNextClick();
      if (order) onReorder?.(order);
    };
    // A cancelled pointer sends no click, so there is nothing to swallow.
    const onCancel = () => finish();
    // Escape drops the drag with no change; the release that follows still ends it and swallows its click.
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || !state) return;
      cancelled = true;
      setDrag(null);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
    window.addEventListener("keydown", onKey);
    endDrag.current = finish;
  };
  const dragFor = (id: string): RowDrag | undefined => {
    if (!onReorder) return undefined;
    return {
      dropEdge: drag?.over?.id === id ? drag.over.edge : undefined,
      dragging: drag?.id === id,
      onPointerDown: (e) => {
        // The primary button alone, and no modifier (a click with a modifier is not a drag start): a right-click, a menu or a rename press is not a drag.
        if (e.button !== 0 || !e.isPrimary || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey || inRenameBox(e.target)) return;
        startPress(id, e.clientX, e.clientY);
      },
    };
  };
  const tabStop = shown.some((r) => r.id === selectedId) ? selectedId : shown[0]?.id;
  const row = (r: RowModel) => (
    <SessionRow
      key={r.id}
      row={r}
      density="comfortable"
      // With visible ids, a session that is not on screen (the store's choice standing in when none is) is not marked.
      selected={visibleIds ? visibleIds.includes(r.id) : r.id === selectedId}
      focused={visibleIds ? visibleIds.includes(r.id) && r.id === selectedId : false}
      tabStop={r.id === tabStop}
      drag={dragFor(r.id)}
      onSelect={onSelect && (() => onSelect(r.id))}
      onReview={onReview && (() => onReview(r.id))}
      onSetup={onSetup && (() => onSetup(r.id))}
      peek={rowPeek(readScreen, canPeek, r.id, peek.open)}
      onMenu={
        menuItems &&
        ((anchor) => {
          // The menu acts on the row under it by id and leaves the selection alone: selecting would change the session on screen,
          // and a menu only asks about the row.
          setMenu({ id: r.id, anchor, items: menuItems(r.id) });
        })
      }
      rename={r.id === renamingId && onRename && onRenameCancel ? { onCommit: (name) => onRename(r.id, name), onCancel: onRenameCancel } : undefined}
    />
  );
  const lane = laneLayout(pending(requests).length, height, nextWaiting(requests)?.kind === "card");
  const panel = shell ? shellLayout(height, lane.height, shell.collapsed, ROW_HEIGHT, shell.forceOpen) : null;
  const style = { inlineSize: width, ...(panel ? { "--shell-h": `${panel.height}px` } : {}), ...(footer || onOpenMenu ? {} : { "--footer-h": "0px" }) } as CSSProperties;
  return (
    <aside ref={root} className="sidebar" style={style} data-shell={panel ? "" : undefined} aria-label="Terminals and approvals">
      <Lane requests={requests} sidebarHeight={height} renderCard={renderCard} onJump={onJumpRequest} />
      <div
        className="sidebar__list"
        role="listbox"
        aria-label="Terminals"
        onKeyDown={(e) => {
          // Esc on a row while Peek is open: close it and go back to the terminal.
          if (e.key === "Escape" && peek.state && !e.defaultPrevented) {
            e.preventDefault();
            closePeek();
          }
        }}
      >
        {groups
          ? groups.map((g) => (
              <Fragment key={g.project}>
                <div className="sidebar__group" role="presentation">
                  <span className="sidebar__group-name">{g.project}</span>
                  <span className="sidebar__group-count">{g.rows.length}</span>
                </div>
                {g.rows.map(row)}
              </Fragment>
            ))
          : rows.map(row)}
      </div>
      {panel && shell && <ShellPanel height={panel.height} collapsed={panel.collapsed} auto={panel.auto} cwd={shell.cwd} shellName={shell.shellName} headerName={shell.headerName} os={shell.os} terminal={shell.terminal} failed={shell.failed} onRetry={shell.onRetry} openDisabled={shell.openDisabled} onToggle={shell.onToggle} onOpenAsSession={shell.onOpenAsSession} />}
      {peek.state && (() => {
        const r = rows.find((x) => x.id === peek.state!.id);
        return r ? <Peek row={r} rows={peek.state.rows} failed={peek.state.failed} font={peekFont} at={peek.state.at} onClose={closePeek} onPressOutside={peek.close} /> : null;
      })()}
      {menu && menuValid && onMenuRun !== undefined && (
        <ContextMenu
          label={`Terminal ${rows.find((r) => r.id === menu.id)?.name ?? ""}`}
          items={menu.items}
          anchor={menu.anchor}
          onRun={(itemId) => {
            setMenu(null);
            // Peek is the sidebar's own: it opens beside the row, and focus goes into it as for Space. The row holds focus meanwhile.
            if (itemId === "peek") {
              const id = menu.id;
              peekFromMenu(root.current?.querySelector<HTMLElement>(`[data-nav-row="${id}"]`), readScreen !== undefined, (el) => peek.open(id, el));
              return;
            }
            onMenuRun(menu.id, itemId, menu.anchor);
          }}
          onClose={({ refocus }) => {
            setMenu(null);
            if (refocus) root.current?.querySelector<HTMLElement>(`[data-nav-row="${menu.id}"]`)?.focus();
          }}
        />
      )}
      {(footer || onOpenMenu) && (
        <footer className="sidebar__footer">
          {onOpenMenu && (
            <button type="button" className="sidebar__menu" aria-label="Menu" aria-haspopup="menu" aria-expanded={menuOpen === true} aria-keyshortcuts={shortcutLabel(commandById("menu").binding!, os ?? "windows")} title={`Menu (${shortcutLabel(commandById("menu").binding!, os ?? "windows")})`} onClick={(e) => onOpenMenu(e.currentTarget)}>
              <MenuIcon />
            </button>
          )}
          {footer && <ContextRing pct={footer.planPct} label="5-hour plan" />}
          {/* The ring says the same to a screen reader, when it shows. */}
          {footer?.fiveHourPct !== undefined && (
            <span className="sidebar__plan" aria-hidden={footer.planPct !== undefined ? "true" : undefined}>
              5h {Math.round(footer.fiveHourPct)}%
            </span>
          )}
          <span className="sidebar__spacer" />
          {footer?.doctorIssues !== undefined &&
            (() => {
              const label = issues > 0 ? `Doctor: ${issues} ${issues === 1 ? "issue" : "issues"}` : "Doctor: no issues";
              const inner = (
                <>
                  <span aria-hidden="true">{issues > 0 ? <AuxGlyph kind="caution" /> : <StatusGlyph kind="done-seen" size={12} />}</span>
                  <span aria-hidden="true">{issues}</span>
                </>
              );
              return onOpenDoctor ? (
                <button type="button" className="sidebar__doctor" aria-label={label} onClick={onOpenDoctor}>
                  {inner}
                </button>
              ) : (
                <span className="sidebar__doctor" role="img" aria-label={label}>
                  {inner}
                </span>
              );
            })()}
        </footer>
      )}
    </aside>
  );
}
