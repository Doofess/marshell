import { useEffect, useEffectEvent, useState } from "react";
import { fileGone } from "../preview/previewApi";
import { PANE_LIMITS } from "./paneState";

/** How many files are asked about at once, so a drive that hangs never holds every connection to the core. */
const AT_ONCE = 4;

const NONE: ReadonlySet<string> = new Set();

/** A path on a share, WSL's included: asking about one could start a distro or wait on a network, so it isn't asked. */
const onShare = (path: string) => /^[\\/]{2}/.test(path);

/**
 * Remembers which files are known to be gone. A check walks `paths` in order until ten are there (the list shows ten, so
 * the gone ones' places are filled by the next), asking no more than the saved entries (`PANE_LIMITS.recent`). It answers
 * with everything known to be gone, the same set as before when nothing changed, or null when a newer check took over.
 */
export function goneChecker(ask: (path: string) => Promise<boolean>) {
  let known = NONE;
  let latest = 0;
  const asking = new Map<string, Promise<boolean>>();
  // A file that can't be checked stays listed, and one still being asked about isn't asked twice.
  const one = (path: string) => {
    if (onShare(path)) return Promise.resolve(false);
    let answer = asking.get(path);
    if (!answer) {
      answer = ask(path)
        .catch(() => false)
        .finally(() => asking.delete(path));
      asking.set(path, answer);
    }
    return answer;
  };
  return async (paths: readonly string[]): Promise<ReadonlySet<string> | null> => {
    const run = ++latest;
    const answers = new Map<string, boolean>();
    for (let at = 0, there = 0; there < PANE_LIMITS.shownRecent && at < paths.length; ) {
      const batch = paths.slice(at, at + Math.min(AT_ONCE, PANE_LIMITS.shownRecent - there));
      const gone = await Promise.all(batch.map(one));
      if (run !== latest) return null;
      batch.forEach((path, i) => answers.set(path, gone[i]!));
      at += batch.length;
      there += gone.filter((g) => !g).length;
    }
    if ([...answers].some(([path, gone]) => known.has(path) !== gone)) {
      const next = new Set(known);
      for (const [path, gone] of answers) {
        if (gone) next.add(path);
        else next.delete(path);
      }
      known = next;
    }
    return known;
  };
}

/**
 * The recent files known to be gone, checked when the empty Files panel comes on screen (`panel`, or it turns to another
 * `place`), when the + menu opens (`menu`), and when the window gets the focus back while either shows. No timer, no watcher.
 */
export function useGoneFiles(paths: readonly string[], place: string, { panel, menu }: { panel: boolean; menu: boolean }): ReadonlySet<string> {
  const [gone, setGone] = useState(NONE);
  const [checker] = useState(() => goneChecker(fileGone));
  const check = useEffectEvent(() => void checker(paths).then((next) => next && setGone(next)));
  useEffect(() => {
    if (!panel) return;
    const again = () => check();
    again();
    window.addEventListener("focus", again);
    return () => window.removeEventListener("focus", again);
  }, [panel, place]);
  useEffect(() => {
    if (!menu) return;
    const again = () => check();
    again();
    window.addEventListener("focus", again);
    return () => window.removeEventListener("focus", again);
  }, [menu]);
  return gone;
}
