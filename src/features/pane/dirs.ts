/** How the window compares two spellings of a directory. For comparing only: nothing here is a path to open. */

/** A Windows path starts with a drive letter or a UNC share; only those compare without regard to case. */
const isWindowsPath = (p: string) => /^[A-Za-z]:/.test(p) || p.startsWith("\\\\");

/**
 * The text two paths are compared by, like the core's `projects::same_path`: separators are all "/", a trailing separator is
 * dropped (a root such as `C:/` or `/` keeps one), and a Windows path ignores ASCII case. The core also resolves short names
 * on disk, which the page cannot do.
 */
function key(path: string): string {
  const slashed = path.replace(/\\/g, "/");
  let trimmed = slashed.replace(/\/+$/, "");
  if (trimmed === "" || /^[A-Za-z]:$/.test(trimmed)) trimmed = slashed.slice(0, trimmed.length + 1);
  return isWindowsPath(path) ? trimmed.replace(/[A-Z]/g, (c) => c.toLowerCase()) : trimmed;
}

export function samePath(a: string, b: string): boolean {
  return key(a) === key(b);
}

/** A Git Bash (`/c/dev`) or WSL (`/mnt/c/dev`) shell's path as the Windows path it names, or null for another POSIX path. */
function windowsFormOf(path: string): string | null {
  const m = /^\/(?:mnt\/)?([A-Za-z])(?:\/(.*))?$/.exec(path);
  return m === null ? null : `${m[1]!.toUpperCase()}:/${m[2] ?? ""}`;
}

/** Whether a shell's report names `dir`: the same text, or a Git Bash or WSL shell's spelling of a Windows one. */
export function namesDir(reported: string, dir: string): boolean {
  const windows = windowsFormOf(reported);
  return samePath(reported, dir) || (windows !== null && isWindowsPath(dir) && samePath(windows, dir));
}
