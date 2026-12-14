#!/bin/sh
# Fetch the SingleStepTests 8086 suite into tests/sst/8086.
#
# The suite is large (about 1 GB in full) and has its own licence, so it is
# not part of this repository. This script makes a sparse, shallow clone of a
# pinned commit holding only what the tests use.
#
# Usage: scripts/fetch-singlesteptests.sh [--full]
#   default  v2_minimal/core (used by `cargo test` and CI)
#   --full   also v2/core (used by `cargo test -- --ignored`)
set -eu

REPO=https://github.com/SingleStepTests/8086.git
COMMIT=26c3a7815e8837db75e066fb5ada4da5a003d625

root=$(cd "$(dirname "$0")/.." && pwd)
dest="$root/tests/sst/8086"

paths="/metadata.json /v2_minimal/core/"
if [ "${1:-}" = "--full" ]; then
    paths="$paths /v2/core/"
fi

if [ ! -d "$dest/.git" ]; then
    mkdir -p "$dest"
    git -C "$dest" init -q
    git -C "$dest" remote add origin "$REPO"
fi

git -C "$dest" sparse-checkout set --no-cone $paths
git -C "$dest" fetch -q --depth 1 --filter=blob:none origin "$COMMIT"
git -C "$dest" checkout -q FETCH_HEAD

echo "SingleStepTests 8086 at $COMMIT is in $dest"
