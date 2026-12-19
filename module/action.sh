#!/system/bin/sh
# Garnet FAS — KernelSU Next Action Button (Safe Health Check / Restart)

MODDIR="${0%/*}"
DATA_DIR="/data/adb/garnet-fas"
PID_FILE="$DATA_DIR/run/garnet-fasd.pid"

if [ -f "$PID_FILE" ]; then
    PID="$(cat "$PID_FILE" 2>/dev/null)"
    if [ -n "$PID" ] && [ -d "/proc/$PID" ]; then
        echo "Garnet FAS is running (PID $PID)."
        "$MODDIR/bin/garnet-fasd" --check
        exit 0
    fi
fi

echo "Garnet FAS daemon not running; starting..."
sh "$MODDIR/service.sh"
