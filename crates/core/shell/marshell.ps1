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
# #450: the one-shot file Marshell's typed line comes in, given only while "Allow Marshell to Input" is on. Out of the
# environment as well, so no program this shell starts learns it.
if ($null -ne $env:MARSHELL_INPUT_FILE) {
    $global:__MarshellInputFile = $env:MARSHELL_INPUT_FILE
    $env:MARSHELL_INPUT_FILE = $null
}

if ((Get-Variable MARSHELL_SHELL_INTEGRATION -Scope Global -ValueOnly -ErrorAction Ignore) -eq 1) { return }
$global:MARSHELL_SHELL_INTEGRATION = 1

$global:__MarshellPrompt = $null
$global:__MarshellOwnPrompt = $null
$global:__MarshellPrompted = $false
$global:__MarshellReadLine = $null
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
    # #450: what this prompt says of Marshell's input keys goes before its A, so it is this prompt's.
    $out + (__MarshellInputPrompt)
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

# ---- #450: Marshell's input keys ----
# With "Allow Marshell to Input" on, Marshell asks PSReadLine, through keys only it sends, whether the line is empty and
# ready, then has PSReadLine put Marshell's line in and run it. PSReadLine runs key handlers in input order, so an answer
# counts every key typed before its key. Each answer is numbered and attested with the nonce:
#   ESC ] 633 ; Q ; <seq> ; <state> ; <nonce> ST
# The keys (ConPTY turns Marshell's VT bytes into these console keys):
#   Ctrl+Shift+F9   query   ready, or no-<reason>
#   Ctrl+Shift+F10  insert  reads and deletes the one-shot file, and inserts its line: inserted, or no-<reason>
#   Ctrl+Shift+F11  accept  runs the line only if the insert armed it and it is unchanged: accepted, or no-<reason>
#   Ctrl+Shift+F12  abort   takes the armed line out again, if unchanged: aborted, or no-<reason>
# The line is never typed key by key: it goes in through PSConsoleReadLine::Insert, so no handler of yours on ' " ( {
# sees it. The file holds two lines: the seq the insert's answer will carry, then the line.
# Marshell binds Ctrl+Shift+F9 to F12 only while each is unbound or already its own. A key you bound to one of them
# yourself stays yours: the prompt then says Marshell's keys aren't there, and Marshell doesn't type.
$global:__MarshellInputSeq = 0
$global:__MarshellInputArmed = $null
$global:__MarshellOwnReadLine = $null
$global:__MarshellInReadLine = $false

# Numbers one answer and attests it.
function global:__MarshellInputReply([string]$state) {
    Set-StrictMode -Off
    $global:__MarshellInputSeq++
    $e = [char]27
    [Console]::Write("$e]633;Q;$($global:__MarshellInputSeq);$state;$($global:__MarshellNonce)$e\")
}

# Why the line isn't ready for Marshell's, or '' when it is: an empty line with the cursor at 0 (a continuation line, an
# open menu or search, and keys typed ahead all leave text in it), not Vi command mode, not a nested prompt (a debugger
# stop runs `prompt` too), not a pushed runspace (the line would run in the other one), and no default parameter value
# that reaches Set-Location. Keys read but not yet handled have no public API: Marshell holds the person's input instead.
function global:__MarshellInputRefusal {
    Set-StrictMode -Off
    $line = $null
    $cursor = $null
    [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$line, [ref]$cursor)
    if ($line.Length -ne 0 -or $cursor -ne 0) { return 'no-buffer' }
    if ([Microsoft.PowerShell.PSConsoleReadLine]::InViCommandMode()) { return 'no-vicmd' }
    if ($global:NestedPromptLevel -ne 0) { return 'no-nested' }
    if ($Host.IsRunspacePushed) { return 'no-pushed' }
    # Only an entry that names Set-Location and one of its parameters: a common `*:Encoding` doesn't reach it.
    $names = $null
    foreach ($k in @($global:PSDefaultParameterValues.Keys)) {
        $cmd, $param = ([string]$k -split ':', 2)
        if (-not $param) { continue }
        if ('Set-Location' -like $cmd -or 'Microsoft.PowerShell.Management\Set-Location' -like $cmd) {
            if ($null -eq $names) {
                $names = foreach ($p in (Get-Command Microsoft.PowerShell.Management\Set-Location).Parameters.Values) {
                    $p.Name
                    $p.Aliases
                }
            }
            foreach ($name in $names) { if ($name -like $param.Trim()) { return 'no-defaults' } }
        }
    }
    ''
}

# Each handler catches everything: a handler that throws makes PSReadLine re-prompt and put the old line back.
function global:__MarshellInputQuery {
    Set-StrictMode -Off
    try {
        $why = __MarshellInputRefusal
        __MarshellInputReply $(if ($why) { $why } else { 'ready' })
    } catch {
        __MarshellInputReply 'no-error'
    }
}

# Reads and deletes the one-shot file first, whatever happens next, so a line is never used twice, and takes it only
# when its seq is the one this answer carries, so a stale file is never used.
function global:__MarshellInputInsert {
    Set-StrictMode -Off
    try {
        $global:__MarshellInputArmed = $null
        $text = $null
        $path = $global:__MarshellInputFile
        if ($path -and [IO.File]::Exists($path)) {
            try {
                $text = [IO.File]::ReadAllText($path, (New-Object Text.UTF8Encoding $false))
            } finally {
                [IO.File]::Delete($path)
            }
        }
        $parts = if ($null -ne $text) { $text -split "`r?`n", 3 } else { @() }
        if ($parts.Count -ne 2 -or $parts[0] -ne [string]($global:__MarshellInputSeq + 1)) {
            __MarshellInputReply 'no-file'
            return
        }
        $line = $parts[1]
        $why = __MarshellInputRefusal
        if ($why) {
            __MarshellInputReply $why
        } elseif (-not $line -or $line -match '[\x00-\x1f\x7f-\x9f]') {
            __MarshellInputReply 'no-text'
        } else {
            [Microsoft.PowerShell.PSConsoleReadLine]::Insert($line)
            $global:__MarshellInputArmed = $line
            __MarshellInputReply 'inserted'
        }
    } catch {
        $global:__MarshellInputArmed = $null
        __MarshellInputReply 'no-error'
    }
}

# Runs the line only when the insert armed it and the line is still exactly that. AcceptLine is called directly, so no
# binding of Enter (yours or a module's) is in the way.
function global:__MarshellInputAccept {
    Set-StrictMode -Off
    try {
        $armed = $global:__MarshellInputArmed
        $global:__MarshellInputArmed = $null
        $line = $null
        $cursor = $null
        [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$line, [ref]$cursor)
        if ($null -eq $armed) {
            __MarshellInputReply 'no-armed'
        } elseif ($line -cne $armed) {
            # No abort key follows an accept, so the changed line goes here, never to run. Nothing on it is yours:
            # Marshell holds your keys while it types, and its query found the line empty.
            [Microsoft.PowerShell.PSConsoleReadLine]::Delete(0, $line.Length)
            __MarshellInputReply 'no-changed'
        } else {
            # The answer first: AcceptLine ends ReadLine, and the wrapper then reports the line (E) and C.
            __MarshellInputReply 'accepted'
            [Microsoft.PowerShell.PSConsoleReadLine]::AcceptLine()
        }
    } catch {
        __MarshellInputReply 'no-error'
    }
}

function global:__MarshellInputAbort {
    Set-StrictMode -Off
    try {
        $armed = $global:__MarshellInputArmed
        $global:__MarshellInputArmed = $null
        $line = $null
        $cursor = $null
        [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$line, [ref]$cursor)
        if ($null -eq $armed) {
            __MarshellInputReply 'no-armed'
        } elseif ($line -cne $armed) {
            __MarshellInputReply 'no-changed'
        } else {
            [Microsoft.PowerShell.PSConsoleReadLine]::Delete(0, $line.Length)
            __MarshellInputReply 'aborted'
        }
    } catch {
        __MarshellInputReply 'no-error'
    }
}

# Run at every attested prompt, before its A. It binds the keys again, so they are Marshell's whenever the property says
# so (a later Set-PSReadLineOption -EditMode resets every binding), drops any armed line at a new prompt, and returns
# the properties. A prompt drawn again inside the same ReadLine keeps the armed line, which is still on that line: the
# accept or abort key that follows deals with it (review round 3, Minor 1). Dropped there, it would stay on the prompt.
# A chord bound to anything but Marshell's own handler, in any table, is left as it is, and the prompt offers no keys.
# Nothing without the one-shot file: the toggle was off when the tab started.
function global:__MarshellInputPrompt {
    Set-StrictMode -Off
    if (-not $global:__MarshellInputFile) { return '' }
    if (-not $global:__MarshellInReadLine) { $global:__MarshellInputArmed = $null }
    $n = $global:__MarshellNonce
    $e = [char]27
    __MarshellWrapReadLine
    $why = ''
    if ($ExecutionContext.SessionState.LanguageMode -ne 'FullLanguage') {
        $why = 'no-language'
    } elseif (-not (Get-Module PSReadLine)) {
        $why = 'no-psreadline'
    } elseif (-not $global:__MarshellOwnReadLine -or
              -not [object]::ReferenceEquals($function:PSConsoleHostReadLine, $global:__MarshellOwnReadLine)) {
        # Something replaced PSConsoleHostReadLine after the integration wrapped it: PSReadLine may not read the keys.
        $why = 'no-readline'
    } elseif ($Host.IsRunspacePushed) {
        $why = 'no-pushed'
    }
    if (-not $why) {
        try {
            $why = __MarshellInputTaken
        } catch {
            $why = 'no-bind'
        }
    }
    if (-not $why) {
        try {
            Set-PSReadLineKeyHandler -Chord 'Ctrl+Shift+F9' -BriefDescription MarshellInputQuery `
                -Description "Marshell's input query (#450)" -ScriptBlock { __MarshellInputQuery }
            Set-PSReadLineKeyHandler -Chord 'Ctrl+Shift+F10' -BriefDescription MarshellInputInsert `
                -Description "Marshell's input insert (#450)" -ScriptBlock { __MarshellInputInsert }
            Set-PSReadLineKeyHandler -Chord 'Ctrl+Shift+F11' -BriefDescription MarshellInputAccept `
                -Description "Marshell's input accept (#450)" -ScriptBlock { __MarshellInputAccept }
            Set-PSReadLineKeyHandler -Chord 'Ctrl+Shift+F12' -BriefDescription MarshellInputAbort `
                -Description "Marshell's input abort (#450)" -ScriptBlock { __MarshellInputAbort }
            # In Vi mode the lines above bind the insert-mode table only. In command mode each key answers no-vicmd and
            # changes nothing: unbound, it would only be dropped, and Marshell would wait for its time to run out.
            if ((Get-PSReadLineOption).EditMode -eq 'Vi') {
                foreach ($chord in 'Ctrl+Shift+F9', 'Ctrl+Shift+F10', 'Ctrl+Shift+F11', 'Ctrl+Shift+F12') {
                    Set-PSReadLineKeyHandler -Chord $chord -ViMode Command -BriefDescription MarshellInputViCommand `
                        -Description "Marshell's input keys in Vi command mode (#450)" `
                        -ScriptBlock { __MarshellInputReply 'no-vicmd' }
                }
            }
        } catch {
            $why = 'no-bind'
        }
    }
    if ($why) {
        return "$e]633;P;MarshellInput=0;$n$e\$e]633;P;MarshellInputWhy=$why;$n$e\"
    }
    "$e]633;P;MarshellInput=1;$n$e\$e]633;P;MarshellInputSeq=$($global:__MarshellInputSeq);$n$e\"
}

# 'no-taken' when Ctrl+Shift+F9 to F12 is bound to anything but Marshell's own handlers, in any table (Vi command mode's
# keys read `<Shift+Ctrl+F9>`), or starts a chord of the person's (`Shift+Ctrl+F12,x`: binding the key alone would
# replace the chord's first-key dispatcher), or '' when each is unbound or Marshell's. The owner's ruling 2
# (2026-12-10): Marshell never takes back your keys. -Bound, since Windows PowerShell 5.1's PSReadLine 2.0 has no -Chord.
function global:__MarshellInputTaken {
    Set-StrictMode -Off
    foreach ($h in @(Get-PSReadLineKeyHandler -Bound)) {
        # A chord's first key alone: a key after it lives in the chord's own table, which Marshell's bind leaves alone.
        $parts = ([string]$h.Key).Split(',')[0].Trim().Trim('<', '>') -split '\+'
        $chord = $parts.Count -eq 3 -and $parts -contains 'Shift' -and $parts -contains 'Ctrl' -and
            @($parts | Where-Object { $_ -in 'F9', 'F10', 'F11', 'F12' }).Count -eq 1
        if ($chord -and -not ([string]$h.Function).StartsWith('MarshellInput')) { return 'no-taken' }
    }
    ''
}

# #603: what goes to the terminal as PSReadLine starts to read a line: that U+FDD0 adds a line to it. Marshell's window then
# pastes several lines with that character between them, so they wait for your Enter. The word holds until the next attested
# C or D. U+FDD0 is a noncharacter: no text has it and no key types it. It is a character and not a key's escape sequence,
# since ConPTY ends a sequence cut after its ESC, at the 4096th byte it reads, as an Esc, which empties your line.
# Marshell binds it to PSReadLine's AddLine where it is free, again at each prompt (a change of edit mode clears every
# binding). Bound by you to anything else, or the start of a chord of yours, it stays yours: no offer, and the paste is the
# ordinary one. Nor without a nonce, nor off Windows, where it isn't tried yet. Nothing here is of Marshell's input keys above.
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
        # #450: a prompt drawn while this runs (InvokePrompt, a clock prompt on OnIdle) is the same line's, and keeps
        # Marshell's armed line (`__MarshellInputPrompt`).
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
    # #450: what PSConsoleHostReadLine is while it is still ours, so a prompt can tell when something replaced it.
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
