#!/bin/sh
# Stands in for packaging/install.sh in the tests. TOLD is where it writes what it was told.
if [ -n "${REFUSE:-}" ]; then
    echo "Downloading." >&2
    echo "otonari install: the disk is full" >&2
    exit 1
fi
echo "$* $OTONARI_VERSION $OTONARI_SHA256" >"$TOLD"
