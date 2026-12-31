#!/bin/sh
# Installs Ratonera, or stages it for a package. The only list of installed files is here.
#   sudo ./install.sh              install under /usr/local
#   sudo ./install.sh --uninstall  remove exactly that
#   install.sh --destdir DIR --prefix /usr    used by the packages
set -eu

prefix=/usr/local destdir='' action=install
while [ $# -gt 0 ]; do
  case $1 in
    --prefix) prefix=${2:?--prefix needs a folder}; shift 2 ;;
    --destdir) destdir=${2:?--destdir needs a folder}; shift 2 ;;
    --uninstall) action=uninstall; shift ;;
    -h|--help) sed -n '2,5s/^# \{0,1\}//p' "$0"; exit 0 ;;
    *) echo "Unknown option: $1" >&2; exit 2 ;;
  esac
done

prefix=${prefix%/} destdir=${destdir%/}
for folder in "$prefix" "${destdir:-/}"; do
  case $folder in
    /*) ;;
    *) echo "A folder has to begin with /, and \"$folder\" does not." >&2; exit 2 ;;
  esac
done

here=$(cd "$(dirname "$0")" && pwd)
if [ -f "$here/ratonera" ]; then       # unpacked release
  root=$here bin=$here window=$here notices=$here
else                                   # source tree, after cargo build --release
  root=$(dirname "$here") notices=${CARGO_TARGET_DIR:-$(dirname "$here")/target}
  bin=$notices/release window=$notices/window
fi
# Files that the system reads belong in /etc unless a package owns them.
if [ "$prefix" = /usr ]; then
  rules=/usr/lib/udev/rules.d modules=/usr/lib/modules-load.d
else
  rules=/etc/udev/rules.d modules=/etc/modules-load.d
fi
# The only place where every desktop looks, whatever the prefix. So the file has a name of its own
# there: the one of a package may be beside it.
of_package=/etc/xdg/autostart/io.github.ratonera.service.desktop
autostart=$of_package
[ "$prefix" = /usr ] || autostart=/etc/xdg/autostart/io.github.ratonera.local.desktop
doc=$prefix/share/doc/ratonera
licence=$prefix/share/licenses/ratonera
units=$prefix/lib/systemd/user
services=$prefix/share/dbus-1/services
helpers=$prefix/lib/ratonera
applications=$prefix/share/applications
icons=$prefix/share/icons/hicolor
# The folders that were not there before us, the inner ones first. A package has no need of it.
folders=$helpers/folders

note_folders() { # a folder that is about to be made
  new=$1
  while [ -n "$new" ] && ! [ -d "$new" ]; do
    echo "$new" >>"$noted"
    new=${new%/*}
  done
}

put() { # mode source destination
  if [ "$action" = install ]; then
    [ -n "$destdir" ] || note_folders "${3%/*}"
    install -Dm"$1" "$2" "$destdir$3"
  else
    rm -f "$destdir$3"
  fi
}

put_with_path() { # source destination: a file that names the programs in /usr/bin
  put 644 "$1" "$2"
  if [ "$action" = install ] && [ "$prefix" != /usr ]; then
    sed -i "s|/usr/bin/|$prefix/bin/|g" "$destdir$2"
  fi
}

if [ -z "$destdir" ] && [ "$(id -u)" -ne 0 ]; then
  echo "Please run it with sudo: it adds a rule that gives you access to your mouse." >&2
  exit 1
fi
if [ "$action" = install ] && ! [ -f "$bin/ratonera" ]; then
  echo "No program in $bin. Build it first: cargo build --release --locked -p ratonera-cli --features real-mice" >&2
  exit 1
fi

if [ "$action" = install ] && [ -z "$destdir" ]; then
  noted=$(mktemp)
  trap 'rm -f "$noted"' EXIT
fi

put 755 "$bin/ratonera" "$prefix/bin/ratonera"
# The service is the same file, which looks at the name it is called by.
rm -f "$destdir$prefix/bin/ratonerad"
[ "$action" = uninstall ] || ln -s ratonera "$destdir$prefix/bin/ratonerad"
# A package has the window. Who builds for himself may leave it out: it takes some minutes.
if [ "$action" = uninstall ] || [ -n "$destdir" ] || [ -f "$window/ratonera-ui" ]; then
  put 755 "$window/ratonera-ui" "$prefix/bin/ratonera-ui"
  put 755 "$root/packaging/give-permission.sh" "$helpers/give-permission"
  put_with_path "$root/packaging/applications/io.github.ratonera.desktop" "$applications/io.github.ratonera.desktop"
  put 644 "$root/packaging/icons/io.github.ratonera.svg" "$icons/scalable/apps/io.github.ratonera.svg"
else
  echo "Without the window. To have it: cargo build --profile window --locked -p ratonera-ui" >&2
fi
put 644 "$root/packaging/icons/io.github.ratonera-symbolic.svg" "$icons/symbolic/apps/io.github.ratonera-symbolic.svg"
put_with_path "$root/packaging/systemd/ratonerad.service" "$units/ratonerad.service"
put 644 "$root/packaging/autostart/io.github.ratonera.service.desktop" "$autostart"
if [ "$action" = install ] && [ "$autostart" != "$of_package" ]; then
  # With both, only that of the package starts the service.
  sed -i "s|sh -c \"|sh -c \"test ! -e $of_package \&\& |" "$destdir$autostart"
fi
put_with_path "$root/packaging/dbus/io.github.ratonera.service" "$services/io.github.ratonera.service"
put 755 "$root/packaging/reload-rules.sh" "$helpers/reload-rules"
put 644 "$root/packaging/udev/70-ratonera.rules" "$rules/70-ratonera.rules"
put 644 "$root/packaging/modules-load.d/ratonera.conf" "$modules/ratonera.conf"
put 644 "$root/README.md" "$doc/README.md"
put 644 "$root/CHANGELOG.md" "$doc/CHANGELOG.md"
put 644 "$root/CREDITS.md" "$doc/CREDITS.md"
put 644 "$root/LICENSE" "$licence/LICENSE"
# Whoever hands the program on must include it. Who builds it for himself need not.
if [ "$action" = uninstall ] || [ -n "$destdir" ] || [ -f "$notices/THIRD-PARTY-LICENSES" ]; then
  put 644 "$notices/THIRD-PARTY-LICENSES" "$licence/THIRD-PARTY-LICENSES"
fi

[ -z "$destdir" ] || exit 0
if [ "$action" = install ]; then
  # Those of an earlier installation stay in the list.
  [ ! -f "$folders" ] || cat "$folders" >>"$noted"
  awk '!seen[$0]++ {print length, $0}' "$noted" | sort -rn | cut -d' ' -f2- >"$folders.new"
  mv "$folders.new" "$folders"
else
  made=$(cat "$folders" 2>/dev/null || true)
  rm -f "$folders"
  # Only empty ones go. Whatever somebody else has put there keeps its folder.
  printf '%s\n' "$doc" "$licence" "$helpers" "$made" | while IFS= read -r folder; do
    [ -z "$folder" ] || rmdir "$folder" 2>/dev/null || true
  done
fi
"$root/packaging/reload-rules.sh"
if [ "$action" = install ]; then
  echo "Installed. If your mouse is not found, unplug its receiver and plug it in again."
  [ ! -f "$window/ratonera-ui" ] || echo "Ratonera is among your apps now."
  echo "If its service cannot be started right away, log out and in again once."
else
  echo "Removed. Your settings, if any, stay in ~/.config/ratonera, and older ones in ~/.local/state/ratonera."
  echo "If the service still runs, this ends it and puts the mouse back: systemctl --user disable --now ratonerad"
fi
