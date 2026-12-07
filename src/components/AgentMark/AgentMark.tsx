import { useId, type CSSProperties } from "react";
import { AGENT_NAMES, CRITTER_LEGS, GENERIC_PIECES, MARK_PATHS, STILL_MARKS, critterSnapsToPixels, isAgentId, type AgentId } from "./agents";
import { TOOL_NAMES, TOOL_PATHS, isToolId, type ToolId } from "./tools";
import type { SessionKind } from "./kinds";
import "./agent-colors.css";
import "./AgentMark.css";

/**
 * The vendor mark for a session's CLI, in the agent's brand colour. Unknown agents get the generic terminal mark.
 * `working` lets motion.css animate it with the vendor's own loop. Claude's critter is always drawn as a torso and four
 * legs in two pairs, and a working one walks (the legs step in alternate pairs while the body bobs); a working Antigravity is drawn as a bell and tentacles that move separately; a working custom agent keeps its frame and prompt still while only the underscore blinks.
 * A recognised harness's mark (`STILL_MARKS`) never works: Marshell reads no status of one, so `working` means nothing to it.
 */
/** Where Antigravity's arch splits into bell and tentacles, in the 24-unit mark. Its working loop is a jellyfish swimming up. */
const BELL_BOTTOM = 13.5;

export function AgentMark({ agent, size = 16, working = false, label }: { agent: SessionKind; size?: 12 | 16 | 20; working?: boolean; /** The name of an agent whose mark is the generic one (a manifest agent): it replaces "Own agent". */ label?: string }) {
  // A manual CLI's mark is always still: it is drawn from its own path and `working` means nothing to it.
  if (isToolId(agent)) return <ToolMark tool={agent} size={size} />;
  return <VendorMark agent={agent} size={size} working={working} {...(label === undefined ? {} : { label })} />;
}

function ToolMark({ tool, size }: { tool: ToolId; size: 12 | 16 | 20 }) {
  return (
    <svg className="agent-mark" data-agent={tool} data-tool="" role="img" aria-label={TOOL_NAMES[tool]} width={size} height={size} viewBox="0 0 24 24">
      <path className="agent-mark__body" d={TOOL_PATHS[tool]} fill="currentColor" fillRule="evenodd" />
    </svg>
  );
}

function VendorMark({ agent, size, working: asked, label }: { agent: AgentId; size: 12 | 16 | 20; working: boolean; label?: string }) {
  const id: AgentId = isAgentId(agent) ? agent : "generic";
  // A recognised harness's mark is always still, whatever a caller says.
  const working = asked && !STILL_MARKS.includes(id);
  const d = MARK_PATHS[id];
  const critter = id === "claude";
  const snap = critter && critterSnapsToPixels(size);
  const pieces = working && id === "generic" ? GENERIC_PIECES : undefined;
  const jelly = id === "antigravity" && working;
  const uid = useId().replace(/[^a-zA-Z0-9]/g, "");
  return (
    <svg className="agent-mark" data-agent={id} data-working={working || undefined} role="img" aria-label={id === "generic" && label ? label : AGENT_NAMES[id]} width={size} height={size} viewBox="0 0 24 24">
      <path className="agent-mark__body" d={d} fill="currentColor" fillRule="evenodd" shapeRendering={snap ? "crispEdges" : undefined} />
      {critter &&
        (["a", "b"] as const).flatMap((pair) =>
          CRITTER_LEGS[pair].map((leg) => <path key={leg} className="agent-mark__leg" data-pair={pair} d={leg} fill="currentColor" shapeRendering={snap ? "crispEdges" : undefined} />),
        )}
      {pieces && (
        <g className="agent-mark__pieces" aria-hidden="true">
          {pieces.map((piece, i) => (
            <path key={i} className="agent-mark__piece" style={{ "--i": i } as CSSProperties} d={piece} fill="currentColor" fillRule="evenodd" />
          ))}
        </g>
      )}
      {jelly && (
        <g className="agent-mark__parts" aria-hidden="true">
          <clipPath id={`${uid}-bell`}>
            <rect x="-4" y="-4" width="32" height={BELL_BOTTOM + 4} />
          </clipPath>
          <clipPath id={`${uid}-tentacles`}>
            <rect x="-4" y={BELL_BOTTOM} width="32" height={28 - BELL_BOTTOM} />
          </clipPath>
          <g clipPath={`url(#${uid}-bell)`}>
            <path className="agent-mark__bell" d={d} fill="currentColor" fillRule="evenodd" />
          </g>
          <g clipPath={`url(#${uid}-tentacles)`}>
            <path className="agent-mark__tentacles" d={d} fill="currentColor" fillRule="evenodd" />
          </g>
        </g>
      )}
    </svg>
  );
}
