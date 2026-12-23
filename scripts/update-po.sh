#!/usr/bin/env bash
# Collect the messages of the extension into po/fathom.pot and merge them into every po/*.po.
# With --check: fail when a catalog misses a message.
set -euo pipefail
cd "$(dirname "$0")/.."

files=$(find extension/src -name '*.ts' | LC_ALL=C sort)
pot=po/fathom.pot
[ "${1:-}" = --check ] && pot=$(mktemp) && trap 'rm -f "$pot"' EXIT
mkdir -p po
# shellcheck disable=SC2086
xgettext --language=JavaScript --from-code=UTF-8 --keyword=_ --keyword=N_ --keyword=ngettext:1,2 --no-location \
    --package-name=fathom --output="$pot" $files
sed -i '/^"POT-Creation-Date/d; s/charset=CHARSET/charset=UTF-8/' "$pot"
for po in po/*.po; do
    [ -e "$po" ] || continue
    if [ "${1:-}" = --check ]; then
        msgcmp "$po" "$pot"
    else
        msgmerge --quiet --update --backup=none --no-fuzzy-matching "$po" "$pot"
    fi
done
