#!/usr/bin/env bash
set -euo pipefail

APP_BUNDLE="${1:?usage: build-macos-dmg.sh <app_bundle> <output_dmg> [volume_name]}"
OUTPUT_DMG="${2:?usage: build-macos-dmg.sh <app_bundle> <output_dmg> [volume_name]}"
VOLUME_NAME="${3:-Navix}"

if [ ! -d "${APP_BUNDLE}" ]; then
  echo "Error: app bundle not found at '${APP_BUNDLE}'" >&2
  exit 1
fi

if ! command -v hdiutil >/dev/null 2>&1; then
  echo "Error: hdiutil is required to build macOS .dmg images" >&2
  exit 1
fi

STAGING_DIR="$(mktemp -d)"
trap 'rm -rf "${STAGING_DIR}"' EXIT

APP_NAME="$(basename "${APP_BUNDLE}")"
if command -v ditto >/dev/null 2>&1; then
  ditto "${APP_BUNDLE}" "${STAGING_DIR}/${APP_NAME}"
else
  cp -a "${APP_BUNDLE}" "${STAGING_DIR}/${APP_NAME}"
fi
ln -s /Applications "${STAGING_DIR}/Applications"

mkdir -p "$(dirname "${OUTPUT_DMG}")"
rm -f "${OUTPUT_DMG}"

# Retry hdiutil create in case Spotlight briefly locks the temporary image on CI runners.
ATTEMPT=1
MAX_ATTEMPTS=3
until hdiutil create \
  -volname "${VOLUME_NAME}" \
  -srcfolder "${STAGING_DIR}" \
  -fs HFS+ \
  -nospotlight \
  -ov \
  -format UDZO \
  -imagekey zlib-level=9 \
  "${OUTPUT_DMG}"; do
  if [ "${ATTEMPT}" -ge "${MAX_ATTEMPTS}" ]; then
    echo "Error: hdiutil create failed after ${MAX_ATTEMPTS} attempts" >&2
    exit 1
  fi
  ATTEMPT=$((ATTEMPT + 1))
  rm -f "${OUTPUT_DMG}"
  sleep 2
done
