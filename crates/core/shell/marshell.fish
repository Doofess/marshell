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

# Each mark ends with ST, which printf writes for `\e\\`. In fish's single quotes `\\` is one backslash, so the formats
# below double it (`\e\\\\`) where bash's and zsh's don't: with one, a mark followed by another prints `e]` and the rest
# as text, the nonce with it (#458).
if not set -q MARSHELL_SHELL_INTEGRATION
    set -g MARSHELL_SHELL_INTEGRATION 1
    set -g __marshell_status ''

    function __marshell_postexec --on-event fish_postexec
        set -g __marshell_status $status
    end

    function __marshell_preexec --on-event fish_preexec
        printf '\e]133;C\e\\\\'
        if test -n "$__marshell_nonce"
            printf '\e]633;C;%s\e\\\\' $__marshell_nonce
        end
    end

    # With a nonce the attested marks go first (D, the folder, A), so the plain folder report after them comes at the
    # attested prompt, where Marshell drops it (before the first command, it knows it by the folder it names). Before the
    # A, MarshellRuns=1 (#538) says that fish_preexec will mark the next command, so what runs until that mark is the
    # prompt's own. Only while our handler is still there.
    function __marshell_prompt --on-event fish_prompt
        # The path percent-encoded as UTF-8, so Marshell reads it back exactly and a folder name can't end the
        # sequence early.
        set -l url (string escape --style=url $PWD)
        if test -n "$__marshell_nonce"
            printf '\e]633;D;%s;%s\e\\\\\e]633;P;Cwd=%s;%s\e\\\\' \
                "$__marshell_status" $__marshell_nonce $url $__marshell_nonce
            if functions -q __marshell_preexec
                printf '\e]633;P;MarshellRuns=1;%s\e\\\\' $__marshell_nonce
            end
            printf '\e]633;A;%s\e\\\\' $__marshell_nonce
        end
        if test -n "$__marshell_status"
            printf '\e]133;D;%s\e\\\\' $__marshell_status
        else
            printf '\e]133;D\e\\\\'
        end
        set -g __marshell_status ''
        printf '\e]7;file://%s%s\e\\\\' $hostname $url
        printf '\e]133;A\e\\\\'
    end
end
