# Chrome DevTools MCP live check (Claude Code setup, branch `claude-tooling`)

- **Date:** 2026-11-28, 19:02 to 19:20 local time.
- **Build:** `claude-tooling` (`ba61bbd4`) under `pnpm tauri dev` on Windows 11 Pro (10.0.26300), with WebView2 and CDP on port 9333.
- **Homes:** started with `live-check.ps1 start`, so `MARSHELL_HOME`, `CLAUDE_CONFIG_DIR`, `MARSHELL_CLAUDE_SETTINGS`, `CODEX_HOME`, `USERPROFILE`, `MARSHELL_DOWNLOADS` and `MARSHELL_DEFAULT_FOLDER` were all scratch. Onboarding was left at its first step.
- **Data:** none seeded.
- **How it was driven:**
  - A headless `claude -p --model sonnet --strict-mcp-config --mcp-config .mcp.json --allowedTools "ToolSearch,mcp__webview__*"` session ran from the worktree, so the project's settings and denies applied.
  - Tools used: `list_pages`, `take_snapshot`, `evaluate_script`, `press_key` (Tab), `emulate` (forced colors), `lighthouse_audit` (snapshot), `take_screenshot` and `list_console_messages`.
  - No desktop input, no clicks, no navigation.
- **The driver:** `chrome-devtools-mcp@1.14.0` with `--browser-url=http://127.0.0.1:9333 --no-usage-statistics --no-performance-crux`, plus the three `CHROME_DEVTOOLS_MCP_NO_*` variables.

## Results

| Check | Result |
| --- | --- |
| The server attaches to WebView2 over `--browser-url` | Pass. Status `connected`, with 30 tools. |
| The app's page is listed | Pass. "1: Marshell (http://localhost:1420/) [selected]". `--experimentalIncludeAllPages` wasn't needed. |
| Denied tools are gone | Pass. `select_page`, `new_page` and `close_page` aren't in the tool list at all, and ToolSearch finds no `select_page`. |
| The accessibility snapshot | Pass. Chromium's tree with uids: "RootWebArea "Marshell"", "button "Marshell menu" expandable haspopup="menu"", "complementary "Sessions and approvals"", "region "Needs you"", "listbox "Sessions"", and the rest. |
| Reading state | Pass. `evaluate_script` returned `{"title":"Marshell","url":"http://localhost:1420/","focused":"H2:"}`. |
| Keys | Pass. After `press_key` Tab, focus was `DIV:Step content`. |
| Forced colors | Pass. Emulated, not a real high-contrast theme. `emulate` with `forcedColors: "active"` made `matchMedia('(forced-colors: active)')` true, and `forcedColors: "auto"` made it false again. |
| axe-core from the checkout | Pass. `evaluate_script` with `sourcePath` `node_modules/axe-core/axe.min.js` and `format: "script"` returned true, and `axe.run` worked; the CSP doesn't block CDP evaluation. |
| Lighthouse | Pass, in `snapshot` mode with a report folder in the scratch folder: Accessibility 100, Best Practices 100, SEO 60, Agentic Browsing 33. |
| Screenshot | Pass. Saved to the scratch folder. |
| Console | Pass. `list_console_messages` (errors and warnings) showed no console messages: no CSP violation and no uncaught error. |
| Real config untouched | Pass. `~/.claude/settings.json` kept its modified time (17:49:48). `stop` ended all 21 recorded processes, and the tree held no agent CLI. |
| The server with the app closed | Pass, in an earlier headless run with port 9333 closed. Status `pending`, and the session started normally; the server connects on its first tool call. |

## Findings

1. **The Doctor button's accessible name doesn't contain its visible text.**
   - axe-core and Lighthouse both report `label-content-name-mismatch` (serious, 1 node) on `button.sidebar__doctor`, whose `aria-label` is "Doctor: no issues". That breaks WCAG 2.5.3 Label in Name: speech-input users say what they see.
   - axe-core also reports `region` (moderate, 1 node).
   - Not fixed; it is product code, outside this branch.
2. **The SEO and agentic-browsing audits don't apply to a desktop app's webview:** `meta-description`, `robots-txt` and `llms-txt` fail. Nothing to fix, so live checks look at the Accessibility and Best Practices scores only.
3. **Resetting emulation:** `emulate` with `forcedColors: "auto"` turns forced colors off again, which the skill now says.
