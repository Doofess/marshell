import { useId, type CSSProperties } from "react";
import { AGENT_NAMES, AMP_PIECES, CRITTER_LEGS, CURSOR_CUBE, CURSOR_POINTER, GENERIC_PIECES, MARK_PATHS, critterSnapsToPixels, isAgentId, type AgentId } from "./agents";
import { TOOL_NAMES, TOOL_PATHS, isToolId, type ToolId } from "./tools";
import type { SessionKind } from "./kinds";
import "./agent-colors.css";
import "./AgentMark.css";

/**
 * The vendor mark for a session's CLI, in the agent's brand colour. Unknown agents get the generic terminal mark.
 * `working` lets motion.css animate it with the vendor's own loop. Claude's critter is always drawn as a torso and four
 * legs in two pairs, and a working one walks (the legs step in alternate pairs while the body bobs); a working Antigravity is drawn as a bell and tentacles that move separately; a working custom agent keeps its frame and prompt still while only the underscore blinks; a working Copilot stays still while
 * parts of it flash dark, each on its own tempo, like a current.
 */
/** Where Antigravity's arch splits into bell and tentacles, in the 24-unit mark. Its working loop is a jellyfish swimming up. */
const BELL_BOTTOM = 13.5;

/**
 * Copilot's electricity: parts of the face (left ear, left goggle, nose bridge, right goggle, right ear, lower face). Each
 * is a box in the 24-unit mark, clipped to the shape of the mark, and flashes on its own tempo: `tempo` stretches the
 * loop (so the parts drift in and out of step and the rhythm never repeats) and `phase` is how far into its loop it starts.
 */
const ZONES = [
  { x: -1, y: 8, width: 6.2, height: 15, tempo: 0.62, phase: 0.1 },
  { x: 5, y: 2, width: 6.3, height: 9, tempo: 1.1, phase: 0.55 },
  { x: 10, y: 2, width: 4, height: 10, tempo: 0.85, phase: 0.3 },
  { x: 12.7, y: 2, width: 6.3, height: 9, tempo: 1.45, phase: 0.8 },
  { x: 18.8, y: 8, width: 6.2, height: 15, tempo: 0.72, phase: 0.45 },
  { x: 5, y: 11, width: 14, height: 12, tempo: 1.25, phase: 0.02 },
] as const;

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

function VendorMark({ agent, size, working, label }: { agent: AgentId; size: 12 | 16 | 20; working: boolean; label?: string }) {
  const id: AgentId = isAgentId(agent) ? agent : "generic";
  const d = MARK_PATHS[id];
  const critter = id === "claude";
  const snap = critter && critterSnapsToPixels(size);
  const pointer = id === "cursor" && working;
  const pieces = working ? (id === "amp" ? AMP_PIECES : id === "generic" ? GENERIC_PIECES : undefined) : undefined;
  const charge = id === "copilot" && working;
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
      {pointer && (
        <g className="agent-mark__cursor" aria-hidden="true">
          <mask id={`${uid}-cut`} maskUnits="userSpaceOnUse" x="-6" y="-6" width="36" height="36">
            <rect x="-6" y="-6" width="36" height="36" fill="white" />
            <path className="agent-mark__pointer" d={CURSOR_POINTER} fill="black" />
          </mask>
          <path d={CURSOR_CUBE} mask={`url(#${uid}-cut)`} fill="currentColor" />
        </g>
      )}
      {charge && (
        <g className="agent-mark__charge" aria-hidden="true">
          <clipPath id={`${uid}-shape`}>
            <path d={d} clipRule="evenodd" />
          </clipPath>
          <g clipPath={`url(#${uid}-shape)`}>
            {ZONES.map(({ tempo, phase, ...box }, i) => (
              <rect key={i} className="agent-mark__zone" style={{ "--k": tempo, "--d": phase } as CSSProperties} {...box} />
            ))}
          </g>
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
