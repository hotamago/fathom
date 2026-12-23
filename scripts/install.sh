#!/usr/bin/env bash
# Install Fathom for the current user from this checkout.
#   scripts/install.sh             build the service and the extension, then install
#   scripts/install.sh --no-build  install target/release/fathom and extension/dist as they are
#
# Installs the binary, the systemd user unit, the D-Bus activation file and the GNOME Shell extension.
# It does not enable the extension or touch GSettings; see the closing message.
set -euo pipefail

ROOT=$(cd -- "$(dirname -- "$0")/.." && pwd)

UUID=fathom@hotamago.github.io
BIN_DIR=$HOME/.local/bin
UNIT_DIR=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user
DBUS_DIR=${XDG_DATA_HOME:-$HOME/.local/share}/dbus-1/services
EXT_DIR=${XDG_DATA_HOME:-$HOME/.local/share}/gnome-shell/extensions/$UUID

usage() {
    cat <<'EOF'
Usage: scripts/install.sh [--no-build]

Builds and installs Fathom for the current user:
  binary     ~/.local/bin/fathom
  unit       $XDG_CONFIG_HOME/systemd/user/fathom.service
  D-Bus file $XDG_DATA_HOME/dbus-1/services/io.github.hotamago.Fathom.service
  extension  $XDG_DATA_HOME/gnome-shell/extensions/fathom@hotamago.github.io

  --no-build  install the existing target/release/fathom and extension/dist
  -h, --help  show this help
EOF
}

build_extension() {
    (
        cd "$ROOT/extension" || exit 1
        if [[ ! -d node_modules ]]; then
            npm ci --no-audit --no-fund
        fi
        npm run build
    )
}

BUILD=1
for arg in "$@"; do
    case "$arg" in
        --no-build) BUILD=0 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "error: unknown option: $arg" >&2; exit 2 ;;
    esac
done

if [[ "$BUILD" == 1 ]]; then
    echo "== build service"
    cargo build --release -p fathom --locked --manifest-path "$ROOT/Cargo.toml"
    echo "== build extension"
    build_extension
fi

BINARY=$ROOT/target/release/fathom
if [[ ! -x "$BINARY" ]]; then
    echo "error: $BINARY is missing; run without --no-build" >&2
    exit 1
fi
EXT_DIST=$ROOT/extension/dist
if [[ ! -f "$EXT_DIST/metadata.json" ]]; then
    echo "error: $EXT_DIST is missing; run without --no-build" >&2
    exit 1
fi

echo "== install binary to $BIN_DIR/fathom"
mkdir -p "$BIN_DIR"
# Install under a temporary name and rename, so replacing a running service does not give "text file busy".
TMP_BIN=$(mktemp "$BIN_DIR/.fathom.XXXXXX")
trap 'rm -f "$TMP_BIN"' EXIT
install -m755 "$BINARY" "$TMP_BIN"
mv -f "$TMP_BIN" "$BIN_DIR/fathom"

# Point the unit and the D-Bus activation file at the installed binary instead of /usr/bin/fathom.
echo "== install unit and D-Bus activation file"
mkdir -p "$UNIT_DIR" "$DBUS_DIR"
sed "s|/usr/bin/fathom|$BIN_DIR/fathom|g" "$ROOT/packaging/fathom.service" > "$UNIT_DIR/fathom.service"
chmod 644 "$UNIT_DIR/fathom.service"
sed "s|/usr/bin/fathom|$BIN_DIR/fathom|g" "$ROOT/packaging/io.github.hotamago.Fathom.service" \
    > "$DBUS_DIR/io.github.hotamago.Fathom.service"
chmod 644 "$DBUS_DIR/io.github.hotamago.Fathom.service"

# Replace the extension directory as a whole; merging old files into new ones leaves stale code behind.
echo "== install extension to $EXT_DIR"
rm -rf "$EXT_DIR"
mkdir -p "$EXT_DIR"
cp -a "$EXT_DIST/." "$EXT_DIR/"

echo "== reload systemd and D-Bus"
systemctl --user daemon-reload
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null
systemctl --user try-restart fathom.service

echo "== done"
echo
echo "To turn the extension on:"
echo "  gnome-extensions enable $UUID"
echo "GNOME Shell only loads new extension code after a logout and login on Wayland."
