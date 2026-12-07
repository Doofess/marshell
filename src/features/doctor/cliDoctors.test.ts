import { describe, expect, it } from "vitest";
import { cliDoneAnnouncement, cliFinishedSince, cliLine } from "./cliDoctors";
import type { DoctorItem, DoctorReport } from "./types";

const item = (id: string, group: DoctorItem["group"]): DoctorItem => ({ id, agent: "codex", group, title: id, detail: "", fixable: false, open_agents: false });
const report = (items: DoctorItem[]): DoctorReport => ({ checked_at_ms: 0, duration_ms: 0, items });
const TAIL = "Codex's doctor contacts OpenAI.";

describe("cliLine", () => {
  it("says the harness doctors haven't run before a run", () => {
    expect(cliLine(undefined, 5_000)).toBe(`Harness doctors haven't run. ${TAIL}`);
  });
  it("counts seconds under a minute", () => {
    expect(cliLine(1_000, 13_000)).toBe(`Harness doctors ran 12 s ago. ${TAIL}`);
  });
  it("counts whole minutes, rounded down, from 60 s", () => {
    expect(cliLine(0, 125_000)).toBe(`Harness doctors ran 2 min ago. ${TAIL}`);
    expect(cliLine(0, 60_000)).toBe(`Harness doctors ran 1 min ago. ${TAIL}`);
  });
});

describe("cliDoneAnnouncement", () => {
  it("finds nothing when no Broken or Waste cli item exists", () => {
    expect(cliDoneAnnouncement(report([]))).toBe("The harness doctors found nothing.");
    expect(cliDoneAnnouncement(report([item("cli.codex.x", "info"), item("hooks.claude", "broken")]))).toBe("The harness doctors found nothing.");
  });
  it("counts one issue", () => {
    expect(cliDoneAnnouncement(report([item("cli.codex.x", "broken"), item("cli.claude.y", "info")]))).toBe("The harness doctors found 1 issue.");
  });
  it("counts Broken and Waste cli items", () => {
    expect(cliDoneAnnouncement(report([item("cli.a", "broken"), item("cli.b", "waste"), item("cli.c", "broken"), item("cli.d", "info"), item("hooks.x", "waste")]))).toBe("The harness doctors found 3 issues.");
  });
});

// Found in the 7b final review: the button cleared only on a seen `cli_running` true-to-false frame, and the summary
// socket can skip a quick run's frames, so "Running CLI doctors…" stuck. The report decides instead.
describe("cliFinishedSince", () => {
  it("is false until the report carries a CLI run newer than the one before the click", () => {
    expect(cliFinishedSince(undefined, undefined)).toBe(false);
    expect(cliFinishedSince(5_000, 5_000)).toBe(false);
    expect(cliFinishedSince(5_000, 4_000)).toBe(false);
  });
  it("is true once the report's CLI run is newer, or is the first one", () => {
    expect(cliFinishedSince(5_000, 5_001)).toBe(true);
    expect(cliFinishedSince(undefined, 1)).toBe(true);
  });
});
