import type { GithubReply } from "../../generated/GithubReply";

/**
 * Whether the person is signed in to GitHub through `gh`, as the pull request bar's reply says. Every kind but four comes from a
 * signed-in `gh` (`ready`, `default_branch`, and `unreachable`, `not_found` and `rate_limited`, which only say what GitHub then
 * answered), so the slash never flips while GitHub is down. `no_gh` and `signed_out` mean not signed in; `off` and `none`, and no
 * reply, say nothing, so they count as not.
 */
export function signedInTo(reply: GithubReply | null): boolean {
  switch (reply?.kind) {
    case "ready":
    case "default_branch":
    case "unreachable":
    case "not_found":
    case "rate_limited":
      return true;
    default:
      return false;
  }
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
