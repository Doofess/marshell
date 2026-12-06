/**
 * The Command key symbol (U+2318), drawn for the command palette button. An inline outline, never the text glyph, since Windows fonts draw
 * U+2318 differently. One closed path on a 24 unit grid: a square with a loop (a 270° arc, radius 3) at each corner,
 * mirrored on both axes. The lines sit at 9.75 and 14.25 and the arc centres at 6.75 and 17.25, so at 16 px (1.5 units a pixel) they land
 * on pixel centres with a 1 px stroke; at 200 % the same stroke is 2 px and lands on whole pixels. The stroke is a little lighter than
 * the other window icons' 1.25 px because four loops pack more ink into the same box.
 */
export function CommandIcon({ size = 16 }: { size?: number }) {
  return (
    <svg className="command-icon" data-icon="command" width={size} height={size} viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
      <path d="M14.25 6.75V17.25A3 3 0 1 0 17.25 14.25H6.75A3 3 0 1 0 9.75 17.25V6.75A3 3 0 1 0 6.75 9.75H17.25A3 3 0 1 0 14.25 6.75Z" />
    </svg>
  );
}
