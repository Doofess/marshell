import { Terminal } from "@xterm/xterm";
import { describe, expect, it, vi } from "vitest";
import { takeHeldPaste, trackHeldLines } from "./heldPaste";

const NONCE = "0123456789abcdef0123456789abcdef";
const osc = (body: string) => `\x1b]633;${body}\x1b\\`;
/** What marshell.ps1 prints at a prompt: its marks, the prompt's text, then PSReadLine's offer as it starts to read. */
const marks = `${osc(`D;0;${NONCE}`)}${osc(`P;Cwd=/C:/a;${NONCE}`)}${osc(`A;${NONCE}`)}PS C:\\a> `;
const offer = osc(`P;MarshellAddLine=1;${NONCE}`);
const ran = `${osc(`E;python;${NONCE}`)}${osc(`C;${NONCE}`)}`;
/** The character marshell.ps1 binds to AddLine, as `ADD_LINE` in crates/core/tests/shell_integration.rs, which a real PSReadLine reads. */
const BR = String.fromCharCode(0xfdd0);

/** A real xterm.js that has parsed `output`, and what its program gets when `text` is pasted: null when xterm's own paste runs. */
async function terminal(output: string) {
  const term = new Terminal({ allowProposedApi: true });
  const lines = trackHeldLines(term);
  let sent = "";
  term.onData((d) => (sent += d));
  const write = (s: string) => new Promise<void>((done) => term.write(s, done));
  await write(output);
  const paste = (text: string): string | null => {
    sent = "";
    const e = { clipboardData: { getData: (type: string) => (type === "text/plain" ? text : "") }, preventDefault: vi.fn(), stopPropagation: vi.fn() };
    const taken = takeHeldPaste(e, term, lines);
    // Taken, xterm must not hear the event as well; left alone, xterm pastes it as it always did.
    expect(e.preventDefault).toHaveBeenCalledTimes(taken ? 1 : 0);
    expect(e.stopPropagation).toHaveBeenCalledTimes(taken ? 1 : 0);
    if (!taken) expect(sent).toBe("");
    return taken ? sent : null;
  };
  return { write, paste, lines };
}

describe("several lines pasted at PowerShell's own prompt", () => {
  it("are sent with the character between them that PSReadLine adds a line on, and no Enter", async () => {
    const t = await terminal(marks + offer);
    expect(t.paste("first\nsecond\r\nthird")).toBe(`first${BR}second${BR}third`);
  });
  it("keep blank lines, indentation, quotes, other scripts and a trailing line break", async () => {
    const t = await terminal(marks + offer);
    expect(t.paste("if ($a) {\n\n    \"b 'c'\"\n}\n")).toBe(`if ($a) {${BR}${BR}    "b 'c'"${BR}}${BR}`);
    expect(t.paste("'שלום'\r'日本 😀'")).toBe(`'שלום'${BR}'日本 😀'`);
  });
  it("have four spaces for a tab, as PSReadLine's own paste does: a typed Tab completes a word", async () => {
    const t = await terminal(marks + offer);
    expect(t.paste("{\n\tGet-Ch\tx\n}")).toBe(`{${BR}    Get-Ch    x${BR}}`);
  });
  it("lose control characters, which would be keys: an Enter record in the text can't run a line", async () => {
    const t = await terminal(marks + offer);
    expect(t.paste("a\x1b[13;28;13;1;0;1_\nb\x03\x0f\x9bc\x7f")).toBe(`a[13;28;13;1;0;1_${BR}bc`);
  });
  it("have no escape sequence in them: a win32 key record would end Esc for the tab, and ConPTY's reads cut any other in two", async () => {
    const t = await terminal(marks + offer);
    expect(t.paste("a\nb\n")).not.toContain("\x1b");
  });
  it("lose the line-break character itself, which would add a line the text doesn't have", async () => {
    const t = await terminal(marks + offer);
    expect(t.paste(`a${BR}b\nc`)).toBe(`ab${BR}c`);
  });
  it("are held at each prompt, and when the prompt is drawn again while the line is read (Ctrl+L)", async () => {
    const t = await terminal(marks + offer + ran + marks + offer);
    expect(t.paste("a\nb")).toBe(`a${BR}b`);
    await t.write(osc(`A;${NONCE}`));
    expect(t.paste("a\nb")).toBe(`a${BR}b`);
  });
});

describe("a paste that stays as it was", () => {
  it("is one line", async () => {
    const t = await terminal(marks + offer);
    expect(t.paste("one line\twith a tab")).toBeNull();
    expect(t.paste("")).toBeNull();
  });
  it("is several lines while a program runs in front, and until the next prompt reads", async () => {
    const t = await terminal(marks + offer + ran);
    expect(t.paste("a\nb")).toBeNull();
    await t.write(marks);
    expect(t.paste("a\nb")).toBeNull();
    await t.write(offer);
    expect(t.paste("a\nb")).toBe(`a${BR}b`);
  });
  it("is several lines at a prompt that offers nothing: another shell, no PSReadLine, or plain OSC 133 marks", async () => {
    expect((await terminal(marks)).paste("a\nb")).toBeNull();
    expect((await terminal("\x1b]133;A\x1b\\$ ")).paste("a\nb")).toBeNull();
    expect((await terminal("")).paste("a\nb")).toBeNull();
  });
  it("is several lines when a program in front printed the offer without the tab's nonce", async () => {
    const other = "f".repeat(32);
    const t = await terminal(marks + offer + ran + osc(`A;${other}`) + osc(`P;MarshellAddLine=1;${other}`) + osc("P;MarshellAddLine=1"));
    expect(t.paste("a\nb")).toBeNull();
  });
  it("is several lines in a program that asked for bracketed paste, also one a key of the prompt started (fzf)", async () => {
    expect((await terminal(marks + offer + ran + "\x1b[?2004h")).paste("a\nb")).toBeNull();
    expect((await terminal(marks + offer + "\x1b[?2004h")).paste("a\nb")).toBeNull();
  });
  it("is several lines after the core sent the screen anew, whose marks are gone, until the next prompt", async () => {
    const t = await terminal(marks + offer + ran);
    t.lines.reset();
    expect(t.paste("a\nb")).toBeNull();
    // A program's marks after that neither pass for the shell's nor keep the shell's own from being heard.
    const forged = (marks + offer).replaceAll(NONCE, "f".repeat(32));
    await t.write(forged);
    expect(t.paste("a\nb")).toBeNull();
    await t.write(marks + offer);
    expect(t.paste("a\nb")).toBe(`a${BR}b`);
  });
  it("is so large that the held one would pass the core's 1 MiB message, which would close the terminal's connection", async () => {
    const t = await terminal(marks + offer);
    // One byte of a message is its kind. Counted as sent: a line break is 3 bytes, a tab four spaces, an é two bytes.
    const bytes = 2 ** 20 - 1;
    const tail = "\né\t";
    const fits = "a".repeat(bytes - 9) + tail;
    expect(new TextEncoder().encode(t.paste(fits) ?? "").length).toBe(bytes);
    expect(t.paste(`a${fits}`)).toBeNull();
  });
});

it("holds the lines where a killed program left bracketed paste on: PSReadLine never asks for it, and would run them", async () => {
  const t = await terminal(marks + offer + ran + "\x1b[?2004h" + marks + offer);
  expect(t.paste("a\nb")).toBe(`a${BR}b`);
});
