import type { ResumeForm } from "../../generated/ResumeForm";
import type { OpenedConsole } from "../../lib/api/history";
import type { ResumeCommandResult } from "../../lib/api/sessions";

/** What the toast says after copying, by which form of the command was copied (slice 6h1 decision 12). */
export function toastFor(form: ResumeForm): string {
  switch (form) {
    case "by_id":
      return "Copied the resume command.";
    case "continue_last":
      return "Copied. It continues the last conversation in this folder.";
    case "fresh":
      return "Copied. It starts a new conversation: this one was never saved.";
  }
}

export const ENDED_FIRST = "End the terminal first.";

const failure = (what: string, e: unknown) => `Couldn't ${what}: ${e instanceof Error ? e.message : String(e)}`;

/** Says an action is done. With the core's note (it started something else than the conversation ran as), both go to `show` in one text, so neither replaces the other. */
function done(text: string, note: string | undefined, announce: (text: string) => void, show: (text: string) => void): void {
  if (note === undefined) announce(text);
  else show(`${text} ${note}`);
}

/** "Copy resume command", for a session row or an archived conversation: copies the core's line and says which form it was; a refusal is announced in the core's words. */
export async function copyResumeCommand(
  get: () => Promise<ResumeCommandResult>,
  write: (text: string) => Promise<void>,
  announce: (text: string) => void,
  /** Shows text on screen as well as saying it. The window's `announce` is heard only, and a note must be seen. */
  show: (text: string) => void = announce,
): Promise<void> {
  try {
    const r = await get();
    if (!r.ok) return announce(r.reason);
    await write(r.command);
    done(toastFor(r.form), r.note, announce, show);
  } catch (e) {
    announce(failure("copy the resume command", e));
  }
}

/** "Open in system terminal": the core opens it, and the toast says so or gives the core's reason. A note goes to `show`, as in `copyResumeCommand`. */
export async function openInSystemTerminal(call: () => Promise<OpenedConsole>, announce: (text: string) => void, show: (text: string) => void = announce): Promise<void> {
  try {
    const r = await call();
    if (!r.ok) return announce(r.reason);
    done("Opened in a system terminal.", r.note, announce, show);
  } catch (e) {
    announce(failure("open a system terminal", e));
  }
}
