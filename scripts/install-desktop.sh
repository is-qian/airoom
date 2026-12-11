#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="${HOME}/.local/bin"
ICON_DIR="${HOME}/.local/share/icons/hicolor/256x256/apps"
SVG_DIR="${HOME}/.local/share/icons/hicolor/scalable/apps"
APPS_DIR="${HOME}/.local/share/applications"

mkdir -p "$BIN_DIR" "$ICON_DIR" "$SVG_DIR" "$APPS_DIR"
install -m 0755 "$SCRIPT_DIR/airoom" "$BIN_DIR/airoom"

if [ -f "$SCRIPT_DIR/airoom.png" ]; then
  install -m 0644 "$SCRIPT_DIR/airoom.png" "$ICON_DIR/dev.airoom.desktop.png"
fi
if [ -f "$SCRIPT_DIR/airoom.svg" ]; then
  install -m 0644 "$SCRIPT_DIR/airoom.svg" "$SVG_DIR/dev.airoom.desktop.svg"
fi

cat > "$APPS_DIR/dev.airoom.desktop.desktop" << EOF
[Desktop Entry]
Type=Application
Name=airoom
Comment=Local Multi-AI Collaboration & Serial Workbench
Exec="${BIN_DIR}/airoom" %f
Icon=${ICON_DIR}/dev.airoom.desktop.png
Terminal=false
Categories=Development;
StartupWMClass=dev.airoom.desktop
EOF

gtk-update-icon-cache -q -f -t "${HOME}/.local/share/icons/hicolor" 2>/dev/null || true
update-desktop-database -q "$APPS_DIR" 2>/dev/null || true

echo "Installed airoom to ${BIN_DIR}/airoom and desktop launcher to ${APPS_DIR}/dev.airoom.desktop.desktop"
