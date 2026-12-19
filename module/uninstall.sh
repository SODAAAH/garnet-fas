#!/system/bin/sh
# Garnet FAS — Clean Uninstaller (Restores Exact Captured Originals, Preserves User-Installed Manager)

MODDIR="${0%/*}"
DATA_DIR="/data/adb/garnet-fas"
JOURNAL_JSON="$DATA_DIR/run/recovery_journal.json"
BACKUP_JSON="$DATA_DIR/run/overrides_backup.json"
INTENTIONAL_STOP="$DATA_DIR/run/intentional_stop"
OWNED_FLAG="$DATA_DIR/manager_owned"
PKG="com.garnet.fas.manager"
BIN="$MODDIR/bin/garnet-fasd"

SUPERVISOR_PID_FILE="$DATA_DIR/run/supervisor.pid"

is_matching_pid() {
    _pid="$1"
    _needle="$2"
    [ -n "$_pid" ] || return 1
    case "$_pid" in
        *[!0-9]*) return 1 ;;
    esac
    [ -r "/proc/$_pid/cmdline" ] || return 1
    tr '\000' ' ' < "/proc/$_pid/cmdline" 2>/dev/null | grep -q "$_needle"
}

# 1. Request graceful shutdown: stop supervisor first (verified via cmdline) so it cannot respawn
echo "1" > "$INTENTIONAL_STOP" 2>/dev/null || true
if [ -f "$SUPERVISOR_PID_FILE" ]; then
    SUP_PID="$(cat "$SUPERVISOR_PID_FILE" 2>/dev/null)"
    if is_matching_pid "$SUP_PID" "service.sh"; then
        kill -TERM "$SUP_PID" 2>/dev/null
        WAIT=0
        while [ "$WAIT" -lt 6 ] && is_matching_pid "$SUP_PID" "service.sh"; do
            sleep 0.5
            WAIT=$((WAIT + 1))
        done
        if is_matching_pid "$SUP_PID" "service.sh"; then
            kill -KILL "$SUP_PID" 2>/dev/null
        fi
    fi
fi

if [ -f "$DATA_DIR/run/garnet-fasd.pid" ]; then
    PID="$(cat "$DATA_DIR/run/garnet-fasd.pid" 2>/dev/null)"
    if is_matching_pid "$PID" "garnet-fasd"; then
        kill -TERM "$PID" 2>/dev/null
        WAIT=0
        while [ "$WAIT" -lt 6 ] && is_matching_pid "$PID" "garnet-fasd"; do
            sleep 0.5
            WAIT=$((WAIT + 1))
        done
        if is_matching_pid "$PID" "garnet-fasd"; then
            kill -KILL "$PID" 2>/dev/null
        fi
    fi
fi

# 2. Recover two-phase journal and legacy overrides backup if present
if [ -x "$BIN" ] && { [ -f "$JOURNAL_JSON" ] || [ -f "$BACKUP_JSON" ]; }; then
    "$BIN" --restore-backup --journal-path "$JOURNAL_JSON" --backup-path "$BACKUP_JSON" 2>/dev/null
fi

# 3. Fallback awk parser for exact captured JSON key/value nodes if binary is absent or failed
if [ -f "$BACKUP_JSON" ]; then
    awk '{
        if (match($0, /"nodes":\{[^}]*\}/)) {
            s = substr($0, RSTART + 9, RLENGTH - 10);
            n = split(s, a, "\",\"");
            for (i = 1; i <= n; i++) {
                gsub(/^"|"$/, "", a[i]);
                p = index(a[i], "\":\"");
                if (p > 0) printf "%s\t%s\n", substr(a[i], 1, p - 1), substr(a[i], p + 3);
            }
        }
    }' "$BACKUP_JSON" | while IFS='	' read -r NODE_PATH ORIG_VAL; do
        if [ -n "$NODE_PATH" ] && [ -w "$NODE_PATH" ]; then
            printf '%s' "$ORIG_VAL" > "$NODE_PATH" 2>/dev/null
        fi
    done
    rm -f "$BACKUP_JSON"
fi

# 4. Uninstall Manager APK ONLY if the module ownership marker confirms this module originally installed it.
# PackageManager failure must never block runtime cleanup; preserve app/data if removal cannot be confirmed.
if [ -f "$OWNED_FLAG" ]; then
    PM_READY=0
    TRY=0
    while [ "$TRY" -lt 5 ]; do
        if pm path android >/dev/null 2>&1; then
            PM_READY=1
            break
        fi
        sleep 1
        TRY=$((TRY + 1))
    done
    if [ "$PM_READY" -eq 1 ] && pm path "$PKG" >/dev/null 2>&1; then
        pm uninstall "$PKG" >/dev/null 2>&1 || true
    fi
fi

# 5. Clean sandboxed token & runtime files
rm -f /data/data/com.garnet.fas.manager/files/ipc.token 2>/dev/null
rm -rf "$DATA_DIR"
exit 0
