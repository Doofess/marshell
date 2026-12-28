<#
.SYNOPSIS
Starts and stops the dev StackADE app for a live check, with every home redirected to a scratch folder.

.DESCRIPTION
start: creates <Scratch>\mh (STACKADE_HOME), <Scratch>\cc (CLAUDE_CONFIG_DIR, for the Claude sessions the
       check starts and the transcripts History copies), <Scratch>\cx (CODEX_HOME, so History never reads the
       real ~/.codex) and <Scratch>\home\StackADE\proj\.claude\settings.local.json seeded with {}
       (STACKADE_CLAUDE_SETTINGS, where StackADE installs Claude's hooks, so onboarding's "Set up" never writes the
       real ~/.claude; proj sits in the scratch default folder, where a dev build may write its instruction files), starts
       `pnpm tauri dev` in this checkout through the machine-wide cargo lock (.claude/hooks/cargo-lock.mjs) with CDP
       on 127.0.0.1:9333, and records the root PID (the lock's node.exe) in <Scratch>\pids.json.
       -Seed <folder> first copies <folder>\cc and <folder>\cx into them, so the app finds them on its first run.
tree:  prints the process tree under the recorded root PID and stops nothing.
stop:  prints the tree and stops it by PID, leaves first. If the tree holds a harness (claude.exe, codex.exe,
       node_repl.exe, agy.exe, copilot.exe, or a Qwen Code's topmost node.exe), nothing is stopped unless every such
       PID is named in -AlsoStop:
       the person may be using the dev window, and their sessions are not the check's to end.
Nothing here deletes a folder. With -CodexAuth, start copies ~/.codex/auth.json into the scratch CODEX_HOME
       and stop deletes that copy. -CodexHome <short path> puts CODEX_HOME there instead of <Scratch>\cx; that
       folder is deleted with the scratch folder at the end of the work.
       start always creates <Scratch>\home\.gemini, with Desktop, Documents and Downloads beside it (the system's
       file dialogs open there), and starts the app with USERPROFILE=<Scratch>\home, so agy and
       the core's reads and writes of agy's settings.json use the scratch home; CARGO_HOME and RUSTUP_HOME are pinned
       to the real ones first. start and restart also set STACKADE_DOWNLOADS to <Scratch>\home\Downloads, where
       "Save screenshot" then writes (the core's Downloads folder doesn't follow USERPROFILE), and
       STACKADE_DEFAULT_FOLDER to <Scratch>\home\StackADE, the default folder the app then makes and starts
       shells in (the home folder Windows reports doesn't follow USERPROFILE either), QWEN_HOME to
       <Scratch>\home\.qwen and COPILOT_HOME to <Scratch>\home\.copilot (Qwen Code and Copilot CLI, recognised
       harnesses a check may start, read their home variable before the profile), and STACKADE_LIVE_CHECK=1 (without
       it a dev build ignores every scratch home and writes no config).
       The app's four variables and the marker are set under its old name too, MARSHELL_*, to the same values (#722):
       a worktree cut before the rename still starts the old app. With -AgyAuth, it also copies
       ~/.gemini/oauth_creds.json and google_accounts.json into <Scratch>\home\.gemini (nothing else), and stop deletes
       those two copies.
       With -CodexHomeWide, start makes no cx folder and sets CODEX_HOME=<Scratch> itself, the folder that holds the
       scratch USERPROFILE (home) and the scratch STACKADE_HOME (mh), to show the config guard refusing a home that
       wide (slice 6s decision 6). <Scratch> must then be outside the real user profile, for example C:\lc-6s-wide:
       the guard always allows the real profile, so under %TEMP% nothing would be refused.
restart: starts `pnpm tauri dev` again on a scratch that start used and stop has stopped, with the homes pids.json
       records. It creates and copies nothing (no sign-in copy), logs to dev2.out.log and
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
    # start only: CODEX_HOME is <Scratch> itself, a folder that holds the scratch profile and the scratch StackADE home.
    # <Scratch> must be outside the real user profile.
    [switch]$CodexHomeWide,
    # start only: copies ~/.gemini/oauth_creds.json and google_accounts.json (and nothing else) into the scratch
    # USERPROFILE's .gemini, so a real agy can sign in; stop deletes the two copies.
    [switch]$AgyAuth,
    # The checkout to run; defaults to the one holding this script.
    [string]$Repo = (Join-Path $PSScriptRoot '..\..\..'),
    [int]$Port = 9333
)
$ErrorActionPreference = 'Stop'
# Why: stop refuses while the tree holds one of these unnamed, since the person may have started it in the dev window.
# copilot.exe stays: Copilot CLI is a recognised harness the launcher still starts (#353).
$AgentNames = @('claude.exe', 'codex.exe', 'node_repl.exe', 'agy.exe', 'copilot.exe')
# Why: the dev app's Rust build would run beside another agent's and run rustc out of memory (#259), and this script
# starts it out of the routing hook's sight; the lock holds both its stages until stop ends the tree.
$CargoLock = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\hooks\cargo-lock.mjs'))

if (-not [System.IO.Path]::IsPathRooted($Scratch)) { throw "Scratch must be an absolute path: $Scratch" }
# In PowerShell 7, GetFullPath also expands 8.3 short names (C:\Users\JANEDO~1) in the part that exists.
$Scratch = [System.IO.Path]::GetFullPath($Scratch).TrimEnd('\')
if ($CodexHome) {
    if (-not [System.IO.Path]::IsPathRooted($CodexHome)) { throw "CodexHome must be an absolute path: $CodexHome" }
    $CodexHome = [System.IO.Path]::GetFullPath($CodexHome).TrimEnd('\')
    if ($CodexHome.Length -gt 60) { throw "CodexHome is $($CodexHome.Length) characters; Codex needs at most 60: $CodexHome" }
}
# Why: no scratch folder sits inside a real home. .qwen and .copilot stay: Qwen Code and Copilot CLI, recognised
# harnesses a check may start, read QWEN_HOME and COPILOT_HOME and their real folders, so start points the variables
# at scratch folders and refuses a scratch inside the real ones. The app's homes under its old name stay too: they hold
# the owner's data as the backup.
foreach ($real in @("$HOME\.stackade", "$HOME\.stackade-dev", "$HOME\.marshell", "$HOME\.marshell-dev", "$HOME\.claude", "$HOME\.codex", "$HOME\.gemini", "$HOME\.qwen", "$HOME\.copilot")) {
    $r = [System.IO.Path]::GetFullPath($real).TrimEnd('\')
    foreach ($path in @($Scratch, $CodexHome) | Where-Object { $_ }) {
        if ($path -ieq $r -or $path.StartsWith("$r\", 'OrdinalIgnoreCase')) { throw "$path is inside a real config folder: $real" }
    }
}
if ((Split-Path $Scratch -Leaf) -ieq '.stackade') { throw 'Never name the scratch folder .stackade.' }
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
        # It stays for the same reason as copilot.exe in $AgentNames: Qwen Code is a recognised harness (#353).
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

# Sets the homes the app and its tabs read and starts `pnpm tauri dev`. Returns the root PID and its creation time.
# Write-Host here, not Write-Output: output would become part of the return value.
function Start-DevApp([string]$RepoPath, $Homes, [string]$LogName) {
    $env:STACKADE_HOME = $Homes.stackadeHome
    $env:CLAUDE_CONFIG_DIR = $Homes.claudeConfigDir
    $env:CODEX_HOME = $Homes.codexHome
    $env:STACKADE_CLAUDE_SETTINGS = $Homes.claudeSettings
    # Why: Copilot CLI, a recognised harness a check may start, reads COPILOT_HOME, so one in the caller's env would
    # reach a real Copilot home.
    $env:COPILOT_HOME = $Homes.copilotHome
    # Cargo and rustup find their homes through USERPROFILE too; keep the real ones for the build.
    if (-not $env:CARGO_HOME) { $env:CARGO_HOME = Join-Path $HOME '.cargo' }
    if (-not $env:RUSTUP_HOME) { $env:RUSTUP_HOME = Join-Path $HOME '.rustup' }
    $env:USERPROFILE = $Homes.agyHome
    # Why: Qwen Code, a recognised harness a check may start, reads QWEN_HOME before the profile, so one in the
    # caller's env would reach a real Qwen home. This one is the scratch profile's .qwen.
    $env:QWEN_HOME = Join-Path $Homes.agyHome '.qwen'
    Write-Host "QWEN_HOME=$($env:QWEN_HOME)"
    # The core asks the system for the Downloads folder, which doesn't follow USERPROFILE: a page's screenshot would
    # land in the person's real Downloads. start made this folder; restart finds it there.
    $env:STACKADE_DOWNLOADS = Join-Path $Homes.agyHome 'Downloads'
    Write-Host "STACKADE_DOWNLOADS=$($env:STACKADE_DOWNLOADS)"
    # The core's default folder is <home>\StackADE, and it asks the system for the home folder, which doesn't follow
    # USERPROFILE: the app would make StackADE in the person's real profile. The app makes this folder itself.
    $env:STACKADE_DEFAULT_FOLDER = Join-Path $Homes.agyHome 'StackADE'
    Write-Host "STACKADE_DEFAULT_FOLDER=$($env:STACKADE_DEFAULT_FOLDER)"
    # Why: without it a dev build ignores every home above and writes no config (#307).
    $env:STACKADE_LIVE_CHECK = '1'
    Write-Host 'STACKADE_LIVE_CHECK=1'
    # Why the old names too: a worktree cut before the rename still starts the old app, which reads only these, and
    # without its own marker ignores its scratch home. They go when those worktrees are gone. `#722` on each line keeps
    # it out of the rename script.
    $env:MARSHELL_HOME = $env:STACKADE_HOME # #722
    $env:MARSHELL_CLAUDE_SETTINGS = $env:STACKADE_CLAUDE_SETTINGS # #722
    $env:MARSHELL_DOWNLOADS = $env:STACKADE_DOWNLOADS # #722
    $env:MARSHELL_DEFAULT_FOLDER = $env:STACKADE_DEFAULT_FOLDER # #722
    $env:MARSHELL_LIVE_CHECK = $env:STACKADE_LIVE_CHECK # #722
    Write-Host 'The same folders and marker are set under the app''s old name, MARSHELL_* (#722).'
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=$Port"
    # NO_COLOR here is the calling tool's own environment, not the person's: tabs would inherit it and harnesses would
    # drop colour (Qwen's /theme refuses to change). The app never sets it, so a real user's NO_COLOR still
    # reaches their tabs; only the live check's copy is cleared.
    # A tool running inside Windows Terminal passes WT_SESSION and WT_PROFILE_ID on, and a harness in a tab then takes
    # the tab for Windows Terminal (Copilot CLI offered to set it up). Issue #100 tracks the app's own fix.
    foreach ($name in 'NO_COLOR', 'WT_SESSION', 'WT_PROFILE_ID') {
        if (Test-Path "Env:$name") {
            Remove-Item "Env:$name" -ErrorAction SilentlyContinue
            Write-Host "$name cleared"
        }
    }
    # Through the cargo lock, which runs pnpm alone, with both stages, until stop ends the tree; it waits its turn
    # behind the commands that came first, and says so in the .err.log.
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
        # Always a scratch Qwen and Copilot home, which Start-DevApp names in QWEN_HOME and COPILOT_HOME: a recognised
        # harness started in the check finds its home there, never the real ~/.qwen or ~/.copilot.
        New-Item -ItemType Directory -Path (Join-Path $agyHome '.qwen') | Out-Null
        $copilotDir = (New-Item -ItemType Directory -Path (Join-Path $agyHome '.copilot')).FullName
        # Under the default folder Start-DevApp sets: a dev build writes instruction files only inside its scratch
        # roots (#322 item 6). The app makes that folder at start anyway, so making it first changes nothing.
        $settings = Join-Path (New-Item -ItemType Directory -Path (Join-Path $agyHome 'StackADE\proj\.claude')).FullName 'settings.local.json'
        Set-Content -LiteralPath $settings -Value '{}' -Encoding utf8NoBOM
        $repo = (Resolve-Path -LiteralPath $Repo).Path
        if (-not (Test-Path -LiteralPath (Join-Path $repo 'src-tauri\tauri.conf.json'))) { throw "Not a StackADE checkout: $repo" }
        $proc = Start-DevApp $repo ([pscustomobject]@{
                stackadeHome = $mh.FullName; claudeConfigDir = $cc.FullName; codexHome = $cx.FullName
                claudeSettings = $settings; agyHome = $agyHome; copilotHome = $copilotDir
            }) 'dev'
        [ordered]@{
            root = $proc.Id; name = $proc.Name; created = $proc.Created
            repo = $repo; stackadeHome = $mh.FullName; claudeConfigDir = $cc.FullName; codexHome = $cx.FullName; codexAuth = [bool]$CodexAuth; agyAuth = [bool]$AgyAuth; agyHome = $agyHome; copilotHome = $copilotDir; claudeSettings = $settings; cdp = "http://127.0.0.1:$Port"
        } | ConvertTo-Json | Set-Content -LiteralPath $PidsFile -Encoding utf8NoBOM
        Write-Output "Started pnpm tauri dev in $repo, root PID $($proc.Id)."
        Write-Output "STACKADE_HOME=$($mh.FullName)"
        Write-Output "CLAUDE_CONFIG_DIR=$($cc.FullName)"
        Write-Output "CODEX_HOME=$($cx.FullName)"
        Write-Output "STACKADE_CLAUDE_SETTINGS=$settings"
        Write-Output "USERPROFILE=$agyHome (agy's and Qwen's scratch home)"
        Write-Output "COPILOT_HOME=$copilotDir"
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
        foreach ($need in 'repo', 'stackadeHome', 'claudeConfigDir', 'codexHome', 'claudeSettings', 'agyHome', 'copilotHome') {
            if (-not $rec.$need -or -not (Test-Path -LiteralPath $rec.$need)) { throw "pids.json names no $need that exists; start a new scratch instead." }
        }
        $proc = Start-DevApp $rec.repo $rec 'dev2'
        # stop already deleted the sign-in copies; this run has none.
        $rec.root = $proc.Id
        $rec.name = $proc.Name
        $rec.created = $proc.Created
        $rec.codexAuth = $false
        $rec.agyAuth = $false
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
            return
        }
        $tree = @(Get-Tree $rec.root)
        Show-Tree $tree
        $agents = @($tree | Where-Object Agent)
        $unnamed = @($agents | Where-Object { $AlsoStop -notcontains $_.PID })
        if ($unnamed.Count) {
            Write-Output ''
            Write-Output 'Stopped nothing. The tree holds harnesses not named in -AlsoStop:'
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
        Write-Output "All $($tree.Count) recorded processes are gone. $Scratch was left in place."
    }
}
