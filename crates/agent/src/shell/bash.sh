# Codeyard shell integration (bash): started with --rcfile, so a login shell's files are read here first.
[ -f /etc/profile ] && . /etc/profile
for __cy_f in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile"; do
  if [ -f "$__cy_f" ]; then . "$__cy_f"; break; fi
done
unset __cy_f
# A terminal on a server: the folder of the `codeyard` command comes first again, whatever the files above made of PATH.
if [ -n "$CODEYARD_REMOTE_BIN" ]; then
  __cy_path=":$PATH:"
  __cy_path=${__cy_path//":$CODEYARD_REMOTE_BIN:"/:}
  __cy_path="${__cy_path#:}"
  __cy_path="${__cy_path%:}"
  export PATH="$CODEYARD_REMOTE_BIN${__cy_path:+:$__cy_path}"
  unset __cy_path
fi
if [[ $- == *i* && -z "$__cy_loaded" && "$TERM_PROGRAM" == codeyard ]]; then
  __cy_loaded=1
  # The editor counts a command as finished (133;D) only after it saw it start (133;C).
  __cy_prompt() {
    local ret=$?
    local __cy_pwd=${PWD//\%/%25}
    printf '\e]133;D;%s\a' "$ret"
    printf '\e]7;file://%s%s\a' "$HOSTNAME" "$__cy_pwd"
    printf '\e]133;A\a'
    return $ret
  }
  PROMPT_COMMAND="__cy_prompt${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
  # bash 4.4 and later show PS0 when a command starts (bash 3.2 marks prompts and folders only; its line editor also
  # misplaces the cursor after a zero-width part at the end of a prompt that wraps, so it gets no 133;B either).
  if (( BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4) )); then
    PS0='\[\e]133;C\a\]'"$PS0"
    # 133;B marks where the prompt ends and typing starts: the last thing in PS1, as a zero-width part (\[ \]). It is added
    # after every other prompt hook ran (a theme such as starship sets PS1 anew for each prompt) and only when PS1 lacks it.
    __cy_prompt_end() {
      local ret=$?
      [[ $PS1 == *'133;B'* ]] || PS1="$PS1"'\[\e]133;B\a\]'
      return $ret
    }
    # A newline, not `;`: the user's PROMPT_COMMAND may end with one. A PROMPT_COMMAND array (bash 5.1) gets an element.
    if [[ "$(declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
      PROMPT_COMMAND+=(__cy_prompt_end)
    else
      PROMPT_COMMAND="$PROMPT_COMMAND"$'\n'__cy_prompt_end
    fi
  fi
fi
