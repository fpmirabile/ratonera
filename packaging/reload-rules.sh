#!/bin/sh
# Applies our device rule without a restart, or takes back the access that it gave once it is
# removed. Runs as root after installing and after removing. Must never make either fail: in a
# container or an image being built there is no udev, and the rule works from the next start.
rule=70-ratonera.rules
is_there=
for folder in /etc/udev/rules.d /usr/lib/udev/rules.d; do
  [ ! -f "$folder/$rule" ] || is_there=yes
done
[ -z "$is_there" ] || ! command -v modprobe >/dev/null || modprobe -q uinput 2>/dev/null
command -v udevadm >/dev/null && [ -S /run/udev/control ] || exit 0

# Those that a run left behind which was killed, see below. /run is empty after a start.
first=/run/udev/rules.d/00-ratonera-gone.rules
last=/run/udev/rules.d/99-ratonera-gone.rules
rm -f "$first" "$last"

look_again() { # options of udevadm trigger
  udevadm control --reload
  udevadm trigger "$@" --subsystem-match=misc --subsystem-match=input --subsystem-match=hidraw
}
if [ "$is_there" ]; then
  look_again --action=change
  exit 0
fi

# systemd looks at who may open a device only while a rule gives it the tag "uaccess", so nothing
# takes back what ours gave. The same part of systemd takes every access away from a device on a seat
# where nobody sits, which is what these rules say for a moment. What another rule still opens, such
# as those of Solaar and Steam, has the tag and is left alone.
# udev also remembers each tag that a device ever had, and now and then takes that for one of today:
# then the access would come back. So the first file forgets them, before the other rules tag anew.
nobody='ENV{ID_SEAT}="ratonera-nobody", RUN{builtin}+="uaccess"'
mkdir -p /run/udev/rules.d
# Back to their own seat, also if somebody interrupts us.
trap 'trap "" INT TERM HUP; rm -f "$first" "$last"; look_again --settle --action=online' EXIT
trap 'exit 0' INT TERM HUP # dash runs the line above only after an "exit"
cat >"$first" <<EOF
ACTION=="remove", GOTO="ratonera_forget_end"
KERNEL=="uinput", SUBSYSTEM=="misc", TAG="ratonera-gone"
SUBSYSTEM=="input", KERNEL=="event*", TAG="ratonera-gone"
SUBSYSTEM=="hidraw", ATTRS{idVendor}=="046d", TAG="ratonera-gone"
LABEL="ratonera_forget_end"
EOF
cat >"$last" <<EOF
ACTION=="remove", GOTO="ratonera_gone_end"
TAG=="uaccess|xaccess-*", GOTO="ratonera_gone_end"
KERNEL=="uinput", SUBSYSTEM=="misc", $nobody
SUBSYSTEM=="input", KERNEL=="event*", ENV{ID_INPUT_MOUSE}=="1", $nobody
SUBSYSTEM=="hidraw", ATTRS{idVendor}=="046d", $nobody
LABEL="ratonera_gone_end"
EOF
# Not "change": Xorg would take that for a mouse that was plugged in anew, on another seat.
look_again --settle --action=online
exit 0
