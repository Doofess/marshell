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
  /** The folder Marshell couldn't make, or null when the core has none to name. */
  path: string | null;
  busy: boolean;
  error: string | null;
  onChoose: () => void;
  onSkip: () => void;
};

/**
 * The one-time question when Marshell's own folder can't be made or written. Presentational, like `QuitDialog`: Choose folder takes
 * the focus and is the default; Escape or a click outside is Not now. While a choice is saved both buttons are off (`aria-disabled`,
 * still in the tab order) and Escape does nothing. A failure is a sentence that takes focus.
 */
export function DefaultFolderPromptView({ path, busy, error, onChoose, onSkip }: DefaultFolderPromptViewProps) {
  const dialog = useRef<HTMLDivElement>(null);
  const choose = useRef<HTMLButtonElement>(null);
  const failure = useRef<HTMLParagraphElement>(null);
  const title = useId();
  const description = useId();
  const skipUnlessBusy = () => {
    if (!busy) onSkip();
  };
  useCoverPage();
  useDialogFocus(dialog, choose, skipUnlessBusy);
  useEffect(() => {
    if (error !== null) failure.current?.focus();
  }, [error]);
  return (
    <div className="close-dialog">
      <div className="close-dialog__backdrop" onClick={skipUnlessBusy} />
      <div ref={dialog} className="close-dialog__sheet" role="dialog" aria-modal="true" aria-labelledby={title} aria-describedby={description}>
        <h2 id={title} className="close-dialog__title">
          Choose a folder for new terminals
        </h2>
        <p id={description} className="close-dialog__line">
          {path === null ? "Marshell couldn't make its own folder." : `Marshell couldn't make ${path}.`} New terminals start in your home folder until you choose a folder.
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
 * default folder, and Not now only records that the question was asked: either way it doesn't come back.
 */
export function LiveDefaultFolderPrompt({ endpoint, sync, announce }: { endpoint: Endpoint; sync: SettingsSync | undefined; announce?: (text: string) => void }) {
  const [path, setPath] = useState<{ value: string | null } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    getDefaultFolder(endpoint).then(
      (f) => live && f.needs_choice && setPath({ value: f.path }),
      () => {},
    );
    return () => {
      live = false;
    };
  }, [endpoint]);
  if (path === null || !sync) return null;
  // `work` answers whether the question is settled: a cancelled picker leaves it open.
  const run = async (work: () => Promise<boolean>) => {
    setError(null);
    setBusy(true);
    try {
      if (await work()) setPath(null);
    } catch (e) {
      setError(storageErrorText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <DefaultFolderPromptView
      path={path.value}
      busy={busy}
      error={error}
      onChoose={() =>
        void run(async () => {
          const dir = await promptAnswer(pickFolder, (d) => sync.answerDefaultFolderPrompt(d), path.value);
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
