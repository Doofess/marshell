import type { ConfigPreview } from "../../generated/ConfigPreview";
import type { FilePreview } from "../../generated/FilePreview";
import { unifiedDiff } from "../../lib/diff";

const RULE = "C:\\dev\\app\\.claude\\rules\\marshell-style.md";
const AGENTS = "/home/dev/app/AGENTS.md";

/** One file of a preview: a change to it, or its delete. */
export const copyPreview = (path: string, diff: string, deleted = false): FilePreview => ({
  path,
  scope: "project",
  applies: "newSessions",
  before_hash: "aaaa",
  after_hash: deleted ? undefined : "bbbb",
  diff,
  status: { kind: "changes" },
});

/** Review with two copies of one doc out of date. */
export const COPIES_PREVIEW: ConfigPreview = {
  changeset_id: "cs-copies",
  title: "Update the copies",
  reason: "Two copies of the doc style are out of date.",
  files: [copyPreview(RULE, unifiedDiff(RULE, "Be brief.\n", "Be brief.\nUse plain words.\n", 1)), copyPreview(AGENTS, unifiedDiff(AGENTS, "# app\n\nBe brief.\n", "# app\n\nBe brief.\nUse plain words.\n", 1))],
  stale: false,
  can_apply: true,
  snapshots_dir: "~/.marshell/snapshots/",
};
