#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
APP_ID="org.silverkurali.KoeCopyLite"
EXT_UUID="koe-copylite@silverkurali.org"
EXT_SRC="${REPO_ROOT}/packaging/gnome-extension/${EXT_UUID}"
BIN_DIR="${HOME}/.local/bin"
BIN_PATH="${BIN_DIR}/koe-copylite"
APPS_DIR="${HOME}/.local/share/applications"
DESKTOP_PATH="${APPS_DIR}/${APP_ID}.desktop"
SERVICE_DIR="${HOME}/.config/systemd/user"
SERVICE_NAME="koe-copylite.service"
SERVICE_PATH="${SERVICE_DIR}/${SERVICE_NAME}"

echo "==> Building koe-copylite (release)..."
(cd "${REPO_ROOT}" && cargo build --release --bin koe-copylite)

echo "==> Installing binary to ${BIN_PATH}"
install -Dm755 "${REPO_ROOT}/target/release/koe-copylite" "${BIN_PATH}"

echo "==> Installing desktop entry to ${DESKTOP_PATH}"
mkdir -p "${APPS_DIR}"
cat > "${DESKTOP_PATH}" <<EOF
[Desktop Entry]
Type=Application
Name=KOE-CopyLite
Comment=Standalone Wayland clipboard history popup
Exec=${BIN_PATH}
Icon=edit-paste
Terminal=false
NoDisplay=false
Categories=Utility;
StartupWMClass=${APP_ID}
EOF
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "${APPS_DIR}" >/dev/null 2>&1 || true
fi

echo "==> Installing systemd user service to ${SERVICE_PATH}"
mkdir -p "${SERVICE_DIR}"
cat > "${SERVICE_PATH}" <<'EOF'
[Unit]
Description=KOE-CopyLite Clipboard History Popup
After=graphical-session.target
PartOf=graphical-session.target

[Service]
Type=simple
ExecStart=%h/.local/bin/koe-copylite --background
Restart=on-failure
RestartSec=2

[Install]
WantedBy=graphical-session.target
EOF

echo "==> Packaging and installing GNOME Shell extension (${EXT_UUID})"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "${TMP_DIR}"' EXIT
ZIP_PATH="${TMP_DIR}/${EXT_UUID}.shell-extension.zip"

for req in metadata.json extension.js clipboardBridge.js clipboardPopup.js stylesheet.css; do
    if [[ ! -f "${EXT_SRC}/${req}" ]]; then
        echo "Error: missing extension file ${EXT_SRC}/${req}" >&2
        exit 1
    fi
done

if command -v gnome-extensions >/dev/null 2>&1; then
    python3 - "${EXT_SRC}" "${ZIP_PATH}" <<'PY'
import pathlib, sys, zipfile

src = pathlib.Path(sys.argv[1])
out = pathlib.Path(sys.argv[2])
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as zf:
    for item in sorted(src.rglob("*")):
        if item.is_file():
            zf.write(item, item.relative_to(src))
PY
    gnome-extensions install --force "${ZIP_PATH}"
else
    echo "Warning: gnome-extensions CLI not found; copying files directly." >&2
    EXT_DEST="${HOME}/.local/share/gnome-shell/extensions/${EXT_UUID}"
    rm -rf "${EXT_DEST}"
    mkdir -p "${EXT_DEST}"
    cp -a "${EXT_SRC}/." "${EXT_DEST}/"
fi

EXT_ACTIVE=0
if command -v gnome-extensions >/dev/null 2>&1; then
    if gnome-extensions enable "${EXT_UUID}" >/dev/null 2>&1; then
        EXT_ACTIVE=1
        echo "==> Enabled GNOME Shell extension ${EXT_UUID}"
    else
        echo "==> Could not enable ${EXT_UUID} right now (GNOME Shell may not have scanned it yet)."
    fi
fi

if command -v systemctl >/dev/null 2>&1; then
    echo "==> Enabling and restarting ${SERVICE_NAME}"
    systemctl --user daemon-reload
    systemctl --user enable "${SERVICE_NAME}"
    systemctl --user restart "${SERVICE_NAME}"
fi

echo ""
echo "KOE-CopyLite installed successfully."
echo "Global shortcuts use GNOME's official XDG Desktop Portal GlobalShortcuts v2."
echo "Run 'koe-copylite --configure-shortcut' anytime to bind or change the shortcut in GNOME Settings."
if [[ "${EXT_ACTIVE}" -eq 0 ]]; then
    echo "Note: Log out and log back in to GNOME Wayland so Shell loads ${EXT_UUID}, then run:"
    echo "  gnome-extensions enable ${EXT_UUID}"
fi
