package com.garnet.fas.manager.tile

import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import com.garnet.fas.manager.data.ActivationTier
import com.garnet.fas.manager.data.ControllerState
import com.garnet.fas.manager.data.DaemonSnapshot
import com.garnet.fas.manager.data.IpcClient
import com.garnet.fas.manager.data.OperatingMode
import com.garnet.fas.manager.data.SystemProfileMode
import com.garnet.fas.manager.data.ThermalSupervisorState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

data class TileDisplayState(
    val state: Int,
    val label: String,
    val subtitle: String
)

/**
 * Pure, fail-closed state resolver for the Garnet FAS v4.0.0 Quick Settings tile.
 * Never reports `Tile.STATE_ACTIVE` unless the daemon is connected and actuation is
 * genuinely enabled (not disabled, monitoring-only, paused, Emergency Brake, thermal-limited,
 * or error-safe mode).
 */
object FasTileStateResolver {
    fun resolve(connected: Boolean, snapshot: DaemonSnapshot?): TileDisplayState {
        if (!connected || snapshot == null) {
            return TileDisplayState(Tile.STATE_UNAVAILABLE, "Garnet FAS", "Offline")
        }
        val modeLabel = when (snapshot.system_profile_mode) {
            SystemProfileMode.AUTO -> "Auto"
            SystemProfileMode.GAMING -> "Gaming"
            SystemProfileMode.BALANCED -> "Balanced"
            SystemProfileMode.ECO -> "Battery"
            SystemProfileMode.DISABLED -> "Off"
        }
        val emergencyActive = snapshot.thermal.emergency_brake_active ||
            snapshot.actuation.emergency_brake_active ||
            snapshot.thermal.supervisor_state == ThermalSupervisorState.EMERGENCY_BRAKE
        val (tileState, subtitle) = when {
            emergencyActive -> Tile.STATE_INACTIVE to "Emergency Brake"
            snapshot.controller_state == ControllerState.ERROR_SAFE_MODE ->
                Tile.STATE_INACTIVE to "Safe Mode"
            snapshot.controller_state == ControllerState.THERMAL_LIMITED ->
                Tile.STATE_INACTIVE to "Thermal Limited"
            snapshot.disable_all_tweaks -> Tile.STATE_INACTIVE to "Paused"
            snapshot.operating_mode == OperatingMode.DISABLED ||
                snapshot.system_profile_mode == SystemProfileMode.DISABLED ->
                Tile.STATE_INACTIVE to "Off"
            snapshot.operating_mode == OperatingMode.MONITORING_ONLY ||
                snapshot.activation_tier == ActivationTier.MONITOR_ONLY ->
                Tile.STATE_INACTIVE to "Monitor Only"
            snapshot.activation_tier == ActivationTier.CONTROLLED ->
                Tile.STATE_ACTIVE to "Manual"
            else -> Tile.STATE_ACTIVE to "Standalone"
        }
        return TileDisplayState(tileState, "FAS: $modeLabel", subtitle)
    }

    fun nextProfileMode(current: SystemProfileMode): SystemProfileMode = when (current) {
        SystemProfileMode.AUTO -> SystemProfileMode.GAMING
        SystemProfileMode.GAMING -> SystemProfileMode.BALANCED
        SystemProfileMode.BALANCED -> SystemProfileMode.ECO
        SystemProfileMode.ECO -> SystemProfileMode.DISABLED
        SystemProfileMode.DISABLED -> SystemProfileMode.AUTO
    }
}

/**
 * Standard non-active Quick Settings Tile for standalone Garnet FAS v4.0.0.
 * Android manages TileService bind/destroy lifecycle; no ACTIVE_TILE meta-data is used.
 * Reflects authoritative daemon status and never promotes `ActivationTier`.
 */
class FasQuickTileService : TileService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var cachedSnapshot: DaemonSnapshot? = null

    override fun onStartListening() {
        super.onStartListening()
        scope.launch {
            IpcClient(applicationContext.filesDir).use { ipc ->
                ipc.getSnapshot().onSuccess { snap ->
                    cachedSnapshot = snap
                    updateTileUi(connected = true, snapshot = snap)
                }.onFailure {
                    cachedSnapshot = null
                    updateTileUi(connected = false, snapshot = null)
                }
            }
        }
    }

    override fun onClick() {
        super.onClick()
        scope.launch {
            IpcClient(applicationContext.filesDir).use { ipc ->
                val preSnap = ipc.getSnapshot().getOrNull()
                if (preSnap == null) {
                    cachedSnapshot = null
                    updateTileUi(connected = false, snapshot = null)
                    return@use
                }
                val nextMode = FasTileStateResolver.nextProfileMode(preSnap.system_profile_mode)
                ipc.setSystemProfileMode(nextMode).onSuccess {
                    // Always re-fetch authoritative state after mutation; never reuse stale state.
                    val postSnap = ipc.getSnapshot().getOrNull()
                    cachedSnapshot = postSnap
                    if (postSnap != null) {
                        updateTileUi(connected = true, snapshot = postSnap)
                    } else {
                        updateTileUi(connected = false, snapshot = null)
                    }
                }.onFailure {
                    cachedSnapshot = null
                    updateTileUi(connected = false, snapshot = null)
                }
            }
        }
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private fun updateTileUi(connected: Boolean, snapshot: DaemonSnapshot?) {
        val tile = qsTile ?: return
        val display = FasTileStateResolver.resolve(connected, snapshot)
        tile.state = display.state
        tile.label = display.label
        tile.subtitle = display.subtitle
        tile.updateTile()
    }
}
