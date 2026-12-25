# Marshell shell integration for bash (3.2 and later). Marshell starts bash with this file as
# --init-file. It loads your own startup files first, the way bash would, and never edits them.
# It marks each prompt and command (OSC 133) and reports the folder (OSC 7), so Marshell can
# show whether a command is running and how the last one ended.

# Before anything else, your rc included: the nonce Marshell gave this tab goes into a variable no child inherits, and
# out of the environment. Only marks that carry it (OSC 633) are this shell's own. WSL hands it over on fd 9.
if [ -n "${MARSHELL_NONCE_FD-}" ]; then
    IFS= read -r __marshell_nonce <&9
    exec 9<&-
    unset MARSHELL_NONCE_FD
elif [ -n "${MARSHELL_NONCE+x}" ]; then
    __marshell_nonce=$MARSHELL_NONCE
fi
unset MARSHELL_NONCE

if [ -n "${MARSHELL_SHELL_INTEGRATION:-}" ]; then
    return 0 2>/dev/null
fi
MARSHELL_SHELL_INTEGRATION=1

if [ "${MARSHELL_BASH_LOGIN:-}" = 1 ]; then
    unset MARSHELL_BASH_LOGIN
    [ -r /etc/profile ] && . /etc/profile
    if [ -r ~/.bash_profile ]; then
        . ~/.bash_profile
    elif [ -r ~/.bash_login ]; then
        . ~/.bash_login
    elif [ -r ~/.profile ]; then
        . ~/.profile
    fi
else
    [ -r ~/.bashrc ] && . ~/.bashrc
fi

__marshell_ran=
__marshell_in_prompt=
__marshell_url=
__marshell_pwd=
__marshell_runs=
# bash 4.4 and later with promptvars on: PS0 marks a command's start. Bash expands PS0 once per executed command
# line and not for an empty, comment-only or syntax-error line. The subscript's arithmetic sets __marshell_ran in
# the shell, the element is unset so it prints nothing, and `-` keeps it safe under `set -u`. Each mark ends in `\\\\`:
# bash decodes the prompt's escapes before it expands its variables, so the one `\` a `\\` leaves would escape a `$`
# that follows (Ubuntu's own PS0 starts with one), where `\\\\` leaves `\\`, which the expansion makes `\`.
__marshell_ps0='${__marshell_nil[__marshell_ran=1]-}\e]133;C\e\\\\'
# With a nonce, the attested C too. The nonce is expanded when PS0 is, never written into it: a PS0 your rc exported
# reaches a nested bash, which has no nonce and so attests nothing.
if [ -n "${__marshell_nonce-}" ]; then
    __marshell_ps0+='\e]633;C;${__marshell_nonce-}\e\\\\'
fi
__marshell_use_ps0=
if { [ "${BASH_VERSINFO[0]}" -gt 4 ] || { [ "${BASH_VERSINFO[0]}" -eq 4 ] && [ "${BASH_VERSINFO[1]}" -ge 4 ]; }; } && shopt -q promptvars; then
    __marshell_use_ps0=1
fi

# The folder as the path of a file:// URI: each byte but a letter, a digit and - . _ ~ / is percent-encoded, so Marshell
# reads it back exactly and a folder name can't end the sequence early. Byte by byte (LC_ALL=C), into __marshell_url,
# in bash itself: a command substitution would fork at every prompt, which is slow in Git Bash.
# #674: a drive path gets the `/` a URI's path starts with (`/C:/x`), without which Marshell drops the report. Git Bash's
# bin\bash.exe is a Windows program, so one started from bash (the shell a harness leaves behind) gets PWD as `C:/x`, and
# bash keeps that form through each relative cd.
__marshell_urlencode() {
    local LC_ALL=C s=$1 c i
    case $s in
        [a-zA-Z]:[/\\]*) s=/$s ;;
    esac
    __marshell_url=
    case $s in
        *[!a-zA-Z0-9/._~-]*) ;;
        *) __marshell_url=$s; return 0 ;;
    esac
    for (( i = 0; i < ${#s}; i++ )); do
        c=${s:i:1}
        case $c in
            [a-zA-Z0-9/._~-]) ;;
            *) printf -v c '%%%02X' "'$c" ;;
        esac
        __marshell_url+=$c
    done
}

# #538: the attested A, and ahead of it whether PS0 will mark the next command (__marshell_runs). Marshell then knows that
# what runs until that mark is the prompt's own (your hooks, your PS1's git).
__marshell_attest_start() {
    [ -n "$__marshell_runs" ] && printf '\033]633;P;MarshellRuns=1;%s\033\\' "$__marshell_nonce"
    printf '\033]633;A;%s\033\\' "$__marshell_nonce"
}

# Whether PS0 will mark the next command, into __marshell_runs: 1 only while PS0 holds our mark (yours may be readonly)
# and bash's stderr, where PS0 goes, is the terminal. With the DEBUG trap never: the trap may be replaced, and Marshell
# trusts it once it has marked a command. Guard: the nonce never goes in a variable that outlives a function here, which
# `set -a` in your rc would export.
__marshell_promise() {
    __marshell_runs=
    if [[ -n $__marshell_use_ps0 && ${PS0-} == *"$__marshell_ps0"* && -t 2 ]] && shopt -q promptvars; then
        __marshell_runs=1
    fi
}

# First in PROMPT_COMMAND: report how the last command ended and the folder, and mark the prompt start, before your own
# hooks run, which may be slow or change $?. With a nonce the attested marks go first (D, the folder, A), so the plain
# folder report after them comes at the attested prompt, where Marshell drops it (before the first command, it knows it by
# the folder it names). The attested A is printed here, never put in PS1: a PS1 your rc exported reaches a nested bash.
__marshell_prompt_start() {
    local code=$? ended=
    __marshell_in_prompt=1
    [ -n "$__marshell_ran" ] && ended=$code
    __marshell_ran=
    __marshell_pwd=$PWD
    __marshell_urlencode "$PWD"
    if [ -n "${__marshell_nonce-}" ]; then
        printf '\033]633;D;%s;%s\033\\\033]633;P;Cwd=%s;%s\033\\' \
            "$ended" "$__marshell_nonce" "$__marshell_url" "$__marshell_nonce"
        __marshell_promise
        __marshell_attest_start
    fi
    if [ -n "$ended" ]; then
        printf '\033]133;D;%s\033\\' "$ended"
    else
        printf '\033]133;D\033\\'
    fi
    printf '\033]7;file://%s%s\033\\' "${HOSTNAME:-}" "$__marshell_url"
    return $code
}

# Last in PROMPT_COMMAND: put right what your hooks changed since __marshell_prompt_start. Our mark goes in PS0 again if
# something replaced PS0, the folder is reported again if a hook moved, and the plain prompt mark goes in PS1 again.
__marshell_prompt_end() {
    local code=$?
    if [ -n "$__marshell_use_ps0" ]; then
        # Our own C, not any 133;C: a theme's own would leave the attested one out. Guard: printf -v, since assigning to a
        # PS0 a hook made readonly would end this function here, with the promise below still standing.
        case "${PS0:-}" in
            *"$__marshell_ps0"*) ;;
            *) printf -v PS0 '%s' "$__marshell_ps0${PS0:-}" 2>/dev/null ;;
        esac
    fi
    if [ "$PWD" != "$__marshell_pwd" ]; then
        __marshell_urlencode "$PWD"
        [ -n "${__marshell_nonce-}" ] && printf '\033]633;P;Cwd=%s;%s\033\\' "$__marshell_url" "$__marshell_nonce"
        printf '\033]7;file://%s%s\033\\' "${HOSTNAME:-}" "$__marshell_url"
    fi
    if [ -n "${__marshell_nonce-}" ]; then
        local promised=$__marshell_runs
        __marshell_promise
        # A hook broke the promise, or mended it: the attested A again, with it or without. Guard: never with a D, which
        # would end the command a second time; an A alone is the same prompt's.
        [ "$__marshell_runs" != "$promised" ] && __marshell_attest_start
    fi
    case "$PS1" in
        *'133;A'*) ;;
        *) PS1='\[\033]133;A\033\\\]'"$PS1" ;;
    esac
    __marshell_in_prompt=
    return $code
}

# The fallback for older bash or promptvars off, run by a DEBUG trap before each command: the first one after a
# prompt marks the command start. Every path ends with `: "$1"`, which hands `$_` back as the trap found it.
__marshell_preexec() {
    if [ -z "$__marshell_in_prompt" ] && [ -z "$__marshell_ran" ] && [ -z "${COMP_LINE:-}" ] \
        && [ "$BASH_COMMAND" != __marshell_prompt_start ]; then
        __marshell_ran=1
        printf '\033]133;C\033\\'
        [ -n "${__marshell_nonce-}" ] && printf '\033]633;C;%s\033\\' "$__marshell_nonce"
    fi
    : "$1"
}

# bash 5.1 and later run every element of an array PROMPT_COMMAND: ours go first and last. Older bash, or a string,
# keeps the one-string form.
if { [ "${BASH_VERSINFO[0]}" -gt 5 ] || { [ "${BASH_VERSINFO[0]}" -eq 5 ] && [ "${BASH_VERSINFO[1]}" -ge 1 ]; }; } \
    && [[ "$(declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
    PROMPT_COMMAND=(__marshell_prompt_start ${PROMPT_COMMAND[@]+"${PROMPT_COMMAND[@]}"} __marshell_prompt_end)
else
    PROMPT_COMMAND="__marshell_prompt_start"$'\n'"${PROMPT_COMMAND:-}"$'\n'"__marshell_prompt_end"
fi
if [ -n "$__marshell_use_ps0" ]; then
    # Ours first: a PS0 that ends in `\\` (a theme's `\e\\`) would otherwise escape the `$` that starts ours.
    PS0="$__marshell_ps0${PS0:-}"
# A DEBUG trap someone else set stays theirs on this path: without ours there is no "running" state. Bash before 5.1
# runs only PROMPT_COMMAND[0], so an array entry can't fake a mark there.
elif [ -z "$(trap -p DEBUG)" ]; then
    trap '__marshell_preexec "$_"' DEBUG
fi
