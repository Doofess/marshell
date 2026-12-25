import { describe, expect, it, vi } from "vitest";
import { goneChecker } from "./goneFiles";

const asker = (gone: ReadonlySet<string>) => vi.fn(async (path: string) => gone.has(path));
const numbered = (n: number) => Array.from({ length: n }, (_, i) => `/f${i}`);

describe("goneChecker", () => {
  it("answers with the files known to be gone", async () => {
    const check = goneChecker(asker(new Set(["/b"])));
    expect(await check(["/a", "/b", "/c"])).toEqual(new Set(["/b"]));
  });

  it("never asks about a path on a share, WSL's included, so it stays listed", async () => {
    const ask = vi.fn(async (_path: string) => true);
    const check = goneChecker(ask);
    const shares = ["\\\\server\\share\\a.md", "\\\\wsl.localhost\\Ubuntu\\home\\a.md", "//wsl$/Ubuntu/a.md"];
    expect(await check([...shares, "C:\\a.md"])).toEqual(new Set(["C:\\a.md"]));
    expect(ask.mock.calls.map((c) => c[0])).toEqual(["C:\\a.md"]);
  });

  it("a file that can't be checked stays listed", async () => {
    const check = goneChecker(async () => {
      throw new Error("refused");
    });
    expect(await check(["/a"])).toEqual(new Set());
  });

  it("a file that comes back is listed again", async () => {
    const gone = new Set(["/a"]);
    const check = goneChecker(asker(gone));
    expect(await check(["/a", "/b"])).toEqual(new Set(["/a"]));
    gone.clear();
    expect(await check(["/a", "/b"])).toEqual(new Set());
  });

  it("keeps what it knows about files this check didn't ask about", async () => {
    const check = goneChecker(asker(new Set(["/a"])));
    await check(["/a"]);
    expect(await check(["/other"])).toEqual(new Set(["/a"]));
  });

  it("gives the same set when nothing changed", async () => {
    const check = goneChecker(asker(new Set(["/a"])));
    const first = await check(["/a", "/b"]);
    expect(await check(["/a", "/b"])).toBe(first);
  });

  it("goes on past the gone ones until ten are there, and no further", async () => {
    const ask = asker(new Set(["/f0", "/f1", "/f2"]));
    const check = goneChecker(ask);
    expect(await check(numbered(200))).toEqual(new Set(["/f0", "/f1", "/f2"]));
    expect(ask.mock.calls.map((c) => c[0])).toEqual(numbered(13));
  });

  it("asks at most four at a time", async () => {
    let now = 0;
    let most = 0;
    const check = goneChecker(async () => {
      most = Math.max(most, ++now);
      await Promise.resolve();
      now--;
      return false;
    });
    await check(numbered(10));
    expect(most).toBe(4);
  });

  it("a newer check supersedes one still running, and a path still being asked about isn't asked again", async () => {
    const answers: ((gone: boolean) => void)[] = [];
    const ask = vi.fn(() => new Promise<boolean>((resolve) => answers.push(resolve)));
    const check = goneChecker(ask);
    const older = check(["/a"]);
    const newer = check(["/a"]);
    expect(ask).toHaveBeenCalledTimes(1);
    answers[0]!(true);
    expect(await older).toBeNull();
    expect(await newer).toEqual(new Set(["/a"]));
  });
});
