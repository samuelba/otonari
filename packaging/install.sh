#!/bin/sh
# Installs the Otonari in this folder for the current user, without sudo:
#
#   ./install.sh               install or update
#   ./install.sh --uninstall   remove it again; settings and logins stay
#
# It writes ~/.local/bin/otonari, and the desktop entry, metainfo and icons in ~/.local/share.
set -eu

app_id="dev.samuelba.Otonari"
here="$(cd "$(dirname "$0")" && pwd)"
bin_dir="${XDG_BIN_HOME:-$HOME/.local/bin}"
data_dir="${XDG_DATA_HOME:-$HOME/.local/share}"
binary="$bin_dir/otonari"
icons="scalable/apps/$app_id.svg symbolic/apps/$app_id-symbolic.svg"

die() {
    printf 'otonari install: %s\n' "$*" >&2
    exit 1
}
has() { command -v "$1" >/dev/null 2>&1; }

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

case "${1:-}" in
    "") ;;
    --uninstall)
        uninstall
        exit 0
        ;;
    *) die "usage: install.sh [--uninstall]" ;;
esac

[ ! -e /usr/bin/otonari ] || die "Otonari is already installed as a system package"
version="$("$here/otonari" --version)" || die "this Otonari does not run on this computer"
# In a desktop entry these characters need escaping, and sed would trip over some of them too.
case "$binary" in
    *[!A-Za-z0-9/._+-]*) die "cannot write a desktop entry for $binary: unusual characters" ;;
esac

# Renamed over the old one, so an Otonari that is open keeps working.
mkdir -p "$bin_dir" "$data_dir/applications" "$data_dir/metainfo"
cp "$here/otonari" "$binary.new"
chmod 755 "$binary.new"
mv -f "$binary.new" "$binary"
# With the full path it also starts when $bin_dir is not on the desktop's PATH.
sed "s|^Exec=otonari|Exec=$binary|" "$here/packaging/$app_id.desktop" \
    >"$data_dir/applications/$app_id.desktop"
cp "$here/packaging/$app_id.metainfo.xml" "$data_dir/metainfo/"
for icon in $icons; do
    mkdir -p "$data_dir/icons/hicolor/${icon%/*}"
    cp "$here/packaging/icons/hicolor/$icon" "$data_dir/icons/hicolor/$icon"
done
refresh

echo "Installed $version in $bin_dir."
case ":$PATH:" in
    *":$bin_dir:"*) ;;
    *) echo "Add $bin_dir to your PATH to run \`otonari\` in a terminal." ;;
esac
