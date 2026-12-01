// PreToolUse guard for Bash, PowerShell and Monitor (read like Bash), wired per agent with its role:
//   node .claude/hooks/git-guard.mjs builder | merger | scout | reviewer
// It refuses each git command outside the role's reach and names the role and the reason.
//
// builder:  every push; any checkout, restore, reset, stash, clean or plumbing that would discard changes in the tree
//           (the tree may hold another agent's or the owner's work): the checkout, restore, switch, checkout-index and
//           read-tree discards as git-calls.mjs's treeDiscard reads them, then `checkout -B`, `switch -C`, `--orphan`,
//           any checkout-index and `read-tree -u` on top; and a checkout or switch that leaves a detached HEAD (a commit,
//           a tag, HEAD~N, --detach), where its next commit lands on no branch. A switch to a branch by name (a remote
//           branch's short name, `-t`, or `-` when it names a branch, too), `checkout -b`, `restore --staged`,
//           a soft or mixed reset, `stash list|show` and `clean -n` pass. `reset --hard` (and --merge, --keep) is on
//           SCOPE.md's ask-first list, so it is refused in every form; a fresh worktree is based with
//           `git merge --ff-only <integration branch>` or `git switch -c <name> <ref>`.
// merger:   a commit, merge or other history change where main is checked out; a checkout or switch to main, or to
//           anything but a local branch by name (a detached HEAD would take its next merge off every branch); a write
//           of main's ref; a push of main, every forced push, and every push but `git push [-u] origin <branch>`;
//           every `git worktree` but `list` (the lead removes builder worktrees after the PR merges); the builder's
//           discards, since it works in the lead's own checkout; and every reset but `reset --keep HEAD~1`, which
//           undoes its own last merge.
// scout:    the builder's discards and detached HEADs, and every push but `git push [-u] origin research-<topic>`.
// reviewer: every git command that changes state (an allowlist of reads).
// Builder, scout and merger: `git branch` with a delete, force or move flag (SCOPE.md asks first before an unmerged
// branch is deleted, and the lead removes branches after the PR merges); listing and creating a branch pass.
// Every role but the reviewer may run `merge --abort`, `cherry-pick --abort` and `revert --abort`, while `reset --merge`
// stays refused: it is the flow's way to back out of a conflict (merger.md's step 3, a builder merging the integration tip).
// Every role: a git alias set with -c or `git config`, and a subcommand git doesn't have (an alias), are refused,
// since the guard can't read what they run.
// gh: the builder, scout and reviewer only read (issue view|list, pr view|list|diff|checks, repo view, label list,
// gh api with GET and no fields); the merger gets no gh at all (the owner's decision, 2026-11-30).
//
// It reads git as git-calls.mjs does, which guard-shell.mjs shares: run directly, by a path, through `bash -c`,
// `pwsh -c`, `cmd /c`, `iex`, `eval`, `Start-Process`, `xargs`/`find -exec` and script files, so the obvious workaround
// after a refusal is refused too. It catches honest mistakes, not an agent set on getting round it: it is not a
// security boundary. Every session, these roles' included, also meets guard-shell.mjs's S10 and S11; both may refuse.
//
// Why it fails closed: an agent wired with this guard must not run git unchecked, so input it can't read, an unknown
// role, a helper module that fails to load (imported inside the try at the end) or a crash of its own is a refusal.
// What it can't catch itself (node missing, a syntax error in this file) the agent file's `onFailure: block` refuses.

// Set from lib.mjs and git-calls.mjs inside the hook's try, so a load failure is a refusal.
let readInput, readGit, treeDiscard, splitShort, SHORT_VALUED, UNKNOWN, APPENDED, PREVIOUS, hasVariable, shortHas, parts, git;

// Monitor runs its command in Bash, and agents wire this guard on it too, so its command is read like Bash's.
const SHELL_TOOLS = new Set(["Bash", "PowerShell", "Monitor"]);
const ROLES = ["builder", "merger", "scout", "reviewer"];

// The reason beside each role's refusals.
const WHY = {
  builder:
    "a builder's branch reaches the remote only through the merger, a discard can wipe work another agent or the owner left in the tree, and writes to GitHub are the lead's.",
  merger:
    "main changes only through a reviewed pull request, a forced push can destroy another agent's commits, and GitHub is the lead's.",
  scout:
    "a scout publishes only its research-* note branches, a discard can wipe work another agent or the owner left in the tree, and writes to GitHub are the lead's.",
  reviewer: "a reviewer reads git and GitHub and changes neither.",
};

// Fail-closed reasons: each refuses because a git command could otherwise run unchecked.
const NO_ROLE =
  "The git guard was wired with no known role (builder, merger, scout or reviewer), so it refuses rather than let git run unchecked: fix the hook's argument.";
const NO_INPUT = "The git guard could not read its input, so it refuses rather than let a git command run unchecked.";
const CRASHED = (e) =>
  `The git guard failed (${String(e && e.message ? e.message : e).replace(/\s+/g, " ")}), so it refuses rather than let a git command run unchecked; report this to the lead.`;

const MAIN = new Set(["main", "master"]);
// Subcommands git ships. Anything else is an alias or an outside program the guard can't read.
const GIT_COMMANDS = new Set(
  (
    "add am annotate apply archive bisect blame branch bundle cat-file check-attr check-ignore check-mailmap " +
    "check-ref-format checkout checkout-index cherry cherry-pick citool clean clone column commit commit-graph " +
    "commit-tree config count-objects credential describe diagnose diff diff-files diff-index diff-tree difftool " +
    "fast-export fast-import fetch fetch-pack filter-branch fmt-merge-msg for-each-ref for-each-repo format-patch fsck " +
    "gc get-tar-commit-id grep gui hash-object help http-push index-pack init init-db instaweb interpret-trailers lfs " +
    "log ls-files ls-remote ls-tree mailinfo mailsplit maintenance merge merge-base merge-file merge-index merge-tree " +
    "mergetool mktag mktree multi-pack-index mv name-rev notes pack-objects pack-refs patch-id prune prune-packed pull " +
    "push range-diff read-tree rebase reflog remote repack replace request-pull rerere reset restore rev-list rev-parse " +
    "revert rm send-email send-pack shortlog show show-branch show-ref sparse-checkout stage stash status stripspace " +
    "submodule subtree switch symbolic-ref tag unpack-file unpack-objects update-index update-ref update-server-info " +
    "var verify-commit verify-pack verify-tag version whatchanged worktree write-tree"
  ).split(" "),
);

// A reviewer's reads. Every other subcommand is refused, but for the read forms of the few in readForm().
const READS = new Set(
  (
    "status log show diff blame annotate grep ls-files ls-tree ls-remote rev-parse rev-list cat-file describe " +
    "shortlog merge-base for-each-ref show-ref show-branch name-rev count-objects check-ignore check-attr " +
    "check-ref-format check-mailmap whatchanged range-diff cherry var help version verify-commit verify-tag " +
    "diff-tree diff-files diff-index"
  ).split(" "),
);

const isMain = (ref) => MAIN.has(String(ref).toLowerCase().replace(/^refs\/heads\//, "").replace(/^heads\//, ""));
const PLAIN_BRANCH = /^[\w.-]+(\/[\w.-]+)*$/;

// ---- asking git --------------------------------------------------------------------------------------------------

/** The branch checked out where git acts: its name, "" on a detached HEAD, or UNKNOWN. */
function branchAt(loc) {
  const r = git(loc, ["symbolic-ref", "-q", "--short", "HEAD"]);
  if (!r) return UNKNOWN;
  if (r.status === 0) return r.stdout.trim();
  return r.status === 1 ? "" : UNKNOWN;
}

/**
 * Whether checking out `name` leaves HEAD on a branch: a local branch, the branch before (`-`, `@{-N}`) when it was
 * one, or with `dwim` a remote branch's short name, which checkout turns into a local branch. UNKNOWN when git can't
 * read the folder's repo.
 */
function onBranch(loc, name, dwim) {
  if (!name || name === APPENDED || hasVariable(name)) return false;
  if (PREVIOUS.test(name)) {
    const r = git(loc, ["rev-parse", "--symbolic-full-name", name === "-" ? "@{-1}" : name]);
    if (!r || r.status !== 0) return UNKNOWN;
    return r.stdout.trim().startsWith("refs/heads/");
  }
  if (name.startsWith("-")) return false;
  const r = git(loc, ["show-ref", "--verify", "--quiet", `refs/heads/${name}`]);
  if (!r || (r.status !== 0 && r.status !== 1)) return UNKNOWN;
  if (r.status === 0) return true;
  if (!dwim) return false;
  // git resolves a commit (a tag, a hash) before it guesses a remote branch, so such a name detaches (round 4).
  const commit = git(loc, ["rev-parse", "--verify", "--quiet", "--end-of-options", `${name}^{commit}`]);
  if (!commit) return UNKNOWN;
  if (commit.status === 0) return false;
  const refs = git(loc, ["for-each-ref", "--format=%(refname)", "refs/remotes/"]);
  if (!refs || refs.status !== 0) return UNKNOWN;
  return refs.stdout.split(/\r?\n/).some((ref) => ref.split("/").slice(3).join("/") === name);
}

/** Whether `name` names a tag; UNKNOWN when the folder can't be read. */
function isTag(loc, name) {
  if (loc === UNKNOWN) return UNKNOWN;
  const r = git(loc, ["show-ref", "--verify", "--quiet", `refs/tags/${name}`]);
  return Boolean(r) && r.status === 0;
}

// ---- the rules ---------------------------------------------------------------------------------------------------

/** Rules for every role: aliases and subcommands git doesn't have hide what runs. */
function aliasProblem(call) {
  if (call.configs.some((c) => /^alias\./i.test(c))) return "a git alias set with -c, which hides the command from the guard";
  if (call.sub === APPENDED) return "a git subcommand a runner adds at run time, which the guard can't read";
  if (call.sub && !GIT_COMMANDS.has(call.sub)) return `git ${call.sub}, which git doesn't have (an alias?), so the guard can't read it`;
  if (call.sub === "config") {
    const p = parts(call.rest, ["-f", "--file", "--blob", "--type", "--default", "--comment", "--value"]);
    const names = p.names[0] === "set" ? p.names.slice(1) : p.names;
    const reads = p.has("--get", "--get-all", "--get-regexp", "--list", "-l", "--unset", "--unset-all") || p.names[0] === "get";
    if (!reads && /^alias\./i.test(names[0] ?? "") && (names.length >= 2 || p.has("--add", "--replace-all"))) {
      return "setting a git alias, which hides the command from the guard";
    }
  }
  return null;
}

/** git calls that publish to a remote. */
function publishes(call) {
  const { sub, rest } = call;
  if (["push", "send-pack", "http-push"].includes(sub)) return true;
  const first = parts(rest, ["-P", "--prefix", "-m", "--message", "-b", "--branch"]).names[0];
  if (sub === "subtree") return first === "push";
  if (sub === "lfs") return first === "push" || first === "pre-push";
  return false;
}

const PUSH_PLAIN_FLAGS = new Set(["-u", "--set-upstream", "-q", "--quiet", "-v", "--verbose", "--progress", "--no-progress", "--porcelain"]);

/**
 * One push form only: `git push [-u] origin <branch>`, a branch and never a tag (a tag push starts the release
 * workflow); `allow(branch)` gives the role's own problem with the branch.
 */
function pushProblem(call, form, allow) {
  if (call.sub !== "push") return `a push (git ${call.sub}); push only with ${form}`;
  const positional = [];
  let other = null;
  for (const a of call.rest) {
    const name = a.split("=")[0];
    if (!a.startsWith("-") || a === "-") positional.push(a);
    else if (name === "--mirror") return "a mirror push, which pushes every ref, tags too";
    else if (["--tags", "--follow-tags"].includes(name)) return `a push of tags (${name}), which starts the release workflow`;
    else if (["--force", "--force-with-lease", "--force-if-includes"].includes(name) || shortHas(a, "f")) return "a forced push";
    else if (["--all", "--branches"].includes(name)) return `a push of every branch (${name})`;
    else if (name === "--delete" || shortHas(a, "d")) return "deleting a remote branch";
    else if (!PUSH_PLAIN_FLAGS.has(a)) other ??= name;
  }
  for (const spec of positional.slice(1)) {
    if (spec.startsWith("+")) return "a forced push";
    if (spec.startsWith(":")) return "deleting a remote branch";
    if (spec.split(":").some((s) => /^refs\/tags\//i.test(s))) return `a push of a tag (${spec}), which starts the release workflow`;
    if (spec.split(":").some(isMain)) return "a push of main";
  }
  if (other) return `a push with ${other}; push only with ${form}`;
  const branch = positional[1];
  if (positional.length !== 2 || positional[0] !== "origin" || !PLAIN_BRANCH.test(branch) || /^(refs\/|HEAD$|@$)/.test(branch)) {
    return `a push of ${positional.join(" ") || "the current branch"}; push only with ${form}`;
  }
  const tag = isTag(call.loc, branch);
  if (tag === UNKNOWN) return `a push from a folder the guard can't read, so it can't tell whether ${branch} is a tag; push from the checkout, with a plain path`;
  if (tag) return `a push of a tag (${branch}), which starts the release workflow`;
  return allow(branch);
}

/**
 * Whether `-B` (checkout) or `-C` (switch) stands in a call, alone or in a short cluster (`-qB`), read as git splits
 * clusters: after `-b` or `-c` the cluster's rest is the new branch's name (`-bBranch`), not the reset flag.
 */
const resetsBranch = (call, letter) => splitShort(call.rest, SHORT_VALUED[call.sub]).some((a) => a.startsWith(`-${letter}`));

// The lead's rulings (#266's end review; PR #274's review): HEAD stays on a branch for every role that writes.
const DETACHED =
  "a checkout or switch that leaves a detached HEAD (a commit, a tag, HEAD~N or --detach), where the next commit or merge lands on no branch; switch to a branch by name, or start one with git switch -c <name>";
const UNRESOLVED =
  "a checkout or switch to a branch named by a variable or a word a runner adds at run time, which the guard can't resolve, so it can't tell HEAD stays on a branch; name the branch literally";

/**
 * Why a checkout or switch would leave HEAD on no branch, or null. Creating a branch keeps HEAD on one, as does
 * `--track` (`checkout -t origin/x` creates x) and a remote branch's short name, for every role but the merger, whose
 * steps never switch branches. Where git can't read the repo, treeDiscard and the history checks refuse instead.
 */
function detachProblem(call, role) {
  if (!movesHead(call)) return null;
  const words = splitShort(call.rest, SHORT_VALUED[call.sub]);
  const r = parts(words, CREATE_FLAGS);
  const tracks = role !== "merger" && (r.has("--track") || r.short("t"));
  const creates = tracks || r.has(...CREATE_FLAGS) || words.some((w) => /^-[bBcC]./.test(w));
  // switch's -d is --detach; after the split a `-c<name>` cluster stays whole (`-cdev`).
  if (r.has("--detach") || (call.sub === "switch" && words.includes("-d"))) return DETACHED;
  // `--ours`/`--theirs` names files, not a branch: treeDiscard reads those.
  if (creates || r.has("--ours", "--theirs") || r.names.length === 0) return null;
  // A name the guard can't read is refused for that, not as a detached HEAD.
  if (r.names[0] === APPENDED || hasVariable(r.names[0])) return UNRESOLVED;
  return onBranch(call.loc, r.names[0], role !== "merger") === false ? DETACHED : null;
}

/**
 * The builder's, scout's and merger's discards: git-calls.mjs's treeDiscard (checkout, restore, switch, checkout-index
 * and read-tree, read as guard-shell.mjs's S10 reads them), then these roles' own refusals below, each with its reason.
 */
function discardProblem(call) {
  const { sub, rest } = call;
  const tree = treeDiscard(call);
  if (tree) return tree;
  // A branch reset or replaced (`checkout -B`, `switch -C`, `--orphan`) moves a branch another agent may work on.
  if (sub === "checkout" && (parts(rest, ["-b", "-B", "--orphan"]).has("--orphan") || resetsBranch(call, "B"))) {
    return "git checkout -B or --orphan, which resets or replaces a branch another agent may work on; start one with git switch -c <name>";
  }
  if (sub === "switch" && (parts(rest, ["-c", "--create"]).has("--force-create", "--orphan") || resetsBranch(call, "C"))) {
    return "a forced git switch (-C or --orphan), which resets or replaces a branch another agent may work on; start one with git switch -c <name>";
  }
  // SCOPE.md puts `git reset --hard` on the ask-first list, so it is refused in every form, a fresh worktree's too.
  if (sub === "reset" && parts(rest).has("--hard", "--merge", "--keep")) {
    return "git reset --hard (or --merge, --keep), which SCOPE.md puts on the ask-first list; base a fresh worktree with git merge --ff-only <integration branch>, or start from a ref with git switch -c <name> <ref>";
  }
  if (sub === "stash") {
    const op = parts(rest).names[0];
    if (op === "list" || op === "show") return null;
    return "git stash, which takes every change out of the tree, other people's too; commit your own work instead";
  }
  if (sub === "clean") {
    const r = parts(rest, ["-e", "--exclude"]);
    if (r.has("--dry-run") || r.short("n")) return null;
    return "git clean, which deletes untracked files, other people's too";
  }
  // Plumbing that writes files into the tree, -f or --reset aside: these roles have porcelain for it.
  if (sub === "checkout-index") return "git checkout-index, which writes files into the tree";
  if (sub === "read-tree" && parts(rest).short("u")) return "git read-tree -u, which writes files into the tree";
  if (sub === "worktree") {
    const op = parts(rest, ["-b", "-B", "--reason", "--expire"]).names[0];
    if (op === "remove") return "git worktree remove, which deletes a worktree and any work left in it, another agent's too";
    if (op === "prune") return "git worktree prune, which drops the records of other worktrees";
  }
  if (sub === "update-ref") return "git update-ref, which moves a branch's ref under whoever works on it";
  return null;
}

// git branch's flags that delete, force or move a branch (-C copies over one by force).
const BRANCH_DROP = ["-d", "-D", "--delete", "-f", "--force", "-m", "-M", "--move", "-C"];

/**
 * The builder's, scout's and merger's git branch: listing and creating pass; deleting, forcing or moving a branch is
 * refused, since SCOPE.md asks first before an unmerged branch is deleted and the lead removes branches after the PR merges.
 */
function branchProblem(call) {
  if (call.sub !== "branch") return null;
  const r = parts(call.rest, BRANCH_VALUE);
  const flag = r.flags.find((f) => BRANCH_DROP.includes(f.split("=")[0])) ?? r.flags.find((f) => ["d", "D", "f", "m", "M", "C"].some((c) => shortHas(f, c)));
  if (!flag) return null;
  return `git branch ${flag}, which deletes, forces or moves a branch another agent may work on; the lead removes branches after the PR merges`;
}

function builderProblem(call) {
  if (publishes(call)) return `a push (git ${call.sub}); commit on your branch and report: the merger carries it`;
  return discardProblem(call) ?? detachProblem(call, "builder") ?? branchProblem(call);
}

const SCOUT_PUSH = "`git push [-u] origin research-<topic>`";
function scoutProblem(call) {
  if (publishes(call)) {
    return pushProblem(call, SCOUT_PUSH, (b) => (b.startsWith("research-") ? null : `a push of ${b}; a scout pushes only research-* branches`));
  }
  return discardProblem(call) ?? detachProblem(call, "scout") ?? branchProblem(call);
}

/** The reviewer: an allowlist of reads. */
function reviewerProblem(call) {
  const { sub, rest } = call;
  if (!sub || READS.has(sub) || readForm(sub, rest)) return null;
  return `a git command that changes state (git ${sub}); a reviewer only reads`;
}

// git branch's flags: those whose value is the next word, those that write every name given (rename, copy, delete),
// those that write a branch, and those that only list.
const BRANCH_VALUE = ["--contains", "--no-contains", "--merged", "--no-merged", "--points-at", "--format", "--sort", "-u", "--set-upstream-to"];
const BRANCH_RENAME = ["-m", "-M", "--move", "-c", "-C", "--copy", "-d", "-D", "--delete"];
const BRANCH_WRITE = [...BRANCH_RENAME, "-f", "--force", "-u", "--set-upstream-to", "--unset-upstream", "--edit-description"];
const BRANCH_LIST = ["-l", "--list", "--show-current", "--contains", "--no-contains", "--merged", "--no-merged", "--points-at"];
const RENAME_LETTERS = ["m", "M", "c", "C", "d", "D"]; // the same flags inside a short cluster (`-vd`)

function readForm(sub, rest) {
  if (sub === "branch") {
    const r = parts(rest, BRANCH_VALUE);
    const writes = r.has(...BRANCH_WRITE) || [...RENAME_LETTERS, "f"].some((c) => r.short(c));
    return !writes && (r.has(...BRANCH_LIST) || r.names.length === 0);
  }
  if (sub === "tag") {
    const r = parts(rest, ["--contains", "--no-contains", "--merged", "--no-merged", "--points-at", "--sort", "--format", "-m", "--message", "-F", "--file", "-u", "--local-user"]);
    const writes = r.has("-d", "--delete", "-a", "--annotate", "-s", "--sign", "-u", "--local-user", "-f", "--force", "-m", "--message", "-F", "--file", "-e", "--edit") || ["d", "a", "s", "f", "m", "F", "e"].some((c) => r.short(c));
    return !writes && (r.names.length === 0 || r.has("-l", "--list", "--contains", "--points-at", "-v", "--verify"));
  }
  const first = parts(rest).names[0];
  if (sub === "stash") return first === "list" || first === "show";
  if (sub === "worktree") return first === "list";
  if (sub === "remote") return first === undefined || first === "show" || first === "get-url";
  if (sub === "reflog") return first === undefined || first === "show";
  if (sub === "config") {
    const r = parts(rest, ["-f", "--file", "--blob", "--type", "--default"]);
    const writes = r.has("--unset", "--unset-all", "--add", "--replace-all", "--rename-section", "--remove-section", "-e", "--edit");
    return !writes && (r.has("--get", "--get-all", "--get-regexp", "--list", "-l") || first === "get" || first === "list" || r.names.length === 1);
  }
  if (sub === "notes") return first === undefined || first === "list" || first === "show";
  return false;
}

// The merger.
const MERGER_PUSH = "`git push [-u] origin <branch>`";
const HISTORY = new Set(["commit", "merge", "pull", "rebase", "cherry-pick", "revert", "am", "reset"]);
// checkout's and switch's flags that create a branch, their value its name.
const CREATE_FLAGS = ["-b", "-B", "--orphan", "-c", "-C", "--create", "--force-create"];
const UNKNOWN_BRANCH =
  "changing history where the guard can't tell the branch (a folder from a variable, `cd -`, --git-dir, GIT_DIR, a folder git can't read, or a branch move in the same command); run it on its own in the integration branch's checkout, with a plain path";

/** Whether a checkout or switch moves HEAD (a checkout of paths only restores files). */
function movesHead(call) {
  if (call.sub === "switch") return true;
  if (call.sub !== "checkout") return false;
  return parts(call.rest, ["-b", "-B", "--orphan"]).paths.length === 0;
}

function mergerCallProblem(call) {
  const { sub, rest } = call;
  if (publishes(call)) return pushProblem(call, MERGER_PUSH, (b) => (isMain(b) ? "a push of main" : null));
  if (movesHead(call)) {
    // Read as git splits short clusters, so `-qc main` creates main too.
    const words = splitShort(rest, SHORT_VALUED[sub]);
    const r = parts(words, CREATE_FLAGS);
    const named = [...r.names, ...r.flags.filter((f) => f.includes("=")).map((f) => f.split("=")[1])];
    // `-b main` and `-c main` create main; their value is the word after the flag, or the rest of its cluster.
    for (let i = 0; i < words.length; i++) {
      if (CREATE_FLAGS.includes(words[i])) named.push(words[i + 1] ?? "");
      else if (/^-[bBcC]./.test(words[i])) named.push(words[i].slice(2));
    }
    if (named.some((n) => PREVIOUS.test(n))) return "switching to the previous branch (`-`, `@{-N}`), which the guard can't resolve; name the branch";
    if (named.some(hasVariable)) return "switching to a branch named by a variable, which the guard can't resolve; name the branch";
    if (named.some(isMain)) return "moving to main; the merger stays on the integration branch";
    const detached = detachProblem(call, "merger");
    if (detached) return detached;
  }
  if (sub === "branch") {
    const r = parts(rest, BRANCH_VALUE);
    const renames = r.has(...BRANCH_RENAME) || RENAME_LETTERS.some((c) => r.short(c));
    const written = renames ? r.names : r.has(...BRANCH_LIST) ? [] : r.names.slice(0, 1);
    if (written.some(isMain)) return "moving main's ref (git branch)";
  }
  // The merger's one reset undoes its own unpushed merge; any other moves the integration branch or drops work.
  if (sub === "reset") {
    const r = parts(rest);
    if (r.has("--hard", "--merge")) {
      return "git reset --hard or --merge, which discards uncommitted work; the merger undoes its own unpushed merge with git reset --keep HEAD~1";
    }
    if (!(r.has("--keep") && r.names.length === 1 && /^HEAD(~1?|\^)$/.test(r.names[0]))) {
      return "a git reset other than git reset --keep HEAD~1, which undoes the merger's own last merge; unstage with git restore --staged <path>";
    }
    return null;
  }
  if (sub === "update-ref") return "git update-ref, which moves a ref outside a merge; the merger moves the integration branch only by merging";
  // Why: the lead removes builder worktrees after the PR merges, and a review fix resumes the builder in its own.
  if (sub === "worktree" && parts(rest, ["-b", "-B", "--reason", "--expire"]).names[0] !== "list") {
    return "git worktree, which the merger only lists: the lead removes builder worktrees after the PR merges, and a review fix resumes the builder in its own";
  }
  if (sub === "rebase") {
    const r = parts(rest, ["--onto", "-s", "--strategy", "-X", "--strategy-option", "-x", "--exec"]);
    const branch = r.has("--root") ? r.names[0] : r.names[1];
    if (branch && isMain(branch)) return "moving to main (git rebase checks it out first); the merger stays on the integration branch";
  }
  if (sub === "fetch" || sub === "pull") {
    for (const a of rest) if (!a.startsWith("-") && a.includes(":") && isMain(a.split(":").pop())) return `fetching into main (${a})`;
  }
  if (sub === "symbolic-ref") {
    const names = parts(rest, ["-m"]).names;
    if (names.length >= 2 && isMain(names[1])) return "moving to main (git symbolic-ref); the merger stays on the integration branch";
  }
  // The merger works in the lead's own checkout, so the builder's discards are refused there too.
  return discardProblem(call) ?? branchProblem(call);
}

function mergerProblem(calls) {
  for (const call of calls) {
    const problem = mergerCallProblem(call);
    if (problem) return problem;
  }
  const history = calls.filter((c) => HISTORY.has(c.sub));
  if (!history.length) return null;
  // The branch is read before the command runs, so after a branch move in it the guard can't tell where a commit lands.
  if (calls.some(movesHead)) return UNKNOWN_BRANCH;
  for (const call of history) {
    const branch = branchAt(call.loc);
    if (branch === UNKNOWN) return UNKNOWN_BRANCH;
    if (isMain(branch)) return `git ${call.sub} on main, the branch checked out where git acts; work in the integration branch's checkout`;
  }
  return null;
}

// gh is read-only for the builder, scout and reviewer (the owner's decision, 2026-11-30): these reads only, since a
// list of reads stays right when gh adds a new write. The merger gets no gh at all.
const GH_READS = new Set(["issue view", "issue list", "pr view", "pr list", "pr diff", "pr checks", "repo view", "label list"]);
const GH_VALUE = new Set(["-R", "--repo", "--hostname"]);

/** Why a gh call is refused, or null for a read. */
function ghProblem(role, args) {
  const shown = ["gh", ...args.filter((a) => a !== APPENDED)].join(" ");
  if (role === "merger") return `a gh command (${shown}); the merger uses no gh`;
  const words = [];
  for (let i = 0; i < args.length && words.length < 2; i++) {
    if (GH_VALUE.has(args[i])) i++;
    else if (!args[i].startsWith("-")) words.push(args[i]);
  }
  const [group, verb] = words;
  if (group === "api") return ghApiProblem(args.slice(args.indexOf("api") + 1), shown);
  if (group && verb && verb !== APPENDED && GH_READS.has(`${group} ${verb}`)) return null;
  const what = group && group !== APPENDED ? `gh ${group}${verb && verb !== APPENDED ? ` ${verb}` : ""}` : "gh with no command the guard can read";
  return `${what}, which is no gh read; gh is read-only here (issue view|list, pr view|list|diff|checks, repo view, label list, api with GET)`;
}

/** `gh api` reads only with GET: no other -X/--method, and no field or --input, which make gh send POST. */
function ghApiProblem(args, shown) {
  let method = null;
  let field = null;
  for (let i = 0; i < args.length; i++) {
    const a = args[i];
    if (a === "-X" || a === "--method") method = args[++i] ?? "";
    else if (a.startsWith("--method=")) method = a.slice("--method=".length);
    else if (/^-X./.test(a)) method = a.slice(2);
    else if (a.split("=")[0] === "--input") return `gh api with --input (${shown}), which sends a request body; gh api reads with GET only`;
    else if (/^(-[fF]|--field|--raw-field)(=|$)/.test(a) || /^-[fF]./.test(a)) field ??= a.split("=")[0].slice(0, a.startsWith("--") ? undefined : 2);
  }
  if (method !== null && method.toUpperCase() !== "GET") return `gh api with -X ${method} (${shown}), a GitHub write; gh api reads with GET only`;
  // With fields gh sends POST, unless GET is explicit: then the fields go as query parameters.
  if (field && method === null) return `gh api with ${field} and no -X GET (${shown}), which makes gh send POST; add -X GET to read`;
  const endpoint = args.find((a, i) => !a.startsWith("-") && !["-X", "--method", "-H", "--header", "-q", "--jq", "-t", "--template", "-p", "--preview", "--hostname", "--cache"].includes(args[i - 1]));
  if (!endpoint || endpoint === APPENDED) return `gh api with no endpoint the guard can read (${shown})`;
  if (/^(https?:\/\/[^/]+\/(api\/)?)?graphql\/?$/i.test(endpoint)) return `gh api graphql (${shown}), which gh sends as POST; read with gh api and GET`;
  return null;
}

const PER_CALL = { builder: builderProblem, scout: scoutProblem, reviewer: reviewerProblem };

function evaluate(role, command, cwd, lang) {
  const { calls, ghCalls, problems } = readGit(command, cwd, lang);
  if (problems.length) return problems[0];
  for (const args of ghCalls) {
    const problem = ghProblem(role, args);
    if (problem) return problem;
  }
  for (const call of calls) {
    const problem = aliasProblem(call);
    if (problem) return problem;
  }
  if (role === "merger") return mergerProblem(calls);
  for (const call of calls) {
    const problem = PER_CALL[role](call);
    if (problem) return problem;
  }
  return null;
}

// ---- the hook ----------------------------------------------------------------------------------------------------

function emitDeny(reason) {
  const out = { hookSpecificOutput: { hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: reason } };
  process.stdout.write(JSON.stringify(out));
}

function main() {
  const role = process.argv[2];
  if (!ROLES.includes(role)) return emitDeny(NO_ROLE);
  const input = readInput();
  // No tool name means the guard can't tell a shell call from another tool's, so it refuses.
  if (!input || typeof input.tool_name !== "string") return emitDeny(NO_INPUT);
  if (!SHELL_TOOLS.has(input.tool_name)) return;
  const command = input.tool_input?.command;
  if (typeof command !== "string") return emitDeny(NO_INPUT);
  if (!command.trim()) return;
  const cwd = typeof input.cwd === "string" && input.cwd ? input.cwd : process.cwd();
  const problem = evaluate(role, command, cwd, input.tool_name === "Monitor" ? "Bash" : input.tool_name);
  if (problem) {
    emitDeny(`Refused by the git guard (${role}): ${problem}. Why: ${WHY[role]} If you need the command itself, report it; don't route around the guard.`);
  }
}

try {
  ({ readInput } = await import("./lib.mjs"));
  ({ readGit, treeDiscard, splitShort, SHORT_VALUED, UNKNOWN, APPENDED, PREVIOUS, hasVariable, shortHas, parts, git } = await import("./git-calls.mjs"));
  main();
} catch (e) {
  // fail closed: a crash must not let a git command through unchecked
  emitDeny(CRASHED(e));
}
