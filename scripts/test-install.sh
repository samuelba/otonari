#!/usr/bin/env bash
# Tests packaging/install.sh in a temporary home, with a made-up release instead of the network.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
installer="$root/packaging/install.sh"
id=dev.samuelba.Otonari
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT

export FAKE_RELEASES="$work/releases" FAKE_LATEST=1.0.0 FAKE_SIGNATURE=good
export HOME="$work/home" PATH="$work/bin:$PATH"
unset XDG_BIN_HOME XDG_DATA_HOME OTONARI_VERSION OTONARI_SHA256
binary="$HOME/.local/bin/otonari"
entry="$HOME/.local/share/applications/$id.desktop"
mark="$HOME/.local/share/otonari/install-method"

fail() {
    printf 'test-install: %s\n' "$*" >&2
    [[ ! -f "$work/log" ]] || cat "$work/log" >&2
    exit 1
}

mkdir -p "$work/bin" "$HOME" "$work/empty"
cat >"$work/bin/curl" <<'FAKE'
#!/usr/bin/env bash
set -eu
out="" url=""
while [[ $# -gt 0 ]]; do
    case "$1" in
        -o) out="$2"; shift ;;
        -w | --proto) shift ;;
        https://*) url="$1" ;;
    esac
    shift
done
if [[ "$url" == */releases/latest ]]; then
    printf '%s' "${url%/latest}/tag/v$FAKE_LATEST"
else
    cp "$FAKE_RELEASES/${url##*/releases/download/}" "$out"
fi
FAKE
cat >"$work/bin/minisign" <<'FAKE'
#!/bin/sh
[ "$FAKE_SIGNATURE" = good ]
FAKE
chmod +x "$work/bin/curl" "$work/bin/minisign"

release() { # VERSION
    local dir="$FAKE_RELEASES/v$1" arch bundle
    mkdir -p "$dir"
    for arch in x86_64 aarch64; do
        bundle="otonari-$1-$arch-linux"
        mkdir -p "$work/stage/$bundle/packaging"
        printf '#!/bin/sh\necho "otonari %s"\n' "$1" >"$work/stage/$bundle/otonari"
        chmod +x "$work/stage/$bundle/otonari"
        cp "$installer" "$work/stage/$bundle/"
        cp -R "$root/packaging/icons" "$root/packaging/$id.desktop" \
            "$root/packaging/$id.metainfo.xml" "$work/stage/$bundle/packaging/"
        tar -C "$work/stage" -czf "$dir/$bundle.tar.gz" "$bundle"
    done
    (cd "$dir" && sha256sum -- *.tar.gz >SHA256SUMS)
    printf 'trusted comment: otonari %s\n' "$1" >"$dir/SHA256SUMS.minisig"
}

piped() { (cd "$work/empty" && sh -s -- "$@" <"$installer") >"$work/log" 2>&1; }
installed() {
    [[ "$("$binary" --version)" == "otonari $1" ]] || fail "$1 is not installed"
    [[ "$(cat "$mark")" == $'method=script\nversion='"$1" ]] || fail "$1 cannot update itself"
}
refused() { # TEXT ARGS...
    local text="$1"
    shift
    ! piped "$@" || fail "expected a refusal: $text"
    grep -qF -- "$text" "$work/log" || fail "expected the message: $text"
}

release 1.0.0
release 1.1.0

FAKE_SIGNATURE=bad refused "not signed by the release key"
[[ ! -e "$binary" ]] || fail "installed something with a bad signature"

piped || fail "the first install failed"
installed 1.0.0
[[ "$(stat -c %a "${mark%/*}")" == 700 ]] || fail "others can look into the settings"
grep -qx "Exec=$binary.*" "$entry" || fail "the desktop entry does not start $binary"
[[ -f "$HOME/.local/share/icons/hicolor/scalable/apps/$id.svg" ]] || fail "there is no icon"

piped || fail "a second run failed"
grep -q "already installed" "$work/log" || fail "a second run installed the same version again"
piped --force || fail "--force failed"
grep -q "^Installed" "$work/log" || fail "--force did not install"

FAKE_LATEST=1.1.0 piped || fail "the update failed"
installed 1.1.0
OTONARI_VERSION=v1.0.0 piped || fail "installing a chosen version failed"
installed 1.0.0
OTONARI_VERSION=../1.0.0 refused "must look like 0.1.0"

# An Otonari that updates itself has checked the signature. The tarball still has to match.
sum="$(sha256sum <"$FAKE_RELEASES/v1.1.0/otonari-1.1.0-$(uname -m)-linux.tar.gz" | cut -d ' ' -f 1)"
FAKE_SIGNATURE=bad OTONARI_SHA256="$sum" OTONARI_VERSION=1.1.0 piped --force || fail "the self-update failed"
installed 1.1.0
OTONARI_SHA256="$sum" OTONARI_VERSION=1.0.0 refused "does not match its checksum" --force
installed 1.1.0
OTONARI_VERSION=1.0.0 piped || fail "going back failed"

# Whatever fails on the way leaves the old one in place, and nothing half done next to it.
metainfo="$HOME/.local/share/metainfo/$id.metainfo.xml"
rm "$metainfo"
mkdir "$metainfo"
! OTONARI_VERSION=1.1.0 piped || fail "installed although a file could not be written"
installed 1.0.0
[[ "$(ls "${binary%/*}")" == otonari ]] || fail "a failed install left files behind"
rmdir "$metainfo"

# An old, properly signed list of checksums is not good enough for another version.
cp "$FAKE_RELEASES/v1.0.0/SHA256SUMS.minisig" "$FAKE_RELEASES/v1.1.0/"
OTONARI_VERSION=1.1.0 refused "signed for"
release 1.1.0
for tarball in "$FAKE_RELEASES"/v1.1.0/*.tar.gz; do echo more >>"$tarball"; done
OTONARI_VERSION=1.1.0 refused "does not match its checksum"
installed 1.0.0

# A piped script must not take a program from the folder it happens to run in.
printf '#!/bin/sh\necho "otonari 6.6.6"\n' >"$work/empty/otonari"
chmod +x "$work/empty/otonari"
piped --force || fail "installing next to another otonari failed"
installed 1.0.0

mkdir -p "$HOME/.local/share/otonari"
touch "$HOME/.local/share/otonari/settings.json"
piped --uninstall || fail "--uninstall failed"
[[ ! -e "$binary" && ! -e "$entry" && ! -e "$mark" ]] || fail "--uninstall left files behind"
[[ -f "$HOME/.local/share/otonari/settings.json" ]] || fail "--uninstall removed the settings"
refused "is not in" --uninstall
refused "usage" --nonsense

# In the unpacked tarball it installs what lies next to it, without the network.
rm "$work/bin/curl"
printf '#!/bin/sh\nexit 1\n' | tee "$work/bin/curl" >"$work/bin/wget"
chmod +x "$work/bin/curl" "$work/bin/wget"
(cd "$work/stage/otonari-1.1.0-$(uname -m)-linux" && ./install.sh) >"$work/log" 2>&1 ||
    fail "installing from the tarball failed"
installed 1.1.0

echo "install.sh: ok"
