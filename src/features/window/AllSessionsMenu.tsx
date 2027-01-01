import { StatusGlyph } from "../../components/StatusGlyph/StatusGlyph";
import { drawsGlyph } from "../../components/StatusGlyph/glyphs";
import { kindName } from "../../components/AgentMark/kinds";
import { drawnStatus, nameAndStatus, namedStatus, plainWait, spokenLabel } from "../sidebar/labels";
import { inSentence } from "../sessions/phraseCase";
import type { RowModel } from "../sidebar/types";
import { selectedProps } from "../../components/a11y/SelectedMark";
import "./AllSessionsMenu.css";

/**
 * Every terminal in a popover. The main window never scrolls, but a
 * menu may, so this list does (with the themed scrollbar visible).
 */
export function AllSessionsMenu({ rows, selectedId, title = "All terminals" }: { rows: RowModel[]; selectedId?: string; title?: string }) {
  return (
    <div className="all-sessions" role="dialog" aria-label={title}>
      <header className="all-sessions__header">
        <span className="all-sessions__title">{title}</span>
        <span className="all-sessions__count">
          {rows.length} {rows.length === 1 ? "terminal" : "terminals"}
        </span>
      </header>
      <div className="all-sessions__list scroll-menu">
        {rows.map((r) => (
          <button key={r.id} type="button" {...selectedProps(r.id === selectedId, "current", "all-sessions__row")} data-agent={r.agent} aria-label={`${spokenLabel(r)}, ${inSentence(r.phrase).replace(/`/g, "")}. ${nameAndStatus(kindName(r.agent, r.agentName), namedStatus(r), plainWait(r))}.`}>
            <span className="all-sessions__stripe" aria-hidden="true" />
            {/* A row with no status keeps the glyph's column empty, so the names line up. */}
            {drawsGlyph(r.status) ? <StatusGlyph kind={drawnStatus(r.status, r.commandEnded)} muted={r.muted} marked={r.marked} /> : <span className="all-sessions__no-status" aria-hidden="true" />}
            {/* Project first, then the name, as terminalLabel says them: the button's name leads with the same words. */}
            <span className="all-sessions__project" dir="auto">
              {r.project}
            </span>{" "}
            <span className="all-sessions__name" dir="auto">
              {r.name}
            </span>{" "}
            <span className="all-sessions__phrase" dir="auto">
              {r.phrase}
            </span>
          </button>
        ))}
      </div>
    </div>
  );
}
