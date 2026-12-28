import type { SessionInfo } from "../../generated/SessionInfo";
import { type Invoke, typeText } from "../../lib/api/elevated";
import { refusalOf } from "../changes/changesApi";
import { failureOf } from "../changes/githubApi";
import { askNotice } from "../changes/send";
import { copiesOnlyOf } from "../pane/place";
import { recognisedEntry } from "../sessions/recognised";

/**
 * "Ask <agent> to fix them": the prompt is StackADE's own text, typed with no Enter. An administrator tab takes it through
 * `elevated_input`, any other through the API, and the core refuses both while a question waits in the terminal, since a digit
 * in the prompt could answer it (#717). In an administrator tab the harness in front is judged here too, by the tab's row
 * (`copiesOnlyOf`): a recognised harness's menus are out of StackADE's sight, so nothing is typed and the reason is #464's
 * sentence.
 */
export function askAgentText(info: SessionInfo | undefined, tabId: string, text: string, viaApi: () => Promise<void>, ask?: Invoke): Promise<void> {
  if (info?.elevated === true && copiesOnlyOf(info)) {
    const name = recognisedEntry(info.harness)?.cli ?? "this harness";
    return Promise.reject(new Error(`StackADE can't tell when it is safe to type into ${name}, so it types nothing there.`));
  }
  return typeText(tabId, text, info?.elevated === true, viaApi, ask);
}

/** What to say when `askAgentText` typed nothing: a refusal in Review's words, with the agent's `name`, else what went wrong. */
export const askAgentNotice = (e: unknown, name: string): string =>
  refusalOf(e) === null ? `Couldn't type that into the agent's terminal: ${failureOf(e).reason}` : askNotice(e, name);
