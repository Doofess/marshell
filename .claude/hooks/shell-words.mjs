// Reading a shell command for the guard hooks: segments, words and the command word, for Bash and PowerShell alike.
// Shared by guard-shell.mjs and git-guard.mjs, so the two read a command the same way.

/** Joins continuation lines and drops heredoc bodies (bash) and here-strings (PowerShell). */
export function stripBodies(command) {
  let s = command.replace(/\r\n?/g, "\n").replace(/\\\n/g, " ").replace(/`\n/g, " ");
  s = s.replace(/@(['"])[ \t]*\n[\s\S]*?\n[ \t]*\1@/g, '""');
  const out = [];
  const pending = [];
  let quote = null; // a quote left open at the end of the previous line
  // Each `$(` opened inside double quotes, with its count of open parentheses: inside it is code again, so a heredoc
  // there (Claude Code's `git commit -m "$(cat <<'EOF'`) is one, and its `)` returns to the double quotes.
  const frames = [];
  for (const line of s.split("\n")) {
    if (pending.length) {
      if (line.trim() === pending[0]) pending.shift();
      continue;
    }
    out.push(line);
    // A `<<EOF` inside quotes or after a comment opens no heredoc: the shell runs the next lines, so they stay.
    const code = new Array(line.length).fill(false);
    for (let i = 0; i < line.length; i++) {
      const c = line[i];
      if (quote) {
        if (quote === '"' && c === "$" && line[i + 1] === "(") {
          frames.push(0);
          quote = null;
          i++;
        } else if (quote === '"' && (c === "\\" || c === "`")) i++;
        else if (c === quote) quote = null;
        continue;
      }
      if (frames.length && (c === "(" || c === ")")) {
        if (c === "(") frames[frames.length - 1]++;
        else if (frames[frames.length - 1] === 0) {
          frames.pop();
          quote = '"';
          continue;
        } else frames[frames.length - 1]--;
      }
      if (c === "'" || c === '"') quote = c;
      else if (c === "#" && (i === 0 || /\s/.test(line[i - 1]))) break;
      else code[i] = true;
    }
    const opener = /(?<!<)<<-?[ \t]*(['"]?)([A-Za-z_][\w.-]*)\1(?!<)/g;
    for (let m = opener.exec(line); m; m = opener.exec(line)) if (code[m.index]) pending.push(m[2]);
  }
  return out.join("\n");
}

/**
 * Splits a command into segments at ; && || | & newline and parentheses. Quoted text stays inside its word, so a
 * quoted string never starts a command. Each segment is `{ sep, words: [{ t, q }] }`, `sep` being the separator before it.
 */
export function tokenize(s) {
  const segs = [];
  let words = [];
  let sep = "";
  let cur = "";
  let has = false;
  let quoted = false;
  const endWord = () => {
    if (has) words.push({ t: cur, q: quoted });
    cur = "";
    has = false;
    quoted = false;
  };
  const endSeg = (next, soft = false) => {
    endWord();
    const had = words.length > 0;
    if (had) segs.push({ sep, words });
    words = [];
    if (had || !soft) sep = next;
  };
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (c === " " || c === "\t") endWord();
    else if (c === "\n") endSeg("\n");
    else if (c === ";") endSeg(";");
    else if (c === "|") {
      if (s[i + 1] === "|") {
        i++;
        endSeg("||");
      } else {
        if (s[i + 1] === "&") i++;
        endSeg("|");
      }
    } else if (c === "&") {
      if (s[i + 1] === "&") {
        i++;
        endSeg("&&");
      } else if ((has && /[<>]$/.test(cur)) || s[i + 1] === ">") {
        cur += c;
        has = true;
      } else if (has || words.length > 0) endSeg("&");
      // else: PowerShell's call operator at the start of a segment, dropped
    } else if (c === "(" || c === ")") endSeg(c, true);
    else if (c === "#" && !has) {
      const nl = s.indexOf("\n", i);
      i = nl === -1 ? s.length : nl - 1;
    } else if (c === "'") {
      const end = s.indexOf("'", i + 1);
      const stop = end === -1 ? s.length : end;
      cur += s.slice(i + 1, stop);
      has = quoted = true;
      i = stop;
    } else if (c === '"') {
      let j = i + 1;
      let buf = "";
      while (j < s.length && s[j] !== '"') {
        if ((s[j] === "\\" || s[j] === "`") && s[j + 1] === '"') {
          buf += '"';
          j += 2;
        } else buf += s[j++];
      }
      cur += buf;
      has = quoted = true;
      i = j;
    } else {
      cur += c;
      has = true;
    }
  }
  endSeg("");
  return segs;
}

export const ASSIGNMENT = /^[A-Za-z_][A-Za-z0-9_]*=/;

/** Shell keywords and wrappers that come before the real command word: `do rm`, `then git`, `try { git`, `time git`. */
const KEYWORDS = new Set(["do", "then", "else", "elif", "if", "while", "until", "time", "nohup", "!", "{", "}", "try", "catch", "finally"]);

/**
 * The command word of a segment (lower case, no folder, no .exe) and its arguments, skipping shell keywords, env and
 * VAR=x prefixes. `word` is the command word as written (a script's path, say), and `quoted` says it was quoted (a
 * PowerShell string literal at the head of a pipeline).
 */
export function commandOf(words) {
  let i = 0;
  while (i < words.length) {
    const { t, q } = words[i];
    const low = t.toLowerCase();
    if (!q && KEYWORDS.has(low)) {
      i++;
      if (low === "time") while (i < words.length && words[i].t.startsWith("-")) i++;
      if (low === "catch") while (i < words.length && words[i].t.startsWith("[")) i++;
    } else if (ASSIGNMENT.test(t)) i++;
    else if (!q && t.toLowerCase() === "env") {
      i++;
      while (i < words.length && (words[i].t.startsWith("-") || ASSIGNMENT.test(words[i].t))) i++;
    } else break;
  }
  if (i >= words.length) return null;
  const name = words[i].t.replace(/\\/g, "/").split("/").pop().toLowerCase().replace(/\.exe$/, "");
  return { name, word: words[i].t, quoted: words[i].q, args: words.slice(i + 1).map((w) => w.t) };
}
