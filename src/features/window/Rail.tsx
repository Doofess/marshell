import { AgentMark } from "../../components/AgentMark/AgentMark";
import { StatusGlyph } from "../../components/StatusGlyph/StatusGlyph";
import { drawsGlyph } from "../../components/StatusGlyph/glyphs";
import { commandById, shortcutLabel, type Os } from "../../lib/keymap";
import { MenuIcon } from "./MenuIcon";
import { selectsByCtrlSpace } from "../sidebar/rowPick";
import { rowLabel } from "../sidebar/labels";
import { calls, needsYou as waiting, pulses } from "../sidebar/pulse";
import { pulseRef } from "../sidebar/pulseClock";
import type { RowModel } from "../sidebar/types";
import { selectedProps } from "../../components/a11y/SelectedMark";
import "./Rail.css";

/**
 * The 52 px rail: the brand stripe, the vendor mark and a small status glyph per session, with a needs-you badge stack on top.
 * The marks are pictures the button's name already says, so they are hidden from it. A working session shows its vendor
 * mark moving instead of a glyph, as in the full rows, and a waiting one's item pulses instead, as an unseen Done's does beside its
 * check (#801). The list scrolls (wheel, touch, keys) with no scrollbar drawn. The Menu button is pinned under the list, outside the Sessions nav. The palette and sidebar buttons live in the top bar, so they stay put when the rail is shown.
 */
export function Rail({
  rows,
  needsYou,
  selectedId,
  visibleIds,
  os = "windows",
  onSelect,
  onOpenMenu,
  menuOpen,
}: {
  onOpenMenu?: (button: HTMLElement) => void;
  menuOpen?: boolean;
  rows: RowModel[];
  needsYou: number;
  selectedId?: string;
  visibleIds?: readonly string[];
  os?: Os;
  onSelect?: (id: string) => void;
}) {
  return (
    <div className="rail">
      <nav className="rail__nav" aria-label="Terminals">
        <div className="rail__list">
          {needsYou > 0 && (
            <div
              className="rail__badge"
              role="img"
              aria-label={`${needsYou} need you`}
            >
              <StatusGlyph kind="needs-permission" label="Needs you" />
              <span className="rail__count">{needsYou}</span>
            </div>
          )}
          {rows.map((r) => (
            <button
              key={r.id}
              ref={pulses(r, r.id === selectedId) ? pulseRef : undefined}
              type="button"
              {...selectedProps(
                r.id === selectedId &&
                  (!visibleIds || visibleIds.includes(r.id)),
                "current",
                "rail__item",
              )}
              data-visible={visibleIds?.includes(r.id) || undefined}
              data-muted={r.muted || undefined}
              data-agent={r.agent}
              data-calls={calls(r) || undefined}
              data-pulse={pulses(r, r.id === selectedId) || undefined}
              data-nav-row={r.id}
              aria-label={rowLabel(r)}
              onClick={onSelect && (() => onSelect(r.id))}
              onKeyDown={
                onSelect &&
                ((e) => {
                  if (!selectsByCtrlSpace(e)) return;
                  // Held off the button's own Space press, which would also click it.
                  e.preventDefault();
                  onSelect(r.id);
                })
              }
            >
              <span className="rail__stripe" aria-hidden="true" />
              <span className="rail__mark" aria-hidden="true">
                <AgentMark
                  agent={r.agent}
                  {...(r.agentName === undefined ? {} : { label: r.agentName })}
                  size={20}
                  working={r.status === "working"}
                />
                {r.status !== "working" && !waiting(r.status) && drawsGlyph(r.status) && (
                  <StatusGlyph kind={r.status} size={12} muted={r.muted} marked={r.marked} />
                )}
                {r.unread && <span className="rail__dot" aria-hidden="true" />}
              </span>
            </button>
          ))}
        </div>
      </nav>
      {onOpenMenu && (
        <button
          type="button"
          className="rail__menu"
          aria-label="Menu"
          aria-haspopup="menu"
          aria-expanded={menuOpen === true}
          aria-keyshortcuts={shortcutLabel(commandById("menu").binding!, os)}
          title={`Menu (${shortcutLabel(commandById("menu").binding!, os)})`}
          onClick={(e) => onOpenMenu(e.currentTarget)}
        >
          <MenuIcon />
        </button>
      )}
    </div>
  );
}
