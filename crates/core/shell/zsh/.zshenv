# StackADE starts zsh with ZDOTDIR pointing here, so zsh reads these files instead of yours.
# Each one loads your file of the same name, with ZDOTDIR set to your folder, and comes back.
# Nothing of yours is edited.

# Before anything of yours: the nonce StackADE gave this tab goes into a variable no child inherits, and out of the
# environment. Only marks that carry it (OSC 633) are this shell's own. WSL hands it over on fd 9.
if [[ -n ${STACKADE_NONCE_FD-} ]]; then
    IFS= read -r __stackade_nonce <&9
    exec 9<&-
    unset STACKADE_NONCE_FD
elif [[ -n ${STACKADE_NONCE+x} ]]; then
    __stackade_nonce=$STACKADE_NONCE
fi
unset STACKADE_NONCE

__stackade_shim=$ZDOTDIR
__stackade_user_set=${STACKADE_USER_ZDOTDIR:+1}
__stackade_user=${STACKADE_USER_ZDOTDIR:-$HOME}
unset STACKADE_USER_ZDOTDIR

# Hands ZDOTDIR back once startup is over: to your folder, or unset if you never set one.
__stackade_restore() {
    if [[ -z $__stackade_user_set && $__stackade_user == "$HOME" ]]; then
        unset ZDOTDIR
    else
        export ZDOTDIR=$__stackade_user
    fi
    unset __stackade_shim __stackade_user __stackade_user_set
    unfunction __stackade_restore
}

ZDOTDIR=$__stackade_user
[[ -r $ZDOTDIR/.zshenv ]] && source "$ZDOTDIR/.zshenv"
# Your .zshenv may have moved ZDOTDIR; the later files then come from there.
[[ $ZDOTDIR != "$__stackade_user" ]] && __stackade_user_set=1
__stackade_user=$ZDOTDIR

if [[ -o interactive || -o login ]]; then
    ZDOTDIR=$__stackade_shim
else
    __stackade_restore
fi
