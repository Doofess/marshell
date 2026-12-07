# ADR 0004: Marshell fully supports a few harnesses and only recognises the rest

- Status: accepted
- Date: 2026-12-06
- Superseded in part by 0005: the `dsh` sentence no longer holds. DeepSeek's `dsh` was dropped on 2026-12-07.

Until 2026-12-06 Marshell had full adapters for five harnesses (Claude Code, Codex CLI, Antigravity, Qwen Code and Copilot CLI) and launched seven more (Cursor, opencode, Amp, Grok, Kimi, Aider and Crush) through manifests with mode flags, Resume and a guessed status. On 2026-12-06 the owner decided that Marshell fully supports only the harnesses they count as the real ones: Claude Code, Codex CLI and Antigravity, with DeepSeek's harness (`dsh`, github.com/deepseek-ai/deepseek-harness) to join them in a slice of its own after 6aa-2b. Copilot CLI, Qwen Code and the seven manifest harnesses become **recognised harnesses** (`GLOSSARY.md`): Marshell detects and labels them with their mark, colour and name, starts them from the launcher (in a WSL distro where they run there), notifies when one stops, and later shows the basic information their own files state in real time. It never hooks them, writes their configuration, reads their history or checks them in the Doctor.

The reason is the cost of breadth. The Copilot CLI and Qwen Code adapters were about 13,000 lines, each harness's changing hooks, transcripts and settings needed research, fixes and live checks every slice, and every slice that touched adapters (6aa-2b's removal of the permission hook among them) paid it five times. A recognised harness keeps the promise in `docs/BRIEF.md` that any other program works with reduced status, while every feature Marshell builds is built equally for the supported harnesses (`AGENTS.md`).

## Considered options

- Keep all five adapters, as the multi-harness design first had it.
- Remove the dropped harnesses entirely, so they run as plain terminals with no mark or name.
- Keep the manifest harnesses' launch options and guessed status.
