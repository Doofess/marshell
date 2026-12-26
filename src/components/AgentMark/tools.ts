/**
 * Shell marks: what a tab wears while no harness runs in it, from its profile's shell, whatever program is in front.
 * They are drawn like the AI vendors' marks, but are always still: no working loop, no context ring, no model, no prompt line.
 * `shell` is for a tab whose profile no longer exists, so its shell has no name.
 *
 * The marks are simple glyphs drawn here on the 24-unit grid with `fill-rule: evenodd`, not the shells' own logos; each
 * takes its logo's colour (styles/tokens.css).
 */
export const TOOL_IDS = ["powershell", "bash", "zsh", "cmd", "gitbash", "wsl", "shell"] as const;
export type ToolId = (typeof TOOL_IDS)[number];

export const TOOL_NAMES: Record<ToolId, string> = {
  powershell: "PowerShell",
  bash: "Bash",
  zsh: "Zsh",
  cmd: "Command Prompt",
  gitbash: "Git Bash",
  wsl: "WSL",
  shell: "Shell",
};

/** A terminal window; each shell draws its own symbol inside it. */
const FRAME = "M3 4h18a1.5 1.5 0 0 1 1.5 1.5v13A1.5 1.5 0 0 1 21 20H3a1.5 1.5 0 0 1-1.5-1.5v-13A1.5 1.5 0 0 1 3 4z";

export const TOOL_PATHS: Record<ToolId, string> = {
  // A prompt chevron and an underscore.
  powershell: `${FRAME}M5.5 8l4 3.5-4 3.5v-2l1.7-1.5L5.5 10zM11 14.5h6v1.5h-6z`,
  // Three bars, like the "$" of a prompt.
  bash: `${FRAME}M9 8h6v1.5H9zM9 11.25h6v1.5H9zM9 14.5h6V16H9z`,
  // Two diagonal squares, like "%".
  zsh: `${FRAME}M7 8h3.5v3.5H7zM13.5 12.5H17V16h-3.5z`,
  // A chevron and a block cursor.
  cmd: `${FRAME}M5.5 8l4 3.5-4 3.5v-2l1.7-1.5L5.5 10zM11.5 9.5h4v5h-4z`,
  // A diamond in a terminal.
  gitbash: `${FRAME}M12 7.5l4 4.5-4 4.5-4-4.5z`,
  // A triangle in a terminal.
  wsl: `${FRAME}M8.5 8l8 4-8 4z`,
  // An empty terminal.
  shell: FRAME,
};

export function isToolId(v: string): v is ToolId {
  return (TOOL_IDS as readonly string[]).includes(v);
}
