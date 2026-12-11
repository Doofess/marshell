import type { GithubReply } from "../../generated/GithubReply";
import { readGithub } from "../changes/githubApi";

/**
 * What GitHub says about a tab's checkout, for the review sheet's slash rule (`signedInTo`, `separatorFor`). Never makes GitHub
 * answer afresh: the core answers from what it kept, and asks only when it kept nothing. A failure is null, which the rule
 * counts as not signed in.
 */
export async function readReply(tab: string, read: (tab: string, fresh: boolean) => Promise<GithubReply> = readGithub): Promise<GithubReply | null> {
  try {
    return await read(tab, false);
  } catch {
    return null;
  }
}
