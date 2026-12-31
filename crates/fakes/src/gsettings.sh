#!/bin/sh
# Stands for the program of glib, with the folder above its own as all that it knows: `schema`, and
# one file for each key in `now` and `default`. Notes every call in `calls` when it is done.
# - While `deaf` exists it says that all went well and changes nothing, as the real one without dconf.
# - While `slow` exists it hands its change over, to `late`, and ends before it has an answer.
# - While the pipe `gate` exists it waits there first.
# - What changes goes to the pipe `changed`, for dconf's signal.
root=${0%/bin/*}
call=$*
values=now
if [ "$GSETTINGS_BACKEND" = memory ]; then
    # Only what the schema says.
    values=default
    call="memory $call"
fi
trap 'printf "%s\n" "$call" >> "$root/calls"' EXIT
[ -p "$root/gate" ] && read -r _ < "$root/gate"
read -r schema < "$root/schema"
[ "$2" = "$schema" ] || exit 1
case $1 in
list-recursively)
    for file in "$root/$values"/*; do
        read -r value < "$file"
        printf '%s %s %s\n' "$2" "${file##*/}" "$value"
    done
    exit ;;
set) value=$4 ;;
reset) read -r value < "$root/default/$3" ;;
*) exit 2 ;;
esac
[ "$values" = now ] || exit 3
[ -f "$root/now/$3" ] || exit 1
[ -e "$root/deaf" ] && exit
if [ -e "$root/slow" ]; then
    printf '%s %s\n' "$3" "$value" >> "$root/late"
    printf '%s\n' "$call" >> "$root/calls"
    kill -9 $$
fi
read -r old < "$root/now/$3"
[ "$old" = "$value" ] && exit
printf '%s\n' "$value" > "$root/now/$3"
# Also for reading, so that it never waits for a reader.
printf '%s\n' "$3" 1<> "$root/changed"
