import { describe, expect, it } from "vitest";
import { FIXTURES } from "../sidebar/fixtures";
import { pendingSessionCount } from "../lane/laneLayout";
import { APPROVALS } from "../approval/fixtures";
import { terminalLabel, withTwins } from "../sidebar/labels";
import { announcementStep, arrivalAnnouncement, coveredByNotice, laneAnnouncement, nextAnnouncement, sessionAnnouncement, statusSentence, switchAnnouncement } from "./announce";

const row = (id: string) => FIXTURES.find((f) => f.id === id)!;

describe("sessionAnnouncement: what a screen reader hears about the focused session", () => {
  it("says what a waiting session needs, in the words the prompt line shows", () => {
    expect(sessionAnnouncement(row("needs-permission"))).toBe("billing is waiting for your approval");
    expect(sessionAnnouncement(row("needs-question"))).toBe("infra has a question");
  });
  it("says when a session has ended", () => {
    expect(sessionAnnouncement(row("ended"))).toBe("scratch has ended");
  });
  it("says when a session stopped with an error", () => {
    expect(sessionAnnouncement({ ...row("working"), status: "error" })).toBe("api-server has stopped");
  });
  it("says nothing for a session that is simply working or idle, or for no session", () => {
    expect(sessionAnnouncement(row("working"))).toBe("");
    expect(sessionAnnouncement(row("idle"))).toBe("");
    expect(sessionAnnouncement(null)).toBe("");
  });
});

describe("nextAnnouncement: announce changes, never the first render, never a repeat", () => {
  it("stays silent on the first render, even for a session that is waiting", () => {
    expect(nextAnnouncement(null, row("needs-permission")).text).toBe("");
  });
  it("announces when focus moves to a waiting session: its project and name, then what it needs", () => {
    const first = nextAnnouncement(null, row("working"));
    expect(nextAnnouncement(first, row("needs-permission")).text).toBe(`${row("needs-permission").project} · billing is waiting for your approval`);
  });
  it("announces when the focused session starts waiting, by project and name", () => {
    const first = nextAnnouncement(null, row("working"));
    const waiting = { ...row("working"), status: "needs-question" as const };
    expect(nextAnnouncement(first, waiting).text).toBe("my-app · api-server has a question");
    expect(nextAnnouncement(first, { ...waiting, project: "" }).text).toBe("api-server has a question");
  });
  it("does not repeat: the same session in the same state returns the very same value", () => {
    const first = nextAnnouncement(null, row("working"));
    const a = nextAnnouncement(first, row("needs-permission"));
    expect(nextAnnouncement(a, row("needs-permission"))).toBe(a);
  });
  it("announces the session you switch to, by project and name, even when it has nothing to ask", () => {
    const first = nextAnnouncement(null, row("working"));
    const a = nextAnnouncement(first, row("needs-permission"));
    expect(nextAnnouncement(a, row("idle")).text).toBe(terminalLabel(row("idle")));
  });
  it("says 'No terminal selected' when the selection is cleared", () => {
    const first = nextAnnouncement(null, row("working"));
    expect(nextAnnouncement(first, null).text).toBe("No terminal selected");
  });
  it("stays silent about progress: the focused session going from idle to working says nothing", () => {
    const first = nextAnnouncement(null, row("idle"));
    expect(nextAnnouncement(first, { ...row("idle"), status: "working" }).text).toBe("");
  });
  it("on-request mode says nothing by itself, not even on a switch", () => {
    const first = nextAnnouncement(null, row("working"), "on-request");
    expect(nextAnnouncement(first, row("needs-permission"), "on-request").text).toBe("");
  });
});

describe("announcementStep: what the announcer says when the focused row renders again", () => {
  it("says a switch once: the session going from working to idle afterwards says nothing, even after another notice", () => {
    const first = announcementStep(null, row("working"));
    const switched = announcementStep(first.said, { ...row("idle"), status: "working" });
    expect(switched.text).toBe(terminalLabel(row("idle")));
    // Codex after a paste: working, then idle. The switch line was said, and a notice ("Pasted 3 comments…") came after it.
    expect(announcementStep(switched.said, row("idle")).text).toBe("");
  });
  it("says the switch to a session that needs you, with what it needs", () => {
    const first = announcementStep(null, row("working"));
    expect(announcementStep(first.said, row("needs-permission")).text).toBe(`${row("needs-permission").project} · billing is waiting for your approval`);
  });
  it("says nothing on the first render", () => {
    expect(announcementStep(null, row("needs-permission")).text).toBe("");
  });
});

describe("arrivalAnnouncement: Next unread says the terminal's name and its phrase", () => {
  it("says the name as a switch would, then the phrase the row shows", () => {
    expect(arrivalAnnouncement(row("done-unseen"))).toBe("marketing · landing. Done · edited 4 files");
  });
  it("keeps what a terminal that needs you says, and its phrase after it", () => {
    expect(arrivalAnnouncement({ ...row("needs-permission"), project: "billing", name: "api", phrase: "Wants to run a command" })).toBe(
      "billing · api is waiting for your approval. Wants to run a command",
    );
  });
  it("reads a repeated name with its place, and leaves the code's backticks out of the phrase", () => {
    const twins = withTwins([{ ...row("done-unseen"), id: "x1", phrase: "Edited `a.ts`" }, { ...row("done-unseen"), id: "x2" }]);
    expect(arrivalAnnouncement(twins[0]!)).toBe("marketing · landing, 1 of 2. Edited a.ts");
  });
  it("reads the row's Title Case phrase in sentence case, a name keeping its capitals", () => {
    expect(arrivalAnnouncement({ ...row("needs-permission"), project: "billing", name: "api", phrase: "Wants to Run Bash" })).toBe("billing · api is waiting for your approval. Wants to run Bash");
    expect(arrivalAnnouncement({ ...row("done-unseen"), phrase: "Editing File" })).toBe("marketing · landing. Editing file");
  });
  it("says only the name when the row has no phrase, and leaves an ordinary switch as it was", () => {
    expect(arrivalAnnouncement({ ...row("done-unseen"), phrase: "" })).toBe("marketing · landing");
    expect(switchAnnouncement(row("done-unseen"))).toBe("marketing · landing");
  });
});

describe("switchAnnouncement", () => {
  it("names the terminal by project and name", () => {
    expect(switchAnnouncement({ ...row("idle"), project: "billing", name: "api" })).toBe("billing · api");
    expect(switchAnnouncement({ ...row("needs-permission"), project: "billing", name: "api" })).toBe("billing · api is waiting for your approval");
    expect(switchAnnouncement({ ...row("needs-permission"), project: "", name: "api" })).toBe("api is waiting for your approval");
    expect(switchAnnouncement(row("idle"))).toBe(terminalLabel(row("idle")));
    expect(switchAnnouncement(null)).toBe("No terminal selected");
  });
});

describe("statusSentence: what 'Read the focused terminal's status' says", () => {
  it("gives the project and name, the state and the phrase the row shows", () => {
    const r = row("working");
    expect(statusSentence(r)).toBe(`${terminalLabel(r)}: Working. ${r.phrase}`);
    expect(statusSentence({ ...r, project: "billing", name: "api" })).toBe(`billing · api: Working. ${r.phrase}`);
  });
  it("says when nothing is selected", () => {
    expect(statusSentence(null)).toBe("No terminal selected");
  });
});

// #801: a command's end is no question. A screen reader hears "Command Finished".
describe("a shell command's end is said as one", () => {
  const ended = { ...row("needs-question"), name: "pwsh", project: "my-app", agent: "powershell" as const, phrase: "Command Finished", commandEnded: true };

  it("is announced when it arrives on the focused terminal, with its place for a repeated name", () => {
    expect(sessionAnnouncement(ended)).toBe("pwsh, Command finished");
    const first = nextAnnouncement(null, { ...ended, status: "working", commandEnded: undefined });
    expect(nextAnnouncement(first, ended).text).toBe("my-app · pwsh, Command finished");
    expect(nextAnnouncement(first, { ...ended, twin: { index: 2, of: 3 } }).text).toBe("my-app · pwsh, 2 of 3, Command finished");
  });
  it("is said once by Next unread", () => {
    expect(arrivalAnnouncement(ended)).toBe("my-app · pwsh, Command finished");
  });
  it("reads as Needs you when the status is asked for", () => {
    expect(statusSentence(ended)).toBe("my-app · pwsh: Needs you. Command finished");
  });
  it("is still heard as something that needs the person", () => {
    const first = nextAnnouncement(null, { ...ended, status: "working", commandEnded: undefined });
    expect(nextAnnouncement(first, ended, "needs-you").text).not.toBe("");
  });
});

describe("laneAnnouncement: a request arriving anywhere is something that needs you", () => {
  it("counts distinct tabs, including a sending card only once", () => {
    const a = { ...APPROVALS.safeBash, tab: "a" };
    const count = pendingSessionCount([a, { ...a, id: "second", busy: true }]);
    expect(count).toBe(1);
    expect(laneAnnouncement(1, count)).toBe("");
    expect(laneAnnouncement(1, pendingSessionCount([a, { ...a, id: "third", tab: "b" }]))).toBe("2 terminals need you");
  });
  it("is silent on the first render and when the count stays or falls", () => {
    expect(laneAnnouncement(null, 2)).toBe("");
    expect(laneAnnouncement(2, 2)).toBe("");
    expect(laneAnnouncement(3, 1)).toBe("");
  });
  it("says how many terminals need you when the count rises", () => {
    expect(laneAnnouncement(1, 2)).toBe("2 terminals need you");
    expect(laneAnnouncement(0, 1)).toBe("1 terminal needs you");
  });
});

describe("coveredByNotice: a navigation receipt speaks for the switch it caused", () => {
  it("skips the focus-moved line when a new navigation notice arrives in the same change", () => {
    expect(coveredByNotice({ id: -2, text: "Selected billing · api", navigation: true }, -1)).toBe(true);
  });
  it("still says the switch for a notice already heard, or one not from navigation", () => {
    expect(coveredByNotice({ id: -2, text: "Selected billing · api", navigation: true }, -2)).toBe(false);
    expect(coveredByNotice({ id: -3, text: "Closed Shell 1." }, -2)).toBe(false);
    expect(coveredByNotice(null, -2)).toBe(false);
  });
});

describe("a repeated name is heard with its place", () => {
  const twins = withTwins([{ ...row("needs-permission"), id: "t1" }, { ...row("needs-permission"), id: "t2" }, { ...row("needs-permission"), id: "t3" }]);
  it("says it in a switch, and before the need", () => {
    expect(switchAnnouncement({ ...twins[1]!, status: "idle" })).toBe("payments · billing, 2 of 3");
    expect(switchAnnouncement(twins[1]!)).toBe("payments · billing, 2 of 3, is waiting for your approval");
  });
  it("says it in the status sentence", () => {
    expect(statusSentence({ ...twins[1]!, status: "working", phrase: "Running npm test" })).toBe("payments · billing, 2 of 3: Working. Running npm test");
    // A row phrase inside a sentence takes sentence case, a name keeping its capitals (the owner's ruling on #460).
    expect(statusSentence({ ...twins[1]!, status: "working", phrase: "Editing File" })).toBe("payments · billing, 2 of 3: Working. Editing file");
    expect(statusSentence({ ...twins[1]!, status: "needs-permission", phrase: "Wants to Run PowerShell" })).toContain(". Wants to run PowerShell");
  });
  it("says it when the focused terminal starts waiting, stops or ends", () => {
    const first = nextAnnouncement(null, { ...twins[1]!, status: "working" });
    expect(nextAnnouncement(first, twins[1]!).text).toBe("payments · billing, 2 of 3, is waiting for your approval");
    expect(nextAnnouncement(first, { ...twins[1]!, status: "error" }).text).toBe("payments · billing, 2 of 3, has stopped");
    expect(nextAnnouncement(first, { ...twins[1]!, status: "ended" }).text).toBe("payments · billing, 2 of 3, has ended");
  });
  it("leaves a unique name as it was", () => {
    expect(switchAnnouncement(row("needs-permission"))).toBe("payments · billing is waiting for your approval");
  });
});

describe("a recognised harness has no status to read", () => {
  it("says its name and phrase, and no status word", () => {
    const r = { id: "r1", name: "api", project: "my-app", projectKey: "my-app", agent: "grok", status: "none", phrase: "" } as const;
    expect(statusSentence(r)).toBe("my-app · api.");
  });
});
