<#
.SYNOPSIS
Starts and stops the dev Marshell app for a live check, with every home redirected to a scratch folder.

.DESCRIPTION
start: creates <Scratch>\mh (MARSHELL_HOME), <Scratch>\cc (CLAUDE_CONFIG_DIR, for the Claude sessions the
       check starts and the transcripts History copies), <Scratch>\cx (CODEX_HOME, so History never reads the
       real ~/.codex) and <Scratch>\home\Marshell\proj\.claude\settings.local.json seeded with {}
       (MARSHELL_CLAUDE_SETTINGS, where Marshell installs Claude's hooks, so onboarding's "Set up" never writes the
       real ~/.claude; proj sits in the scratch default folder, where a dev build may write its instruction files), starts
       `pnpm tauri dev` in this checkout through the machine-wide cargo lock (.claude/hooks/cargo-lock.mjs) with CDP
       on 127.0.0.1:9333, and records the root PID (the lock's node.exe) in <Scratch>\pids.json.
       -Seed <folder> first copies <folder>\cc and <folder>\cx into them, so the app finds them on its first run.
tree:  prints the process tree under the recorded root PID and stops nothing.
stop:  prints the tree and stops it by PID, leaves first. If the tree holds an agent CLI (claude.exe,
       codex.exe, node_repl.exe), nothing is stopped unless every such PID is named in -AlsoStop:
       the person may be using the dev window, and their sessions are not the check's to end.
Nothing here deletes a folder. With -CodexAuth, start copies ~/.codex/auth.json into the scratch CODEX_HOME
       and stop deletes that copy. -CodexHome <short path> puts CODEX_HOME there instead of <Scratch>\cx; that
       folder is deleted with the scratch folder at the end of the work.
       start always creates <Scratch>\home\.gemini, with Desktop, Documents and Downloads beside it (the system's
       file dialogs open there), and starts the app with USERPROFILE=<Scratch>\home, so agy and
       the core's reads and writes of agy's settings.json use the scratch home; CARGO_HOME and RUSTUP_HOME are pinned
       to the real ones first. start and restart also set MARSHELL_DOWNLOADS to <Scratch>\home\Downloads, where
       "Save screenshot" then writes (the core's Downloads folder doesn't follow USERPROFILE), and
       MARSHELL_DEFAULT_FOLDER to <Scratch>\home\Marshell, the default folder the app then makes and starts
       shells in (the home folder Windows reports doesn't follow USERPROFILE either), and QWEN_HOME to
       <Scratch>\home\.qwen (Qwen reads it before the profile), and MARSHELL_LIVE_CHECK=1 (without it a dev build
       ignores every scratch home and writes no config). With -AgyAuth, it also copies ~/.gemini/oauth_creds.json and google_accounts.json into
       <Scratch>\home\.gemini (nothing else), and stop deletes those two copies.
       With -QwenFake, start also runs fake-openai.mjs (a scripted OpenAI-compatible model on 127.0.0.1:-QwenPort,
       logging every request to <Scratch>\qwen-fake.jsonl), points OPENAI_BASE_URL, OPENAI_API_KEY and OPENAI_MODEL
       at it for the app and its tabs, and writes <Scratch>\home\.qwen\settings.json selecting that provider, so
       Qwen Code starts with no account. stop ends the fake model by its recorded PID.
       start always sets COPILOT_HOME=<Scratch>\home\.copilot, or the new, empty folder -CopilotHome names (for a
       Copilot home outside the user profile; deleted with the scratch folder at the end of the work). With -CopilotFake, it also runs a second fake model on
       -CopilotPort (log <Scratch>\copilot-fake.jsonl), sets Copilot CLI's BYOK variables for it (COPILOT_PROVIDER_*,
       COPILOT_MODEL, COPILOT_OFFLINE) and COPILOT_CACHE_HOME=<Scratch>\copilot-cache, and writes
       <Scratch>\home\.copilot\settings.json with auto-update and the taskbar helper off, so Copilot CLI starts with
       no sign-in (slice 6n1 decision 6). stop ends it by its recorded PID.
       With -CodexHomeWide, start makes no cx folder and sets CODEX_HOME=<Scratch> itself, the folder that holds the
       scratch USERPROFILE (home) and the scratch MARSHELL_HOME (mh), to show the config guard refusing a home that
       wide (slice 6s decision 6). <Scratch> must then be outside the real user profile, for example C:\lc-6s-wide:
       the guard always allows the real profile, so under %TEMP% nothing would be refused.
restart: starts `pnpm tauri dev` again on a scratch that start used and stop has stopped, with the homes pids.json
       records. It creates and copies nothing (no sign-in copy, no fake model), logs to dev2.out.log and
       dev2.err.log, and records the new root PID.

.EXAMPLE
pwsh -NoProfile -File live-check.ps1 start -Scratch C:\Users\me\AppData\Local\Temp\lc-5b-1
pwsh -NoProfile -File live-check.ps1 tree  -Scratch C:\Users\me\AppData\Local\Temp\lc-5b-1
pwsh -NoProfile -File live-check.ps1 stop  -Scratch C:\Users\me\AppData\Local\Temp\lc-5b-1 -AlsoStop 1234
#>
param(
    [Parameter(Mandatory, Position = 0)][ValidateSet('start', 'tree', 'stop', 'restart')][string]$Mode,
    [Parameter(Mandatory)][string]$Scratch,
    [int[]]$AlsoStop = @(),
    # start only: a folder whose cc and cx subfolders are copied into the scratch CLAUDE_CONFIG_DIR and CODEX_HOME.
    [string]$Seed,
    # start only: copies ~/.codex/auth.json (and nothing else) into the scratch CODEX_HOME, so a real Codex can sign in.
    # stop deletes that one copy once the tree is gone.
    [switch]$CodexAuth,
    # start only: a new, short literal folder (at most 60 characters) to use as CODEX_HOME instead of <Scratch>\cx.
    # Codex 0.163 can't start its app-server under a longer one ("path must be shorter than SUN_LEN").
    [string]$CodexHome,
    # start only: CODEX_HOME is <Scratch> itself, a folder that holds the scratch profile and the scratch Marshell home.
    # <Scratch> must be outside the real user profile.
    [switch]$CodexHomeWide,
    # start only: copies ~/.gemini/oauth_creds.json and google_accounts.json (and nothing else) into the scratch
    # USERPROFILE's .gemini, so a real agy can sign in; stop deletes the two copies.
    [switch]$AgyAuth,
    # start only: runs the fake model for Qwen Code (slice 6l1 decision 8); stop ends it.
    [switch]$QwenFake,
    [int]$QwenPort = 47612,
    # start only: runs the fake model for Copilot CLI (slice 6n1 decision 6); stop ends it.
    [switch]$CopilotFake,
    [int]$CopilotPort = 47613,
    # start only: a new literal folder to use as COPILOT_HOME instead of <Scratch>\home\.copilot, for a Copilot home
    # outside the user profile (slice 6n2 decision 4).
    [string]$CopilotHome,
    # The checkout to run; defaults to the one holding this script.
    [string]$Repo = (Join-Path $PSScriptRoot '..\..\..'),
    [int]$Port = 9333
)
$ErrorActionPreference = 'Stop'
$AgentNames = @('claude.exe', 'codex.exe', 'node_repl.exe', 'agy.exe', 'copilot.exe')
# Why: the dev app's Rust build would run beside another agent's and run rustc out of memory (#259), and this script
# starts it out of the routing hook's sight; the lock holds its slot until stop ends the tree.
$CargoLock = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\hooks\cargo-lock.mjs'))

if (-not [System.IO.Path]::IsPathRooted($Scratch)) { throw "Scratch must be an absolute path: $Scratch" }
# In PowerShell 7, GetFullPath also expands 8.3 short names (C:\Users\JANEDO~1) in the part that exists.
$Scratch = [System.IO.Path]::GetFullPath($Scratch).TrimEnd('\')
if ($CodexHome) {
    if (-not [System.IO.Path]::IsPathRooted($CodexHome)) { throw "CodexHome must be an absolute path: $CodexHome" }
    $CodexHome = [System.IO.Path]::GetFullPath($CodexHome).TrimEnd('\')
    if ($CodexHome.Length -gt 60) { throw "CodexHome is $($CodexHome.Length) characters; Codex needs at most 60: $CodexHome" }
}
if ($CopilotHome) {
    if (-not [System.IO.Path]::IsPathRooted($CopilotHome)) { throw "CopilotHome must be an absolute path: $CopilotHome" }
    $CopilotHome = [System.IO.Path]::GetFullPath($CopilotHome).TrimEnd('\')
}
foreach ($real in @("$HOME\.marshell", "$HOME\.claude", "$HOME\.codex", "$HOME\.gemini", "$HOME\.qwen", "$HOME\.copilot")) {
    $r = [System.IO.Path]::GetFullPath($real).TrimEnd('\')
    foreach ($path in @($Scratch, $CodexHome, $CopilotHome) | Where-Object { $_ }) {
        if ($path -ieq $r -or $path.StartsWith("$r\", 'OrdinalIgnoreCase')) { throw "$path is inside a real config folder: $real" }
    }
}
if ((Split-Path $Scratch -Leaf) -ieq '.marshell') { throw 'Never name the scratch folder .marshell.' }
if ($CodexHomeWide) {
    if ($Mode -ne 'start') { throw '-CodexHomeWide is for start only.' }
    if ($CodexHome -or $CodexAuth -or $Seed) { throw '-CodexHomeWide makes CODEX_HOME the scratch folder itself; it does not go with -CodexHome, -CodexAuth or -Seed.' }
    # The config guard always allows the real profile (dirs::home_dir, not USERPROFILE), so a wide home inside it
    # is written like any other profile file and no refusal shows.
    $realHome = [System.IO.Path]::GetFullPath($HOME).TrimEnd('\')
    if ($Scratch -ieq $realHome -or $Scratch.StartsWith("$realHome\", 'OrdinalIgnoreCase')) {
        throw "-CodexHomeWide needs a scratch folder outside the user profile ($realHome), such as C:\lc-6s-wide: $Scratch"
    }
}
$PidsFile = Join-Path $Scratch 'pids.json'

function Get-Tree([int]$RootPid) {
    # PIDs 0 and 4 are the idle process and the kernel: every process descends from them.
    if ($RootPid -le 4) { throw "Refusing to walk the tree from PID $RootPid." }
    $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, Name, CreationDate, CommandLine
    $byId = $all | Group-Object ProcessId -AsHashTable -AsString
    $byParent = $all | Group-Object ParentProcessId -AsHashTable -AsString
    $root = $all | Where-Object ProcessId -eq $RootPid
    if (-not $root) { return @() }
    $out = [System.Collections.Generic.List[object]]::new()
    $walk = {
        param($p, $depth)
        # Qwen Code runs as node.exe (cli-entry.js, then cli.js twice); only the topmost Qwen node counts as the agent.
        $parent = @($byId["$($p.ParentProcessId)"])[0]
        $qwen = $p.Name -ieq 'node.exe' -and $p.CommandLine -match 'qwen-code' -and
            -not ($parent -and $parent.Name -ieq 'node.exe' -and $parent.CommandLine -match 'qwen-code')
        $agent = ($AgentNames -contains $p.Name.ToLowerInvariant()) -or $qwen
        $out.Add([pscustomobject]@{ Depth = $depth; Name = $p.Name; PID = [int]$p.ProcessId; Parent = [int]$p.ParentProcessId; Agent = $agent })
        foreach ($c in @($byParent["$($p.ProcessId)"])) {
            # A child created before its parent is a reused parent PID, not a real child.
            if ($c -and $c.ProcessId -ne $p.ProcessId -and $c.CreationDate -ge $p.CreationDate) { & $walk $c ($depth + 1) }
        }
    }
    & $walk $root 0
    return $out
}

function Read-Record {
    if (-not (Test-Path -LiteralPath $PidsFile)) { throw "No $PidsFile; was start run with this Scratch?" }
    $rec = Get-Content -LiteralPath $PidsFile -Raw | ConvertFrom-Json
    $p = Get-CimInstance Win32_Process -Filter "ProcessId = $($rec.root)" -Property Name, CreationDate
    # Write-Host, not Write-Output: output would become part of the return value, so the caller would get a
    # non-null record and walk the tree from PID 0, the whole machine.
    if (-not $p) { Write-Host "Root PID $($rec.root) is no longer running."; return $null }
    # ConvertFrom-Json may already have turned `created` into a DateTime; compare as times either way.
    $recorded = ([datetime]$rec.created).ToUniversalTime()
    if ($p.Name -ne $rec.name -or [math]::Abs(($p.CreationDate.ToUniversalTime() - $recorded).TotalMilliseconds) -gt 1) {
        throw "PID $($rec.root) is now a different process ($($p.Name)); not touching it."
    }
    return $rec
}

# The copied sign-ins are the only files removed here: known literal names in the recorded scratch homes.
function Remove-AuthCopy($rec) {
    if ($rec.codexAuth -and $rec.codexHome) {
        $authCopy = Join-Path $rec.codexHome 'auth.json'
        if (Test-Path -LiteralPath $authCopy) {
            Remove-Item -LiteralPath $authCopy -Force
            Write-Output "Deleted the copied Codex sign-in: $authCopy"
        }
    }
    if ($rec.agyAuth -and $rec.agyHome) {
        foreach ($name in @('oauth_creds.json', 'google_accounts.json')) {
            $copy = Join-Path $rec.agyHome ".gemini\$name"
            if (Test-Path -LiteralPath $copy) {
                Remove-Item -LiteralPath $copy -Force
                Write-Output "Deleted the copied agy sign-in: $copy"
            }
        }
    }
}

function Start-FakeModel([int]$FakePort, [string]$Name) {
    $fake = Start-Process -FilePath 'node' -ArgumentList "`"$(Join-Path $PSScriptRoot 'fake-openai.mjs')`"", $FakePort, "`"$(Join-Path $Scratch "$Name.jsonl")`"" `
        -NoNewWindow -PassThru -RedirectStandardOutput (Join-Path $Scratch "$Name.out.log") -RedirectStandardError (Join-Path $Scratch "$Name.err.log")
    [ordered]@{ pid = $fake.Id; port = $FakePort }
}

# A fake model runs outside the app's tree: it is stopped by its recorded PID, after checking it is still that process.
function Stop-FakeModel($fakeRec, [string]$For) {
    if (-not $fakeRec.pid) { return }
    $p = Get-CimInstance Win32_Process -Filter "ProcessId = $($fakeRec.pid)" -Property Name, CreationDate, CommandLine
    if (-not $p) { Write-Output "The fake model for $For (pid $($fakeRec.pid)) is already gone."; return }
    if ($p.Name -ne 'node.exe' -or $p.CommandLine -notlike '*fake-openai.mjs*') {
        Write-Output "PID $($fakeRec.pid) is now $($p.Name), not the fake model; not touching it."; return
    }
    Stop-Process -Id $fakeRec.pid -Force
    Write-Output "Stopped the fake model for $For, pid $($fakeRec.pid)."
}

function Stop-FakeModels($rec) {
    Stop-FakeModel $rec.qwenFake 'Qwen'
    Stop-FakeModel $rec.copilotFake 'Copilot'
}

# Sets the homes the app and its tabs read and starts `pnpm tauri dev`. Returns the root PID and its creation time.
# Write-Host here, not Write-Output: output would become part of the return value.
function Start-DevApp([string]$RepoPath, $Homes, [string]$LogName) {
    $env:MARSHELL_HOME = $Homes.marshellHome
    $env:CLAUDE_CONFIG_DIR = $Homes.claudeConfigDir
    $env:CODEX_HOME = $Homes.codexHome
    $env:MARSHELL_CLAUDE_SETTINGS = $Homes.claudeSettings
    $env:COPILOT_HOME = $Homes.copilotHome
    # Cargo and rustup find their homes through USERPROFILE too; keep the real ones for the build.
    if (-not $env:CARGO_HOME) { $env:CARGO_HOME = Join-Path $HOME '.cargo' }
    if (-not $env:RUSTUP_HOME) { $env:RUSTUP_HOME = Join-Path $HOME '.rustup' }
    $env:USERPROFILE = $Homes.agyHome
    # Qwen Code and the core read QWEN_HOME before the profile, so one in the caller's env would reach a real Qwen home.
    # This one is the scratch profile's .qwen, where -QwenFake writes its settings.
    $env:QWEN_HOME = Join-Path $Homes.agyHome '.qwen'
    Write-Host "QWEN_HOME=$($env:QWEN_HOME)"
    # The core asks the system for the Downloads folder, which doesn't follow USERPROFILE: a page's screenshot would
    # land in the person's real Downloads. start made this folder; restart finds it there.
    $env:MARSHELL_DOWNLOADS = Join-Path $Homes.agyHome 'Downloads'
    Write-Host "MARSHELL_DOWNLOADS=$($env:MARSHELL_DOWNLOADS)"
    # The core's default folder is <home>\Marshell, and it asks the system for the home folder, which doesn't follow
    # USERPROFILE: the app would make Marshell in the person's real profile. The app makes this folder itself.
    $env:MARSHELL_DEFAULT_FOLDER = Join-Path $Homes.agyHome 'Marshell'
    Write-Host "MARSHELL_DEFAULT_FOLDER=$($env:MARSHELL_DEFAULT_FOLDER)"
    # Why: without it a dev build ignores every home above and writes no config (#307).
    $env:MARSHELL_LIVE_CHECK = '1'
    Write-Host 'MARSHELL_LIVE_CHECK=1'
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=$Port"
    # NO_COLOR here is the calling tool's own environment, not the person's: tabs would inherit it and CLIs would
    # drop colour (Qwen's /theme refuses to change). The app never sets it, so a real user's NO_COLOR still
    # reaches their tabs; only the live check's copy is cleared.
    # A tool running inside Windows Terminal passes WT_SESSION and WT_PROFILE_ID on, and a CLI in a tab then takes
    # the tab for Windows Terminal (Copilot CLI offered to set it up). Issue #100 tracks the app's own fix.
    foreach ($name in 'NO_COLOR', 'WT_SESSION', 'WT_PROFILE_ID') {
        if (Test-Path "Env:$name") {
            Remove-Item "Env:$name" -ErrorAction SilentlyContinue
            Write-Host "$name cleared"
        }
    }
    # Through the cargo lock, which runs pnpm and frees its slot when stop ends the tree; it waits while another build
    # holds the slot, and says so in the .err.log.
    $proc = Start-Process -FilePath 'node' -ArgumentList "`"$CargoLock`"", 'pnpm', 'tauri', 'dev' -WorkingDirectory $RepoPath `
        -NoNewWindow -PassThru -RedirectStandardOutput (Join-Path $Scratch "$LogName.out.log") `
        -RedirectStandardError (Join-Path $Scratch "$LogName.err.log")
    $root = Get-CimInstance Win32_Process -Filter "ProcessId = $($proc.Id)" -Property Name, CreationDate
    [pscustomobject]@{ Id = $proc.Id; Name = $root.Name; Created = $root.CreationDate.ToUniversalTime().ToString('o') }
}

function Show-Tree($tree) {
    $tree | ForEach-Object { '{0}{1}  pid {2}  parent {3}' -f ('  ' * $_.Depth), $_.Name, $_.PID, $_.Parent } | Write-Output
}

switch ($Mode) {
    'start' {
        if ((Test-Path -LiteralPath $Scratch) -and (Get-ChildItem -LiteralPath $Scratch -Force | Select-Object -First 1)) {
            throw "Scratch is not empty: $Scratch. Use a new literal path; never delete an old one to reuse it."
        }
        if (-not (Test-Path -LiteralPath $Scratch)) { New-Item -ItemType Directory -Path $Scratch | Out-Null }
        $mh = New-Item -ItemType Directory -Path (Join-Path $Scratch 'mh')
        $cc = New-Item -ItemType Directory -Path (Join-Path $Scratch 'cc')
        if ($CodexHomeWide) {
            # No cx folder: CODEX_HOME, the record and the printed line all name the scratch folder itself.
            $cx = Get-Item -LiteralPath $Scratch
        } elseif ($CodexHome) {
            if ((Test-Path -LiteralPath $CodexHome) -and (Get-ChildItem -LiteralPath $CodexHome -Force | Select-Object -First 1)) {
                throw "CodexHome is not empty: $CodexHome. Use a new literal path."
            }
            $cx = if (Test-Path -LiteralPath $CodexHome) { Get-Item -LiteralPath $CodexHome } else { New-Item -ItemType Directory -Path $CodexHome }
        } else {
            $cx = New-Item -ItemType Directory -Path (Join-Path $Scratch 'cx')
        }
        if ($Seed) {
            foreach ($pair in @(@('cc', $cc), @('cx', $cx))) {
                $from = Join-Path $Seed $pair[0]
                if (Test-Path -LiteralPath $from) { Copy-Item -Path (Join-Path $from '*') -Destination $pair[1].FullName -Recurse }
            }
        }
        if ($CodexAuth) {
            $auth = Join-Path $HOME '.codex/auth.json'
            if (-not (Test-Path -LiteralPath $auth)) { throw "No Codex sign-in to copy: $auth" }
            Copy-Item -LiteralPath $auth -Destination (Join-Path $cx.FullName 'auth.json')
        }
        # Always a scratch home: agy has no home variable of its own, and the app writes agy's settings.json.
        $agyHome = (New-Item -ItemType Directory -Path (Join-Path $Scratch 'home')).FullName
        $gemini = (New-Item -ItemType Directory -Path (Join-Path $agyHome '.gemini')).FullName
        # The system's file dialogs start in these; without them Browse... says "Desktop is unavailable".
        foreach ($known in 'Desktop', 'Documents', 'Downloads') { New-Item -ItemType Directory -Path (Join-Path $agyHome $known) | Out-Null }
        if ($AgyAuth) {
            foreach ($name in @('oauth_creds.json', 'google_accounts.json')) {
                $from = Join-Path $HOME ".gemini\$name"
                if (-not (Test-Path -LiteralPath $from)) { throw "No agy sign-in to copy: $from" }
                Copy-Item -LiteralPath $from -Destination (Join-Path $gemini $name)
            }
        }
        $fakeRec = $null
        if ($QwenFake) {
            $qwenDir = (New-Item -ItemType Directory -Path (Join-Path $agyHome '.qwen')).FullName
            Set-Content -LiteralPath (Join-Path $qwenDir 'settings.json') -Encoding utf8NoBOM `
                -Value '{ "security": { "auth": { "selectedType": "openai" } }, "model": { "name": "marshell-fake" }, "general": { "enableAutoUpdate": false } }'
            # Without enableAutoUpdate false, a Qwen session that found a newer version updates the real install
            # when it exits. The variable also skips the check, in case a check rewrites the settings file.
            $env:QWEN_CODE_SKIP_UPDATE_CHECK_ONCE = 'true'
            $fakeRec = Start-FakeModel $QwenPort 'qwen-fake'
            $env:OPENAI_API_KEY = 'marshell-fake'
            $env:OPENAI_BASE_URL = "http://127.0.0.1:$QwenPort/v1"
            $env:OPENAI_MODEL = 'marshell-fake'
        }
        # Always a scratch Copilot home, so neither Copilot nor the core's Copilot adapter reads the real ~/.copilot.
        if ($CopilotHome) {
            if ((Test-Path -LiteralPath $CopilotHome) -and (Get-ChildItem -LiteralPath $CopilotHome -Force | Select-Object -First 1)) {
                throw "CopilotHome is not empty: $CopilotHome. Use a new literal path."
            }
            $copilotDir = (Test-Path -LiteralPath $CopilotHome) ? (Get-Item -LiteralPath $CopilotHome).FullName : (New-Item -ItemType Directory -Path $CopilotHome).FullName
        } else {
            $copilotDir = (New-Item -ItemType Directory -Path (Join-Path $agyHome '.copilot')).FullName
        }
        $env:COPILOT_HOME = $copilotDir
        $copilotFakeRec = $null
        if ($CopilotFake) {
            # autoUpdate false keeps a session from updating the real install; taskbarPresence false keeps its taskbar
            # helper from starting outside the app's tree.
            Set-Content -LiteralPath (Join-Path $copilotDir 'settings.json') -Encoding utf8NoBOM -Value '{"autoUpdate": false, "taskbarPresence": false}'
            $copilotFakeRec = Start-FakeModel $CopilotPort 'copilot-fake'
            $env:COPILOT_PROVIDER_BASE_URL = "http://127.0.0.1:$CopilotPort/v1"
            $env:COPILOT_PROVIDER_TYPE = 'openai'
            $env:COPILOT_PROVIDER_WIRE_API = 'completions'
            $env:COPILOT_MODEL = 'marshell-fake'
            $env:COPILOT_OFFLINE = 'true'
            $env:COPILOT_CACHE_HOME = Join-Path $Scratch 'copilot-cache'
        }
        # Under the default folder Start-DevApp sets: a dev build writes instruction files only inside its scratch
        # roots (#322 item 6). The app makes that folder at start anyway, so making it first changes nothing.
        $settings = Join-Path (New-Item -ItemType Directory -Path (Join-Path $agyHome 'Marshell\proj\.claude')).FullName 'settings.local.json'
        Set-Content -LiteralPath $settings -Value '{}' -Encoding utf8NoBOM
        $repo = (Resolve-Path -LiteralPath $Repo).Path
        if (-not (Test-Path -LiteralPath (Join-Path $repo 'src-tauri\tauri.conf.json'))) { throw "Not a Marshell checkout: $repo" }
        $proc = Start-DevApp $repo ([pscustomobject]@{
                marshellHome = $mh.FullName; claudeConfigDir = $cc.FullName; codexHome = $cx.FullName
                claudeSettings = $settings; agyHome = $agyHome; copilotHome = $copilotDir
            }) 'dev'
        [ordered]@{
            root = $proc.Id; name = $proc.Name; created = $proc.Created
            repo = $repo; marshellHome = $mh.FullName; claudeConfigDir = $cc.FullName; codexHome = $cx.FullName; codexAuth = [bool]$CodexAuth; agyAuth = [bool]$AgyAuth; agyHome = $agyHome; qwenFake = $fakeRec; copilotFake = $copilotFakeRec; copilotHome = $copilotDir; claudeSettings = $settings; cdp = "http://127.0.0.1:$Port"
        } | ConvertTo-Json | Set-Content -LiteralPath $PidsFile -Encoding utf8NoBOM
        Write-Output "Started pnpm tauri dev in $repo, root PID $($proc.Id)."
        Write-Output "MARSHELL_HOME=$($mh.FullName)"
        Write-Output "CLAUDE_CONFIG_DIR=$($cc.FullName)"
        Write-Output "CODEX_HOME=$($cx.FullName)"
        Write-Output "MARSHELL_CLAUDE_SETTINGS=$settings"
        Write-Output "USERPROFILE=$agyHome (agy's and Qwen's scratch home)"
        Write-Output "COPILOT_HOME=$copilotDir"
        if ($fakeRec) { Write-Output "Fake model for Qwen: pid $($fakeRec.pid), http://127.0.0.1:$QwenPort/v1, log $Scratch\qwen-fake.jsonl" }
        if ($copilotFakeRec) { Write-Output "Fake model for Copilot: pid $($copilotFakeRec.pid), http://127.0.0.1:$CopilotPort/v1, log $Scratch\copilot-fake.jsonl" }
        Write-Output "Logs: $Scratch\dev.out.log, $Scratch\dev.err.log. CDP: http://127.0.0.1:$Port/json/version"
    }
    'restart' {
        if (-not (Test-Path -LiteralPath $PidsFile)) { throw "No $PidsFile; restart needs a scratch folder that start used." }
        $rec = Get-Content -LiteralPath $PidsFile -Raw | ConvertFrom-Json
        $p = Get-CimInstance Win32_Process -Filter "ProcessId = $($rec.root)" -Property Name, CreationDate
        $recorded = ([datetime]$rec.created).ToUniversalTime()
        if ($p -and $p.Name -eq $rec.name -and [math]::Abs(($p.CreationDate.ToUniversalTime() - $recorded).TotalMilliseconds) -le 1) {
            throw "The app this scratch recorded still runs (root PID $($rec.root)). Stop it first."
        }
        foreach ($need in 'repo', 'marshellHome', 'claudeConfigDir', 'codexHome', 'claudeSettings', 'agyHome', 'copilotHome') {
            if (-not $rec.$need -or -not (Test-Path -LiteralPath $rec.$need)) { throw "pids.json names no $need that exists; start a new scratch instead." }
        }
        $proc = Start-DevApp $rec.repo $rec 'dev2'
        # stop already deleted the sign-in copies and ended the fake models; this run has neither.
        $rec.root = $proc.Id
        $rec.name = $proc.Name
        $rec.created = $proc.Created
        $rec.codexAuth = $false
        $rec.agyAuth = $false
        $rec.qwenFake = $null
        $rec.copilotFake = $null
        $rec.cdp = "http://127.0.0.1:$Port"
        $rec | ConvertTo-Json | Set-Content -LiteralPath $PidsFile -Encoding utf8NoBOM
        Write-Output "Started pnpm tauri dev again in $($rec.repo), root PID $($proc.Id), on the homes $PidsFile records."
        Write-Output "Logs: $Scratch\dev2.out.log, $Scratch\dev2.err.log. CDP: http://127.0.0.1:$Port/json/version"
    }
    'tree' {
        $rec = Read-Record
        if ($rec) { Show-Tree (Get-Tree $rec.root) }
    }
    'stop' {
        $rec = Read-Record
        if (-not $rec) {
            # The tree is gone already (stopped some other way), but the sign-in copy may not be.
            $old = Get-Content -LiteralPath $PidsFile -Raw | ConvertFrom-Json
            Remove-AuthCopy $old
            Stop-FakeModels $old
            return
        }
        $tree = @(Get-Tree $rec.root)
        Show-Tree $tree
        $agents = @($tree | Where-Object Agent)
        $unnamed = @($agents | Where-Object { $AlsoStop -notcontains $_.PID })
        if ($unnamed.Count) {
            Write-Output ''
            Write-Output 'Stopped nothing. The tree holds agent CLIs not named in -AlsoStop:'
            $unnamed | ForEach-Object { Write-Output "  $($_.Name) pid $($_.PID)" }
            Write-Output 'Name the ones this check started with -AlsoStop <pid,...>. Ask the user about any other.'
            exit 2
        }
        # Leaves first, so no parent respawns or orphans a child mid-stop.
        foreach ($p in ($tree | Sort-Object Depth -Descending)) {
            try { Stop-Process -Id $p.PID -Force -ErrorAction Stop; $state = 'stopped' }
            catch { $state = if (Get-Process -Id $p.PID -ErrorAction SilentlyContinue) { "failed: $($_.Exception.Message)" } else { 'already gone' } }
            Write-Output ("{0} pid {1}: {2}" -f $p.Name, $p.PID, $state)
        }
        Start-Sleep -Milliseconds 500
        $left = @($tree | Where-Object { Get-Process -Id $_.PID -ErrorAction SilentlyContinue })
        if ($left.Count) { Write-Output "Still running: $(($left | ForEach-Object { "$($_.Name) $($_.PID)" }) -join ', ')"; exit 1 }
        Remove-AuthCopy $rec
        Stop-FakeModels $rec
        Write-Output "All $($tree.Count) recorded processes are gone. $Scratch was left in place."
    }
}
