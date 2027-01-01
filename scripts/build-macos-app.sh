#!/usr/bin/env bash
set -euo pipefail

SRC_DIR="${1:?usage: build-macos-app.sh <src_dir> <app_bundle> [binary_path]}"
APP_BUNDLE="${2:?usage: build-macos-app.sh <src_dir> <app_bundle> [binary_path]}"
BIN_PATH="${3:-}"

if [ -z "${BIN_PATH}" ]; then
  export PATH="/opt/homebrew/bin:/usr/local/bin:${PATH}"
  (cd "${SRC_DIR}" && cargo build --release --locked)
  BIN_PATH="${SRC_DIR}/target/release/navix"
fi

MACOS_DIR="${APP_BUNDLE}/Contents/MacOS"
RESOURCES_DIR="${APP_BUNDLE}/Contents/Resources"
mkdir -p "${MACOS_DIR}" "${RESOURCES_DIR}"

cp "${BIN_PATH}" "${MACOS_DIR}/navix"
chmod 755 "${MACOS_DIR}/navix"

PKG_VERSION="$(awk -F'"' '/^version[[:space:]]*=/{print $2; exit}' "${SRC_DIR}/Cargo.toml")"
PKG_VERSION="${PKG_VERSION:-1.0.0}"

ICON_PNG="${SRC_DIR}/assets/icon-256.png"
if [ -f "${ICON_PNG}" ]; then
  if [ -x /usr/bin/sips ] && [ -x /usr/bin/iconutil ]; then
    ICONSET="$(mktemp -d)/Navix.iconset"
    mkdir -p "${ICONSET}"
    for sz in 16 32 64 128 256; do
      /usr/bin/sips -z "${sz}" "${sz}" "${ICON_PNG}" --out "${ICONSET}/icon_${sz}x${sz}.png" >/dev/null
      sz2=$((sz * 2))
      if [ "${sz2}" -le 256 ]; then
        /usr/bin/sips -z "${sz2}" "${sz2}" "${ICON_PNG}" --out "${ICONSET}/icon_${sz}x${sz}@2x.png" >/dev/null
      fi
    done
    /usr/bin/iconutil -c icns "${ICONSET}" -o "${RESOURCES_DIR}/Navix.icns"
    rm -rf "$(dirname "${ICONSET}")"
  elif command -v png2icns >/dev/null 2>&1; then
    png2icns "${RESOURCES_DIR}/Navix.icns" "${ICON_PNG}" >/dev/null
  fi
fi
ICON_ICNS="${RESOURCES_DIR}/Navix.icns"

cat > "${APP_BUNDLE}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Navix</string>
  <key>CFBundleExecutable</key>
  <string>navix</string>
  <key>CFBundleIconFile</key>
  <string>Navix</string>
  <key>CFBundleIdentifier</key>
  <string>run.navix</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Navix</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${PKG_VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${PKG_VERSION}</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
</dict>
</plist>
EOF

# Quick Terminal helper lives in its own LSUIElement app bundle so
# LaunchServices never confuses the background helper with the main app.
# With a shared bundle identifier, closing the main window would leave
# LaunchServices routing Dock clicks to the hidden helper instead.
HELPER_APP="${APP_BUNDLE}/Contents/Library/LoginItems/NavixQuick.app"
HELPER_MACOS_DIR="${HELPER_APP}/Contents/MacOS"
HELPER_RESOURCES_DIR="${HELPER_APP}/Contents/Resources"
mkdir -p "${HELPER_MACOS_DIR}" "${HELPER_RESOURCES_DIR}"
cp "${BIN_PATH}" "${HELPER_MACOS_DIR}/navix"
chmod 755 "${HELPER_MACOS_DIR}/navix"
if [ -f "${ICON_ICNS}" ]; then
  cp "${ICON_ICNS}" "${HELPER_RESOURCES_DIR}/Navix.icns"
fi

cat > "${HELPER_APP}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Navix Quick Terminal</string>
  <key>CFBundleExecutable</key>
  <string>navix</string>
  <key>CFBundleIconFile</key>
  <string>Navix</string>
  <key>CFBundleIdentifier</key>
  <string>run.navix.quick-terminal</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>NavixQuick</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${PKG_VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${PKG_VERSION}</string>
  <key>LSUIElement</key>
  <true/>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
</dict>
</plist>
EOF

# Bind Info.plist, resources, and virtualization entitlements to the app bundle
# so LaunchServices, System Settings, and Apple Virtualization.framework work
# with ad-hoc signing.
ENTITLEMENTS="${SRC_DIR}/assets/navix.entitlements"
if command -v codesign >/dev/null 2>&1; then
  if [ -f "${ENTITLEMENTS}" ]; then
    codesign --force --sign - "${HELPER_APP}"
    codesign --force --sign - --entitlements "${ENTITLEMENTS}" "${APP_BUNDLE}"
  else
    codesign --force --deep --sign - "${APP_BUNDLE}"
  fi
fi
