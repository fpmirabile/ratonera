#!/bin/sh
# Builds the .pkg.tar.zst, .deb, .rpm and .tar.gz into dist/. Needs cargo, jq and nfpm.
# Their names have no version, because README.md names them. It is inside each package.
set -eu
cd "$(dirname "$0")/.."
VERSION=${1:-$(cargo metadata --locked --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "ratonera-cli").version')}
machine=$(uname -m)
case $machine in
  x86_64) ARCH=amd64 ;;
  aarch64) ARCH=arm64 ;;
  *) echo "No packages for $machine" >&2; exit 1 ;;
esac
target=$(realpath -m "${CARGO_TARGET_DIR:-target}")
STAGE=$target/stage
export VERSION ARCH STAGE

cargo build --release --locked -p ratonera-cli --features real-mice
cargo build --profile window --locked -p ratonera-ui
# The oldest system the programs run on, taken from the programs themselves.
GLIBC=$(objdump -T "$target/release/ratonera" "$target/window/ratonera-ui" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -Vu | tail -1)
export GLIBC

rm -rf "$STAGE" dist
mkdir -p dist
./packaging/third-party-licenses.sh >"$target/THIRD-PARTY-LICENSES"
CARGO_TARGET_DIR=$target ./packaging/install.sh --destdir "$STAGE" --prefix /usr
# Whole seconds: nfpm rounds parts of one differently in the list and in the archive of the package for
# pacman, which then calls the files altered.
SOURCE_DATE_EPOCH=$(date +%s) # for the links, which nfpm makes itself
export SOURCE_DATE_EPOCH
find "$STAGE" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
size=$(find "$STAGE" -type f -printf '%s\n' | awk '{n += $1} END {print n}')
pack() { nfpm package --config packaging/nfpm.yaml --packager "$1" --target "dist/ratonera-$2"; }
pack archlinux "$machine.pkg.tar.zst"
pack deb "$ARCH.deb"
pack rpm "$machine.rpm"

folder=$target/ratonera
rm -rf "$folder"
mkdir -p "$folder/packaging"
cp "$target/release/ratonera" "$target/window/ratonera-ui" "$target/THIRD-PARTY-LICENSES" packaging/install.sh README.md CHANGELOG.md CREDITS.md LICENSE "$folder/"
cp -r packaging/udev packaging/modules-load.d packaging/systemd packaging/dbus packaging/autostart packaging/applications packaging/icons packaging/reload-rules.sh packaging/give-permission.sh "$folder/packaging/"
tar -C "$target" --owner=0 --group=0 --sort=name -czf "dist/ratonera-$machine.tar.gz" ratonera
rm -rf "$folder" "$STAGE"
echo "Installed size, without what the system rounds up: $size bytes"
echo "Runs on glibc $GLIBC or newer:"
ls -l dist
