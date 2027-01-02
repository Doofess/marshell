/**
 * The texts taken back out of their files with Undo save, while auto save waits for the next edit (#847). The webview's storage
 * keeps them, so a tab drawn again (another session, StackADE's next start) waits too: a hash of each text, never the text.
 */
import { fileKey } from "./quitSave";

const KEY = "stackade.undoneSaves";

/** FNV-1a and the length: enough to tell the undone text from another one. */
function hashOf(text: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) hash = Math.imul(hash ^ text.charCodeAt(i), 0x01000193);
  return `${(hash >>> 0).toString(16)}:${text.length}`;
}

/** By file. Storage that is missing or can't be read holds nothing. */
function read(): Record<string, string> {
  try {
    return JSON.parse(localStorage.getItem(KEY) ?? "{}") as Record<string, string>;
  } catch {
    return {};
  }
}

/** Notes the file's undone text, or with null that auto save waits no more. */
export function holdUndone(path: string, text: string | null): void {
  const all = read();
  const key = fileKey(path);
  if (text !== null) all[key] = hashOf(text);
  else delete all[key];
  try {
    localStorage.setItem(KEY, JSON.stringify(all));
  } catch {
    // Full or missing: the tab that is open still waits, by its own state.
  }
}

export const isUndone = (path: string, text: string): boolean => read()[fileKey(path)] === hashOf(text);
