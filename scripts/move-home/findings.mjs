// What the owner should know before and after the move, read from the old home and changing nothing: where the copy still
// says the old name, whether the old index knows a conversation its records don't, the tasks and the backup that stay
// behind, and what a stopped run left.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { jsonStrings } from "./json-strings.mjs";

/** `drafts/<hash>.json` as `drafts/*.json`: which kind of file it is, and nothing a person or a harness named. */
function kindOf(rel) {
  const steps = rel.split("/");
  const name = steps.pop();
  if (steps.length === 0) return rel;
  const known = /^(index|import|deleted|references)\.json/.test(name);
  return [...steps.map((step) => (/^[a-z-]+$/.test(step) ? step : "*")), known ? name : `*${name.slice(name.indexOf("."))}`].join("/");
}
const placeOf = ({ at, isKey }) => at.map((step, i) => (isKey && i === at.length - 1 ? "{}" : /^[a-z_]+$/.test(step) ? step : "*")).join(".");

/** A line for each kind of place whose text still holds the old name in the copy. Only the place is told, never the text. */
export function stillOld({ from, plan, isAppJson, slashed }) {
  const oldHome = new RegExp(`${slashed(from).replace(/[\\^$.*+?()[\]{}|]/g, "\\$&")}(?![\\w.-])`);
  const places = new Map();
  for (const rel of plan.copied) {
    if (!isAppJson(rel) || plan.broken.includes(rel)) continue;
    for (const found of jsonStrings(plan.rewritten.get(rel) ?? fs.readFileSync(path.join(from, rel), "utf8"))) {
      if (!/marshell/i.test(found.value)) continue;
      const place = `${kindOf(rel)}, ${placeOf(found)}`;
      const sum = places.get(place) ?? { all: 0, home: 0 };
      places.set(place, { all: sum.all + 1, home: sum.home + (oldHome.test(slashed(found.value)) ? 1 : 0) });
    }
  }
  return [...places].sort().map(([place, { all, home }]) => `${place}: ${all}${home > 0 ? `, of them ${home} into the old home` : ""}`);
}

/**
 * Lines on the old index against the records beside it. The index isn't copied, since StackADE makes one from the
 * records, so a conversation only the index has would be lost from the list. SQLite may write beside a database it only
 * reads, so a copy in the temp folder is read, and deleted.
 */
export async function indexAgainstRecords(from) {
  const history = path.join(from, "history");
  if (!fs.existsSync(path.join(history, "index.sqlite"))) return [];
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), "move-home-index-"));
  try {
    for (const name of ["index.sqlite", "index.sqlite-wal"]) {
      if (fs.existsSync(path.join(history, name))) fs.copyFileSync(path.join(history, name), path.join(temp, name));
    }
    const { DatabaseSync } = await import("node:sqlite");
    const db = new DatabaseSync(path.join(temp, "index.sqlite"));
    let rows;
    try {
      rows = db.prepare("SELECT agent, session_id, client FROM sessions").all();
    } finally {
      db.close();
    }
    const wrong = [];
    for (const { agent, session_id, client } of rows) {
      let record;
      try {
        record = JSON.parse(fs.readFileSync(path.join(history, "archive", agent, `${session_id}.meta.json`), "utf8"));
      } catch {
        wrong.push(`  ${agent} ${session_id} has no record that can be read, so StackADE won't list it.`);
        continue;
      }
      const recorded = record.client ?? "marshell";
      if (recorded !== client) wrong.push(`  ${agent} ${session_id} is ${client} in the index and ${recorded} in its record, which StackADE goes by.`);
    }
    if (wrong.length === 0) return [`The old index lists ${rows.length} conversations, each with its record and the same client.`];
    return [`The old index lists ${rows.length} conversations, and ${wrong.length} don't agree with their records:`, ...wrong];
  } catch (error) {
    return [`The old index couldn't be read, so it wasn't held against the records: ${error.message}`];
  } finally {
    fs.rmSync(temp, { recursive: true, force: true });
  }
}

/**
 * A line on the old app's tasks. StackADE removes only stackade/ branches, so it can remove none of these: not the
 * worktree, which stays in the old home, not the branch, and not the row, which is all that's left of some.
 */
export function tasksLeftBehind(from) {
  let tasks;
  try {
    tasks = JSON.parse(fs.readFileSync(path.join(from, "tasks.json"), "utf8")).tasks;
  } catch {
    return [];
  }
  const old = tasks.filter((task) => task.branch?.startsWith("marshell/"));
  if (old.length === 0) return [];
  const there = old.filter((task) => fs.existsSync(task.path)).length;
  return [
    `Tasks left from Marshell: ${old.length}${there > 0 ? `, of them ${there} with a worktree in the old home` : ""}. ` +
      "Finish and remove them in Marshell before the move: StackADE can go on working in a worktree that is still there, " +
      "but it can't remove any of these tasks, so they would stay in its list for good." +
      (there > 0 ? " Don't delete the old home while you work there." : ""),
  ];
}

/** Lines on the backup of the history, which this script leaves alone: StackADE never writes in a folder of the old name. */
export function backupLeftBehind(from) {
  let folder;
  // The app reads the `.bak` when the settings are missing or broken.
  for (const name of ["settings.json", "settings.json.bak"]) {
    try {
      folder = JSON.parse(fs.readFileSync(path.join(from, name), "utf8")).history_backup_dir;
      break;
    } catch {
      // The next one, or none.
    }
  }
  if (typeof folder === "string" && folder.trim() !== "") {
    return [`The history's backup stays where it is, in ${path.join(folder, "Marshell history")}. StackADE starts a new folder beside it, "StackADE history".`];
  }
  // The app makes this id with its first backup, to know its own by.
  if (!fs.existsSync(path.join(from, "history", "install-id"))) return [];
  return [
    'A backup of the history was made once. Its folder, "Marshell history", stays where it is. ' +
      'StackADE starts a new folder beside it, "StackADE history", if you choose the same place again.',
  ];
}

/** A line for each copy beside the new home that a run was stopped in. They hold the history and the browser's cookies. */
export function stoppedRuns(to) {
  const [beside, name] = [path.dirname(to), `${path.basename(to)}-moving-`];
  if (!fs.existsSync(beside)) return [];
  return fs
    .readdirSync(beside, { withFileTypes: true })
    .filter((entry) => entry.isDirectory() && entry.name.startsWith(name) && /^\d+$/.test(entry.name.slice(name.length)))
    .map((entry) => `${path.join(beside, entry.name)} is an unfinished copy that a stopped run left. You can delete it.`);
}
