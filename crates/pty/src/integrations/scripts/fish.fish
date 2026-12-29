# Navix Shell Integration for Fish
# Enables OSC 7 (CWD), OSC 133 (Semantic Prompts), and SSH/Sudo wrappers.

# Remove our temporary XDG_DATA_DIRS entry immediately so child processes
# inherit a clean environment (matching Ghostty's Fish integration).
if set -q NAVIX_FISH_XDG_DIR
    if set -q XDG_DATA_DIRS
        set -l cleaned
        for dir in (string split ':' -- "$XDG_DATA_DIRS")
            if test "$dir" != "$NAVIX_FISH_XDG_DIR"
                set -a cleaned "$dir"
            end
        end
        if test (count $cleaned) -gt 0
            set -gx XDG_DATA_DIRS (string join ':' -- $cleaned)
        else
            set -e XDG_DATA_DIRS
        end
    end
    set -e NAVIX_FISH_XDG_DIR
end

status --is-interactive || return

# Navix reflows wrapped lines natively on resize (like VTE, WezTerm, Alacritty).
# Disable Fish's SIGWINCH `commandline -f repaint` by default so Fish does not
# race against Navix's reflow and duplicate prompt lines when shrinking panes.
# Set before `__fish_config_interactive` runs; users may still override in config.fish.
if not set -q fish_handle_reflow
    set -g fish_handle_reflow 0
end

function __navix_setup --on-event fish_prompt
    functions -e __navix_setup

    set -l features (string split , $NAVIX_SHELL_FEATURES)

    # Match OSC 133 redraw semantics to `$fish_handle_reflow`:
    # - 0 (default): Navix reflows the prompt; Fish does not repaint on SIGWINCH.
    # - 1 (user override): Fish repaints on SIGWINCH, so ask Navix to preserve
    #   the prompt's physical row count (redraw=1) so CUU+ED0 lands cleanly.
    if test "$fish_handle_reflow" = "1" 2>/dev/null
        set -g __navix_prompt_start_mark "\e]133;A\a"
    else
        set -g __navix_prompt_start_mark "\e]133;A;redraw=0\a"
    end

    function __navix_urlencode
        set -l input $argv[1]
        # Prefer Fish's built-in URL escaper (UTF-8 safe, zero subshell loop),
        # preserving '/' path separators.
        if string escape --style=url -- / >/dev/null 2>&1
            string replace -a '%2F' '/' -- (string escape --style=url -- "$input")
            return
        end
        set -l output ""
        set -l i 1
        set -l len (string length -- "$input")

        while test $i -le $len
            set -l char (string sub -s $i -l 1 -- "$input")
            if string match -qr '^[a-zA-Z0-9._~/-]$' -- "$char"
                set -a output "$char"
            else
                set -l c (printf '%d' "'$char")
                set -a output "%" (printf '%02X' $c)
            end
            set i (math $i + 1)
        end
        string join '' -- $output
    end

    if contains path $features; and test -n "$NAVIX_BIN_DIR"
        fish_add_path --global --path --append "$NAVIX_BIN_DIR"
    end

    if string match -q 'cursor*' -- $features
        set -l cursor 5
        contains cursor:steady $features && set cursor 6

        function __navix_set_cursor_beam --on-event fish_prompt -V cursor
            if not functions -q fish_vi_cursor_handle
                echo -en "\e[$cursor q"
            end
        end
        function __navix_reset_cursor --on-event fish_preexec
            if not functions -q fish_vi_cursor_handle
                echo -en "\e[0 q"
            end
        end
    end

    if contains title $features
        function __navix_set_title_prompt --on-event fish_prompt
            printf '\e]2;%s\a' (string replace -ra '[[:cntrl:]]' '' -- (prompt_pwd))
        end
        function __navix_set_title_preexec --on-event fish_preexec
            printf '\e]2;%s\a' (string replace -ra '[[:cntrl:]]' '' -- $argv[1])
        end
    end

    if contains sudo $features; and test -n "$TERMINFO"; and command -sq sudo; and not functions -q sudo
        function sudo
            set --function sudo_has_sudoedit_flags no
            for arg in $argv
                if string match -q -- -e "$arg"; or string match -q -- --edit "$arg"
                    set --function sudo_has_sudoedit_flags yes
                    break
                end
                if not string match -r -q -- "^-" "$arg"; and not string match -r -q -- "=" "$arg"
                    break
                end
            end
            if test "$sudo_has_sudoedit_flags" = yes
                command sudo $argv
            else
                command sudo --preserve-env=TERMINFO $argv
            end
        end
    end

    if contains ssh-env $features
        function ssh --wraps=ssh
            set -l ssh_term xterm-256color
            set -l ssh_opts
            
            set -a ssh_opts -o "SetEnv COLORTERM=truecolor"
            set -a ssh_opts -o "SendEnv TERM_PROGRAM TERM_PROGRAM_VERSION"

            TERM="$ssh_term" command ssh $ssh_opts $argv
        end
    end

    function __navix_mark_prompt_start --on-event fish_prompt --on-event fish_posterror
        if test "$__navix_prompt_state" = pre-exec
            echo -en "\e]133;D\a"
        end
        set --global __navix_prompt_state prompt-start
        echo -en $__navix_prompt_start_mark
    end

    function __navix_mark_output_start --on-event fish_preexec
        set --global __navix_prompt_state pre-exec
        echo -en "\e]133;C\a"
    end

    function __navix_mark_output_end --on-event fish_postexec
        set --global __navix_prompt_state post-exec
        echo -en "\e]133;D;$status\a"
    end

    function __navix_update_cwd_osc --on-variable PWD
        if status --is-command-substitution || set -q INSIDE_EMACS
            return
        end
        set -l host $hostname
        test -z "$host" && set host localhost
        printf \e\]7\;file://%s%s\a $host (__navix_urlencode "$PWD")
    end

    if string match -q 'cursor*' -- $features
        __navix_set_cursor_beam
    end
    __navix_mark_prompt_start
    __navix_update_cwd_osc
end
