/**
 * The requests for which the core types text of StackADE's own into the tab the path names, straight into its terminal: Ask agent and a
 * review's text, a region or an image, dropped files, Review, the comments on the changes and a question about the pull request. `fill`
 * and `send` do too, and only the CLI asks for them. A new route that types belongs here.
 */
const FILL = /^\/v1\/sessions\/([^/?]+)\/(?:input|fill|send|paste|paste-paths|review|comments|github\/ask)$/;

/** How many such requests are out, by tab id. */
const out = new Map<string, number>();
const listeners = new Set<(tabId: string) => void>();

/** Whether text of StackADE's own is on its way into this tab. */
export const beingFilled = (tabId: string): boolean => out.has(tabId);

/** Hears the tab of each such request just before it goes out. Returns the stop function. */
export function onFill(listener: (tabId: string) => void): () => void {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

/** Runs the request for `path`, and says so when it is one that fills a tab. */
export async function tellingFills<T>(path: string, request: () => Promise<T>): Promise<T> {
  const named = FILL.exec(path)?.[1];
  if (named === undefined) return request();
  const tabId = decodeURIComponent(named);
  out.set(tabId, (out.get(tabId) ?? 0) + 1);
  for (const listener of listeners) listener(tabId);
  try {
    return await request();
  } finally {
    const left = out.get(tabId)! - 1;
    if (left > 0) out.set(tabId, left);
    else out.delete(tabId);
  }
}
