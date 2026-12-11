import type { GithubReply } from "../../generated/GithubReply";

/**
 * Whether the person is signed in to GitHub, as far as the pull request bar's reply says: GitHub answered for the account
 * (`ready`, or `default_branch`). With no reply, the setting off, no `gh` or a sign-in still to do, it is false. A reply that
 * only says GitHub could not be reached, or the repository was not found, says nothing either way, so it counts as not signed in.
 */
export function signedInTo(reply: GithubReply | null): boolean {
  return reply?.kind === "ready" || reply?.kind === "default_branch";
}

/**
 * The separator a repo path is written with where it is shown (never where it is copied or sent: that is git's `/`). Signed in
 * to GitHub, git's own slash. Otherwise the OS's: a backslash for a checkout on a Windows drive, and a slash for a WSL or ssh
 * checkout (a Linux path, or a UNC path into WSL) and for one whose folder isn't known.
 */
export function separatorFor(o: { signedIn: boolean; folder: string | null }): "/" | "\\" {
  if (o.signedIn || o.folder === null) return "/";
  return /^[A-Za-z]:[\\/]/.test(o.folder) ? "\\" : "/";
}

/** A git path (with `/`) written with `sep`. */
export const displayPath = (path: string, sep: string): string => (sep === "/" ? path : path.split("/").join(sep));

/** A file's name, and its folder written with `sep` (empty at the repo's root). */
export function nameAndFolder(path: string, sep: string): { name: string; folder: string } {
  const at = path.lastIndexOf("/");
  return { name: path.slice(at + 1), folder: displayPath(at < 0 ? "" : path.slice(0, at), sep) };
}
