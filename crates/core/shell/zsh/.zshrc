# StackADE: loads your .zshrc, then StackADE's prompt marks. See .zshenv here.

ZDOTDIR=$__stackade_user
[[ -r $ZDOTDIR/.zshrc ]] && source "$ZDOTDIR/.zshrc"
__stackade_user=$ZDOTDIR
source "${__stackade_shim:h}/stackade.zsh"

if [[ -o login ]]; then
    ZDOTDIR=$__stackade_shim
else
    __stackade_restore
fi
