import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
// @ts-expect-error plain .mjs script without types
import { installerName } from "./version.mjs";
// @ts-expect-error plain .mjs script without types
import { manifests } from "./winget-manifest.mjs";

// The installer, the workflow, the smoke test and the winget manifest each spell the names by hand. Tauri keys the
// install folder, the uninstall entry and the shortcuts by the product name, so one that differs looks for, or
// removes, something that isn't this app's.
const read = (path: string) => readFileSync(new URL(`../../${path}`, import.meta.url), "utf8");
const conf = JSON.parse(read("src-tauri/tauri.conf.json"));
const hooks = read("src-tauri/windows/hooks.nsh");
const smoke = read("scripts/release/smoke.ps1");
const hooksCheck = read("scripts/release/hooks-check.ps1");

function only(text: string, pattern: RegExp): string {
  const found = [...text.matchAll(new RegExp(pattern.source, "gm"))].map((match) => match[1]);
  if (found.length !== 1) throw new Error(`${pattern} was found ${found.length} times.`);
  return found[0];
}

const brand = (name: string) => only(read("crates/protocol/src/brand.rs"), new RegExp(`^pub const ${name}: &str = "([^"]+)";`));
const quoted = (list: string) => [...list.matchAll(/["']([^"']+)["']/g)].map((match) => match[1]);
const programList = (script: string) => quoted(only(script, /^\$Programs = @\((.*)\)$/));

const app = `${only(read("src-tauri/Cargo.toml"), /^name = "([^"]+)"/)}.exe`;
const helpers = [brand("CLI_BIN"), brand("HOOK_BIN"), brand("HOST_BIN")].map((name) => `${name}.exe`).sort();
const conpty = ["OpenConsole.exe", "conpty.dll"];

describe("the release's names agree", () => {
  it("the product is the app's name", () => {
    expect(conf.productName).toBe(brand("APP_NAME"));
    // Tauri names the main program after the package unless this is set.
    expect(conf.mainBinaryName).toBeUndefined();
  });

  it("the bundle carries the three helper programs the app and its hooks look for", () => {
    const resources = JSON.parse(read("src-tauri/tauri.release.conf.json")).bundle.resources as Record<string, string>;
    const programs = Object.entries(resources).filter(([, target]) => target.endsWith(".exe"));
    expect(programs.map(([, target]) => target).sort()).toEqual(helpers);
    expect(programs.map(([source]) => source).sort()).toEqual(helpers.map((name) => `staged/${name}`));
    expect(quoted(only(read("scripts/release/stage-programs.mjs"), /^const PROGRAMS = \[(.*)\];$/)).sort()).toEqual(helpers);
  });

  it("the uninstaller runs the command that takes the hooks out, and removes the link the app registers", () => {
    const cli = `${brand("CLI_BIN")}.exe`;
    expect(hooks).toContain(`CopyFiles /SILENT "$INSTDIR\\${cli}" "$PLUGINSDIR\\${cli}"`);
    expect(hooks).toContain(`'"$PLUGINSDIR\\${cli}" uninstall --yes'`);
    const link = only(read("src-tauri/src/link.rs"), /^ {4}const KEY: &str = r"([^"]+)";$/);
    expect(only(hooks, /DeleteRegKey HKCU "([^"]+)"/)).toBe(link);
    expect(only(hooks, /ReadRegStr \$R7 HKCU "([^"]+)"/)).toBe(`${link}\\shell\\open\\command`);
  });

  it("the smoke test and the hooks check look for the programs the installer puts there", () => {
    expect(programList(hooksCheck).sort()).toEqual([app, ...helpers, ...conpty].sort());
    expect(programList(smoke).sort()).toEqual(
      [app, ...helpers, ...conpty, "uninstall.exe", "LICENSE", "THIRD_PARTY_NOTICES.md"].sort(),
    );
    expect(`${only(smoke, /^\$AppName = '([^']+)'$/)}.exe`).toBe(app);
    expect(`${only(read("scripts/release/hooks-check.nsi"), /^!define MAINBINARYNAME "([^"]+)"$/)}.exe`).toBe(app);
    expect(only(smoke, /^\$UninstKey = 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\([^']+)'$/)).toBe(
      conf.productName,
    );
  });

  it("the setup file is called what Tauri calls it, wherever the workflow names it", () => {
    expect(installerName("1.2.3")).toBe(`${conf.productName}_1.2.3_x64-setup.exe`);
    const named = [...read(".github/workflows/release.yml").matchAll(/[\w.-]+_\$\{(?:env:)?VERSION\}_x64-setup\.exe/g)];
    expect(named.length).toBeGreaterThan(3);
    for (const [name] of named) expect(name.replace(/\$\{(?:env:)?VERSION\}/, "1.2.3")).toBe(installerName("1.2.3"));
  });

  it("the winget manifest names the entry the installer writes in Add/Remove Programs", () => {
    const files = manifests({ version: "1.2.3", sha256: "AB".repeat(32), releaseDate: "2026-12-28" }) as Record<string, string>;
    const id = `${conf.bundle.publisher}.${conf.productName}`;
    expect(Object.keys(files)).toContain(`${id}.yaml`);
    expect(only(files[`${id}.installer.yaml`], /^ {2}ProductCode: (.+)$/)).toBe(conf.productName);
    expect(only(files[`${id}.locale.en-US.yaml`], /^PackageName: (.+)$/)).toBe(conf.productName);
    expect(only(files[`${id}.locale.en-US.yaml`], /^Publisher: (.+)$/)).toBe(conf.bundle.publisher);
  });
});
