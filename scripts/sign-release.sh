#!/usr/bin/env bash
# Signs a draft release with the release key, which stays on this computer, and publishes it:
#
#   scripts/sign-release.sh v0.1.0
#
# CI builds the files and attaches them to the draft. This script downloads them, checks that the
# tag is on main and that this repository's release workflow built every file, writes SHA256SUMS
# over all of them, signs it as SHA256SUMS.minisig and publishes the release.
#
# Needs gh (logged in), git and minisign. Create the key once and commit its public half:
#
#   minisign -G -E -p packaging/minisign.pub -s ~/.minisign/otonari.key
#
# -E makes a key that every version of minisign can check. Versions before 2 make no other and do
# not know -E.
#
# $OTONARI_SIGNING_KEY is another place for the secret key.
set -euo pipefail

repo="samuelba/otonari"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
public_key="$root/packaging/minisign.pub"
key="${OTONARI_SIGNING_KEY:-$HOME/.minisign/otonari.key}"

die() {
    printf 'sign-release: %s\n' "$*" >&2
    exit 1
}

[[ $# -eq 1 ]] || die "usage: sign-release.sh <tag>, such as v0.1.0"
version="${1#v}"
tag="v$version"
for tool in gh git minisign; do
    command -v "$tool" >/dev/null || die "needs $tool"
done
[[ -f "$key" ]] || die "there is no secret key at $key, see the top of this script"
[[ -f "$public_key" ]] || die "there is no public key at $public_key, see the top of this script"
[[ "$(gh release view "$tag" --repo "$repo" --json isDraft --jq .isDraft)" == true ]] ||
    die "$tag is not a draft release"

git -C "$root" fetch --quiet origin main "refs/tags/$tag:refs/tags/$tag"
git -C "$root" merge-base --is-ancestor "$tag" FETCH_HEAD || die "$tag is not on origin/main"
commit="$(git -C "$root" rev-parse "$tag^{commit}")"

work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
gh release download "$tag" --repo "$repo" --dir "$work"
rm -f -- "$work/SHA256SUMS" "$work/SHA256SUMS.minisig"
for name in "otonari-$version-x86_64-linux.tar.gz" "otonari-$version-aarch64-linux.tar.gz" \
    "otonari_${version}_amd64.deb" "otonari_${version}_arm64.deb" \
    "otonari-$version-1.x86_64.rpm" "otonari-$version-1.aarch64.rpm" install.sh; do
    [[ -f "$work/$name" ]] || die "$name is missing from the draft. Has the release workflow finished?"
done
for file in "$work"/*; do
    gh attestation verify "$file" --repo "$repo" --source-digest "$commit" \
        --signer-workflow "$repo/.github/workflows/release.yml" >/dev/null ||
        die "$(basename "$file") was not built from $tag by the release workflow"
done

(cd "$work" && sha256sum -- * >SHA256SUMS)
cat "$work/SHA256SUMS"
read -r -p "Sign and publish $tag with these files? [y/N] " answer
[[ "$answer" == y ]] || die "nothing was signed"

signature="$work/SHA256SUMS.minisig"
minisign -S -s "$key" -m "$work/SHA256SUMS" -x "$signature" -t "otonari $version"
minisign -V -p "$public_key" -m "$work/SHA256SUMS" -x "$signature"
gh release upload "$tag" "$work/SHA256SUMS" "$signature" --clobber --repo "$repo"
gh release edit "$tag" --draft=false --latest --repo "$repo"
echo "Published $tag."
