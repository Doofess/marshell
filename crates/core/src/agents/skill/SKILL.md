---
name: marshell
description: "Use inside a Marshell terminal (MARSHELL_TAB_ID is set) when the person asks to list, start, message or bring forward Marshell terminals, to hand work to another harness in a new Marshell terminal, or to show a web page or a file in the side pane."
---

# Marshell

Marshell is the desktop app this terminal runs in. Its `marshell` command lists, starts, fills and focuses the app's terminals, and opens tabs in the side pane. It is on this terminal's PATH.

Use it only when `MARSHELL_TAB_ID` is set. Without it you are not inside Marshell: say so and stop. Your own terminal's id is `MARSHELL_TERMINAL_ID`.

## Finding a terminal

The person names a terminal by its project and its name, as Marshell shows it: "billing · claude" is the terminal named `claude` whose `project` folder is named `billing`. Find it in `marshell list --json` and use its `id`, such as `t3fa91c02b7de`, in the commands below. Two terminals can have the same name: when more than one matches, or none does, ask the person which one they mean. Tell the person about a terminal by its project and name, not by its id, which Marshell doesn't show.

## Commands

- `marshell list --json`: the open terminals as JSON, each with `id` and `tab_id` (the same id), `name`, `agent`, `state` (`running`, `ended` or `exited`), `cwd`, `project` (the project's folder), `mode` and `elevated` (true when the terminal runs as administrator). Read this, not the plain table.
- `marshell send <terminal> "<text>"`: puts the text on that terminal's prompt line. Marshell never presses Enter: the person reads it and sends it. `<terminal>` is a terminal's id, such as `t3fa91c02b7de`. The text is one line, at most 4000 characters.
- `marshell new --agent <agent> [--cwd <folder>] [--prompt "<text>"] [--mode <mode>] [--name <name>]`: starts a terminal. `<agent>` is an agent id such as `claude`, `codex` or `antigravity`. `--prompt` fills the new terminal's prompt line once the agent is ready, without pressing Enter. `<mode>` is `manual`, `plan`, `auto-edit`, `full-auto`, `bypass` or `dont-ask`.
- `marshell focus <terminal>`: brings Marshell's window to that terminal.
- `marshell open <address or file>...`: opens each as a tab in the side pane of your own terminal, in the background. The person sees a mark on the tab and selects it when they want to. An address starts with `http://` or `https://`; anything else is a file path. `--terminal <terminal>` names another terminal.

## Rules

- Send only to a terminal the person named, or one you started for them. Never send to your own terminal.
- Don't start a terminal in `bypass`, `dont-ask` or `full-auto` mode unless the person asked for that mode.
- Open only what the person asked to see, or a page or file you made for them. Don't open the same thing again and again.
- Don't pass `--start`. If the command says "Marshell isn't running.", tell the person.
- When `send`, `new` or `open` refuses, tell the person what it said, naming the terminal by its project and name, and don't retry:
  - "is waiting for an answer": that terminal shows a question or a permission request.
  - "has ended": that terminal can't take text.
  - "wasn't ready within 30 s": the prompt line wasn't filled.
  - "Ask the person to paste it.": Marshell won't type into that terminal's harness, and `send` copies the text to the clipboard instead only when a person runs it, never for you. Give the person the text to paste into that terminal themselves.
  - "already has 32 tabs": tell the person, and don't close tabs for them.
