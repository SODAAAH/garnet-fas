#!/system/bin/sh
# Garnet FAS — Early Boot Guard & Cleanup

MODDIR="${0%/*}"
DATA_DIR="/data/adb/garnet-fas"
COUNT_FILE="$MODDIR/bootcount.sh"

# Anti-bootloop guard (parse integer safely without sourcing untrusted shell file)
BOOTCOUNT=0
if [ -f "$COUNT_FILE" ]; then
    RAW_COUNT="$(grep -m1 '^BOOTCOUNT=' "$COUNT_FILE" 2>/dev/null | cut -d= -f2 | tr -cd '0-9')"
    if [ -n "$RAW_COUNT" ]; then
        BOOTCOUNT="$RAW_COUNT"
    fi
fi
BOOTCOUNT=$((BOOTCOUNT + 1))

if [ "$BOOTCOUNT" -gt 2 ]; then
    touch "$MODDIR/disable"
    rm -f "$COUNT_FILE"
    sed -i 's/^description=.*/description=[Safety Disabled] Bootloop guard triggered; re-enable in KernelSU Next Manager./' "$MODDIR/module.prop"
    exit 0
fi

echo "BOOTCOUNT=$BOOTCOUNT" > "$COUNT_FILE"

# Clean stale runtime socket/pid files from prior boot
rm -f "$DATA_DIR/run/fas.sock" "$DATA_DIR/run/garnet-fasd.pid"
exit 0
