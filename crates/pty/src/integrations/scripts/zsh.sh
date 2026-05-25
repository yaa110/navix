# Navix Shell Integration for Zsh
# Enables OSC 7 (CWD), OSC 133 (Semantic Prompts), and SSH/Sudo wrappers.

_navix_entrypoint() {
    builtin emulate -L zsh -o no_warn_create_global -o no_aliases

    [[ -o interactive ]]              || builtin return 0
    (( ! $+_navix_state ))            || builtin return 0

    __navix_urlencode() {
        builtin local string="$1" encoded="" i char c
        builtin local -i len=${#string}
        for ((i=0; i<len; i++)); do
            char="${string:$i:1}"
            case "$char" in
                [a-zA-Z0-9-_.~])
                    encoded+="$char"
                    ;;
                *)
                    c=$((#char))
                    encoded+="%$([##16]c)"
                    ;;
            esac
        done
        builtin printf '%s' "$encoded"
    }

    if ! { builtin autoload -- is-at-least 2>/dev/null && is-at-least 5.1; }; then
        builtin return 1
    fi

    builtin typeset -gi _navix_state
    typeset -gi _navix_fd
    {
        builtin zmodload zsh/system && (( $+builtins[sysopen] )) && {
            { [[ -w     $TTY ]] && builtin sysopen -o cloexec -wu _navix_fd --     $TTY } ||
            { [[ -w /dev/tty ]] && builtin sysopen -o cloexec -wu _navix_fd -- /dev/tty }
        }
    } 2>/dev/null || (( _navix_fd = 1 ))

    builtin typeset -ag precmd_functions
    precmd_functions+=(_navix_deferred_init)
}

_navix_deferred_init() {
    builtin emulate -L zsh -o no_warn_create_global -o no_aliases

    _navix_precmd() {
        builtin local -i cmd_status=$?
        builtin emulate -L zsh -o no_warn_create_global -o no_aliases

        if ! builtin zle; then
            if (( _navix_state == 1 )); then
                builtin print -nu $_navix_fd '\e]133;D;'$cmd_status'\a'
                (( _navix_state = 2 ))
            elif (( _navix_state == 2 )); then
                builtin print -nu $_navix_fd '\e]133;D\a'
            fi
        fi

        builtin local mark1=$'%{\e]133;A;cl=line\a%}'
        if [[ -o prompt_percent ]]; then
            builtin typeset -g precmd_functions
            if [[ ${precmd_functions[-1]} == _navix_precmd ]]; then
                builtin local ps1_changed=0
                if [[ -n ${_navix_saved_ps1+x} ]]; then
                    if [[ $PS1 == $_navix_marked_ps1 ]]; then
                        PS1=$_navix_saved_ps1
                        PS2=$_navix_saved_ps2
                    elif [[ $PS1 != $_navix_saved_ps1 ]]; then
                        ps1_changed=1
                    fi
                fi

                _navix_saved_ps1=$PS1
                _navix_saved_ps2=$PS2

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
                _navix_marked_ps1=$PS1
                (( _navix_state = 2 ))
            else
                precmd_functions=(${precmd_functions:#_navix_precmd} _navix_precmd)
                if ! builtin zle; then
                    builtin print -rnu $_navix_fd -- $mark1[3,-3]
                    (( _navix_state = 2 ))
                fi
            fi
        elif ! builtin zle; then
            builtin print -rnu $_navix_fd -- $mark1[3,-3]
            (( _navix_state = 2 ))
        fi
    }

    _navix_preexec() {
        builtin emulate -L zsh -o no_warn_create_global -o no_aliases

        if [[ -n ${_navix_saved_ps1+x} && $PS1 == $_navix_marked_ps1 ]]; then
            PS1=$_navix_saved_ps1
            PS2=$_navix_saved_ps2
        fi

        builtin print -nu $_navix_fd '\e]133;C\a'
        (( _navix_state = 1 ))
    }

    _navix_report_pwd() { builtin print -nu $_navix_fd '\e]7;file://'"$HOST"$(__navix_urlencode "$PWD")'\a'; }
    chpwd_functions=(${chpwd_functions[@]} "_navix_report_pwd")
    functions[_navix_precmd]+="
        _navix_report_pwd"
    _navix_report_pwd

    if [[ "$NAVIX_SHELL_FEATURES" == *"title"* ]]; then
      functions[_navix_precmd]+="
          builtin print -rnu $_navix_fd \$'\\e]2;'\"\${(%):-%(4~|…/%3~|%~)}\"\$'\\a'"
      functions[_navix_preexec]+="
          builtin print -rnu $_navix_fd \$'\\e]2;'\"\${1//[[:cntrl:]]}\"\$'\\a'"
    fi

    if [[ "$NAVIX_SHELL_FEATURES" == *"cursor"* ]]; then
      _navix_zle_line_init _navix_zle_line_finish _navix_zle_keymap_select() {
        builtin local steady=0
        [[ "$NAVIX_SHELL_FEATURES" == *"cursor:steady"* ]] && steady=1
        case ${KEYMAP-} in
            vicmd|visual) builtin print -nu "$_navix_fd" "\e[$(( 1 + steady )) q" ;;
            *)            builtin print -nu "$_navix_fd" "\e[$(( 5 + steady )) q" ;;
        esac
      }
      functions[_navix_preexec]+="
          builtin print -rnu $_navix_fd \$'\\e[0 q'"
    fi

    (( $+functions[_navix_zle_line_init] )) || _navix_zle_line_init() { builtin true; }
    functions[_navix_zle_line_init]="
        if [[ \$PS1 != *$'%{\\e]133;A'* ]]; then
            builtin print -nu \$_navix_fd '\\e]133;P;k=i\\a\\e]133;B\\a'
        fi
    "${functions[_navix_zle_line_init]}

    if [[ "$NAVIX_SHELL_FEATURES" == *"path"* ]] && [[ -n "$NAVIX_BIN_DIR" ]]; then
      if [[ ":$PATH:" != *":$NAVIX_BIN_DIR:"* ]]; then
        builtin export PATH="$PATH:$NAVIX_BIN_DIR"
      fi
    fi

    if [[ "$NAVIX_SHELL_FEATURES" == *"sudo"* ]] && [[ -n "$TERMINFO" ]]; then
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

    if [[ "$NAVIX_SHELL_FEATURES" == *ssh-* ]]; then
      function ssh() {
        emulate -L zsh
        setopt local_options no_glob_subst

        local ssh_term ssh_opts
        ssh_term="xterm-256color"
        ssh_opts=()

        if [[ "$NAVIX_SHELL_FEATURES" == *ssh-env* ]]; then
          ssh_opts+=(-o "SetEnv COLORTERM=truecolor")
          ssh_opts+=(-o "SendEnv TERM_PROGRAM TERM_PROGRAM_VERSION")
        fi

        TERM="$ssh_term" command ssh "${ssh_opts[@]}" "$@"
      }
    fi

    builtin local hook func widget orig_widget flag
    for hook in line-init line-finish keymap-select; do
        func=_navix_zle_${hook/-/_}
        (( $+functions[$func] )) || builtin continue
        widget=zle-$hook
        if [[ $widgets[$widget] == user:azhw:* &&
              $+functions[add-zle-hook-widget] -eq 1 ]]; then
            add-zle-hook-widget $hook $func
        else
            if (( $+widgets[$widget] )); then
                orig_widget=._navix_orig_$widget
                builtin zle -A $widget $orig_widget
                if [[ $widgets[$widget] == user:* ]]; then
                    flag=
                else
                    flag=w
                fi
                functions[$func]+="
                    builtin zle $orig_widget -N$flag -- \"\$@\""
            fi
            builtin zle -N $widget $func
        fi
    done

    if (( $+functions[_navix_preexec] )); then
        builtin typeset -ag preexec_functions
        preexec_functions+=(_navix_preexec)
    fi

    builtin typeset -ag precmd_functions
    if (( $+functions[_navix_precmd] )); then
        precmd_functions=(${precmd_functions:#_navix_deferred_init} _navix_precmd)
        _navix_precmd
    else
        precmd_functions=(${precmd_functions:#_navix_deferred_init})
    fi

    builtin unfunction _navix_deferred_init
}

_navix_entrypoint
