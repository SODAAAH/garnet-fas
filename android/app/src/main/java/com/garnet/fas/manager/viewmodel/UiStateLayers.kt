package com.garnet.fas.manager.viewmodel

import com.garnet.fas.manager.data.ActivationTier
import com.garnet.fas.manager.data.ConnectionState
import com.garnet.fas.manager.data.DaemonSnapshot
import com.garnet.fas.manager.data.FasConfig
import com.garnet.fas.manager.data.FasProfile
import com.garnet.fas.manager.data.FrameSourceKind
import com.garnet.fas.manager.data.GameProfileEntry
import com.garnet.fas.manager.data.HardwareCapabilitiesReport
import com.garnet.fas.manager.data.MetricConfidence
import com.garnet.fas.manager.data.OperatingMode
import com.garnet.fas.manager.data.ProfileTuning
import com.garnet.fas.manager.data.SessionScorecard
import com.garnet.fas.manager.data.SessionSummary
import com.garnet.fas.manager.data.SystemProfileMode
import com.garnet.fas.manager.data.ThermalStage
import com.garnet.fas.manager.data.ThermalTelemetry
import com.garnet.fas.manager.data.ThermalZone
import java.util.Locale

const val SHORT_SESSION_THRESHOLD_S = 60L
const val TELEMETRY_STALE_THRESHOLD_MS = 5_000L
const val THERMAL_DEBOUNCE_MS = 2_500L

enum class BoostModeChoice(val label: String, val description: String) {
    SMART_BOOST("Smart Boost", "Actively adjusts scheduling when a game runs."),
    MONITOR_ONLY("Monitor Only", "Tracks FPS and temperatures without boosting."),
    OFF("Off", "Disables boosting and restores modified defaults.")
}

enum class PerformanceProfileChoice(
    val label: String,
    val description: String,
    val systemProfileMode: SystemProfileMode,
    val fasProfile: FasProfile?
) {
    ADAPTIVE(
        "Adaptive (Recommended)",
        "Switches between Gaming, Balanced, and Battery Saver automatically.",
        SystemProfileMode.AUTO,
        null
    ),
    BATTERY_SAVER(
        "Battery Saver",
        "Lower boost targets to reduce power draw and heat.",
        SystemProfileMode.ECO,
        FasProfile.BALANCED
    ),
    BALANCED(
        "Balanced",
        "Moderate boost for steady frame pacing and lower temperatures.",
        SystemProfileMode.BALANCED,
        FasProfile.BALANCED
    ),
    GAMING(
        "Gaming",
        "Responsive frame pacing for everyday gaming.",
        SystemProfileMode.GAMING,
        FasProfile.GAMING
    ),
    COMPETITIVE(
        "Competitive",
        "Fastest reaction to frame drops with higher heat and battery use.",
        SystemProfileMode.GAMING,
        FasProfile.COMPETITIVE
    )
}

sealed interface MutationCommand {
    data class SetOperatingMode(val mode: OperatingMode) : MutationCommand
    data class SetActivationTier(val tier: ActivationTier) : MutationCommand
    data class SetSystemProfileMode(val mode: SystemProfileMode) : MutationCommand
    data class SetProfile(val profile: FasProfile) : MutationCommand
}

data class TuneDraftState(
    val boostMode: BoostModeChoice = BoostModeChoice.MONITOR_ONLY,
    val profileChoice: PerformanceProfileChoice = PerformanceProfileChoice.ADAPTIVE,
    val customTuning: ProfileTuning = ProfileTuning(),
    val isDirty: Boolean = false
)

data class GameDraftState(
    val original: GameProfileEntry,
    val draft: GameProfileEntry
) {
    val isDirty: Boolean get() = draft != original
}

sealed class MutationResult {
    data object Idle : MutationResult()
    data class Pending(val label: String) : MutationResult()
    data class Succeeded(val message: String) : MutationResult()
    data class PartialFailure(
        val appliedSteps: List<String>,
        val failedSteps: List<String>,
        val message: String
    ) : MutationResult()
    data class Failed(val message: String) : MutationResult()
}

data class LiveTelemetryState(
    val connection: ConnectionState = ConnectionState.Disconnected,
    val snapshot: DaemonSnapshot? = null,
    val lastReceivedMs: Long = 0L,
    val displayedThermalStage: ThermalStage = ThermalStage.NOMINAL
) {
    val isConnected: Boolean get() = connection is ConnectionState.Connected

    fun isStale(nowMs: Long): Boolean {
        val snap = snapshot ?: return false
        if (!isConnected) return true
        if (snap.frame.stale_duration_ms > TELEMETRY_STALE_THRESHOLD_MS) return true
        return lastReceivedMs > 0L && (nowMs - lastReceivedMs) > TELEMETRY_STALE_THRESHOLD_MS
    }

    val isPaused: Boolean
        get() {
            val snap = snapshot ?: return false
            return snap.disable_all_tweaks || snap.frame.static_session || snap.frame.static_screen
        }
}

data class PersistedConfigState(
    val config: FasConfig? = null,
    val games: List<GameProfileEntry> = emptyList(),
    val localConfirmedVersion: Long = 0L
)

data class EditDraftState(
    val tuneDraft: TuneDraftState? = null,
    val gameDraft: GameDraftState? = null
)

data class MutationState(
    val activeEpoch: Long = 0L,
    val inFlightCount: Int = 0,
    val lastResult: MutationResult = MutationResult.Idle
) {
    val isPending: Boolean get() = inFlightCount > 0 || lastResult is MutationResult.Pending
}

data class ControlCapabilityStatus(
    val id: String,
    val label: String,
    val status: String,
    val reason: String,
    val appliesOnNextLaunch: Boolean = false
)

enum class SystemSection {
    TOP,
    RECOVERY,
    DIAGNOSTICS
}

object TuneStateMapper {
    fun deriveBoostMode(operatingMode: OperatingMode, activationTier: ActivationTier): BoostModeChoice =
        when {
            operatingMode == OperatingMode.DISABLED -> BoostModeChoice.OFF
            activationTier == ActivationTier.MONITOR_ONLY || operatingMode == OperatingMode.MONITORING_ONLY ->
                BoostModeChoice.MONITOR_ONLY
            else -> BoostModeChoice.SMART_BOOST
        }

    fun deriveProfileChoice(
        systemProfileMode: SystemProfileMode,
        fasProfile: FasProfile
    ): PerformanceProfileChoice = when (systemProfileMode) {
        SystemProfileMode.AUTO -> PerformanceProfileChoice.ADAPTIVE
        SystemProfileMode.ECO -> PerformanceProfileChoice.BATTERY_SAVER
        SystemProfileMode.BALANCED -> PerformanceProfileChoice.BALANCED
        SystemProfileMode.GAMING -> if (fasProfile == FasProfile.COMPETITIVE) {
            PerformanceProfileChoice.COMPETITIVE
        } else {
            PerformanceProfileChoice.GAMING
        }
        SystemProfileMode.DISABLED -> when (fasProfile) {
            FasProfile.COMPETITIVE -> PerformanceProfileChoice.COMPETITIVE
            FasProfile.BALANCED -> PerformanceProfileChoice.BALANCED
            else -> PerformanceProfileChoice.GAMING
        }
    }

    /**
     * Maps Boost Mode selection onto verified existing IPC commands.
     * Does not touch profile selection or Pause All Tweaks (`disable_all_tweaks`).
     */
    fun planBoostModeCommands(
        choice: BoostModeChoice,
        persistedTier: ActivationTier
    ): List<MutationCommand> = when (choice) {
        BoostModeChoice.SMART_BOOST -> buildList {
            // Promote MonitorOnly -> Autonomous when user explicitly turns Smart Boost on;
            // preserve Controlled if the user is already in Manual (Fixed) tier.
            if (persistedTier == ActivationTier.MONITOR_ONLY) {
                add(MutationCommand.SetActivationTier(ActivationTier.AUTONOMOUS))
            }
            add(MutationCommand.SetOperatingMode(OperatingMode.ADAPTIVE))
        }
        BoostModeChoice.MONITOR_ONLY -> listOf(
            MutationCommand.SetActivationTier(ActivationTier.MONITOR_ONLY),
            MutationCommand.SetOperatingMode(OperatingMode.MONITORING_ONLY)
        )
        BoostModeChoice.OFF -> listOf(
            MutationCommand.SetOperatingMode(OperatingMode.DISABLED)
        )
    }

    /**
     * Enforces the required v3.2.1 tier-preservation asymmetry:
     * - Adaptive (Recommended) sets ActivationTier.AUTONOMOUS only when Boost Mode is active
     *   (never silently enabling actuation from Monitor Only or Off).
     * - Manual presets (Battery Saver, Balanced, Gaming, Competitive) always preserve
     *   ActivationTier.CONTROLLED (and never silently change Boost Mode permission).
     */
    fun planProfileCommands(
        choice: PerformanceProfileChoice,
        persistedTier: ActivationTier,
        persistedOperatingMode: OperatingMode
    ): List<MutationCommand> = buildList {
        if (choice == PerformanceProfileChoice.ADAPTIVE) {
            val boostIsActive = persistedOperatingMode == OperatingMode.ADAPTIVE &&
                persistedTier != ActivationTier.MONITOR_ONLY
            if (boostIsActive && persistedTier != ActivationTier.AUTONOMOUS) {
                add(MutationCommand.SetActivationTier(ActivationTier.AUTONOMOUS))
            }
            add(MutationCommand.SetSystemProfileMode(SystemProfileMode.AUTO))
        } else {
            add(MutationCommand.SetSystemProfileMode(choice.systemProfileMode))
            choice.fasProfile?.let { targetFas ->
                add(MutationCommand.SetProfile(targetFas))
            }
        }
    }

    fun buildPersistedTuneDraft(
        operatingMode: OperatingMode,
        activationTier: ActivationTier,
        systemProfileMode: SystemProfileMode,
        fasProfile: FasProfile,
        customTuning: ProfileTuning
    ): TuneDraftState = TuneDraftState(
        boostMode = deriveBoostMode(operatingMode, activationTier),
        profileChoice = deriveProfileChoice(systemProfileMode, fasProfile),
        customTuning = customTuning,
        isDirty = false
    )

    fun evaluateTuneDirty(
        draft: TuneDraftState,
        persistedOperatingMode: OperatingMode,
        persistedTier: ActivationTier,
        persistedSystemMode: SystemProfileMode,
        persistedFasProfile: FasProfile,
        persistedCustom: ProfileTuning
    ): Boolean {
        val baseBoost = deriveBoostMode(persistedOperatingMode, persistedTier)
        val baseProf = deriveProfileChoice(persistedSystemMode, persistedFasProfile)
        return draft.boostMode != baseBoost ||
            draft.profileChoice != baseProf ||
            draft.customTuning != persistedCustom
    }
}

object SessionHistoryFilter {
    fun filterSessions(
        scorecards: List<SessionScorecard>,
        showShort: Boolean,
        minDurationS: Long = SHORT_SESSION_THRESHOLD_S
    ): List<SessionScorecard> = if (showShort) {
        scorecards
    } else {
        scorecards.filter { it.duration_s >= minDurationS }
    }

    fun countHiddenShort(
        scorecards: List<SessionScorecard>,
        minDurationS: Long = SHORT_SESSION_THRESHOLD_S
    ): Int = scorecards.count { it.duration_s < minDurationS }
}

object MetricFormatter {
    fun formatFpsValue(measured: Boolean, value: Double): String {
        if (!measured || !value.isFinite() || value < 0.0) return "--"
        return String.format(Locale.US, "%.1f", value)
    }

    fun formatFrameTimeMs(measured: Boolean, value: Double): String {
        if (!measured || !value.isFinite() || value < 0.0) return "--"
        return String.format(Locale.US, "%.1f", value)
    }

    /**
     * Truthful battery-side power readout derived from battery pack voltage * current.
     * Displays "--" when unavailable, preserves valid "0.0", and distinguishes charge ("+X.X")
     * from discharge ("X.X"). Falls back cleanly for older daemon payloads omitting
     * `battery_power_dir`.
     */
    fun formatBatteryPower(thermal: ThermalTelemetry?): String {
        if (thermal == null) return "--"
        if (thermal.battery_current_ua == null || thermal.battery_voltage_uv == null) return "--"
        if (!thermal.battery_watts.isFinite() || thermal.battery_watts < 0f) return "--"
        return when (thermal.battery_power_dir) {
            com.garnet.fas.manager.data.BatteryPowerDirection.CHARGING ->
                String.format(Locale.US, "+%.1f", thermal.battery_watts)
            com.garnet.fas.manager.data.BatteryPowerDirection.DISCHARGING ->
                String.format(Locale.US, "%.1f", thermal.battery_watts)
            com.garnet.fas.manager.data.BatteryPowerDirection.ZERO -> "0.0"
            com.garnet.fas.manager.data.BatteryPowerDirection.UNAVAILABLE -> {
                val st = thermal.battery_status.lowercase(Locale.US)
                if ((st.contains("full") || st.contains("not charging")) && thermal.battery_watts > 0f) {
                    "--"
                } else {
                    String.format(Locale.US, "%.1f", thermal.battery_watts)
                }
            }
        }
    }

    /**
     * Short directional battery-side label sized for the 5-column Dashboard strip.
     */
    fun formatBatteryPowerLabel(thermal: ThermalTelemetry?): String = when (thermal?.battery_power_dir) {
        com.garnet.fas.manager.data.BatteryPowerDirection.CHARGING -> "Charge"
        com.garnet.fas.manager.data.BatteryPowerDirection.DISCHARGING -> "Draw"
        com.garnet.fas.manager.data.BatteryPowerDirection.ZERO -> "Flow"
        else -> "Power"
    }

    /**
     * Resolves the effective 3-zone thermal state with fail-closed handling for unavailable
     * sensors and observing startup grace (without falsely reporting Emergency Brake when
     * sensors are merely unavailable).
     */
    fun resolveThermalZone(snapshot: DaemonSnapshot?): ThermalZone {
        val snap = snapshot ?: return ThermalZone.NORMAL
        if (snap.thermal.emergency_brake_active ||
            snap.actuation.emergency_brake_active ||
            snap.thermal.supervisor_state == com.garnet.fas.manager.data.ThermalSupervisorState.EMERGENCY_BRAKE
        ) {
            return ThermalZone.THERMAL_LIMITED
        }
        if (snap.thermal_zone != ThermalZone.NORMAL) return snap.thermal_zone
        if (snap.actuation.thermal_zone != ThermalZone.NORMAL) return snap.actuation.thermal_zone
        if (snap.controller_state == com.garnet.fas.manager.data.ControllerState.THERMAL_LIMITED ||
            snap.thermal.thermal_stage == ThermalStage.HARD_THERMAL_LIMITED
        ) {
            return ThermalZone.THERMAL_LIMITED
        }
        val sensorsUnavailable = snap.thermal.sensor_confidence == MetricConfidence.UNAVAILABLE ||
            snap.thermal.unavailable_domains.isNotEmpty()
        if (snap.thermal.supervisor_state == com.garnet.fas.manager.data.ThermalSupervisorState.WARNING ||
            snap.thermal.supervisor_state == com.garnet.fas.manager.data.ThermalSupervisorState.STALE_HOLD ||
            snap.thermal.supervisor_state == com.garnet.fas.manager.data.ThermalSupervisorState.OBSERVING ||
            snap.thermal.startup_grace_active ||
            sensorsUnavailable
        ) {
            return ThermalZone.THERMAL_GUARD
        }
        return ThermalZone.NORMAL
    }

    /**
     * Distinct user-visible label separating Emergency Brake, Stale Hold, Observing (with/without
     * unavailable sensors), Sensors Unavailable, diagnostic Warning, and healthy Normal.
     */
    fun resolveThermalDisplayLabel(
        snapshot: DaemonSnapshot?,
        displayedThermal: ThermalStage = ThermalStage.NOMINAL
    ): String {
        val snap = snapshot ?: return "Sensors Unavailable"
        val isEmergency = snap.thermal.emergency_brake_active ||
            snap.actuation.emergency_brake_active ||
            snap.thermal.supervisor_state == com.garnet.fas.manager.data.ThermalSupervisorState.EMERGENCY_BRAKE ||
            snap.controller_state == com.garnet.fas.manager.data.ControllerState.THERMAL_LIMITED ||
            displayedThermal == ThermalStage.HARD_THERMAL_LIMITED ||
            snap.thermal_zone == ThermalZone.THERMAL_LIMITED ||
            snap.actuation.thermal_zone == ThermalZone.THERMAL_LIMITED
        if (isEmergency) return "Emergency Brake"
        if (snap.thermal.supervisor_state == com.garnet.fas.manager.data.ThermalSupervisorState.STALE_HOLD) {
            return "Stale Hold"
        }
        val sensorsUnavailable = snap.thermal.sensor_confidence == MetricConfidence.UNAVAILABLE ||
            snap.thermal.unavailable_domains.isNotEmpty()
        val isObserving = snap.thermal.startup_grace_active ||
            snap.thermal.supervisor_state == com.garnet.fas.manager.data.ThermalSupervisorState.OBSERVING
        if (isObserving) {
            return if (sensorsUnavailable) "Observing (unavailable)" else "Observing"
        }
        if (sensorsUnavailable) return "Sensors Unavailable"
        if (snap.thermal.supervisor_state == com.garnet.fas.manager.data.ThermalSupervisorState.WARNING ||
            snap.thermal_zone == ThermalZone.THERMAL_GUARD ||
            snap.actuation.thermal_zone == ThermalZone.THERMAL_GUARD
        ) {
            return "Warning (diag)"
        }
        return "Normal"
    }

    fun formatPowerState(thermal: ThermalTelemetry?): String? {
        if (thermal == null) return null
        val status = thermal.battery_status.lowercase(Locale.US)
        return when {
            status.contains("full") -> "Full"
            status.contains("charging") && !status.contains("discharging") -> "Charging"
            thermal.usb_online == true -> "External power"
            else -> null
        }
    }

    fun hasSeparateCurrentFps(snapshot: DaemonSnapshot?): Boolean {
        val snap = snapshot ?: return false
        return snap.frame.confidence == MetricConfidence.MEASURED &&
            snap.frame.source == FrameSourceKind.EBPF_QUEUE_BUFFER_SUBMISSION &&
            snap.frame.current_fps.isFinite() &&
            snap.frame.current_fps >= 0.0
    }

    fun formatTempC(value: Double, confidence: MetricConfidence): String {
        if (confidence == MetricConfidence.UNAVAILABLE || !value.isFinite() || value <= 0.0) return "--"
        return String.format(Locale.US, "%.0f", value)
    }

    fun formatDecimalTempC(value: Double, confidence: MetricConfidence): String {
        if (confidence == MetricConfidence.UNAVAILABLE || !value.isFinite() || value <= 0.0) return "--"
        return String.format(Locale.US, "%.1f", value)
    }

    fun formatAgeLabel(ageMs: Long): String = when {
        ageMs < 2_000L -> "just now"
        ageMs < 60_000L -> "${ageMs / 1000L}s ago"
        else -> "${ageMs / 60_000L}m ago"
    }

    fun formatDuration(seconds: Long): String {
        val safe = seconds.coerceAtLeast(0L)
        return if (safe >= 60L) "${safe / 60L}m ${safe % 60L}s" else "${safe}s"
    }
}

/**
 * Symmetric UI debounce for transient thermal stage changes (`NOMINAL <-> PREDICTIVE_SOFT_TAPER`).
 * Never delays `HARD_THERMAL_LIMITED`.
 */
class ThermalStageDebouncer(private val debounceMs: Long = THERMAL_DEBOUNCE_MS) {
    private var displayed: ThermalStage = ThermalStage.NOMINAL
    private var pending: ThermalStage? = null
    private var pendingSinceMs: Long = 0L

    fun update(raw: ThermalStage, nowMs: Long): ThermalStage {
        if (raw == ThermalStage.HARD_THERMAL_LIMITED) {
            displayed = raw
            pending = null
            return displayed
        }
        if (raw == displayed) {
            pending = null
            return displayed
        }
        if (pending != raw) {
            pending = raw
            pendingSinceMs = nowMs
            return displayed
        }
        if (nowMs - pendingSinceMs >= debounceMs) {
            displayed = raw
            pending = null
        }
        return displayed
    }
}

interface FasRepository {
    suspend fun getSnapshot(): Result<DaemonSnapshot>
    suspend fun getConfig(): Result<FasConfig>
    suspend fun getGames(): Result<List<GameProfileEntry>>
    suspend fun getLogs(limit: Int): Result<List<String>>
    suspend fun getSessions(limit: Int): Result<List<SessionSummary>>
    suspend fun getSessionScorecards(): Result<List<SessionScorecard>>
    suspend fun getHardwareReport(): Result<HardwareCapabilitiesReport>
    suspend fun setOperatingMode(mode: OperatingMode): Result<String>
    suspend fun setProfile(profile: FasProfile): Result<String>
    suspend fun updateProfileTuning(profile: FasProfile, tuning: ProfileTuning): Result<String>
    suspend fun setControlMode(mode: com.garnet.fas.manager.data.ControlLawMode): Result<String>
    suspend fun setEbpfEnabled(enabled: Boolean): Result<String>
    suspend fun setActivationTier(tier: ActivationTier): Result<String>
    suspend fun setSystemProfileMode(mode: SystemProfileMode): Result<String>
    suspend fun setDisableAllTweaks(disabled: Boolean): Result<String>
    suspend fun setMacroConfig(macroOrch: com.garnet.fas.manager.data.MacroConfig): Result<String>
    suspend fun upsertGame(game: GameProfileEntry): Result<String>
    suspend fun exportDiagnosticReport(): Result<Pair<String, String>>
    suspend fun safeDisable(): Result<String>
    // v4.1.0 session history & bounded export methods (safe defaults for older fakes/tests).
    suspend fun listSessionsPaged(
        offset: Int = 0,
        limit: Int = 20,
        beforeStartedMs: Long? = null,
        beforeSessionId: String? = null,
        snapshotMaxStartedMs: Long? = null,
        snapshotMaxSessionId: String? = null
    ): Result<com.garnet.fas.manager.data.SessionPageResult> =
        Result.success(com.garnet.fas.manager.data.SessionPageResult(emptyList(), 0))
    suspend fun getActiveSession(): Result<com.garnet.fas.manager.data.ActiveSessionStatus> =
        Result.success(com.garnet.fas.manager.data.ActiveSessionStatus())
    suspend fun startManualSession(pkg: String): Result<String> = Result.failure(UnsupportedOperationException())
    suspend fun stopManualSession(sessionId: String? = null): Result<String> = Result.failure(UnsupportedOperationException())
    suspend fun setSessionRecordingMode(
        recordSessions: Boolean,
        mode: com.garnet.fas.manager.data.SessionRecordingMode
    ): Result<String> = Result.failure(UnsupportedOperationException())
    suspend fun getSessionDetail(sessionId: String): Result<SessionSummary> = Result.failure(UnsupportedOperationException())
    suspend fun readSessionChunk(
        sessionId: String,
        fileKind: String,
        offset: Long,
        maxBytes: Int = 24 * 1024
    ): Result<com.garnet.fas.manager.data.SessionChunkPayload> = Result.failure(UnsupportedOperationException())
    suspend fun readLogChunk(
        offset: Long,
        maxBytes: Int = 24 * 1024
    ): Result<com.garnet.fas.manager.data.SessionChunkPayload> = Result.failure(UnsupportedOperationException())
    suspend fun getRecordingStorageStatus(): Result<com.garnet.fas.manager.data.RecordingStorageStatus> =
        Result.success(com.garnet.fas.manager.data.RecordingStorageStatus())
}
