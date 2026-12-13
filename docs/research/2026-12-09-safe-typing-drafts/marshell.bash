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
__marshell_code=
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
__marshell_urlencode() {
    local LC_ALL=C s=$1 c i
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

# First in PROMPT_COMMAND: note how the last command ended, before another hook changes $?.
__marshell_prompt_start() {
    local code=$?
    __marshell_in_prompt=1
    __marshell_code=
    [ -n "$__marshell_ran" ] && __marshell_code=$code
    __marshell_ran=
    return $code
}

# Last in PROMPT_COMMAND: report how the last command ended and the folder, and mark the prompt start. With a nonce the
# attested marks go first (D, the folder, A), so the plain folder report after them comes at the attested prompt, where
# Marshell drops it (before the first command, it knows it by the folder it names). The attested A is printed here, never
# put in PS1: a PS1 your rc exported reaches a nested bash.
# Then the plain prompt mark goes in PS1 again if something replaced PS1.
__marshell_prompt_end() {
    local code=$?
    __marshell_urlencode "$PWD"
    if [ -n "${__marshell_nonce-}" ]; then
        # #450: the input properties go between the folder and A, so they belong to this prompt.
        __marshell_input_prompt
        printf '\033]633;D;%s;%s\033\\\033]633;P;Cwd=%s;%s\033\\%s\033]633;A;%s\033\\' \
            "$__marshell_code" "$__marshell_nonce" "$__marshell_url" "$__marshell_nonce" "$__marshell_input_props" \
            "$__marshell_nonce"
    fi
    if [ -n "$__marshell_code" ]; then
        printf '\033]133;D;%s\033\\' "$__marshell_code"
    else
        printf '\033]133;D\033\\'
    fi
    printf '\033]7;file://%s%s\033\\' "${HOSTNAME:-}" "$__marshell_url"
    case "$PS1" in
        *'133;A'*) ;;
        *) PS1='\[\033]133;A\033\\\]'"$PS1" ;;
    esac
    if [ -n "$__marshell_use_ps0" ]; then
        # Our own C, not any 133;C: a theme's own would leave the attested one out.
        case "${PS0:-}" in
            *"$__marshell_ps0"*) ;;
            *) PS0="$__marshell_ps0${PS0:-}" ;;
        esac
    fi
    __marshell_in_prompt=
    return $code
}

# ---- #450: Marshell's input keys (DRAFT, see README.md in this folder) ----
# With "Allow Marshell to Input" on, Marshell asks this shell, through keys only it sends, whether the edit buffer is
# empty and ready, then has the shell put its line in and run it. The keys reach readline in input order, so the
# answer counts every key typed before it. Each answer is attested with the nonce and numbered:
#   ESC ] 633 ; Q ; <seq> ; <state> ; <nonce> ST
# The keys, as Marshell writes them:
#   query  ESC [ 20 ; 6 ~  (Ctrl+Shift+F9)   state: ready, or no-<reason>
#   insert ESC [ 21 ; 6 ~  (Ctrl+Shift+F10)  reads the one-shot file, puts its line in: inserted, or no-<reason>
#   accept ESC [ 23 ; 6 ~  (Ctrl+Shift+F11)  runs the line only if armed and unchanged: accepted, or no-<reason>
#   abort  ESC [ 24 ; 6 ~  (Ctrl+Shift+F12)  takes the armed line out again: aborted, or no-<reason>
# readline can't make a `bind -x` function accept the line, so accept is a macro: a function key (ESC [ 33 ; 6 ~),
# then a hidden key (ESC [ 34 ; 6 ~) that the function binds to accept-line only when it may run, and that every
# prompt binds back to a redraw. Marshell never sends those two.
# The file's path comes in MARSHELL_INPUT_FILE (Marshell sets it only with the setting on) and leaves the environment
# here. The file holds two lines: the seq this insert's answer will carry, then the line. It is read once and deleted.

__marshell_input_file=${MARSHELL_INPUT_FILE-}
unset MARSHELL_INPUT_FILE
__marshell_input_seq=0
__marshell_input_armed=
__marshell_input_is_armed=
__marshell_input_cont=
__marshell_input_why=
__marshell_input_props=

# Numbers and attests one answer. Written to /dev/tty, so a function of yours that redirected stdout can't swallow it.
__marshell_input_reply() {
    __marshell_input_seq=$((__marshell_input_seq + 1))
    printf '\033]633;Q;%s;%s;%s\033\\' "$__marshell_input_seq" "$1" "${__marshell_nonce-}" >/dev/tty
}

# Why the buffer isn't ready for Marshell's line, into __marshell_input_why; returns 1 then. Ready: an empty line with
# the cursor at 0, a primary prompt (no PS2 shown since the last prompt), no `cd` or `builtin` function, no cdspell
# (an interactive cd that "corrects" a missing folder to a near one), and no byte waiting on the terminal.
__marshell_input_ready() {
    __marshell_input_why=
    if [ -n "$READLINE_LINE" ] || [ "${READLINE_POINT:-0}" -ne 0 ]; then
        __marshell_input_why=no-buffer
    elif [ -n "$__marshell_input_cont" ]; then
        __marshell_input_why=no-continuation
    elif declare -F cd >/dev/null || declare -F builtin >/dev/null; then
        __marshell_input_why=no-shadow
    elif shopt -q cdspell; then
        __marshell_input_why=no-cdspell
    elif read -t 0 </dev/tty; then
        __marshell_input_why=no-pending
    fi
    [ -z "$__marshell_input_why" ]
}

__marshell_input_query() {
    if __marshell_input_ready; then
        __marshell_input_reply ready
    else
        __marshell_input_reply "$__marshell_input_why"
    fi
}

# Reads and deletes the one-shot file first, whatever happens next, so a line is never used twice.
__marshell_input_insert() {
    local f=$__marshell_input_file seq= line=
    __marshell_input_is_armed=
    __marshell_input_armed=
    if [ -n "$f" ] && [ -f "$f" ]; then
        { IFS= read -r seq; IFS= read -r line; } <"$f"
        command rm -f -- "$f"
    fi
    if [ -z "$f" ] || [ "$seq" != "$((__marshell_input_seq + 1))" ]; then
        __marshell_input_reply no-file
    elif ! __marshell_input_ready; then
        __marshell_input_reply "$__marshell_input_why"
    else
        case $line in
            '' | *[[:cntrl:]]*) __marshell_input_reply no-text ;;
            *)
                READLINE_LINE=$line
                READLINE_POINT=${#line}
                __marshell_input_armed=$line
                __marshell_input_is_armed=1
                __marshell_input_reply inserted
                ;;
        esac
    fi
}

# The first half of the accept macro. The hidden key after it runs accept-line only if this bound it so.
__marshell_input_accept() {
    if [ -z "$__marshell_input_is_armed" ]; then
        __marshell_input_reply no-armed
    elif [ "$READLINE_LINE" != "$__marshell_input_armed" ]; then
        __marshell_input_is_armed=
        __marshell_input_reply no-changed
    else
        __marshell_input_is_armed=
        bind -m emacs '"\e[34;6~": accept-line'
        bind -m vi-insert '"\e[34;6~": accept-line'
        __marshell_input_reply accepted
    fi
}

__marshell_input_abort() {
    if [ -z "$__marshell_input_is_armed" ]; then
        __marshell_input_reply no-armed
    elif [ "$READLINE_LINE" != "$__marshell_input_armed" ]; then
        __marshell_input_is_armed=
        __marshell_input_reply no-changed
    else
        __marshell_input_is_armed=
        READLINE_LINE=
        READLINE_POINT=0
        __marshell_input_reply aborted
    fi
}

# In vi command mode every one of the keys answers no-vicmd and changes nothing. Unbound, readline would read the
# sequence as vi commands (`~` swaps case).
__marshell_input_vicmd() {
    __marshell_input_reply no-vicmd
}

# Run at every prompt, before A. It binds the keys again (builtins, no fork), so they are Marshell's whenever the
# property says so, even after an inputrc reload or a `bind` of yours; resets the per-prompt state; and sets the
# properties printed before A. A key you bound to Ctrl+Shift+F9 to F12 yourself is taken back here: a known cost.
__marshell_input_prompt() {
    __marshell_input_props=
    __marshell_input_is_armed=
    __marshell_input_armed=
    __marshell_input_cont=
    local why= m
    if [ -z "$__marshell_input_file" ]; then
        return 0
    elif [ "${BASH_VERSINFO[0]}" -lt 4 ]; then
        why=no-bash3
    elif [[ $- != *i* ]] || ! { [ -o emacs ] || [ -o vi ]; }; then
        why=no-readline
    elif ! shopt -q promptvars; then
        why=no-promptvars
    fi
    if [ -n "$why" ]; then
        printf -v __marshell_input_props '\033]633;P;MarshellInput=0;%s\033\\\033]633;P;MarshellInputWhy=%s;%s\033\\' \
            "$__marshell_nonce" "$why" "$__marshell_nonce"
        return 0
    fi
    # PS2 notes that it was shown, the way PS0 notes a command; this prompt reset the note above.
    case "${PS2-}" in
        *'__marshell_input_cont=1'*) ;;
        *) PS2='${__marshell_nil[__marshell_input_cont=1]-}'"${PS2-> }" ;;
    esac
    for m in emacs vi-insert; do
        bind -m "$m" -x '"\e[20;6~": __marshell_input_query'
        bind -m "$m" -x '"\e[21;6~": __marshell_input_insert'
        bind -m "$m" -x '"\e[33;6~": __marshell_input_accept'
        bind -m "$m" '"\e[23;6~": "\e[33;6~\e[34;6~"'
        bind -m "$m" -x '"\e[24;6~": __marshell_input_abort'
        bind -m "$m" '"\e[34;6~": redraw-current-line'
    done
    for m in '\e[20;6~' '\e[21;6~' '\e[23;6~' '\e[24;6~' '\e[33;6~' '\e[34;6~'; do
        bind -m vi-command -x "\"$m\": __marshell_input_vicmd"
    done
    printf -v __marshell_input_props '\033]633;P;MarshellInput=1;%s\033\\\033]633;P;MarshellInputSeq=%s;%s\033\\' \
        "$__marshell_nonce" "$__marshell_input_seq" "$__marshell_nonce"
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
