package com.garnet.fas.manager.tile

import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import com.garnet.fas.manager.data.ActivationTier
import com.garnet.fas.manager.data.IpcClient
import com.garnet.fas.manager.data.SystemProfileMode
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/**
 * Standard non-active Quick Settings Tile for Garnet FAS v3.1.0.
 * Android manages TileService bind/destroy lifecycle; no ACTIVE_TILE meta-data is used.
 * Clicking cycles `SystemProfileMode` strictly without ever promoting `ActivationTier`.
 */
class FasQuickTileService : TileService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var currentTier: ActivationTier = ActivationTier.MONITOR_ONLY
    private var currentMode: SystemProfileMode? = null

    override fun onStartListening() {
        super.onStartListening()
        scope.launch {
            IpcClient(applicationContext.filesDir).use { ipc ->
                ipc.getSnapshot().onSuccess { snap ->
                    currentTier = snap.activation_tier
                    currentMode = snap.system_profile_mode
                    updateTileUi(connected = true)
                }.onFailure {
                    updateTileUi(connected = false)
                }
            }
        }
    }

    override fun onClick() {
        super.onClick()
        scope.launch {
            IpcClient(applicationContext.filesDir).use { ipc ->
                val baseMode = currentMode ?: ipc.getSnapshot().getOrNull()?.let { snap ->
                    currentTier = snap.activation_tier
                    snap.system_profile_mode
                }
                if (baseMode == null) {
                    updateTileUi(connected = false)
                    return@use
                }
                val nextMode = when (baseMode) {
                    SystemProfileMode.AUTO -> SystemProfileMode.GAMING
                    SystemProfileMode.GAMING -> SystemProfileMode.BALANCED
                    SystemProfileMode.BALANCED -> SystemProfileMode.ECO
                    SystemProfileMode.ECO -> SystemProfileMode.DISABLED
                    SystemProfileMode.DISABLED -> SystemProfileMode.AUTO
                }
                ipc.setSystemProfileMode(nextMode).onSuccess {
                    currentMode = nextMode
                    updateTileUi(connected = true)
                }.onFailure {
                    updateTileUi(connected = false)
                }
            }
        }
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private fun updateTileUi(connected: Boolean) {
        val tile = qsTile ?: return
        if (!connected) {
            tile.state = Tile.STATE_UNAVAILABLE
            tile.label = "Garnet FAS"
            tile.subtitle = "Offline"
        } else {
            val modeLabel = when (currentMode ?: SystemProfileMode.AUTO) {
                SystemProfileMode.AUTO -> "Auto"
                SystemProfileMode.GAMING -> "Gaming"
                SystemProfileMode.BALANCED -> "Balanced"
                SystemProfileMode.ECO -> "Battery"
                SystemProfileMode.DISABLED -> "Off"
            }
            val tierShort = when (currentTier) {
                ActivationTier.MONITOR_ONLY -> "Watch Only"
                ActivationTier.CONTROLLED -> "Manual"
                ActivationTier.AUTONOMOUS -> "Auto"
            }
            tile.state = if (currentTier == ActivationTier.MONITOR_ONLY || currentMode == SystemProfileMode.DISABLED) {
                Tile.STATE_INACTIVE
            } else {
                Tile.STATE_ACTIVE
            }
            tile.label = "FAS: $modeLabel"
            tile.subtitle = tierShort
        }
        tile.updateTile()
    }
}
