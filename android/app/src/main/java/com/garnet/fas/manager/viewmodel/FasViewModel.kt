package com.garnet.fas.manager.viewmodel

import android.app.Application
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.garnet.fas.manager.data.ActivationTier
import com.garnet.fas.manager.data.ConnectionState
import com.garnet.fas.manager.data.ControlLawMode
import com.garnet.fas.manager.data.DaemonSnapshot
import com.garnet.fas.manager.data.FasConfig
import com.garnet.fas.manager.data.FasProfile
import com.garnet.fas.manager.data.GameProfileEntry
import com.garnet.fas.manager.data.HardwareCapabilitiesReport
import com.garnet.fas.manager.data.IpcClient
import com.garnet.fas.manager.data.MacroConfig
import com.garnet.fas.manager.data.OperatingMode
import com.garnet.fas.manager.data.ProfileTuning
import com.garnet.fas.manager.data.SessionScorecard
import com.garnet.fas.manager.data.SessionSummary
import com.garnet.fas.manager.data.SystemProfileMode
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong

data class InstalledGameCandidate(
    val packageName: String,
    val label: String
)

data class FasUiState(
    val connection: ConnectionState = ConnectionState.Disconnected,
    val snapshot: DaemonSnapshot? = null,
    val config: FasConfig? = null,
    val games: List<GameProfileEntry> = emptyList(),
    val installedCandidates: List<InstalledGameCandidate> = emptyList(),
    val logs: List<String> = emptyList(),
    val sessions: List<SessionSummary> = emptyList(),
    val scorecards: List<SessionScorecard> = emptyList(),
    val hardwareReport: HardwareCapabilitiesReport? = null,
    val statusBanner: String? = null,
    val errorBanner: String? = null,
    val isBusy: Boolean = false,
    val exportedReportPath: String? = null
)

class FasViewModel(application: Application) : AndroidViewModel(application) {
    private val ipc = IpcClient(application.filesDir)
    private val _uiState = MutableStateFlow(FasUiState())
    val uiState: StateFlow<FasUiState> = _uiState.asStateFlow()
    private var pollingJob: Job? = null
    private val mutationEpoch = AtomicLong(0L)
    private val activeMutations = AtomicInteger(0)

    init {
        loadInstalledApps()
    }

    /** Lifecycle-aware polling: active only while UI is STARTED/foregrounded. */
    fun onForegroundChanged(isForeground: Boolean) {
        if (isForeground) {
            if (pollingJob?.isActive == true) return
            pollingJob = viewModelScope.launch {
                refreshNow()
                delay(1000L)
                while (isActive) {
                    refreshSnapshotOnce()
                    delay(1000L)
                }
            }
        } else {
            pollingJob?.cancel()
            pollingJob = null
        }
    }

    fun refreshNow() {
        viewModelScope.launch {
            refreshSnapshotOnce(fetchSecondaryIfMissing = false)
            refreshSecondaryData()
        }
    }

    private suspend fun refreshSnapshotOnce(fetchSecondaryIfMissing: Boolean = true) {
        val reqEpoch = mutationEpoch.get()
        val snapRes = ipc.getSnapshot()
        snapRes.fold(
            onSuccess = { snap ->
                val isStale = mutationEpoch.get() != reqEpoch || activeMutations.get() > 0
                val needsStatic = _uiState.value.config == null || _uiState.value.hardwareReport == null
                _uiState.update {
                    it.copy(
                        connection = ConnectionState.Connected(snap.protocol_version),
                        snapshot = if (isStale) it.snapshot else snap,
                        errorBanner = if (it.connection is ConnectionState.Error) null else it.errorBanner
                    )
                }
                if (fetchSecondaryIfMissing && needsStatic && !isStale) {
                    refreshSecondaryData()
                }
            },
            onFailure = { err ->
                _uiState.update {
                    it.copy(
                        connection = ConnectionState.Error(err.message ?: "Daemon unreachable")
                    )
                }
            }
        )
    }

    fun refreshSecondaryData() {
        viewModelScope.launch {
            val reqEpoch = mutationEpoch.get()
            val cfg = ipc.getConfig().getOrNull()
            val gms = ipc.getGames().getOrNull()
            val lgs = ipc.getLogs(150).getOrNull()
            val ses = ipc.getSessions(25).getOrNull()
            val cards = ipc.getSessionScorecards().getOrNull()
            val hw = ipc.getHardwareReport().getOrNull()
            val isStale = mutationEpoch.get() != reqEpoch || activeMutations.get() > 0
            _uiState.update { cur ->
                cur.copy(
                    config = if (isStale) cur.config else (cfg ?: cur.config),
                    games = if (isStale) cur.games else (gms ?: cur.games),
                    logs = lgs ?: cur.logs,
                    sessions = ses ?: cur.sessions,
                    scorecards = cards ?: cur.scorecards,
                    hardwareReport = hw ?: cur.hardwareReport
                )
            }
        }
    }

    fun setOperatingMode(mode: OperatingMode) {
        executeCommand(
            successMsg = "Mode updated",
            optimistic = { cur ->
                cur.copy(
                    snapshot = cur.snapshot?.copy(operating_mode = mode),
                    config = cur.config?.copy(general = cur.config.general.copy(operating_mode = mode))
                )
            }
        ) {
            ipc.setOperatingMode(mode)
        }
    }

    fun setProfile(profile: FasProfile) {
        executeCommand(
            successMsg = "Profile switched",
            optimistic = { cur ->
                cur.copy(
                    snapshot = cur.snapshot?.copy(profile = profile),
                    config = cur.config?.copy(general = cur.config.general.copy(profile = profile))
                )
            }
        ) {
            ipc.setProfile(profile)
        }
    }

    fun updateProfileTuning(profile: FasProfile, tuning: ProfileTuning) {
        executeCommand("Saved $profile tuning") {
            ipc.updateProfileTuning(profile, tuning)
        }
    }

    fun setControlMode(mode: ControlLawMode) {
        val label = if (mode == ControlLawMode.ADPF_PID) "Smart Boost (PID)" else "Simple Steps"
        executeCommand(
            successMsg = "Switched boost style to $label",
            optimistic = { cur ->
                cur.copy(
                    snapshot = cur.snapshot?.copy(
                        actuation = cur.snapshot.actuation.copy(control_mode = mode)
                    ),
                    config = cur.config?.copy(general = cur.config.general.copy(control_mode = mode))
                )
            }
        ) {
            ipc.setControlMode(mode)
        }
    }

    fun setEbpfEnabled(enabled: Boolean) {
        executeCommand(
            successMsg = if (enabled) "Fast frame sensor turned on" else "Using standard FPS reader",
            optimistic = { cur ->
                cur.copy(
                    config = cur.config?.copy(observer = cur.config.observer.copy(use_ebpf_uprobe = enabled))
                )
            }
        ) {
            ipc.setEbpfEnabled(enabled)
        }
    }

    fun setActivationTier(tier: ActivationTier) {
        val label = when (tier) {
            ActivationTier.MONITOR_ONLY -> "Watch Only"
            ActivationTier.CONTROLLED -> "Manual"
            ActivationTier.AUTONOMOUS -> "Automatic"
        }
        val mirroredMode = if (tier == ActivationTier.MONITOR_ONLY) OperatingMode.MONITORING_ONLY else OperatingMode.ADAPTIVE
        executeCommand(
            successMsg = "Control level set to $label",
            optimistic = { cur ->
                cur.copy(
                    snapshot = cur.snapshot?.copy(
                        activation_tier = tier,
                        operating_mode = mirroredMode
                    ),
                    config = cur.config?.copy(
                        general = cur.config.general.copy(
                            activation_tier = tier,
                            operating_mode = mirroredMode
                        )
                    )
                )
            }
        ) {
            ipc.setActivationTier(tier)
        }
    }

    fun setSystemProfileMode(mode: SystemProfileMode) {
        val label = mode.name.lowercase().replaceFirstChar { it.uppercase() }
        executeCommand(
            successMsg = "Power profile set to $label",
            optimistic = { cur ->
                cur.copy(
                    snapshot = cur.snapshot?.copy(
                        system_profile_mode = mode,
                        active_system_profile = mode
                    ),
                    config = cur.config?.copy(general = cur.config.general.copy(system_profile_mode = mode))
                )
            }
        ) {
            ipc.setSystemProfileMode(mode)
        }
    }

    fun setDisableAllTweaks(disabled: Boolean) {
        executeCommand(
            successMsg = if (disabled) "All boosts paused and phone defaults restored" else "Pause turned off",
            optimistic = { cur ->
                cur.copy(
                    snapshot = cur.snapshot?.copy(disable_all_tweaks = disabled),
                    config = cur.config?.copy(general = cur.config.general.copy(disable_all_tweaks = disabled))
                )
            }
        ) {
            ipc.setDisableAllTweaks(disabled)
        }
    }

    fun setMacroConfig(macroOrch: MacroConfig) {
        executeCommand(
            successMsg = "Extra game options saved",
            optimistic = { cur ->
                cur.copy(config = cur.config?.copy(macro_orch = macroOrch))
            }
        ) {
            ipc.setMacroConfig(macroOrch)
        }
    }

    fun upsertGameProfile(entry: GameProfileEntry) {
        executeCommand(
            successMsg = "Saved settings for ${entry.display_name}",
            optimistic = { cur ->
                val exists = cur.games.any { it.pkg == entry.pkg }
                val updated = if (exists) {
                    cur.games.map { if (it.pkg == entry.pkg) entry else it }
                } else {
                    cur.games + entry
                }
                cur.copy(games = updated)
            }
        ) {
            ipc.upsertGame(entry)
        }
    }

    fun safeDisableDaemon() {
        executeCommand(
            successMsg = "Garnet FAS turned off and defaults restored",
            optimistic = { cur ->
                cur.copy(
                    snapshot = cur.snapshot?.copy(
                        operating_mode = OperatingMode.DISABLED,
                        disable_all_tweaks = true
                    ),
                    config = cur.config?.copy(
                        general = cur.config.general.copy(
                            operating_mode = OperatingMode.DISABLED,
                            disable_all_tweaks = true
                        )
                    )
                )
            }
        ) {
            ipc.safeDisable()
        }
    }

    fun exportDiagnostics() {
        viewModelScope.launch {
            _uiState.update { it.copy(isBusy = true, errorBanner = null, statusBanner = null) }
            ipc.exportDiagnosticReport().fold(
                onSuccess = { (daemonPath, jsonPayload) ->
                    // Also save a copy into app-accessible external files dir for easy sharing/pulling
                    val localPath = withContext(Dispatchers.IO) {
                        val dir = getApplication<Application>().getExternalFilesDir(null)
                            ?: return@withContext null
                        try {
                            val file = File(dir, "garnet_fas_diagnostic_${System.currentTimeMillis()}.json")
                            file.writeText(jsonPayload)
                            file.absolutePath
                        } catch (_: Exception) {
                            null
                        }
                    }
                    _uiState.update {
                        it.copy(
                            isBusy = false,
                            exportedReportPath = localPath ?: daemonPath,
                            statusBanner = if (localPath != null) {
                                "Exported to $daemonPath (copy: $localPath)"
                            } else {
                                "Exported to $daemonPath"
                            }
                        )
                    }
                },
                onFailure = { err ->
                    _uiState.update {
                        it.copy(isBusy = false, errorBanner = err.message ?: "Export failed")
                    }
                }
            )
        }
    }

    fun clearBanners() {
        _uiState.update { it.copy(statusBanner = null, errorBanner = null) }
    }

    private fun executeCommand(
        successMsg: String,
        optimistic: ((FasUiState) -> FasUiState)? = null,
        block: suspend () -> Result<String>
    ) {
        val myEpoch = mutationEpoch.incrementAndGet()
        activeMutations.incrementAndGet()
        viewModelScope.launch {
            val prevSnapshot = _uiState.value.snapshot
            val prevConfig = _uiState.value.config
            val prevGames = _uiState.value.games
            // Apply optimistic state immediately so switches & sliding pills glide straight to selection
            _uiState.update { cur ->
                val base = if (optimistic != null) optimistic(cur) else cur
                base.copy(errorBanner = null, statusBanner = null)
            }
            val result = block()
            val remaining = activeMutations.decrementAndGet()
            result.fold(
                onSuccess = {
                    if (mutationEpoch.get() == myEpoch) {
                        _uiState.update { it.copy(statusBanner = successMsg) }
                    }
                    if (remaining == 0) {
                        // Daemon mirrors Set* writes directly into snapshot, so a single refresh is clean.
                        launch { refreshSnapshotOnce() }
                        launch { refreshSecondaryData() }
                    }
                },
                onFailure = { err ->
                    // Revert only if no newer tap superseded this one
                    if (mutationEpoch.get() == myEpoch) {
                        _uiState.update {
                            it.copy(
                                snapshot = if (optimistic != null) prevSnapshot else it.snapshot,
                                config = if (optimistic != null) prevConfig else it.config,
                                games = if (optimistic != null) prevGames else it.games,
                                errorBanner = err.message ?: "Command rejected"
                            )
                        }
                    } else {
                        _uiState.update { it.copy(errorBanner = err.message ?: "Command rejected") }
                    }
                }
            )
        }
    }

    private fun loadInstalledApps() {
        viewModelScope.launch(Dispatchers.IO) {
            val pm = getApplication<Application>().packageManager
            val apps = pm.getInstalledApplications(PackageManager.GET_META_DATA)
            val candidates = apps
                .filter { (it.flags and ApplicationInfo.FLAG_SYSTEM) == 0 }
                .filter {
                    val cat = it.category
                    cat == ApplicationInfo.CATEGORY_GAME ||
                        it.packageName == "com.mobile.legends" ||
                        it.packageName.contains("game", ignoreCase = true)
                }
                .map {
                    InstalledGameCandidate(
                        packageName = it.packageName,
                        label = pm.getApplicationLabel(it).toString()
                    )
                }
                .sortedBy { it.label.lowercase() }
            _uiState.update { it.copy(installedCandidates = candidates) }
        }
    }
}
