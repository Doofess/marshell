# StackADE: loads your .zlogin, the last startup file, then hands ZDOTDIR back. See .zshenv here.

ZDOTDIR=$__stackade_user
[[ -r $ZDOTDIR/.zlogin ]] && source "$ZDOTDIR/.zlogin"
__stackade_user=$ZDOTDIR
__stackade_restore
