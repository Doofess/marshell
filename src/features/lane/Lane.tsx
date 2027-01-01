import type { ReactNode } from "react";
import { ApproveCard } from "../approval/ApproveCard";
import type { ApprovalRequest } from "../approval/types";
import { LaneRow } from "./LaneRow";
import { LANE, held, laneLayout, orderLane, pending } from "./laneLayout";
import "./Lane.css";

/**
 * The needs-you lane (docs/PLAN.md "Layout"), which draws held requests alone: a terminal that asks in its own terminal is said
 * by its row (#802). It has no header: with no held request and no receipt it renders nothing. The oldest held request is the
 * target and shows as a full card; the rest are one-liners. Receipts of answers just given show above them and are not counted.
 * It is capped at 40% of the sidebar and never scrolls: it shows whole rows and a request it leaves out is reached by its row and
 * Ctrl+Shift+N.
 */
export function Lane({
  requests,
  sidebarHeight,
  renderCard = (r) => <ApproveCard request={r} />,
  onJump,
}: {
  requests: ApprovalRequest[];
  sidebarHeight: number;
  /** The full card for the target. Defaults to the static card. */
  renderCard?: (request: ApprovalRequest) => ReactNode;
  /** A one-liner was chosen: go to its session. */
  onJump?: (request: ApprovalRequest) => void;
}) {
  const drawn = held(requests);
  const ordered = orderLane(pending(drawn));
  const settled = drawn.filter((r) => r.state.phase !== "pending");
  const layout = laneLayout(ordered.length, sidebarHeight);
  const shown = ordered.slice(0, layout.visible);
  if (shown.length === 0 && settled.length === 0) return null;
  return (
    <section className="lane" aria-label="Needs you" style={{ blockSize: layout.height + settled.length * LANE.collapsed }} data-clipped={layout.clipped || undefined} data-count={ordered.length}>
      <div className="lane__list" role="list">
        {settled.map((r) => (
          <div key={r.id} role="listitem" className="lane__item">
            <ApproveCard request={r} />
          </div>
        ))}
        {shown.map((r, i) => (
          <div key={r.id} role="listitem" className="lane__item">
            {i === 0 && layout.expanded ? renderCard(r) : <LaneRow request={r} onJump={onJump} />}
          </div>
        ))}
      </div>
    </section>
  );
}
