#!/usr/bin/env bash
# Remove what install.sh put in this user's home: binary, unit, D-Bus activation file and extension.
#   scripts/uninstall.sh          remove the files, keep the extension settings in dconf
#   scripts/uninstall.sh --purge  also reset /org/gnome/shell/extensions/fathom/ with dconf
#
# Safe to run when nothing is installed.
set -euo pipefail

UUID=fathom@hotamago.github.io
BIN_DIR=$HOME/.local/bin
UNIT_DIR=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user
DBUS_DIR=${XDG_DATA_HOME:-$HOME/.local/share}/dbus-1/services
EXT_DIR=${XDG_DATA_HOME:-$HOME/.local/share}/gnome-shell/extensions/$UUID

usage() {
    cat <<'EOF'
Usage: scripts/uninstall.sh [--purge]

Removes the Fathom files that scripts/install.sh installed for the current user.
  --purge     also reset the extension settings in dconf
  -h, --help  show this help
EOF
}

PURGE=0
for arg in "$@"; do
    case "$arg" in
        --purge) PURGE=1 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "error: unknown option: $arg" >&2; exit 2 ;;
    esac
done

echo "== disable extension"
if command -v gnome-extensions >/dev/null 2>&1; then
    gnome-extensions disable "$UUID" >/dev/null 2>&1 || true
fi

echo "== stop service"
systemctl --user stop fathom.service >/dev/null 2>&1 || true

echo "== remove installed files"
rm -f "$BIN_DIR/fathom" "$UNIT_DIR/fathom.service" "$DBUS_DIR/io.github.hotamago.Fathom.service"
rm -rf "$EXT_DIR"

echo "== reload systemd and D-Bus"
systemctl --user daemon-reload >/dev/null 2>&1 || true
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null 2>&1 || true

if [[ "$PURGE" == 1 ]]; then
    echo "== --purge: reset extension settings"
    if command -v dconf >/dev/null 2>&1; then
        dconf reset -f /org/gnome/shell/extensions/fathom/ || true
    fi
else
    echo "Extension settings in dconf are kept; run with --purge to reset /org/gnome/shell/extensions/fathom/."
fi

echo "== done"
