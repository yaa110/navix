# shellcheck shell=sh
# Navix Shell Integration for POSIX sh (ash, dash, etc.)
# POSIX shells lack precmd hooks, so we hook standard directory changing commands.

if [ -z "$__NAVIX_INTEGRATION_LOADED" ]; then
    __NAVIX_INTEGRATION_LOADED=1

    case "$NAVIX_SHELL_FEATURES" in
        *path*)
            if [ -n "$NAVIX_BIN_DIR" ]; then
                case ":$PATH:" in
                    *":$NAVIX_BIN_DIR:"*) ;;
                    *) export PATH="$PATH:$NAVIX_BIN_DIR" ;;
                esac
            fi
            ;;
    esac

    _navix_hostname=$(hostname 2>/dev/null || echo "localhost")

    _navix_urlencode() (
        LC_ALL=C
        _navix_ue_in="$1"
        _navix_ue_out=""
        _navix_ue_i=0
        _navix_ue_len=$(printf '%s' "$_navix_ue_in" | wc -c)
        while [ "$_navix_ue_i" -lt "$_navix_ue_len" ]; do
            _navix_ue_j=$((_navix_ue_i + 1))
            _navix_ue_char=$(printf '%s' "$_navix_ue_in" | cut -c$_navix_ue_j)
            case "$_navix_ue_char" in
                [a-zA-Z0-9._~/-])
                    _navix_ue_out="${_navix_ue_out}${_navix_ue_char}"
                    ;;
                *)
                    _navix_ue_c=$(printf '%d' "'$_navix_ue_char")
                    _navix_ue_out="${_navix_ue_out}$(printf '%%%02X' "$_navix_ue_c")"
                    ;;
            esac
            _navix_ue_i=$((_navix_ue_i + 1))
        done
        printf '%s' "$_navix_ue_out"
    )

    __navix_osc7() {
        _navix_url_path=$(_navix_urlencode "$PWD")
        printf '\033]7;file://%s%s\007' "$_navix_hostname" "$_navix_url_path"

        case "$NAVIX_SHELL_FEATURES" in
            *title*) printf '\033]2;%s\007' "$PWD" ;;
        esac
    }

    cd() {
        command cd "$@" && __navix_osc7
    }

    # shellcheck disable=SC3044
    pushd() {
        command pushd "$@" && __navix_osc7
    }

    # shellcheck disable=SC3044
    popd() {
        command popd "$@" && __navix_osc7
    }

  __navix_osc7
fi
