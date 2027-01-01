#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
EXT_UUID="koe-copylite@silverkurali.org"
EXT_SRC="${REPO_ROOT}/packaging/gnome-extension/${EXT_UUID}"
BIN_DIR="${HOME}/.local/bin"
BIN_PATH="${BIN_DIR}/koe-copylite"
SERVICE_DIR="${HOME}/.config/systemd/user"
SERVICE_NAME="koe-copylite.service"
SERVICE_PATH="${SERVICE_DIR}/${SERVICE_NAME}"
SCHEMA="org.gnome.shell.keybindings"
KEY="toggle-message-tray"

echo "==> Building koe-copylite (release)..."
(cd "${REPO_ROOT}" && cargo build --release --bin koe-copylite)

echo "==> Installing binary to ${BIN_PATH}"
install -Dm755 "${REPO_ROOT}/target/release/koe-copylite" "${BIN_PATH}"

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

if command -v gsettings >/dev/null 2>&1; then
    echo "==> Removing <Super>v from ${SCHEMA} ${KEY} (preserving <Super>m)"
    UPDATED_BINDINGS="$(python3 - "$(gsettings get "${SCHEMA}" "${KEY}")" <<'PY'
import ast, sys

raw = sys.argv[1].strip()
if raw.startswith("@as"):
    items = []
else:
    items = list(ast.literal_eval(raw))
filtered = [b for b in items if str(b).lower() != "<super>v"]
print("[" + ", ".join(repr(b) for b in filtered) + "]")
PY
)"
    gsettings set "${SCHEMA}" "${KEY}" "${UPDATED_BINDINGS}"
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
if [[ "${EXT_ACTIVE}" -eq 0 ]]; then
    echo "Note: Log out and log back in to GNOME Wayland so Shell loads ${EXT_UUID}, then run:"
    echo "  gnome-extensions enable ${EXT_UUID}"
fi
