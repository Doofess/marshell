/**
 * The page's part of a quit (#782). The shell hides the window, sends `quit-save` and ends StackADE at the page's
 * `quit-saved`, or after 5 s. By then what was typed must have been answered by the core, as a draft or in the file.
 * Nothing here waits on a timer: a hidden page's timers may be slowed down.
 */
import { emit, listen } from "@tauri-apps/api/event";

/** What an editor does for a quit. */
export type HandOver = {
  /** Ends what is still being typed, so it is something to send. Once per quit, before any editor sends. */
  finish?(): void;
  /** Sends once more what the core refused. True when it did: this quit then asks no more, so a core that goes on refusing can't hold it. */
  retry?(): boolean;
  /** Sends at once what is held back. It runs again each time a request is answered, which may give it more to send. */
  send?(): void;
};

const editors = new Set<HandOver>();
const underWay = new Set<Promise<unknown>>();
const waiting = new Set<() => void>();

/**
 * Keeps a quit waiting until `work` is settled: a request to the core that writes, or what leads to one. A follow-up it
 * asks for must be under way before it settles.
 */
export function underWayUntil<T>(work: Promise<T>): Promise<T> {
  const done = () => {
    underWay.delete(work);
    for (const resume of waiting) resume();
    waiting.clear();
  };
  underWay.add(work);
  work.then(done, done);
  return work;
}

/** Has the editor hand over on a quit; the function returned takes it off again. */
export function onQuit(editor: HandOver): () => void {
  editors.add(editor);
  return () => void editors.delete(editor);
}

/** A file as the drafts know it: case and slashes folded. */
export const fileKey = (path: string): string => path.replace(/\\/g, "/").toLowerCase();

// The newest draft request asked for each file, by any tab or by the window itself: a put or a drop, and the queue that asked.
const newest = new Map<string, { put: boolean; by?: object }>();

/**
 * Notes that a request about the file's draft is asked for: a drop, unless `put`. The function returned says whether it is
 * still the newest one: a refused draft that a newer request has replaced is not tried again, so it can't land on top of that one.
 */
export function draftAsked(path: string, put = false, by?: object): () => boolean {
  const key = fileKey(path);
  const mine = { put, by };
  newest.set(key, mine);
  return () => newest.get(key) === mine;
}

/** From now on: says whether the newest request about the file's draft is a put asked since, and not one of `by`'s. */
export function draftPutByOtherSince(path: string, by: object): () => boolean {
  const key = fileKey(path);
  const before = newest.get(key);
  return () => {
    const last = newest.get(key);
    return last !== before && last?.put === true && last.by !== by;
  };
}

function each(run: (editor: HandOver) => void): void {
  for (const editor of [...editors]) {
    // One editor that fails must not keep the others from handing over.
    try {
      run(editor);
    } catch (e) {
      console.error("An editor could not hand over its unsaved edits for the quit.", e);
    }
  }
}

/** Has every editor hand over, and resolves once nothing is under way. A request never answered is left to the shell's limit. */
export async function handOverForQuit(): Promise<void> {
  each((editor) => editor.finish?.());
  const retried = new Set<HandOver>();
  for (;;) {
    each((editor) => {
      if (!retried.has(editor) && editor.retry?.()) retried.add(editor);
      editor.send?.();
    });
    if (underWay.size === 0) return;
    await new Promise<void>((resume) => waiting.add(resume));
  }
}

/** Answers the shell's `quit-save`. Called once as the page starts, above the app, so an error screen answers too. */
export async function listenForQuit(): Promise<void> {
  try {
    await listen("quit-save", () => void handOverForQuit().then(() => emit("quit-saved")));
  } catch {
    // Outside Tauri (tests, a plain browser) there are no events.
  }
}
