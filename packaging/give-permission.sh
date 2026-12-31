#!/bin/sh
# Installed as lib/ratonera/give-permission. The window runs it as root, after the system has asked
# for the password, when Linux does not let it open a mouse. It takes nothing from whoever calls it.
set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
if ! [ -f /usr/lib/udev/rules.d/70-ratonera.rules ] && ! [ -f /etc/udev/rules.d/70-ratonera.rules ]; then
  echo "The rule 70-ratonera.rules is missing. Install Ratonera again." >&2
  exit 1
fi
# It may be part of the kernel.
modprobe -q uinput || [ -e /dev/uinput ]
udevadm control --reload
# When this returns, the window can look again.
udevadm trigger --settle --subsystem-match=misc --subsystem-match=input --subsystem-match=hidraw --action=change
