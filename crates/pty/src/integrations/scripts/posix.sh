# shellcheck shell=sh
# Zepix Shell Integration for POSIX sh (ash, dash, etc.)
# POSIX shells lack precmd hooks, so we hook standard directory changing commands.

if [ -z "$__ZEPIX_INTEGRATION_LOADED" ]; then
    __ZEPIX_INTEGRATION_LOADED=1

    case "$ZEPIX_SHELL_FEATURES" in
        *path*)
            if [ -n "$ZEPIX_BIN_DIR" ]; then
                case ":$PATH:" in
                    *":$ZEPIX_BIN_DIR:"*) ;;
                    *) export PATH="$PATH:$ZEPIX_BIN_DIR" ;;
                esac
            fi
            ;;
    esac

    _zepix_hostname=$(hostname 2>/dev/null || echo "localhost")

    _zepix_urlencode() (
        LC_ALL=C
        _zepix_ue_in="$1"
        _zepix_ue_out=""
        _zepix_ue_i=0
        _zepix_ue_len=$(printf '%s' "$_zepix_ue_in" | wc -c)
        while [ "$_zepix_ue_i" -lt "$_zepix_ue_len" ]; do
            _zepix_ue_j=$((_zepix_ue_i + 1))
            _zepix_ue_char=$(printf '%s' "$_zepix_ue_in" | cut -c$_zepix_ue_j)
            case "$_zepix_ue_char" in
                [a-zA-Z0-9._~/-])
                    _zepix_ue_out="${_zepix_ue_out}${_zepix_ue_char}"
                    ;;
                *)
                    _zepix_ue_c=$(printf '%d' "'$_zepix_ue_char")
                    _zepix_ue_out="${_zepix_ue_out}$(printf '%%%02X' "$_zepix_ue_c")"
                    ;;
            esac
            _zepix_ue_i=$((_zepix_ue_i + 1))
        done
        printf '%s' "$_zepix_ue_out"
    )

    __zepix_osc7() {
        _zepix_url_path=$(_zepix_urlencode "$PWD")
        printf '\033]7;file://%s%s\007' "$_zepix_hostname" "$_zepix_url_path"

        case "$ZEPIX_SHELL_FEATURES" in
            *title*) printf '\033]2;%s\007' "$PWD" ;;
        esac
    }

    cd() {
        command cd "$@" && __zepix_osc7
    }

    # shellcheck disable=SC3044
    pushd() {
        command pushd "$@" && __zepix_osc7
    }

    # shellcheck disable=SC3044
    popd() {
        command popd "$@" && __zepix_osc7
    }

  __zepix_osc7
fi
