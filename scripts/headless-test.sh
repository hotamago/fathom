#!/usr/bin/env bash
# Run the service and the extension in a private headless GNOME Shell: own D-Bus, own XDG directories, a virtual
# monitor. Nothing touches the real session.
#   scripts/headless-test.sh              build, then run extension/tools/headless/scenario.js
#   scripts/headless-test.sh --no-build   use target/release/fathom and extension/dist as they are
# FATHOM_TEST_OUT keeps the log and the pictures there, FATHOM_SCENARIO runs another script.
set -euo pipefail

ROOT=$(cd -- "$(dirname -- "$0")/.." && pwd)
UUID=fathom@hotamago.github.io
TOOLS=$ROOT/extension/tools/headless

if [[ "${1:-}" != --no-build ]]; then
    cargo build --release -p fathom --locked --manifest-path "$ROOT/Cargo.toml"
    (cd "$ROOT/extension" && npm run --silent build)
fi

OUT=${FATHOM_TEST_OUT:-$(mktemp -d -t fathom-test.XXXXXX)}
mkdir -p "$OUT"
SANDBOX=$(mktemp -d -t fathom-sandbox.XXXXXX)
cleanup() {
    # Portals and gvfs on the private bus may leave mounts behind.
    awk -v d="$SANDBOX" 'index($2, d) == 1 {print $2}' /proc/mounts | while read -r mount; do
        fusermount3 -uz "$mount" 2>/dev/null || true
    done
    rm -rf "$SANDBOX" 2>/dev/null || true
}
trap cleanup EXIT

export XDG_DATA_HOME=$SANDBOX/data XDG_CONFIG_HOME=$SANDBOX/config XDG_CACHE_HOME=$SANDBOX/cache
export XDG_STATE_HOME=$SANDBOX/state XDG_RUNTIME_DIR=$SANDBOX/run
export GSETTINGS_BACKEND=keyfile
mkdir -p "$XDG_DATA_HOME/gnome-shell/extensions" "$XDG_DATA_HOME/dbus-1/services" "$XDG_CONFIG_HOME/glib-2.0/settings" \
    "$XDG_CACHE_HOME" "$XDG_STATE_HOME" "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"
cp -r "$ROOT/extension/dist" "$XDG_DATA_HOME/gnome-shell/extensions/$UUID"
cp -r "$TOOLS/test-helper" "$XDG_DATA_HOME/gnome-shell/extensions/fathom-test-helper@local"
cp "$ROOT/target/release/fathom" "$SANDBOX/fathom"

# Without systemd the bus starts the service itself.
cat > "$XDG_DATA_HOME/dbus-1/services/io.github.hotamago.Fathom.service" <<EOF
[D-BUS Service]
Name=io.github.hotamago.Fathom
Exec=$SANDBOX/fathom run
EOF
cat > "$XDG_CONFIG_HOME/glib-2.0/settings/keyfile" <<EOF
[org/gnome/shell]
enabled-extensions=['$UUID', 'fathom-test-helper@local'${FATHOM_EXTRA_EXTENSIONS:-}]
welcome-dialog-last-shown-version='999999'

[org/gnome/desktop/interface]
color-scheme='prefer-dark'

[org/gnome/shell/extensions/vitals]
hot-sensors=['_memory_usage_', '_memory_allocated_', '_processor_usage_', '_temperature_processor_0_', '_gone_']
position-in-panel=1
EOF

export FATHOM_TEST_OUT=$OUT FATHOM_SANDBOX=$SANDBOX
STATUS=0
# An empty system bus: a test must not talk to the machine's own services, and the shell does not start without one.
dbus-daemon --session --nofork --nopidfile --address="unix:path=$SANDBOX/system-bus" &
SYSTEM_BUS=$!
DBUS_SYSTEM_BUS_ADDRESS=unix:path=$SANDBOX/system-bus \
    dbus-run-session -- bash "$TOOLS/session.sh" "${FATHOM_SCENARIO:-$TOOLS/scenario.js}" 2>"$OUT/session.log" || STATUS=$?
kill "$SYSTEM_BUS" 2>/dev/null || true
echo "log and pictures: $OUT"
exit "$STATUS"
