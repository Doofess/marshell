import { Terminal } from "@xterm/xterm";
import { describe, expect, it } from "vitest";
import { jumpFrom, jumpWords, parseOsc133, promptTarget, trackPrompts } from "./promptMarks";
import { windowsPty } from "./windowsPty";

describe("parseOsc133", () => {
  it("reads the mark kind", () => {
    expect(parseOsc133("A")).toEqual({ kind: "A", exit: null });
  });
  it("reads the exit code of D", () => {
    expect(parseOsc133("D;1")).toEqual({ kind: "D", exit: 1 });
    expect(parseOsc133("D;0;aid=2")).toEqual({ kind: "D", exit: 0 });
  });
  it("gives no code for D without one or with a broken one", () => {
    expect(parseOsc133("D")).toEqual({ kind: "D", exit: null });
    expect(parseOsc133("D;x")).toEqual({ kind: "D", exit: null });
  });
  it("ignores an unknown mark", () => {
    expect(parseOsc133("Z")).toBeNull();
  });
});

describe("promptTarget", () => {
  const lines = [0, 10, 20];
  it("finds the prompt above the top of the view", () => {
    expect(promptTarget(lines, 15, -1)).toBe(10);
    expect(promptTarget(lines, 10, -1)).toBe(0);
  });
  it("finds the prompt below the top of the view", () => {
    expect(promptTarget(lines, 10, 1)).toBe(20);
  });
  it("is null when there is no prompt in that direction", () => {
    expect(promptTarget(lines, 0, -1)).toBeNull();
    expect(promptTarget(lines, 20, 1)).toBeNull();
    expect(promptTarget([], 5, 1)).toBeNull();
  });
});

/** A stand-in for xterm's decoration element: it starts with xterm's own class, which positions it. */
function fakeElement() {
  const classes = new Set(["xterm-decoration"]);
  const attrs = new Map<string, string>();
  return {
    classList: {
      add: (c: string) => void classes.add(c),
      remove: (c: string) => void classes.delete(c),
      toggle: (c: string, on: boolean) => void (on ? classes.add(c) : classes.delete(c)),
      contains: (c: string) => classes.has(c),
    },
    get className() {
      return [...classes].join(" ");
    },
    set className(v: string) {
      classes.clear();
      v.split(" ").filter(Boolean).forEach((c) => classes.add(c));
    },
    title: "",
    setAttribute: (k: string, v: string) => void attrs.set(k, v),
    getAttribute: (k: string) => attrs.get(k) ?? null,
  };
}

/** A stand-in terminal: the cursor line moves when a test says so, and each decoration renders once. */
function fakeTerm() {
  let handler: (data: string) => boolean = () => false;
  const t = {
    cursorLine: 0,
    decorations: [] as ReturnType<typeof fakeElement>[],
    send: (data: string) => handler(data),
    parser: {
      registerOscHandler: (_id: number, h: (data: string) => boolean) => ((handler = h), { dispose: () => {} }),
      registerEscHandler: () => ({ dispose: () => {} }),
    },
    registerMarker: () => ({ line: t.cursorLine, onDispose: () => ({ dispose: () => {} }), dispose: () => {} }),
    registerDecoration: () => ({
      onRender: (cb: (el: HTMLElement) => void) => {
        const el = fakeElement();
        t.decorations.push(el);
        cb(el as unknown as HTMLElement);
      },
    }),
  };
  return t;
}

describe("trackPrompts", () => {
  it("marks a finished command beside its prompt and keeps xterm's positioning class", () => {
    const t = fakeTerm();
    const tracker = trackPrompts(t as never);
    t.send("A");
    t.send("C");
    t.send("D;1");
    t.cursorLine = 3;
    t.send("A");
    t.send("C");
    t.send("D;0");
    expect(t.decorations).toHaveLength(2);
    const [failed, ok] = t.decorations;
    expect(failed!.classList.contains("xterm-decoration")).toBe(true);
    expect(failed!.classList.contains("prompt-mark")).toBe(true);
    expect(failed!.classList.contains("prompt-mark--failed")).toBe(true);
    expect(failed!.getAttribute("aria-label")).toBe("Exit code 1");
    expect(ok!.classList.contains("xterm-decoration")).toBe(true);
    expect(ok!.classList.contains("prompt-mark--failed")).toBe(false);
    expect(ok!.getAttribute("aria-label")).toBe("Exit code 0");
    expect(tracker.prompts.map((p) => p.exit)).toEqual([1, 0]);
  });
  it("marks nothing for a D without a code or without a C", () => {
    const t = fakeTerm();
    trackPrompts(t as never);
    t.send("A");
    t.send("D;1");
    t.cursorLine = 2;
    t.send("A");
    t.send("C");
    t.send("D");
    expect(t.decorations).toHaveLength(0);
  });
  it("counts one prompt when the user's own prompt also sends A on the same line", () => {
    const t = fakeTerm();
    const tracker = trackPrompts(t as never);
    t.send("A");
    t.send("A");
    t.send("C");
    t.send("D;2");
    expect(tracker.prompts).toHaveLength(1);
    expect(t.decorations).toHaveLength(1);
  });
  it("forgets every prompt on a reset", () => {
    const t = fakeTerm();
    const tracker = trackPrompts(t as never);
    t.send("A");
    tracker.reset();
    expect(tracker.prompts).toHaveLength(0);
  });
});

/** With the installed xterm: a terminal made anew ends up with the prompts of the one that lived through the output (#745). */
describe("trackPrompts during a replay", () => {
  type Step = { size: [cols: number, rows: number] } | { text: string };
  const write = (term: Terminal, text: string) => new Promise<void>((done) => term.write(text, done));
  /** `count` prompts, each with a command that ends in `exit`, over eleven lines of up to `length` characters. */
  const work = (count: number, length = 100, exit = (i: number) => i % 3) =>
    Array.from({ length: count }, (_, i) => {
      const output = Array.from({ length: 11 }, (_, n) => `${i}.${n} `.padEnd(6 + ((i * 7 + n * 31) % length), "x") + "\r\n").join("");
      return `\x1b]133;A\x07PS C:\\dev\\stackade> pnpm test ${i}\r\n\x1b]133;C\x07${output}\x1b]133;D;${exit(i)}\x07`;
    }).join("");

  /** Runs the steps as a replay, or as the terminal that lived through them, then gives both the tab's size. */
  async function run(steps: Step[], replay: boolean, scrollback = 60_000) {
    const term = new Terminal({ cols: 36, rows: 14, scrollback, allowProposedApi: true, windowsPty: windowsPty("windows") });
    const marked = new Set<{ line: number }>();
    const decorate = term.registerDecoration.bind(term);
    // xterm takes the decoration away with its marker, and every one at a reset.
    term.registerDecoration = (o) => {
      const decoration = decorate(o);
      marked.add(o.marker);
      decoration?.onDispose(() => marked.delete(o.marker));
      return decoration;
    };
    let replaying = replay;
    const tracker = trackPrompts(term, () => replaying);
    let most = 0;
    for (const step of steps) {
      if ("size" in step) term.resize(...step.size);
      else {
        for (let at = 0; at < step.text.length; at += 4096) term.write(step.text.slice(at, at + 4096), () => (most = Math.max(most, term.markers.length)));
        await write(term, "");
      }
    }
    term.resize(183, 49);
    replaying = false;
    tracker.replayed();
    const result = () => ({
      prompts: tracker.prompts.map(({ marker, exit }) => [marker.line, exit]),
      marks: [...marked].map(({ line }) => line).sort((a, b) => a - b),
    });
    return { term, tracker, most, result };
  }

  const CASES: [string, Step[], number?][] = [
    ["one size", [{ text: work(800) }]],
    ["a scrollback that drops the oldest", [{ text: work(800) }], 9_000],
    ["many widths", Array.from({ length: 24 }, (_, i) => [{ size: [30 + ((i * 11) % 40), 10 + (i % 5)] as [number, number] }, { text: work(60) }]).flat()],
    ["a wide tab first", [{ size: [183, 49] }, { text: work(300) }, { size: [36, 14] }, { text: work(300) }]],
    ["the screen cleared now and then", Array.from({ length: 10 }, () => [{ text: work(60) }, { text: "\x1b[H\x1b[2J" }]).flat()],
    ["the history cleared", [{ text: work(300) }, { text: "\x1b[H\x1b[2J\x1b[3J" }, { text: work(200) }]],
    ["a command that runs for long", [{ text: work(300) }, { text: "\x1b]133;A\x07PS> long\r\n\x1b]133;C\x07" + "output\r\n".repeat(3000) + "\x1b]133;D;1\x07" }, { text: work(3) }]],
    ["prompts and nothing else", [{ text: "\x1b]133;A\x07PS>\r\n".repeat(2000) }]],
  ];
  it.each(CASES)("ends with the same prompts and exit codes: %s", async (_name, steps, scrollback) => {
    const lived = await run(steps, false, scrollback);
    const replayed = await run(steps, true, scrollback);
    expect(replayed.result()).toEqual(lived.result());
    expect(replayed.result().prompts.length).toBeGreaterThan(100);
  });

  it.each([0, 1, 2])("loses none when some follow output that ended in the middle of a wrapped line (%i)", async (from) => {
    // Every third output has no line end, so the next prompt stands in its wrapped rest, which a wider size joins to it.
    const open = Array.from({ length: 1200 }, (_, i) => `\x1b]133;A\x07PS> ${i}\r\n\x1b]133;C\x07${(i + from) % 3 ? "output\r\n" : "o".repeat(50)}\x1b]133;D;0\x07`).join("");
    const steps: Step[] = [{ text: open }, { size: [90, 20] }, { text: "PS>" }];
    const lived = (await run(steps, false)).result();
    const replayed = (await run(steps, true)).result();
    expect(lived.prompts.length).toBeGreaterThan(790);
    // xterm drops a marker whose row it joins; one that was set aside comes back at the start of its line.
    expect(replayed.prompts).toEqual(expect.arrayContaining(lived.prompts.filter(([line]) => line !== undefined)));
  });

  it("follows only the last prompts meanwhile, since xterm tells every marker of every row it drops", async () => {
    const { most, tracker } = await run([{ text: work(3000) }], true);
    expect(tracker.prompts.length).toBeGreaterThan(1500);
    expect(most).toBeLessThan(200);
  });

  it("gives the prompts back when a full-screen program that the replay ended in is left", async () => {
    const steps: Step[] = [{ text: work(300) }, { text: "\x1b[?1049h\x1b[2Jdrawing" }];
    const lived = await run(steps, false);
    const replayed = await run(steps, true);
    for (const { term } of [lived, replayed]) await write(term, "\x1b[?1049lPS>");
    expect(replayed.result()).toEqual(lived.result());
    expect(replayed.result().prompts).toHaveLength(300);
  });

  // `reset` and `tput reset` send this. xterm begins a new, empty buffer for it and disposes no marker of the old one.
  const RIS = "\x1bc";
  it("puts back none from before a reset in the output", async () => {
    const steps: Step[] = [{ text: work(300, 100, () => 1) }, { text: `${RIS}\x1b[H\x1b[J` }, { text: work(5, 100, () => 0) }];
    const lived = (await run(steps, false)).result();
    const replayed = (await run(steps, true)).result();
    expect(lived.marks).toHaveLength(5);
    expect(replayed).toEqual(lived);
    expect(replayed.prompts.map(([, exit]) => exit)).toEqual([0, 0, 0, 0, 0]);
  });

  it("sets aside only the ones after a reset when many follow it", async () => {
    const steps: Step[] = [{ text: work(300, 100, () => 1) }, { text: RIS }, { text: work(400, 100, () => 0) }];
    const lived = (await run(steps, false)).result();
    const replayed = (await run(steps, true)).result();
    expect(replayed).toEqual(lived);
    expect(replayed.marks).toHaveLength(400);
  });

  it("puts back none when the reset comes after the replay, out of the full-screen program it ended in", async () => {
    const { term, result } = await run([{ text: work(300, 100, () => 1) }, { text: "\x1b[?1049h\x1b[2Jdrawing" }], true);
    await write(term, `${RIS}${work(5, 100, () => 0)}\x1b[?1049h\x1b[?1049l`);
    expect(result().marks).toHaveLength(5);
    expect(result().prompts).toHaveLength(5);
  });

  it("gives no mark to the command that reset the terminal, whose prompt is gone", async () => {
    const { result } = await run([{ text: `\x1b]133;A\x07PS> reset\r\n\x1b]133;C\x07${RIS}\x1b]133;D;0\x07\x1b]133;A\x07PS>` }], false);
    expect(result()).toEqual({ prompts: [[0, null]], marks: [] });
  });

  it("forgets the ones it set aside on a reset", async () => {
    const { tracker, term } = await run([{ text: work(300) }, { text: "\x1b[?1049h" }], true);
    tracker.reset();
    await write(term, "\x1b[?1049l");
    expect(tracker.prompts).toHaveLength(0);
  });
});

describe("jumpWords", () => {
  it("says where the jump landed, with a failing exit only", () => {
    expect(jumpWords(-1, { index: 3, total: 7, exit: 1 })).toBe("Prompt 3 of 7, exit 1");
    expect(jumpWords(1, { index: 4, total: 7, exit: 0 })).toBe("Prompt 4 of 7");
    expect(jumpWords(1, { index: 4, total: 7, exit: null })).toBe("Prompt 4 of 7");
  });
  it("says there is no prompt that way", () => {
    expect(jumpWords(-1, null)).toBe("No earlier prompt");
    expect(jumpWords(1, null)).toBe("No later prompt");
  });
});

describe("jumpFrom", () => {
  it("counts from the prompt it landed on when the view stopped short of it", () => {
    // The landed prompt is on the last screen (line 95, baseY 90): the view sits at 90.
    expect(jumpFrom(95, 90, 90)).toBe(95);
  });
  it("counts from the top of the view once the user scrolled away", () => {
    expect(jumpFrom(95, 90, 40)).toBe(40);
    expect(jumpFrom(null, 90, 40)).toBe(40);
  });
});
