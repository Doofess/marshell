/** The least height a dropdown is capped to, so a tiny window still shows a few rows to scroll through. */
export const MENU_MIN_ROOM = 96;
/** The gap kept between a dropdown and the launcher's edge. */
export const MENU_MARGIN = 8;

const room = (n: number) => (Number.isFinite(n) ? n : 0);

/**
 * Where a chip's dropdown opens and how tall it may be (#317). It opens upward from the chip's bottom edge, as the ticket rules,
 * unless the list does not fit there and the launcher has more room below the chip: then it opens downward from the chip's top
 * edge. A list that fits nowhere is capped to the roomier side and scrolls inside it, so the menu never leaves the window.
 */
export function menuPlacement({ above, below, needed }: { above: number; below: number; needed: number }): { side: "up" | "down"; room: number } {
  const up = room(above);
  const down = room(below);
  const side = room(needed) <= up || up >= down ? "up" : "down";
  return { side, room: Math.max(MENU_MIN_ROOM, side === "up" ? up : down) };
}

/**
 * The room a dropdown has around its chip, in the launcher's own box: above, up to the chip's bottom edge (the menu covers the chip
 * and grows from it); below, down from the chip's top edge. Both keep a margin from the launcher's edge. A menu `beside` its field
 * (the folder's, over a text input that must stay visible) stops at the field's own edges instead: above, up to its top edge;
 * below, down from its bottom edge.
 */
export function roomAround(chip: { top: number; bottom: number }, launcher: { top: number; bottom: number }, anchor: "cover" | "beside" = "cover"): { above: number; below: number } {
  return anchor === "beside"
    ? { above: chip.top - launcher.top - MENU_MARGIN, below: launcher.bottom - chip.bottom - MENU_MARGIN }
    : { above: chip.bottom - launcher.top - MENU_MARGIN, below: launcher.bottom - chip.top - MENU_MARGIN };
}
