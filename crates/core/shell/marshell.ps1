# Marshell shell integration for PowerShell 7 and Windows PowerShell 5.
# Marshell runs this after PowerShell has loaded your profile. It never edits your profile.
# It marks each prompt and command (OSC 133) and reports the folder (OSC 7), so Marshell can
# show whether a command is running and how the last one ended.
# Your profile may turn on strict mode: the reads here don't fail under it, and each function
# turns it off for itself only (a function's own scope), so your setting stays as it is.

# First: the nonce Marshell gave this tab goes into a global, and out of the environment, so no program this shell starts
# inherits it. Only marks that carry it (OSC 633) are this shell's own. Anything that runs PowerShell code here can still
# read the global, as in VS Code: it guards against output, not against code. Your profile ran before this, so a program it
# started had the variable: a known limit (#434).
if ($null -ne $env:MARSHELL_NONCE) {
    $global:__MarshellNonce = $env:MARSHELL_NONCE
    $env:MARSHELL_NONCE = $null
}

if ((Get-Variable MARSHELL_SHELL_INTEGRATION -Scope Global -ValueOnly -ErrorAction Ignore) -eq 1) { return }
$global:MARSHELL_SHELL_INTEGRATION = 1

$global:__MarshellPrompt = $null
$global:__MarshellOwnPrompt = $null
$global:__MarshellPrompted = $false
$global:__MarshellReadLine = $null
$global:__MarshellOwnReadLine = $null
$global:__MarshellInReadLine = $false
$global:__MarshellReadFailed = $false
$global:__MarshellLastId = -1
if ($h = Get-History -Count 1) { $global:__MarshellLastId = $h.Id }
$global:__MarshellLastError = if ($Error.Count -gt 0) { $Error[0] } else { $null }
# The $LASTEXITCODE object from before the command runs. A native command stores a new one each time it exits, even
# with the same code, and nothing else does (unless the command sets it): so a different object means one ran during
# this command, and its code is this command's. Read through Get-Variable, which a strict-mode profile doesn't fail on.
$global:__MarshellExitBefore = $null
if (Get-Variable LASTEXITCODE -Scope Global -ErrorAction Ignore) {
    $global:__MarshellExitBefore = (Get-Variable LASTEXITCODE -Scope Global).Value
}

# The folder as OSC 7: file://<this PC>/<the path as UTF-8, percent-encoded>. Every byte but a letter, a digit and
# - . _ ~ / : is encoded, the backslashes too, so Marshell reads the path back exactly as PowerShell has it, and a
# folder name can't end the sequence early. Only the FileSystem provider has a folder: elsewhere (HKCU:\) it says nothing.
function global:__MarshellCwd {
    Set-StrictMode -Off
    $path = __MarshellCwdPath
    if ($null -eq $path) { return '' }
    $e = [char]27
    "$e]7;file://$([Environment]::MachineName)$path$e\"
}

# The folder as the path of OSC 7's URI, from its first /, or $null outside the FileSystem provider.
function global:__MarshellCwdPath {
    Set-StrictMode -Off
    $loc = $executionContext.SessionState.Path.CurrentLocation
    if ($loc.Provider.Name -ne 'FileSystem') { return $null }
    $path = New-Object Text.StringBuilder
    [void]$path.Append('/')
    foreach ($b in [Text.Encoding]::UTF8.GetBytes($loc.ProviderPath)) {
        if (($b -ge 97 -and $b -le 122) -or ($b -ge 65 -and $b -le 90) -or ($b -ge 48 -and $b -le 58) -or
            $b -eq 45 -or $b -eq 46 -or $b -eq 95 -or $b -eq 126 -or $b -eq 47) {
            [void]$path.Append([char]$b)
        } else {
            [void]$path.Append('%').Append($b.ToString('X2'))
        }
    }
    $path.ToString()
}

# With a nonce, the attested marks that end a command and start the prompt (D with its code, the folder, A), which go
# before the plain ones: the plain folder report then comes at the attested prompt, where Marshell drops it (before the
# first command, or without PSReadLine, it knows it by the folder it names). `$code` is the exit code, or '' when none is
# known. The A comes from __MarshellAttestStart, once the prompt's text has run. Nothing without a nonce.
function global:__MarshellAttestPrompt([string]$code) {
    Set-StrictMode -Off
    $n = $global:__MarshellNonce
    if (-not $n) { return '' }
    $e = [char]27
    # #554: a prompt drawn again inside the same ReadLine (Ctrl+L, InvokePrompt, a clock prompt) ends no command and
    # starts no new line, so it sends no D: that is how Marshell tells it from the prompt an empty Enter brings.
    $out = if ($global:__MarshellInReadLine) { '' } else { "$e]633;D;$code;$n$e\" }
    $path = __MarshellCwdPath
    if ($null -ne $path) { $out += "$e]633;P;Cwd=$path;$n$e\" }
    $out
}

# The attested A, and before it (#538) whether the wrapped PSConsoleHostReadLine will mark the next command. Then Marshell
# knows that what runs until that mark is the prompt's own (a theme's program). Nothing without PSReadLine, when something
# replaced the wrapper, or once its reader failed: no mark may come then. Asked after your prompt's text has run, since
# that text can replace the reader.
function global:__MarshellAttestStart {
    Set-StrictMode -Off
    $n = $global:__MarshellNonce
    if (-not $n) { return '' }
    $e = [char]27
    $out = ''
    __MarshellWrapReadLine
    if (-not $global:__MarshellReadFailed -and $global:__MarshellOwnReadLine -and
        [object]::ReferenceEquals($function:PSConsoleHostReadLine, $global:__MarshellOwnReadLine)) {
        $out = "$e]633;P;MarshellRuns=1;$n$e\"
    }
    $out + "$e]633;A;$n$e\"
}

# #603: what goes to the terminal as PSReadLine starts to read a line: that U+FDD0 adds a line to it. Marshell's window then
# pastes several lines with that character between them, so they wait for your Enter. The word holds until the next attested
# C or D. U+FDD0 is a noncharacter: no text has it and no key types it. It is a character and not a key's escape sequence,
# since ConPTY ends a sequence cut after its ESC, at the 4096th byte it reads, as an Esc, which empties your line.
# Marshell binds it to PSReadLine's AddLine where it is free, again at each prompt (a change of edit mode clears every
# binding). Bound by you to anything else, or the start of a chord of yours, it stays yours: no offer, and the paste is the
# ordinary one. Nor without a nonce, nor off Windows, where it isn't tried yet.
function global:__MarshellAddLineOffer {
    Set-StrictMode -Off
    if (-not $global:__MarshellNonce -or $env:OS -ne 'Windows_NT') { return '' }
    # Guard: the cmdlets below would load a PSReadLine you removed again, over Marshell's own PSConsoleHostReadLine.
    if (-not (Get-Module PSReadLine)) { return '' }
    $bound = __MarshellAddLineBound
    # Vi command mode has a table of its own, where an unbound character goes into the line as text.
    $vi = (Get-PSReadLineOption).EditMode -eq 'Vi'
    if ($null -ne $bound -and ($bound -notcontains 1 -or ($vi -and $bound -notcontains 3))) {
        $key = [string][char]0xFDD0
        if ($bound -notcontains 1) { Set-PSReadLineKeyHandler -Chord $key -Function AddLine }
        if ($vi -and $bound -notcontains 3) { Set-PSReadLineKeyHandler -Chord $key -ViMode Command -Function AddLine }
        $bound = __MarshellAddLineBound
    }
    # Only what PSReadLine says now, never that the bind above didn't fail.
    if ($bound -notcontains 1) { return '' }
    $e = [char]27
    "$e]633;P;MarshellAddLine=1;$($global:__MarshellNonce)$e\"
}

# Where U+FDD0 is bound to AddLine: 1 for the table PSReadLine types with, 3 for Vi command mode's, the length of each key's
# name there (the character alone, and in `<` and `>`). $null when it is bound to anything else or starts a chord.
# -Bound alone, since Windows PowerShell 5.1's PSReadLine 2.0 has no -Chord. Guard: the character is looked for with IndexOf,
# never -eq, to which a noncharacter is no text at all in Windows PowerShell 5.1 ('' -eq [string][char]0xFDD0 is true).
function global:__MarshellAddLineBound {
    Set-StrictMode -Off
    $tables = @()
    foreach ($h in @(Get-PSReadLineKeyHandler -Bound)) {
        $key = [string]$h.Key
        if ($key.IndexOf([char]0xFDD0) -lt 0) { continue }
        if ($h.Function -cne 'AddLine' -or ($key.Length -ne 1 -and $key.Length -ne 3)) { return $null }
        $tables += $key.Length
    }
    , $tables
}

# Emits C once the user has entered a command line. PSReadLine can load after this script,
# so the prompt below wraps it the first time it finds it.
function global:__MarshellWrapReadLine {
    Set-StrictMode -Off
    if ($global:__MarshellReadLine -or -not (Test-Path Function:\PSConsoleHostReadLine)) { return }
    $global:__MarshellReadLine = $function:PSConsoleHostReadLine
    function global:PSConsoleHostReadLine {
        Set-StrictMode -Off
        # A theme or profile that replaced `prompt` after this script ran (lazily, or from a command) left this prompt
        # unmarked. Mark it now, and wrap the new prompt so the next ones are marked by the prompt again.
        # In a pushed runspace (Enter-PSSession, Enter-PSHostProcess, Debug-Runspace) the prompt was the other
        # runspace's and the shell isn't at its own prompt: mark nothing, and wrap nothing.
        if (-not $global:__MarshellPrompted -and -not $Host.IsRunspacePushed) {
            $e = [char]27
            [Console]::Write("$(__MarshellAttestPrompt '')$(__MarshellAttestStart)$e]133;D$e\$(__MarshellCwd)$e]133;A$e\")
            # The command that ran before is over without a code: the next prompt reports only the ones after it.
            if ($h = Get-History -Count 1) { $global:__MarshellLastId = $h.Id }
            $global:__MarshellLastError = if ($Error.Count -gt 0) { $Error[0] } else { $null }
            __MarshellInstallPrompt
        }
        $global:__MarshellPrompted = $false
        try { [Console]::Write((__MarshellAddLineOffer)) } catch { }
        # #554: a prompt drawn while this runs (InvokePrompt, a clock prompt on OnIdle) is the same line's
        # (`__MarshellAttestPrompt`).
        $global:__MarshellInReadLine = $true
        try {
            $line = & $global:__MarshellReadLine
        } catch {
            # #538: PowerShell now reads the line itself, past this function, so no mark comes for it. An A without the
            # promise takes back this prompt's, and the next prompts make none. Nothing in a pushed runspace, as above.
            $global:__MarshellReadFailed = $true
            $n = $global:__MarshellNonce
            $e = [char]27
            if ($n -and -not $Host.IsRunspacePushed) { [Console]::Write("$e]633;A;$n$e\") }
            throw
        } finally {
            $global:__MarshellInReadLine = $false
        }
        # After ReadLine: a native command a key handler ran while the person typed isn't this command's.
        $global:__MarshellExitBefore = $global:LASTEXITCODE
        if ($line -and $line.Trim()) {
            # Report the typed line first, cut to its first line and 200 chars (all Marshell shows):
            # the rest would only put a pasted script or a secret in the terminal stream and recording.
            # A backslash is \\, a semicolon is \x3b, a control char is \xHH.
            # [regex]::Replace with a scriptblock works on Windows PowerShell 5.1 as well as 7.
            $first = ($line -split '[\r\n]', 2)[0]
            if ($first.Length -gt 200) { $first = $first.Substring(0, 200) }
            $esc = [regex]::Replace(($first -replace '\\', '\\' -replace ';', '\x3b'), '[\x00-\x1f]', { param($m) '\x{0:x2}' -f [int][char]$m.Value })
            $e = [char]27
            # With a nonce it goes last in each, VS Code's positional form, and the attested C follows the plain one.
            $n = $global:__MarshellNonce
            if ($n) {
                [Console]::Write("$e]633;E;$esc;$n$e\$e]133;C$e\$e]633;C;$n$e\")
            } else {
                [Console]::Write("$e]633;E;$esc$e\$e]133;C$e\")
            }
        }
        $line
    }
    # #538: what PSConsoleHostReadLine is while it is still ours, so a prompt can tell when something replaced it.
    $global:__MarshellOwnReadLine = $function:PSConsoleHostReadLine
}

# Wraps the prompt there is now (yours, a theme's, or PowerShell's own), which ours calls for the text. A prompt that
# is already ours stays as it is: wrapped in itself, it would call itself until the call depth overflows.
function global:__MarshellInstallPrompt {
    Set-StrictMode -Off
    if ($global:__MarshellOwnPrompt -and [object]::ReferenceEquals($function:prompt, $global:__MarshellOwnPrompt)) { return }
    $global:__MarshellPrompt = $function:prompt
    function global:prompt {
        # Read these first: anything run below overwrites them.
        $ok = $global:?
        Set-StrictMode -Off
        $global:__MarshellPrompted = $true
        $code = $global:LASTEXITCODE
        $e = [char]27
        $out = ''
        $h = Get-History -Count 1
        if ($h -and $h.Id -ne $global:__MarshellLastId) {
            $global:__MarshellLastId = $h.Id
            # A failed cmdlet adds to $Error; a native command that exits non-zero doesn't, and sets $LASTEXITCODE.
            # So the code is only the native one when a native command ran during this command and no new error came,
            # never a code left over from earlier: a cmdlet under -ErrorAction Ignore, or stopped by Ctrl+C, fails with
            # no new error and leaves $LASTEXITCODE as it was.
            $newError = $Error.Count -gt 0 -and -not [object]::ReferenceEquals($Error[0], $global:__MarshellLastError)
            $ranNative = -not [object]::ReferenceEquals($code, $global:__MarshellExitBefore)
            $exit = if ($ok) { 0 } elseif ($ranNative -and -not $newError -and $code -is [int] -and $code -ne 0) { $code } else { 1 }
            $attested = __MarshellAttestPrompt "$exit"
            $out += "$e]133;D;$exit$e\"
        } else {
            $attested = __MarshellAttestPrompt ''
            $out += "$e]133;D$e\"
        }
        $out += __MarshellCwd
        $out += "$e]133;A$e\"
        __MarshellWrapReadLine
        $inner = $global:__MarshellPrompt
        if (-not $inner) { $inner = { "PS $($executionContext.SessionState.Path.CurrentLocation)> " } }
        # The user's own prompt (oh-my-posh, starship) reads $LASTEXITCODE and $?: give it the real ones.
        # Write-Error with Ignore records nothing and only sets $? to false, as the failed command did.
        if ($null -ne $code) { $global:LASTEXITCODE = $code }
        if (-not $ok) { Write-Error 'failure' -ErrorAction Ignore }
        $text = & $inner
        if ($null -ne $code) { $global:LASTEXITCODE = $code }
        $global:__MarshellLastError = if ($Error.Count -gt 0) { $Error[0] } else { $null }
        # Also here, for a shell without PSReadLine, where the wrapper never runs.
        $global:__MarshellExitBefore = $global:LASTEXITCODE
        $attested + (__MarshellAttestStart) + $out + ($text -join '')
    }
    $global:__MarshellOwnPrompt = $function:prompt
}

__MarshellInstallPrompt
__MarshellWrapReadLine
