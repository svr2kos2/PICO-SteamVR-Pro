# Android /system/bin/sh. Called after matching the B3110 and the APK nonce.
# FD 8 serializes writes with cleanup. The helper holds FD 9 for exactly
# one stream. A private, boot-scoped snapshot also survives a helper crash.
umask 077
store=/data/local/tmp/psvrp-arm-v1
mkdir -p "$store" && cd "$store" || exit 1
exec 8>>edit.lock
exec 9>>session.lock
nonce=@nonce@
restore=@restore@
rollback='
    [ -f snapshot ] || exit 0
    boot=$(cat /proc/sys/kernel/random/boot_id) || exit 1
    {
        IFS= read -r saved && IFS= read -r can && IFS= read -r mask
    } <snapshot || exit 1
    if [ "$saved" = "$boot" ]; then
        for attempt in 1 2 3; do
            ok=1
            setprop debug.pxr.seg.mask.enable "$mask" || ok=0
            setprop debug.pxr.seg.mask.canopenbyapp "$can" || ok=0
            [ "$ok" = 1 ] && break
            sleep .05
        done
        [ "$ok" = 1 ] || exit 1
    fi
    rm snapshot && : >owner
'
tries=0
while :; do
    flock 8 8>&8 || exit 1
    [ "$(cat "$session" 2>/dev/null)" = "$nonce" ] || exit 1
    if flock -n 9 9>&9; then
        # Recover an interrupted cleanup before allowing another snapshot.
        /system/bin/sh -c "$rollback" || exit 1
        if [ "$restore" = 1 ]; then
            echo PSVRP_SENT
            exit 0
        fi
        pid=$(pidof dev.svr2k.psvrp.headset) || exit 1
        [ -d "/proc/$pid" ] || exit 1
        : >owner
        # Only the device takes a rollback snapshot. No property is used
        # here for verification or returned to the host. Keep the helper
        # independent of the USB/Wi-Fi transport that started this job.
        boot=$(cat /proc/sys/kernel/random/boot_id) || exit 1
        can=$(getprop debug.pxr.seg.mask.canopenbyapp) || exit 1
        mask=$(getprop debug.pxr.seg.mask.enable) || exit 1
        printf "%s\n" "$boot" "$can" "$mask" >pending || exit 1
        [ "$(wc -l <pending)" -eq 3 ] && mv pending snapshot || exit 1
        setsid /system/bin/sh -c '
            session=$1 nonce=$2 pid=$3
            exec 8>>edit.lock
            echo "$nonce" >owner || exit 1
            while [ -d "/proc/$pid" ] && [ -r "$session" ]; do
                current=""
                IFS= read -r current <"$session"
                [ "$current" = "$nonce" ] || break
                IFS= read -r current <owner || break
                [ "$current" = "$nonce" ] || break
                sleep .25
            done
            flock 8 8>&8 || exit 1
            /system/bin/sh -c "$4"
        ' psvrp-arm "$session" "$nonce" "$pid" "$rollback" </dev/null >/dev/null 2>&1 9>&9 &
        until [ "$(cat owner)" = "$nonce" ]; do
            tries=$((tries+1))
            [ "$tries" -lt 20 ] || exit 1
            sleep .025
        done
        break
    fi
    if [ "$restore" = 0 ] && [ "$(cat owner)" = "$nonce" ]; then
        break
    fi
    # Explicit stop or a fast reconnect. Let the old helper roll back
    # first, so a new stream never saves our temporary values as baseline.
    : >owner
    flock -u 8 8>&8 || exit 1
    tries=$((tries+1))
    [ "$tries" -lt 25 ] || exit 1
    sleep .025
done
[ "$(cat "$session" 2>/dev/null)" = "$nonce" ] || exit 1
