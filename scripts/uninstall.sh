#!/usr/bin/env bash
set -euo pipefail

APP_ID="org.silverkurali.KoeCopyLite"
EXT_UUID="koe-copylite@silverkurali.org"
BIN_PATH="${HOME}/.local/bin/koe-copylite"
APPS_DIR="${HOME}/.local/share/applications"
DESKTOP_PATH="${APPS_DIR}/${APP_ID}.desktop"
SERVICE_NAME="koe-copylite.service"
SERVICE_PATH="${HOME}/.config/systemd/user/${SERVICE_NAME}"
DATA_DIR="${XDG_DATA_HOME:-${HOME}/.local/share}/koe-copylite"

if command -v systemctl >/dev/null 2>&1; then
    echo "==> Stopping and disabling ${SERVICE_NAME}"
    systemctl --user disable --now "${SERVICE_NAME}" >/dev/null 2>&1 || true
    rm -f "${SERVICE_PATH}"
    systemctl --user daemon-reload >/dev/null 2>&1 || true
fi

if [[ -x "${BIN_PATH}" ]]; then
    "${BIN_PATH}" --quit >/dev/null 2>&1 || true
fi

if command -v gnome-extensions >/dev/null 2>&1; then
    echo "==> Disabling and removing GNOME Shell extension ${EXT_UUID}"
    gnome-extensions disable "${EXT_UUID}" >/dev/null 2>&1 || true
    gnome-extensions uninstall "${EXT_UUID}" >/dev/null 2>&1 || true
fi
rm -rf "${HOME}/.local/share/gnome-shell/extensions/${EXT_UUID}"

echo "==> Removing ${DESKTOP_PATH}"
rm -f "${DESKTOP_PATH}"
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "${APPS_DIR}" >/dev/null 2>&1 || true
fi

echo "==> Removing ${BIN_PATH}"
rm -f "${BIN_PATH}"

echo ""
echo "KOE-CopyLite uninstalled."
echo "Note: Clipboard history data was preserved at: ${DATA_DIR}"
