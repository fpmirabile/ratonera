#!/bin/sh
# Stops a release whose version is not the same everywhere, or without the badge of Slint.
#   check-release.sh v0.6.0        before anything is built
#   check-release.sh v0.6.0 dist   also: is every file there that README.md sends people to?
set -eu
cd "$(dirname "$0")/.."
version=${1#v}
fail=0
no() { echo "Not ready: $1" >&2; fail=1; }
grep -qx "version = \"$version\"" Cargo.toml || no "Cargo.toml has another version than $version"
grep -q "^pkgver=$version " packaging/arch/PKGBUILD || no "PKGBUILD has another version than $version"
grep -qE "^## \[?$version" CHANGELOG.md || no "CHANGELOG.md has no section for $version"
# What people copy from README.md. release-please writes the version there.
links=$(grep -o 'releases/download/[^ )]*' README.md | sort -u)
[ -n "$links" ] || no "README.md has no address of a file"
for link in $links; do
  file=${link##*/}
  [ "$link" = "releases/download/v$version/$file" ] || no "README.md sends people to $link and not to $version"
  # It names those for x86_64, and says that there are the same for ARM.
  arm=$(echo "$file" | sed 's/x86_64/aarch64/; s/amd64/arm64/')
  for each in "$file" "$arm"; do
    [ $# -lt 2 ] || [ -s "$2/$each" ] || no "$each, which README.md names, is not in $2"
  done
done
# The licence of Slint asks for it; see CREDITS.md.
for badge in $(grep -o 'docs/images/made-with-slint-[a-z]*\.svg' README.md) docs/images/made-with-slint-light.svg; do
  [ -s "$badge" ] || no "$badge, the badge of Slint, is missing"
done
for part in '<img src="docs/images/made-with-slint-light.svg"' 'href="https://slint.dev"'; do
  grep -qF "$part" README.md || no "README.md has no badge \"Made with Slint\" with its link"
done
exit $fail
