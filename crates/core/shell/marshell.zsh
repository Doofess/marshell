# Marshell shell integration for zsh. The startup files in zsh/ load your own ones first and
# then this file. Nothing of yours is edited.
# It marks each prompt and command (OSC 133) and reports the folder (OSC 7), so Marshell can
# show whether a command is running and how the last one ended.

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

# Last in precmd: report how the last command ended, the folder, and mark the prompt start.
__marshell_precmd() {
    if [[ -n $__marshell_ran ]]; then
        printf '\e]133;D;%s\e\\' "$__marshell_status"
    else
        printf '\e]133;D\e\\'
    fi
    __marshell_ran=
    __marshell_urlencode "$PWD"
    printf '\e]7;file://%s%s\e\\' "${HOST-}" "$__marshell_url"
    if [[ $PS1 != *'133;A'* ]]; then
        PS1=$'%{\e]133;A\e\\%}'"$PS1"
    fi
}

__marshell_preexec() {
    __marshell_ran=1
    printf '\e]133;C\e\\'
}

precmd_functions=(__marshell_save_status $precmd_functions __marshell_precmd)
preexec_functions+=(__marshell_preexec)
