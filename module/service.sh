#!/system/bin/sh
# Garnet FAS v4.1.0 — Late Start Service Script & Same-Boot Crash Supervisor (KernelSU Next)

MODDIR="${0%/*}"
DATA_DIR="/data/adb/garnet-fas"
RUN_DIR="$DATA_DIR/run"
BIN="$MODDIR/bin/garnet-fasd"
CFG="$DATA_DIR/config/garnet-fas.toml"
GAMES="$DATA_DIR/config/games.toml"
LOG_DIR="$DATA_DIR/diagnostics"
PKG="com.garnet.fas.manager"
APK_PATH="$MODDIR/apk/GarnetFASManager.apk"
OWNED_FLAG="$DATA_DIR/manager_owned"
PENDING_FLAG="$RUN_DIR/manager_install_pending"
STATUS_FILE="$RUN_DIR/manager_install_status"
INTENTIONAL_STOP="$RUN_DIR/intentional_stop"
ERROR_SAFE_FLAG="$RUN_DIR/error_safe_mode"
JOURNAL_PATH="$RUN_DIR/recovery_journal.json"
LEGACY_BACKUP="$RUN_DIR/overrides_backup.json"
SUPERVISOR_PID_FILE="$RUN_DIR/supervisor.pid"
SUPERVISOR_LOCK_DIR="$RUN_DIR/supervisor.lock"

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

# Wait for full Android boot completion
until [ "$(getprop sys.boot_completed)" = "1" ]; do
    sleep 2
done

# Reset anti-bootloop counter once boot succeeds
echo "BOOTCOUNT=0" > "$MODDIR/bootcount.sh"

# Verify target device (garnet / 23122PCD1G)
DEVICE="$(getprop ro.product.device)"
MODEL="$(getprop ro.product.model)"
if [ "$DEVICE" != "garnet" ] && [ "$MODEL" != "23122PCD1G" ]; then
    sed -i "s/^description=.*/description=[Paused] Unsupported device ($DEVICE \/ $MODEL); expected garnet./" "$MODDIR/module.prop"
    exit 0
fi

mkdir -p "$DATA_DIR/config" "$RUN_DIR" "$LOG_DIR/sessions"

# Install/update bundled Manager APK as a regular data app if needed
ensure_manager_apk() {
    [ ! -f "$APK_PATH" ] && return 0
    BUNDLED_VC="$(sed -n 's/^versionCode=\([0-9][0-9]*\).*/\1/p' "$MODDIR/module.prop" | head -n 1)"
    [ -z "$BUNDLED_VC" ] && return 0

    if [ -f "$STATUS_FILE" ]; then
        PREV_STATUS="$(cat "$STATUS_FILE" 2>/dev/null)"
        case "$PREV_STATUS" in
            "permanent_error:${BUNDLED_VC}:"*)
                return 0
                ;;
        esac
    fi

    PM_READY=0
    TRY=0
    while [ "$TRY" -lt 15 ]; do
        if pm path android >/dev/null 2>&1; then
            PM_READY=1
            break
        fi
        sleep 2
        TRY=$((TRY + 1))
    done
    if [ "$PM_READY" -ne 1 ]; then
        echo "1" > "$PENDING_FLAG"
        echo "pending:$BUNDLED_VC:pm_timeout" > "$STATUS_FILE"
        return 0
    fi

    PRE_INSTALLED=0
    INSTALLED_VC=0
    if pm path "$PKG" >/dev/null 2>&1; then
        PRE_INSTALLED=1
        INSTALLED_VC="$(dumpsys package "$PKG" 2>/dev/null | sed -n 's/.*versionCode=\([0-9][0-9]*\).*/\1/p' | head -n 1)"
        [ -z "$INSTALLED_VC" ] && INSTALLED_VC=0
    fi

    if [ "$PRE_INSTALLED" -eq 1 ] && [ "$INSTALLED_VC" -gt "$BUNDLED_VC" ]; then
        rm -f "$PENDING_FLAG"
        echo "skipped_newer:$INSTALLED_VC" > "$STATUS_FILE"
        return 0
    fi
    if [ "$PRE_INSTALLED" -eq 1 ] && [ "$INSTALLED_VC" -eq "$BUNDLED_VC" ]; then
        rm -f "$PENDING_FLAG"
        echo "up_to_date:$BUNDLED_VC" > "$STATUS_FILE"
        return 0
    fi

    INSTALL_OUT="$(pm install -r "$APK_PATH" 2>&1)"
    INSTALL_RC=$?
    if [ "$INSTALL_RC" -eq 0 ] && printf '%s\n' "$INSTALL_OUT" | grep -q "Success"; then
        rm -f "$PENDING_FLAG"
        if [ "$PRE_INSTALLED" -eq 0 ]; then
            echo "1" > "$OWNED_FLAG"
            echo "installed:$BUNDLED_VC" > "$STATUS_FILE"
        else
            echo "updated:$BUNDLED_VC" > "$STATUS_FILE"
        fi
    elif printf '%s\n' "$INSTALL_OUT" | grep -Eq "UPDATE_INCOMPATIBLE|SIGNATURE|PARSE_FAILED|OLDER_SDK|INVALID_APK|VERSION_DOWNGRADE|MISSING_SHARED_LIBRARY"; then
        rm -f "$PENDING_FLAG"
        echo "permanent_error:$BUNDLED_VC:$INSTALL_OUT" > "$STATUS_FILE"
    else
        echo "1" > "$PENDING_FLAG"
        echo "pending:$BUNDLED_VC:$INSTALL_OUT" > "$STATUS_FILE"
    fi
}

ensure_manager_apk

HAD_EXISTING_CFG=0
[ -f "$CFG" ] && HAD_EXISTING_CFG=1
HAD_EXISTING_GAMES=0
[ -f "$GAMES" ] && HAD_EXISTING_GAMES=1
[ ! -f "$CFG" ] && cp "$MODDIR/config/garnet-fas.toml" "$CFG"
[ ! -f "$GAMES" ] && cp "$MODDIR/config/games.toml" "$GAMES"

chmod 0755 "$DATA_DIR" "$RUN_DIR"
if [ ! -f "$BIN" ]; then
    echo "daemon_binary_missing" > "$ERROR_SAFE_FLAG"
    sed -i "s/^description=.*/description=[ErrorSafeMode] garnet-fasd binary missing; actuation halted./" "$MODDIR/module.prop"
    exit 1
fi
chmod 0755 "$BIN"

# Ensure single supervisor instance via atomic lock directory
if ! mkdir "$SUPERVISOR_LOCK_DIR" 2>/dev/null; then
    if [ -f "$SUPERVISOR_PID_FILE" ]; then
        EXISTING_SUP="$(cat "$SUPERVISOR_PID_FILE" 2>/dev/null)"
        if is_matching_pid "$EXISTING_SUP" "service.sh"; then
            exit 0
        fi
    fi
    rm -rf "$SUPERVISOR_LOCK_DIR"
    mkdir "$SUPERVISOR_LOCK_DIR" 2>/dev/null || exit 0
fi

# Stop any prior verified garnet-fasd instance cleanly with intentional_stop sentinel
if [ -f "$RUN_DIR/garnet-fasd.pid" ]; then
    OLD_PID="$(cat "$RUN_DIR/garnet-fasd.pid" 2>/dev/null)"
    if is_matching_pid "$OLD_PID" "garnet-fasd"; then
        echo "1" > "$INTENTIONAL_STOP"
        kill -TERM "$OLD_PID" 2>/dev/null
        WAIT_TRY=0
        while is_matching_pid "$OLD_PID" "garnet-fasd" && [ "$WAIT_TRY" -lt 5 ]; do
            sleep 1
            WAIT_TRY=$((WAIT_TRY + 1))
        done
        if is_matching_pid "$OLD_PID" "garnet-fasd"; then
            echo "prior_daemon_exit_timeout:$OLD_PID" > "$ERROR_SAFE_FLAG"
            rm -rf "$SUPERVISOR_LOCK_DIR"
            sed -i "s/^description=.*/description=[ErrorSafeMode] Prior daemon PID $OLD_PID did not exit; startup halted./" "$MODDIR/module.prop"
            exit 1
        fi
    fi
fi

# Run idempotent legacy config migration strictly AFTER prior daemon exit and BEFORE launch.
# Fail closed: never launch v4.1.0 with an unmigrated configuration if migration fails.
if [ "$HAD_EXISTING_CFG" -eq 1 ] || [ "$HAD_EXISTING_GAMES" -eq 1 ]; then
    if ! "$BIN" --merge-config \
        --config "$CFG" \
        --games "$GAMES" \
        --defaults-config "$MODDIR/config/garnet-fas.toml" \
        --defaults-games "$MODDIR/config/games.toml" >>"$LOG_DIR/recovery.log" 2>&1; then
        echo "config_migration_failed" > "$ERROR_SAFE_FLAG"
        rm -rf "$SUPERVISOR_LOCK_DIR"
        sed -i "s/^description=.*/description=[ErrorSafeMode] Config migration failed; daemon launch halted./" "$MODDIR/module.prop"
        exit 1
    fi
fi

# Run idempotent crash-consistent recovery before starting daemon on boot
if ! "$BIN" --restore-backup --journal-path "$JOURNAL_PATH" --backup-path "$LEGACY_BACKUP" >>"$LOG_DIR/recovery.log" 2>&1; then
    echo "boot_recovery_failed" > "$ERROR_SAFE_FLAG"
    rm -rf "$SUPERVISOR_LOCK_DIR"
    sed -i "s/^description=.*/description=[ErrorSafeMode] Boot journal recovery failed; actuation halted./" "$MODDIR/module.prop"
    exit 1
fi
rm -f "$ERROR_SAFE_FLAG"

# Same-boot crash supervisor with exponential backoff (2s -> 5s -> 15s -> 30s, halt after 5 crashes / 5 min)
supervise_daemon() {
    CRASH_COUNT=0
    WINDOW_START="$(date +%s)"
    BACKOFF=2
    DAEMON_PID=""

    trap '
        echo "1" > "$INTENTIONAL_STOP"
        if is_matching_pid "$DAEMON_PID" "garnet-fasd"; then
            kill -TERM "$DAEMON_PID" 2>/dev/null
            wait "$DAEMON_PID" 2>/dev/null
        fi
        rm -f "$INTENTIONAL_STOP" "$RUN_DIR/garnet-fasd.pid" "$SUPERVISOR_PID_FILE"
        rm -rf "$SUPERVISOR_LOCK_DIR"
        exit 0
    ' TERM INT

    while :; do
        # Clear any stale intentional_stop sentinel BEFORE launching each new daemon generation
        rm -f "$INTENTIONAL_STOP"

        "$BIN" --config "$CFG" --games "$GAMES" >>"$LOG_DIR/service_stdout.log" 2>&1 &
        DAEMON_PID=$!
        echo "$DAEMON_PID" > "$RUN_DIR/garnet-fasd.pid"
        sed -i "s/^description=.*/description=[Active PID $DAEMON_PID] Standalone crash-consistent AIO ADPF for garnet./" "$MODDIR/module.prop"

        wait "$DAEMON_PID"
        EXIT_RC=$?

        # Clean intentional exit (exit 0 or fresh intentional_stop sentinel created by this run)
        if [ "$EXIT_RC" -eq 0 ] || [ -f "$INTENTIONAL_STOP" ]; then
            rm -f "$INTENTIONAL_STOP" "$RUN_DIR/garnet-fasd.pid" "$SUPERVISOR_PID_FILE"
            rm -rf "$SUPERVISOR_LOCK_DIR"
            sed -i "s/^description=.*/description=[Stopped] Garnet FAS stopped cleanly./" "$MODDIR/module.prop"
            exit 0
        fi

        # Unexpected exit (SIGKILL / crash): immediately run crash-consistent recovery
        if ! "$BIN" --restore-backup --journal-path "$JOURNAL_PATH" --backup-path "$LEGACY_BACKUP" >>"$LOG_DIR/recovery.log" 2>&1; then
            echo "crash_recovery_failed:rc=$EXIT_RC" > "$ERROR_SAFE_FLAG"
            rm -f "$RUN_DIR/garnet-fasd.pid" "$SUPERVISOR_PID_FILE"
            rm -rf "$SUPERVISOR_LOCK_DIR"
            sed -i "s/^description=.*/description=[ErrorSafeMode] Crash recovery failed; restarts halted./" "$MODDIR/module.prop"
            exit 1
        fi

        NOW_S="$(date +%s)"
        ELAPSED=$((NOW_S - WINDOW_START))
        if [ "$ELAPSED" -gt 300 ]; then
            CRASH_COUNT=0
            WINDOW_START="$NOW_S"
            BACKOFF=2
        fi
        CRASH_COUNT=$((CRASH_COUNT + 1))

        if [ "$CRASH_COUNT" -ge 5 ]; then
            echo "crash_loop_halted:count=$CRASH_COUNT" > "$ERROR_SAFE_FLAG"
            rm -f "$RUN_DIR/garnet-fasd.pid" "$SUPERVISOR_PID_FILE"
            rm -rf "$SUPERVISOR_LOCK_DIR"
            sed -i "s/^description=.*/description=[ErrorSafeMode] Halted after $CRASH_COUNT crashes in 5 min./" "$MODDIR/module.prop"
            exit 1
        fi

        sleep "$BACKOFF"
        case "$BACKOFF" in
            2) BACKOFF=5 ;;
            5) BACKOFF=15 ;;
            *) BACKOFF=30 ;;
        esac
    done
}

supervise_daemon >/dev/null 2>&1 &
SUP_PID=$!
echo "$SUP_PID" > "$SUPERVISOR_PID_FILE"
exit 0
