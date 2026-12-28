# StackADE

StackADE is a terminal: a desktop app that runs and watches tabs, for AI harnesses and for any other program, grouped by project.

Until #397, the app's screen and `docs/PLAN.md` keep "terminal" and "History", new on-screen copy matches them, and a review doesn't flag those words (ADR 0006).

## Language

### The product

**StackADE**:
This app: an Agentic Development Environment (ADE). In writing, "a StackADE" and "an ADE". Folders, packages and the StackADE skill's own name are spelled `stackade`.
_Avoid_: Stackade on screen, Marshell (the name until #722)

**`stade`**:
StackADE's command, as in `stade list`. Short for the name.
_Avoid_: `stackade` as the command, `ade`, `stk`

### Projects and tabs

**Project**:
A Project is the workspace boundary—typically a directory or Git repository root—that defines the agent's local scope, configuration hierarchy, permissions, and persistent state. A repository's worktrees belong to its project.
_Avoid_: workspace, repo

**Worktree**:
A Worktree (short for working tree) is an isolated directory workspace containing a live, editable copy of a project's files where an agent or developer performs changes, builds, and tests independently from other workspaces. Git project or not.

**Terminal**:
The window that shows text and takes your keystrokes, such as Windows Terminal, ConEmu or Cmder. StackADE is a terminal. A terminal is the program, not what runs inside it: those are a shell, a harness or another program, each in a tab.
_Avoid_: shell, session, tab

**Shell**:
A command-line program that runs in a terminal: sh, bash, zsh, fish, dash, ksh, cmd, Windows PowerShell (`powershell.exe`) and pwsh.
_Avoid_: terminal

**Tab**:
Each item in StackADE's list: one shell, harness or other program running, with its own screen, status and tab id. The code already says tab (`tab_id`, `docs/adr/0002-code-keeps-session-and-tab-names.md`), and Windows Terminal, ConEmu and Cmder call these tabs too. Not the side pane's tabs (see Panel tab).
_Avoid_: terminal, session, pane

**Tab id**:
A tab's permanent identifier: never reused, kept across restarts, and never shown in the app.
_Avoid_: terminal id, session number

**Tab label**:
The name a tab is shown by: its project and its own name, as in "billing · claude".
_Avoid_: terminal label

**Shell tab**:
Any tab that isn't running a harness, whether a bare shell or another program such as `npm run dev` or `ssh`. Its opposite is a session tab.
_Avoid_: plain terminal, manual CLI, plain shell

**Session tab**:
Any tab running a supported or recognised harness. Its opposite is a shell tab.
_Avoid_: harness tab, agent tab

**Command**:
One line a shell runs in a shell tab, from the Enter that starts it to the shell's next prompt. Not a harness's tool call.

**Launch directory**:
The directory a tab opened in. It never changes.
_Avoid_: start folder, launch folder

**Current directory**:
The directory a tab is in now, as its shell or its harness last reported. It starts as the launch directory and moves when the person changes directory.
_Avoid_: working folder, cwd

**Session**:
A single, continuous run or working instance of an AI agent that tracks its conversation, state, tool calls, and results across multiple steps or user turns. One at a time per tab that runs a harness. Resume session continues one, and session history lists them. In short: an AI agent, plus its tab and its harness.

**Session history**:
The feature that lists a harness's past sessions, which StackADE reads for each supported harness, and lets you open, resume or fork one. The page's title says "History" until #397 (ADR 0006).
_Avoid_: History

**Conversation**:
The content within a session: its turns, in order. Not another word for a session. The code keeps `Conversation` and `ConversationView` (ADR 0006); only the history UI's copy, which calls a whole past session a conversation, changes in #397.
_Avoid_: session (for its content)

### Harnesses and agents

**CLI**:
A command-line interface tool built by an external developer, vendor, or community rather than the creator of your operating system or the target platform/service you are managing.

**Harness**:
The software infrastructure surrounding an AI model that turns its raw reasoning into real, multi-step action, such as Claude Code, Codex CLI or Antigravity. In short: the "car".
_Avoid_: agent CLI, runtime, company

**Supported harness**:
A harness StackADE has an adapter for, so it hooks it, configures it through the config service and reads its session history.

**Recognised harness**:
A harness StackADE detects and labels with its mark, colour and name, and whose basic information it reads without ever writing its configuration. StackADE recognises a harness only if its vendor offers an official install of a CLI that starts a terminal UI. A terminal UI from a third party, or one you have to set up yourself, doesn't count (`docs/adr/0005-recognised-harnesses-need-an-official-install.md`).
_Avoid_: other agent, manifest agent

**LLM**:
An LLM (Large Language Model) is a deep-learning foundation model—built on the Transformer architecture with billions of learned parameters—that takes a sequence of input tokens and autoregressively predicts the most probable next tokens. In short: the brain.

**Model**:
A Model is the specific trained LLM endpoint and configuration selected to power an inference pass—defining its reasoning capability, output speed, context window size, and token cost.

**AI agent**:
An AI Agent is an autonomous software system—not just a language model—that combines an LLM (the reasoning engine), tools (actions), and memory/state inside a continuous execution loop (the harness/runtime) to accomplish a multi-step goal. In short: an LLM plus a harness.

**Prompt**:
In an AI agent system, a Prompt is the structured text (and multimodal input) assembled by the harness and sent to the LLM at every turn of the agent loop to define its identity, rules, available tools, context, and current task.

**Token**:
A Token is the atomic unit of text (a word, subword chunk, punctuation mark, whitespace, or byte sequence) that an LLM actually reads and generates.

**Context window**:
A Context Window is the maximum number of tokens (chunks of text—roughly ~0.75 words or ~4 characters per token in English) that an LLM can process and attend to in a single inference pass.

**Context**:
Context is the entire active payload of tokens inside the model's context window (its working memory) at any given step of the agent loop. In short: input plus output.

**Focused context**:
Focused Context is the context-engineering practice (and architectural pattern) of feeding an LLM only the minimal, high-signal information and tools strictly relevant to the current subtask—stripping out unrelated files, stale conversation history, and unused tool schemas.

**Compaction**:
Compaction is the automated or user-triggered context-management process in an AI agent harness that summarizes and compresses older conversation history and verbose tool outputs into a condensed state recap when the session approaches the model's context window limit.

**Artifact**:
In AI agent systems, an Artifact is a concrete, persistent, inspectable output or state object produced during an agent run—stored outside the ephemeral chat stream so it can be viewed, edited, versioned, verified, or passed to downstream steps and humans. e.g. PLAN.md SPEC.md HANDOFF.md. Claude's artifacts (the pages Claude publishes on claude.ai) are a different thing.

**Handoff**:
Handoff is the structured transfer of control, task state, and distilled context from one agent, phase, or execution session to another—allowing a new context window or specialized agent to pick up work cleanly without losing critical decisions or inheriting bloated history. In short: a .md file from which one session can pick up the work of another.

**Ticket**:
A handoff artifact scoping one session of work. Stands alone or hangs off a spec. Can block or be blocked by sibling tickets.

**Permissions**:
Permissions are the deterministic security and approval rules enforced by the harness runtime—not by the LLM—that govern which tools, file paths, shell commands, network domains, and MCP calls the agent can execute automatically, which require human confirmation, and which are strictly blocked.

**Mode**:
In an AI agent harness (such as Claude Code, Gemini CLI, or Cursor), a Mode is a runtime operational posture that governs which tools are enabled, how actions are approved, and how the agent structures its workflow—without changing the underlying codebase or restarting the session. e.g. plan mode, auto mode

**Effort**:
In modern AI models and agent harnesses (such as Claude Code, OpenAI Codex, and Gemini), Effort (or Reasoning Effort) is a runtime parameter that controls how much internal thinking, planning, and multi-step verification a model allocates before generating an answer or calling a tool.

**Usage**:
In AI agent systems, Usage is the metered consumption of compute, tokens, and rate-limit quota generated across an agent's turns, subagents, and tool executions—determining both API/subscription cost and remaining capacity before throttling.

**Quota**:
The limits of the user's own account.

**Triage**:
In AI agent systems, Triage is the initial classification, prioritization, and routing step where an incoming request, bug report, or alert is rapidly assessed so it can be sent to the right specialist agent, workflow, or human—before expensive deep execution begins.

**Tool**:
Any ability that the agent has and comes with it by default e.g. Bash / PowerShell / Terminal, Monitor / BackgroundTask, AskUserQuestion, Read, Write and etc.

**MCP**:
Model Context Protocol (MCP) is an open JSON-RPC 2.0 standard that connects an AI agent harness (Host) to external integrations (MCP Servers)—functioning as a standardized "USB-C port" so any compatible client can discover and call external tools without custom glue code.

**Connector**:
An AI Agent Connector is a pre-built, user-facing integration (often packaged with one-click OAuth authentication and a remote MCP server) that links an AI assistant or agent platform directly to an external SaaS app, workspace, or data source—such as Gmail, Google Drive, Slack, Notion, GitHub, or Jira. In short: MCP plus OAuth.

**LSP**:
Language Server Protocol (LSP) is an open JSON-RPC 2.0 standard (originally created by Microsoft for VS Code) that decouples code editors/AI agents (Clients) from language-specific static analysis engines (Language Servers).

**Vendor**:
The company behind a harness, whose colour and mark identify that harness's tabs.

**Own agent**:
A harness setup the user defines in StackADE, such as a preset for another model provider.
_Avoid_: custom agent, custom CLI

**Adapter**:
StackADE's integration for one supported harness: how it is found, launched, hooked and read.

**Skill**:
An AI Agent Skill is a modular, self-contained directory (anchored by a SKILL.md file) that packages domain-specific instructions, workflows, scripts, and reference assets so an agent can load specialized expertise on demand—rather than stuffing everything into its permanent system prompt.

**Plugin**:
An AI Agent Plugin is a versioned, installable package (anchored by a plugin.json manifest) that bundles multiple agent extensions—such as Skills, MCP servers, Hooks, and custom Subagents—into a single distributable unit.

**Agent file**:
Declarative agent personas with YAML frontmatter. Comes with a list of capabilities for it to use, e.g. `.claude/agents/<name>.md`. A pre-made agent means the same thing.

**Capability**:
What an agent can do, in all its kinds: Tools, Hooks, Skills, Plugins, MCPs, LSPs and Connectors.

**StackADE skill**:
The skill StackADE installs in each harness so its agents can drive StackADE.

### The window

**Sidebar**:
The window's left column, listing projects and tabs.

**Rail**:
The sidebar folded to a narrow strip of marks.

**Main area**:
Where the one tab on screen is shown.

**Side pane**:
The pane at the main area's far edge that holds the panels.
_Avoid_: preview pane

**Panel**:
One of the side pane's views: Browser, Files or Changes, each with its own panel tabs.

**Panel tab**:
One item open in a side-pane panel, such as a page in Browser, a file in Files or a diff in Changes. Not a tab in the list (see Tab).

**Sidebar Shell**:
A shell that is always there at the bottom of the sidebar, for the person and for StackADE alike, which can be moved into the tab list as a shell tab. The code's own identifiers and comments keep "shell panel", as ADR 0002 keeps "session".
_Avoid_: shell panel, StackADE's Terminal

**Page**:
A full-window view, such as Session history, Instructions or Settings.
_Avoid_: Settings pane

**Launcher**:
The New terminal sheet, where a tab's program, project and options are chosen. (The sheet's title keeps "terminal" until #397, ADR 0006.)

**Command palette**:
The searchable list of every command.

**Peek**:
A short look at a tab's recent screen without switching to it.

**Prompt line**:
The input docked under a harness's tab.
_Avoid_: composer

**Status bar**:
The thin bar along the window's foot.

**Departures board**:
One board of every tab and its status. Its Gate calls group holds the tabs that need you.

### Status

**Status**:
What a tab's glyph says about its program, such as Working, Needs you, Done or Ended.

**Needs you**:
The status of a tab whose harness is waiting for the user, at a permission prompt or a question. Commands call such a tab "waiting".
_Avoid_: attention, approval, held request

**Attention**:
A bell or notification that a tab's program raises.

**Turn**:
In an AI agent system, a Turn is a single execution cycle in which the model is invoked, performs reasoning, and emits an output—either a tool call (for the harness to run) or a final response (to return control to the user).

**Cycle**:
One run of a harness's work, from a prompt to the harness's own report that it finished as Done or Error. The code, the local API and `docs/PLAN.md` still call it a turn (`Turns`, `count_turn`, `turns.rs`).
_Avoid_: turn

**Unread tab**:
A tab with something finished that the user hasn't seen at its last line: a cycle in a session tab, or a long command in a shell tab.
_Avoid_: unseen, Done unseen, unread on its own

### Configuration and instructions

**Config service**:
The one way StackADE changes a harness's configuration: every change is previewed, backed up and undoable.

**Managed file**:
A file StackADE writes and tracks through the config service.

**Policy settings**:
An organisation's settings file that overrides the user's and that StackADE never writes.
_Avoid_: managed settings

**Instructions**:
In AI agent systems, Instructions define how the agent should behave across turns (persistent rules, role, constraints, and standards), while a Prompt is what the agent is being asked to act on right now (the immediate trigger, task, or full compiled turn payload). They are baked into a skill, an agent file or an instruction file.

**Instruction file**:
A harness's own instructions file, such as `CLAUDE.md` or `AGENTS.md`.

**Instruction library**:
The named instruction docs StackADE keeps and copies into each harness.
