#!/usr/bin/env bash
# Runs each #450 draft handler case in a real shell under a pty and checks the attested answers (633;Q).
# Needs python3, bash 4+, and optionally PWSH, ZSH, FISH pointing at those shells. Linux only: no ConPTY here.
# Usage: DRAFT=<folder with the drafts> PWSH=... ZSH=... FISH=... bash cases.sh
set -u
here=$(cd "$(dirname "$0")" && pwd)
DRAFT=${DRAFT:-$(dirname "$here")}
work=$(mktemp -d)
mkdir -p "$work/home" "$work/zd" "$work/fx" "$work/d a!!b" "$work/it's ‘q’"
: >"$work/home/.bashrc"
echo "source '$DRAFT/marshell.zsh'" >"$work/zd/.zshrc"
in=$work/in.txt
Q='\x1b[20;6~' I='\x1b[21;6~' C='\x1b[23;6~' X='\x1b[24;6~'
pass=0 fail=0
env_json() { printf '{"HOME":"%s","TERM":"xterm-256color","MARSHELL_NONCE":"N0NCE","MARSHELL_INPUT_FILE":"%s","ZDOTDIR":"%s","XDG_CONFIG_HOME":"%s","XDG_DATA_HOME":"%s"}' "$work/home" "$in" "$work/zd" "$work/fx" "$work/fx"; }
# check <name> <argv json> <expected Q states, space-separated> <steps...>
check() {
    local name=$1 argv=$2 want=$3; shift 3
    rm -f "$in"
    local got
    got=$(python3 "$here/pty_run.py" "$argv" "$(env_json)" "$@" | sed -n 's/^Q [0-9]*;\([^;]*\);N0NCE$/\1/p' | tr '\n' ' ' | sed 's/ $//')
    if [ "$got" = "$want" ] && [ ! -e "$in" ]; then pass=$((pass+1)); echo "ok   $name"
    else fail=$((fail+1)); echo "FAIL $name: want [$want] got [$got] file-left=$([ -e "$in" ] && echo yes || echo no)"; fi
}
B='["/bin/bash","--noprofile","--init-file","'"$DRAFT"'/marshell.bash","-i"]'
check bash-happy "$B" "ready inserted accepted" $Q "@file:2\n\\builtin cd -- '$work/d a!!b'" $I $C
check bash-typeahead "$B" "no-buffer" 'sleep 1\r' 'ls' @sleep:1 $Q
check bash-ps2 "$B" "no-continuation" "echo 'x\r" $Q
check bash-ctrl-o "$B" "no-buffer" 'echo one\r' 'echo two\r' '\x1b[A\x1b[A' '\x0f' $Q
check bash-vicmd "$B" "no-vicmd no-vicmd ready" 'set -o vi\r' '\x1b' @sleep:0.6 $Q $C 'i' $Q
check bash-stray "$B" "no-armed no-armed" 'abc' $C $X
check bash-abort "$B" "inserted aborted no-armed" "@file:1\necho nope" $I $X $C
check bash-changed "$B" "inserted no-changed" "@file:1\necho armed" $I 'X' $C
check bash-seq "$B" "no-file" "@file:5\necho bad" $I
check bash-ctrl "$B" "no-text" "@file:1\necho a\x1bb" $I
check bash-cdspell "$B" "no-cdspell" 'shopt -s cdspell\r' $Q
check bash-shadow "$B" "no-shadow" 'cd(){ :; }\r' $Q
check bash-pending "$B" "no-pending" "${Q}z"
if [ -n "${PWSH-}" ]; then
    P='["'"$PWSH"'","-NoLogo","-NoProfile","-NoExit","-Command",". '"$DRAFT"'/marshell.ps1"]'
    check pwsh-happy "$P" "ready inserted accepted" @sleep:4 $Q "@file:2\nMicrosoft.PowerShell.Management\\Set-Location -LiteralPath '$work/it''s ‘‘q’’'" $I $C
    check pwsh-typeahead "$P" "no-buffer" @sleep:4 'Start-Sleep 2\r' 'abc' @sleep:2 $Q
    check pwsh-vicmd "$P" "no-vicmd no-vicmd ready" @sleep:4 'Set-PSReadLineOption -EditMode Vi\r' @sleep:1 '\x1b' @sleep:0.5 $Q $C 'i' $Q
    check pwsh-nested "$P" "no-nested" @sleep:4 '$host.EnterNestedPrompt()\r' @sleep:1 $Q
    check pwsh-defaults "$P" "no-defaults" @sleep:4 "\$PSDefaultParameterValues['Set-*:Path']='x'\r" @sleep:1 $Q
    check pwsh-ctrl-o "$P" "no-buffer" @sleep:4 'Set-PSReadLineOption -EditMode Emacs\r' @sleep:1 "'a'\r" "'b'\r" '\x1b[A\x1b[A' '\x0f' @sleep:1 $Q
    check pwsh-stray "$P" "no-armed no-armed" @sleep:4 'abc' $C $X
    check pwsh-abort "$P" "inserted aborted no-armed" @sleep:4 "@file:1\nWrite-Output nope" $I $X $C
fi
if [ -n "${ZSH-}" ]; then
    Z='["'"$ZSH"'","-i"]'
    check zsh-happy "$Z" "ready inserted accepted" @sleep:1 $Q "@file:2\n\\builtin cd -- '$work/d a!!b'" $I $C
    check zsh-typeahead "$Z" "no-buffer" @sleep:1 'sleep 1\r' 'ls' @sleep:1 $Q
    check zsh-ps2 "$Z" "no-continuation" @sleep:1 "echo 'x\r" $Q
    check zsh-vicmd "$Z" "no-vicmd no-vicmd ready" @sleep:1 'bindkey -v\r' '\x1b' @sleep:0.6 $Q $C 'i' $Q
    check zsh-print-z "$Z" "no-buffer" @sleep:1 'print -z hello\r' $Q
    check zsh-galias "$Z" "ready no-alias" @sleep:1 "alias -g \"'/tmp'\"=oops\r" "@file:2\n\\builtin cd -- '/tmp'" $Q $I
    check zsh-correctall "$Z" "no-correct" @sleep:1 'setopt correctall\r' $Q
    check zsh-stray "$Z" "no-armed no-armed" @sleep:1 'abc' $C $X
    check zsh-abort "$Z" "inserted aborted no-armed" @sleep:1 "@file:1\necho nope" $I $X $C
fi
if [ -n "${FISH-}" ]; then
    F='["'"$FISH"'","-i","-C","source '"$DRAFT"'/marshell.fish"]'
    check fish-happy-abbr "$F" "ready inserted accepted" @sleep:3 'abbr -a --position anywhere --regex ".*" any echo HIJACK\r' $Q "@file:2\nbuiltin cd -- '$work/d a!!b' " $I $C
    check fish-typeahead "$F" "no-buffer" @sleep:3 'sleep 1\r' 'ls' @sleep:1 $Q
    check fish-pager "$F" "no-buffer" @sleep:3 'ls /tm' '\t' '\t' $Q
    check fish-no-space "$F" "no-text" @sleep:3 "@file:1\necho x" $I
    check fish-stray "$F" "no-armed no-armed" @sleep:3 'abc' $C $X
    check fish-abort "$F" "inserted aborted no-armed" @sleep:3 "@file:1\necho nope " $I $X $C
    check fish-vicmd "$F" "no-vicmd ready" @sleep:3 'fish_vi_key_bindings\r' @sleep:1 '\x1b' @sleep:0.5 $Q 'i' $Q
fi
echo "passed $pass, failed $fail"
rm -rf "$work"
[ "$fail" -eq 0 ]
