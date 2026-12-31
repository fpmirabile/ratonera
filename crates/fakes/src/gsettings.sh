#!/bin/sh
# Stands for the program of glib, with the folder above its own as all that it knows: a folder for each
# schema, with one file for each key in `now` and `default`. Notes every call in `calls` when it is done.
# - While `deaf` exists it says that all went well and changes nothing, as the real one without dconf.
# - While `slow` exists it hands its change over, to `late`, and ends before it has an answer.
# - While the pipe `gate` exists it waits there first.
# - A file in `policy` is the default of an administrator, which only a reset finds.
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
schema="$root/schemas/$2"
[ -d "$schema" ] || exit 1
case $1 in
list-recursively)
    for file in "$schema/$values"/*; do
        read -r value < "$file"
        printf '%s %s %s\n' "$2" "${file##*/}" "$value"
    done
    exit ;;
get)
    [ -f "$schema/$values/$3" ] || exit 1
    read -r value < "$schema/$values/$3"
    printf '%s\n' "$value"
    exit ;;
set) value=$4 ;;
reset)
    from=default
    [ -f "$schema/policy/$3" ] && from=policy
    read -r value < "$schema/$from/$3" ;;
*) exit 2 ;;
esac
[ "$values" = now ] || exit 3
[ -f "$schema/now/$3" ] || exit 1
[ -e "$root/deaf" ] && exit
if [ -e "$root/slow" ]; then
    printf '%s %s %s\n' "$2" "$3" "$value" >> "$root/late"
    printf '%s\n' "$call" >> "$root/calls"
    kill -9 $$
fi
read -r old < "$schema/now/$3"
[ "$old" = "$value" ] && exit
printf '%s\n' "$value" > "$schema/now/$3"
# Also for reading, so that it never waits for a reader.
printf '%s %s\n' "$2" "$3" 1<> "$root/changed"
