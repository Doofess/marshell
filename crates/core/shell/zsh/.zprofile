# StackADE: loads your .zprofile, then comes back. See .zshenv here.

ZDOTDIR=$__stackade_user
[[ -r $ZDOTDIR/.zprofile ]] && source "$ZDOTDIR/.zprofile"
__stackade_user=$ZDOTDIR
ZDOTDIR=$__stackade_shim
