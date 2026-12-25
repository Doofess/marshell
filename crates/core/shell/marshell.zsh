# Marshell shell integration for zsh. The startup files in zsh/ load your own ones first and
# then this file. Nothing of yours is edited.
# It marks each prompt and command (OSC 133) and reports the folder (OSC 7), so Marshell can
# show whether a command is running and how the last one ended.

# The shim's .zshenv took the tab's nonce already; this is for a start without it. Never exported.
if [[ -n ${MARSHELL_NONCE+x} ]]; then
    typeset -g __marshell_nonce=$MARSHELL_NONCE
fi
unset MARSHELL_NONCE

if [[ -n ${MARSHELL_SHELL_INTEGRATION-} ]]; then
    return 0
fi
MARSHELL_SHELL_INTEGRATION=1

typeset -g __marshell_ran= __marshell_status=0

# The folder as the path of a file:// URI, into __marshell_url: each byte but a letter, a digit and - . _ ~ / is
# percent-encoded, so Marshell reads it back exactly and a folder name can't end the sequence early. Byte by byte
# (LC_ALL=C), with no command substitution.
__marshell_urlencode() {
    emulate -L zsh
    local LC_ALL=C s=$1 c hex
    local -i i
    typeset -g __marshell_url=
    for (( i = 1; i <= $#s; i++ )); do
        c=$s[i]
        case $c in
            ([a-zA-Z0-9/._~-]) ;;
            (*) hex=$(( [##16] #c )); (( $#hex < 2 )) && hex=0$hex; c=%$hex ;;
        esac
        __marshell_url+=$c
    done
}

# First in precmd: save the status before any other hook changes it.
__marshell_save_status() {
    __marshell_status=$?
}

# Last in precmd: report how the last command ended, the folder, and mark the prompt start. With a nonce the attested
# marks go first (D, the folder, A), so the plain folder report after them comes at the attested prompt, where Marshell
# drops it (before the first command, it knows it by the folder it names). The attested A is printed here, never put in
# PS1: a PS1 your rc exported reaches a nested zsh. Before it, MarshellRuns=1 (#538) says that preexec will mark the next
# command, so what runs until that mark is the prompt's own. Only while our preexec is still there.
__marshell_precmd() {
    local code= runs=
    [[ -n $__marshell_ran ]] && code=$__marshell_status
    __marshell_ran=
    __marshell_urlencode "$PWD"
    if [[ -n ${__marshell_nonce-} ]]; then
        if [[ " ${preexec_functions[*]-} " == *" __marshell_preexec "* ]] \
            && typeset -f __marshell_preexec >/dev/null; then
            runs=$'\e]633;P;MarshellRuns=1;'"$__marshell_nonce"$'\e\\'
        fi
        printf '\e]633;D;%s;%s\e\\\e]633;P;Cwd=%s;%s\e\\%s\e]633;A;%s\e\\' \
            "$code" "$__marshell_nonce" "$__marshell_url" "$__marshell_nonce" "$runs" "$__marshell_nonce"
    fi
    if [[ -n $code ]]; then
        printf '\e]133;D;%s\e\\' "$code"
    else
        printf '\e]133;D\e\\'
    fi
    printf '\e]7;file://%s%s\e\\' "${HOST-}" "$__marshell_url"
    if [[ $PS1 != *'133;A'* ]]; then
        PS1=$'%{\e]133;A\e\\%}'"$PS1"
    fi
}

__marshell_preexec() {
    __marshell_ran=1
    printf '\e]133;C\e\\'
    [[ -n ${__marshell_nonce-} ]] && printf '\e]633;C;%s\e\\' "$__marshell_nonce"
}

precmd_functions=(__marshell_save_status $precmd_functions __marshell_precmd)
preexec_functions+=(__marshell_preexec)
