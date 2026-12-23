#!/usr/bin/env bash
# Übernimmt Rekta Design aus einem lokalen Klon nach static/rekta/.
#
#   scripts/sync-rekta.sh <klon>     prüft, baut und kopiert
#   scripts/sync-rekta.sh --verify   vergleicht die Prüfsummen
#
# Dateien in static/rekta/ nie von Hand ändern.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
target="$root/static/rekta"

if [ "${1:-}" = --verify ]; then
  cd "$target" && exec sha256sum --check --quiet SHA256SUMS
fi

clone=${1:?Aufruf: scripts/sync-rekta.sh <klon> | --verify}
[ -z "$(git -C "$clone" status --porcelain)" ] || { echo "Der Klon hat Änderungen: $clone" >&2; exit 1; }
tag=$(git -C "$clone" describe --tags --exact-match) || { echo "Der Klon steht auf keinem Tag." >&2; exit 1; }
(cd "$clone" && node scripts/build.mjs --check && node scripts/build.mjs)

rm -rf "$target" && mkdir -p "$target"
cp -r "$clone"/dist/{rekta.tokens.css,rekta.fonts.css,rekta.css,rekta.global.js,rekta.strings.de.global.js,fonts} "$target/"
cp "$clone/LICENSE" "$target/LICENSE"
cp "$clone/dist/rekta.icons.svg" "$root/templates/rekta_icons.svg"
cat > "$target/SOURCE" <<END
Rekta Design $tag
https://github.com/derdaehne/rekta-design
Commit $(git -C "$clone" rev-parse HEAD)
MIT, siehe LICENSE; Schrift Figtree: SIL OFL 1.1, siehe fonts/OFL.txt
END
cd "$target" && find . ../../templates/rekta_icons.svg -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS
echo "Rekta $tag übernommen."
