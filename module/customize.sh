#!/system/bin/sh
# Garnet FAS — KernelSU Next Module Installer

SKIPUNZIP=0

ui_print "- Installing Garnet FAS v3.2.0"

ARCH="$(getprop ro.product.cpu.abi)"
case "$ARCH" in
    arm64-v8a*) ;;
    *) abort "! Unsupported ABI: $ARCH (requires arm64-v8a)" ;;
esac

DEVICE="$(getprop ro.product.device)"
MODEL="$(getprop ro.product.model)"
ui_print "- Detected device: $MODEL ($DEVICE)"
if [ "$DEVICE" != "garnet" ] && [ "$MODEL" != "23122PCD1G" ]; then
    ui_print "! Warning: Garnet FAS is tuned specifically for POCO X6 5G (garnet)."
fi

if [ -d "/data/adb/modules/AZenith" ]; then
    ui_print "- AZenith detected: coexistence mode enabled"
else
    ui_print "- AZenith not detected: standalone mode enabled"
fi

DATA_DIR="/data/adb/garnet-fas"
RUN_DIR="$DATA_DIR/run"
PKG="com.garnet.fas.manager"
OWNED_FLAG="$DATA_DIR/manager_owned"
PENDING_FLAG="$RUN_DIR/manager_install_pending"
STATUS_FILE="$RUN_DIR/manager_install_status"
APK_PATH="$MODPATH/apk/GarnetFASManager.apk"

mkdir -p "$DATA_DIR/config" "$RUN_DIR" "$DATA_DIR/diagnostics/sessions"

set_perm_recursive "$MODPATH" 0 0 0755 0644
set_perm "$MODPATH/bin/garnet-fasd" 0 0 0755
set_perm "$MODPATH/service.sh" 0 0 0755
set_perm "$MODPATH/post-fs-data.sh" 0 0 0755
set_perm "$MODPATH/uninstall.sh" 0 0 0755
set_perm "$MODPATH/action.sh" 0 0 0755

CFG_FILE="$DATA_DIR/config/garnet-fas.toml"
GAMES_FILE="$DATA_DIR/config/games.toml"
if [ -f "$CFG_FILE" ] || [ -f "$GAMES_FILE" ]; then
    ui_print "- Migrating existing Garnet FAS configuration..."
    if ! "$MODPATH/bin/garnet-fasd" --merge-config \
        --config "$CFG_FILE" \
        --games "$GAMES_FILE" \
        --defaults-config "$MODPATH/config/garnet-fas.toml" \
        --defaults-games "$MODPATH/config/games.toml"; then
        ui_print "! Warning: Config merge failed; preserving existing configuration."
    fi
fi
[ ! -f "$CFG_FILE" ] && cp "$MODPATH/config/garnet-fas.toml" "$CFG_FILE"
[ ! -f "$GAMES_FILE" ] && cp "$MODPATH/config/games.toml" "$GAMES_FILE"

# Install bundled Manager APK as a regular data app (nonfatal; deferred to service.sh if PM is unavailable).
# Ownership marker is preserved across upgrades and set ONLY when this module installs a missing Manager.
BUNDLED_VC="$(sed -n 's/^versionCode=\([0-9][0-9]*\).*/\1/p' "$MODPATH/module.prop" | head -n 1)"
[ -z "$BUNDLED_VC" ] && BUNDLED_VC=0

if [ -f "$APK_PATH" ]; then
    set_perm "$APK_PATH" 0 0 0644
    if pm path android >/dev/null 2>&1; then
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
            ui_print "- Newer Manager APK already installed (versionCode=$INSTALLED_VC); keeping it."
        elif [ "$PRE_INSTALLED" -eq 1 ] && [ "$INSTALLED_VC" -eq "$BUNDLED_VC" ]; then
            rm -f "$PENDING_FLAG"
            echo "up_to_date:$BUNDLED_VC" > "$STATUS_FILE"
            ui_print "- Manager APK already up to date (versionCode=$BUNDLED_VC)."
        else
            ui_print "- Installing Garnet FAS Manager APK (data app)..."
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
                ui_print "- Manager APK installed successfully."
            elif printf '%s\n' "$INSTALL_OUT" | grep -Eq "UPDATE_INCOMPATIBLE|SIGNATURE|PARSE_FAILED|OLDER_SDK|INVALID_APK|VERSION_DOWNGRADE|MISSING_SHARED_LIBRARY"; then
                rm -f "$PENDING_FLAG"
                echo "permanent_error:$BUNDLED_VC:$INSTALL_OUT" > "$STATUS_FILE"
                ui_print "! Warning: Manager APK incompatible ($INSTALL_OUT); skipping auto-retry."
            else
                echo "1" > "$PENDING_FLAG"
                echo "pending:$BUNDLED_VC:$INSTALL_OUT" > "$STATUS_FILE"
                ui_print "! Warning: Manager APK install deferred to boot ($INSTALL_OUT)."
            fi
        fi
    else
        echo "1" > "$PENDING_FLAG"
        echo "pending:$BUNDLED_VC:pm_unavailable" > "$STATUS_FILE"
        ui_print "! PackageManager unavailable; Manager APK install queued for next boot."
    fi
else
    echo "pending:$BUNDLED_VC:apk_missing" > "$STATUS_FILE"
    ui_print "! Warning: Bundled Manager APK not found at $APK_PATH."
fi

ui_print "- Installation complete. Reboot to start Garnet FAS."
