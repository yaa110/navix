# Zepix Shell Integration for Zsh
# Enables OSC 7 (CWD), OSC 133 (Semantic Prompts), and SSH/Sudo wrappers.

_zepix_entrypoint() {
    builtin emulate -L zsh -o no_warn_create_global -o no_aliases

    [[ -o interactive ]]              || builtin return 0
    (( ! $+_zepix_state ))            || builtin return 0

    __zepix_urlencode() {
        builtin local string="$1" encoded="" i char c
        builtin local LC_ALL=C
        builtin local -i len=${#string}
        for ((i=0; i<len; i++)); do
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

    if ! { builtin autoload -- is-at-least 2>/dev/null && is-at-least 5.1; }; then
        builtin return 1
    fi

    builtin typeset -gi _zepix_state
    typeset -gi _zepix_fd
    {
        builtin zmodload zsh/system && (( $+builtins[sysopen] )) && {
            { [[ -w     $TTY ]] && builtin sysopen -o cloexec -wu _zepix_fd --     $TTY } ||
            { [[ -w /dev/tty ]] && builtin sysopen -o cloexec -wu _zepix_fd -- /dev/tty }
        }
    } 2>/dev/null || (( _zepix_fd = 1 ))

    builtin typeset -ag precmd_functions
    precmd_functions+=(_zepix_deferred_init)
}

_zepix_deferred_init() {
    builtin emulate -L zsh -o no_warn_create_global -o no_aliases

    _zepix_precmd() {
        builtin local -i cmd_status=$?
        builtin emulate -L zsh -o no_warn_create_global -o no_aliases

        if ! builtin zle; then
            if (( _zepix_state == 1 )); then
                builtin print -nu $_zepix_fd '\e]133;D;'$cmd_status'\a'
                (( _zepix_state = 2 ))
            elif (( _zepix_state == 2 )); then
                builtin print -nu $_zepix_fd '\e]133;D\a'
            fi
        fi

        builtin local mark1=$'%{\e]133;A;cl=line\a%}'
        if [[ -o prompt_percent ]]; then
            builtin typeset -g precmd_functions
            if [[ ${precmd_functions[-1]} == _zepix_precmd ]]; then
                builtin local ps1_changed=0
                if [[ -n ${_zepix_saved_ps1+x} ]]; then
                    if [[ $PS1 == $_zepix_marked_ps1 ]]; then
                        PS1=$_zepix_saved_ps1
                        PS2=$_zepix_saved_ps2
                    elif [[ $PS1 != $_zepix_saved_ps1 ]]; then
                        ps1_changed=1
                    fi
                fi

                _zepix_saved_ps1=$PS1
                _zepix_saved_ps2=$PS2

                builtin local mark2=$'%{\e]133;A;k=s\a%}'
                builtin local markB=$'%{\e]133;B\a%}'
                PS1=${mark1}${PS1}${markB}

                if (( ! ps1_changed )) && [[ $PS1 == *$'\n'* ]]; then
                    if [[ $PS1 == ${mark1}$'\n'* ]]; then
                        builtin local rest=${PS1#${mark1}$'\n'}
                        if [[ $rest == *$'\n'* ]]; then
                            PS1=${mark1}$'\n'${rest//$'\n'/$'\n'${mark2}}
                        fi
                    else
                        PS1=${PS1//$'\n'/$'\n'${mark2}}
                    fi
                fi

                PS2=${mark2}${PS2}${markB}
                _zepix_marked_ps1=$PS1
                (( _zepix_state = 2 ))
            else
                precmd_functions=(${precmd_functions:#_zepix_precmd} _zepix_precmd)
                if ! builtin zle; then
                    builtin print -rnu $_zepix_fd -- $mark1[3,-3]
                    (( _zepix_state = 2 ))
                fi
            fi
        elif ! builtin zle; then
            builtin print -rnu $_zepix_fd -- $mark1[3,-3]
            (( _zepix_state = 2 ))
        fi
    }

    _zepix_preexec() {
        builtin emulate -L zsh -o no_warn_create_global -o no_aliases

        if [[ -n ${_zepix_saved_ps1+x} && $PS1 == $_zepix_marked_ps1 ]]; then
            PS1=$_zepix_saved_ps1
            PS2=$_zepix_saved_ps2
        fi

        builtin print -nu $_zepix_fd '\e]133;C\a'
        (( _zepix_state = 1 ))
    }

    _zepix_report_pwd() { builtin print -nu $_zepix_fd '\e]7;file://'"$HOST"$(__zepix_urlencode "$PWD")'\a'; }
    chpwd_functions=(${chpwd_functions[@]} "_zepix_report_pwd")
    functions[_zepix_precmd]+="
        _zepix_report_pwd"
    _zepix_report_pwd

    if [[ "$ZEPIX_SHELL_FEATURES" == *"title"* ]]; then
      functions[_zepix_precmd]+="
          builtin print -rnu $_zepix_fd \$'\\e]2;'\"\${(%):-%(4~|…/%3~|%~)}\"\$'\\a'"
      functions[_zepix_preexec]+="
          builtin print -rnu $_zepix_fd \$'\\e]2;'\"\${1//[[:cntrl:]]}\"\$'\\a'"
    fi

    if [[ "$ZEPIX_SHELL_FEATURES" == *"cursor"* ]]; then
      _zepix_zle_line_init _zepix_zle_line_finish _zepix_zle_keymap_select() {
        builtin local steady=0
        [[ "$ZEPIX_SHELL_FEATURES" == *"cursor:steady"* ]] && steady=1
        case ${KEYMAP-} in
            vicmd|visual) builtin print -nu "$_zepix_fd" "\e[$(( 1 + steady )) q" ;;
            *)            builtin print -nu "$_zepix_fd" "\e[$(( 5 + steady )) q" ;;
        esac
      }
      functions[_zepix_preexec]+="
          builtin print -rnu $_zepix_fd \$'\\e[0 q'"
    fi

    (( $+functions[_zepix_zle_line_init] )) || _zepix_zle_line_init() { builtin true; }
    functions[_zepix_zle_line_init]="
        if [[ \$PS1 != *$'%{\\e]133;A'* ]]; then
            builtin print -nu \$_zepix_fd '\\e]133;P;k=i\\a\\e]133;B\\a'
        fi
    "${functions[_zepix_zle_line_init]}

    if [[ "$ZEPIX_SHELL_FEATURES" == *"path"* ]] && [[ -n "$ZEPIX_BIN_DIR" ]]; then
      if [[ ":$PATH:" != *":$ZEPIX_BIN_DIR:"* ]]; then
        builtin export PATH="$PATH:$ZEPIX_BIN_DIR"
      fi
    fi

    if [[ "$ZEPIX_SHELL_FEATURES" == *"sudo"* ]] && [[ -n "$TERMINFO" ]]; then
      function sudo() {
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
          builtin command sudo "$@";
        else
          builtin command sudo --preserve-env=TERMINFO "$@";
        fi
      }
    fi

    if [[ "$ZEPIX_SHELL_FEATURES" == *ssh-* ]]; then
      function ssh() {
        emulate -L zsh
        setopt local_options no_glob_subst

        local ssh_term ssh_opts
        ssh_term="xterm-256color"
        ssh_opts=()

        if [[ "$ZEPIX_SHELL_FEATURES" == *ssh-env* ]]; then
          ssh_opts+=(-o "SetEnv COLORTERM=truecolor")
          ssh_opts+=(-o "SendEnv TERM_PROGRAM TERM_PROGRAM_VERSION")
        fi

        TERM="$ssh_term" command ssh "${ssh_opts[@]}" "$@"
      }
    fi

    builtin autoload -Uz add-zle-hook-widget 2>/dev/null
    if (( $+functions[add-zle-hook-widget] )); then
        builtin local hook func
        for hook in line-init line-finish keymap-select; do
            func=_zepix_zle_${hook/-/_}
            (( $+functions[$func] )) || builtin continue
            add-zle-hook-widget $hook $func
        done
    fi

    if (( $+functions[_zepix_preexec] )); then
        builtin typeset -ag preexec_functions
        preexec_functions+=(_zepix_preexec)
    fi

    builtin typeset -ag precmd_functions
    if (( $+functions[_zepix_precmd] )); then
        precmd_functions=(${precmd_functions:#_zepix_deferred_init} _zepix_precmd)
        _zepix_precmd
    else
        precmd_functions=(${precmd_functions:#_zepix_deferred_init})
    fi

    builtin unfunction _zepix_deferred_init
}

_zepix_entrypoint
