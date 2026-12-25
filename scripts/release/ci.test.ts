import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { runAll } from "./core-tests.mjs";

// What ci.yml's split into jobs promises (#590). The file is read as text: a job runs from its "  <name>:" line to the
// next one. That its commands are marshell-ship's list, and that every core test file is in one share, is checked in
// .claude/hooks/setup-contract.test.mjs.
const lines = readFileSync(new URL("../../.github/workflows/ci.yml", import.meta.url), "utf8").split(/\r?\n/);
const jobsAt = lines.indexOf("jobs:");
const names = lines
  .slice(jobsAt + 1)
  .map((line) => /^  ([a-z][a-z-]*):$/.exec(line)?.[1])
  .filter((name): name is string => name !== undefined);

function job(name: string): string[] {
  const start = lines.indexOf(`  ${name}:`, jobsAt);
  let end = start + 1;
  while (end < lines.length && !/^  [a-z][a-z-]*:$/.test(lines[end])) end++;
  return lines.slice(start, end).map((line) => line.trim());
}

/** Where a job runs a command that contains `text`; the job has to run it. */
function runsAt(name: string, text: string): number {
  const at = job(name).findIndex((line) => /^(- )?run: /.test(line) && line.includes(text));
  expect(at, `${name}: ${text}`).toBeGreaterThan(-1);
  return at;
}

describe("a part of the core's tests", () => {
  it.each([
    ["the first fails", [101, 0], 101],
    ["the second fails", [0, 101], 101],
    // A command ended by a signal has no exit code.
    ["the first is killed", [null, 0], 1],
    ["both pass", [0, 0], 0],
  ])("runs every command and exits with the failure: %s", (_, codes, exit) => {
    const ran: string[][] = [];
    const commands = [["--lib"], ["--doc"]];
    const code = runAll(commands, (args: string[]) => codes[ran.push(args) - 1]);
    expect(ran).toEqual(commands);
    expect(code).toBe(exit);
  });
});

describe("the CI workflow's jobs", () => {
  it("the last job is the required check, and passes only when every other job succeeded", () => {
    const checks = names.slice(0, -1);
    expect(names.at(-1)).toBe("build-test");
    const last = job("build-test");
    expect(last).toContain("name: build-test (windows-latest)");
    expect(last).toContain(`needs: [${checks.join(", ")}]`);
    // Without it a failed job skips this one, and GitHub counts a skipped required check as passed.
    expect(last).toContain("if: always()");
    expect(last).toContain("RESULTS: ${{ join(needs.*.result, ' ') }}");
    expect(last).toContain('test -n "$RESULTS"');
    expect(last).toContain('for result in $RESULTS; do test "$result" = success; done');
    // A step or job that may fail without failing its job would reach the last one as a success.
    expect(lines.join("\n")).not.toContain("continue-on-error");
  });

  it("the generated types are checked after the tests that write them, in their job", () => {
    expect(runsAt("rust", "pnpm check:generated")).toBeGreaterThan(runsAt("rust", "cargo test --workspace"));
  });

  it("the S6 numbers are measured after the build that puts the fetched ConPTY beside them, in its job", () => {
    const build = runsAt("release-build", "pnpm tauri build --no-bundle");
    expect(runsAt("release-build", "s6_raw_conpty_50mb")).toBeGreaterThan(build);
    expect(runsAt("release-build", "s6_throughput_50mb")).toBeGreaterThan(build);
  });

  it("the tests keep their 30-minute limit, inside each job's own", () => {
    for (const [name, command] of [
      ["rust", "cargo test --workspace"],
      ["core-tests", "scripts/release/core-tests.mjs"],
    ]) {
      expect(job(name)[runsAt(name, command) + 1], name).toBe("timeout-minutes: 30");
    }
    for (const name of names) expect(job(name).some((line) => /^timeout-minutes: \d+$/.test(line)), name).toBe(true);
  });
});
