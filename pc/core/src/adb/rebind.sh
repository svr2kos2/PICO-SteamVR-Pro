# XHI2 may also report "unbound" during startup. Only restart a service
# Android itself lists as crashed for this user. Keep the dump on-device.
set -f
case ":$(settings --user "$user" get secure enabled_accessibility_services):" in
    *":$component:"*|*":$pkg/.CrownService:"*) ;;
    *) echo PSVRP_GRANT; exit 0 ;;
esac
dump=$(dumpsys accessibility 2>/dev/null) || exit 1
current=0 block=0 crashed=0
while read -r line; do
    case "$line" in
        "currentUserId=$user") current=1 ;;
        "User state["*) block=0 ;;
        "attributes:{id=$user,"*) block=1 ;;
        "Binding services:"*|"Crashed services:"*)
            [ "$block" = 1 ] || continue
            IFS="{}, "
            entries=${line#*:}
            for item in $entries; do
                case "$item" in
                    "$component"|"$pkg/.CrownService")
                        case "$line" in
                            Binding*) echo PSVRP_NOT_STOPPED; exit 0 ;;
                            Crashed*) crashed=1 ;;
                        esac ;;
                esac
            done
            unset IFS ;;
    esac
done <<EOF
$dump
EOF
if [ "$current$crashed" != 11 ]; then echo PSVRP_NOT_STOPPED; exit 0; fi

# Finish the pair of writes on the headset even if USB or the session
# disconnects. Do not pass any list of the user's other services over ADB.
setsid /system/bin/sh -c '
set -f
user=$1 pkg=$2 component=$3 session=$4
read_list() { settings --user "$user" get secure enabled_accessibility_services; }
write_list() { settings --user "$user" put secure enabled_accessibility_services "$1"; }
valid() {
    case "$1" in
        *[!a-zA-Z0-9._:/\$-]*|:*|*:|*::*) return 1 ;;
    esac
}
old=$(read_list) && valid "$old" || exit 1
own="" rest=""
IFS=:
for item in $old; do
    case "$item" in
        "$component"|"$pkg/.CrownService")
            [ -z "$own" ] || exit 1
            own=$item ;;
        */*) rest=${rest:+$rest:}$item ;;
        *) exit 1 ;;
    esac
done
unset IFS
[ -n "$own" ] || exit 1
[ "$(am get-current-user)" = "$user" ] || exit 1
[ "$(cat "$session")" = "@nonce@" ] || exit 1
[ "$(cat "${session%/*}/psvrp-input-id")" = "@nonce@" ] || exit 1
[ "$(read_list)" = "$old" ] || exit 1
# A lost reply can follow a successful write. Always check for restoration.
write_list "$rest"
sleep 1
# Retain the original spelling/order when possible. If another selection
# changed, merge our own grant into the latest list, never replay a stale one.
for delay in 0 .2 .5; do
    sleep "$delay"
    now=$(read_list) && valid "$now" || continue
    case ":$now:" in *":$component:"*|*":$pkg/.CrownService:"*) exit 0 ;; esac
    next=$old
    if [ "$now" != "$rest" ]; then
        case "$now" in
            null|"") next=$own ;;
            */*) next="$now:$own" ;;
            *) continue ;;
        esac
    fi
    [ "$(read_list)" = "$now" ] && write_list "$next" && exit 0
done
exit 1
' psvrp-rebind "$user" "$pkg" "$component" "$session" </dev/null >/dev/null 2>&1 &
echo PSVRP_REBIND
