#!/bin/sh
# Prints the licence texts of every library and font inside the programs: their licences ask for it.
# A text that many share is printed once, below all their names. Slint offers several licences, and
# we take the royalty-free one (deny.toml).
set -eu
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cargo metadata --locked --format-version 1 --filter-platform "$(rustc --print host-tuple)" >"$work/metadata"
cargo tree --locked -p ratonera-cli -p ratonera-ui -e normal --prefix none -f '{p}' | awk '$2 ~ /^v/ && $3 !~ /^\(\// {print $1, substr($2, 2)}' | sort -u >"$work/libraries"

mkdir "$work/texts" "$work/names"
while read -r name version; do
  jq -r --arg n "$name" --arg v "$version" \
    '.packages[] | select(.name == $n and .version == $v) | [.license, .manifest_path] | @tsv' "$work/metadata" |
  while IFS="$(printf '\t')" read -r licence manifest; do
    place=$(dirname "$manifest")
    found=
    for file in "$place"/LICEN[CS]E* "$place"/COPYING* "$place"/COPYRIGHT* "$place"/LICENSES/*Royalty-free*; do
      [ -f "$file" ] || continue
      found=1
      text=$(sha256sum <"$file" | cut -d' ' -f1)
      cp "$file" "$work/texts/$text"
      echo "$name $version ($licence)" >>"$work/names/$text"
    done
    [ -n "$found" ] || echo "$name $version ($licence)" >>"$work/without"
  done
done <"$work/libraries"

for names in "$work"/names/*; do
  echo "================================================================"
  sort -u "$names"
  printf '\n'
  cat "$work/texts/$(basename "$names")"
  printf '\n\n'
done
echo "================================================================"
printf 'The font Noto Sans (OFL-1.1)\n\n'
cat crates/ui/assets/fonts/OFL.txt
if [ -f "$work/without" ]; then
  echo "================================================================"
  printf 'These libraries ship no licence file. The licences named here are above:\n\n'
  sort -u "$work/without"
fi
