import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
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
      const file = join(root, child);
      return { [child]: `${statSync(file).mtimeMs} ${createHash("sha256").update(readFileSync(file)).digest("hex")}` };
    }),
  );
}

type Over = { processes?: () => string[]; env?: Record<string, string> };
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

  it("which tasks still have their worktree in the old home", async () => {
    const task = (name: string) => ({ name, path: join(from, "worktrees", "app", name) });
    put("tasks.json", JSON.stringify({ tasks: [task("one"), task("two")] }));
    put("worktrees/app/one/a.ts", "x");
    expect((await move([])).out).toContain("1 task has its worktree in the old home");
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

  it.skipIf(process.platform !== "win32")("or when a browser page still holds its folder, which it refuses first", async () => {
    put("settings.json", "{}");
    const lock = put("browser-profile/EBWebView/lockfile", "");
    const script = `$f = [IO.File]::Open('${lock.replaceAll("'", "''")}', 'Open', 'ReadWrite', 'None'); 'held'; [Console]::In.ReadLine() | Out-Null; $f.Close()`;
    const holder = spawn("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", script], { stdio: ["pipe", "pipe", "inherit"] });
    try {
      await new Promise((held) => holder.stdout.once("data", held));
      const { code, out } = await move();
      expect(out).toContain("still closing");
      expect(code).toBe(1);
      expect(existsSync(to)).toBe(false);
    } finally {
      holder.stdin.end("\n");
      await new Promise((ended) => holder.once("exit", ended));
    }
    expect((await move()).code).toBe(0);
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
