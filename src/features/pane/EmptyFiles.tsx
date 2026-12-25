import { useLayoutEffect, useRef } from "react";
import { rowAfter } from "../../components/ContextMenu/menuKeys";
import { splitPath } from "../preview/kinds";
import { EmptyList, EmptyPanel, FolderIcon, FolderOpenIcon, SearchIcon } from "./EmptyPanel";

/** The Files panel with no tabs: the two ways to open a file, then the project's recent files. */
export function EmptyFiles({ recent, onOpenFile, onBrowse, onRecent }: { recent: readonly string[]; onOpenFile(): void; onBrowse(): void; onRecent(path: string): void }) {
  // A recent file found gone takes its row with it. Where that row had the keys they go to the next one, else to "Go to file…".
  const held = useRef<{ path: string; panel: Element | null } | null>(null);
  const shown = useRef(recent);
  useLayoutEffect(() => {
    const before = shown.current;
    shown.current = recent;
    const row = held.current;
    // The keys are on the page's body only when their row left the list; anywhere else, they stay there.
    if (!row || recent.includes(row.path) || document.activeElement !== document.body) return;
    held.current = null;
    const next = rowAfter(before, recent, row.path);
    const to = next === null ? row.panel?.querySelector(".empty-panel__button--primary") : row.panel?.querySelectorAll(".empty-panel__row")[recent.indexOf(next)];
    (to as HTMLElement | null | undefined)?.focus();
  });
  return (
    <EmptyPanel
      icon={FolderIcon}
      fitKey={recent.length}
      title="No files open"
      line="Open a file from this project, or drop one here."
      actions={[
        { label: "Go to file…", icon: SearchIcon, onClick: onOpenFile },
        { label: "Browse…", icon: FolderOpenIcon, onClick: onBrowse },
      ]}
    >
      {recent.length > 0 && (
        <EmptyList heading="Recent in this project">
          {recent.map((path) => {
            const { name, folder } = splitPath(path);
            return (
              <li key={path}>
                <button
                  type="button"
                  className="empty-panel__row"
                  title={path}
                  onClick={() => onRecent(path)}
                  onFocus={(e) => {
                    held.current = { path, panel: e.currentTarget.closest(".empty-panel") };
                  }}
                  // The window losing the focus blurs the row too, and the row still has the keys then.
                  onBlur={(e) => {
                    if (document.activeElement !== e.currentTarget) held.current = null;
                  }}
                >
                  <span className="empty-panel__name">{name}</span>
                  {folder && <span className="empty-panel__folder">{folder}</span>}
                </button>
              </li>
            );
          })}
        </EmptyList>
      )}
    </EmptyPanel>
  );
}
