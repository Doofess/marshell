import type { IWindowsPty } from "@xterm/xterm";
import type { Platform } from "../../generated/Platform";

/**
 * Tells xterm that its terminal runs in ConPTY, on Windows (#751).
 *
 * When a terminal gets taller, xterm alone brings its older lines back down, and the cursor goes down with them. ConPTY doesn't: it
 * adds empty rows below the cursor, and places what comes next by its own rows. So after Ctrl+L, a terminal made shorter and taller
 * again got its new text printed over older lines, and Command Prompt's did without Ctrl+L. With `backend` set xterm adds empty
 * rows too.
 *
 * `buildNumber` isn't the Windows version of the PC. Every terminal, also one that runs as administrator, WSL or Git Bash, goes
 * through the ConPTY StackADE brings along (scripts/fetch-conpty.mjs), which is newer than the one in any Windows. xterm asks only
 * whether it is 21376 or later, the first build whose ConPTY tells wrapped rows from full ones. Below that xterm would stop joining
 * wrapped rows when the terminal gets wider, and take each full row for a wrapped one.
 */
export const windowsPty = (platform: Platform): IWindowsPty | undefined =>
  platform === "windows" ? { backend: "conpty", buildNumber: 21376 } : undefined;
