/**
 * Whether a terminal may fit its grid to its host now (issue #65). A hidden terminal's host measures near empty, and a fit
 * there would resize its program to a few columns, so it waits until the tab is shown, which refits. While saved output is
 * `replaying` the grid is the replay's (sizedReplay.ts), which has the terminal fitted when it is over.
 */
export function shouldFit(visible: boolean, width: number, height: number, replaying: boolean): boolean {
  return visible && !replaying && width > 0 && height > 0;
}

/**
 * Whether a terminal sends its grid size to the core now, when no resize has done it yet. A terminal made behind another tab
 * sends nothing until it is shown, so its program starts at its real size instead of xterm's default 80x24. A size that a
 * replay gave the grid is never sent.
 */
export function sendsFirstSize(visible: boolean, sent: boolean, replaying: boolean): boolean {
  return visible && !sent && !replaying;
}
