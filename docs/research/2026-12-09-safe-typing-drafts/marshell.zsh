# Marshell shell integration for zsh. The startup files in zsh/ load your own ones first and
# then this file. Nothing of yours is edited.
# It marks each prompt and command (OSC 133) and reports the folder (OSC 7), so Marshell can
# show whether a command is running and how the last one ended.

# The shim's .zshenv took the tab's nonce already; this is for a start without it. Never exported.
if [[ -n ${MARSHELL_NONCE+x} ]]; then
    typeset -g __marshell_nonce=$MARSHELL_NONCE
fi
unset MARSHELL_NONCE
# #450: the same for the input file's path, which the shim's .zshenv also takes first.
if [[ -n ${MARSHELL_INPUT_FILE+x} ]]; then
    typeset -g __marshell_input_file=$MARSHELL_INPUT_FILE
fi
unset MARSHELL_INPUT_FILE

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
# PS1: a PS1 your rc exported reaches a nested zsh.
__marshell_precmd() {
    local code=
    [[ -n $__marshell_ran ]] && code=$__marshell_status
    __marshell_ran=
    __marshell_urlencode "$PWD"
    if [[ -n ${__marshell_nonce-} ]]; then
        # #450: the input properties go between the folder and A, so they belong to this prompt.
        __marshell_input_prompt
        printf '\e]633;D;%s;%s\e\\\e]633;P;Cwd=%s;%s\e\\%s\e]633;A;%s\e\\' \
            "$code" "$__marshell_nonce" "$__marshell_url" "$__marshell_nonce" "$__marshell_input_props" \
            "$__marshell_nonce"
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

# ---- #450: Marshell's input keys (DRAFT, see README.md in this folder) ----
# With "Allow Marshell to Input" on, Marshell asks zle, through keys only it sends, whether the edit buffer is empty
# and ready, then has zle put Marshell's line in and run it. zle runs widgets in input order, so the answer counts
# every key typed before it. Each answer is attested with the nonce and numbered:
#   ESC ] 633 ; Q ; <seq> ; <state> ; <nonce> ST
# The keys, as Marshell writes them:
#   query  ESC [ 20 ; 6 ~  (Ctrl+Shift+F9)   ready, or no-<reason>
#   insert ESC [ 21 ; 6 ~  (Ctrl+Shift+F10)  reads and deletes the one-shot file, sets BUFFER: inserted, or no-<reason>
#   accept ESC [ 23 ; 6 ~  (Ctrl+Shift+F11)  runs .accept-line only if armed and unchanged: accepted, or no-<reason>
#   abort  ESC [ 24 ; 6 ~  (Ctrl+Shift+F12)  takes the armed line out again: aborted, or no-<reason>
# The file holds two lines: the seq this insert's answer will carry, then the line.
typeset -gi __marshell_input_seq=0
typeset -g __marshell_input_armed= __marshell_input_is_armed= __marshell_input_why= __marshell_input_props=

# Numbers and attests one answer.
__marshell_input_reply() {
    (( __marshell_input_seq++ ))
    printf '\e]633;Q;%s;%s;%s\e\\' "$__marshell_input_seq" "$1" "${__marshell_nonce-}" >/dev/tty
}

# Why the buffer isn't ready for Marshell's line, into __marshell_input_why; returns 1 then. Ready: an empty buffer with
# the cursor at 0, a first line (CONTEXT start, nothing in PREBUFFER), the emacs or vi insert keymap, no region, no
# byte pending, insert (not overwrite) mode, no CORRECT_ALL (it would stop at a "correct to?" question) and no
# function named builtin.
__marshell_input_ready() {
    __marshell_input_why=
    if [[ -n $BUFFER ]] || (( CURSOR != 0 )); then
        __marshell_input_why=no-buffer
    elif [[ $CONTEXT != start || -n $PREBUFFER ]]; then
        __marshell_input_why=no-continuation
    elif [[ $KEYMAP == vicmd ]]; then
        __marshell_input_why=no-vicmd
    elif [[ $KEYMAP != (main|emacs|viins) ]]; then
        __marshell_input_why=no-keymap
    elif (( REGION_ACTIVE )); then
        __marshell_input_why=no-region
    elif (( PENDING )); then
        __marshell_input_why=no-pending
    elif [[ $ZLE_STATE != *insert* ]]; then
        __marshell_input_why=no-overwrite
    elif [[ -o correctall ]]; then
        __marshell_input_why=no-correct
    elif (( ${+functions[builtin]} )); then
        __marshell_input_why=no-shadow
    fi
    [[ -z $__marshell_input_why ]]
}

__marshell_input_query() {
    if __marshell_input_ready; then
        __marshell_input_reply ready
    else
        __marshell_input_reply $__marshell_input_why
    fi
}

# Reads and deletes the one-shot file first, whatever happens next, so a line is never used twice. A word of the line
# that is an alias or a global alias, in the form written (quotes included, the way zsh matches it), refuses.
__marshell_input_insert() {
    emulate -L zsh
    local f=${__marshell_input_file-} seq= line= w
    local -a lines
    __marshell_input_is_armed=
    __marshell_input_armed=
    if [[ -n $f && -f $f ]]; then
        lines=("${(@f)$(<$f)}")
        command rm -f -- $f
        seq=${lines[1]-}
        line=${lines[2]-}
    fi
    if [[ -z $f || $seq != $(( __marshell_input_seq + 1 )) ]]; then
        __marshell_input_reply no-file
        return
    fi
    if ! __marshell_input_ready; then
        __marshell_input_reply $__marshell_input_why
        return
    fi
    if [[ -z $line || $line == *[[:cntrl:]]* ]]; then
        __marshell_input_reply no-text
        return
    fi
    for w in ${(z)line}; do
        if (( ${+aliases[$w]} || ${+galiases[$w]} )); then
            __marshell_input_reply no-alias
            return
        fi
    done
    BUFFER=$line
    CURSOR=$#BUFFER
    __marshell_input_armed=$line
    __marshell_input_is_armed=1
    __marshell_input_reply inserted
}

# .accept-line is zsh's own: a plugin that wraps accept-line can't change it.
__marshell_input_accept() {
    if [[ -z $__marshell_input_is_armed ]]; then
        __marshell_input_reply no-armed
    elif [[ $BUFFER != "$__marshell_input_armed" ]]; then
        __marshell_input_is_armed=
        __marshell_input_reply no-changed
    else
        __marshell_input_is_armed=
        __marshell_input_reply accepted
        zle .accept-line
    fi
}

__marshell_input_abort() {
    if [[ -z $__marshell_input_is_armed ]]; then
        __marshell_input_reply no-armed
    elif [[ $BUFFER != "$__marshell_input_armed" ]]; then
        __marshell_input_is_armed=
        __marshell_input_reply no-changed
    else
        __marshell_input_is_armed=
        BUFFER=
        CURSOR=0
        __marshell_input_reply aborted
    fi
}

# In vi command mode every one of the keys answers no-vicmd and changes nothing. Unbound, zle would read the sequence
# as vi commands (`~` swaps case).
__marshell_input_vicmd() {
    __marshell_input_reply no-vicmd
}

zle -N __marshell_input_query
zle -N __marshell_input_insert
zle -N __marshell_input_accept
zle -N __marshell_input_abort
zle -N __marshell_input_vicmd

# Run at every attested prompt, before A. It binds the keys again (builtins, no fork), so they are Marshell's whenever
# the property says so, even after a `bindkey -e`/`-v` or a plugin's bindkey; resets the armed line; and sets the
# properties printed before A. A key you bound to Ctrl+Shift+F9 to F12 yourself is taken back here: a known cost.
__marshell_input_prompt() {
    __marshell_input_props=
    __marshell_input_is_armed=
    __marshell_input_armed=
    [[ -n ${__marshell_input_file-} ]] || return 0
    local why= k
    if [[ ! -o zle ]]; then
        why=no-zle
    fi
    if [[ -n $why ]]; then
        printf -v __marshell_input_props '\e]633;P;MarshellInput=0;%s\e\\\e]633;P;MarshellInputWhy=%s;%s\e\\' \
            "$__marshell_nonce" "$why" "$__marshell_nonce"
        return 0
    fi
    for k in main emacs viins; do
        bindkey -M $k '^[[20;6~' __marshell_input_query
        bindkey -M $k '^[[21;6~' __marshell_input_insert
        bindkey -M $k '^[[23;6~' __marshell_input_accept
        bindkey -M $k '^[[24;6~' __marshell_input_abort
    done
    for k in '^[[20;6~' '^[[21;6~' '^[[23;6~' '^[[24;6~'; do
        bindkey -M vicmd $k __marshell_input_vicmd
    done
    printf -v __marshell_input_props '\e]633;P;MarshellInput=1;%s\e\\\e]633;P;MarshellInputSeq=%s;%s\e\\' \
        "$__marshell_nonce" "$__marshell_input_seq" "$__marshell_nonce"
}

precmd_functions=(__marshell_save_status $precmd_functions __marshell_precmd)
preexec_functions+=(__marshell_preexec)
