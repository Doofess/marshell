import { useEffect, useId, useRef, useState } from "react";
import type { Endpoint } from "../../generated/Endpoint";
import { getDefaultFolder } from "../../lib/api/defaultFolder";
import { pickFolder } from "../../lib/folderPicker";
import { useDialogFocus } from "../../lib/useDialogFocus";
import type { SettingsSync } from "../appearance/settingsSync";
import { useCoverPage } from "../browser/pageCover";
import { storageErrorText } from "../history/storageActions";
import { lastSegment } from "../launcher/startFolder";
import "../window/CloseDialog.css";

export type DefaultFolderPromptViewProps = {
  /** Marshell's own folder, or null when the core has none to name. */
  path: string | null;
  /** The folder is there but can't be written to, rather than missing. */
  unwritable: boolean;
  busy: boolean;
  error: string | null;
  onChoose: () => void;
  /** Not now: records that the question was asked. */
  onSkip: () => void;
  /** Escape or a click outside: closes it for this run, and records nothing. */
  onDismiss: () => void;
};

/** Whether the question for a default folder is not known yet (the core hasn't answered), on screen, or settled: answered, put off, or never asked. */
export type FolderPromptState = "unknown" | "showing" | "done";

/** What the core said when asked: the folder to name and whether it can't be written to, null when no choice is needed or the ask failed, undefined while it is out. */
export type FolderQuestion = { path: string | null; unwritable: boolean } | null | undefined;

/** The question's state: it shows while the core asks for a choice and the person hasn't dismissed it for this run. */
export function promptState(found: FolderQuestion, dismissed: boolean): FolderPromptState {
  if (found === undefined) return "unknown";
  return found !== null && !dismissed ? "showing" : "done";
}

/** A save that clears the chosen folder goes back to Marshell's own, which may not work: the core is asked again. */
export const refetchesChoice = (before: string | null, after: string | null): boolean => before !== null && after === null;

/**
 * The one-time question when Marshell's own folder can't be made or written to. Presentational, like `QuitDialog`: Choose folder takes
 * the focus and is the default; Not now records that it was asked. Escape or a click outside only closes it for this run. While a
 * choice is saved both buttons are off (`aria-disabled`, still in the tab order) and Escape does nothing. A failure is a sentence that
 * takes focus.
 */
export function DefaultFolderPromptView({ path, unwritable, busy, error, onChoose, onSkip, onDismiss }: DefaultFolderPromptViewProps) {
  const dialog = useRef<HTMLDivElement>(null);
  const choose = useRef<HTMLButtonElement>(null);
  const failure = useRef<HTMLParagraphElement>(null);
  const title = useId();
  const description = useId();
  const skipUnlessBusy = () => {
    if (!busy) onSkip();
  };
  const dismissUnlessBusy = () => {
    if (!busy) onDismiss();
  };
  useCoverPage();
  useDialogFocus(dialog, choose, dismissUnlessBusy);
  useEffect(() => {
    if (error !== null) failure.current?.focus();
  }, [error]);
  return (
    <div className="close-dialog">
      <div className="close-dialog__backdrop" onClick={dismissUnlessBusy} />
      <div ref={dialog} className="close-dialog__sheet" role="dialog" aria-modal="true" aria-labelledby={title} aria-describedby={description}>
        <h2 id={title} className="close-dialog__title">
          Choose a folder for new terminals
        </h2>
        <p id={description} className="close-dialog__line">
          {unwritable && path !== null ? `Marshell can't write to ${path}.` : path === null ? "Marshell couldn't make its own folder." : `Marshell couldn't make ${path}.`} New terminals start in your home folder until you choose a folder.
        </p>
        {error !== null && (
          <p ref={failure} className="close-dialog__error" tabIndex={-1} data-focus="">
            {error}
          </p>
        )}
        <footer className="close-dialog__foot">
          <button ref={choose} type="button" className="close-dialog__btn" data-default aria-disabled={busy || undefined} onClick={() => !busy && onChoose()}>
            Choose folder…
          </button>
          <button type="button" className="close-dialog__btn" aria-disabled={busy || undefined} onClick={skipUnlessBusy}>
            Not now
          </button>
        </footer>
      </div>
    </div>
  );
}

/** Opens the picker at `start` and saves the pick. The picked folder, or null when the person cancelled (nothing saved). */
export async function promptAnswer(pick: (start: string | null) => Promise<string | null>, save: (dir: string) => Promise<void>, start: string | null): Promise<string | null> {
  const dir = await pick(start);
  if (dir === null) return null;
  await save(dir);
  return dir;
}

/**
 * Asks once, when the core says Marshell's own folder couldn't be made (`needs_choice`) and Settings names none. A pick is saved as the
 * default folder, and Not now only records that the question was asked: either way it doesn't come back. Escape or a click outside
 * closes it for this run only: the next start asks again.
 */
export function LiveDefaultFolderPrompt({
  endpoint,
  sync,
  announce,
  onState,
}: {
  endpoint: Endpoint;
  sync: SettingsSync | undefined;
  announce?: (text: string) => void;
  /** Told whenever the question's state changes, so the window can hold what would take the focus from it (the launcher). */
  onState?: (state: FolderPromptState) => void;
}) {
  const [found, setFound] = useState<FolderQuestion>(undefined);
  const [dismissed, setDismissed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Asks the core, at start and again after a save that clears the chosen folder: a failure then shows now, not at the next start.
  useEffect(() => {
    let live = true;
    const ask = () =>
      getDefaultFolder(endpoint).then(
        (f) => {
          if (!live) return;
          setFound(f.needs_choice ? { path: f.path, unwritable: f.unwritable } : null);
          setDismissed(false);
        },
        () => live && setFound((was) => (was === undefined ? null : was)),
      );
    void ask();
    let chosen = sync?.defaultFolder ?? null;
    const stop = sync?.subscribe(() => {
      const now = sync.defaultFolder;
      if (refetchesChoice(chosen, now)) void ask();
      chosen = now;
    });
    return () => {
      live = false;
      stop?.();
    };
  }, [endpoint, sync]);
  const state = promptState(found, dismissed);
  useEffect(() => onState?.(state), [state, onState]);
  if (state !== "showing" || !found || !sync) return null;
  // `work` answers whether the question is settled: a cancelled picker leaves it open.
  const run = async (work: () => Promise<boolean>) => {
    setError(null);
    setBusy(true);
    try {
      if (await work()) setFound(null);
    } catch (e) {
      setError(storageErrorText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <DefaultFolderPromptView
      path={found.path}
      unwritable={found.unwritable}
      busy={busy}
      error={error}
      onDismiss={() => setDismissed(true)}
      onChoose={() =>
        void run(async () => {
          const dir = await promptAnswer(pickFolder, (d) => sync.answerDefaultFolderPrompt(d), found.path);
          if (dir === null) return false;
          announce?.(`Default folder set to ${lastSegment(dir)}.`);
          return true;
        })
      }
      onSkip={() =>
        void run(async () => {
          await sync.answerDefaultFolderPrompt(null);
          return true;
        })
      }
    />
  );
}
