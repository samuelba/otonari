#!/bin/sh
# Installs or updates Otonari for the current user, without sudo:
#
#   curl -fsSL https://samuelba.dev/otonari/install.sh | sh
#
# Options (after `sh -s --` when piped):
#   --force        install again even when this version is already installed
#   --uninstall    remove it again; settings and logins stay
#
# OTONARI_VERSION chooses a release, such as 0.1.0. In an unpacked release, ./install.sh installs
# the Otonari next to it and downloads nothing.
#
# The download has to match the release's SHA256SUMS. With minisign or rsign installed, the
# signature of SHA256SUMS is checked too.
#
# It writes ~/.local/bin/otonari, and the desktop entry, metainfo and icons in ~/.local/share.
set -eu

repo="https://github.com/samuelba/otonari"
app_id="dev.samuelba.Otonari"
# The same as in packaging/minisign.pub.
public_key="RWTAUVeZMNSG9QJXK4ylfQJkUkd2jCaNpxcX0u4VTp/3YOpicmwGQiHe"
bin_dir="${XDG_BIN_HOME:-$HOME/.local/bin}"
data_dir="${XDG_DATA_HOME:-$HOME/.local/share}"
binary="$bin_dir/otonari"
icons="scalable/apps/$app_id.svg symbolic/apps/$app_id-symbolic.svg"

die() {
    printf 'otonari install: %s\n' "$*" >&2
    exit 1
}
has() { command -v "$1" >/dev/null 2>&1; }

fetch() { # URL FILE
    if has curl; then
        curl -fsSL --proto '=https' -o "$2" "$1"
    elif has wget; then
        wget -q -O "$2" "$1"
    else
        die "needs curl or wget"
    fi || die "cannot download $1. Nothing was installed."
}

latest_version() {
    if has curl; then
        url="$(curl -fsSLI --proto '=https' -o /dev/null -w '%{url_effective}' "$repo/releases/latest")" || true
    elif has wget; then
        # Without -q, because wget2 then hides the headers too.
        url="$(wget -S --spider --max-redirect=0 "$repo/releases/latest" 2>&1 |
            tr -d '\r' | sed -n 's/^ *[Ll]ocation: *\([^ ]*\).*/\1/p' | tail -n 1)" || true
    else
        die "needs curl or wget"
    fi
    case "$url" in
        */tag/v*) printf '%s\n' "${url##*/tag/v}" ;;
        *) die "cannot find the latest release at $repo/releases/latest" ;;
    esac
}

check_signature() { # DIR VERSION
    if has minisign; then
        minisign -V -q -P "$public_key" -m "$1/SHA256SUMS" -x "$1/SHA256SUMS.minisig" >/dev/null
    elif has rsign; then
        rsign verify -q -P "$public_key" -x "$1/SHA256SUMS.minisig" "$1/SHA256SUMS" >/dev/null
    else
        echo "Install minisign to have the release's signature checked too." >&2
        return 0
    fi || die "the checksums of Otonari $2 are not signed by the release key. Nothing was installed."
    # Otherwise the signed files of an old release could pass for a new one.
    comment="$(sed -n 's/^trusted comment: //p' "$1/SHA256SUMS.minisig")"
    [ "$comment" = "otonari $2" ] ||
        die "the checksums are signed for \"$comment\", not \"otonari $2\". Nothing was installed."
}

download() { # DIR VERSION
    case "$(uname -m)" in
        x86_64 | amd64) arch=x86_64 ;;
        aarch64 | arm64) arch=aarch64 ;;
        *) die "there is no Otonari for $(uname -m), only for x86_64 and aarch64" ;;
    esac
    has sha256sum || die "needs sha256sum to check the download"
    bundle="otonari-$2-$arch-linux"
    files="$repo/releases/download/v$2"

    echo "Downloading Otonari $2 for $arch."
    fetch "$files/$bundle.tar.gz" "$1/$bundle.tar.gz"
    fetch "$files/SHA256SUMS" "$1/SHA256SUMS"
    fetch "$files/SHA256SUMS.minisig" "$1/SHA256SUMS.minisig"
    check_signature "$1" "$2"
    expected="$(awk -v name="$bundle.tar.gz" '$2 == name { print $1 }' "$1/SHA256SUMS")"
    [ -n "$expected" ] || die "$bundle.tar.gz is missing from the checksums. Nothing was installed."
    [ "$(sha256sum <"$1/$bundle.tar.gz" | awk '{ print $1 }')" = "$expected" ] ||
        die "the download does not match its checksum. Nothing was installed."
    tar -xzf "$1/$bundle.tar.gz" -C "$1"
    src="$1/$bundle"
}

refresh() {
    if has update-desktop-database; then
        update-desktop-database -q "$data_dir/applications" 2>/dev/null || true
    fi
    # A cache that another installer left here hides the icons it does not list.
    if [ -f "$data_dir/icons/hicolor/icon-theme.cache" ] && has gtk-update-icon-cache; then
        gtk-update-icon-cache -q -f -t "$data_dir/icons/hicolor" 2>/dev/null || true
    fi
}

uninstall() {
    [ -e "$binary" ] || die "Otonari is not in $bin_dir"
    rm -f -- "$binary" "$data_dir/applications/$app_id.desktop" \
        "$data_dir/metainfo/$app_id.metainfo.xml"
    for icon in $icons; do
        rm -f -- "$data_dir/icons/hicolor/$icon"
    done
    refresh
    echo "Removed Otonari. Your settings and logins stay in $data_dir/otonari."
}

install_from() { # DIR
    installed="$("$1/otonari" --version)" || die "this Otonari does not run on this computer"

    # Renamed over the old one, so an Otonari that is open keeps working.
    mkdir -p "$bin_dir" "$data_dir/applications" "$data_dir/metainfo"
    cp "$1/otonari" "$binary.new"
    chmod 755 "$binary.new"
    mv -f "$binary.new" "$binary"
    # With the full path it also starts when $bin_dir is not on the desktop's PATH.
    sed "s|^Exec=otonari|Exec=$binary|" "$1/packaging/$app_id.desktop" \
        >"$data_dir/applications/$app_id.desktop"
    cp "$1/packaging/$app_id.metainfo.xml" "$data_dir/metainfo/"
    for icon in $icons; do
        mkdir -p "$data_dir/icons/hicolor/${icon%/*}"
        cp "$1/packaging/icons/hicolor/$icon" "$data_dir/icons/hicolor/$icon"
    done
    refresh

    echo "Installed $installed in $bin_dir."
    case ":$PATH:" in
        *":$bin_dir:"*) ;;
        *) echo "Add $bin_dir to your PATH to run \`otonari\` in a terminal." ;;
    esac
}

main() {
    force=0
    remove=0
    for option in "$@"; do
        case "$option" in
            --force) force=1 ;;
            --uninstall) remove=1 ;;
            *) die "usage: install.sh [--force] [--uninstall]" ;;
        esac
    done
    if [ "$remove" = 1 ]; then
        uninstall
        return
    fi

    [ "$(uname -s)" = Linux ] || die "Otonari runs on Linux only"
    [ ! -e /usr/bin/otonari ] || die "Otonari is already installed as a system package"
    # In a desktop entry these characters need escaping, and sed would trip over some of them too.
    case "$binary" in
        *[!A-Za-z0-9/._+-]*) die "cannot write a desktop entry for $binary: unusual characters" ;;
    esac

    # Piped into sh, $0 is not this file, and the current folder has nothing to do with it.
    case "$0" in
        install.sh | */install.sh)
            here="$(cd "$(dirname "$0")" && pwd)"
            if [ -f "$here/otonari" ] && [ -f "$here/packaging/$app_id.desktop" ]; then
                install_from "$here"
                return
            fi
            ;;
    esac

    version="${OTONARI_VERSION:-}"
    version="${version#v}"
    [ -n "$version" ] || version="$(latest_version)"
    case "$version" in
        *[!0-9A-Za-z.+-]*) die "a version must look like 0.1.0, not $version" ;;
    esac
    if [ "$force" = 0 ] && [ -x "$binary" ] &&
        [ "$("$binary" --version 2>/dev/null)" = "otonari $version" ]; then
        echo "Otonari $version is already installed. Use --force to install it again."
        return
    fi

    tmp="$(mktemp -d)"
    trap 'rm -rf -- "$tmp"' EXIT
    trap 'exit 130' INT TERM
    download "$tmp" "$version"
    install_from "$src"
}

# On the last line, so a download that breaks off runs nothing.
main "$@"
