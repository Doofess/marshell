import { describe, expect, it } from "vitest";
import { decodeServerFrame, encodeAck, encodeBinaryString, encodeInput, encodeResize, encodeResume } from "./frames";

function buf(bytes: number[]): ArrayBuffer {
  return new Uint8Array(bytes).buffer;
}

describe("decodeServerFrame", () => {
  it("decodes output with a u64 big-endian seq", () => {
    const f = decodeServerFrame(buf([1, 0, 0, 0, 0, 0, 0, 1, 2, 104, 105]));
    expect(f).toEqual({ kind: "output", seq: 258, bytes: new Uint8Array([104, 105]) });
  });
  it("decodes reset", () => {
    expect(decodeServerFrame(buf([3, 0, 0, 0, 0, 0, 0, 0, 9, 65]))).toEqual({
      kind: "reset",
      seq: 9,
      screen: new Uint8Array([65]),
    });
  });
  it("decodes a negative exit code", () => {
    expect(decodeServerFrame(buf([2, 255, 255, 255, 255]))).toEqual({ kind: "exit", code: -1 });
  });
  it("decodes a live frame", () => {
    const live = [4, 0, 0, 0, 0, 0, 0, 1, 2];
    expect(decodeServerFrame(buf([...live, 0, 183, 0, 49]))).toEqual({ kind: "live", seq: 258, sizes: [{ cols: 183, rows: 49 }] });
    expect(decodeServerFrame(buf([...live, 0, 183, 0, 9, 0, 183, 0, 49]))).toEqual({
      kind: "live",
      seq: 258,
      sizes: [{ cols: 183, rows: 9 }, { cols: 183, rows: 49 }],
    });
    expect(decodeServerFrame(buf(live))).toBeNull();
    expect(decodeServerFrame(buf([...live, 0, 183]))).toBeNull();
  });
  it("decodes a size, and one with a shorter size before it, with u16 big-endian columns and rows", () => {
    expect(decodeServerFrame(buf([5, 1, 2, 0, 49]))).toEqual({ kind: "size", sizes: [{ cols: 258, rows: 49 }] });
    expect(decodeServerFrame(buf([5, 0, 90, 0, 9, 1, 2, 0, 49]))).toEqual({ kind: "size", sizes: [{ cols: 90, rows: 9 }, { cols: 258, rows: 49 }] });
    expect(decodeServerFrame(buf([5, 1, 2, 0]))).toBeNull();
    expect(decodeServerFrame(buf([5, 1, 2, 0, 49, 0]))).toBeNull();
  });
  it("decodes which process the connection reached, up to the largest number the core gives, and whether it has ended", () => {
    expect(decodeServerFrame(buf([6, 0, 0, 0, 0, 0, 0, 1, 2, 0]))).toEqual({ kind: "process", generation: 258, ended: false });
    expect(decodeServerFrame(buf([6, 0, 0x1f, 255, 255, 255, 255, 255, 255, 1]))).toEqual({ kind: "process", generation: 9007199254740991, ended: true });
    expect(decodeServerFrame(buf([6, 0, 0, 0, 0, 0, 0, 1, 2]))).toBeNull();
  });
  it("rejects short and unknown frames", () => {
    expect(decodeServerFrame(buf([]))).toBeNull();
    expect(decodeServerFrame(buf([1, 0, 0]))).toBeNull();
    expect(decodeServerFrame(buf([2, 0]))).toBeNull();
    expect(decodeServerFrame(buf([99]))).toBeNull();
  });
});

describe("client frames", () => {
  it("encodes input as UTF-8", () => {
    expect(Array.from(encodeInput("é"))).toEqual([0x10, 0xc3, 0xa9]);
  });
  it("encodes xterm binary strings byte for byte", () => {
    expect(Array.from(encodeBinaryString("\x00\xff"))).toEqual([0x10, 0x00, 0xff]);
  });
  it("encodes resize as JSON", () => {
    const f = encodeResize({ cols: 120, rows: 40 });
    expect(f[0]).toBe(0x11);
    expect(new TextDecoder().decode(f.slice(1))).toBe('{"cols":120,"rows":40}');
  });
  it("encodes ack and resume as u64 big-endian", () => {
    expect(Array.from(encodeAck(258))).toEqual([0x12, 0, 0, 0, 0, 0, 0, 1, 2]);
    expect(Array.from(encodeResume(0))).toEqual([0x13, 0, 0, 0, 0, 0, 0, 0, 0]);
  });
  it("truncates non-integer offsets instead of throwing", () => {
    expect(Array.from(encodeAck(1.9))).toEqual(Array.from(encodeAck(1)));
    expect(Array.from(encodeAck(Number.NaN))).toEqual(Array.from(encodeAck(0)));
    expect(Array.from(encodeResume(-5))).toEqual(Array.from(encodeResume(0)));
  });
});
