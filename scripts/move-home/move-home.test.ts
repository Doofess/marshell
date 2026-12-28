import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import fs, { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { main } from "./move-home.mjs";

// Every home here is made up, in a temp folder: `userHome` is always given, so no default leads to a real one.
let user: string;
let from: string;
let to: string;

beforeEach(() => {
  user = mkdtempSync(join(tmpdir(), "move-home-"));
  from = join(user, ".marshell");
  to = join(user, ".stackade");
  mkdirSync(from);
});
afterEach(() => rmSync(user, { recursive: true, force: true }));

function put(rel: string, content: string | Buffer, root = from) {
  const file = join(root, rel);
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, content);
  return file;
}
const read = (rel: string, root = to) => readFileSync(join(root, rel), "utf8");
const json = (rel: string, root = to) => JSON.parse(read(rel, root));

/** What is under `root`: each file's path, time and content. */
function picture(root: string, rel = ""): Record<string, string> {
  if (!existsSync(join(root, rel))) return {};
  return Object.assign(
    {},
    ...readdirSync(join(root, rel), { withFileTypes: true }).map((entry) => {
      const child = rel ? `${rel}/${entry.name}` : entry.name;
      if (entry.isDirectory()) return { [`${child}/`]: "", ...picture(root, child) };
      if (entry.isSymbolicLink()) return { [child]: "a link" };
      const file = join(root, child);
      return { [child]: `${statSync(file).mtimeMs} ${createHash("sha256").update(readFileSync(file)).digest("hex")}` };
    }),
  );
}

type Over = { userHome?: string; processes?: () => string[]; env?: Record<string, string> };
async function move(args: string[] = ["--run"], over: Over = {}) {
  const lines: string[] = [];
  const code = await main(args, { userHome: user, env: {}, processes: () => ["explorer.exe"], print: (line: string) => lines.push(line), ...over });
  return { code, out: lines.join("\n") };
}

describe("the copy", () => {
  it("is only told about in a dry run, which is the default", async () => {
    put("settings.json", '{"version":1}');
    const before = picture(user);
    const { code, out } = await move([]);
    expect(code).toBe(0);
    expect(out).toContain("Dry run");
    expect(out).toContain("settings.json");
    expect(picture(user)).toEqual(before);
  });

  it("holds every file as it was, with its time, and leaves the old folder alone", async () => {
    // Text a person or a harness wrote says marshell and names the old home, and stays byte for byte.
    const text = `marshell put it in ${from}\\attachments, "client": "marshell"\r\n`;
    const files = [
      "history/archive/claude/a.jsonl.zst",
      "history/archive/claude/a.marks.json",
      "history/install-id",
      "history/deleted.json",
      "attachments/t0123456789ab/shot.png",
      "instructions/marshell.md",
      "file-history/f0123456789ab.bin",
      "browser-profile/EBWebView/Local State",
      "browser-profile/EBWebView/Default/Network/Cookies",
      "something-new/marshell.txt",
    ];
    for (const file of files) put(file, file.endsWith(".json") ? JSON.stringify({ name: text }) : text);
    const old = new Date("2026-03-04T05:06:07Z");
    utimesSync(join(from, "attachments/t0123456789ab/shot.png"), old, old);
    const before = picture(from);

    const { code, out } = await move();
    expect(out).toContain("Done");
    expect(code).toBe(0);
    expect(picture(from)).toEqual(before);
    expect(picture(to)).toEqual(before);
    // Nothing of the copying is left beside the new home.
    expect(readdirSync(user).sort()).toEqual([".marshell", ".stackade"]);
  });

  it("moves the dev homes with --dev", async () => {
    put("settings.json", "{}", join(user, ".marshell-dev"));
    expect((await move(["--run", "--dev"])).code).toBe(0);
    expect(read("settings.json", join(user, ".stackade-dev"))).toBe("{}");
    expect(existsSync(to)).toBe(false);
  });

  it("moves other homes with --from and --to", async () => {
    put("settings.json", "{}", join(user, "a"));
    expect((await move(["--run", "--from", join(user, "a"), "--to", join(user, "b")])).code).toBe(0);
    expect(read("settings.json", join(user, "b"))).toBe("{}");
  });

  it.skipIf(process.platform !== "win32")("writes the new paths also when the homes are given the long way", async () => {
    put("projects.json", JSON.stringify({ projects: [{ path: from }] }));
    expect((await move(["--run", "--from", `\\\\?\\${from}`, "--to", `\\\\?\\${to}`])).code).toBe(0);
    expect(json("projects.json")).toEqual({ projects: [{ path: to }] });
  });

  it("does nothing for an option it doesn't know", async () => {
    put("settings.json", "{}");
    const { code, out } = await move(["--run", "--form", "x"]);
    expect(code).toBe(2);
    expect(out).toContain("--form");
    expect(existsSync(to)).toBe(false);
  });
});

describe("it refuses, changing nothing,", () => {
  /** The run is refused with `why`, by a dry run too, and no file in the user folder has changed. */
  async function refused(why: string | RegExp, over: Over = {}, args: string[] = []) {
    const before = picture(user);
    for (const mode of [["--run"], []]) {
      const { code, out } = await move([...mode, ...args], over);
      expect(out).toMatch(why);
      expect(code).toBe(1);
      expect(picture(user)).toEqual(before);
    }
  }

  it.each(["marshell-app.exe", "marshell.exe", "marshell-hook.exe", "Marshell-Host.exe", "stackade-app.exe", "stackade-host.exe", "stade.exe"])(
    "while %s runs",
    async (name) => {
      put("settings.json", "{}");
      await refused(name, { processes: () => ["explorer.exe", name] });
    },
  );

  it("when it can't tell what runs", async () => {
    put("settings.json", "{}");
    const processes = () => {
      throw new Error("tasklist is gone");
    };
    await refused("tasklist is gone", { processes });
  });

  it("but not for another program with a like name", async () => {
    put("settings.json", "{}");
    expect((await move(["--run"], { processes: () => ["codex-marshell-test.exe", "stadelmann.exe"] })).code).toBe(0);
  });

  it.each([
    ".claude/settings.json",
    ".codex/hooks.json",
    ".gemini/config/hooks.json",
    ".gemini/antigravity-cli/settings.json",
    ".qwen/settings.json",
    ".copilot/settings.json",
    ".copilot/hooks/marshell.json",
  ])("while the old app's hooks are in %s", async (file) => {
    put("settings.json", "{}");
    put(file, '{"command":"\\"C:/Users/me/.marshell/bin/marshell-hook.exe\\" event --agent x --tag mshl1"}', user);
    await refused(/hooks are still in .*(settings|hooks|marshell)\.json/);
  });

  it("and says how to take the hooks out, also when Marshell itself is gone", async () => {
    put("settings.json", "{}");
    put(".claude/settings.json", "--tag mshl1", user);
    put(".codex/hooks.json", "--tag mshl1", user);
    // Without its program there, there is no command to give.
    const without = (await move()).out;
    expect(without).toContain("If it is gone already, delete the entries with mshl1 in them by hand.");
    expect(without).not.toContain("PowerShell");
    const program = put("bin/marshell.exe", "");
    const { out } = await move();
    expect(out.split("Uninstall Marshell, which takes its hooks out.")).toHaveLength(2);
    expect(out).toContain(`If it is gone already, run this in PowerShell: & "${program}" uninstall`);
  });

  it.each([".qwen/settings.json", ".copilot/hooks/marshell.json"])("and says that no uninstall takes them out of %s", async (rel) => {
    put("settings.json", "{}");
    put("bin/marshell.exe", "");
    const file = put(rel, "--tag mshl1", user);
    // The old app's record can name the same file, spelled in its own way.
    put("managed.json", JSON.stringify({ entries: [{ path: file.replaceAll("\\", "/") }] }));
    const { out } = await move();
    expect(out).toContain(`The old app's hooks are still in ${file}. No uninstall takes them out there: delete the entries with mshl1 in them by hand.`);
    expect(out).not.toContain("Uninstall Marshell");
    expect(out.match(/hooks are still in/g)).toHaveLength(1);
  });

  it("and says so for one of those that only the old app's record names", async () => {
    const file = put("distro/.qwen/settings.json", "--tag mshl1", user);
    put("managed.json", JSON.stringify({ entries: [{ path: file }] }));
    expect((await move()).out).toContain(`${file}. No uninstall takes them out there`);
  });

  it.each([
    ["CLAUDE_CONFIG_DIR", "settings.json"],
    ["CODEX_HOME", "hooks.json"],
    ["QWEN_HOME", "settings.json"],
    ["COPILOT_HOME", "hooks/marshell.json"],
  ])("while they are in the folder %s names", async (name, file) => {
    put("settings.json", "{}");
    put(`elsewhere/${file}`, "--tag mshl1", user);
    await refused("hooks are still in", { env: { [name]: join(user, "elsewhere") } });
  });

  it("while they are in the settings file MARSHELL_CLAUDE_SETTINGS names", async () => {
    put("settings.json", "{}");
    const file = put("elsewhere/claude.json", "--tag mshl1", user);
    await refused("hooks are still in", { env: { MARSHELL_CLAUDE_SETTINGS: file } });
  });

  it("while they are in a file the old app's own record names, as one in a WSL distro", async () => {
    const file = put("distro/.claude/settings.json", "--tag mshl1", user);
    put("managed.json", JSON.stringify({ version: 1, entries: [{ path: file, pointer: "/hooks" }] }));
    await refused("hooks are still in");
  });

  it("but not for a harness's file without the old app's hooks", async () => {
    put("settings.json", "{}");
    put(".claude/settings.json", '{"hooks":{"Stop":[{"command":"mine"}]}}', user);
    expect((await move()).code).toBe(0);
  });

  it("when the new home already holds something", async () => {
    put("settings.json", "{}");
    put("logs/bridge.log", "x", to);
    await refused(/already holds .*logs/);
  });

  it("but not for an empty new home", async () => {
    put("settings.json", "{}");
    mkdirSync(to);
    expect((await move()).code).toBe(0);
    expect(read("settings.json")).toBe("{}");
  });

  it("when there is no old home", async () => {
    await refused("isn't there", {}, ["--from", join(user, "none")]);
  });

  it("when one home is in the other, or is the other", async () => {
    put("settings.json", "{}");
    await refused("can't be inside", {}, ["--to", join(from, "new")]);
    await refused("can't be inside", {}, ["--to", from]);
    await refused("can't be inside", {}, ["--to", user]);
  });

  it("when one is in the other by where the folders are, however the path is spelled", async () => {
    put("settings.json", "{}");
    mkdirSync(join(from, "empty"));
    mkdirSync(join(user, "elsewhere"));
    symlinkSync(from, join(user, "link"), "junction");
    symlinkSync(join(from, "empty"), join(user, "link-to-empty"), "junction");
    await refused("can't be inside", {}, ["--to", join(user, "link", "new")]);
    await refused("can't be inside", {}, ["--to", join(user, "link", "not", "yet", "there")]);
    await refused("can't be inside", {}, ["--to", join(user, "link-to-empty")]);
    await refused("can't be inside", {}, ["--from", join(user, "link"), "--to", join(from, "new")]);
    // The copy is made beside the new home, so a way out of the old one doesn't help.
    symlinkSync(join(user, "elsewhere"), join(from, "out"), "junction");
    await refused("can't be inside", {}, ["--to", join(from, "out")]);
    if (process.platform !== "win32") return;
    await refused("can't be inside", {}, ["--to", `\\\\?\\${join(from, "new")}`]);
    await refused("can't be inside", {}, ["--from", `\\\\?\\${from}`, "--to", join(from, "new")]);
  });

  it("but not when the old home is a link to a folder elsewhere", async () => {
    put("settings.json", "{}", join(user, "real"));
    symlinkSync(join(user, "real"), join(user, "link"), "junction");
    expect((await move(["--run", "--from", join(user, "link")])).code).toBe(0);
    expect(read("settings.json")).toBe("{}");
  });

  it("for a link in what it would copy", async () => {
    put("outside/a.md", "x", user);
    symlinkSync(join(user, "outside"), join(from, "instructions"), "junction");
    const { code, out } = await move();
    expect(out).toContain("instructions is a link");
    expect(code).toBe(1);
    expect(existsSync(to)).toBe(false);
  });
});

describe("what the copy leaves out", () => {
  it.each([
    "bin/marshell-hook.exe",
    "shell/marshell.ps1",
    "run/endpoint.json",
    "logs/marshell.log",
    "gh/x",
    "git-sandbox/0123/index",
    "worktrees/app/fix-it/a.ts",
    "snapshots/index.json",
    "snapshots/s0123456789ab/0.bin",
    "managed.json",
    "managed.json.bak",
    "agents/claude/statusline-chain.json",
    "history/index.sqlite",
    "history/index.sqlite-wal",
    "history/index.sqlite.v4-1766700000000",
    "history/recordings/t0123456789ab-1766700000000.cast",
    "history/recordings/t0123456789ab-1766700000000.cast.zst",
    "doctor/usage.json",
    "projects/0123456789abcdef/reference-notes.json",
    "browser-profile/EBWebView/lockfile",
  ])("%s, and says so", async (file) => {
    put("settings.json", "{}");
    put(file, "{}");
    const { code, out } = await move();
    expect(code).toBe(0);
    expect(picture(to)).toEqual({ "settings.json": expect.any(String) });
    const [, leftOut = ""] = out.split("Left out:");
    expect(leftOut).toContain(file.split("/")[0]);
  });

  it("is only what the app made: a file of the person's own beside it is copied", async () => {
    const own = ["history/recordings/demo-1.cast", "doctor/notes.md", "projects/0123456789abcdef/references.json", "agents/claude/mine.md", "agents.json"];
    for (const file of own) put(file, "{}");
    expect((await move()).code).toBe(0);
    for (const file of own) expect(read(file)).toBe("{}");
  });

  it("is not looked into for links, as a worktree's packages have", async () => {
    put("settings.json", "{}");
    put("worktrees/app/one/a.ts", "x");
    symlinkSync(join(from, "worktrees/app"), join(from, "worktrees/app/one/node_modules"), "junction");
    expect((await move()).code).toBe(0);
  });
});

describe("the names in the copy", () => {
  const sidecar = (id: string, more: string) =>
    `{\n  "version": 2,\n  "agent": "claude",\n  "session_id": "${id}",\n  "tab_id": "t1",\n  "cwd": "C:\\\\dev\\\\marshell",\n  "started_ms": 1766700000000${more}\n}`;

  it("a conversation's client is StackADE's own, in the sidecar and in its backup, and nothing else in it changes", async () => {
    const old = sidecar("a", ',\n  "client": "marshell",\n  "note": "\\u00e9 \\"client\\": \\"marshell\\""');
    put("history/archive/claude/a.meta.json", old);
    put("history/archive/claude/a.meta.json.bak", '{"client":"marshell","deep":{"client":"marshell"}}');
    expect((await move()).code).toBe(0);
    expect(read("history/archive/claude/a.meta.json")).toBe(old.replace('"client": "marshell",', '"client": "stackade",'));
    expect(read("history/archive/claude/a.meta.json.bak")).toBe('{"client":"stackade","deep":{"client":"marshell"}}');
  });

  it("a sidecar with another client, or with none, which reads as the app's own, stays as it is", async () => {
    const files = {
      "history/archive/claude/b.meta.json": sidecar("b", ',\n  "client": "terminal"'),
      "history/archive/claude/c.meta.json": sidecar("c", ""),
      // A person can name a conversation as they like.
      "history/archive/claude/c.marks.json": '{"name":"marshell","client":"marshell"}',
    };
    for (const [file, text] of Object.entries(files)) put(file, text);
    expect((await move()).code).toBe(0);
    for (const [file, text] of Object.entries(files)) expect(read(file)).toBe(text);
  });

  it("says how many conversations each client has on both sides", async () => {
    put("history/archive/claude/a.meta.json", sidecar("a", ',\n  "client": "marshell"'));
    put("history/archive/codex/d.meta.json", sidecar("d", ',\n  "client": "marshell"'));
    put("history/archive/claude/b.meta.json", sidecar("b", ',\n  "client": "headless"'));
    put("history/archive/claude/c.meta.json", sidecar("c", ""));
    const { out } = await move();
    expect(out).toMatch(/in the app's own tabs: 3 before, 3 after/);
    expect(out).toMatch(/headless: 1 before, 1 after/);
  });

  it("the paths into the old home in the layout lead into the new one, however they are spelled", async () => {
    put("instructions/a.md", "x");
    put("worktrees/app/one/a.ts", "x");
    const forward = from.replaceAll("\\", "/");
    const layout = (home: string, homeForward: string, homeUpper: string) => ({
      version: 1,
      tabs: [
        { tab_id: "t1", name: `marshell ${from}`, cwd: home, current_dir: `${homeForward}/instructions` },
        // A worktree isn't copied, so its tab stays where the worktree is.
        { tab_id: "t2", name: "two", cwd: join(from, "worktrees", "app", "one") },
        { tab_id: "t3", name: "three", cwd: "C:\\Marshell", current_dir: `${from}-dev\\x` },
      ],
      view: {
        pane: {
          recent: [{ project: homeUpper, path: "instructions/a.md" }],
          sessions: {
            t1: {
              tabs: [{ id: "1", kind: "file", title: from, history: [{ path: `\\\\?\\${home}\\instructions\\a.md`, line: null }] }],
              tree: { root: home, expanded: [] },
              changes: { checkout: home, comments: [{ text: from }] },
            },
          },
        },
      },
      launcher: { [home]: { profile_id: "marshell", seq: 3 }, "C:\\dev\\marshell": { profile_id: "pwsh", seq: 2 } },
    });
    put("layout.json", JSON.stringify(layout(from, forward, from.toUpperCase())));
    expect((await move()).code).toBe(0);
    expect(json("layout.json")).toEqual(layout(to, to.replaceAll("\\", "/"), to));
  });

  it("and so do the folders in the settings, the profiles and the recent projects, and no text of the person's", async () => {
    put("settings.json", JSON.stringify({ default_folder: join(from, "work"), history_backup_dir: "D:\\Marshell backup" }));
    put("profiles.json", JSON.stringify({ profiles: [{ id: "x", cwd: from, command: ["pwsh", from], env: [["MARSHELL_X", from]] }] }));
    put("projects.json", JSON.stringify({ projects: [{ path: from }, { path: "C:\\dev\\marshell" }] }));
    put("tasks.json", JSON.stringify({ tasks: [{ branch: "marshell/one", path: join(from, "worktrees", "app", "one") }] }));
    expect((await move()).code).toBe(0);
    expect(json("settings.json")).toEqual({ default_folder: join(to, "work"), history_backup_dir: "D:\\Marshell backup" });
    expect(json("profiles.json")).toEqual({ profiles: [{ id: "x", cwd: to, command: ["pwsh", from], env: [["MARSHELL_X", from]] }] });
    expect(json("projects.json")).toEqual({ projects: [{ path: to }, { path: "C:\\dev\\marshell" }] });
    expect(read("tasks.json")).toBe(read("tasks.json", from));
  });

  it("a file that isn't JSON any more is copied as it is, and named", async () => {
    put("layout.json", '{"tabs":[');
    put("history/archive/claude/a.meta.json", "");
    const { code, out } = await move();
    expect(code).toBe(0);
    expect(read("layout.json")).toBe('{"tabs":[');
    expect(out).toMatch(/isn't JSON.*\n.*history\/archive\/claude\/a\.meta\.json\n.*layout\.json/);
  });
});

describe("what it tells the owner", () => {
  it("where the copy still says the old name, by file and place, without what is written there", async () => {
    put("history/archive/claude/a.meta.json", JSON.stringify({ client: "marshell", cwd: "C:\\dev\\marshell\\secret-plan" }));
    put("history/archive/claude/b.meta.json", JSON.stringify({ client: "terminal", cwd: join(from, "secret-plan") }));
    put("tasks.json", JSON.stringify({ tasks: [{ branch: "marshell/secret-plan", path: join(from, "worktrees", "secret-plan") }] }));
    put("history/import.json", JSON.stringify({ files: { "C:\\x\\-marshell-secret-plan.jsonl": { size: 1 } } }));
    put("history/archive/claude/a.jsonl.zst", "marshell");
    const { out } = await move([]);
    expect(out).toContain("history/archive/claude/*.meta.json, cwd: 2, of them 1 into the old home");
    expect(out).toContain("tasks.json, tasks.*.branch: 1");
    expect(out).toContain("tasks.json, tasks.*.path: 1, of them 1 into the old home");
    expect(out).toContain("history/import.json, files.{}: 1");
    expect(out).not.toContain("secret-plan");
  });

  it("which conversations the old index has and the records don't, since StackADE makes its index from the records", async () => {
    put("history/archive/claude/a.meta.json", JSON.stringify({ agent: "claude", session_id: "a", client: "marshell" }));
    put("history/archive/claude/b.meta.json", JSON.stringify({ agent: "claude", session_id: "b" }));
    const file = join(from, "history", "index.sqlite");
    const { DatabaseSync } = await import("node:sqlite");
    const db = new DatabaseSync(file);
    db.exec("PRAGMA journal_mode=WAL; CREATE TABLE sessions (agent TEXT, session_id TEXT, client TEXT)");
    db.exec("INSERT INTO sessions VALUES ('claude','a','marshell'), ('claude','b','marshell')");
    db.close();
    const before = picture(user);
    expect((await move([])).out).toContain("The old index lists 2 conversations, each with its record and the same client.");
    expect(picture(user)).toEqual(before);

    const more = new DatabaseSync(file);
    more.exec("INSERT INTO sessions VALUES ('codex','gone','marshell'); UPDATE sessions SET client = 'terminal' WHERE session_id = 'b'");
    more.close();
    const { out } = await move([]);
    expect(out).toContain("codex gone has no record");
    expect(out).toContain("claude b is terminal in the index");
  });

  it("that the old index can't be read, and goes on", async () => {
    put("history/index.sqlite", "not a database");
    const { code, out } = await move();
    expect(out).toContain("The old index couldn't be read");
    expect(code).toBe(0);
  });

  const task = (branch: string, name: string) => ({ name, branch, path: join(from, "worktrees", "app", name) });
  const cantRemove =
    "Finish and remove them in Marshell before the move: StackADE can go on working in a worktree that is still there, " +
    "but it can't remove any of these tasks, so they would stay in its list for good.";

  it("that StackADE can't remove the old app's tasks, with or without their worktree, in the dry run and the real one", async () => {
    put("tasks.json", JSON.stringify({ tasks: [task("marshell/one", "one"), task("marshell/two", "two"), task("other/three", "three")] }));
    put("worktrees/app/one/a.ts", "x");
    for (const args of [[], ["--run"]]) {
      const { code, out } = await move(args);
      expect(code).toBe(0);
      expect(out).toContain(`Tasks left from Marshell: 2, of them 1 with a worktree in the old home. ${cantRemove} Don't delete the old home while you work there.`);
    }
  });

  it("and says so of a task that has only its row left, without a word on worktrees in the old home", async () => {
    put("tasks.json", JSON.stringify({ tasks: [task("marshell/gone", "gone")] }));
    const { out } = await move([]);
    expect(out).toContain(`Tasks left from Marshell: 1. ${cantRemove}\n`);
  });

  it("nothing of tasks when none is the old app's", async () => {
    put("tasks.json", JSON.stringify({ tasks: [{ name: "no branch", path: from }, task("stackade/one", "one")] }));
    const { code, out } = await move([]);
    expect(code).toBe(0);
    expect(out).not.toContain("Tasks left");
  });
});

describe("what it says of folders it leaves alone", () => {
  it("a copy that a stopped run left beside the new home, which can be deleted", async () => {
    put("settings.json", "{}");
    put("browser-profile/Cookies", "x", `${to}-moving-4242`);
    mkdirSync(join(user, ".stackade-moving-notes"));
    for (const args of [[], ["--run"]]) {
      const { code, out } = await move(args);
      expect(code).toBe(0);
      expect(out).toContain(`${to}-moving-4242 is an unfinished copy that a stopped run left. You can delete it.`);
      expect(out).not.toContain("moving-notes");
    }
    expect(read("browser-profile/Cookies", `${to}-moving-4242`)).toBe("x");
  });

  it("the backup of the history, which stays where it is", async () => {
    put("settings.json", JSON.stringify({ history_backup_dir: join(user, "Backups") }));
    const { out } = await move([]);
    expect(out).toContain(`The history's backup stays where it is, in ${join(user, "Backups", "Marshell history")}. StackADE starts a new folder beside it, "StackADE history".`);
  });

  it("and so does one the settings' backup names, when the settings are broken", async () => {
    put("settings.json", "{");
    put("settings.json.bak", JSON.stringify({ history_backup_dir: join(user, "Backups") }));
    expect((await move([])).out).toContain(join(user, "Backups", "Marshell history"));
  });

  it.each(["{}", '{"history_backup_dir":" "}'])("a backup that ran once, when the settings name no folder any more: %s", async (settings) => {
    put("settings.json", settings);
    expect((await move([])).out).not.toContain("backup");
    // The app makes this id with its first backup.
    put("history/install-id", "0123456789abcdef0123456789abcdef");
    const { out } = await move([]);
    expect(out).toContain('A backup of the history was made once. Its folder, "Marshell history", stays where it is.');
    expect(out).toContain('StackADE starts a new folder beside it, "StackADE history", if you choose the same place again.');
  });
});

describe("the closing check", () => {
  const RECORD = "history/archive/claude/a.meta.json";
  /** The record as the copy must hold it, with one thing changed. */
  const recordWith = (was: string, is: string) => (copy: string) => {
    const text = read(RECORD, copy);
    expect(text).toContain(was);
    writeFileSync(join(copy, RECORD), text.replace(was, () => is));
  };

  const layout = (cwd: string, other = "C:\\other") => JSON.stringify({ tabs: [{ cwd }, { cwd: other }] });

  /** A run whose copy is damaged once every file is in it, as a bad disk or a mistake in this script would. */
  async function damaged(damage: (copy: string) => void) {
    put("history/archive/claude/a.jsonl.zst", "the transcript");
    put(RECORD, '{"client":"marshell","name":"marshell","agent":"claude","started_ms":17,"deep":{"client":"terminal"}}');
    put("history/archive/claude/b.meta.json", '{"client":"terminal"}');
    put("layout.json", layout(join(from, "work")));
    put("zz-last.md", "the last file to be copied");
    const copyFile = fs.copyFileSync;
    const spy = vi.spyOn(fs, "copyFileSync").mockImplementation((source, target, mode) => {
      copyFile(source, target, mode);
      if (String(target).endsWith("zz-last.md")) damage(dirname(String(target)));
    });
    try {
      return await move();
    } finally {
      spy.mockRestore();
    }
  }

  it("lets a copy through that nothing happened to", async () => {
    expect((await damaged(() => {})).code).toBe(0);
  });

  it.each<[string, string, (copy: string) => void]>([
    ["a file is missing", "a.jsonl.zst is missing", (copy) => rmSync(join(copy, "history/archive/claude/a.jsonl.zst"))],
    ["there is a file too many", "extra.md is in the copy and should not be", (copy) => put("extra.md", "x", copy)],
    ["a byte changed", "a.jsonl.zst is not right", (copy) => put("history/archive/claude/a.jsonl.zst", "the transcripT", copy)],
    ["a rewritten file has another number", "a.meta.json is not right", recordWith("17", "18")],
    ["a rewritten file has another text", "a.meta.json is not right", recordWith('"claude"', '"codex"')],
    ["a rewritten file has the new name in another place", "a.meta.json is not right", recordWith('"name":"marshell"', '"name":"stackade"')],
    ["another client in a rewritten file became StackADE's", "a.meta.json is not right", recordWith('"terminal"', '"stackade"')],
    ["a client became another than StackADE's", "a.meta.json is not right", recordWith("stackade", "terminal")],
    ["another client became StackADE's", "b.meta.json is not right", (copy) => put("history/archive/claude/b.meta.json", '{"client":"stackade"}', copy)],
    ["a path leads to another folder of the new home", "layout.json is not right", (copy) => put("layout.json", layout(join(to, "wrok")), copy)],
    ["a path leads out of both homes", "layout.json is not right", (copy) => put("layout.json", layout("C:\\work"), copy)],
    ["a path from elsewhere leads into the new home", "layout.json is not right", (copy) => put("layout.json", layout(join(to, "work"), to), copy)],
    ["a path is spelled in another way", "layout.json is not right", (copy) => put("layout.json", layout(`\\\\?\\${join(to, "work")}`), copy)],
    ["a client kept the old name", `don't agree: {"in the app's own tabs":1,"terminal":1} before, {"in the app's own tabs":0,`, recordWith('"client":"stackade"', '"client":"marshell"')],
  ])("stops the move when %s", async (_what, why, damage) => {
    const { code, out } = await damaged(damage);
    expect(out).toContain(why);
    expect(out).not.toContain("Done");
    expect(code).toBe(1);
    expect(readdirSync(user)).toEqual([".marshell"]);
  });

  /** A log of the old home, written at one and the same time whatever it says. */
  const log = (text: string) => utimesSync(put("logs/app.log", text), new Date(1766700000000), new Date(1766700000000));
  it.each<[string, () => void]>([
    ["got a file", () => put("logs/new.log", "x")],
    ["lost a file", () => rmSync(join(from, "logs/app.log"))],
    ["has a file of another size", () => log("longer")],
    ["has a file of the same size, written anew", () => put("logs/app.log", "other")],
  ])("stops the move when the old home %s meanwhile", async (_what, change) => {
    log("lines");
    const { code, out } = await damaged(change);
    expect(out).toMatch(/logs\/\w+\.log changed in the old home while it was copied/);
    expect(code).toBe(1);
    expect(existsSync(to)).toBe(false);
  });

  it("is followed by the files and bytes of both sides", async () => {
    const { out } = await damaged(() => {});
    // `marshell` and `stackade` are equally long, so a record keeps its size, and so does a path.
    expect(out).toContain("history/archive: 3 files and 136 bytes before, 3 files and 136 bytes after");
    expect(out).toMatch(/zz-last\.md: 1 files and 26 bytes before, 1 files and 26 bytes after/);
  });
});

describe("a run that goes wrong", () => {
  it("leaves nothing behind when the old home changes under it", async () => {
    const file = put("settings.json", "{}");
    // The programs are listed after the old home was, so this stands for a write in between.
    const processes = () => {
      writeFileSync(file, '{"onboarded":true}');
      return [];
    };
    const { code, out } = await move(["--run"], { processes });
    expect(code).toBe(1);
    expect(out).toContain("settings.json changed in the old home");
    expect(out).not.toContain("Done");
    expect(readdirSync(user)).toEqual([".marshell"]);
  });

  /** Runs `work` while another program has `file` open and shares it with nobody, or has locked what is in it. */
  async function held(file: string, work: () => Promise<void>, how: "open" | "locked" = "open") {
    const [share, lock] = how === "open" ? ["None", ""] : ["ReadWrite", "$f.Lock(0, 1); "];
    const script = `$f = [IO.File]::Open('${file.replaceAll("'", "''")}', 'Open', 'ReadWrite', '${share}'); ${lock}'held'; [Console]::In.ReadLine() | Out-Null; $f.Close()`;
    const holder = spawn("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", script], { stdio: ["pipe", "pipe", "inherit"] });
    try {
      await new Promise((opened) => holder.stdout.once("data", opened));
      await work();
    } finally {
      holder.stdin.end("\n");
      await new Promise((ended) => holder.once("exit", ended));
    }
  }

  // Why: `held` starts Windows PowerShell, whose cold start on a busy CI runner alone comes near the 5 s default.
  const HELD = { timeout: 30_000 };

  it.skipIf(process.platform !== "win32")("or when a browser page still holds its folder, which it refuses first", HELD, async () => {
    // Why, here and below: a test that overran goes on, and by then `user` is the next test's folder.
    const here = { userHome: user };
    put("settings.json", "{}");
    await held(put("browser-profile/EBWebView/lockfile", ""), async () => {
      const { code, out } = await move(["--run"], here);
      expect(out).toContain("still closing");
      expect(code).toBe(1);
      expect(existsSync(to)).toBe(false);
    });
    expect((await move(["--run"], here)).code).toBe(0);
  });

  it.skipIf(process.platform !== "win32")("says which file another program holds, in a dry run too", HELD, async () => {
    const here = { userHome: user };
    const layout = put("layout.json", "{}");
    const transcript = put("history/archive/claude/a.jsonl.zst", "x");
    const why = (file: string) => `Nothing was changed. Another program has ${file} open. Close it and run this again.`;
    for (const how of ["open", "locked"] as const) {
      await held(layout, async () => {
        for (const args of [[], ["--run"]]) {
          const { code, out } = await move(args, here);
          expect(out).toContain(why(layout));
          expect(code).toBe(1);
        }
      }, how);
    }
    await held(transcript, async () => {
      const { code, out } = await move(["--run"], here);
      expect(out).toContain(why(transcript));
      expect(code).toBe(1);
    });
    expect(readdirSync(user)).toEqual([".marshell"]);
  });

  /** A run in which `call` of the file system fails for `file`. */
  async function failing(call: "readFileSync" | "copyFileSync" | "rmSync", file: string, code: string, over: Over = {}) {
    const real = fs[call] as (...args: unknown[]) => unknown;
    const spy = vi.spyOn(fs, call).mockImplementation(((...args: unknown[]) => {
      if (!String(args[0]).includes(file)) return real(...args);
      throw Object.assign(new Error(`${code}: it failed`), { code, path: args[0] });
    }) as never);
    try {
      return await move(["--run"], over);
    } finally {
      spy.mockRestore();
    }
  }

  it.each(["EPERM", "EACCES"])("says which file it may not read (%s)", async (denied) => {
    const file = put("layout.json", "{}");
    const { code, out } = await failing("readFileSync", "layout.json", denied);
    expect(out).toContain(`Nothing was changed. Access to ${file} is denied. Close any program that uses it and run this again.`);
    expect(code).toBe(1);
  });

  it("tells any other failure as it is, and leaves nothing behind", async () => {
    put("settings.json", "{}");
    const { code, out } = await failing("copyFileSync", "settings.json", "ENOSPC");
    expect(out).toContain("Nothing was changed. ENOSPC: it failed");
    expect(code).toBe(1);
    expect(readdirSync(user)).toEqual([".marshell"]);
  });

  it("names its unfinished copy when that can't be deleted", async () => {
    const file = put("settings.json", "{}");
    const processes = () => {
      writeFileSync(file, '{"onboarded":true}');
      return [];
    };
    const { code, out } = await failing("rmSync", "-moving-", "EBUSY", { processes });
    expect(out).toContain(`${to}-moving-${process.pid} is an unfinished copy that couldn't be deleted. You can delete it.`);
    expect(out).toContain("settings.json changed in the old home");
    expect(code).toBe(1);
  });
});

describe("what it can't be sure of", () => {
  it("a file that isn't UTF-8 is copied as it is, and never written anew", async () => {
    const bytes = Buffer.concat([Buffer.from('{"client":"marshell","cwd":"'), Buffer.from([0xe9]), Buffer.from('"}')]);
    put("history/archive/claude/a.meta.json", bytes);
    const { code, out } = await move();
    expect(code).toBe(0);
    expect(readFileSync(join(to, "history/archive/claude/a.meta.json")).equals(bytes)).toBe(true);
    expect(out).toMatch(/isn't JSON.*\n.*a\.meta\.json/);
  });

  it.skipIf(process.platform !== "win32")("a harness's file on a share that isn't there any more, as a removed distro's, is told and stops nothing", async () => {
    put("managed.json", JSON.stringify({ entries: [{ path: "\\\\localhost\\no-such-share-730$\\.claude\\settings.json" }] }));
    const { code, out } = await move();
    expect(out).toContain("no-such-share-730$");
    expect(out).toContain("couldn't be read");
    expect(code).toBe(0);
  });
});
