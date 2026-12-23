#!/usr/bin/env bash
# Draws docs/screenshots again, with a made-up household: no speaker, account or display is used.
# Needs ImageMagick, cargo-nextest, and the web app and server as docs/server.md builds them for
# the browser tests.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
target="${CARGO_TARGET_DIR:-$PWD/target}"
address=127.0.0.1:4797
work="$(mktemp -d)"
server=
trap '[[ -z "$server" ]] || kill "$server"; rm -rf -- "$work"' EXIT

mkdir "$work/desktop" "$work/data" "$work/phone"
OTONARI_PREVIEW="$work/desktop" cargo nextest run -p otonari -E 'test(/draws?_on_a_desktop|light_windows/)'
for picture in home-desktop:home-dark playing-desktop:playing-dark home-light:home-light; do
    magick "$work/desktop/${picture%%:*}-wgpu.png" -resize 1920x -strip "docs/screenshots/${picture##*:}.png"
done

env OTONARI_LISTEN="$address" OTONARI_PUBLIC_URL="http://$address" OTONARI_PASSWORD=only-for-pictures \
    OTONARI_WEB="${OTONARI_WEB:-$target/web}" OTONARI_DATA="$work/data" OTONARI_SONOS_HOST=127.0.0.1:9 \
    "${OTONARI_SERVER:-$target/debug/otonari-server}" &
server=$!
curl --silent --retry 20 --retry-connrefused --retry-delay 1 --output /dev/null "http://$address/api/health"
node crates/otonari-web/e2e/screenshots.js "http://$address" "$work/phone"
for picture in "$work"/phone/*.png; do
    magick "$picture" -strip "docs/screenshots/$(basename "$picture")"
done
