#!/bin/sh
# Installs what is in dist/ on clean systems, all at once, runs it, and removes it, with the commands
# that README.md tells people to type. Needs podman or docker.
#   packaging/test.sh            all systems
#   packaging/test.sh fedora:45  one of them
# shellcheck disable=SC2016 # expressions are expanded inside the container
set -eu
cd "$(dirname "$0")/.."
engine=$(command -v podman || command -v docker)
logs=$(mktemp -d) web=
trap 'rm -rf "$logs"; [ -z "$web" ] || "$engine" kill "$web" >/dev/null' EXIT
# In place of GitHub, for all the others, which share its network.
web=$("$engine" run -d --rm --security-opt label=disable -v "$PWD/dist:/www:ro" docker.io/library/busybox httpd -f -p 80 -h /www)
case $(uname -m) in
  aarch64) ours='s/x86_64/aarch64/g; s/amd64/arm64/g' ;;
  *) ours= ;;
esac
from_readme() { # part of a command: the block of commands in which it is
  awk -v file="$1" '/^```/ {if (is_in && index(block, file)) printf "%s", block; is_in = !is_in; block = ""; next} is_in {block = block $0 "\n"}' README.md |
    sed "s|https://github.com/[^ ]*/releases/download/[^/ ]*/|http://localhost/|; $ours"
}
# As a person does it, who says yes to every question. "sudo" does nothing here, because we are root,
# except that zypper reads answers only from a terminal: with its option it takes "yes" by itself.
typed='mkdir -p /tmp/bin; export PATH="/tmp/bin:$PATH"
  printf "%s\n" "#!/bin/sh" "[ \"\$1\" != zypper ] || { shift; set -- zypper --non-interactive \"\$@\"; }" "exec \"\$@\"" >/tmp/bin/sudo
  chmod +x /tmp/bin/sudo
  typed() { echo "$1"; echo "$1" >/tmp/typed; yes | sh -e /tmp/typed; }; cd /tmp; typed "$INSTALL"'
# "--release" opens no mouse, because nothing is owed to one here. One command after the other: with
# && the shell would go on after all but the last.
works='ratonera --version; ratonerad --release; test -f /usr/lib/udev/rules.d/70-ratonera.rules
  grep -qx "ExecStart=/usr/bin/ratonerad" /usr/lib/systemd/user/ratonerad.service
  test -f /usr/share/dbus-1/services/io.github.ratonera.service
  test -f /etc/xdg/autostart/io.github.ratonera.service.desktop
  test -x /usr/lib/ratonera/give-permission; test -f /usr/share/applications/io.github.ratonera.desktop
  ratonera-ui 2>&1 | grep -qi "display\|wayland\|backend"'
# On a screen that nobody sees, with what the package has brought and the few libraries that Xvfb needs
# itself: one that is missing ends the window at once. Each system has its own number for the
# screen, because X servers meet in the network, which all of them share.
opens='Xvfb $SCREEN >/dev/null 2>&1 & sleep 5; code=0; DISPLAY=$SCREEN timeout 5 ratonera-ui || code=$?; test $code = 124'
gone='! test -e /usr/bin/ratonera && ! test -e /usr/bin/ratonerad && ! test -e /usr/bin/ratonera-ui && ! test -e /usr/lib/ratonera && ! test -e /usr/lib/udev/rules.d/70-ratonera.rules &&
  ! test -e /etc/xdg/autostart/io.github.ratonera.service.desktop && ! test -e /usr/lib/systemd/user/ratonerad.service && ! test -e /usr/share/dbus-1/services/io.github.ratonera.service'

try() { # image part-of-the-command commands
  case $1 in */*) image=docker.io/$1 ;; *) image=docker.io/library/$1 ;; esac
  install=$(from_readme "$2")
  [ -n "$install" ] || { echo "README.md has no command with $2"; return 1; }
  "$engine" run --rm --security-opt label=disable --network "container:$web" -e INSTALL="$install" -e SCREEN=":$n" "$image" sh -ec "$3"
}
recipe() {
  case $1 in
    archlinux*) try "$1" .pkg.tar.zst "pacman -Syu --noconfirm >/dev/null; $typed; $works; pacman -S --noconfirm xorg-server-xvfb >/dev/null; $opens; typed 'sudo pacman -R ratonera'; $gone" ;;
    # The image knows no time zone, and would ask for it.
    debian*|ubuntu*) try "$1" .deb "export DEBIAN_FRONTEND=noninteractive; apt-get update -qq; apt-get install -y -qq curl; $typed; $works; apt-get install -y -qq xvfb; $opens; typed 'sudo apt remove ratonera'; $gone" ;;
    fedora*) try "$1" "dnf install" "$typed; $works; dnf install -y -q xorg-x11-server-Xvfb; $opens; typed 'sudo dnf remove ratonera'; $gone" ;;
    # The image, unlike an installed system, leaves out what a package recommends.
    opensuse*) try "$1" "zypper install" "rm /usr/etc/zypp/zypp.conf.d/50-no-recommends.conf; $typed; $works; zypper --non-interactive install xorg-x11-server-Xvfb >/dev/null; $opens; typed 'sudo zypper remove ratonera'; $gone" ;;
    # One folder was there before, and somebody else puts a file into another one: both have to stay.
    script) try debian:12 .tar.gz "apt-get update -qq; apt-get install -y -qq curl; mkdir -p /usr/local/share/applications; find /usr/local /etc -type d | sort >/tmp/before; $typed"'
      ratonera --version; ratonerad --release
      grep -qx "ExecStart=/usr/local/bin/ratonerad" /usr/local/lib/systemd/user/ratonerad.service
      test -f /etc/udev/rules.d/70-ratonera.rules; test -f /etc/xdg/autostart/io.github.ratonera.local.desktop
      cd ratonera; ./install.sh; touch /usr/local/share/dbus-1/theirs; typed "sudo ./install.sh --uninstall"
      rm /usr/local/share/dbus-1/theirs; rmdir /usr/local/share/dbus-1
      find /usr/local /etc -type d | sort | cmp - /tmp/before
      for wrong in "--prefix here" "--uninstall --prefix here" "--destdir here" "--prefix ../here"; do
        ! timeout 5 ./install.sh $wrong >/tmp/said 2>&1; grep -q "begin with /" /tmp/said
      done
      test -z "$(find / -xdev -path /tmp -prune -o -name "*ratonera*" -print)"' ;;
    # Somebody has built it by hand, and then takes the package, or the other way round. Neither may
    # touch a file of the other, and only one of them starts the service.
    both) try debian:12 .tar.gz "export DEBIAN_FRONTEND=noninteractive; apt-get update -qq; apt-get install -y -qq curl; curl -sSo /tmp/r.deb http://localhost/ratonera-\$(dpkg --print-architecture).deb; apt-get install -y -qq /tmp/r.deb; dpkg -L ratonera | sort >/tmp/package
      $typed"'
      for file in $(find /etc /usr/local -name "*ratonera*" -type f); do case $file in
        /usr/local/*|/etc/xdg/autostart/io.github.ratonera.service.desktop) ;;
        *) ! grep -qx "$file" /tmp/package || { echo "both have $file"; exit 1; } ;;
      esac; done
      printf "#!/bin/sh\ncase \$* in *is-active*) exit 1 ;; *restart*) echo restart >>/tmp/started ;; esac\n" >/tmp/bin/systemctl; chmod +x /tmp/bin/systemctl
      start() { : >/tmp/started; for file in /etc/xdg/autostart/*ratonera*; do sed -n "s/^Exec=//p" "$file" >/tmp/exec; sh /tmp/exec || true; done; wc -l </tmp/started; }
      test "$(start)" = 1
      cd ratonera; typed "sudo ./install.sh --uninstall"; dpkg --verify ratonera >/tmp/broken; cat /tmp/broken; test ! -s /tmp/broken; test "$(start)" = 1
      ./install.sh; apt-get remove -y -qq ratonera; test "$(start)" = 1; test -x /usr/local/bin/ratonera' ;;
    *) echo "No recipe for $1"; return 1 ;;
  esac
}

[ $# -gt 0 ] || set -- archlinux:latest debian:12 debian:13 ubuntu:22.04 ubuntu:24.04 ubuntu:26.04 fedora:45 opensuse/tumbleweed
set -- "$@" script both
n=0 jobs=
for system in "$@"; do
  n=$((n + 1))
  recipe "$system" >"$logs/$n" 2>&1 &
  jobs="$jobs $!"
done
n=0 failed=0
for job in $jobs; do
  n=$((n + 1)); eval "system=\${$n}"
  if wait "$job"; then
    echo "ok      $system"
  else
    failed=1; echo "FAILED  $system"; tail -30 "$logs/$n"
  fi
done
exit $failed
