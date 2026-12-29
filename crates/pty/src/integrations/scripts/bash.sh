# shellcheck shell=bash
# Navix Shell Integration for Bash
# Enables OSC 7 (CWD), OSC 133 (Semantic Prompts), and SSH/Sudo wrappers.

if [[ "$-" != *i* ]]; then builtin return; fi

if [[ "$NAVIX_SHELL_FEATURES" == *"path"* && -n "$NAVIX_BIN_DIR" ]]; then
  if [[ ":$PATH:" != *":$NAVIX_BIN_DIR:"* ]]; then
    export PATH="$PATH:$NAVIX_BIN_DIR"
  fi
fi

if [[ "$NAVIX_SHELL_FEATURES" == *"sudo"* && -n "$TERMINFO" ]]; then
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

if [[ "$NAVIX_SHELL_FEATURES" == *ssh-* ]]; then
  function ssh() {
    builtin local ssh_term ssh_opts
    ssh_term="xterm-256color"
    ssh_opts=()

    if [[ "$NAVIX_SHELL_FEATURES" == *ssh-env* ]]; then
      ssh_opts+=(-o "SetEnv COLORTERM=truecolor")
      ssh_opts+=(-o "SendEnv TERM_PROGRAM TERM_PROGRAM_VERSION")
    fi

    TERM="$ssh_term" builtin command ssh "${ssh_opts[@]}" "$@"
  }
fi

_navix_executing=""
_navix_ready=0
_navix_last_reported_cwd=""

function __navix_urlencode() {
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

function __navix_precmd() {
  local ret="${1:-$?}"
  if test "$_navix_executing" != "0"; then
    _NAVIX_SAVE_PS1="$PS1"
    _NAVIX_SAVE_PS2="$PS2"

    PS1='\[\e]133;P;k=i\a\]'$PS1'\[\e]133;B\a\]'
    PS2='\[\e]133;P;k=s\a\]'$PS2'\[\e]133;B\a\]'

    if [[ "$PS1" == *"\n"* ]]; then
      PS1="${PS1//\\n/\\n\\[\\e]133;P;k=s\\a\\]}"
    fi

    if [[ "$NAVIX_SHELL_FEATURES" == *"cursor"* ]]; then
      builtin local cursor=5
      [[ "$NAVIX_SHELL_FEATURES" == *"cursor:steady"* ]] && cursor=6

      [[ "$PS1" != *"\[\e[${cursor} q\]"* ]] && PS1=$PS1"\[\e[${cursor} q\]"
      [[ "$PS0" != *$'\e[0 q'* ]] && PS0=$PS0$'\e[0 q'
    fi

    if [[ "$NAVIX_SHELL_FEATURES" == *"title"* ]]; then
      PS1=$PS1'\[\e]2;\w\a\]'
    fi
  fi

  if test "$_navix_executing" != ""; then
    builtin printf "\e]133;D;%s\a" "$ret"
  fi

  builtin printf "\e]133;A\a"

  if [[ "$_navix_last_reported_cwd" != "$PWD" ]]; then
    _navix_last_reported_cwd="$PWD"
    local url_path
    url_path=$(__navix_urlencode "$PWD")
    builtin printf "\e]7;file://%s%s\a" "${HOSTNAME:-localhost}" "$url_path"
  fi

  _navix_executing=0
}

function __navix_preexec() {
  builtin local cmd="$1"
  PS1="$_NAVIX_SAVE_PS1"
  PS2="$_NAVIX_SAVE_PS2"

  if [[ -n $cmd && "$NAVIX_SHELL_FEATURES" == *"title"* ]]; then
    builtin printf "\e]2;%s\a" "${cmd//[[:cntrl:]]/}"
  fi

  builtin printf "\e]133;C;\a"
  _navix_executing=1
}

# Use DEBUG trap for reliable preexec (avoids HISTCONTROL=ignorespace edge cases
# that break the history-based approach).
if ((BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4))); then
  __navix_debug_trap() {
    if [[ "${_navix_ready:-0}" != "1" || -n "$__navix_debug_active" ]]; then
      return
    fi
    # PROMPT_COMMAND hooks (including systemd's OSC 3008 hook) must not be
    # mistaken for user commands; doing so clears PS1 before the prompt renders.
    if [[ -n "${PROMPT_COMMAND+x}" ]]; then
      local _navix_is_prompt=0
      if [[ "$(builtin declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a "* ]]; then
        local _navix_pc
        for _navix_pc in "${PROMPT_COMMAND[@]}"; do
          if [[ "$BASH_COMMAND" == "$_navix_pc" ]]; then
            _navix_is_prompt=1
            builtin break
          fi
        done
      else
        local _navix_rest="$PROMPT_COMMAND" _navix_cmd
        while [[ -n "$_navix_rest" ]]; do
          if [[ "$_navix_rest" == *";"* ]]; then
            _navix_cmd="${_navix_rest%%;*}"
            _navix_rest="${_navix_rest#*;}"
          else
            _navix_cmd="$_navix_rest"
            _navix_rest=""
          fi
          _navix_cmd="${_navix_cmd#"${_navix_cmd%%[![:space:]]*}"}"
          _navix_cmd="${_navix_cmd%"${_navix_cmd##*[![:space:]]}"}"
          if [[ "$BASH_COMMAND" == "$_navix_cmd" ]]; then
            _navix_is_prompt=1
            builtin break
          fi
        done
      fi
      ((_navix_is_prompt)) && return
    fi
    case "$BASH_COMMAND" in
      __navix_*) return ;;
    esac
    __navix_debug_active=1
    __navix_preexec "$BASH_COMMAND"
  }
  trap '__navix_debug_trap' DEBUG

  __navix_hook() {
    builtin local ret=$?
    __navix_precmd "$ret"
    __navix_debug_active=""
    return "$ret"
  }

  # shellcheck disable=SC2128,SC2178,SC2179
  if [[ -z "${PROMPT_COMMAND[*]}" ]]; then
    if ((BASH_VERSINFO[0] > 5 || (BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] >= 1))); then
      PROMPT_COMMAND=(__navix_hook)
    else
      PROMPT_COMMAND="__navix_hook"
    fi
  elif [[ $(builtin declare -p PROMPT_COMMAND 2>/dev/null) == "declare -a "* ]]; then
    _navix_found=0
    for _navix_cmd in "${PROMPT_COMMAND[@]}"; do
      if [[ "$_navix_cmd" == "__navix_hook" ]]; then
        _navix_found=1
        builtin break
      fi
    done
    if ((_navix_found == 0)); then
      PROMPT_COMMAND+=(__navix_hook)
    fi
  else
    [[ "${PROMPT_COMMAND}" == *"__navix_hook"* ]] || {
      [[ "${PROMPT_COMMAND}" =~ \;[[:space:]]*$ ]] || PROMPT_COMMAND+=";"
      PROMPT_COMMAND+=" __navix_hook"
    }
  fi
else
  # Fallback for older Bash (e.g. macOS default /bin/bash 3.2): install a
  # lightweight PROMPT_COMMAND hook for OSC 7 (CWD) and OSC 133 A/D.
  __navix_hook_legacy() {
    builtin local ret=$?
    __navix_precmd "$ret"
    return "$ret"
  }
  if [[ "${PROMPT_COMMAND:-}" != *"__navix_hook_legacy"* ]]; then
    if [[ -z "${PROMPT_COMMAND:-}" ]]; then
      PROMPT_COMMAND="__navix_hook_legacy"
    else
      [[ "${PROMPT_COMMAND}" =~ \;[[:space:]]*$ ]] || PROMPT_COMMAND+=";"
      PROMPT_COMMAND+=" __navix_hook_legacy"
    fi
  fi
fi
_navix_ready=1
