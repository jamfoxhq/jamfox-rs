#!/bin/sh
# Builds this version's reference and packs it as the built reference attached to its release:
# <directory>/reference.tar.gz, which holds the build's files at its root, plain files and folders
# only; and <directory>/reference.tar.gz.sha256 beside it, which `sha256sum -c` checks. It builds as
# ci.sh does, at this version's base, /rust/v<version>, the version Cargo.toml names. Run from
# anywhere. It needs Node 24, npm, GNU tar, gzip and sha256sum on PATH.
#
#   docs/pack.sh <directory>
set -eu
[ $# -eq 1 ] || { echo "usage: docs/pack.sh <directory>" >&2; exit 2; }
mkdir -p "$1"
out=$(cd "$1" && pwd)
cd "$(dirname "$0")"

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' ../Cargo.toml | head -1)
[ -n "$version" ] || { echo "Cargo.toml names no version" >&2; exit 1; }
npm ci --no-audit --no-fund
ASTRO_TELEMETRY_DISABLED=1 ./node_modules/.bin/astro build --base "/rust/v$version"

# Plain files and folders only, which is all a build is.
other=$(find dist -mindepth 1 ! -type f ! -type d)
[ -z "$other" ] || { echo "the build holds more than files and folders: $other" >&2; exit 1; }

# One build packs to the same bytes each time: its entries by name, with no owner, no times and no
# name in the gzip header.
list="$out/reference.list"
(cd dist && find . -mindepth 1 | sed 's|^\./||' | LC_ALL=C sort) >"$list"
tar --format=ustar --no-recursion --owner=0 --group=0 --numeric-owner --mtime=@0 \
  -C dist -cf - -T "$list" | gzip -n -9 >"$out/reference.tar.gz"
rm -f "$list"
cd "$out"
sha256sum reference.tar.gz >reference.tar.gz.sha256
sha256sum -c --quiet reference.tar.gz.sha256
echo "packed the reference of v$version, built at /rust/v$version, into $out"
