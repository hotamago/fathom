#!/usr/bin/env bash
# Build a Debian package of Fathom into dist/fathom_<version>_<arch>.deb.
#   scripts/package-deb.sh [VERSION]
# VERSION defaults to the version in Cargo.toml and must match it when given.
set -euo pipefail

ROOT=$(cd -- "$(dirname -- "$0")/.." && pwd)
cd "$ROOT" || exit 1

manifest_version() {
    awk '
        /^\[workspace\.package\]/ { section = "workspace"; next }
        /^\[package\]/ { section = "package"; next }
        /^\[/ { section = "" }
        section != "" && /^version[[:space:]]*=/ {
            sub(/^[^"]*"/, "")
            sub(/".*$/, "")
            print
            exit
        }
    ' Cargo.toml
}

WANT=$(manifest_version)
if [[ -z "$WANT" ]]; then
    echo "error: cannot read the version from Cargo.toml" >&2
    exit 1
fi
VERSION=${1:-$WANT}
if [[ "$VERSION" != "$WANT" ]]; then
    echo "error: VERSION $VERSION does not match version $WANT in Cargo.toml" >&2
    exit 1
fi

if [[ ! -x target/release/fathom ]]; then
    echo "== build service"
    cargo build --release -p fathom --locked
fi

if [[ ! -f extension/dist/metadata.json ]]; then
    echo "== build extension"
    (
        cd extension || exit 1
        if [[ ! -d node_modules ]]; then
            npm ci --no-audit --no-fund
        fi
        npm run build
    )
fi

ARCH=$(dpkg --print-architecture)
DIST=$ROOT/dist
WORK=$(mktemp -d "${TMPDIR:-/tmp}/fathom-deb.XXXXXX")
trap 'rm -rf "$WORK"' EXIT

PKG=$WORK/pkg
EXT_DIR=$PKG/usr/share/gnome-shell/extensions/fathom@hotamago.github.io

echo "== assemble package tree"
install -Dm755 target/release/fathom "$PKG/usr/bin/fathom"
install -Dm644 packaging/fathom.service "$PKG/usr/lib/systemd/user/fathom.service"
install -Dm644 packaging/io.github.hotamago.Fathom.service \
    "$PKG/usr/share/dbus-1/services/io.github.hotamago.Fathom.service"

mkdir -p "$EXT_DIR"
cp -a extension/dist/. "$EXT_DIR/"

DOC_DIR=$PKG/usr/share/doc/fathom
mkdir -p "$DOC_DIR"
cat > "$DOC_DIR/copyright" <<'EOF'
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: Fathom
Upstream-Contact: hotamago <24850901+hotamago@users.noreply.github.com>
Source: https://github.com/hotamago/fathom

Files: *
Copyright: hotamago
License: GPL-2.0-or-later
 On Debian systems, the complete text of the GNU General Public License,
 version 2, can be found in /usr/share/common-licenses/GPL-2.
EOF

{
    printf 'fathom (%s) unstable; urgency=medium\n\n' "$VERSION"
    printf '  * Release %s.\n\n' "$VERSION"
    printf ' -- hotamago <24850901+hotamago@users.noreply.github.com>  %s\n' "$(date -Ru)"
} | gzip -9n > "$DOC_DIR/changelog.gz"

echo "== Debian control"
mkdir -p "$PKG/DEBIAN"
cat > "$PKG/DEBIAN/control" <<EOF
Package: fathom
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${ARCH}
Installed-Size: $(du -sk "$PKG" | cut -f1)
Maintainer: hotamago <24850901+hotamago@users.noreply.github.com>
Homepage: https://github.com/hotamago/fathom
Depends: libc6, gnome-shell (>= 50~), gnome-shell (<< 51~)
Description: System monitor service and GNOME Shell extension for the top bar
 Fathom reads processor, memory, temperatures, fans, power, network, storage,
 battery and graphics card numbers in a small Rust service, and draws them in
 the GNOME Shell top bar. The extension talks to the service over D-Bus and
 never blocks the shell.
EOF

# Root owns everything and nothing is group-writable, whatever the umask of the builder was.
chmod -R go-w "$PKG"

mkdir -p "$DIST"
OUT=$DIST/fathom_${VERSION}_${ARCH}.deb
rm -f "$OUT"
dpkg-deb --build --root-owner-group "$PKG" "$OUT" >/dev/null
echo "== done: $OUT"
ls -lh "$OUT"
