# shellcheck shell=bash
# Zepix Shell Integration for Bash
# Enables OSC 7 (CWD), OSC 133 (Semantic Prompts), and SSH/Sudo wrappers.

if [[ "$-" != *i* ]]; then builtin return; fi

if [[ "$ZEPIX_SHELL_FEATURES" == *"path"* && -n "$ZEPIX_BIN_DIR" ]]; then
  if [[ ":$PATH:" != *":$ZEPIX_BIN_DIR:"* ]]; then
    export PATH="$PATH:$ZEPIX_BIN_DIR"
  fi
fi

if [[ "$ZEPIX_SHELL_FEATURES" == *"sudo"* && -n "$TERMINFO" ]]; then
  function sudo {
    builtin local sudo_has_sudoedit_flags="no"
    for arg in "$@"; do
      if [[ "$arg" == "-e" || "$arg" == "--edit" ]]; then
        sudo_has_sudoedit_flags="yes"
        builtin break
      fi
      if [[ "$arg" != -* && "$arg" != *=* ]]; then
        builtin break
      fi
    done
    if [[ "$sudo_has_sudoedit_flags" == "yes" ]]; then
      builtin command sudo "$@"
    else
      builtin command sudo --preserve-env=TERMINFO "$@"
    fi
  }
fi

if [[ "$ZEPIX_SHELL_FEATURES" == *ssh-* ]]; then
  function ssh() {
    builtin local ssh_term ssh_opts
    ssh_term="xterm-256color"
    ssh_opts=()

    if [[ "$ZEPIX_SHELL_FEATURES" == *ssh-env* ]]; then
      ssh_opts+=(-o "SetEnv COLORTERM=truecolor")
      ssh_opts+=(-o "SendEnv TERM_PROGRAM TERM_PROGRAM_VERSION")
    fi

    TERM="$ssh_term" builtin command ssh "${ssh_opts[@]}" "$@"
  }
fi

_zepix_executing=""
_zepix_last_reported_cwd=""

function __zepix_urlencode() {
  local string="$1"
  local encoded=""
  local i char c
  local LC_ALL=C
  for ((i = 0; i < ${#string}; i++)); do
    char="${string:$i:1}"
    case "$char" in
    [a-zA-Z0-9._~/-])
      encoded+="$char"
      ;;
    *)
      c=$(printf '%d' "'$char")
      encoded+="%$(printf '%02X' "$c")"
      ;;
    esac
  done
  builtin printf '%s' "$encoded"
}

function __zepix_precmd() {
  local ret="${1:-$?}"
  if test "$_zepix_executing" != "0"; then
    _ZEPIX_SAVE_PS1="$PS1"
    _ZEPIX_SAVE_PS2="$PS2"

    PS1='\[\e]133;P;k=i\a\]'$PS1'\[\e]133;B\a\]'
    PS2='\[\e]133;P;k=s\a\]'$PS2'\[\e]133;B\a\]'

    if [[ "$PS1" == *"\n"* ]]; then
      PS1="${PS1//\\n/\\n\\[\\e]133;P;k=s\\a\\]}"
    fi

    if [[ "$ZEPIX_SHELL_FEATURES" == *"cursor"* ]]; then
      builtin local cursor=5
      [[ "$ZEPIX_SHELL_FEATURES" == *"cursor:steady"* ]] && cursor=6

      [[ "$PS1" != *"\[\e[${cursor} q\]"* ]] && PS1=$PS1"\[\e[${cursor} q\]"
      [[ "$PS0" != *$'\e[0 q'* ]] && PS0=$PS0$'\e[0 q'
    fi

    if [[ "$ZEPIX_SHELL_FEATURES" == *"title"* ]]; then
      PS1=$PS1'\[\e]2;\w\a\]'
    fi
  fi

  if test "$_zepix_executing" != ""; then
    builtin printf "\e]133;D;%s\a" "$ret"
  fi

  builtin printf "\e]133;A\a"

  if [[ "$_zepix_last_reported_cwd" != "$PWD" ]]; then
    _zepix_last_reported_cwd="$PWD"
    local url_path
    url_path=$(__zepix_urlencode "$PWD")
    builtin printf "\e]7;file://%s%s\a" "${HOSTNAME:-localhost}" "$url_path"
  fi

  _zepix_executing=0
}

function __zepix_preexec() {
  builtin local cmd="$1"
  PS1="$_ZEPIX_SAVE_PS1"
  PS2="$_ZEPIX_SAVE_PS2"

  if [[ -n $cmd && "$ZEPIX_SHELL_FEATURES" == *"title"* ]]; then
    builtin printf "\e]2;%s\a" "${cmd//[[:cntrl:]]/}"
  fi

  builtin printf "\e]133;C;\a"
  _zepix_executing=1
}

# Use DEBUG trap for reliable preexec (avoids HISTCONTROL=ignorespace edge cases
# that break the history-based approach).
if ((BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4))); then
  __zepix_debug_trap() {
    if [[ -n "$__zepix_debug_active" ]]; then
      return
    fi
    case "$BASH_COMMAND" in
      __zepix_*) return ;;
    esac
    __zepix_debug_active=1
    __zepix_preexec "$BASH_COMMAND"
  }
  trap '__zepix_debug_trap' DEBUG

  __zepix_hook() {
    builtin local ret=$?
    __zepix_precmd "$ret"
    __zepix_debug_active=""
    return "$ret"
  }

  # shellcheck disable=SC2128,SC2178,SC2179
  if [[ -z "${PROMPT_COMMAND[*]}" ]]; then
    if ((BASH_VERSINFO[0] > 5 || (BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] >= 1))); then
      PROMPT_COMMAND=(__zepix_hook)
    else
      PROMPT_COMMAND="__zepix_hook"
    fi
  elif [[ $(builtin declare -p PROMPT_COMMAND 2>/dev/null) == "declare -a "* ]]; then
    _zepix_found=0
    for _zepix_cmd in "${PROMPT_COMMAND[@]}"; do
      if [[ "$_zepix_cmd" == "__zepix_hook" ]]; then
        _zepix_found=1
        builtin break
      fi
    done
    if ((_zepix_found == 0)); then
      PROMPT_COMMAND+=(__zepix_hook)
    fi
  else
    [[ "${PROMPT_COMMAND}" == *"__zepix_hook"* ]] || {
      [[ "${PROMPT_COMMAND}" =~ \;[[:space:]]*$ ]] || PROMPT_COMMAND+=";"
      PROMPT_COMMAND+=" __zepix_hook"
    }
  fi
else
  # Fallback for older Bash (e.g. macOS default /bin/bash 3.2): install a
  # lightweight PROMPT_COMMAND hook for OSC 7 (CWD) and OSC 133 A/D.
  __zepix_hook_legacy() {
    builtin local ret=$?
    __zepix_precmd "$ret"
    return "$ret"
  }
  if [[ "${PROMPT_COMMAND:-}" != *"__zepix_hook_legacy"* ]]; then
    if [[ -z "${PROMPT_COMMAND:-}" ]]; then
      PROMPT_COMMAND="__zepix_hook_legacy"
    else
      [[ "${PROMPT_COMMAND}" =~ \;[[:space:]]*$ ]] || PROMPT_COMMAND+=";"
      PROMPT_COMMAND+=" __zepix_hook_legacy"
    fi
  fi
fi
