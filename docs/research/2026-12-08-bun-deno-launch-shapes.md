# A harness run by bun or deno on Windows: the process tree and what each command line carries (ticket #422)

Date: 2026-12-08. Base: `current-directory-400` at `252633f1`.

Question: when someone runs an npm-published harness CLI through bun or deno, what does the process tree look like, and what command line does each process carry, so the foreground watcher can name the harness from the script or package the runtime runs?

Marks: **this PC** (version, command), **documented** (URL), **code** (commit). Bun 1.4.2 is installed here; **deno is not** (`where deno` printed `INFO: Could not find "deno"`), so every deno fact is documented only, not probed.

## Answer

1. **bun with node on PATH: the existing node rule already names it.** `bunx`, `bun x`, `bun run <bin>`, `bun run <script>` and the `bun install -g` shim all end in a real `node.exe` whose argv is `node "<abs path>\node_modules\[@scope\]<pkg>\<bin file>" args`. `package_of_script` finds the package. Only the scripts' parents change (`bunx.exe`, `bun.exe`, `<bin>.exe`).
2. **bun without node on PATH, or with `--bun`, makes the "node" a bun.** The child is `%TEMP%\bun-node-<bunhash>\node.exe` (argv0 `node`, the script path after it, exactly the node shape) or, from the global shim with no node, `...\bun.exe` with argv0 `bun` and the script path. The `node_script` rule needs to accept program name `bun` as well as `node` for that second case.
3. **bun in-process runs carry no script path.** `bunx --bun <pkg>`, `bun run <file>` and `bun <file>` leave one process, `bun.exe`/`bunx.exe`, with the spec or path in its own argv. Name it from the first positional after bun's options: the package spec for `bunx`/`bun x` (strip `@version`, keep `@scope/name`), the script path for `bun run <path>` (`package_of_script`).
4. **deno never spawns node or a child runtime.** `deno run npm:@scope/name@ver`, `deno x npm:...` and the `deno install -g` shim (`deno "run" ... "npm:@scope/name@ver" %*`) are one `deno.exe` process whose argv carries the specifier, not a path. Name the harness from the `npm:` specifier (documented, not probed). The cache path would name the package too (`...\npm\registry.npmjs.org\@scope\name\<ver>\`), but it does not appear in argv, and it has no `node_modules` folder.
5. **Non-harness runs name nothing:** `bun run dev`, `bun test`, `bunx vite`, `deno task dev`, `deno test` carry a script name or a package that is in no manifest. A package named by an arbitrary dev dependency is not a harness unless `agent_of_package` knows it.

## Existing code (code, commit `252633f1`)

- `crates/core/src/profiles/detect.rs`: `node_script(argv)` returns None unless `program_name(argv[0]) == "node"`; skips node's value-taking options (`NODE_VALUE_OPTIONS`, `_` read as `-`); stops at `--`; `agent_of_node` calls `agents.agent_of_package(&package_of_script(script))`. `package_of_script` takes the folder after the last `node_modules`, with its `@scope/` when it has one. `agent_in` calls it only when the chain's name is `node`.
- So a `bun` that really runs node needs no change. What is new: the chain names `bun`/`bunx`/`deno`/`node` (a bun-node shim), and the input is either a spec or a path.

## bun: what ran (this PC, bun 1.4.2, node 22 on PATH unless said; `Get-CimInstance Win32_Process`, process trees sampled every 250 ms)

Setup: `bun` is `...\WinGet\Links\bun.exe` and `bunx.exe`, both symlinks to `...\Oven-sh.Bun_...\bun-windows-x64\bun.exe`. The image path a probe saw was the **Links path**, and the file name tells `bun` from `bunx`. Probe package: `http-server` (published, harmless, bound to 127.0.0.1) and `cowsay`, `@antfu/ni`. All probe files and `BUN_INSTALL`/cache in `%TEMP%\marshell-scout\bun-deno\`. (The bunx temp folders below land in the real `%TEMP%`; `BUN_TMPDIR` did not move them.)

| Shape | Process tree (parent > child) with argv | Script on disk |
|---|---|---|
| `bunx http-server -a .. -p ..` | `bunx.exe http-server -a .. -p ..` > (short-lived `bun.exe add http-server@latest --no-summary --no-cache --force`, seen on the first run) and > `node.exe` argv `node "%TEMP%\bunx-<id>-http-server@latest\node_modules\http-server\bin\http-server" -a .. -p ..` | `%TEMP%\bunx-<id>-<pkg>@latest\node_modules\<pkg>\...` |
| `bunx @antfu/ni --version` (scoped) | same shape | folder `%TEMP%\bunx-<id>-@antfu\ni@latest\node_modules\@antfu\ni\` (the scope is part of the temp folder name too, and `node_modules\@antfu\ni` is kept) |
| `bunx --bun http-server ..` | **one process**: `bunx.exe --bun http-server -a .. -p ..`; no child, no script path | in-process |
| `bunx` with no node on PATH | `bunx.exe http-server ..` > `bun.exe` (Links path) argv `bun "%TEMP%\bunx-<id>-http-server@latest\node_modules\http-server\bin\http-server" ..` | same |
| `bunx -p http-server http-server ..` | `bunx.exe -p http-server http-server ..` > `node.exe` (script from the project's own `node_modules`, since bunx looks locally first) | project `node_modules\http-server\bin\http-server` |
| `bun x http-server ..` | `bun.exe x http-server ..` > `node.exe` argv `node "<proj>\node_modules\http-server\bin\http-server" ..` (local copy preferred, as for `bunx`) | project `node_modules` |
| `bun install -g http-server`, then `http-server.exe` | `<BUN_INSTALL>\bin\http-server.exe -a ..` > `node.exe` argv `node "<BUN_INSTALL>\install\global\node_modules\http-server\bin\http-server" ..` | `%BUN_INSTALL%\install\global\node_modules\<pkg>\...` (default `BUN_INSTALL` is `~\.bun`, so `~\.bun\install\global\node_modules\...`; `install --help`, `~\.bun\install` exists on this PC) |
| same, no node on PATH | `http-server.exe` > `bun.exe` (Links path) argv `bun "<...global\node_modules\http-server\bin\http-server>" ..` | same |
| `bun run http-server ..` (a package bin in a project) | `bun.exe run http-server ..` > `node.exe` argv `node "<proj>\node_modules\http-server\bin\http-server" ..` | project `node_modules` |
| `bun run serve` (package.json script `http-server ..`) | `bun.exe run serve` > `<proj>\node_modules\.bin\http-server.exe ..` > `node.exe node "<proj>\node_modules\http-server\bin\http-server" ..` | project `node_modules` |
| `bun run --bun serve`, `bun --bun run serve`, or `bun run serve` with no node on PATH | as above, but the last process is `%TEMP%\bun-node-744846f84\node.exe` (the image name is `node.exe`, the folder name says it is bun; `744846f84` is the bun build hash from `bun --version`'s revision), argv still `node "<script path>" ..` | project `node_modules` |
| `bun run node_modules\http-server\bin\http-server ..` / `bun <file>` | **one process**: `bun.exe run <path> ..`; bun runs the file in itself; no child | path in bun's own argv |

Other bun facts:

- **this PC:** the `.bin\<name>.exe` and global `bin\<name>.exe` are 8 KB launchers (not `.cmd`) next to a `<name>.bunx` file, which is UTF-16 and holds the script path with a trailing `node`/`bun` word. The launcher starts the runtime with argv `node "<script>"` (or `bun "<script>"` without node), then the user's args. **bun does not re-exec itself**; no process is a second `bun.exe` besides the `add` helper child `bunx` starts.
- **this PC:** every spawned runtime has argv0 as a bare `node` or `bun`, never a full path, but `program_name` already reduces a path to its name.
- **this PC:** installing a local `file:` package failed to link bins (`Failed to install 1 package`), so the global-install probe used published `cowsay` and `http-server`. Not a concern for harnesses.
- **documented** https://bun.sh/docs/cli/bunx : "If an executable is marked with `#!/usr/bin/env node`, Bun spins up a `node` process to execute the file. To run the executable with Bun's runtime instead, pass the `--bun` flag" (before the name). `bunx` checks a local install first, then installs into a global cache. `-p`/`--package <pkg>` names the package when the bin differs: `bunx --package @angular/cli ng`. A `#!/usr/bin/env bun` shebang runs in bun (**not probed**, no such package used).
- Not probed: `bunx` of a package whose bin is a **native binary** (`claude`, `codex`): there the first child is the native `.exe` and the harness is named by its program name, not by this rule.

### bun options that take a value (this PC, `bun run --help`, `bun x --help`, `bun install --help`, bun 1.4.2)

Both `--opt value` and `--opt=value` work (**this PC**: `bun --cwd <dir> -e ...` and `--cwd=<dir>` both printed the dir). Help prints them as `=<val>`.

- `bun run` / bare `bun` flags: `--elide-lines`, `-F/--filter`, `--shell`, `--watch-kill-signal`, `-r/--preload`, `--require`, `--import`, `--inspect`, `--inspect-wait`, `--inspect-brk`, `--cpu-prof-name`, `--cpu-prof-dir`, `--cpu-prof-interval`, `--heap-prof-name`, `--heap-prof-dir`, `--heap-prof-interval`, `--install`, `-e/--eval`, `-p/--print`, `--port`, `--conditions`, `--fetch-preconnect`, `--max-http-header-size`, `--dns-result-order`, `--redirect-warnings`, `--disable-warning`, `--title`, `--unhandled-rejections`, `--console-depth`, `--user-agent`, `--cron-title`, `--cron-period`, `--main-fields`, `--extension-order`, `--tsconfig-override`, `-d/--define`, `--drop`, `--feature`, `-l/--loader`, `--jsx-factory`, `--jsx-fragment`, `--jsx-import-source`, `--jsx-runtime`, `--env-file`, `--cwd`, `-c/--config`.
- `bunx` / `bun x`: only `-p/--package <package>` takes a value; `--bun`, `--no-install`, `--verbose`, `--silent` do not. Flags after the package name go to the package. `bun x` also accepts the run flags above (a leading `--bun` before `x`). **Caveat:** `bunx -p X bin` makes the package `X`, and `bin` is the binary, not the package.
- `bun install` / `add` (for `bun install -g <pkg>`, which runs once, never the harness): `-c/--config`, `--ca`, `--cafile`, `--cache-dir`, `--cwd`, `--backend`, `--registry`, `--concurrent-scripts`, `--network-concurrency`, `--omit`, `--linker`, `--minimum-release-age`, `--cpu`, `--os`, `-F/--filter`, `--catalog`.
- Flags with `-e`/`-p` (`bun -e`, `bun --print`) run no script file.
- The list is bun 1.4.2's and drifts between releases; a parser should skip any `-x` word it doesn't know and read an unknown option as flag-only, as `node_script` does for node.

## deno: documented only (deno not installed)

- **`deno run npm:<pkg>`:** documented (https://docs.deno.com/runtime/fundamentals/node/): specifier `npm:name@version/subpath`, e.g. `deno run -R -E npm:cowsay@1.5.0/cowthink` "runs the `cowthink` binary from the same package"; "Deno downloads the package on first run and stores it in a global cache"; **no `node_modules` unless** `--node-modules-dir` is given: "Deno instead resolves npm packages from a central global cache and does not create a `node_modules` directory". Deno runs it in its own process (it is a runtime, not a launcher); no node child is documented, and no source says otherwise. The command line is `deno run [opts] npm:@scope/name@ver args`, i.e. a **specifier**, not a path. A scoped name is `npm:@scope/name[@ver][/bin]`.
- **`deno x`:** exists. https://docs.deno.com/runtime/reference/cli/x/ : `deno x npm:create-vite my-app`, `deno x jsr:@std/http/file-server`, "`deno x npm:<package>` runs the package's default binary"; `deno x -p typescript tsc` (Deno 2.8+) or the older `deno x typescript/tsc`; `deno x --install-alias` makes a `dx` binary (so the process name may be `dx`; `--install-alias=<name>` renames it). Flags with a value there: `--package/-p`, `--node-modules-dir[=mode]`, `--allow-scripts[=..]`; `--reload/-r` takes an optional list.
- **`deno install -g npm:<pkg>`:** https://docs.deno.com/runtime/reference/cli/install/ : "creates a thin, executable shell script which invokes `deno` using the specified CLI flags and main module", placed in `<root>\bin` (`--root`, else `DENO_INSTALL_ROOT`, else `$HOME/.deno`), so `%USERPROFILE%\.deno\bin`. Source (https://raw.githubusercontent.com/denoland/deno/main/cli/tools/installer/global.rs, as read on 2026-12-08, no commit pinned): on Windows it writes `<name>.cmd` with `"% generated by deno install %\n@deno {} %*\n"` where the args are each quoted: `"run" <permission flags> "npm:<pkg>@<ver>" <user args>`, and an extension-less sh script `deno <args> "$@"`; no `.ps1`. For a package whose bin is a native binary it writes `@"<native path>" %*` instead (the harness is then named by that program). Bare names are turned into `npm:<req>` by `install_global`. `-n/--name` renames the shim.
  - So the chain is `cmd.exe` (the shim) > `deno.exe run ... npm:@scope/name@ver`, or a shell > shim > `deno.exe`. The `.cmd` argv holds the specifier.
- **Cache:** documented (https://docs.deno.com/runtime/getting_started/installation/, via context7 `/denoland/docs`): default `%LOCALAPPDATA%\deno`, overridden by `DENO_DIR`, `deno info` prints it. The npm folder is `<DENO_DIR>\npm\<registry>\<name>\<version>[_<copy>]\` (source: https://docs.rs/crate/deno_cache_dir/0.37.0/source/npm.rs: `@types/chalk/5.0.1/`, `some-package/5.0.1_1/`, registry folder from `registry.npmjs.org`; names with uppercase letters become `_<base32>`, which npm names can't start with). The package name is in the path, with its scope as a folder and **no** `node_modules` segment, so `package_of_script` would not match it; an added rule would read `...\npm\registry.npmjs.org\[@scope\]name\<version>`. With `--node-modules-dir` the layout is a local `node_modules` (isolated: `.deno\<name>@<ver>\node_modules\<name>`; docs say "content-addressed `.deno/` directory"; **not probed**).
- **`deno run` value options** (https://docs.deno.com/runtime/reference/cli/run/): `--cert`, `--conditions`, `-c/--config`, `--env-file`, `--ext`, `--import-map`, `--location`, `--min-dep-age`, `--node-modules-linker`, `--preload`, `--require`, `--seed`, `--v8-flags`, `--watch-exclude`; **optional value, written with `=` (assumed, not verified)** (a bare word after them is the script): `--check`, `--coverage`, `--hmr`, `--inspect`, `--inspect-brk`, `--inspect-wait`, `--lock`, `--no-check`, `--node-modules-dir`, `--reload/-r`, `--watch`, `--allow-*`/`--deny-*` (`--allow-read=/etc`; a bare `--allow-read` takes none). The docs table does not state whether space-separated values (`--config deno.json`) work for every option; assume they do for the required-value ones (clap convention; **not verified** here, deno not installed). No-value: `-A`, `--no-prompt`, `--no-remote`, `--no-npm`, `--cached-only`, `--frozen-lockfile`, `--no-lock`, `--no-config`, `--no-code-cache`, `--no-clear-screen`, `--unsafely-ignore-certificate-errors`, `--use-env-proxy`, `--vendor`. The script is the first non-option word, a path or a URL or `npm:`/`jsr:` specifier. Words after the script are its arguments.
- **deno run without a package:** `deno run main.ts`, `deno task dev`, `deno test`, `deno serve` carry a file, task name or subcommand; none carries an `npm:` specifier of a harness unless the file is one.

## Non-harness runs (this PC, bun 1.4.2)

- `bunx http-server`, `bun run serve`: dev server, tree above; the script's package is `http-server`, not in the agent manifests, so `agent_of_package` returns None and nothing is named. `bunx @antfu/ni`, `bunx cowsay`: same, quick.
- `bun test`, `bun run dev`, `bun build`, `bun install`: one `bun.exe` with a subcommand and no package; they name nothing.
- A name of a bun/deno-run package that is also an installed harness's package (e.g. a project that depends on a harness SDK) would name a harness too, by the same rule as node; that is `agent_of_package`'s existing limit, not new.

## Suggested rule (not code; a note for #422)

1. Treat as a bun/deno process: program `bun`, `bunx`, `deno`, `dx`, and, for a node process, the same `node` rule as now (it covers the `bun-node-<hash>\node.exe` shim, since argv0 is `node`).
2. For `bun`/`bunx` argv: skip options (value list above, `-p/--package` takes the package for `bunx`); for subcommands `x`/`run`/`exec`, read the first positional.
   - `bunx`/`bun x`: the positional is a package spec: drop `@version`/`@tag` after the name (keep a leading `@scope/`), the package is that name; with `-p/--package`, the package is its value and the positional is a bin name.
   - `bun run <word>`: if it has a path separator or an extension, it is a script path, give it to `package_of_script`; else it is a package.json script or bin name and is named by nothing.
   - `bun <word>` with no subcommand: a script path, same as above.
3. For `deno` argv: `run` or `x` subcommand, skip options, read the first positional; if it starts with `npm:`, strip it, strip `@version` after the name and `/bin` after that (keep a leading `@scope/`), and give the package to `agent_of_package`. For a path, read the part after the last `\npm\<registry>\` too.
4. With node the shell sees `node`; with bun-as-node/`bun` the same `package_of_script` applies; `agent_in` must call it for `bun` as well as `node`.

## Unknown

- All deno behaviour at run time (the real argv of `deno x`, `dx`, the `.cmd` shim, the cache folder on disk, whether `deno install -g npm:...` of a native-bin package skips deno): deno is not installed here and I did not install it.
- bun's global shim for a package that has a `bun` shebang, and any harness's real launcher (claude, codex, copilot, qwen, gemini), not run: no harness was installed or launched.
- Whether bun's `bun-node-<hash>` shim exists on another bun version: the hash `744846f84` is this bun's build.
- The leftover folders `%TEMP%\bunx-<id>-cowsay@latest`, `-http-server@latest`, `-@antfu\ni@latest` and `%TEMP%\bun-node-744846f84` (this probe's bun runs; the `<id>` is stable across runs, so a person's earlier bunx runs of the same package may share them) were not deleted.
