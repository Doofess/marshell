---
paths:
  - "src/**/*.ts"
  - "src/**/*.tsx"
  - "src/**/*.css"
---

# Frontend rules

- Every UI change works with the keyboard alone and in forced colors. (AGENTS.md)
- Take colors from the tokens in `src/styles/` (`tokens.css`, `accents.css`). Don't put hex values in a stylesheet. (PLAN.md §Visual system)
- Don't guess status values. Leave an unknown value out of a row or strip; a table or form shows an en dash. (AGENTS.md; PLAN.md §Sidebar rows)
- Use the exact copy from the plan, and the microcopy tone: Title Case for titles, buttons and row phrases (a, an, the, and, or, for, to, of, in, on, at, with stay lowercase unless first); sentence case and subject first for full sentences, a row phrase inside one included ("Stopped: sign-in failed."); harness text as it is; concrete numbers; no "!" or "successfully". A row phrase names the tool, never the command or file. (PLAN.md §Microcopy)
- No boxed outlines: tell cards, buttons and chips apart by fill and tint. `noBoxedOutlines.test.ts` enforces it. (PLAN.md §Visual system)
- The main window shows no scrollbar. Only the terminal conversation and the session list scroll. (PLAN.md §Visual system)
- Use the shared a11y blocks in `src/components/a11y/`. `Announcer` is the only live region, and `SelectedMark` is the only selected-state marker. (PLAN.md §Accessibility safety net)
- A `forced-colors` rule uses system colors only. (PLAN.md §Accessibility safety net)
- The frontend talks only to the core API, never to a CLI directly. (PLAN.md §1)
- Test components through `renderToStaticMarkup`; Vitest runs in node with no DOM. (AGENTS.md)
- On Windows and Linux, Ctrl+V is the terminal's paste, through the browser's own paste event, and never reaches the CLI as ^V; Ctrl+Shift+V does nothing in a terminal. (AGENTS.md, Gotchas)
- Tauri's native file drop is on (`dragDropEnabled`), and on Windows that disables in-page HTML5 drag and drop, so don't build on HTML5 drop events. (AGENTS.md, Gotchas; `src-tauri/tauri.conf.json`)
