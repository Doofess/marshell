# ADR 0005: A recognised harness needs an official install of a CLI with a terminal UI

- Status: accepted
- Date: 2026-12-07
- Supersedes in part: ADR 0004, its sentence that DeepSeek's `dsh` joins the supported harnesses

On 2026-12-07 the owner dropped DeepSeek's `dsh` (#351, closed `wontfix`). In their words it "doesn't have an official cli and everything there seems too clunky to integrate with Marshell". Its terminal UI is third party, and you have to set it up yourself. Marshell now supports three harnesses (Claude Code, Codex CLI and Antigravity) and no fourth is planned.

The rule that comes with it:

> Marshell recognises a harness only if its vendor offers an official install of a CLI that starts a terminal UI. A terminal UI from a third party, or one you have to set up yourself, doesn't count.

The Claude Code DeepSeek preset (`crates/core/src/agents/presets.rs`) stays, with its mark and colour. It starts Claude Code's own terminal UI, so it is a way to start Claude Code, not a harness. How to integrate it properly is still open with the owner.

The rest of ADR 0004 stands, including the nine recognised harnesses. The rule is for the harnesses Marshell adds from here on.

## Considered options

- Keep `dsh` as a fourth supported harness, as ADR 0004 had it.
- Recognise `dsh` as a harness with no adapter.
- Keep the rule unwritten and decide each harness as it comes.
