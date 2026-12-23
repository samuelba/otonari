#!/bin/sh
# Runs after Trunk: names the icon, and compresses once what every phone downloads.
set -eu
cd "$TRUNK_STAGING_DIR"
mv dev.samuelba.Otonari.svg icon.svg
[ "$TRUNK_PROFILE" = debug ] && exit 0
for file in *.wasm *.js *.css *.svg; do
  gzip -9 -k -f "$file"
  if command -v brotli >/dev/null; then brotli -q 11 -k -f "$file"; fi
done
