import { DiffView } from "../../components/DiffView/DiffView";
import type { ConfigPreview } from "../../generated/ConfigPreview";
import { deletedFiles } from "../../lib/api/agents";
import "./instructionsSheet.css";

/** A preview's changes, for a sheet's body: each changed file's path over its diff, then a line per file the change deletes. */
export function FileDiffs({ preview, prefix }: { preview: ConfigPreview; prefix: string }) {
  const deleted = deletedFiles(preview);
  return (
    <>
      <div className="instructions-sheet__groups">
        {preview.files
          .filter((f) => f.diff !== "")
          .map((f) => (
            <div key={f.path} className="instructions-sheet__group">
              <p className="instructions-sheet__file">
                <code dir="auto">{f.path}</code>
              </p>
              <DiffView diff={f.diff} label={`${prefix} ${f.path}`} />
            </div>
          ))}
      </div>
      {deleted.map((p) => (
        <p key={p} className="instructions-sheet__note">
          Deletes <code dir="auto">{p}</code>.
        </p>
      ))}
    </>
  );
}
