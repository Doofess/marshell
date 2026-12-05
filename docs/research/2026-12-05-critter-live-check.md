# Critter mark live check (issue #306)

- Date: 2026-12-05, about 22:00 to 22:45 local time.
- Build: `research-critter-live-check` (d185184f, `worktree-agent-a2bf75b54fd40aba4` merged with `main` 39dd89cc) under `pnpm tauri dev` on Windows 11 Pro (10.0.26300).
- Home: a scratch `MARSHELL_HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME` and `MARSHELL_CLAUDE_SETTINGS`, `MARSHELL_LIVE_CHECK=1`, CDP on port 9333. Onboarding was walked with every "Skip: use limited status", so no hooks were installed anywhere.
- Data: one scratch Claude Code session (`critter-a`) made through `sessions.create` in the page, in the scratch `proj` folder. Claude stops at its login, so it never worked by itself. Working was driven through the app's own hook route: a `UserPromptSubmit` event (Working, "Thinking") and a `Stop` event (Done) POSTed to `/v1/hook` from a scratch pwsh tab the page started, with the page's own endpoint (the webview's fetch is blocked by CORS on the `x-marshell-*` headers, so the POST had to come from a process). No credential file and no `endpoint.json` was read.
- How it was driven: `evaluate_script`, `take_snapshot`, element screenshots at device scale 4 to 8 (`emulate` viewport), `emulate` for reduced motion and forced colors, Web Animations pausing to capture two walk phases. No real input, no window focus. The screenshots were kept in a scratch folder (`<scratch>\lc-306\`), not in the repo; the file names below refer to them. They predate the eye-hole fix in abebb85d.
- Hashes before and after, unchanged: `~/.claude/settings.json` 8c25d8ee95e3...9b5c, `~/.codex/config.toml` 2276b32211bb...60aa; `~/.claude/settings.json` mtime 10:38:05 before and after; `~/.claude/projects` and `sessions` gained nothing; `agy --version` 1.5.25 before and after.

## Results

| Check | Result |
| --- | --- |
| At rest, the critter at every size it is used | Pass, for every place reachable. Drawn as the critter (torso, arms, two eye holes, four legs, crisp edges) at 20 px in onboarding Detected (`shot-01-onboarding-20px-x6.png`) and Settings > Agents (`shot-13-settings-agents-20px-x4.png`); 16 px in the sidebar row (`shot-14-row-rest-x8.png`), the header (`shot-09-header-x4.png`), the palette (`shot-11-palette-x4.jpeg`) and the launcher's agent list; 16 px in the rail (`shot-08-rail-working-x4.png`); 12 px in the launcher's chip (`shot-03-launcher-x2.png`, `shot-10-launcher-list-x4.jpeg`) and the Departures board (`shot-12-departures-x4.jpeg`). At 16 px the legs are 1.2 px wide and the eye holes read as thin slits, but the shape reads as the critter. Not reached: History (no conversations in the scratch home, so no row), Doctor (no Claude mark in its no-issues state), the tray menu (native, left to the lead), the side pane and composer marks (not opened), and a DeepSeek preset row (Marshell refuses to start it without `DEEPSEEK_API_KEY`; its launcher entry keeps DeepSeek's own whale, so the preset path is covered only by the unit tests). |
| Walking while Working | Pass, through the hook route, not a real Claude turn. The row read "Thinking. Claude, Working." and `data-working` was set. Five animations ran on the mark: `mark-walk-body` (body), `mark-walk-a` (legs a) and `mark-walk-b` (legs b), 2000 ms loop, stepped. Sampled transforms: the body moves 0 and 1.4 px (one cell) down; leg pair a and pair b lift 1.4 px in alternation. Two phases captured at 8x: `shot-05-row-working-t0.png` and `shot-06-row-working-t1000.png` (different legs raised). After the `Stop` event the mark had `data-working` unset and no animation (`shot-14-row-rest-x8.png`). |
| Reduced motion | Pass. With `prefers-reduced-motion: reduce` emulated, the Working mark had 0 animations and every part's transform was `none`. With `data-motion="reduce"` set on `:root` (emulation off), animations went from 5 to 0, and back to 5 when it was restored. |
| Forced colors | Partly shown. With `forcedColors: active` the media query matched and the mark stayed drawn (`shot-07-row-forced-colors.png`). The emulation did not substitute system colours (computed colour stayed the brand colour), and `AgentMark.css` has no `forced-colors` rule of its own, so "draws in the system colour" rests on the browser forcing `currentColor`. Emulated, not a real high-contrast theme: needs the owner to confirm with Windows contrast themes. |
| Colour from `--brand-claude-mark` | Pass. `.agent-mark[data-agent="claude"]` sets `--agent-mark: var(--brand-claude-mark)`; the token is `light-dark(oklch(58% 0.14 41), oklch(68% 0.135 40))`, and the mark's computed fill and colour were `oklch(0.68 0.135 40)` in the dark theme. That is about #D77757, the issue's colour, in dark. |
| Console | Four errors, all from this check's own probes: one CORS refusal (the webview's fetch to `/v1/hook` with custom headers), its `ERR_FAILED`, the 400 for the DeepSeek preset ("Set DEEPSEEK_API_KEY"), and one early 404 for a resource (not traced). No CSP violation. |

## Against the reference

Measured from the path in `agents.ts` (1.4-unit cells on the 24-unit view box), against the issue's pixel measurements (cells about 3.5 px):

- Body 13 cells wide (ref 44 px, about 12.6), arms 17 cells (ref 58 px, about 16.6): match.
- Legs at cells 0, 2, 10 and 12 of the body (ref x offsets 0, 7, 35, 42 px: 0, 2, 10, 12): match. Legs 1 cell wide and 2 tall (ref 3 px by 7 px): match.
- Arms 2 cells tall, 5 cells below the top (ref y 22 to 29, 17 px below the top): match.
- Eye holes: 1 cell wide, starting 2 cells below the top (ref 3 px wide, 8 px tall: about 2.3 cells, starting 8 px, about 2.3 cells, below the top). As checked, they were 3 cells tall, one cell taller than the reference's, and read as long slits at 20 px. Commit abebb85d cut them to 2 cells, which matches; the screenshots predate that fix.

## Render check on 19634146

The critter as shipped (the `crispEdges` rule from the round-1 review) was rendered over CDP at 12, 16 and 20 px, at device scale 1 and 1.25.

- Both eye holes and all four legs were visible in every crop.
- 12 and 16 px at scale 1 were soft but complete; 20 px was crisp.
- A walking frame at 12 px, scale 1.25, showed the body, both eyes, and two legs on the ground with the other pair lifted.

The contact sheet was not kept in the repo.

## Findings

1. **Forced colors is not provable by emulation.** The mark has no `forced-colors` rule and the emulation does not recolour it. Confirm with a real high-contrast theme, with the owner.
2. **Eye holes were about one cell taller than the reference.** See above. Fixed in abebb85d: the eyes are 2 cells tall now. The screenshots predate the fix and were not retaken.
3. **A hook-route POST cannot come from the webview** (CORS, custom headers): a limit of the check, not of the feature.
