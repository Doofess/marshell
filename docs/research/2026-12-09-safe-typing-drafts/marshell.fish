# Marshell shell integration for fish. Marshell runs this with -C, after fish has read your own
# config. Nothing of yours is edited.
# It marks each prompt and command (OSC 133) and reports the folder (OSC 7), so Marshell can
# show whether a command is running and how the last one ended.

# First: the nonce Marshell gave this tab goes into a global no child inherits, and out of the environment. Only marks
# that carry it (OSC 633) are this shell's own. WSL hands it over on fd 9. Your config ran before this, so what it started
# had the variable (under WSL, the descriptor), and fish can't close fd 9 for itself: a known limit (#434).
if set -q MARSHELL_NONCE_FD
    read -g __marshell_nonce </dev/fd/9
    set -e MARSHELL_NONCE_FD
else if set -q MARSHELL_NONCE
    set -g __marshell_nonce $MARSHELL_NONCE
end
set -e MARSHELL_NONCE
# #450: the path of the one-shot file Marshell's input line comes in (set only with "Allow Marshell to Input" on), out
# of the environment the same way.
if set -q MARSHELL_INPUT_FILE
    set -g __marshell_input_file $MARSHELL_INPUT_FILE
end
set -e MARSHELL_INPUT_FILE

if not set -q MARSHELL_SHELL_INTEGRATION
    set -g MARSHELL_SHELL_INTEGRATION 1
    set -g __marshell_status ''

    # ---- #450: Marshell's input keys (DRAFT, see README.md in this folder) ----
    # With "Allow Marshell to Input" on, Marshell asks fish, through keys only it sends, whether the commandline is
    # empty and ready, then has fish put Marshell's line in and run it. fish runs bindings in input order, so the answer
    # counts every key typed before it. Each answer is attested with the nonce and numbered:
    #   ESC ] 633 ; Q ; <seq> ; <state> ; <nonce> ST
    # The keys, as Marshell writes them:
    #   query  ESC [ 20 ; 6 ~  (ctrl-shift-f9)   ready, or no-<reason>
    #   insert ESC [ 21 ; 6 ~  (ctrl-shift-f10)  reads and deletes the one-shot file, sets the commandline
    #   accept ESC [ 23 ; 6 ~  (ctrl-shift-f11)  executes only if armed and unchanged
    #   abort  ESC [ 24 ; 6 ~  (ctrl-shift-f12)  takes the armed line out again
    # The file holds two lines: the seq this insert's answer will carry, then the line, which ends in a space: execute
    # expands an abbreviation only on the token under the cursor, and after the space there is none.
    set -g __marshell_input_seq 0
    set -g __marshell_input_armed ''
    set -g __marshell_input_is_armed 0
    set -g __marshell_input_props ''

    # Numbers and attests one answer.
    function __marshell_input_reply
        set -g __marshell_input_seq (math $__marshell_input_seq + 1)
        printf '\e]633;Q;%s;%s;%s\e\x5c' $__marshell_input_seq $argv[1] "$__marshell_nonce" >/dev/tty
    end

    # Prints why the commandline isn't ready for Marshell's line, or nothing when it is: empty with the cursor at 0,
    # insert mode (or default mode with the default, emacs-like bindings), no pager or history search open, and not
    # inside an interactive `read` (fish 4.0.1 and later can tell).
    function __marshell_input_why
        set -l buf (commandline | string collect)
        if test -n "$buf"; or test (commandline -C) -ne 0
            echo no-buffer
        else if not test "$fish_bind_mode" = insert
            and not begin
                test "$fish_bind_mode" = default; and test "$fish_key_bindings" = fish_default_key_bindings
            end
            echo no-vicmd
        else if commandline --paging-mode
            echo no-pager
        else if commandline --search-mode
            echo no-search
        else if status is-interactive-read 2>/dev/null
            echo no-read
        end
    end

    function __marshell_input_query
        set -l why (__marshell_input_why)
        if test -n "$why"
            __marshell_input_reply $why
        else
            __marshell_input_reply ready
        end
    end

    # Reads and deletes the one-shot file first, whatever happens next, so a line is never used twice.
    function __marshell_input_insert
        set -g __marshell_input_is_armed 0
        set -g __marshell_input_armed ''
        set -l f "$__marshell_input_file"
        set -l parts
        if test -n "$f"; and test -f "$f"
            set -l content
            read -z content <$f
            command rm -f -- $f
            set parts (string split -m 1 \n -- (string replace -r '\n$' '' -- "$content"))
        end
        if test -z "$f"; or test (count $parts) -lt 2; or test "$parts[1]" != (math $__marshell_input_seq + 1)
            __marshell_input_reply no-file
            return
        end
        set -l line $parts[2]
        set -l why (__marshell_input_why)
        if test -n "$why"
            __marshell_input_reply $why
        else if string match -qr '[\x00-\x1f\x7f]' -- $line; or not string match -q -- '* ' $line
            __marshell_input_reply no-text
        else
            commandline -r -- $line
            commandline -C (string length -- $line)
            set -g __marshell_input_armed $line
            set -g __marshell_input_is_armed 1
            __marshell_input_reply inserted
        end
    end

    function __marshell_input_accept
        set -l buf (commandline | string collect)
        if test "$__marshell_input_is_armed" != 1
            __marshell_input_reply no-armed
        else if test "$buf" != "$__marshell_input_armed"
            set -g __marshell_input_is_armed 0
            __marshell_input_reply no-changed
        else
            set -g __marshell_input_is_armed 0
            __marshell_input_reply accepted
            commandline -f execute
        end
    end

    function __marshell_input_abort
        set -l buf (commandline | string collect)
        if test "$__marshell_input_is_armed" != 1
            __marshell_input_reply no-armed
        else if test "$buf" != "$__marshell_input_armed"
            set -g __marshell_input_is_armed 0
            __marshell_input_reply no-changed
        else
            set -g __marshell_input_is_armed 0
            commandline -r ''
            __marshell_input_reply aborted
        end
    end

    # Run at every attested prompt, before A. It binds the keys again in every mode there is now, so they are
    # Marshell's whenever the property says so (fish_vi_key_bindings and the like rebind), resets the armed line, and
    # sets the properties printed before A. A key you bound to ctrl-shift-f9 to f12 yourself is taken back here.
    # fish 4 names the keys; fish 3 binds the raw sequence.
    function __marshell_input_prompt
        set -g __marshell_input_props ''
        set -g __marshell_input_is_armed 0
        set -g __marshell_input_armed ''
        test -n "$__marshell_input_file"; or return 0
        set -l keys ctrl-shift-f9 ctrl-shift-f10 ctrl-shift-f11 ctrl-shift-f12
        if string match -qr '^3\.' -- $version
            set keys \e\[20\;6~ \e\[21\;6~ \e\[23\;6~ \e\[24\;6~
        end
        for m in (bind --list-modes) default insert
            bind -M $m $keys[1] __marshell_input_query
            bind -M $m $keys[2] __marshell_input_insert
            bind -M $m $keys[3] __marshell_input_accept
            bind -M $m $keys[4] __marshell_input_abort
        end
        set -g __marshell_input_props (printf '\e]633;P;MarshellInput=1;%s\e\x5c\e]633;P;MarshellInputSeq=%s;%s\e\x5c' \
            $__marshell_nonce $__marshell_input_seq $__marshell_nonce | string collect)
    end

    function __marshell_postexec --on-event fish_postexec
        set -g __marshell_status $status
    end

    function __marshell_preexec --on-event fish_preexec
        printf '\e]133;C\e\x5c'
        if test -n "$__marshell_nonce"
            printf '\e]633;C;%s\e\x5c' $__marshell_nonce
        end
    end

    # With a nonce the attested marks go first (D, the folder, A), so the plain folder report after them comes at the
    # attested prompt, where Marshell drops it (before the first command, it knows it by the folder it names).
    function __marshell_prompt --on-event fish_prompt
        # The path percent-encoded as UTF-8, so Marshell reads it back exactly and a folder name can't end the
        # sequence early.
        set -l url (string escape --style=url $PWD)
        if test -n "$__marshell_nonce"
            # #450: the input properties go between the folder and A, so they belong to this prompt.
            __marshell_input_prompt
            printf '\e]633;D;%s;%s\e\x5c\e]633;P;Cwd=%s;%s\e\x5c%s\e]633;A;%s\e\x5c' \
                "$__marshell_status" $__marshell_nonce $url $__marshell_nonce "$__marshell_input_props" $__marshell_nonce
        end
        if test -n "$__marshell_status"
            printf '\e]133;D;%s\e\x5c' $__marshell_status
        else
            printf '\e]133;D\e\x5c'
        end
        set -g __marshell_status ''
        printf '\e]7;file://%s%s\e\x5c' $hostname $url
        printf '\e]133;A\e\x5c'
    end
end
