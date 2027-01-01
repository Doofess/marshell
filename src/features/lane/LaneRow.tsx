import { StatusGlyph } from "../../components/StatusGlyph/StatusGlyph";
import { headline } from "../approval/headline";
import type { ApprovalRequest } from "../approval/types";
import { formatAge } from "../sidebar/format";
import { drawnStatus, plainWait, spokenLabel, terminalLabel } from "../sidebar/labels";

/** A waiting request that is not the target: a 36 px one-liner, naming its terminal "billing · pwsh" as the card does (a screen reader also hears a repeated name's place). */
export function LaneRow({ request, onJump }: { request: ApprovalRequest; onJump?: (request: ApprovalRequest) => void }) {
  // A session asking for permission in its own terminal (no request is held for it) shows its row's phrase, not "Has a question".
  const { detail, commandEnded } = request;
  const terminalPermission = request.asks === "permission" && detail.kind === "question";
  const isQuestion = detail.kind === "question" && !terminalPermission;
  // A command's end asks nothing (#801): its own words, the check and "Needs you", never a "?".
  const what = (terminalPermission || commandEnded) && detail.kind === "question" ? detail.question || "Needs permission" : headline(detail);
  return (
    <button type="button" className="lane-row" aria-label={`${spokenLabel(request.session)} ${what} ${formatAge(request.waitingMs)}. ${plainWait(request) ? "Needs you" : isQuestion ? "Has a question" : "Needs permission"}.`} data-agent={request.session.agent} onClick={() => onJump?.(request)}>
      <StatusGlyph kind={drawnStatus(isQuestion ? "needs-question" : "needs-permission", commandEnded)} />
      <span className="lane-row__name" dir="auto">
        {terminalLabel(request.session)}
      </span>{" "}
      <span className="lane-row__what" dir="auto">
        {what}
      </span>{" "}
      <span className="lane-row__time">{formatAge(request.waitingMs)}</span>
    </button>
  );
}
