ZDOTDIR="$__cy_user"
[ -f "$ZDOTDIR/.zlogin" ] && . "$ZDOTDIR/.zlogin"
# As in .zshrc: this file is the last one read.
[[ -n "$CODEYARD_REMOTE_BIN" ]] && emulate zsh -c 'path=("$CODEYARD_REMOTE_BIN" "${(@)path:#$CODEYARD_REMOTE_BIN}")'
unset __cy_dir __cy_user
