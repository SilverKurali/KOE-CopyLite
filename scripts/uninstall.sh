#!/usr/bin/env bash
set -euo pipefail

EXT_UUID="koe-copylite@silverkurali.org"
BIN_PATH="${HOME}/.local/bin/koe-copylite"
SERVICE_NAME="koe-copylite.service"
SERVICE_PATH="${HOME}/.config/systemd/user/${SERVICE_NAME}"
DATA_DIR="${XDG_DATA_HOME:-${HOME}/.local/share}/koe-copylite"
SCHEMA="org.gnome.shell.keybindings"
KEY="toggle-message-tray"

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

if command -v gsettings >/dev/null 2>&1; then
    echo "==> Restoring <Super>v to ${SCHEMA} ${KEY}"
    RESTORED_BINDINGS="$(python3 - "$(gsettings get "${SCHEMA}" "${KEY}")" <<'PY'
import ast, sys

raw = sys.argv[1].strip()
if raw.startswith("@as"):
    items = []
else:
    items = list(ast.literal_eval(raw))
if not any(str(b).lower() == "<super>v" for b in items):
    items.insert(0, "<Super>v")
print("[" + ", ".join(repr(b) for b in items) + "]")
PY
)"
    gsettings set "${SCHEMA}" "${KEY}" "${RESTORED_BINDINGS}"
fi

echo "==> Removing ${BIN_PATH}"
rm -f "${BIN_PATH}"

echo ""
echo "KOE-CopyLite uninstalled."
echo "Note: Clipboard history data was preserved at: ${DATA_DIR}"
