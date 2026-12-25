#!/usr/bin/env nu

# Navix Shell Integration for Nushell
# Enables OSC 7 (CWD), OSC 133 (Semantic Prompts), and SSH/Sudo wrappers.
# All terminal escapes go to stderr (-e) so they never get captured
# if the user redirects stdout.

def __navix_urlencode [string: string]: nothing -> string {
    $string
    | split chars
    | each { |c|
        if ($c =~ '^[a-zA-Z0-9._~/-]$') {
            $c
        } else {
            $c
            | encode utf-8
            | encode hex
            | split chars
            | chunks 2
            | each { |pair| $"%($pair | str join | str upcase)" }
            | str join
        }
    }
    | str join
}

def __navix_osc7 [] {
    let esc = (char esc)
    let bel = (char bel)
    let host = (try { ^hostname | str trim } catch { "localhost" })
    let url_path = (__navix_urlencode $env.PWD)
    mut out = $"($esc)]7;file://($host)($url_path)($bel)"

    if ($env.NAVIX_SHELL_FEATURES? | default "" | str contains "title") {
        $out = $"($out)($esc)]2;($env.PWD)($bel)"
    }
    $out
}

def __navix_cmd_start [] {
    $"(char esc)]133;C(char bel)"
}

def __navix_cmd_end [exit_code: int] {
    $"(char esc)]133;D;($exit_code)(char bel)"
}

def __navix_prompt_start [] {
    $"(char esc)]133;A(char bel)"
}

def __navix_preexec [] {
    __navix_cmd_start | print -n -e
}

def __navix_prompt [] {
    __navix_cmd_end ($env.LAST_EXIT_CODE? | default 0) | print -n -e
    __navix_prompt_start | print -n -e
    __navix_osc7 | print -n -e
}

if ($env.NAVIX_NU_XDG_DIR? | is-not-empty) {
    let xdg_dir = $env.NAVIX_NU_XDG_DIR
    if ($env.XDG_DATA_DIRS? | is-not-empty) {
        let cleaned = ($env.XDG_DATA_DIRS | split row ":" | where { |d| $d != $xdg_dir })
        if ($cleaned | is-not-empty) {
            $env.XDG_DATA_DIRS = ($cleaned | str join ":")
        } else {
            hide-env XDG_DATA_DIRS
        }
    }
    hide-env NAVIX_NU_XDG_DIR
}

if ($env.NAVIX_INTEGRATION_LOADED? | default false) == false {
    $env.NAVIX_INTEGRATION_LOADED = true

    if ($env.NAVIX_SHELL_FEATURES? | default "" | str contains "path") {
        let bin_dir = ($env.NAVIX_BIN_DIR? | default "")
        if ($bin_dir | is-not-empty) and ($bin_dir not-in $env.PATH) {
            $env.PATH = ($env.PATH | append $bin_dir)
        }
    }

    $env.config.hooks.pre_execution = (
        $env.config.hooks.pre_execution? | default [] | append { || __navix_preexec }
    )

    $env.config.hooks.pre_prompt = (
        $env.config.hooks.pre_prompt? | default [] | append { || __navix_prompt }
    )

    __navix_osc7 | print -n -e
}
