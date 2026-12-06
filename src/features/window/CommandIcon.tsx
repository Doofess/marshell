// The path is Lucide's `command` icon (ISC, derived from Feather, MIT): see THIRD_PARTY_NOTICES.md, "Lucide's command icon".
/**
 * The Command key symbol (U+2318), drawn for the command palette button. An inline outline, never the text glyph, since Windows fonts draw
 * U+2318 differently. One closed path on a 24 unit grid: a square with a loop (a 270° arc, radius 3) at each corner, mirrored on both axes.
 * Drawn at 16 px with a 1.875 unit stroke, which is 1.25 px on screen: the weight of the sidebar and panel icons beside it.
 */
export function CommandIcon({ size = 16 }: { size?: number }) {
  return (
    <svg className="command-icon" data-icon="command" width={size} height={size} viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.875" strokeLinecap="round" strokeLinejoin="round">
      <path d="M15 6v12a3 3 0 1 0 3-3H6a3 3 0 1 0 3 3V6a3 3 0 1 0-3 3h12a3 3 0 1 0-3-3" />
    </svg>
  );
}
