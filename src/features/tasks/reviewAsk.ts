import type { SessionInfo } from "../../generated/SessionInfo";
import { type Invoke, typeText } from "../../lib/api/elevated";
import { copiesOnlyOf } from "../pane/place";
import { recognisedEntry } from "../sessions/recognised";

/**
 * "Ask <agent> to fix them": the prompt is Marshell's own text, typed with no Enter. An administrator tab takes it through
 * `elevated_input`, which carries the person's own keys and so judges nothing, so the harness in front is judged here, as the
 * core judges it for every other tab (`copiesOnlyOf`): a recognised harness's menus are out of Marshell's sight, and a digit in
 * the prompt could answer one, so nothing is typed and the reason is #464's sentence. Any other tab goes to the API, which
 * refuses the same way itself.
 */
export function askAgentText(info: SessionInfo | undefined, tabId: string, text: string, viaApi: () => Promise<void>, ask?: Invoke): Promise<void> {
  if (info?.elevated === true && copiesOnlyOf(info)) {
    const name = recognisedEntry(info.harness)?.cli ?? "this harness";
    return Promise.reject(new Error(`Marshell can't tell when it is safe to type into ${name}, so it types nothing there.`));
  }
  return typeText(tabId, text, info?.elevated === true, viaApi, ask);
}
