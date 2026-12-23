#!/usr/bin/env bash
# Checks the release files in a directory (default dist): everything is in its place, nothing
# belongs to anybody but root, the program needs no newer glibc than 2.35 (Ubuntu 22.04),
# and the packages ask for what the window needs. Needs dpkg-deb, rpm, rpm2cpio, cpio and objdump.
set -euo pipefail
shopt -s nullglob

dir="$(cd "${1:-dist}" && pwd)"
newest_glibc=2.35
id=dev.samuelba.Otonari
installed=(
    usr/bin/otonari
    "usr/share/applications/$id.desktop"
    "usr/share/metainfo/$id.metainfo.xml"
    "usr/share/icons/hicolor/scalable/apps/$id.svg"
    "usr/share/icons/hicolor/symbolic/apps/$id-symbolic.svg"
    usr/share/doc/otonari/README.md
)

die() {
    printf 'check-packages: %s\n' "$*" >&2
    exit 1
}

trap 'die "stopped at line $LINENO"' ERR

for tool in dpkg-deb rpm rpm2cpio cpio objdump; do
    command -v "$tool" >/dev/null || die "needs $tool"
done
tarballs=("$dir"/otonari-*-linux.tar.gz)
debs=("$dir"/*.deb)
rpms=("$dir"/*.rpm)
[[ ${#tarballs[@]} -gt 0 && ${#debs[@]} -gt 0 && ${#rpms[@]} -gt 0 ]] ||
    die "$dir needs a tarball, a .deb and an .rpm"
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT

check_program() { # FILE
    [[ -x "$1" ]] || die "$1 is not a program"
    local newest
    newest="$(objdump -T "$1" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -Vu | tail -n 1)"
    [[ "$(printf '%s\n' "$newest" "$newest_glibc" | sort -V | tail -n 1)" == "$newest_glibc" ]] ||
        die "$1 needs glibc $newest, newer than $newest_glibc"
}

check_installed() { # DIR
    local file mode
    for file in "${installed[@]}"; do
        [[ -f "$1/$file" ]] || die "$1 has no $file"
        mode="$(stat -c %a "$1/$file")"
        [[ "$mode" == 644 || ("$file" == usr/bin/* && "$mode" == 755) ]] ||
            die "$1/$file has mode $mode"
    done
    check_program "$1/usr/bin/otonari"
}

for tarball in "${tarballs[@]}"; do
    name="$(basename "$tarball" .tar.gz)"
    tar -xzf "$tarball" -C "$work"
    for file in install.sh README.md LICENSE LICENSE-lucide.txt LICENSE-noto-sans.txt "packaging/$id.desktop"; do
        [[ -f "$work/$name/$file" ]] || die "$tarball has no $file"
    done
    check_program "$work/$name/otonari"
    echo "$tarball: ok"
done

for deb in "${debs[@]}"; do
    out="$work/$(basename "$deb")"
    dpkg-deb --raw-extract "$deb" "$out"
    check_installed "$out"
    [[ -z "$(dpkg-deb --fsys-tarfile "$deb" | tar -tvf - | awk '$2 != "root/root" && $2 != "0/0"')" ]] ||
        die "$deb has files that do not belong to root"
    grep -qE '^Depends:.*libc6.*libxkbcommon0' "$out/DEBIAN/control" ||
        die "$deb does not depend on libc6 and libxkbcommon0"
    echo "$deb: ok"
done

for rpm in "${rpms[@]}"; do
    out="$work/$(basename "$rpm")"
    mkdir "$out"
    # Ubuntu 22.04's rpm2cpio reports a failure although it unpacks everything: the checksums tell.
    (cd "$out" && { rpm2cpio "$rpm" || true; } | cpio --quiet -idm)
    (cd "$out" && rpm -qp --qf '[%{FILEDIGESTS}  .%{FILENAMES}\n]' "$rpm" | sha256sum --check --quiet) ||
        die "$rpm does not have the files it lists"
    check_installed "$out"
    [[ "$(rpm -qp --qf '[%{FILEUSERNAME}\n]' "$rpm" | sort -u)" == root ]] ||
        die "$rpm has files that do not belong to root"
    requires="$(rpm -qp --requires "$rpm")"
    grep -q '^libxkbcommon' <<<"$requires" || die "$rpm does not require libxkbcommon"
    grep -q '^libc\.so\.6' <<<"$requires" || die "$rpm does not require glibc"
    echo "$rpm: ok"
done

for sums in "$dir"/SHA256SUMS-*; do
    (cd "$dir" && sha256sum --check --strict --quiet "$sums") || die "$sums does not match"
done
