import type { SearchReply } from "../../generated/SearchReply";
import type { TreeAsk } from "../../generated/TreeAsk";
import type { TreeReply } from "../../generated/TreeReply";
import { ApiError, api, getEndpoint } from "../../lib/api/client";
import { NO_FOLDER_LINE, type NoFolder } from "./noFolder";

const session = (tab: string) => `/v1/sessions/${encodeURIComponent(tab)}`;

/** A 404 means the session has no folder to show: a value, not an error. Its body is the core's sentence, kept as it came. */
async function orNoFolder<T>(run: () => Promise<T>): Promise<T | NoFolder> {
  try {
    return await run();
  } catch (e) {
    if (e instanceof ApiError && e.status === 404) return { kind: "no-folder", sentence: e.message.trim() === "" ? NO_FOLDER_LINE : e.message.trim() };
    throw e;
  }
}

/** The asked folders of the session's project, one level each. `signal` cuts a request that has hung. */
export async function listTree(tab: string, asks: TreeAsk[], signal?: AbortSignal): Promise<TreeReply | NoFolder> {
  const ep = await getEndpoint();
  return orNoFolder(() => api<TreeReply>(ep, "POST", `${session(tab)}/tree`, { dirs: asks }, signal));
}

/** A plain-text search of the session's project. `q` is the text to find (the text after "?" in the box). `signal` cancels it. */
export async function searchFiles(tab: string, q: string, signal: AbortSignal): Promise<SearchReply | NoFolder> {
  const ep = await getEndpoint();
  return orNoFolder(() => api<SearchReply>(ep, "POST", `${session(tab)}/search`, { q }, signal));
}
