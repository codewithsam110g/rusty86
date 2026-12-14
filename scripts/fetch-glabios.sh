#!/bin/sh
# Fetch the GLaBIOS ROM image into roms/.
#
# GLaBIOS is an open-source BIOS for 8088 PCs and clones, released under the
# GPLv3. It is not part of this repository; this script downloads a pinned
# release and checks it.
#
# Usage: scripts/fetch-glabios.sh
set -eu

VERSION=0.4.2
FILE=GLABIOS_${VERSION}_8T.ROM
URL=https://github.com/640-KB/GLaBIOS/releases/download/v$VERSION/$FILE
SHA256=0e6a700022093c5b56640d2c07bc558992ca098fac0301c128308b98385daa95

root=$(cd "$(dirname "$0")/.." && pwd)
dest="$root/roms"
mkdir -p "$dest"

curl -fsSL -o "$dest/$FILE.part" "$URL"
echo "$SHA256  $dest/$FILE.part" | sha256sum -c --quiet -
mv "$dest/$FILE.part" "$dest/$FILE"

echo "GLaBIOS $VERSION is in $dest/$FILE"
