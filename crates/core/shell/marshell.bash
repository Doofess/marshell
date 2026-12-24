# Marshell shell integration for bash (3.2 and later). Marshell starts bash with this file as
# --init-file. It loads your own startup files first, the way bash would, and never edits them.
# It marks each prompt and command (OSC 133) and reports the folder (OSC 7), so Marshell can
# show whether a command is running and how the last one ended.

# Before anything else, your rc included: the nonce Marshell gave this tab goes into a variable no child inherits, and
# out of the environment. Only marks that carry it (OSC 633) are this shell's own. WSL hands it over on fd 9.
# #450: the one-shot file Marshell's typed line comes in, given only while "Allow Marshell to Input" is on. Out of the
# environment as well, so no program this shell starts learns it. WSL hands its path over on fd 9 too, as the line
# after the nonce, in the distro's own form, and never in the environment.
__marshell_input_file=
if [ -n "${MARSHELL_NONCE_FD-}" ]; then
    IFS= read -r __marshell_nonce <&9
    IFS= read -r __marshell_input_file <&9 || __marshell_input_file=
    exec 9<&-
    unset MARSHELL_NONCE_FD
else
    if [ -n "${MARSHELL_NONCE+x}" ]; then
        __marshell_nonce=$MARSHELL_NONCE
    fi
    __marshell_input_file=${MARSHELL_INPUT_FILE-}
fi
unset MARSHELL_NONCE MARSHELL_INPUT_FILE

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
        # #450: what this prompt says of Marshell's input keys goes before its A, so it is this prompt's.
        __marshell_input_prompt
        # #538: whether PS0 will mark the next command, before the A as well. Then Marshell knows that what runs until that
        # mark is the prompt's own (your PS1's git). It says so only while PS0 holds our mark (yours may be readonly) and
        # bash's stderr, where PS0 goes, is the terminal. With the DEBUG trap it says nothing: the trap may be replaced, and
        # Marshell trusts it once it has marked a command.
        local runs=
        if [[ -n $__marshell_use_ps0 && ${PS0-} == *"$__marshell_ps0"* && -t 2 ]] && shopt -q promptvars; then
            printf -v runs '\033]633;P;MarshellRuns=1;%s\033\\' "$__marshell_nonce"
        fi
        printf '\033]633;D;%s;%s\033\\\033]633;P;Cwd=%s;%s\033\\%s%s\033]633;A;%s\033\\' \
            "$__marshell_code" "$__marshell_nonce" "$__marshell_url" "$__marshell_nonce" "$__marshell_input_props" \
            "$runs" "$__marshell_nonce"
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

# ---- #450: Marshell's input keys ----
# With "Allow Marshell to Input" on, Marshell asks readline, through keys only it sends, whether the line is empty and
# ready, then has this shell put Marshell's line in and run it. readline reads keys in order, so an answer counts every
# key typed before its key. Each answer is numbered and attested with the nonce:
#   ESC ] 633 ; Q ; <seq> ; <state> ; <nonce> ST
# The keys, as Marshell writes them (the CSI of Ctrl+Shift+F9 to F12, which no keyboard layout changes):
#   ESC [ 20 ; 6 ~  query   ready, or no-<reason>
#   ESC [ 21 ; 6 ~  insert  reads and deletes the one-shot file, and sets READLINE_LINE to its line: inserted, or no-<reason>
#   ESC [ 23 ; 6 ~  accept  runs the line only if the insert armed it and it is unchanged: accepted, or no-<reason>
#   ESC [ 24 ; 6 ~  abort   takes the armed line out again, if unchanged: aborted, or no-<reason>
# The line is never typed key by key: no binding of yours on a printable key sees it. The file holds two lines: the seq
# the insert's answer will carry, then the line.
# A `bind -x` command can't run accept-line itself, so the accept key is a macro: ESC [ 33 ; 6 ~, bound to the check,
# then ESC [ 34 ; 6 ~, which the check binds to accept-line only when the line may run, and every prompt binds back to
# redraw-current-line. Marshell never sends those two.
# Marshell binds the six only while each is unbound or already its own, in every keymap. A key you bound to one of them
# yourself stays yours: the prompt then says Marshell's keys aren't there, and Marshell doesn't type.
__marshell_input_seq=0
__marshell_input_armed=
__marshell_input_is_armed=
__marshell_input_cont=
__marshell_input_why=
__marshell_input_props=

# Numbers one answer and attests it. To the terminal itself, so a redirection of yours can't swallow it.
__marshell_input_reply() {
    __marshell_input_seq=$((__marshell_input_seq + 1))
    printf '\033]633;Q;%s;%s;%s\033\\' "$__marshell_input_seq" "$1" "${__marshell_nonce-}" >/dev/tty
}

# Why the line isn't ready for Marshell's, into __marshell_input_why, and 1 then. Ready: an empty line with the cursor
# at 0 (a line called back with C-o, or keys typed ahead, leave text there); a primary prompt (no PS2 shown since the
# prompt: bash's parser holds an open quote while readline's line is empty); no function named `builtin` or `cd`,
# which Marshell's line goes past or through; no cdspell, which "corrects" a missing folder to a near one; history
# expansion with its usual characters, so single quotes keep Marshell's words literal; and no byte waiting on the
# terminal (a line the terminal holds unread: keys that came with the query key readline has already read ahead, and
# Marshell refuses a tab typed in since its prompt itself). Vi command mode never gets here: its keys answer no-vicmd.
__marshell_input_ready() {
    __marshell_input_why=
    if [ -n "$READLINE_LINE" ] || [ "${READLINE_POINT:-0}" -ne 0 ]; then
        __marshell_input_why=no-buffer
    elif [ -n "$__marshell_input_cont" ]; then
        __marshell_input_why=no-cont
    elif declare -F builtin >/dev/null || declare -F cd >/dev/null; then
        __marshell_input_why=no-shadow
    elif shopt -q cdspell; then
        __marshell_input_why=no-cdspell
    elif [[ -o histexpand && ${histchars-!^#} != '!^#' ]]; then
        __marshell_input_why=no-histchars
    elif read -r -t 0 </dev/tty; then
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

# Reads and deletes the one-shot file first, whatever happens next, so a line is never used twice, and takes it only
# when its seq is the one this answer carries, so a stale file is never used.
__marshell_input_insert() {
    local f=$__marshell_input_file seq= line= rest= ok=
    __marshell_input_is_armed=
    __marshell_input_armed=
    if [ -n "$f" ] && [ -f "$f" ]; then
        {
            IFS= read -r seq && IFS= read -r line
            # Exactly two lines, the second with no newline after it.
            [ $? -ne 0 ] && [ -n "$line" ] && ! IFS= read -r rest && [ -z "$rest" ] && ok=1
        } <"$f"
        # Past a function of yours named `command` or `rm`.
        builtin command rm -f -- "$f"
    fi
    if [ -z "$ok" ] || [ "$seq" != "$((__marshell_input_seq + 1))" ]; then
        __marshell_input_reply no-file
    elif ! __marshell_input_ready; then
        __marshell_input_reply "$__marshell_input_why"
    else
        case $line in
            *[[:cntrl:]]*) __marshell_input_reply no-text ;;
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

# The first half of the accept macro: the hidden key after it runs accept-line only if this bound it so. No abort key
# follows an accept, so a changed line goes here, never to run. Nothing on it is yours: Marshell holds your keys while
# it types, and its query found the line empty.
__marshell_input_accept() {
    if [ -z "$__marshell_input_is_armed" ]; then
        __marshell_input_reply no-armed
    elif [ "$READLINE_LINE" != "$__marshell_input_armed" ]; then
        __marshell_input_is_armed=
        READLINE_LINE=
        READLINE_POINT=0
        __marshell_input_reply no-changed
    else
        __marshell_input_is_armed=
        bind -m emacs '"\e[34;6~": accept-line'
        bind -m vi-insert '"\e[34;6~": accept-line'
        # The answer first: accept-line comes after this, and the command's C after that.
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

# In vi command mode each of the keys answers no-vicmd and changes nothing: unbound, readline would read the sequence
# as vi commands (`~` swaps case).
__marshell_input_vicmd() {
    __marshell_input_reply no-vicmd
}

# 'no-taken' into __marshell_input_why when one of the six keys, or a longer key that starts with one, is bound in any
# keymap to anything but Marshell's own binding, and 1 then. One command substitution, so one fork, and only in a
# tab started with the toggle on. A key you bound that is a prefix of Marshell's isn't looked for.
__marshell_input_taken() {
    local binds
    binds=$(for m in emacs vi-insert vi-command; do
        # bash's own echo and bind: past a function of yours of either name.
        builtin echo @X; builtin bind -m "$m" -X; builtin echo @s; builtin bind -m "$m" -s
        builtin echo @p; builtin bind -m "$m" -p
    done 2>/dev/null)
    __marshell_input_taken_in <<<"$binds"
}

# __marshell_input_taken's reading of what `bind` printed, from stdin: each of `bind -X`, `-s` and `-p` after its own
# line, @X, @s or @p (no line `bind` prints starts with @). Each line is read in its own section: bash 5.1 and 5.2 print
# a `bind -x` command as `"<key>": "<command>"`, the form `bind -s` prints a macro in, where 5.3 prints
# `"<key>" "<command>"`, so a macro of yours that types the text of Marshell's command is never taken for its binding.
__marshell_input_taken_in() {
    local line section=
    while IFS= read -r line; do
        case $line in
            @[Xsp]) section=${line#@}; continue ;;
            '"\e[20;6~'* | '"\e[21;6~'* | '"\e[23;6~'* | '"\e[24;6~'* | '"\e[33;6~'* | '"\e[34;6~'*) ;;
            *) continue ;;
        esac
        case $section$line in
            X'"\e[20;6~" "__marshell_input_query"' | X'"\e[20;6~": "__marshell_input_query"') ;;
            X'"\e[21;6~" "__marshell_input_insert"' | X'"\e[21;6~": "__marshell_input_insert"') ;;
            X'"\e[33;6~" "__marshell_input_accept"' | X'"\e[33;6~": "__marshell_input_accept"') ;;
            X'"\e[24;6~" "__marshell_input_abort"' | X'"\e[24;6~": "__marshell_input_abort"') ;;
            X'"\e['[23][0-4]';6~" "__marshell_input_vicmd"' | X'"\e['[23][0-4]';6~": "__marshell_input_vicmd"') ;;
            s'"\e[23;6~": "\e[33;6~\e[34;6~"') ;;
            p'"\e[34;6~": redraw-current-line' | p'"\e[34;6~": accept-line') ;;
            *)
                __marshell_input_why=no-taken
                return 1
                ;;
        esac
    done
    return 0
}

# Whether a bash of version <major> <minor> can hold Marshell's keys: 5.1 or later. Before 5.1, `bind -x` keeps one
# command per key for every keymap, so the vi command keymap's binding would replace the query in emacs mode too.
__marshell_input_new_enough() {
    [ "$1" -gt 5 ] || { [ "$1" -eq 5 ] && [ "$2" -ge 1 ]; }
}

# Run at every prompt with a nonce, before its A: drops any armed line, binds the keys again where they are free or
# Marshell's (an inputrc read again, or `set -o vi`, keeps them bound), and sets the properties printed before A.
# Nothing without the one-shot file: the toggle was off when the tab started.
__marshell_input_prompt() {
    __marshell_input_props=
    __marshell_input_is_armed=
    __marshell_input_armed=
    __marshell_input_cont=
    __marshell_input_why=
    [ -n "$__marshell_input_file" ] || return 0
    local m k
    # The owner's ruling 1 of 2026-12-12: bash 5.1 or later (`__marshell_input_new_enough`).
    if ! __marshell_input_new_enough "${BASH_VERSINFO[0]}" "${BASH_VERSINFO[1]}"; then
        __marshell_input_why=no-oldbash
    elif [[ $- != *i* ]] || ! { [ -o emacs ] || [ -o vi ]; }; then
        __marshell_input_why=no-readline
    elif ! shopt -q promptvars; then
        __marshell_input_why=no-promptvars
    else
        __marshell_input_taken
    fi
    if [ -z "$__marshell_input_why" ]; then
        # PS2 notes that it was shown, the way PS0 notes a command; this prompt cleared the note above.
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
        for k in 20 21 23 24 33 34; do
            bind -m vi-command -x "\"\\e[$k;6~\": __marshell_input_vicmd"
        done
        printf -v __marshell_input_props '\033]633;P;MarshellInput=1;%s\033\\\033]633;P;MarshellInputSeq=%s;%s\033\\' \
            "$__marshell_nonce" "$__marshell_input_seq" "$__marshell_nonce"
    else
        printf -v __marshell_input_props '\033]633;P;MarshellInput=0;%s\033\\\033]633;P;MarshellInputWhy=%s;%s\033\\' \
            "$__marshell_nonce" "$__marshell_input_why" "$__marshell_nonce"
    fi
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
