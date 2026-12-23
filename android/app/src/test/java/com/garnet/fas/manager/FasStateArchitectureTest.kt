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
        assertEquals(
            com.garnet.fas.manager.data.ThermalZone.NORMAL,
            MetricFormatter.resolveThermalZone(zNormal)
        )
    }
}
