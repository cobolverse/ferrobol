#!/usr/bin/env bash
# Copy the cobfront COBOL front end (https://github.com/iladin/cobfront) into
# vendor/cobfront, the path dependency ferrobol builds its parser from.
#
# cargo can't take cobfront as a git dependency: cobfront is a SHA-256
# repository, and cargo's git fetch rejects it ("unknown remote object format
# 'sha256'"), with or without net.git-fetch-with-cli. So the library sources are
# vendored, and vendor/cobfront/COMMIT records which commit they came from.
#
#   scripts/sync-cobfront.sh ../cobfront     # a cobfront checkout
set -euo pipefail
src=${1:?usage: scripts/sync-cobfront.sh PATH-TO-COBFRONT-CHECKOUT}
cd "$(dirname "$0")/.."
dst=vendor/cobfront
rm -rf "$dst/src"
mkdir -p "$dst/src"
# the library only: the CLI (src/main.rs) needs serde_json, which ferrobol doesn't
for f in "$src"/src/*.rs; do
  [ "$(basename "$f")" = main.rs ] || cp "$f" "$dst/src/"
done
cp "$src/LICENSE" "$dst/LICENSE"
git -C "$src" rev-parse HEAD > "$dst/COMMIT"
echo "vendored cobfront $(cat "$dst/COMMIT") into $dst"
