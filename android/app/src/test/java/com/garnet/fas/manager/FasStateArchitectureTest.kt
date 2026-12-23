package com.garnet.fas.manager

import com.garnet.fas.manager.data.ActivationTier
import com.garnet.fas.manager.data.ControlLawMode
import com.garnet.fas.manager.data.DaemonSnapshot
import com.garnet.fas.manager.data.FasConfig
import com.garnet.fas.manager.data.FasProfile
import com.garnet.fas.manager.data.FrameMetrics
import com.garnet.fas.manager.data.FrameSourceKind
import com.garnet.fas.manager.data.GameProfileEntry
import com.garnet.fas.manager.data.GeneralConfig
import com.garnet.fas.manager.data.HardwareCapabilitiesReport
import com.garnet.fas.manager.data.MacroConfig
import com.garnet.fas.manager.data.MetricConfidence
import com.garnet.fas.manager.data.OperatingMode
import com.garnet.fas.manager.data.ProfileTuning
import com.garnet.fas.manager.data.SessionScorecard
import com.garnet.fas.manager.data.SessionSummary
import com.garnet.fas.manager.data.SystemProfileMode
import com.garnet.fas.manager.data.ThermalStage
import com.garnet.fas.manager.data.ThermalTelemetry
import com.garnet.fas.manager.viewmodel.BoostModeChoice
import com.garnet.fas.manager.viewmodel.FasRepository
import com.garnet.fas.manager.viewmodel.FasStateController
import com.garnet.fas.manager.viewmodel.MetricFormatter
import com.garnet.fas.manager.viewmodel.MutationCommand
import com.garnet.fas.manager.viewmodel.MutationResult
import com.garnet.fas.manager.viewmodel.PerformanceProfileChoice
import com.garnet.fas.manager.viewmodel.SessionHistoryFilter
import com.garnet.fas.manager.viewmodel.ThermalStageDebouncer
import com.garnet.fas.manager.viewmodel.TuneStateMapper
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

private class FakeFasRepository : FasRepository {
    var snapshotResult: Result<DaemonSnapshot> = Result.success(DaemonSnapshot(engine_version = "3.2.0"))
    var configResult: Result<FasConfig> = Result.success(FasConfig())
    var gamesResult: Result<List<GameProfileEntry>> = Result.success(emptyList())
    var failSystemProfile: Boolean = false
    var failProfile: Boolean = false
    var failTier: Boolean = false
    var failMode: Boolean = false
    var pendingSnapshotDeferred: CompletableDeferred<Result<DaemonSnapshot>>? = null
    val calls = mutableListOf<String>()

    override suspend fun getSnapshot(): Result<DaemonSnapshot> {
        val d = pendingSnapshotDeferred
        if (d != null) {
            pendingSnapshotDeferred = null
            return d.await()
        }
        return snapshotResult
    }

    override suspend fun getConfig(): Result<FasConfig> = configResult
    override suspend fun getGames(): Result<List<GameProfileEntry>> = gamesResult
    override suspend fun getLogs(limit: Int): Result<List<String>> = Result.success(emptyList())
    override suspend fun getSessions(limit: Int): Result<List<SessionSummary>> = Result.success(emptyList())
    override suspend fun getSessionScorecards(): Result<List<SessionScorecard>> = Result.success(emptyList())
    override suspend fun getHardwareReport(): Result<HardwareCapabilitiesReport> =
        Result.success(HardwareCapabilitiesReport(codename = "garnet"))

    override suspend fun setOperatingMode(mode: OperatingMode): Result<String> {
        calls.add("mode:$mode")
        return if (failMode) Result.failure(IllegalStateException("mode failed")) else Result.success("ok")
    }

    override suspend fun setProfile(profile: FasProfile): Result<String> {
        calls.add("profile:$profile")
        return if (failProfile) Result.failure(IllegalStateException("profile failed")) else Result.success("ok")
    }

    override suspend fun updateProfileTuning(profile: FasProfile, tuning: ProfileTuning): Result<String> {
        calls.add("tuning:$profile")
        return Result.success("ok")
    }

    override suspend fun setControlMode(mode: ControlLawMode): Result<String> {
        calls.add("control:$mode")
        return Result.success("ok")
    }

    override suspend fun setEbpfEnabled(enabled: Boolean): Result<String> {
        calls.add("ebpf:$enabled")
        return Result.success("ok")
    }

    override suspend fun setActivationTier(tier: ActivationTier): Result<String> {
        calls.add("tier:$tier")
        return if (failTier) Result.failure(IllegalStateException("tier failed")) else Result.success("ok")
    }

    override suspend fun setSystemProfileMode(mode: SystemProfileMode): Result<String> {
        calls.add("sysprof:$mode")
        return if (failSystemProfile) Result.failure(IllegalStateException("sysprof failed")) else Result.success("ok")
    }

    override suspend fun setDisableAllTweaks(disabled: Boolean): Result<String> {
        calls.add("pause:$disabled")
        return Result.success("ok")
    }

    override suspend fun setMacroConfig(macroOrch: MacroConfig): Result<String> {
        calls.add("macro")
        return Result.success("ok")
    }

    override suspend fun upsertGame(game: GameProfileEntry): Result<String> {
        calls.add("upsert:${game.pkg}")
        return Result.success("ok")
    }

    override suspend fun exportDiagnosticReport(): Result<Pair<String, String>> =
        Result.success("/tmp/report.json" to "{}")

    override suspend fun safeDisable(): Result<String> {
        calls.add("safe_disable")
        return Result.success("ok")
    }
}

class FasStateArchitectureTest {

    @Test
    fun boostModeMappingMatchesBackendContract() {
        val smartFromMonitor = TuneStateMapper.planBoostModeCommands(
            BoostModeChoice.SMART_BOOST,
            ActivationTier.MONITOR_ONLY
        )
        assertEquals(
            listOf(
                MutationCommand.SetActivationTier(ActivationTier.AUTONOMOUS),
                MutationCommand.SetOperatingMode(OperatingMode.ADAPTIVE)
            ),
            smartFromMonitor
        )

        val smartFromControlled = TuneStateMapper.planBoostModeCommands(
            BoostModeChoice.SMART_BOOST,
            ActivationTier.CONTROLLED
        )
        assertEquals(
            listOf(MutationCommand.SetOperatingMode(OperatingMode.ADAPTIVE)),
            smartFromControlled
        )

        assertEquals(
            listOf(
                MutationCommand.SetActivationTier(ActivationTier.MONITOR_ONLY),
                MutationCommand.SetOperatingMode(OperatingMode.MONITORING_ONLY)
            ),
            TuneStateMapper.planBoostModeCommands(BoostModeChoice.MONITOR_ONLY, ActivationTier.AUTONOMOUS)
        )

        assertEquals(
            listOf(MutationCommand.SetOperatingMode(OperatingMode.DISABLED)),
            TuneStateMapper.planBoostModeCommands(BoostModeChoice.OFF, ActivationTier.AUTONOMOUS)
        )
    }

    @Test
    fun adaptiveForcesAutonomousOnlyWhenBoostActive() {
        val cmdsActive = TuneStateMapper.planProfileCommands(
            PerformanceProfileChoice.ADAPTIVE,
            ActivationTier.CONTROLLED,
            OperatingMode.ADAPTIVE
        )
        assertEquals(
            listOf(
                MutationCommand.SetActivationTier(ActivationTier.AUTONOMOUS),
                MutationCommand.SetSystemProfileMode(SystemProfileMode.AUTO)
            ),
            cmdsActive
        )

        val cmdsMonitorOnly = TuneStateMapper.planProfileCommands(
            PerformanceProfileChoice.ADAPTIVE,
            ActivationTier.MONITOR_ONLY,
            OperatingMode.MONITORING_ONLY
        )
        assertEquals(
            listOf(MutationCommand.SetSystemProfileMode(SystemProfileMode.AUTO)),
            cmdsMonitorOnly
        )

        val cmdsOff = TuneStateMapper.planProfileCommands(
            PerformanceProfileChoice.ADAPTIVE,
            ActivationTier.CONTROLLED,
            OperatingMode.DISABLED
        )
        assertEquals(
            listOf(MutationCommand.SetSystemProfileMode(SystemProfileMode.AUTO)),
            cmdsOff
        )
    }

    @Test
    fun manualPresetsPreserveControlledTier() {
        listOf(
            PerformanceProfileChoice.BATTERY_SAVER to Pair(SystemProfileMode.ECO, FasProfile.BALANCED),
            PerformanceProfileChoice.BALANCED to Pair(SystemProfileMode.BALANCED, FasProfile.BALANCED),
            PerformanceProfileChoice.GAMING to Pair(SystemProfileMode.GAMING, FasProfile.GAMING),
            PerformanceProfileChoice.COMPETITIVE to Pair(SystemProfileMode.GAMING, FasProfile.COMPETITIVE)
        ).forEach { (choice, expected) ->
            val cmds = TuneStateMapper.planProfileCommands(
                choice,
                ActivationTier.CONTROLLED,
                OperatingMode.ADAPTIVE
            )
            assertFalse(cmds.any { it is MutationCommand.SetActivationTier })
            assertFalse(cmds.any { it is MutationCommand.SetOperatingMode })
            assertEquals(
                listOf(
                    MutationCommand.SetSystemProfileMode(expected.first),
                    MutationCommand.SetProfile(expected.second)
                ),
                cmds
            )
        }
    }

    @Test
    fun partialFailureReportedHonestlyOnSequentialPresetCommands() = runTest {
        val repo = FakeFasRepository().apply {
            configResult = Result.success(
                FasConfig(
                    general = GeneralConfig(
                        operating_mode = OperatingMode.ADAPTIVE,
                        activation_tier = ActivationTier.CONTROLLED,
                        system_profile_mode = SystemProfileMode.BALANCED,
                        profile = FasProfile.BALANCED
                    )
                )
            )
            failProfile = true
        }
        val controller = FasStateController(repo)
        controller.refreshSecondaryData()

        controller.selectPerformanceProfile(PerformanceProfileChoice.COMPETITIVE)

        val mr = controller.uiState.value.mutation.lastResult
        assertTrue(mr is MutationResult.PartialFailure)
        mr as MutationResult.PartialFailure
        assertEquals(listOf("system_profile=gaming"), mr.appliedSteps)
        assertEquals(listOf("profile=competitive"), mr.failedSteps)
    }

    @Test
    fun staleSnapshotDoesNotOverwriteNewerMutationAndDirtyDraftSurvivesRefresh() = runTest {
        val repo = FakeFasRepository()
        val deferred = CompletableDeferred<Result<DaemonSnapshot>>()
        repo.pendingSnapshotDeferred = deferred
        val controller = FasStateController(repo)

        val pollJob = async { controller.refreshSnapshotOnce(fetchSecondaryIfMissing = false) }
        testScheduler.runCurrent()

        repo.snapshotResult = Result.success(
            DaemonSnapshot(engine_version = "3.2.0", operating_mode = OperatingMode.ADAPTIVE)
        )
        controller.updateTuneDraftCustom(ProfileTuning(target_fps = 90, sensitivity = 0.55))
        controller.setOperatingMode(OperatingMode.ADAPTIVE)
        deferred.complete(
            Result.success(
                DaemonSnapshot(
                    engine_version = "3.2.0",
                    operating_mode = OperatingMode.DISABLED
                )
            )
        )
        pollJob.await()

        val draft = controller.uiState.value.editDraft.tuneDraft
        assertEquals(90, draft?.customTuning?.target_fps)
        assertTrue(draft?.isDirty == true)
        assertEquals(OperatingMode.ADAPTIVE, controller.uiState.value.liveTelemetry.snapshot?.operating_mode)
    }

    @Test
    fun offlineMutationSurfacesFailureClearly() = runTest {
        val repo = FakeFasRepository().apply { failMode = true }
        val controller = FasStateController(repo)

        controller.setOperatingMode(OperatingMode.ADAPTIVE)

        assertTrue(controller.uiState.value.mutation.lastResult is MutationResult.Failed)
        assertEquals("mode failed", controller.uiState.value.errorBanner)
    }

    @Test
    fun gameDraftTracksDirtyStateAndResetsOnlyWhenCleared() {
        val repo = FakeFasRepository()
        val controller = FasStateController(repo)
        val original = GameProfileEntry(pkg = "com.example.game", display_name = "Example", target_fps = 60)

        controller.openGameDraft(original)
        assertFalse(controller.uiState.value.editDraft.gameDraft!!.isDirty)

        controller.updateGameDraft(original.copy(target_fps = 120))
        assertTrue(controller.uiState.value.editDraft.gameDraft!!.isDirty)

        controller.clearGameDraft()
        assertNull(controller.uiState.value.editDraft.gameDraft)
    }

    @Test
    fun sessionHistoryFilterHidesUnder60sAndKeepsExact60sNonDestructively() {
        val records = listOf(
            SessionScorecard(pkg = "a", duration_s = 59),
            SessionScorecard(pkg = "b", duration_s = 60),
            SessionScorecard(pkg = "c", duration_s = 125)
        )
        val defaultVisible = SessionHistoryFilter.filterSessions(records, showShort = false)
        assertEquals(listOf("b", "c"), defaultVisible.map { it.pkg })
        assertEquals(1, SessionHistoryFilter.countHiddenShort(records))

        val allVisible = SessionHistoryFilter.filterSessions(records, showShort = true)
        assertEquals(listOf("a", "b", "c"), allVisible.map { it.pkg })
        assertEquals(3, records.size)
    }

    @Test
    fun metricTruthfulnessAndThermalDebouncerRules() {
        assertEquals("--", MetricFormatter.formatFpsValue(measured = false, value = 120.0))
        assertEquals("0.0", MetricFormatter.formatFpsValue(measured = true, value = 0.0))

        assertEquals("--", MetricFormatter.formatBatteryPower(ThermalTelemetry(battery_watts = 0f)))
        assertEquals(
            "0.0",
            MetricFormatter.formatBatteryPower(
                ThermalTelemetry(
                    battery_current_ua = 0L,
                    battery_voltage_uv = 3_900_000L,
                    battery_watts = 0.0f
                )
            )
        )
        assertEquals(
            "4.2",
            MetricFormatter.formatBatteryPower(
                ThermalTelemetry(
                    battery_current_ua = 1_100_000L,
                    battery_voltage_uv = 3_850_000L,
                    battery_watts = 4.2f
                )
            )
        )
        assertEquals(
            "+14.8",
            MetricFormatter.formatBatteryPower(
                ThermalTelemetry(
                    battery_status = "Charging",
                    battery_current_ua = -3_700_000L,
                    battery_voltage_uv = 4_000_000L,
                    battery_watts = 14.8f,
                    battery_power_dir = com.garnet.fas.manager.data.BatteryPowerDirection.CHARGING
                )
            )
        )
        assertEquals(
            "Charge",
            MetricFormatter.formatBatteryPowerLabel(
                ThermalTelemetry(battery_power_dir = com.garnet.fas.manager.data.BatteryPowerDirection.CHARGING)
            )
        )
        assertEquals(
            "4.8",
            MetricFormatter.formatBatteryPower(
                ThermalTelemetry(
                    battery_status = "Discharging",
                    battery_current_ua = -1_200_000L,
                    battery_voltage_uv = 4_000_000L,
                    battery_watts = 4.8f,
                    battery_power_dir = com.garnet.fas.manager.data.BatteryPowerDirection.DISCHARGING
                )
            )
        )
        assertEquals(
            "Draw",
            MetricFormatter.formatBatteryPowerLabel(
                ThermalTelemetry(battery_power_dir = com.garnet.fas.manager.data.BatteryPowerDirection.DISCHARGING)
            )
        )
        assertEquals(
            "Flow",
            MetricFormatter.formatBatteryPowerLabel(
                ThermalTelemetry(battery_power_dir = com.garnet.fas.manager.data.BatteryPowerDirection.ZERO)
            )
        )
        assertEquals(
            "Power",
            MetricFormatter.formatBatteryPowerLabel(
                ThermalTelemetry(battery_power_dir = com.garnet.fas.manager.data.BatteryPowerDirection.UNAVAILABLE)
            )
        )
        assertEquals(
            "0.0",
            MetricFormatter.formatBatteryPower(
                ThermalTelemetry(
                    battery_status = "Full",
                    battery_current_ua = 2_000L,
                    battery_voltage_uv = 4_200_000L,
                    battery_watts = 0.0f,
                    battery_power_dir = com.garnet.fas.manager.data.BatteryPowerDirection.ZERO
                )
            )
        )
        assertEquals(
            "--",
            MetricFormatter.formatBatteryPower(
                ThermalTelemetry(
                    battery_status = "Full",
                    battery_current_ua = 300_000L,
                    battery_voltage_uv = 4_200_000L,
                    battery_watts = 1.26f,
                    battery_power_dir = com.garnet.fas.manager.data.BatteryPowerDirection.UNAVAILABLE
                )
            )
        )
        // IPC JSON round-trip test for battery_power_dir
        val json = kotlinx.serialization.json.Json { ignoreUnknownKeys = true }
        val decoded = json.decodeFromString(
            ThermalTelemetry.serializer(),
            """{"battery_status":"Charging","battery_current_ua":-5660000,"battery_voltage_uv":4200000,"battery_watts":23.77,"battery_power_dir":"charging"}"""
        )
        assertEquals(com.garnet.fas.manager.data.BatteryPowerDirection.CHARGING, decoded.battery_power_dir)
        assertEquals("+23.8", MetricFormatter.formatBatteryPower(decoded))

        val sfSnap = DaemonSnapshot(
            frame = FrameMetrics(
                source = FrameSourceKind.SURFACE_FLINGER_PRESENTATION,
                confidence = MetricConfidence.MEASURED,
                current_fps = 120.0
            )
        )
        assertFalse(MetricFormatter.hasSeparateCurrentFps(sfSnap))

        val ebpfSnap = DaemonSnapshot(
            frame = FrameMetrics(
                source = FrameSourceKind.EBPF_QUEUE_BUFFER_SUBMISSION,
                confidence = MetricConfidence.MEASURED,
                current_fps = 118.4
            )
        )
        assertTrue(MetricFormatter.hasSeparateCurrentFps(ebpfSnap))

        val debouncer = ThermalStageDebouncer(debounceMs = 2500L)
        assertEquals(ThermalStage.NOMINAL, debouncer.update(ThermalStage.PREDICTIVE_SOFT_TAPER, 1000L))
        assertEquals(ThermalStage.NOMINAL, debouncer.update(ThermalStage.PREDICTIVE_SOFT_TAPER, 3000L))
        assertEquals(ThermalStage.PREDICTIVE_SOFT_TAPER, debouncer.update(ThermalStage.PREDICTIVE_SOFT_TAPER, 3600L))
        // Hard limit is never delayed
        assertEquals(ThermalStage.HARD_THERMAL_LIMITED, debouncer.update(ThermalStage.HARD_THERMAL_LIMITED, 3601L))

        // ThermalZone JSON round-trip + missing-field backward compatibility + fallback mapping
        val zDecoded = json.decodeFromString(
            DaemonSnapshot.serializer(),
            """{"engine_version":"3.2.3","thermal_zone":"thermal_guard"}"""
        )
        assertEquals(com.garnet.fas.manager.data.ThermalZone.THERMAL_GUARD, zDecoded.thermal_zone)
        assertEquals(
            com.garnet.fas.manager.data.ThermalZone.THERMAL_GUARD,
            MetricFormatter.resolveThermalZone(zDecoded)
        )
        val zLegacy = json.decodeFromString(
            DaemonSnapshot.serializer(),
            """{"engine_version":"3.2.2","controller_state":"thermal_limited"}"""
        )
        assertEquals(com.garnet.fas.manager.data.ThermalZone.NORMAL, zLegacy.thermal_zone)
        assertEquals(
            com.garnet.fas.manager.data.ThermalZone.THERMAL_LIMITED,
            MetricFormatter.resolveThermalZone(zLegacy)
        )
        val zNormal = json.decodeFromString(
            DaemonSnapshot.serializer(),
            """{"engine_version":"3.2.2"}"""
        )
        // Absent thermal supervisor & confidence fail closed to protective THERMAL_GUARD (never falsely NORMAL)
        assertEquals(
            com.garnet.fas.manager.data.ThermalZone.THERMAL_GUARD,
            MetricFormatter.resolveThermalZone(zNormal)
        )
        assertEquals(MetricConfidence.UNAVAILABLE, zNormal.thermal.sensor_confidence)
        assertEquals(
            com.garnet.fas.manager.data.ThermalSupervisorState.OBSERVING,
            zNormal.thermal.supervisor_state
        )
        assertEquals(false, zNormal.cpu.pressure_evidence_populated)
        assertEquals(com.garnet.fas.manager.data.SceneState.UNKNOWN, zNormal.frame.scene_state)
        assertEquals(true, zNormal.thermal.optional_dplus_blocked)
        assertEquals(true, zNormal.thermal.boost_escalation_frozen)

        val v4Payload = json.decodeFromString(
            DaemonSnapshot.serializer(),
            """{
                "engine_version":"4.0.0",
                "frame":{
                    "scene_state":"active_gameplay",
                    "dropped_events_cumulative":7,
                    "dropped_events_interval_delta":2,
                    "batch_incomplete":true,
                    "excluded_gap_count":1,
                    "excluded_gap_total_ms":420.5,
                    "thermal_zone":"thermal_limited"
                },
                "cpu":{
                    "verified_game_thread_runtime_delta_ticks":18,
                    "schedstat_available":true,
                    "schedstat_wait_delta_ns":25000000,
                    "schedstat_run_delta_ns":75000000,
                    "psi_available":true,
                    "psi_cpu_some_delta_us":19000,
                    "tier1_little_core_streak":3,
                    "tier1_little_core_sustained":true,
                    "pressure_evidence_populated":true
                },
                "thermal":{
                    "supervisor_state":"emergency_brake",
                    "emergency_brake_active":true,
                    "sensor_confidence":"measured",
                    "optional_dplus_blocked":true,
                    "boost_escalation_frozen":true,
                    "domain_freshness":[
                        {"domain":"skin","last_valid_ms":5000,"age_ms":200,"consecutive_failures":0,"state":"fresh","unchanged_120s_diagnostic":false}
                    ]
                }
            }"""
        )
        assertEquals(com.garnet.fas.manager.data.SceneState.ACTIVE_GAMEPLAY, v4Payload.frame.scene_state)
        assertEquals(7L, v4Payload.frame.dropped_events_cumulative)
        assertEquals(true, v4Payload.frame.batch_incomplete)
        assertEquals(true, v4Payload.cpu.pressure_evidence_populated)
        assertEquals(true, v4Payload.cpu.tier1_little_core_sustained)
        assertEquals(
            com.garnet.fas.manager.data.ThermalSupervisorState.EMERGENCY_BRAKE,
            v4Payload.thermal.supervisor_state
        )
        assertEquals(
            com.garnet.fas.manager.data.ThermalZone.THERMAL_LIMITED,
            MetricFormatter.resolveThermalZone(v4Payload)
        )
        assertEquals(
            com.garnet.fas.manager.data.SensorFreshnessState.FRESH,
            v4Payload.thermal.domain_freshness.first().state
        )
    }

    @Test
    fun tileStateResolverFailsClosedAcrossAllSafetyAndModeStates() {
        val resolver = com.garnet.fas.manager.tile.FasTileStateResolver
        val activeSnap = DaemonSnapshot(
            operating_mode = OperatingMode.ADAPTIVE,
            activation_tier = ActivationTier.AUTONOMOUS,
            system_profile_mode = SystemProfileMode.GAMING,
            controller_state = com.garnet.fas.manager.data.ControllerState.STABLE,
            disable_all_tweaks = false,
            thermal = ThermalTelemetry(
                supervisor_state = com.garnet.fas.manager.data.ThermalSupervisorState.NORMAL,
                sensor_confidence = MetricConfidence.MEASURED
            )
        )

        // Disconnected / null -> UNAVAILABLE
        val off = resolver.resolve(connected = false, snapshot = activeSnap)
        assertEquals(android.service.quicksettings.Tile.STATE_UNAVAILABLE, off.state)
        assertEquals("Offline", off.subtitle)
        val nullSnap = resolver.resolve(connected = true, snapshot = null)
        assertEquals(android.service.quicksettings.Tile.STATE_UNAVAILABLE, nullSnap.state)

        // Emergency Brake (via thermal flag, actuation flag, or supervisor state)
        for (s in listOf(
            activeSnap.copy(thermal = activeSnap.thermal.copy(emergency_brake_active = true)),
            activeSnap.copy(actuation = activeSnap.actuation.copy(emergency_brake_active = true)),
            activeSnap.copy(
                thermal = activeSnap.thermal.copy(
                    supervisor_state = com.garnet.fas.manager.data.ThermalSupervisorState.EMERGENCY_BRAKE
                )
            )
        )) {
            val st = resolver.resolve(true, s)
            assertEquals(android.service.quicksettings.Tile.STATE_INACTIVE, st.state)
            assertEquals("Emergency Brake", st.subtitle)
        }

        // Safe Mode, Thermal Limited, Paused, Disabled, Monitor Only
        val safe = resolver.resolve(true, activeSnap.copy(controller_state = com.garnet.fas.manager.data.ControllerState.ERROR_SAFE_MODE))
        assertEquals(android.service.quicksettings.Tile.STATE_INACTIVE, safe.state)
        assertEquals("Safe Mode", safe.subtitle)

        val tl = resolver.resolve(true, activeSnap.copy(controller_state = com.garnet.fas.manager.data.ControllerState.THERMAL_LIMITED))
        assertEquals(android.service.quicksettings.Tile.STATE_INACTIVE, tl.state)
        assertEquals("Thermal Limited", tl.subtitle)

        val paused = resolver.resolve(true, activeSnap.copy(disable_all_tweaks = true))
        assertEquals(android.service.quicksettings.Tile.STATE_INACTIVE, paused.state)
        assertEquals("Paused", paused.subtitle)

        val disabled = resolver.resolve(true, activeSnap.copy(operating_mode = OperatingMode.DISABLED))
        assertEquals(android.service.quicksettings.Tile.STATE_INACTIVE, disabled.state)
        assertEquals("Off", disabled.subtitle)

        val monOnly = resolver.resolve(true, activeSnap.copy(operating_mode = OperatingMode.MONITORING_ONLY))
        assertEquals(android.service.quicksettings.Tile.STATE_INACTIVE, monOnly.state)
        assertEquals("Monitor Only", monOnly.subtitle)

        val tierMon = resolver.resolve(true, activeSnap.copy(activation_tier = ActivationTier.MONITOR_ONLY))
        assertEquals(android.service.quicksettings.Tile.STATE_INACTIVE, tierMon.state)
        assertEquals("Monitor Only", tierMon.subtitle)

        // Manual (Controlled) and Autonomous (Standalone) active states
        val manual = resolver.resolve(true, activeSnap.copy(activation_tier = ActivationTier.CONTROLLED))
        assertEquals(android.service.quicksettings.Tile.STATE_ACTIVE, manual.state)
        assertEquals("Manual", manual.subtitle)

        val standalone = resolver.resolve(true, activeSnap)
        assertEquals(android.service.quicksettings.Tile.STATE_ACTIVE, standalone.state)
        assertEquals("Standalone", standalone.subtitle)
    }

    @Test
    fun thermalResolutionDistinguishesAllSevenSupervisorAndFreshnessStates() {
        val sup = com.garnet.fas.manager.data.ThermalSupervisorState.values()
        assertEquals(5, sup.size)

        // 1. Emergency Brake -> THERMAL_LIMITED + "Emergency Brake"
        val em = DaemonSnapshot(
            thermal = ThermalTelemetry(
                supervisor_state = com.garnet.fas.manager.data.ThermalSupervisorState.EMERGENCY_BRAKE,
                emergency_brake_active = true,
                sensor_confidence = MetricConfidence.MEASURED
            )
        )
        assertEquals(com.garnet.fas.manager.data.ThermalZone.THERMAL_LIMITED, MetricFormatter.resolveThermalZone(em))
        assertEquals("Emergency Brake", MetricFormatter.resolveThermalDisplayLabel(em))

        // 2. Warning -> THERMAL_GUARD + "Warning (diag)"
        val warn = DaemonSnapshot(
            thermal = ThermalTelemetry(
                supervisor_state = com.garnet.fas.manager.data.ThermalSupervisorState.WARNING,
                sensor_confidence = MetricConfidence.MEASURED
            )
        )
        assertEquals(com.garnet.fas.manager.data.ThermalZone.THERMAL_GUARD, MetricFormatter.resolveThermalZone(warn))
        assertEquals("Warning (diag)", MetricFormatter.resolveThermalDisplayLabel(warn))

        // 3. Stale Hold -> THERMAL_GUARD + "Stale Hold"
        val stale = DaemonSnapshot(
            thermal = ThermalTelemetry(
                supervisor_state = com.garnet.fas.manager.data.ThermalSupervisorState.STALE_HOLD,
                sensor_confidence = MetricConfidence.ESTIMATED
            )
        )
        assertEquals(com.garnet.fas.manager.data.ThermalZone.THERMAL_GUARD, MetricFormatter.resolveThermalZone(stale))
        assertEquals("Stale Hold", MetricFormatter.resolveThermalDisplayLabel(stale))

        // 4. Unavailable sensor confidence -> THERMAL_GUARD + "Sensors Unavailable" (NOT Emergency Brake, NOT NORMAL)
        val unavailConf = DaemonSnapshot(
            thermal = ThermalTelemetry(
                supervisor_state = com.garnet.fas.manager.data.ThermalSupervisorState.NORMAL,
                sensor_confidence = MetricConfidence.UNAVAILABLE
            )
        )
        assertEquals(com.garnet.fas.manager.data.ThermalZone.THERMAL_GUARD, MetricFormatter.resolveThermalZone(unavailConf))
        assertEquals("Sensors Unavailable", MetricFormatter.resolveThermalDisplayLabel(unavailConf))

        // 5. Non-empty unavailable_domains -> THERMAL_GUARD + "Sensors Unavailable"
        val unavailDom = DaemonSnapshot(
            thermal = ThermalTelemetry(
                supervisor_state = com.garnet.fas.manager.data.ThermalSupervisorState.NORMAL,
                sensor_confidence = MetricConfidence.ESTIMATED,
                unavailable_domains = listOf("skin")
            )
        )
        assertEquals(com.garnet.fas.manager.data.ThermalZone.THERMAL_GUARD, MetricFormatter.resolveThermalZone(unavailDom))
        assertEquals("Sensors Unavailable", MetricFormatter.resolveThermalDisplayLabel(unavailDom))

        // 6. Observing with unavailable data -> THERMAL_GUARD + "Observing (unavailable)"
        val obsUnavail = DaemonSnapshot(
            thermal = ThermalTelemetry(
                supervisor_state = com.garnet.fas.manager.data.ThermalSupervisorState.OBSERVING,
                startup_grace_active = true,
                sensor_confidence = MetricConfidence.UNAVAILABLE
            )
        )
        assertEquals(com.garnet.fas.manager.data.ThermalZone.THERMAL_GUARD, MetricFormatter.resolveThermalZone(obsUnavail))
        assertEquals("Observing (unavailable)", MetricFormatter.resolveThermalDisplayLabel(obsUnavail))

        // 7. Normal with healthy available data -> NORMAL + "Normal"
        val normal = DaemonSnapshot(
            thermal = ThermalTelemetry(
                supervisor_state = com.garnet.fas.manager.data.ThermalSupervisorState.NORMAL,
                sensor_confidence = MetricConfidence.MEASURED
            )
        )
        assertEquals(com.garnet.fas.manager.data.ThermalZone.NORMAL, MetricFormatter.resolveThermalZone(normal))
        assertEquals("Normal", MetricFormatter.resolveThermalDisplayLabel(normal))
    }
}
