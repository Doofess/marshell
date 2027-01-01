import { subscribePages } from "../browser/pageStore";

/**
 * Hears whether StackADE has the keyboard change: `gained` on the window's focus, `changed` on its blur and when a browser
 * page takes or gives the keyboard (`windowFocused` counts a page's as the window's). Returns how to stop.
 */
export function watchFocus(gained: () => void, changed: () => void): () => void {
  window.addEventListener("focus", gained);
  window.addEventListener("blur", changed);
  const stopPages = subscribePages(changed);
  return () => {
    window.removeEventListener("focus", gained);
    window.removeEventListener("blur", changed);
    stopPages();
  };
}
