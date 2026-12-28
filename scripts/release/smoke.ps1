#Requires -Version 7
<#
.SYNOPSIS
  Release smoke test: installs the alpha, starts it, updates over it, uninstalls it, and checks what each step left
  behind. It runs on the release workflow's runner. It installs and uninstalls StackADE for the current user, and each
  uninstall takes StackADE's hooks out of the CLI files the way a real one does: also out of ~/.gemini, ~/.agents and
  every WSL distro, which no variable moves. So it refuses to run anywhere but GitHub Actions unless
  -ThrowawayMachine says the machine holds nothing to lose, and it refuses where StackADE is installed or running.

.DESCRIPTION
  Exit 0 when every check passed, 1 otherwise. Every check prints exactly one PASS, FAIL or SKIP line. A failed check
  does not stop the later ones unless they cannot run without it. The scratch folder is left in place.

  Everything the script starts runs with STACKADE_HOME, STACKADE_CLAUDE_SETTINGS, CLAUDE_CONFIG_DIR, CODEX_HOME,
  COPILOT_HOME and QWEN_HOME pointing into the scratch folder. The script never reads run/endpoint.json or a token: it asks the app
  only through `stade list --json`.

.PARAMETER Version
  The version the installer carries, as DisplayVersion and `stade --version` show it.
.PARAMETER Installer
  The setup file (StackADE_<version>_x64-setup.exe). Runs with /S.
.PARAMETER WingetManifest
  A folder with a winget manifest; installs with `winget install --manifest`.
.PARAMETER WingetId
  A package id (Doofess.StackADE); installs with `winget install --id <id> --version <v>`.
.PARAMETER Fixture
  smoke-fixture.exe (cargo build --release -p stackade-cli --example smoke-fixture). Without it the hook checks SKIP.
.PARAMETER ThrowawayMachine
  Allows a run outside GitHub Actions. Only for a VM that is thrown away afterwards.
.PARAMETER Scratch
  A folder that does not exist yet, under the user profile (the config guard allows only that). Default: a new
  folder under $env:TEMP.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Version,
    [string]$Installer,
    [string]$WingetManifest,
    [string]$WingetId,
    [string]$Fixture,
    [string]$Scratch,
    [switch]$ThrowawayMachine
)

$ErrorActionPreference = 'Stop'
$global:LASTEXITCODE = 0

$UninstKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\StackADE'
$HklmKeys = @(
    'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\StackADE',
    'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\StackADE'
)
$AppName = 'stackade-app'
$Programs = @('stackade-app.exe', 'stade.exe', 'stackade-hook.exe', 'stackade-host.exe', 'conpty.dll', 'OpenConsole.exe', 'uninstall.exe', 'LICENSE', 'THIRD_PARTY_NOTICES.md')
# Marshell, the app's name until #722, may still be installed beside StackADE: its hook has to come through every
# uninstall here untouched, so it is part of the known file. `hooks` has a line per event, the way a change to the
# file writes it: written on one line, it would come back spread out, and the bytes would differ.
$MarshellHook = '{"type": "command", "command": "C:/Users/someone/.marshell/bin/marshell-hook.exe", "args": ["event", "--agent", "claude", "--tag", "mshl1"], "timeout": 5}'
$KnownText = "{`n  `"theme`": `"dark`",`n  `"hooks`": {`n    `"Stop`": [{`"hooks`": [$MarshellHook]}]`n  },`n  `"statusLine`": {`"type`": `"command`", `"command`": `"my-line`"}`n}`n"
$KnownBytes = (New-Object System.Text.UTF8Encoding($false)).GetBytes($KnownText)
$BrokenBytes = (New-Object System.Text.UTF8Encoding($false)).GetBytes("{ `"hooks`": [oops`n")

$script:Pass = 0
$script:Fail = 0
$script:Skip = 0
$script:Started = New-Object System.Collections.Generic.List[int]
$script:NativeRuns = 0
$script:Inst = $null
$script:App = $null

# ---------------------------------------------------------------- reporting

function Report-Pass([string]$Name) { $script:Pass++; Write-Host "PASS $Name" }
function Report-Fail([string]$Name, [string]$Why) {
    $script:Fail++
    if ($Why) { Write-Host "FAIL ${Name}: $Why" } else { Write-Host "FAIL $Name" }
}
function Report-Skip([string]$Name, [string]$Why) { $script:Skip++; Write-Host "SKIP ${Name}: $Why" }

# Runs $Test. It passes when the last value it outputs is $true; a string it outputs is the reason it failed.
function Check([string]$Name, [scriptblock]$Test) {
    try {
        $checkVals = @(& $Test)
        $checkResult = if ($checkVals.Count -gt 0) { $checkVals[-1] } else { $null }
    } catch {
        $checkResult = "error: $($_.Exception.Message)"
    }
    if ($checkResult -is [bool] -and $checkResult) { Report-Pass $Name }
    elseif ($checkResult -is [string]) { Report-Fail $Name $checkResult }
    else { Report-Fail $Name '' }
}

function Short([string]$Text) {
    $lines = @(($Text -split "`r?`n") | Where-Object { $_.Trim() } | Select-Object -Last 6)
    return ($lines -join ' | ')
}

# ---------------------------------------------------------------- helpers

function Wait-Until([scriptblock]$Cond, [int]$Seconds, [int]$StepMs = 1000) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        if (& $Cond) { return $true }
        if ($sw.Elapsed.TotalSeconds -ge $Seconds) { return $false }
        Start-Sleep -Milliseconds $StepMs
    }
}

# Starts a program with no window. Gives the process with its handle cached, so its exit code and exit time stay
# readable after it has ended.
function Start-Setup([string]$File, [string]$ArgString) {
    $p = if ($ArgString) {
        Start-Process -FilePath $File -ArgumentList $ArgString -PassThru -WindowStyle Hidden
    } else {
        Start-Process -FilePath $File -PassThru -WindowStyle Hidden
    }
    $null = $p.Handle
    return $p
}

# Starts a program and waits for it up to $TimeoutSec. Gives its exit code, or $null when it was still running (it is
# then stopped, by the PID this started).
function Invoke-Setup([string]$File, [string]$ArgString, [int]$TimeoutSec) {
    $p = Start-Setup $File $ArgString
    if (-not $p.WaitForExit($TimeoutSec * 1000)) {
        Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
        return $null
    }
    return $p.ExitCode
}

# One command line from arguments, quoted the way the C runtime reads them back.
function Join-Arguments([string[]]$Arguments) {
    $parts = foreach ($a in $Arguments) {
        if ($a -ne '' -and $a -notmatch '[\s"]') { $a }
        else { '"' + (($a -replace '(\\*)"', '$1$1\"') -replace '(\\+)$', '$1$1') + '"' }
    }
    return ($parts -join ' ')
}

# What may be holding a program up: the windows that are open, and whether SmartScreen's dialog is.
function Get-WaitingOn {
    $titles = @(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowTitle } | ForEach-Object { "$($_.ProcessName): $($_.MainWindowTitle)" })
    $screen = [bool](Get-Process -Name 'CHXSmartScreen' -ErrorAction SilentlyContinue)
    return "open windows: $(if ($titles.Count) { $titles -join '; ' } else { 'none' }). SmartScreen's dialog is open: $screen"
}

# Runs a program and waits for it up to $TimeoutSec. Its output goes to files in the scratch folder, not through a
# pipe: a pipe stays open for as long as anything the program started holds it, and reading it has no limit. Gives the
# exit code and the output. A program that is still running at the limit is stopped together with what it started
# (a setup file winget began would otherwise go on under the checks that follow); Code is then $null and Output says
# what was open on the desktop.
function Invoke-Native([string]$File, [string[]]$Arguments, [int]$TimeoutSec = 300) {
    $script:NativeRuns++
    $outFile = Join-Path $Scratch "native-$($script:NativeRuns)-out.txt"
    $errFile = Join-Path $Scratch "native-$($script:NativeRuns)-err.txt"
    $p = Start-Process -FilePath $File -ArgumentList (Join-Arguments $Arguments) -PassThru -NoNewWindow -RedirectStandardOutput $outFile -RedirectStandardError $errFile
    $null = $p.Handle
    $ended = $p.WaitForExit($TimeoutSec * 1000)
    if (-not $ended) {
        $why = "$(Split-Path -Leaf $File) $($Arguments[0]) was still running after $TimeoutSec s and was stopped; $(Get-WaitingOn)"
        & taskkill.exe /PID $p.Id /T /F *> $null
        Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
    }
    $text = (@($outFile, $errFile) | Where-Object { Test-Path -LiteralPath $_ } | ForEach-Object { Get-Content -LiteralPath $_ -Raw -ErrorAction SilentlyContinue }) -join "`n"
    if (-not $ended) { return [pscustomobject]@{ Code = $null; Output = "$why`n$text".Trim() } }
    return [pscustomobject]@{ Code = $p.ExitCode; Output = $text.Trim() }
}

# winget marks the setup file it downloads as coming from the internet and starts it through the shell. For an unsigned
# file SmartScreen then shows "Windows protected your PC" (and, with SmartScreen off, the shell shows "Open File -
# Security Warning"), which nobody can answer on a runner: winget waits without a limit. SEE_MASK_NOZONECHECKS makes
# the shell skip that check. It is set for winget and what winget starts, and taken away again, so the app and the
# fixture run without it. A person at a PC gets the dialog and chooses "More info", then "Run anyway"; the release
# notes say so.
function Invoke-Winget([string[]]$Arguments, [int]$TimeoutSec) {
    $before = $env:SEE_MASK_NOZONECHECKS
    $env:SEE_MASK_NOZONECHECKS = '1'
    try { return Invoke-Native 'winget' $Arguments $TimeoutSec }
    finally { $env:SEE_MASK_NOZONECHECKS = $before }
}

function Get-Uninst {
    if (Test-Path -LiteralPath $UninstKey) { return Get-ItemProperty -LiteralPath $UninstKey }
    return $null
}

# The folder the uninstall key names. The value may be quoted and may end in a backslash.
function Get-InstallDir {
    $k = Get-Uninst
    if (-not $k) { return $null }
    $v = $k.InstallLocation
    if (-not $v) { return $null }
    return ([string]$v).Trim().Trim('"').TrimEnd('\')
}

function Test-AppAlive([int]$ProcId) {
    $q = Get-Process -Id $ProcId -ErrorAction SilentlyContinue
    return [bool]($q -and $q.ProcessName -eq $AppName)
}

function Wait-AppGone([int]$ProcId, [int]$Seconds) {
    return (Wait-Until { -not (Test-AppAlive $ProcId) } $Seconds)
}

# The programs whose file is in $Dir and that are running now, as "name (PID n, parent m)", or 'nothing'. A file
# of a running program can't be deleted, so this says why an uninstall left one. It only informs: when the process
# list can't be read it says so, and never throws.
function Get-RunningFrom([string]$Dir) {
    if (-not $Dir) { return 'the folder is not known' }
    # Both sides as full paths, so a folder written another way (forward slashes, a `.` in it) still matches. A
    # short 8.3 name would not: the folder comes from the installer's own $INSTDIR, which is the long form, and the
    # note before an uninstall with the app open shows the match working.
    $prefix = try { [System.IO.Path]::GetFullPath($Dir).TrimEnd('\') + '\' } catch { return "not known ('$Dir' is not a path)" }
    $all = try { @(Get-CimInstance Win32_Process -ErrorAction Stop) } catch { return "not known (the process list could not be read: $($_.Exception.Message))" }
    $found = @($all | Where-Object {
            $_.ExecutablePath -and $_.ExecutablePath.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase)
        } | ForEach-Object { "$($_.Name) (PID $($_.ProcessId), parent $($_.ParentProcessId))" })
    if ($found.Count -eq 0) { return 'nothing' }
    return ($found -join ', ')
}

function Test-Contains([string]$Path, [string]$Text) {
    if (-not (Test-Path -LiteralPath $Path)) { return $false }
    return [System.IO.File]::ReadAllText($Path).Contains($Text)
}

function Get-BytesHash([byte[]]$Bytes) {
    return [System.Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData($Bytes))
}

function Test-FileBytes([string]$Path, [byte[]]$Want) {
    if (-not (Test-Path -LiteralPath $Path)) { return $false }
    return ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -eq (Get-BytesHash $Want))
}

# ---------------------------------------------------------------- write-time marks and holds

# A5 reinstalls the same build, so a hash can't tell a replaced file from one the installer skipped (issue #214).
# Before the update every installed file gets this write time. `File` puts back the build's own time and
# WriteUninstaller writes the current one, so a file that still has the mark afterwards was skipped.
$Mark = [datetime]::SpecifyKind([datetime]'2001-01-01T00:00:00', 'Utc')
# How long a hold lasts after the app has ended. The installer writes OpenConsole.exe straight after the 34 MB main
# program, so a short hold could end before today's installer gets there. 8 s still leaves 12 of the wait's 20.
$HoldAfterMs = 8000

# Sets the mark on every one of $Programs in $Dir. Gives the names it couldn't set.
function Set-Marks([string]$Dir) {
    $failed = @()
    foreach ($n in $Programs) {
        $f = Join-Path $Dir $n
        if (-not (Test-Path -LiteralPath $f -PathType Leaf)) { continue }
        try { [System.IO.File]::SetLastWriteTimeUtc($f, $Mark) } catch { $failed += $n }
    }
    return $failed
}

# The names in $Programs whose file in $Dir still has the mark.
function Get-Marked([string]$Dir) {
    return @($Programs | Where-Object {
            $f = Join-Path $Dir $_
            (Test-Path -LiteralPath $f -PathType Leaf) -and ([System.IO.File]::GetLastWriteTimeUtc($f) -eq $Mark)
        })
}

# Holds $Path open the way a program that is still ending holds its own file: others may read it, nobody may write
# or delete it. The hold lasts until $HoldAfterMs after $App has ended, 120 s at most, or until Stop-Hold -Now. It
# waits on the process object with its handle cached, so a new process given the same id can't keep the file held.
# Gives the hold, or $null when the file can't be opened.
function Start-Hold([string]$Path, [System.Diagnostics.Process]$App) {
    try { $null = $App.Handle } catch { }
    try {
        $stream = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
    } catch {
        Write-Host "NOTE could not hold $(Split-Path -Leaf $Path): $($_.Exception.Message)"
        return $null
    }
    $state = [hashtable]::Synchronized(@{ Stop = $false })
    # A job that can't start must not end the smoke test either: the file is let go and there is no hold.
    try {
        $job = Start-ThreadJob -ArgumentList $stream, $App, $state, $HoldAfterMs -ScriptBlock {
            param($Stream, $App, $State, $AfterMs)
            # An error here must not end the smoke test, so nothing in the job stops on one, and the stream is closed
            # whatever happens. The job's only output is the time the file was let go.
            $ErrorActionPreference = 'Continue'
            $released = $null
            try {
                $sw = [System.Diagnostics.Stopwatch]::StartNew()
                while (-not $State.Stop -and -not $App.HasExited -and $sw.Elapsed.TotalSeconds -lt 120) { Start-Sleep -Milliseconds 100 }
                if (-not $State.Stop -and $App.HasExited) {
                    $after = [System.Diagnostics.Stopwatch]::StartNew()
                    while (-not $State.Stop -and $after.ElapsedMilliseconds -lt $AfterMs) { Start-Sleep -Milliseconds 100 }
                    if (-not $State.Stop) { $released = [datetime]::UtcNow }
                }
            } finally {
                $Stream.Dispose()
            }
            $released
        }
    } catch {
        $stream.Dispose()
        Write-Host "NOTE could not hold $(Split-Path -Leaf $Path): $($_.Exception.Message)"
        return $null
    }
    return [pscustomobject]@{ Stream = $stream; Job = $job; State = $state }
}

# Waits for a hold to end; -Now ends it first. Gives the UTC time the file was let go, or $null: no hold, the app
# never ended, or -Now. Never throws.
function Stop-Hold($Hold, [switch]$Now) {
    if (-not $Hold) { return $null }
    if ($Now) { $Hold.State.Stop = $true }
    $got = @()
    try {
        # Not -ErrorAction Stop: a non-fatal error record from the job would throw away the time it let go.
        $got = @(Receive-Job -Job $Hold.Job -Wait -AutoRemoveJob -ErrorAction SilentlyContinue)
    } catch {
        Write-Host "NOTE the hold's job failed: $($_.Exception.Message)"
        Remove-Job -Job $Hold.Job -Force -ErrorAction SilentlyContinue
    }
    try { $Hold.Stream.Dispose() } catch { }
    $times = @($got | Where-Object { $_ -is [datetime] })
    if ($times.Count -gt 0) { return $times[-1] }
    return $null
}

# winget's install took 22 s on a runner. Its limit is 300 s, so that an install that hangs in both cycles is over
# after 10 minutes, well inside the workflow step's 20, and the step ends with this script's own result.
function Install-Stackade {
    switch ($script:Mode) {
        'installer' {
            $code = Invoke-Setup $Installer '/S' 300
            return [pscustomobject]@{ Code = $code; Output = '' }
        }
        'manifest' {
            return Invoke-Winget @('install', '--manifest', $WingetManifest, '--silent', '--accept-package-agreements', '--accept-source-agreements', '--disable-interactivity') 300
        }
        default {
            return Invoke-Winget @('install', '--id', $WingetId, '--exact', '--version', $Version, '--source', 'winget', '--silent', '--accept-package-agreements', '--accept-source-agreements', '--disable-interactivity') 300
        }
    }
}

# The uninstaller's copy of itself: NSIS runs it from a folder named ~nsu<x>.tmp under the temp folder.
function Get-UninstallerCopies {
    return @(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path -like '*\~nsu*.tmp\*' })
}

# Starts the uninstall the way a person would. The uninstaller hands over to a copy of itself in the temp folder and
# returns early, so this waits up to 120 s for the uninstall key to go, and then up to 180 s for that copy to end:
# it takes the hooks out after the key is gone. Gives the first command's result.
# With -HoldUntil (the open app), OpenConsole.exe is held from before the uninstall until 8 s after the app has
# ended, so the uninstaller's wait for programs still in use (slice 9b) has something to wait for.
function Uninstall-Stackade([System.Diagnostics.Process]$HoldUntil = $null) {
    $hold = $null
    if ($HoldUntil) {
        $dir = Get-InstallDir
        if ($dir) { $hold = Start-Hold (Join-Path $dir 'OpenConsole.exe') $HoldUntil }
        else { Write-Host 'NOTE the uninstall: no install folder to hold OpenConsole.exe in' }
    }
    $done = $false
    try {
        $res = Invoke-Uninstall
        $done = $true
    } finally {
        if ($hold) {
            $released = Stop-Hold $hold -Now:(-not $done)
            if ($released) { Write-Host "NOTE the uninstall: OpenConsole.exe was held until $($released.ToString('o')), $($HoldAfterMs / 1000) s after the app ended" }
            else { Write-Host 'NOTE the uninstall: the hold on OpenConsole.exe ended without the app ending' }
        }
    }
    return $res
}

function Invoke-Uninstall {
    switch ($script:Mode) {
        'installer' {
            # Exactly what the key says, as winget runs it.
            $k = Get-Uninst
            $q = if ($k) { [string]$k.QuietUninstallString } else { '' }
            if ($q -notmatch '^\s*"([^"]+)"\s*(.*)$') { throw "the uninstall key has no usable QuietUninstallString: '$q'" }
            $code = Invoke-Setup $Matches[1] $Matches[2] 120
            $res = [pscustomobject]@{ Code = $code; Output = '' }
        }
        'manifest' {
            # An install from a manifest folder isn't tied to a package id until the package is in the community
            # repository, so the release notes give this form. What `winget list` says about the id is printed.
            # winget asks about its sources' agreements for `list` and `uninstall` too, and with interactivity off it
            # stops there (0x8A150046) unless they are accepted on the command line.
            $listed = Invoke-Winget @('list', '--id', 'Doofess.StackADE', '--exact', '--accept-source-agreements', '--disable-interactivity') 120
            Write-Host "NOTE winget list --id Doofess.StackADE --exact exited $($listed.Code) after an install from a manifest folder"
            $res = Invoke-Winget @('uninstall', '--manifest', $WingetManifest, '--silent', '--accept-source-agreements', '--disable-interactivity') 300
        }
        default {
            $res = Invoke-Winget @('uninstall', '--id', $WingetId, '--exact', '--silent', '--accept-source-agreements', '--disable-interactivity') 300
        }
    }
    $null = Wait-Until { -not (Test-Path -LiteralPath $UninstKey) } 120 2000
    $ended = Wait-Until { (Get-UninstallerCopies).Count -eq 0 } 180 1000
    if (-not $ended) { Write-Host 'NOTE the uninstaller was still running 180 s after the uninstall key went' }
    return $res
}

# The app the installer may have started on its own is ours too (the refusal at the start means none ran before).
function Start-App([string]$Dir) {
    $existing = @(Get-Process -Name $AppName -ErrorAction SilentlyContinue)
    if ($existing.Count -gt 0) {
        foreach ($e in $existing) { if (-not $script:Started.Contains($e.Id)) { $script:Started.Add($e.Id) } }
        return $existing[0]
    }
    $p = Start-Process -FilePath (Join-Path $Dir 'stackade-app.exe') -WorkingDirectory $Dir -PassThru
    $script:Started.Add($p.Id)
    return $p
}

# True when the installed stade.exe gets an answer from the app within 90 s; else the reason.
function Wait-AppReady($Proc, [string]$Dir) {
    $cli = Join-Path $Dir 'stade.exe'
    $script:AppWhy = ''
    $ok = Wait-Until {
        if (-not (Test-AppAlive $Proc.Id)) { $script:AppWhy = "stackade-app (PID $($Proc.Id)) is not running"; return $true }
        (Invoke-Native $cli @('list', '--json') 30).Code -eq 0
    } 90 2000
    if ($script:AppWhy) { return $script:AppWhy }
    if ($ok) { return $true }
    return 'stade list --json did not exit 0 within 90 s'
}

function Stop-Started {
    foreach ($id in $script:Started) {
        if (Test-AppAlive $id) {
            Stop-Process -Id $id -Force -ErrorAction SilentlyContinue
            Write-Host "NOTE stopped stackade-app PID $id, which this script started"
        }
    }
}

# ---------------------------------------------------------------- checks run before anything

if ($env:GITHUB_ACTIONS -ne 'true' -and -not $ThrowawayMachine) {
    Write-Host 'FAIL refused to run: this is not a GitHub Actions runner. The uninstalls take StackADE hooks out of the real ~/.gemini, ~/.agents and WSL distros. Nothing was changed.'
    exit 1
}
if (-not $Version.Trim()) { Write-Host 'FAIL arguments: -Version is empty'; exit 1 }
$modes = @()
if ($Installer) { $modes += 'installer' }
if ($WingetManifest) { $modes += 'manifest' }
if ($WingetId) { $modes += 'winget' }
if ($modes.Count -ne 1) {
    Write-Host 'FAIL arguments: give exactly one of -Installer, -WingetManifest or -WingetId'
    exit 1
}
$script:Mode = $modes[0]
if ($Installer -and -not (Test-Path -LiteralPath $Installer -PathType Leaf)) { Write-Host "FAIL arguments: no setup file at $Installer"; exit 1 }
if ($WingetManifest -and -not (Test-Path -LiteralPath $WingetManifest -PathType Container)) { Write-Host "FAIL arguments: no manifest folder at $WingetManifest"; exit 1 }
if ($Fixture -and -not (Test-Path -LiteralPath $Fixture -PathType Leaf)) { Write-Host "FAIL arguments: no fixture at $Fixture"; exit 1 }
if ($Installer) { $Installer = (Resolve-Path -LiteralPath $Installer).ProviderPath }
if ($WingetManifest) { $WingetManifest = (Resolve-Path -LiteralPath $WingetManifest).ProviderPath }
if ($Fixture) { $Fixture = (Resolve-Path -LiteralPath $Fixture).ProviderPath }

if (Test-Path -LiteralPath $UninstKey) {
    Write-Host "FAIL refused to run: StackADE is installed already ($UninstKey exists). Nothing was changed."
    exit 1
}
$already = @(Get-Process -Name $AppName -ErrorAction SilentlyContinue)
if ($already.Count -gt 0) {
    Write-Host "FAIL refused to run: stackade-app is running (PID $($already[0].Id)). Nothing was changed."
    exit 1
}

if (-not $Scratch) { $Scratch = Join-Path $env:TEMP ('stackade-smoke-' + [guid]::NewGuid().ToString('N').Substring(0, 8)) }
$Scratch = [System.IO.Path]::GetFullPath($Scratch)
if (Test-Path -LiteralPath $Scratch) { Write-Host "FAIL arguments: the scratch folder $Scratch exists already"; exit 1 }
if (-not $Scratch.StartsWith($env:USERPROFILE.TrimEnd('\') + '\', [System.StringComparison]::OrdinalIgnoreCase)) {
    Write-Host "FAIL arguments: the scratch folder $Scratch is not under $env:USERPROFILE, where the config guard allows files"
    exit 1
}

$MHome = Join-Path $Scratch 'stackade-home'
$ClaudeDir = Join-Path $Scratch 'claude'
$ClaudeFile = Join-Path $ClaudeDir 'settings.json'
$CodexDir = Join-Path $Scratch 'codex'
$CodexFile = Join-Path $CodexDir 'hooks.json'
$CopilotDir = Join-Path $Scratch 'copilot'
$QwenDir = Join-Path $Scratch 'qwen'
foreach ($d in @($Scratch, $MHome, $ClaudeDir, $CodexDir, $CopilotDir, $QwenDir)) { $null = New-Item -ItemType Directory -Path $d }

$env:STACKADE_HOME = $MHome
$env:STACKADE_CLAUDE_SETTINGS = $ClaudeFile
$env:CLAUDE_CONFIG_DIR = $ClaudeDir
$env:CODEX_HOME = $CodexDir
$env:COPILOT_HOME = $CopilotDir
$env:QWEN_HOME = $QwenDir
Write-Host "NOTE scratch folder $Scratch, mode $($script:Mode), version $Version"
if ($script:Mode -ne 'installer') {
    Write-Host 'NOTE winget runs with SEE_MASK_NOZONECHECKS=1: the SmartScreen dialog a person would get is skipped here'
}

function Write-KnownSettings { [System.IO.File]::WriteAllBytes($ClaudeFile, $KnownBytes) }

# ---------------------------------------------------------------- one install, checked

function Test-InstallState {
    Check 'install: the uninstall key is under HKCU' { [bool](Get-Uninst) }
    Check 'install: no uninstall key under HKLM' {
        foreach ($k in $HklmKeys) { if (Test-Path -LiteralPath $k) { return "found $k" } }
        $true
    }
    Check 'install: DisplayName is StackADE' { $v = (Get-Uninst).DisplayName; if ($v -eq 'StackADE') { $true } else { "it is '$v'" } }
    Check 'install: Publisher is Doofess' { $v = (Get-Uninst).Publisher; if ($v -eq 'Doofess') { $true } else { "it is '$v'" } }
    Check 'install: DisplayVersion is the version' { $v = (Get-Uninst).DisplayVersion; if ($v -eq $Version) { $true } else { "it is '$v', wanted '$Version'" } }
    $script:Inst = Get-InstallDir
    Check 'install: QuietUninstallString is the uninstaller with /S' {
        $v = [string](Get-Uninst).QuietUninstallString
        $want = '"' + $script:Inst + '\uninstall.exe" /S'
        if ($v -eq $want) { $true } else { "it is '$v', wanted '$want'" }
    }
    Check 'install: the folder is under LOCALAPPDATA' {
        if (-not $script:Inst) { return 'the key has no InstallLocation' }
        if ($script:Inst.StartsWith($env:LOCALAPPDATA.TrimEnd('\') + '\', [System.StringComparison]::OrdinalIgnoreCase)) { $true } else { "it is $($script:Inst)" }
    }
    Check 'install: the folder holds every program' {
        if (-not $script:Inst) { return 'no install folder' }
        $missing = @($Programs | Where-Object { -not (Test-Path -LiteralPath (Join-Path $script:Inst $_) -PathType Leaf) })
        if ($missing.Count -eq 0) { $true } else { 'missing ' + ($missing -join ', ') }
    }
    Check 'install: stade.exe --version prints the version' {
        $r = Invoke-Native (Join-Path $script:Inst 'stade.exe') @('--version')
        if ($r.Code -eq 0 -and $r.Output -eq "stade $Version") { $true } else { "exit $($r.Code), printed '$($r.Output)'" }
    }
}

# Install, check the install, start the app and wait for it. Gives $true when the app answers.
function Start-Cycle([string]$Label) {
    $r = Install-Stackade
    Check "$Label install: the installer exited 0" {
        if ($r.Code -eq 0) { $true } else { "exit code '$($r.Code)' $(Short $r.Output)" }
    }
    Test-InstallState
    if (-not $script:Inst -or -not (Test-Path -LiteralPath (Join-Path $script:Inst 'stackade-app.exe'))) {
        Report-Fail "$Label start: the app" 'there is no installed app to start'
        return $false
    }
    $script:App = Start-App $script:Inst
    $ready = Wait-AppReady $script:App $script:Inst
    Check "$Label start: stade list --json answers within 90 s" { $ready }
    Check "$Label start: the home bin holds stackade-hook.exe and stade.exe" {
        $bin = Join-Path $MHome 'bin'
        $missing = @('stackade-hook.exe', 'stade.exe' | Where-Object { -not (Test-Path -LiteralPath (Join-Path $bin $_) -PathType Leaf) })
        if ($missing.Count -eq 0) { $true } else { 'missing ' + ($missing -join ', ') }
    }
    return ($ready -is [bool] -and $ready)
}

# Checks after an uninstall that began with the app open or closed. $InstDir is the folder it was installed in.
function Test-Uninstalled([string]$Label, [string]$InstDir, $Res, [int]$AppId) {
    Check "$Label uninstall: the command ran and exited 0" {
        if ($Res.Code -eq 0) { $true } else { "exit code '$($Res.Code)' $(Short $Res.Output)" }
    }
    Check "$Label uninstall: the uninstall key is gone within 120 s" {
        if (-not (Test-Path -LiteralPath $UninstKey)) { $true } else { 'the key is still there' }
    }
    if ($AppId -gt 0) {
        Check "$Label uninstall: the app has ended" {
            if (Wait-AppGone $AppId 30) { $true } else { "PID $AppId is still running" }
        }
    }
    Write-Host "NOTE $Label once the uninstaller has ended, running from the install folder: $(Get-RunningFrom $InstDir)"
    Check "$Label uninstall: the install folder holds no file" {
        if (-not $InstDir) { return 'the install folder is not known' }
        $left = $null
        $gone = Wait-Until {
            $script:left = @(Get-ChildItem -LiteralPath $InstDir -Recurse -File -Force -ErrorAction SilentlyContinue)
            $script:left.Count -eq 0
        } 30
        if ($gone) { $true } else {
            'left ' + (($script:left | Select-Object -First 5 | ForEach-Object { $_.Name }) -join ', ') +
                "; running from the folder 30 s later: $(Get-RunningFrom $InstDir)"
        }
    }
}

# ---------------------------------------------------------------- cycle A

function Invoke-CycleA {
    $up = Start-Cycle 'A1'
    if (-not $script:Inst) {
        Report-Skip 'A: the rest of cycle A' 'the install did not leave an install folder'
        return
    }
    if (-not $up) {
        Report-Skip 'A: the rest of cycle A' 'the app did not start or answer'
        if ($script:App -and (Test-AppAlive $script:App.Id)) { Stop-Process -Id $script:App.Id -Force -ErrorAction SilentlyContinue }
        return
    }

    # 4: the CLI files, the fixture.
    Write-KnownSettings
    if ($Fixture) {
        $fx = Invoke-Native $Fixture @($MHome)
        Check 'A4 fixture: smoke-fixture exited 0' { if ($fx.Code -eq 0) { $true } else { "exit $($fx.Code): $(Short $fx.Output)" } }
        Check "A4 fixture: Claude Code's settings.json names stackade-hook" { Test-Contains $ClaudeFile 'stackade-hook' }
        Check "A4 fixture: Codex's hooks.json names stackade-hook" { Test-Contains $CodexFile 'stackade-hook' }
    } else {
        Report-Skip 'A4 fixture: smoke-fixture and the hook checks' 'no -Fixture given'
    }

    $oldId = $script:App.Id
    if ($script:Mode -eq 'installer') {
        # 5: install again over the running app, the way winget upgrade does. A silent install used to skip a program
        # file that was still in use and exit 0 (issue #214), so every installed file gets the mark first, and
        # OpenConsole.exe is held from before the update until 8 s after the old app has ended.
        Write-Host "NOTE A5 before the update, running from the install folder: $(Get-RunningFrom $script:Inst)"
        $unmarked = @(Set-Marks $script:Inst)
        if ($unmarked.Count -gt 0) { Report-Fail 'A5 reinstall over the running app: the write-time marks' "could not set $($unmarked -join ', ')" }
        $hold = Start-Hold (Join-Path $script:Inst 'OpenConsole.exe') $script:App
        if (-not $hold) { Report-Fail 'A5 reinstall over the running app: the hold on OpenConsole.exe' 'could not open it' }
        try {
            $setup = Start-Setup $Installer '/S'
            $exited = $setup.WaitForExit(300000)
            if (-not $exited) { Stop-Process -Id $setup.Id -Force -ErrorAction SilentlyContinue }
        } catch {
            $null = Stop-Hold $hold -Now
            throw
        }
        $released = Stop-Hold $hold
        $setupCode = if ($exited) { $setup.ExitCode } else { $null }
        $setupEnd = if ($exited) { $setup.ExitTime.ToUniversalTime() } else { $null }
        $releasedText = if ($released) { $released.ToString('o') } else { 'no time' }
        $setupEndText = if ($setupEnd) { $setupEnd.ToString('o') } else { 'no time: it was still running after 300 s' }
        Write-Host "NOTE A5 the hold on OpenConsole.exe ended at $releasedText, the installer at $setupEndText"
        Check 'A5 reinstall over the running app: the installer exited 0' { if ($setupCode -eq 0) { $true } else { "exit code '$setupCode'" } }
        Check 'A5 reinstall over the running app: the app has ended' { if (Wait-AppGone $oldId 60) { $true } else { "PID $oldId is still running" } }
        Check 'A5 reinstall over the running app: every program was replaced' {
            $kept = @(Get-Marked $script:Inst)
            if ($kept.Count -eq 0) { $true } else { "kept the old $($kept -join ', ')" }
        }
        Check 'A5 reinstall over the running app: the installer waited for the held OpenConsole.exe' {
            if (-not $hold) { return 'there was no hold' }
            if (-not $released) { return 'the old app never ended, so the file was let go at the limit' }
            if (-not $setupEnd) { return 'the installer never ended' }
            if ($setupEnd -gt $released) { $true } else { "it exited $([int]($released - $setupEnd).TotalMilliseconds) ms before the file was let go" }
        }
        if ($Fixture) {
            Check "A5 reinstall over the running app: Claude Code's file still names stackade-hook" { Test-Contains $ClaudeFile 'stackade-hook' }
        } else {
            Report-Skip "A5 reinstall over the running app: Claude Code's file" 'no -Fixture given'
        }

        # 5b: update the way a newer installer run by hand does: the old uninstaller in place, then the setup file.
        $dir = Get-InstallDir
        if (-not $dir) {
            Report-Fail 'A5b in-place uninstall: the install folder' 'the uninstall key has no InstallLocation'
        } else {
            $code = Invoke-Setup (Join-Path $dir 'uninstall.exe') "/S _?=$dir" 300
            Check 'A5b in-place uninstall: uninstall.exe exited 0' { if ($code -eq 0) { $true } else { "exit code '$code'" } }
            if ($Fixture) {
                Check "A5b in-place uninstall: Claude Code's file still names stackade-hook" { Test-Contains $ClaudeFile 'stackade-hook' }
                Check 'A5b in-place uninstall: the home bin still holds stackade-hook.exe' { Test-Path -LiteralPath (Join-Path $MHome 'bin\stackade-hook.exe') -PathType Leaf }
            } else {
                Report-Skip 'A5b in-place uninstall: the hook checks' 'no -Fixture given'
            }
            $r = Install-Stackade
            Check 'A5b setup again: the installer exited 0' { if ($r.Code -eq 0) { $true } else { "exit code '$($r.Code)'" } }
            Check 'A5b setup again: the uninstall key is back' { [bool](Get-Uninst) }
            $script:Inst = Get-InstallDir
        }
    } else {
        foreach ($n in 'A5 reinstall over the running app', 'A5b in-place uninstall and setup') {
            Report-Skip $n 'only the -Installer mode runs it'
        }
    }

    # 6: the app again.
    if (-not $script:Inst) {
        Report-Skip 'A6 start again and the rest' 'no install folder after the update'
        return
    }
    if ($script:App -and (Test-AppAlive $script:App.Id)) {
        $app = $script:App
    } else {
        $app = Start-App $script:Inst
        $script:App = $app
    }
    $ready = Wait-AppReady $app $script:Inst
    Check 'A6 start again: stade list --json answers within 90 s' { $ready }

    # 7 and 8: uninstall with the app open. The hooks must still be there, or step 8 would prove nothing.
    if ($Fixture) {
        Check "A6 before the uninstall: Claude Code's and Codex's files still name stackade-hook" {
            (Test-Contains $ClaudeFile 'stackade-hook') -and (Test-Contains $CodexFile 'stackade-hook')
        }
        Check 'A6 the fixture git sandbox is still there' {
            $boxes = Get-ChildItem -LiteralPath (Join-Path $MHome 'git-sandbox') -Directory -ErrorAction SilentlyContinue
            @($boxes | Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName 'stackade-checkout') -PathType Leaf }).Count -ge 1
        }
    }
    $instDir = $script:Inst
    $appId = $app.Id
    # The app is open here, so this names at least the app. "nothing" would mean the note can't see what runs
    # from the folder, and then the note after the uninstall says nothing either. The programs the app starts
    # show up here only when they are already running.
    Write-Host "NOTE A6 before the uninstall, running from the install folder: $(Get-RunningFrom $instDir)"
    $res = Uninstall-Stackade -HoldUntil $app
    Test-Uninstalled 'A7' $instDir $res $appId
    if ($Fixture) {
        Check "A8 after uninstall: Claude Code's settings.json is the known one, byte for byte" {
            if (Test-FileBytes $ClaudeFile $KnownBytes) { $true } else { 'the bytes differ' }
        }
        Check "A8 after uninstall: Codex's hooks.json is gone or doesn't name stackade-hook" {
            if (-not (Test-Path -LiteralPath $CodexFile)) { return $true }
            if (-not (Test-Contains $CodexFile 'stackade-hook')) { return $true }
            'it still names stackade-hook'
        }
        # The fixture's changes are what puts backups in the home's snapshots folder. Without it nothing made one.
        Check 'A8 after uninstall: the home snapshots folder is still there' { Test-Path -LiteralPath (Join-Path $MHome 'snapshots') -PathType Container }
        Check 'A8 after uninstall: the home git-sandbox folder is gone' { -not (Test-Path -LiteralPath (Join-Path $MHome 'git-sandbox')) }
    } else {
        Report-Skip 'A8 after uninstall: the hook files and the home snapshots folder' 'no -Fixture given'
    }
    Check 'A8 after uninstall: the home bin is gone' {
        $bin = Join-Path $MHome 'bin'
        if (Wait-Until { -not (Test-Path -LiteralPath $bin) } 30) { $true } else { "$bin is still there" }
    }
    Check 'A8 after uninstall: HKCU Classes stackade does not point into the install folder' {
        $k = 'HKCU:\Software\Classes\stackade\shell\open\command'
        if (-not (Test-Path -LiteralPath $k)) { return $true }
        $v = [string](Get-Item -LiteralPath $k).GetValue('')
        if ($instDir -and $v.IndexOf($instDir, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) { "it is $v" } else { $true }
    }
    Check 'A8 after uninstall: the Start menu has no StackADE.lnk' {
        $menu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
        $found = @(Get-ChildItem -LiteralPath $menu -Recurse -Filter 'StackADE.lnk' -ErrorAction SilentlyContinue)
        if ($found.Count -eq 0) { $true } else { "found $($found[0].FullName)" }
    }
}

# ---------------------------------------------------------------- cycle B

function Invoke-CycleB {
    if (-not $Fixture) {
        Report-Skip 'B: a file that cannot be changed' 'no -Fixture given'
        return
    }
    if (Test-Path -LiteralPath $UninstKey) {
        Report-Skip 'B: a file that cannot be changed' 'cycle A left StackADE installed'
        return
    }
    $up = Start-Cycle 'B1'
    if (-not $script:Inst) {
        Report-Skip 'B: the rest of cycle B' 'the install did not leave an install folder'
        return
    }
    if (-not $up) {
        Report-Skip 'B: the rest of cycle B' 'the app did not start or answer'
        if ($script:App -and (Test-AppAlive $script:App.Id)) { Stop-Process -Id $script:App.Id -Force -ErrorAction SilentlyContinue }
        return
    }
    $appId = $script:App.Id
    Stop-Process -Id $appId -Force -ErrorAction SilentlyContinue
    Check 'B2 stop the app by its PID: it has ended' { if (Wait-AppGone $appId 30) { $true } else { "PID $appId is still running" } }

    Write-KnownSettings
    if (Test-Path -LiteralPath $CodexFile) { Remove-Item -LiteralPath $CodexFile -Force }
    $fx = Invoke-Native $Fixture @($MHome)
    Check 'B3 fixture: smoke-fixture exited 0' { if ($fx.Code -eq 0) { $true } else { "exit $($fx.Code): $(Short $fx.Output)" } }
    [System.IO.File]::WriteAllBytes($CodexFile, $BrokenBytes)

    $instDir = $script:Inst
    $res = Uninstall-Stackade
    Test-Uninstalled 'B4' $instDir $res 0
    Check "B5 after uninstall: Claude Code's settings.json is the known one, byte for byte" {
        if (Test-FileBytes $ClaudeFile $KnownBytes) { $true } else { 'the bytes differ' }
    }
    Check "B5 after uninstall: Codex's hooks.json is the broken file, byte for byte" {
        if (Test-FileBytes $CodexFile $BrokenBytes) { $true } else { 'the bytes differ' }
    }
    Check 'B5 after uninstall: the home bin still holds stackade-hook.exe' {
        Test-Path -LiteralPath (Join-Path $MHome 'bin\stackade-hook.exe') -PathType Leaf
    }
}

# ---------------------------------------------------------------- run

try {
    Invoke-CycleA
    Invoke-CycleB
} catch {
    Report-Fail 'smoke: the script itself' $_.Exception.Message
} finally {
    Stop-Started
}

if (Test-Path -LiteralPath $UninstKey) {
    Write-Host "NOTE StackADE is still installed ($UninstKey exists)."
}
Write-Host "RESULT $($script:Pass) passed, $($script:Fail) failed, $($script:Skip) skipped"
Write-Host "Scratch folder: $Scratch"
if ($script:Fail -eq 0) { exit 0 } else { exit 1 }
