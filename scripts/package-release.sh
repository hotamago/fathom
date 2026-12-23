#!/usr/bin/env bash
# Build every release file into dist/: the .deb, the GNOME Shell extension zip and SHA256SUMS.
#   scripts/package-release.sh [VERSION]
# VERSION defaults to the version in Cargo.toml and must match Cargo.toml, extension/package.json
# and version-name in extension/data/metadata.json when given.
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

usage() {
    cat <<'EOF'
Usage: scripts/package-release.sh [VERSION]

Builds dist/fathom_<version>_<arch>.deb, dist/fathom@hotamago.github.io.shell-extension.zip
and dist/SHA256SUMS. VERSION defaults to the version in Cargo.toml.
EOF
}

VERSION=""
for arg in "$@"; do
    case "$arg" in
        -h|--help) usage; exit 0 ;;
        -*) echo "error: unknown option: $arg" >&2; exit 2 ;;
        *)
            if [[ -n "$VERSION" ]]; then
                echo "error: more than one VERSION given" >&2
                exit 2
            fi
            VERSION=$arg
            ;;
    esac
done

for tool in node zip; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "error: $tool is required" >&2
        exit 1
    fi
done

WANT_CARGO=$(manifest_version)
if [[ -z "$WANT_CARGO" ]]; then
    echo "error: cannot read the version from Cargo.toml" >&2
    exit 1
fi
WANT_PKG=$(node -p "require('./extension/package.json').version")
WANT_META=$(node -p "require('./extension/data/metadata.json')['version-name']")

VERSION=${VERSION:-$WANT_CARGO}
MISMATCH=""
[[ "$VERSION" == "$WANT_CARGO" ]] || MISMATCH+=" Cargo.toml=$WANT_CARGO"
[[ "$VERSION" == "$WANT_PKG" ]] || MISMATCH+=" extension/package.json=$WANT_PKG"
[[ "$VERSION" == "$WANT_META" ]] || MISMATCH+=" extension/data/metadata.json=$WANT_META"
if [[ -n "$MISMATCH" ]]; then
    echo "error: VERSION $VERSION does not match:$MISMATCH" >&2
    exit 1
fi

echo "== build service"
cargo build --release -p fathom --locked

echo "== build extension"
(
    cd extension || exit 1
    if [[ ! -d node_modules ]]; then
        npm ci --no-audit --no-fund
    fi
    npm run build
)

DIST=$ROOT/dist
rm -rf "$DIST"
mkdir -p "$DIST"

echo "== zip extension"
ZIP=$DIST/fathom@hotamago.github.io.shell-extension.zip
ENTRIES=()
while IFS= read -r entry; do
    ENTRIES+=("$entry")
done < <(find extension/dist -mindepth 1 -maxdepth 1 -printf '%f\n' | LC_ALL=C sort)
if [[ ${#ENTRIES[@]} -eq 0 ]]; then
    echo "error: extension/dist is empty" >&2
    exit 1
fi
# GNOME Shell and extensions.gnome.org compile the schemas themselves; the zip must not carry the compiled file.
(
    cd extension/dist || exit 1
    zip -r -X "$ZIP" "${ENTRIES[@]}" -x 'schemas/gschemas.compiled' >/dev/null
)

echo "== build .deb"
"$ROOT/scripts/package-deb.sh" "$VERSION"

echo "== checksums"
ARCH=$(dpkg --print-architecture)
(
    cd "$DIST" || exit 1
    sha256sum "fathom_${VERSION}_${ARCH}.deb" fathom@hotamago.github.io.shell-extension.zip > SHA256SUMS
)

echo "== done: $DIST"
ls -lh "$DIST"
