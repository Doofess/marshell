import { describe, expect, it } from "vitest";
import type { SessionInfo } from "../../generated/SessionInfo";
import type { Task } from "../../generated/Task";
import { samePath, taskOf } from "./taskOf";

const task = (id: string, path: string): Task => ({ id, name: id, branch: `marshell/${id}`, base_branch: "main", repo_root: "C:\\dev\\app", path, created_ms: 1, folder_missing: false });
const session = (cwd: string) => ({ tab_id: "t1", name: "one", agent: null, profile_id: "p", cwd, project: "C:\\dev\\app" }) as unknown as SessionInfo;

const TASKS = [task("a", "C:\\Users\\Home Office\\.marshell\\worktrees\\app\\x"), task("b", "C:\\Users\\Home Office\\.marshell\\worktrees\\app\\x-2")];

describe("taskOf", () => {
  it("matches a trailing separator on the session's folder", () => {
    expect(taskOf(session("C:\\Users\\Home Office\\.marshell\\worktrees\\app\\x\\"), TASKS)?.id).toBe("a");
  });
  it("ignores case on a Windows path", () => {
    expect(taskOf(session("c:\\users\\home office\\.MARSHELL\\worktrees\\app\\X"), TASKS)?.id).toBe("a");
  });
  it("treats / and \\ as the same separator", () => {
    expect(taskOf(session("C:/Users/Home Office/.marshell/worktrees/app/x-2/"), TASKS)?.id).toBe("b");
  });
  it("matches a folder inside the task", () => {
    expect(taskOf(session("C:\\Users\\Home Office\\.marshell\\worktrees\\app\\x\\src"), TASKS)?.id).toBe("a");
    expect(taskOf(session("C:\\Users\\Home Office\\.marshell\\worktrees\\app\\x-2\\src\\lib"), TASKS)?.id).toBe("b");
  });
  it("does not match a sibling whose name starts the same, or the folder above", () => {
    expect(taskOf(session("C:\\Users\\Home Office\\.marshell\\worktrees\\app\\x-3"), TASKS)).toBeUndefined();
    expect(taskOf(session("C:\\Users\\Home Office\\.marshell\\worktrees\\app\\x-3\\src"), TASKS)).toBeUndefined();
    expect(taskOf(session("C:\\Users\\Home Office\\.marshell\\worktrees\\app"), TASKS)).toBeUndefined();
  });
  it("takes the deeper task where one task's folder is inside another's, in either order", () => {
    const outer = TASKS[0]!;
    const inner = task("c", `${outer.path}\\nested`);
    for (const tasks of [[outer, inner], [inner, outer]]) {
      expect(taskOf(session(`${inner.path}\\src`), tasks)?.id).toBe("c");
      expect(taskOf(session(inner.path), tasks)?.id).toBe("c");
      expect(taskOf(session(`${outer.path}\\other`), tasks)?.id).toBe("a");
    }
  });
  it("finds nothing for no tasks", () => {
    expect(taskOf(session("C:\\dev\\app"), [])).toBeUndefined();
  });
});

describe("taskOf follows the current directory", () => {
  const X = "C:\\Users\\Home Office\\.marshell\\worktrees\\app\\x";
  const at = (cwd: string, patch: Partial<SessionInfo>) => ({ ...session(cwd), ...patch }) as SessionInfo;
  it("is the task once the shell has changed into its folder", () => {
    expect(taskOf(at("C:\\dev\\app", { current_dir: X }), TASKS)?.id).toBe("a");
  });
  it("is no task once the shell has left its folder, though it started there", () => {
    expect(taskOf(at(X, { current_dir: "C:\\dev\\app" }), TASKS)).toBeUndefined();
  });
  it("is the task's tab after moving into a folder inside it", () => {
    expect(taskOf(at(X, { current_dir: `${X}\\src` }), TASKS)?.id).toBe("a");
  });
  it("reads the launch folder while the core reports no directory", () => {
    expect(taskOf(at(X, {}), TASKS)?.id).toBe("a");
    expect(taskOf(at(X, { current_dir: "" }), TASKS)?.id).toBe("a");
  });
  it("reads a Git Bash or WSL shell's POSIX path as the Windows folder it is", () => {
    expect(taskOf(at("C:\\dev\\app", { current_dir: "/c/Users/Home Office/.marshell/worktrees/app/x" }), TASKS)?.id).toBe("a");
    expect(taskOf(at("C:\\dev\\app", { current_dir: "/mnt/c/Users/Home Office/.marshell/worktrees/app/x-2/" }), TASKS)?.id).toBe("b");
    expect(taskOf(at(X, { current_dir: "/home/me" }), TASKS)).toBeUndefined();
  });
  it.each([
    ["another case", "c:\\users\\home office\\.MARSHELL\\worktrees\\app\\X\\SRC"],
    ["forward slashes", "C:/Users/Home Office/.marshell/worktrees/app/x/src/lib"],
    ["a trailing separator", `${X}\\src\\`],
    ["Git Bash's form", "/c/Users/Home Office/.marshell/worktrees/app/x/src"],
    ["WSL's form, with a trailing separator", "/mnt/c/Users/Home Office/.marshell/worktrees/app/x/src/"],
  ])("takes a folder inside the task in %s", (_, current_dir) => {
    expect(taskOf(at("C:\\dev\\app", { current_dir }), TASKS)?.id).toBe("a");
  });
  it("keeps a sibling with the same prefix apart in a Git Bash shell's form", () => {
    expect(taskOf(at(X, { current_dir: "/c/Users/Home Office/.marshell/worktrees/app/x-2/src" }), TASKS)?.id).toBe("b");
    expect(taskOf(at(X, { current_dir: "/c/Users/Home Office/.marshell/worktrees/app/x-3/src" }), TASKS)).toBeUndefined();
  });
  it("takes a folder inside a task on a path that is not a Windows path, case and all", () => {
    const posix = [task("p", "/home/me/.marshell/worktrees/app/x/")];
    expect(taskOf(at("/home/me", { current_dir: "/home/me/.marshell/worktrees/app/x/src" }), posix)?.id).toBe("p");
    expect(taskOf(at("/home/me", { current_dir: "/home/me/.marshell/worktrees/app/X/src" }), posix)).toBeUndefined();
  });
  it("is no task while the tab is on another machine over SSH", () => {
    expect(taskOf(at(X, { ssh: { target: { user: "me", host: "box" } } }), TASKS)).toBeUndefined();
    expect(taskOf(at(X, { current_dir: `${X}\\src`, ssh: { target: { user: "me", host: "box" } } }), TASKS)).toBeUndefined();
  });
});

describe("samePath", () => {
  it("keeps a root as a root", () => {
    expect(samePath("C:\\", "C:/")).toBe(true);
    expect(samePath("C:\\", "C:\\dev")).toBe(false);
    expect(samePath("/", "/")).toBe(true);
  });
  it("is case-sensitive for a path that is not a Windows path", () => {
    expect(samePath("/home/a/App", "/home/a/app")).toBe(false);
    expect(samePath("/home/a/app/", "/home/a/app")).toBe(true);
  });
});
