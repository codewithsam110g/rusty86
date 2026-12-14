#!/bin/sh
# Fetch the FreeDOS 1.3 boot floppy into disks/.
#
# FreeDOS is a free DOS for PCs, released under the GPL and other free
# licences. It is not part of this repository; this script downloads the
# official floppy edition, checks it against the checksum FreeDOS lists,
# and keeps the 720 KB boot disk.
#
# Usage: scripts/fetch-freedos.sh
set -eu

ZIP=FD13-FloppyEdition.zip
URL=https://www.ibiblio.org/pub/micro/pc-stuff/freedos/files/distributions/1.3/official/$ZIP
SHA256=75a4e11a7fce6f124e20927b3022b4b715a2a3f7324c5f5bfea42d90d80eb072
DISK=720k/x86BOOT.img
OUT=freedos-1.3-720k.img

root=$(cd "$(dirname "$0")/.." && pwd)
dest="$root/disks"
mkdir -p "$dest"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

curl -fsSL -o "$tmp/$ZIP" "$URL"
echo "$SHA256  $tmp/$ZIP" | sha256sum -c --quiet -
unzip -q -o "$tmp/$ZIP" "$DISK" -d "$tmp"
mv "$tmp/$DISK" "$dest/$OUT"

echo "The FreeDOS 1.3 boot floppy is in $dest/$OUT"
