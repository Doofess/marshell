import { describe, expect, it } from "vitest";
import { sendsFirstSize, shouldFit } from "./fitGate";

describe("sendsFirstSize", () => {
  it("sends a terminal's first size only once it is shown, and only once", () => {
    expect(sendsFirstSize(false, false, false)).toBe(false);
    expect(sendsFirstSize(true, false, false)).toBe(true);
    expect(sendsFirstSize(true, true, false)).toBe(false);
  });

  it("never sends a size that a replay gave the terminal", () => {
    expect(sendsFirstSize(true, false, true)).toBe(false);
  });
});

describe("shouldFit", () => {
  it("skips a hidden terminal, whatever its host measures", () => {
    expect(shouldFit(false, 800, 600, false)).toBe(false);
  });

  it("skips a host that measures empty", () => {
    expect(shouldFit(true, 0, 600, false)).toBe(false);
    expect(shouldFit(true, 800, 0, false)).toBe(false);
  });

  it("waits while output is replayed at the sizes it was written for", () => {
    expect(shouldFit(true, 800, 600, true)).toBe(false);
  });

  it("fits a shown terminal with a real size", () => {
    expect(shouldFit(true, 800, 600, false)).toBe(true);
  });
});
