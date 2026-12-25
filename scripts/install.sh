#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
OS="$(uname -s)"

pick_macos_bin_dir() {
  if [ -n "${BIN_DIR:-}" ]; then
    echo "${BIN_DIR}"
  elif [ -d "/opt/homebrew/bin" ] && [ -w "/opt/homebrew/bin" ]; then
    echo "/opt/homebrew/bin"
  elif [ -d "/usr/local/bin" ] && [ -w "/usr/local/bin" ]; then
    echo "/usr/local/bin"
  else
    echo "${HOME}/.local/bin"
  fi
}

install_macos() {
  local app_dir="${APP_DIR:-/Applications}"
  local app_bundle="${app_dir}/Navix.app"
  local bin_dir
  bin_dir="$(pick_macos_bin_dir)"

  STAGE_DIR="$(mktemp -d)"
  trap 'rm -rf "${STAGE_DIR:-}"' EXIT

  echo "Building Navix.app..."
  bash "${SCRIPT_DIR}/build-macos-app.sh" "${ROOT_DIR}" "${STAGE_DIR}/Navix.app"

  echo "Installing to ${app_bundle}..."
  mkdir -p "${app_dir}"
  rm -rf "${app_bundle}"
  mv "${STAGE_DIR}/Navix.app" "${app_bundle}"

  mkdir -p "${bin_dir}"
  ln -sf "${app_bundle}/Contents/MacOS/navix" "${bin_dir}/navix"

  echo "Installed:"
  echo "  App: ${app_bundle}"
  echo "  CLI: ${bin_dir}/navix"
  if ! command -v navix >/dev/null 2>&1 || [ "$(command -v navix)" != "${bin_dir}/navix" ]; then
    echo "Note: ensure '${bin_dir}' is ahead of other navix installs in your PATH."
  fi
}

uninstall_macos() {
  local app_dir="${APP_DIR:-/Applications}"
  local app_bundle="${app_dir}/Navix.app"
  local bin_dir
  bin_dir="$(pick_macos_bin_dir)"

  rm -rf "${app_bundle}"
  if [ -L "${bin_dir}/navix" ]; then
    rm -f "${bin_dir}/navix"
  fi
  echo "Uninstalled Navix from ${app_bundle} and ${bin_dir}/navix."
}

install_linux() {
  local prefix="${PREFIX:-${HOME}/.local}"
  local bin_dir="${prefix}/bin"
  local apps_dir="${prefix}/share/applications"
  local icons_dir="${prefix}/share/icons/hicolor/256x256/apps"

  echo "Building navix..."
  (cd "${ROOT_DIR}" && cargo build --release --locked)

  mkdir -p "${bin_dir}" "${apps_dir}" "${icons_dir}"
  install -m 755 "${ROOT_DIR}/target/release/navix" "${bin_dir}/navix"
  install -m 644 "${ROOT_DIR}/assets/navix.desktop" "${apps_dir}/navix.desktop"
  install -m 644 "${ROOT_DIR}/assets/icon-256.png" "${icons_dir}/navix.png"

  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "${apps_dir}" >/dev/null 2>&1 || true
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "${prefix}/share/icons/hicolor" >/dev/null 2>&1 || true
  fi

  echo "Installed:"
  echo "  CLI:     ${bin_dir}/navix"
  echo "  Desktop: ${apps_dir}/navix.desktop"
  echo "  Icon:    ${icons_dir}/navix.png"
}

uninstall_linux() {
  local prefix="${PREFIX:-${HOME}/.local}"
  rm -f "${prefix}/bin/navix" \
        "${prefix}/share/applications/navix.desktop" \
        "${prefix}/share/icons/hicolor/256x256/apps/navix.png"
  echo "Uninstalled Navix from ${prefix}."
}

case "${1:-install}" in
  install)
    case "${OS}" in
      Darwin) install_macos ;;
      Linux)  install_linux ;;
      *)      echo "Unsupported OS: ${OS}" >&2; exit 1 ;;
    esac
    ;;
  --uninstall|uninstall)
    case "${OS}" in
      Darwin) uninstall_macos ;;
      Linux)  uninstall_linux ;;
      *)      echo "Unsupported OS: ${OS}" >&2; exit 1 ;;
    esac
    ;;
  *)
    echo "Usage: $0 [install|--uninstall]" >&2
    exit 1
    ;;
esac
