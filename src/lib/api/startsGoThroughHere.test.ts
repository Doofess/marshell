import { readFileSync, readdirSync } from "node:fs";
import { describe, expect, it } from "vitest";

/**
 * Every start sends the background its terminal is drawn with (#344). This folder's wrappers make the key required, so
 * `pnpm build` fails a new start that forgets it; that holds only while nothing else in the app calls a start itself.
 */
const src = new URL("../../", import.meta.url);
const sources = (readdirSync(src, { recursive: true }) as string[])
  .map((f) => f.replaceAll("\\", "/"))
  .filter((f) => /\.tsx?$/.test(f) && !/\.(test|stories)\.tsx?$/.test(f) && !/^(generated|test|lib\/api)\//.test(f));

/**
 * A route that starts a terminal, or the window's own command for one, written out as a call would write it. The command
 * counts as any callee's first argument, since `invoke` is passed about (`(ask ?? invoke)("elevated_reopen", …)`).
 */
const START = /\(\s*["'`]elevated_(?:create|restart|resume|reopen)\b|\b(?:api|coreFetch)(?:<[^>]*>)?\([^)]*["'`]\/v1\/(?:sessions(?:["'`]|\/reopen|[^"'`]*\/(?:resume|restart)["'`])|history\/[^"'`]*\/(?:resume|fork)["'`]|shell-panel["'`]|scripts\/run)/;

describe("a start of a terminal goes through lib/api", () => {
  it("the pattern catches each way of starting one", () => {
    for (const line of [
      `invoke("elevated_create", { req })`,
      `invoke<CreateSessionResponse>("elevated_reopen", { tabId })`,
      `await (this.deps.ask ?? invoke)("elevated_reopen", { tabId: null })`,
      `ask("elevated_restart", { tabId, req })`,
      `api(ep, "POST", "/v1/sessions", req)`,
      `api<CreateSessionResponse>(ep, "POST", "/v1/sessions/reopen")`,
      "api(ep, \"POST\", `/v1/sessions/${id}/resume`, size)",
      "api(ep, \"POST\", `/v1/history/${agent}/${id}/fork`, size)",
      `api(ep, "POST", "/v1/shell-panel", { cwd })`,
      `api(ep, "POST", "/v1/scripts/run", req)`,
    ])
      expect(line).toMatch(START);
  });

  it("and nothing outside it matches", () => {
    expect(sources.length).toBeGreaterThan(100);
    expect(sources.filter((f) => START.test(readFileSync(new URL(f, src), "utf8")))).toEqual([]);
  });
});
