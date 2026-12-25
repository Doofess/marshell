import { converter, differenceCiede2000, formatHex, interpolate, parse, wcagContrast } from "culori";
import type { ThemeValue } from "./cssTokens";

const ciede = differenceCiede2000();

function color(s: string) {
  const c = parse(s);
  if (!c) throw new Error(`Not a colour: ${s}`);
  return c;
}

/** WCAG 2 contrast ratio, 1 to 21. */
export function contrast(a: string, b: string): number {
  return wcagContrast(color(a), color(b));
}

/** CIEDE2000 colour difference; about 2 is barely visible, 15 or more is clearly different at a glance. */
export function deltaE(a: string, b: string): number {
  return ciede(color(a), color(b));
}

export const SURFACES = ["--bg-work", "--bg-frame"] as const;

/** The lowest contrast of `c` against the two surfaces in one theme. */
export function minOnSurfaces(c: string, tokens: Record<string, ThemeValue>, theme: "light" | "dark"): number {
  return Math.min(...SURFACES.map((s) => contrast(c, tokens[s]![theme])));
}

const rgb = converter("rgb");

/** `color-mix(in oklch, a share, b)` of two opaque colours, which the browser does mix in oklch; returns a hex string. */
export function mixed(a: string, b: string, share: number): string {
  return formatHex(interpolate([color(b), color(a)], "oklch")(share));
}

/**
 * `fg` at `alpha` over `bg`, as the browser shows it; returns a hex string. `color-mix(in oklch, fg n%, transparent)` only gives
 * `fg` an alpha, and the browser lays that over what is under it channel by channel in sRGB.
 */
export function overlay(fg: string, bg: string, alpha: number): string {
  const top = rgb(color(fg));
  const under = rgb(color(bg));
  // An oklch value outside sRGB is clipped before it is painted.
  const clip = (v: number) => Math.min(1, Math.max(0, v));
  const mix = (k: "r" | "g" | "b") => clip(top[k]) * alpha + clip(under[k]) * (1 - alpha);
  return formatHex({ mode: "rgb", r: mix("r"), g: mix("g"), b: mix("b") });
}
