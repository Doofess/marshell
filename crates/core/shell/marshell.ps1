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
# known. Nothing without a nonce.
function global:__MarshellAttestPrompt([string]$code) {
    Set-StrictMode -Off
    $n = $global:__MarshellNonce
    if (-not $n) { return '' }
    $e = [char]27
    $out = "$e]633;D;$code;$n$e\"
    $path = __MarshellCwdPath
    if ($null -ne $path) { $out += "$e]633;P;Cwd=$path;$n$e\" }
    $out + "$e]633;A;$n$e\"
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
            [Console]::Write("$(__MarshellAttestPrompt '')$e]133;D$e\$(__MarshellCwd)$e]133;A$e\")
            # The command that ran before is over without a code: the next prompt reports only the ones after it.
            if ($h = Get-History -Count 1) { $global:__MarshellLastId = $h.Id }
            $global:__MarshellLastError = if ($Error.Count -gt 0) { $Error[0] } else { $null }
            __MarshellInstallPrompt
        }
        $global:__MarshellPrompted = $false
        $line = & $global:__MarshellReadLine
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
            $out += __MarshellAttestPrompt "$exit"
            $out += "$e]133;D;$exit$e\"
        } else {
            $out += __MarshellAttestPrompt ''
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
        $out + ($text -join '')
    }
    $global:__MarshellOwnPrompt = $function:prompt
}

__MarshellInstallPrompt
__MarshellWrapReadLine
