// Copies the owner's data from the old app's home to StackADE's, once, and writes StackADE's names in the copy (#730).
// Run by hand on the day of the switch, after the old app was uninstalled and before StackADE first starts, then taken
// out of the repo: nothing else imports it.
//
//   node scripts/move-home/move-home.mjs          says what it would do, and changes nothing
//   node scripts/move-home/move-home.mjs --run    does it
//   ... --dev                                     the dev builds' homes, ~/.marshell-dev to ~/.stackade-dev
//   ... --from <folder> --to <folder>             other homes
//   ... --user-home <folder>                      another user folder, for a try on made-up homes
//
// It never writes to the old home. It copies into a folder beside the new home, checks that copy file by file against
// the old home, and only then gives it the new home's name, so a run that stops halfway leaves no half home.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { backupLeftBehind, indexAgainstRecords, stillOld, stoppedRuns, tasksLeftBehind } from "./findings.mjs";
import { jsonStrings, rewriteStrings } from "./json-strings.mjs";

const HOMES = { from: ".marshell", to: ".stackade" };
const DEV_HOMES = { from: ".marshell-dev", to: ".stackade-dev" };

/** What stays behind in the old home, and why. All else is copied, also what this script has never heard of. */
const LEFT_OUT = [
  [/^bin\//, "the old programs; StackADE puts its own there at each start"],
  [/^shell\//, "the old shell scripts; StackADE writes its own at each start"],
  [/^run\//, "the port and token of a running app; made at each start"],
  [/^logs\//, "the old app's logs; nothing reads them back"],
  [/^gh\//, "the folder GitHub's CLI is run in, which holds nothing; made when it is needed"],
  [/^git-sandbox\//, "the Changes panel's copies of git's index; made when they are needed"],
  [/^worktrees\//, "git's own records and tasks.json name each worktree where it is, so a copy would be a second one on the same branch"],
  [/^snapshots\//, "harness files as they were before the uninstall: an undo from them would put the old hooks back"],
  [/^managed\.json(\.bak)?$/, "what the old app wrote in harness files, which the uninstall took out"],
  [/^agents\/[^/]+\/statusline-chain\.json(\.bak)?$/, "the status line the old app ran, which the uninstall put back; StackADE saves it anew when its hooks are set up"],
  [/^history\/index\.sqlite[^/]*$/, "the list and search of the history, and the older ones beside it; StackADE makes it from the copied records when it is missing"],
  [/^history\/recordings\/t[0-9a-f]{12}-\d{13}\.cast(\.zst(\.tmp)?)?$/, "terminal recordings, which StackADE deletes at each start (#699)"],
  [/^(doctor\/(last-fix|usage)|projects\/[0-9a-f]{16}\/reference-notes)\.json(\.bak)?$/, "the Doctor's old data, which StackADE deletes at each start (#571)"],
  [/^browser-profile\/EBWebView\/lockfile$/, "the mark of a running browser"],
];
const whyLeftOut = (rel) => LEFT_OUT.find(([files]) => files.test(rel))?.[1];

/**
 * The places StackADE reads one of its own names or a path of its own from, by file; a file's `.bak` has the same ones,
 * since the app reads it when the file is broken. `*` is any item or key, and `{}` the key itself. Everything else in
 * these files, and every other file, stays byte for byte: a name or a note, and what a harness reported, such as the
 * folder a conversation ran in, which its harness finds it by.
 */
const REWRITES = [
  [/^history\/archive\/[^/]+\/[^/]+\.meta\.json(\.bak)?$/, { client: newClient }],
  [
    /^layout\.json(\.bak)?$/,
    {
      "tabs.*.cwd": newPath,
      "tabs.*.current_dir": newPath,
      "launcher.{}": newPath,
      "view.pane.recent.*.project": newPath,
      "view.pane.recent.*.path": newPath,
      "view.pane.sessions.*.tabs.*.history.*.path": newPath,
      "view.pane.sessions.*.tree.root": newPath,
      "view.pane.sessions.*.changes.checkout": newPath,
    },
  ],
  [/^projects\.json(\.bak)?$/, { "projects.*.path": newPath }],
  [/^profiles\.json(\.bak)?$/, { "profiles.*.cwd": newPath }],
  [/^settings\.json(\.bak)?$/, { default_folder: newPath }],
];

const OLD_CLIENT = "marshell";
const NEW_CLIENT = "stackade";
/** Where a conversation ran, as the app's own name. One without it reads as the app's own already. */
function newClient(value) {
  return value === OLD_CLIENT ? NEW_CLIENT : value;
}

const slashed = (text) => (process.platform === "win32" ? text.replaceAll("\\", "/").toLowerCase() : text);
/** What of the path `value` comes after the folder `home`, with its separator, or null for a path that isn't in it. */
function restIn(value, home) {
  const start = value.startsWith("\\\\?\\") ? 4 : 0;
  const end = start + home.length;
  if (slashed(value.slice(start, end)) !== slashed(home) || !["", "/", "\\"].includes(value.charAt(end))) return null;
  return { before: value.slice(0, start), home: value.slice(start, end), rest: value.slice(end) };
}
/** A path into the old home, in the new one. One to what is there but isn't copied, a worktree above all, still leads there. */
function newPath(value, { from, to, copied }) {
  const found = restIn(value, from);
  if (found === null) return value;
  const rel = found.rest.replaceAll("\\", "/").replace(/^\/+|\/+$/g, "");
  if (rel !== "" && fs.existsSync(path.join(from, rel)) && !copied.some((file) => slashed(`${file}/`).startsWith(slashed(`${rel}/`)))) return value;
  const home = found.home.includes("/") ? to.replaceAll("\\", "/") : to;
  return found.before + home + found.rest;
}

/** What becomes of the string `found` in the file `rel`: `newClient`, `newPath`, or nothing. */
function rewriteOf(rel, { at, isKey }) {
  const places = REWRITES.find(([files]) => files.test(rel))?.[1] ?? {};
  const place = isKey ? [...at.slice(0, -1), "{}"] : at;
  const match = Object.keys(places).find((pattern) => {
    const steps = pattern.split(".");
    return steps.length === place.length && steps.every((step, i) => (step === "*" && place[i] !== "{}") || step === place[i]);
  });
  return match === undefined ? undefined : places[match];
}

/** The old app's programs and the new one's. */
const PROGRAM = /^((marshell|stackade)(-[a-z]+)?|stade)(\.exe)?$/i;
/** What the old app put in each of its entries in a harness's files. */
const OLD_TAG = "mshl1";

/** Every file under `root`, by its path with forward slashes, and what is neither a file nor a folder. Follows no link. */
function walk(root) {
  const files = new Map();
  const odd = [];
  const pending = [""];
  while (pending.length > 0) {
    const folder = pending.pop();
    for (const entry of fs.readdirSync(path.join(root, folder), { withFileTypes: true })) {
      const rel = folder ? `${folder}/${entry.name}` : entry.name;
      if (entry.isDirectory()) pending.push(rel);
      else if (entry.isFile()) {
        // None for a file that went since it was listed, as a running app's temp files do under a dry run.
        const stat = fs.statSync(path.join(root, rel), { throwIfNoEntry: false });
        if (stat) files.set(rel, { size: stat.size, mtimeMs: stat.mtimeMs });
      } else odd.push(rel);
    }
  }
  return { files, odd };
}

/** The text of `bytes`. Throws for what isn't UTF-8, which the app takes for a broken file: a rewrite would change it. */
const decode = (bytes) => new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);

/** The bytes of `file`. Names it in every error: one from a file whose content another program locked doesn't. */
function readBytes(file) {
  try {
    return fs.readFileSync(file);
  } catch (error) {
    error.path ??= file;
    throw error;
  }
}

/** What the old home holds, which of it is copied, and the text of each file that is not copied as it is. */
function makePlan(from, to) {
  const { files, odd } = walk(from);
  const copied = [...files.keys()].filter((rel) => !whyLeftOut(rel)).sort();
  const rewritten = new Map();
  const broken = [];
  for (const rel of copied) {
    if (!isAppJson(rel)) continue;
    const bytes = readBytes(path.join(from, rel));
    try {
      const text = decode(bytes);
      const out = rewriteStrings(text, (found) => rewriteOf(rel, found)?.(found.value, { from, to, copied }) ?? found.value);
      if (out !== text) rewritten.set(rel, out);
    } catch {
      broken.push(rel);
    }
  }
  return {
    files,
    copied,
    rewritten,
    broken,
    // A folder's own name has no slash after it, so a link in the place of `worktrees` is asked for with one.
    links: odd.filter((rel) => !whyLeftOut(rel) && !whyLeftOut(`${rel}/`)),
  };
}

/** A JSON file the app reads, or the backup of one. The browser's own files and what a person saved are not the app's. */
function isAppJson(rel) {
  return /\.json(\.bak)?$/.test(rel) && !/^(browser-profile|attachments|instructions|fixtures)\//.test(rel);
}

/** How many conversations the history in `home` has of each client. */
function clients(home) {
  const counts = new Map();
  const archive = path.join(home, "history", "archive");
  if (!fs.existsSync(archive)) return counts;
  for (const rel of walk(archive).files.keys()) {
    if (!/^[^/]+\/[^/]+\.meta\.json$/.test(rel)) continue;
    let client = "not readable";
    try {
      client = JSON.parse(decode(fs.readFileSync(path.join(archive, rel)))).client ?? "none";
    } catch {
      // Counted as such on both sides.
    }
    counts.set(client, (counts.get(client) ?? 0) + 1);
  }
  return counts;
}

/** The counts of `home`, the app's own under one name: `own` is what that home's app calls itself. */
function clientCounts(home, own) {
  const { [own]: named = 0, none = 0, ...others } = Object.fromEntries(clients(home));
  return { "in the app's own tabs": named + none, ...others };
}

/** `child` is `parent`, or lies in it. */
function isInside(child, parent) {
  const rel = path.relative(parent, child);
  return !path.isAbsolute(rel) && rel !== ".." && !rel.startsWith(`..${path.sep}`);
}

/** `file` without the `\\?\` that can stand before a Windows path, so one path has one spelling. */
const plain = (file) => path.resolve(file).replace(/^\\\\\?\\(?:(?=[a-z]:)|UNC(?=\\))/i, (long) => (/c$/i.test(long) ? "\\" : ""));

/** Where `file` really is, past every link on its way. Of one that isn't there yet, the nearest part that is counts. */
function whereItIs(file) {
  try {
    return fs.realpathSync.native(file);
  } catch (error) {
    if (!["ENOENT", "ENOTDIR"].includes(error.code) || path.dirname(file) === file) throw error;
    return path.join(whereItIs(path.dirname(file)), path.basename(file));
  }
}

/** Whether one home lies in the other. The copy is made beside the new home, so that place counts as well. */
function overlap(from, to) {
  const old = whereItIs(from);
  const places = [whereItIs(to), path.join(whereItIs(path.dirname(to)), path.basename(to))];
  return places.some((place) => isInside(place, old) || isInside(old, place));
}

/**
 * The files the old app wrote its hooks in, and whether its uninstall leaves them there (`byHand`): an older version
 * wrote in Qwen Code's and Copilot CLI's. A WSL distro's files are known only from the old app's record of what it wrote.
 */
function harnessFiles(from, user, env) {
  const files = [];
  const add = (folders, names, byHand = false) => {
    for (const folder of folders.filter(Boolean)) for (const name of names) files.push({ file: path.join(folder, name), byHand });
  };
  add([env.CLAUDE_CONFIG_DIR, path.join(user, ".claude")], ["settings.json"]);
  add([env.CODEX_HOME, path.join(user, ".codex")], ["hooks.json"]);
  add([path.join(user, ".gemini")], ["config/hooks.json", "antigravity-cli/settings.json"]);
  add([env.QWEN_HOME, path.join(user, ".qwen")], ["settings.json"], true);
  add([env.COPILOT_HOME, path.join(user, ".copilot")], ["settings.json", "hooks/marshell.json"], true);
  add([env.MARSHELL_CLAUDE_SETTINGS], [""]);
  for (const name of ["managed.json", "managed.json.bak"]) {
    const record = readIfThere(path.join(from, name));
    if (record === null) continue;
    try {
      const written = JSON.parse(record).entries.map((entry) => entry.path).filter((file) => typeof file === "string");
      files.push(...written.map((file) => ({ file, byHand: /[\\/]\.(qwen|copilot)[\\/]/.test(file) })));
    } catch {
      // The app reads one it can't parse as empty, and so does this.
    }
  }
  const seen = new Set();
  return files.filter(({ file }) => {
    const one = slashed(plain(file));
    return !seen.has(one) && seen.add(one);
  });
}

function readIfThere(file) {
  try {
    return fs.readFileSync(file, "utf8");
  } catch (error) {
    if (error.code === "ENOENT" || error.code === "ENOTDIR") return null;
    throw error;
  }
}

/** Why the move can't be made now, every reason and not only the first, and what is only told (`notes`). */
function refusals({ from, to, user, env, processes, plan }) {
  const why = [];
  const notes = [];
  // Why: a running app writes in its home, so the copy would be half old and half new, and a StackADE that runs makes a home.
  try {
    const running = [...new Set(processes().filter((name) => PROGRAM.test(name)))];
    if (running.length > 0) why.push(`Running now: ${running.join(", ")}. Close Marshell and StackADE, and run this from another terminal than theirs.`);
  } catch (error) {
    why.push(`It couldn't be told which programs run: ${error.message}`);
  }
  // Why: the browser's processes end a moment after the app, and write until then. It keeps this file open and unshared.
  const lock = path.join(from, "browser-profile", "EBWebView", "lockfile");
  try {
    readIfThere(lock);
  } catch {
    why.push("A browser page of the old app is still closing. Wait a moment and try again.");
  }
  // Why: the uninstall takes the hooks out. Hooks it left still run the old program, beside the new ones.
  let uninstall = false;
  for (const { file, byHand } of harnessFiles(from, user, env)) {
    try {
      if (!readIfThere(file)?.includes(OLD_TAG)) continue;
      why.push(`The old app's hooks are still in ${file}.${byHand ? ` No uninstall takes them out there: delete the entries with ${OLD_TAG} in them by hand.` : ""}`);
      uninstall ||= !byHand;
    } catch (error) {
      // A share that doesn't answer is told and no more: it can be a WSL distro that was removed, which never will.
      const share = /^[\\/]{2}/.test(file);
      (share ? notes : why).push(`${file} couldn't be read to see whether the old app's hooks are in it: ${error.message}`);
    }
  }
  if (uninstall) {
    // The uninstaller goes on when it couldn't take the hooks out. The home's own copy of the program can still do it.
    const program = path.join(from, "bin", process.platform === "win32" ? "marshell.exe" : "marshell");
    const gone = fs.existsSync(program) ? `run this in PowerShell: & "${program}" uninstall` : `delete the entries with ${OLD_TAG} in them by hand.`;
    why.push(`Uninstall Marshell, which takes its hooks out. If it is gone already, ${gone}`);
  }
  // Why: what is there is StackADE's own data by now, and a copy over it would lose one of the two.
  if (fs.existsSync(to)) {
    const holds = fs.statSync(to).isDirectory() ? fs.readdirSync(to) : ["a file"];
    if (holds.length > 0) why.push(`${to} already holds ${holds.slice(0, 5).join(", ")}${holds.length > 5 ? " and more" : ""}.`);
  }
  // Why: a copied link would lead out of the new home, or back into the old one.
  for (const rel of plan.links) why.push(`${path.join(from, rel)} is a link, which this script doesn't copy.`);
  return { why, notes };
}

function copy({ from, plan }, into) {
  for (const rel of plan.copied) {
    const target = path.join(into, rel);
    fs.mkdirSync(path.dirname(target), { recursive: true });
    if (plan.rewritten.has(rel)) fs.writeFileSync(target, plan.rewritten.get(rel), { flag: "wx" });
    else fs.copyFileSync(path.join(from, rel), target, fs.constants.COPYFILE_EXCL);
    // Retention removes images by their time. Windows' own copy keeps it.
    const { mtimeMs } = plan.files.get(rel);
    if (fs.statSync(target).mtimeMs !== mtimeMs) fs.utimesSync(target, mtimeMs / 1000, mtimeMs / 1000);
  }
}

/** Whether `after` is `before` but for the old client's name and paths into the old home, each now the new one's. */
function onlyNamesDiffer(before, after, { from, to }) {
  const [old, now] = [before, after].map((text) => {
    const strings = jsonStrings(text);
    let rest = "";
    let done = 0;
    for (const { start, end } of strings) {
      rest += text.slice(done, start) + '""';
      done = end;
    }
    return { strings, rest: rest + text.slice(done) };
  });
  return (
    old.rest === now.rest &&
    old.strings.every(({ value, at }, i) => {
      const is = now.strings[i].value;
      if (is === value || (at.at(-1) === "client" && value === OLD_CLIENT && is === NEW_CLIENT)) return true;
      const [was, leads] = [restIn(value, from), restIn(is, to)];
      return was !== null && leads !== null && was.before === leads.before && was.rest === leads.rest;
    })
  );
}

/** What is wrong with the copy in `into`, read anew from both sides. */
function check({ from, to, plan }, into) {
  const wrong = [];
  const now = walk(from).files;
  const same = (a, b) => a !== undefined && b !== undefined && a.size === b.size && a.mtimeMs === b.mtimeMs;
  for (const rel of new Set([...plan.files.keys(), ...now.keys()])) {
    if (!same(plan.files.get(rel), now.get(rel))) wrong.push(`${rel} changed in the old home while it was copied.`);
  }
  const { files: copied } = walk(into);
  for (const rel of plan.copied) {
    if (!copied.delete(rel)) wrong.push(`${rel} is missing in the copy.`);
    else {
      const [before, after] = [from, into].map((home) => readBytes(path.join(home, rel)));
      const right = plan.rewritten.has(rel) ? onlyNamesDiffer(decode(before), decode(after), { from, to }) : before.equals(after);
      if (!right) wrong.push(`${rel} is not right in the copy.`);
    }
  }
  for (const rel of copied.keys()) wrong.push(`${rel} is in the copy and should not be.`);
  const [before, after] = [clientCounts(from, OLD_CLIENT), clientCounts(into, NEW_CLIENT)];
  if (JSON.stringify(Object.entries(before).sort()) !== JSON.stringify(Object.entries(after).sort())) {
    wrong.push(`The conversations by client don't agree: ${JSON.stringify(before)} before, ${JSON.stringify(after)} after.`);
  }
  return wrong;
}

/** Gives the checked copy the new home's name. A scanner may hold a file of it for a moment, so it tries again. */
async function putInPlace(staging, to) {
  // Only an empty folder is there by now, and `rmdir` takes no other.
  if (fs.existsSync(to)) fs.rmdirSync(to);
  for (let tries = 1; ; tries++) {
    try {
      return fs.renameSync(staging, to);
    } catch (error) {
      if (tries === 20) throw error;
      await new Promise((done) => setTimeout(done, 250));
    }
  }
}

const count = (n) => n.toLocaleString("en-US");
const size = (bytes) => `${(bytes / 1024 / 1024).toFixed(1)} MB`;

/** How many of the files `rels` each part of the home has, and their size: `history/archive`, `settings.json`. */
function table(files, rels) {
  const areas = new Map();
  for (const rel of rels) {
    const area = rel.split("/").slice(0, rel.startsWith("history/") ? 2 : 1).join("/");
    const sum = areas.get(area) ?? { files: 0, bytes: 0 };
    areas.set(area, { files: sum.files + 1, bytes: sum.bytes + files.get(rel).size });
  }
  return areas;
}

function printPlan({ files, copied, rewritten, broken }, print) {
  const line = ([area, sum], why) => print(`  ${area}: ${count(sum.files)} file${sum.files === 1 ? "" : "s"}, ${size(sum.bytes)}${why ? `: ${why}` : ""}`);
  print("\nCopied:");
  for (const row of table(files, copied)) line(row);
  print("\nLeft out:");
  const left = [...files.keys()].filter(whyLeftOut);
  for (const [, why] of LEFT_OUT) for (const row of table(files, left.filter((rel) => whyLeftOut(rel) === why))) line(row, why);
  print("\nCopied with StackADE's names written in:");
  for (const row of table(files, rewritten.keys())) line(row);
  if (broken.length > 0) print(`\nThis isn't JSON in the old home either, and is copied as it is:\n${broken.map((rel) => `  ${rel}`).join("\n")}`);
}

/** The two sides of a move that was made, counted in the two homes as they are. */
function printBothSides({ from, to, plan }, print) {
  const [old, now] = [table(plan.files, plan.copied), walk(to).files];
  print("\nBoth sides, of what was copied:");
  for (const [area, after] of table(now, now.keys())) {
    const before = old.get(area);
    print(`  ${area}: ${count(before.files)} files and ${count(before.bytes)} bytes before, ${count(after.files)} files and ${count(after.bytes)} bytes after`);
  }
  print("\nConversations by where they ran:");
  const after = clientCounts(to, NEW_CLIENT);
  for (const [client, n] of Object.entries(clientCounts(from, OLD_CLIENT))) print(`  ${client}: ${count(n)} before, ${count(after[client] ?? 0)} after`);
}

/**
 * Runs the move and gives the exit code: 0 done (or a dry run that found nothing in the way), 1 refused or failed,
 * 2 for a command line it can't read. What it knows of this PC comes from the caller, so a test's run stays in its folder.
 */
export async function main(args, { userHome, env, processes, print }) {
  let options;
  try {
    const text = { type: "string" };
    const flag = { type: "boolean", default: false };
    options = parseArgs({ args, options: { run: flag, dev: flag, from: text, to: text, "user-home": text } }).values;
  } catch (error) {
    print(error.message);
    return 2;
  }
  const names = options.dev ? DEV_HOMES : HOMES;
  const user = path.resolve(options["user-home"] ?? userHome);
  const from = plain(options.from ?? path.join(user, names.from));
  const to = plain(options.to ?? path.join(user, names.to));
  print(`${options.run ? "Moving" : "Dry run, nothing is changed. It would move"} ${from} to ${to}.`);
  let result;
  try {
    result = await makeMove({ from, to, user, env, processes, print, run: options.run });
  } catch (error) {
    print(`\nNothing was changed. ${whyItFailed(error, from)}`);
    return 1;
  }
  if (result.move === undefined) return result.code;
  printBothSides(result.move, print);
  print(`\nDone. Every file of the copy was checked against the old home, which is as it was. Keep it until StackADE has shown all that is in it.`);
  return 0;
}

/** What to tell of `error`: for a file of the old home that can't be read, which one and what to do. */
function whyItFailed(error, from) {
  if (typeof error.path === "string" && isInside(error.path, from)) {
    if (error.code === "EBUSY") return `Another program has ${error.path} open. Close it and run this again.`;
    if (error.code === "EPERM" || error.code === "EACCES") return `Access to ${error.path} is denied. Close any program that uses it and run this again.`;
  }
  return error.message;
}

/** Makes the move and gives it, or the exit code when there was none to make. Throws when it failed, with nothing changed. */
async function makeMove({ from, to, user, env, processes, print, run }) {
  if (!fs.existsSync(from) || !fs.statSync(from).isDirectory()) {
    print(`Refused: ${from} isn't there.`);
    return { code: 1 };
  }
  // Why: the copy would be copied into itself, or lie in the old home.
  if (overlap(from, to)) {
    print("Refused: one home can't be inside the other.");
    return { code: 1 };
  }

  const plan = makePlan(from, to);
  const move = { from, to, plan };
  printPlan(plan, print);
  const left = stillOld({ from, plan, isAppJson, slashed });
  if (left.length > 0) print(`\nCopied as written, though it says the old name (file, place, how often):\n${left.map((line) => `  ${line}`).join("\n")}`);
  const { why, notes } = refusals({ ...move, user, env, processes });
  for (const line of ["", ...(await indexAgainstRecords(from)), ...tasksLeftBehind(from), ...backupLeftBehind(from), ...stoppedRuns(to), ...notes]) print(line);
  if (why.length > 0) {
    print(`\nRefused, nothing was changed:\n${why.map((line) => `  ${line}`).join("\n")}`);
    return { code: 1 };
  }
  if (!run) {
    print("\nNothing stands in the way. Run it with --run to do it.");
    return { code: 0 };
  }

  const staging = `${to}-moving-${process.pid}`;
  fs.mkdirSync(path.dirname(to), { recursive: true });
  fs.mkdirSync(staging, { mode: 0o700 });
  try {
    copy(move, staging);
    const wrong = check(move, staging);
    if (wrong.length > 0) throw new Error(`The copy is not right (${count(wrong.length)} in all):\n${wrong.slice(0, 50).join("\n")}`);
    await putInPlace(staging, to);
  } catch (error) {
    try {
      // This run made that folder, so it holds only this run's copies.
      fs.rmSync(staging, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
    } catch {
      print(`\n${staging} is an unfinished copy that couldn't be deleted. You can delete it.`);
    }
    throw error;
  }
  return { move };
}

/** The file name of every running program. */
function runningPrograms() {
  const [command, args] = process.platform === "win32" ? ["tasklist", ["/fo", "csv", "/nh"]] : ["ps", ["-A", "-o", "comm="]];
  const text = execFileSync(command, args, { encoding: "utf8", windowsHide: true, maxBuffer: 1 << 26 });
  const names = text.split(/\r?\n/).filter(Boolean).map((line) => (process.platform === "win32" ? line.split('"')[1] : path.basename(line.trim())));
  // This very program runs, so a list without it is not a list.
  if (!names.some((name) => name?.toLowerCase() === path.basename(process.execPath).toLowerCase())) throw new Error("the list of running programs can't be read.");
  return names;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exitCode = await main(process.argv.slice(2), {
    userHome: os.homedir(),
    env: process.env,
    processes: runningPrograms,
    print: (line) => console.log(line),
  });
}
