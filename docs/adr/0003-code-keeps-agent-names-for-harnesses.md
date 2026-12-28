# ADR 0003: The code keeps its agent names for harnesses

- Status: accepted
- Date: 2026-12-06

On 2026-12-06 the owner decided that a coding-agent program StackADE runs, such as Claude Code, Codex CLI or Antigravity, is a **harness** (`GLOSSARY.md`), replacing "agent CLI". The docs, the agent instructions and every string on screen say "harness". The code keeps "agent": about 6,300 uses in Rust and 4,300 in TypeScript, the fourteen `/v1/agents` routes, the protocol's `agent` fields, the `x-stackade-agent` header and the hook bridge's `--agent` flag. Those are contracts that the bridge entries already installed in users' harness configurations, the `stade` CLI and the StackADE skill depend on, and a rename would break them for no gain anyone using StackADE can see. New code may say "harness"; existing agent names are not renamed in passing. This follows ADR 0002, which kept "session" and "tab" in the code for terminals.

## Considered options

- Docs only, with the screens keeping their current words.
- A rename everywhere, types, routes and protocol fields included.
