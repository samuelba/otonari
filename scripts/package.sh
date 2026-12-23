#!/usr/bin/env bash
# Builds the release files for this machine's processor into dist/: the tarball, the .deb and the
# .rpm, with SHA256SUMS-<arch>. CI runs the same script. Needs cargo-deb and cargo-generate-rpm.
# scripts/check-packages.sh checks the result.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
version="$(<version.txt)"
arch="$(uname -m)"
target="${CARGO_TARGET_DIR:-$root/target}"
dist="$root/dist"
stage="$target/package-$arch"

die() {
    printf 'package: %s\n' "$*" >&2
    exit 1
}

for tool in cargo-deb cargo-generate-rpm; do
    command -v "$tool" >/dev/null || die "needs $tool (cargo install --locked $tool)"
done
grep -qxF "version = \"$version\"" Cargo.toml || die "version.txt and Cargo.toml have different versions"

rm -rf -- "$dist" "$stage"
mkdir -p "$dist" "$stage"
cargo build --release --locked -p otonari

echo "== tarball"
bundle="otonari-$version-$arch-linux"
mkdir -p "$stage/$bundle/packaging"
cp "$target/release/otonari" README.md LICENSE packaging/install.sh "$stage/$bundle/"
cp assets/icons/LICENSE.txt "$stage/$bundle/LICENSE-lucide.txt"
cp assets/fonts/OFL.txt "$stage/$bundle/LICENSE-noto-sans.txt"
cp -R packaging/icons packaging/dev.samuelba.Otonari.desktop \
    packaging/dev.samuelba.Otonari.metainfo.xml "$stage/$bundle/packaging/"
tar -C "$stage" --owner=0 --group=0 -czf "$dist/$bundle.tar.gz" "$bundle"

echo "== deb and rpm"
cargo deb -p otonari --no-build --output "$dist/"
cargo generate-rpm -p crates/otonari --target-dir "$target" --output "$dist/"

(cd "$dist" && sha256sum -- * >"SHA256SUMS-$arch")
ls -l "$dist"
