#!/usr/bin/env nu

# Navix Shell Integration for Nushell
# Enables OSC 7 (CWD), OSC 133 (Semantic Prompts), and SSH/Sudo wrappers.
# All terminal escapes go to stderr (-e) so they never get captured
# if the user redirects stdout.

def __navix_urlencode [string: string] -> string {
    $string
    | split chars
    | each { |c|
        if ($c =~ '^[a-zA-Z0-9-_.~]$') {
            $c
        } else {
            let char_code = ($c | into binary | first)
            $"%(($char_code | into int | math to-base 16 | str upcase))"
        }
    }
    | str join
}

def __navix_osc7 [] {
    let hostname = (hostname | default "localhost")
    let url_path = ($env.PWD | __navix_urlencode)
    $"\033]7;file://($hostname)($url_path)\007"

    if ($env.NAVIX_SHELL_FEATURES? | default "" | str contains "title") {
        $"\033]2;($env.PWD)\007"
    }
}

def __navix_cmd_start [] {
    "\033]133;C\a"
}

def __navix_cmd_end [exit_code: int] {
    $"\033]133;D;($exit_code)\a"
}

def __navix_prompt_start [] {
    "\033]133;A\a"
}

def __navix_preexec [] {
    __navix_cmd_start | print -n -e
}

def __navix_prompt [] {
    $env.LAST_EXIT_CODE? | default 0 | __navix_cmd_end | print -n -e
    __navix_prompt_start | print -n -e
    __navix_osc7 | print -n -e
}

if ($env.NAVIX_INTEGRATION_LOADED? | default false) == false {
    $env.NAVIX_INTEGRATION_LOADED = true

    if ($env.NAVIX_SHELL_FEATURES? | default "" | str contains "path") {
        if ($env.NAVIX_BIN_DIR? | default null | $in $nothing) == null {
            if ($env.NAVIX_BIN_DIR | $in $env.PATH) == false {
                $env.PATH = ($env.PATH | append $env.NAVIX_BIN_DIR)
            }
        }
    }

    hook pre_exec { |before, after|
        __navix_preexec
    }

    hook pre_prompt { ||
        __navix_prompt
    }

    if ($env.NAVIX_SHELL_FEATURES? | default "" | str contains "ssh") {
        def __navix_ssh [...rest] {
            let ssh_term = "xterm-256color"
            let ssh_opts = []

            if ($env.NAVIX_SHELL_FEATURES? | default "" | str contains "ssh-env") {
                $ssh_opts = [
                    -o "SetEnv COLORTERM=truecolor"
                    -o "SendEnv TERM_PROGRAM TERM_PROGRAM_VERSION"
                ]
            }

            with-env [TERM: $ssh_term] {
                ^ssh ...$ssh_opts ...$rest
            }
        }
    }

    if ($env.NAVIX_SHELL_FEATURES? | default "" | str contains "sudo") {
        if ($env.TERMINFO? | default null | $in $nothing) != null {
            def __navix_sudo [...rest] {
                let has_sudoedit = ($rest | any {|arg|
                    $arg == "-e" or $arg == "--edit"
                })

                if $has_sudoedit {
                    ^sudo ...$rest
                } else {
                    ^sudo --preserve-env=TERMINFO ...$rest
                }
            }
        }
    }

    __navix_osc7 | print -n -e
}
