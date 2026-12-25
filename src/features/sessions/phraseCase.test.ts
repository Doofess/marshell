import { describe, expect, it } from "vitest";
import { inSentence } from "./phraseCase";

describe("inSentence: a row phrase inside a sentence takes sentence case, a name keeping its capitals (#460)", () => {
  it("lowercases Marshell's own words after the first", () => {
    expect(inSentence("Exited with Code 3")).toBe("Exited with code 3");
    expect(inSentence("Waiting for You")).toBe("Waiting for you");
    expect(inSentence("Editing File")).toBe("Editing file");
    expect(inSentence("Searching the Web")).toBe("Searching the web");
    expect(inSentence("Last Command Failed (Exit 2)")).toBe("Last command failed (exit 2)");
    expect(inSentence("Status Arrives with Hooks")).toBe("Status arrives with hooks");
    expect(inSentence("Same Command 9× in 4 Min")).toBe("Same command 9× in 4 min");
    expect(inSentence("Rate Limit Reached")).toBe("Rate limit reached");
  });
  it("keeps a name's capitals", () => {
    expect(inSentence("Running Bash")).toBe("Running Bash");
    expect(inSentence("Wants to Run PowerShell")).toBe("Wants to run PowerShell");
    expect(inSentence("Claude Is Overloaded")).toBe("Claude is overloaded");
    expect(inSentence("API Error")).toBe("API error");
  });
  it("leaves a configured MCP server's name alone", () => {
    expect(inSentence("Using My Server")).toBe("Using My Server");
    expect(inSentence("Wants to Use context7")).toBe("Wants to use context7");
    expect(inSentence("Using a Tool")).toBe("Using a tool");
  });
  it("recases Marshell's own tail after a dot, and never the harness's text", () => {
    expect(inSentence("Status Limited · Set Up")).toBe("Status limited · set up");
    expect(inSentence("Working · Status Limited")).toBe("Working · status limited");
    expect(inSentence("Done · Edited 4 Files")).toBe("Done · Edited 4 Files");
  });
  it("is whole for an empty phrase and a first word that is a name", () => {
    expect(inSentence("")).toBe("");
    expect(inSentence("Thinking")).toBe("Thinking");
  });
});
