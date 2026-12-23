package com.garnet.fas.manager

import android.content.ClipboardManager
import android.content.Context
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.core.app.ApplicationProvider
import com.garnet.fas.manager.data.ActiveSessionStatus
import com.garnet.fas.manager.data.SessionChunkPayload
import com.garnet.fas.manager.data.SessionPageResult
import com.garnet.fas.manager.data.SessionRecordingMode
import com.garnet.fas.manager.data.SessionSummary
import com.garnet.fas.manager.export.SessionCsvParser
import com.garnet.fas.manager.ui.screens.HistoryScreen
import com.garnet.fas.manager.ui.screens.SessionDetailScreen
import com.garnet.fas.manager.ui.theme.GarnetFasTheme
import com.garnet.fas.manager.viewmodel.FasRepository
import com.garnet.fas.manager.viewmodel.FasStateController
import com.garnet.fas.manager.viewmodel.FasUiState
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

private class FormatLookupFakeRepo(
    private val sessions: List<SessionSummary>,
    private val schemaBySession: Map<String, Result<SessionChunkPayload>>,
    val requestedChunks: MutableList<Triple<String, Long, Int>> = mutableListOf()
) : FasRepository {
    override suspend fun getSnapshot() = error("unused")
    override suspend fun getConfig() = error("unused")
    override suspend fun getGames() = error("unused")
    override suspend fun getLogs(limit: Int) = error("unused")
    override suspend fun getSessions(limit: Int) = Result.success(sessions.take(limit))
    override suspend fun getSessionScorecards() = error("unused")
    override suspend fun getHardwareReport() = error("unused")
    override suspend fun setOperatingMode(mode: com.garnet.fas.manager.data.OperatingMode) = error("unused")
    override suspend fun setProfile(profile: com.garnet.fas.manager.data.FasProfile) = error("unused")
    override suspend fun updateProfileTuning(profile: com.garnet.fas.manager.data.FasProfile, tuning: com.garnet.fas.manager.data.ProfileTuning) = error("unused")
    override suspend fun setControlMode(mode: com.garnet.fas.manager.data.ControlLawMode) = error("unused")
    override suspend fun setEbpfEnabled(enabled: Boolean) = error("unused")
    override suspend fun setActivationTier(tier: com.garnet.fas.manager.data.ActivationTier) = error("unused")
    override suspend fun setSystemProfileMode(mode: com.garnet.fas.manager.data.SystemProfileMode) = error("unused")
    override suspend fun setDisableAllTweaks(disabled: Boolean) = error("unused")
    override suspend fun setMacroConfig(macroOrch: com.garnet.fas.manager.data.MacroConfig) = error("unused")
    override suspend fun upsertGame(game: com.garnet.fas.manager.data.GameProfileEntry) = error("unused")
    override suspend fun exportDiagnosticReport() = error("unused")
    override suspend fun safeDisable() = error("unused")

    override suspend fun getActiveSession(): Result<ActiveSessionStatus> =
        Result.success(ActiveSessionStatus(state = "idle", recording_mode = SessionRecordingMode.AUTO_ACTIVE_GAME_USE))

    override suspend fun listSessionsPaged(
        offset: Int,
        limit: Int,
        beforeStartedMs: Long?,
        beforeSessionId: String?,
        snapshotMaxStartedMs: Long?,
        snapshotMaxSessionId: String?
    ): Result<SessionPageResult> {
        val slice = sessions.drop(offset).take(limit)
        return Result.success(
            SessionPageResult(
                sessions = slice,
                totalSessions = sessions.size,
                hasMore = offset + slice.size < sessions.size
            )
        )
    }

    override suspend fun readSessionChunk(
        sessionId: String,
        fileKind: String,
        offset: Long,
        maxBytes: Int
    ): Result<SessionChunkPayload> {
        requestedChunks.add(Triple(sessionId, offset, maxBytes))
        return schemaBySession[sessionId]
            ?: Result.failure(NoSuchElementException("missing CSV for $sessionId"))
    }
}

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h800dp-mdpi")
class HistoryIdentificationUxTest {

    @get:Rule
    val composeRule = createComposeRule()

    companion object {
        // Exact header fixtures copied from engine/src/diagnostics/recorder.rs.
        const val HEADER_20 =
            "timestamp_ms,state,bottleneck,avg_fps,low_1pct_fps,low_0_1pct_fps,p95_ms,p99_ms,missed_ratio,cpu_little_pct,cpu_big_pct,gpu_util_pct,gpu_freq_mhz,cpu_temp_c,gpu_temp_c,uclamp_min,big_min_cpus,daemon_rss_kb,max_big_core_pct,thermal_taper_scale"
        const val HEADER_38 =
            "timestamp_ms,state,bottleneck,avg_fps,low_1pct_fps,low_0_1pct_fps,p95_ms,p99_ms,missed_ratio,cpu_little_pct,cpu_big_pct,gpu_util_pct,gpu_freq_mhz,cpu_temp_c,gpu_temp_c,uclamp_min,big_min_cpus,daemon_rss_kb,max_big_core_pct,thermal_taper_scale,elapsed_realtime_ms,sample_dt_ms,skin_c,battery_c,thermal_throttling_active,cooling_reasons,gpu_thermal_pwrlevel,cpu_max_sensor,sensor_confidence,thermal_recovery_blockers,effective_uclamp_active,bottleneck_flags,battery_watts,battery_power_dir,battery_status,battery_current_ua,battery_voltage_uv,usb_online"
        const val HEADER_41 =
            "timestamp_ms,state,bottleneck,avg_fps,low_1pct_fps,low_0_1pct_fps,p95_ms,p99_ms,missed_ratio,cpu_little_pct,cpu_big_pct,gpu_util_pct,gpu_freq_mhz,cpu_temp_c,gpu_temp_c,uclamp_min,big_min_cpus,daemon_rss_kb,max_big_core_pct,thermal_taper_scale,elapsed_realtime_ms,sample_dt_ms,skin_c,battery_c,thermal_throttling_active,cooling_reasons,gpu_thermal_pwrlevel,cpu_max_sensor,sensor_confidence,thermal_recovery_blockers,effective_uclamp_active,bottleneck_flags,battery_watts,battery_power_dir,battery_status,battery_current_ua,battery_voltage_uv,usb_online,thermal_zone,thermal_guard_blockers,vendor_cap_reasons"
        const val HEADER_53 =
            "timestamp_ms,state,bottleneck,avg_fps,low_1pct_fps,low_0_1pct_fps,p95_ms,p99_ms,missed_ratio,cpu_little_pct,cpu_big_pct,gpu_util_pct,gpu_freq_mhz,cpu_temp_c,gpu_temp_c,uclamp_min,big_min_cpus,daemon_rss_kb,max_big_core_pct,thermal_taper_scale,elapsed_realtime_ms,sample_dt_ms,skin_c,battery_c,thermal_throttling_active,cooling_reasons,gpu_thermal_pwrlevel,cpu_max_sensor,sensor_confidence,thermal_recovery_blockers,effective_uclamp_active,bottleneck_flags,battery_watts,battery_power_dir,battery_status,battery_current_ua,battery_voltage_uv,usb_online,thermal_zone,thermal_guard_blockers,vendor_cap_reasons,dropped_events_delta,batch_incomplete,scene_state,pressure_evidence_populated,schedstat_wait_ratio,psi_some_delta_us,supervisor_state,emergency_brake_active,applied_uclamp_min,clamped_tids_count,battery_level_pct,phase"

        fun makeSession(
            id: String,
            startedMs: Long,
            endedMs: Long,
            displayName: String = "Mobile Legends: Bang Bang",
            qualification: String = "legacy_unverified",
            status: String = "legacy",
            schemaVersion: Int = 0
        ) = SessionSummary(
            session_id = id,
            pkg = "com.mobile.legends",
            display_name = displayName,
            started_ms = startedMs,
            ended_ms = endedMs,
            samples = 120,
            avg_fps = 118.3,
            low_1pct_fps = 55.4,
            p95_frame_time_ms = 11.5,
            p99_frame_time_ms = 13.4,
            max_cpu_c = 77.7,
            max_gpu_c = 72.0,
            mode = "Adaptive",
            profile = "Competitive",
            csv_path = "/data/adb/garnet-fas/diagnostics/sessions/$id.csv",
            schema_version = schemaVersion,
            status = status,
            qualification_source = qualification
        )
    }

    @Test
    fun formatLabelsMatchActualCsvHeadersAndRejectMalformed() {
        assertEquals("Legacy · 20 data fields", SessionCsvParser.formatDisplayLabel(SessionCsvParser.parse(HEADER_20)))
        assertEquals("Legacy (v3.2.2) · 38 data fields", SessionCsvParser.formatDisplayLabel(SessionCsvParser.parse(HEADER_38)))
        assertEquals("v4.0.0 · 41 data fields", SessionCsvParser.formatDisplayLabel(SessionCsvParser.parse(HEADER_41)))
        assertEquals("v4.1.0 · 53 data fields", SessionCsvParser.formatDisplayLabel(SessionCsvParser.parse(HEADER_53)))

        // Server metadata format ("label:cols")
        assertEquals("Legacy · 20 data fields", SessionCsvParser.formatDisplayLabelFromSchema("legacy_20:20"))
        assertEquals("Legacy (v3.2.2) · 38 data fields", SessionCsvParser.formatDisplayLabelFromSchema("v3.2.2:38"))
        assertEquals("v4.0.0 · 41 data fields", SessionCsvParser.formatDisplayLabelFromSchema("v4.0.0:41"))
        assertEquals("v4.1.0 · 53 data fields", SessionCsvParser.formatDisplayLabelFromSchema("v4.1.0:53"))

        // Malformed, blank, missing, unknown, and mismatched counts must always yield "Unknown"
        assertEquals("Unknown", SessionCsvParser.formatDisplayLabel(null, null))
        assertEquals("Unknown", SessionCsvParser.formatDisplayLabel(SessionCsvParser.parse("")))
        assertEquals("Unknown", SessionCsvParser.formatDisplayLabel(SessionCsvParser.parse("foo,bar,baz")))
        assertEquals("Unknown", SessionCsvParser.formatDisplayLabel(SessionCsvParser.parse(",".repeat(19))))
        assertEquals("Unknown", SessionCsvParser.formatDisplayLabelFromSchema("unknown:12"))
        assertEquals("Unknown", SessionCsvParser.formatDisplayLabelFromSchema("v4.1.0:20"))
        assertEquals("Unknown", SessionCsvParser.formatDisplayLabelFromSchema("legacy_20:38"))
        assertEquals("Unknown", SessionCsvParser.formatDisplayLabelFromSchema("corrupt:abc:1"))
    }

    @Test
    fun shortIdSuffixUsesLast10CharsAndPreservesShortIds() {
        val sA = makeSession("session_com_mobile_legends_1797777276400", 1797777276400L, 1797777329495L)
        val sB = makeSession("session_com_mobile_legends_1797999735117", 1797999735117L, 1798002565704L)
        val sShort = makeSession("short_id", 1000L, 2000L)
        assertEquals("…7777276400", sA.shortIdSuffix())
        assertEquals("…7999735117", sB.shortIdSuffix())
        assertEquals("short_id", sShort.shortIdSuffix())
        assertTrue(sA.shortIdSuffix() != sB.shortIdSuffix())
    }

    @Test
    fun refreshHistoryLoadsBoundedHeaderMetadataAndHandlesMissingCsv() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val sA = makeSession("session_com_mobile_legends_1797777276400", 1797777276400L, 1797777329495L)
        val sB = makeSession("session_com_mobile_legends_1797999735117", 1797999735117L, 1798002565704L)
        val sMissing = makeSession("session_com_mobile_legends_1798000000000", 1798000000000L, 1798000060000L)

        val repo = FormatLookupFakeRepo(
            sessions = listOf(sB, sMissing, sA),
            schemaBySession = mapOf(
                sA.session_id to Result.success(SessionChunkPayload(sA.session_id, "csv", 0, 100, false, "dA==", csv_schema = "legacy_20:20")),
                sB.session_id to Result.success(SessionChunkPayload(sB.session_id, "csv", 0, 200, false, "dA==", csv_schema = "v3.2.2:38"))
                // sMissing intentionally absent -> Result.failure
            )
        )
        val controller = FasStateController(repo, ioDispatcher = dispatcher)
        controller.refreshHistory(reset = true, pageSize = 20)
        testScheduler.advanceUntilIdle()

        val formats = controller.uiState.value.sessionFormats
        assertEquals("legacy_20:20", formats[sA.session_id])
        assertEquals("v3.2.2:38", formats[sB.session_id])
        assertEquals("unknown:0", formats[sMissing.session_id])
        // Every header lookup must request offset=0 and maxBytes=1 (never reading full CSV).
        assertTrue(repo.requestedChunks.isNotEmpty())
        assertTrue(repo.requestedChunks.all { (_, offset, maxBytes) -> offset == 0L && maxBytes == 1 })
    }

    @Test
    fun historyCardsDistinguishSimilarSessionsOnNarrowScreenAndPreservePaginationAndBadges() {
        val sB = makeSession(
            id = "session_com_mobile_legends_1797999735117",
            startedMs = 1797999735117L,
            endedMs = 1798002565704L,
            displayName = "Mobile Legends: Bang Bang Ultra Long Edition Name"
        )
        val sA = makeSession(
            id = "session_com_mobile_legends_1797777276400",
            startedMs = 1797777276400L,
            endedMs = 1797777329495L,
            displayName = "Mobile Legends: Bang Bang Ultra Long Edition Name"
        )
        val sAuto = makeSession(
            id = "session_com_mobile_legends_1798100000000",
            startedMs = 1798100000000L,
            endedMs = 1798100120000L,
            qualification = "active_game_use_auto",
            status = "completed",
            schemaVersion = 410
        )
        val state = FasUiState(
            historySessions = listOf(sAuto, sB, sA),
            totalHistorySessions = 69,
            sessionFormats = mapOf(
                sAuto.session_id to "v4.1.0:53",
                sB.session_id to "v3.2.2:38",
                sA.session_id to "legacy_20:20"
            )
        )
        composeRule.setContent {
            GarnetFasTheme {
                HistoryScreen(
                    state = state,
                    onRefreshHistory = {},
                    onStartManual = {},
                    onStopManual = {},
                    onSetRecordingMode = { _, _ -> },
                    onOpenDetail = {},
                    onExportSessions = { _, _ -> },
                    onExportAll = {},
                    onExportLogs = {},
                    onCancelExport = {}
                )
            }
        }
        composeRule.onNodeWithTag("history_screen").performScrollToNode(hasTestTag("session_card_${sAuto.session_id}"))
        composeRule.onNodeWithTag("session_id_suffix_${sAuto.session_id}", useUnmergedTree = true)
            .assertTextContains("…8100000000", substring = true)
        composeRule.onNodeWithTag("session_format_${sAuto.session_id}", useUnmergedTree = true)
            .assertTextContains("v4.1.0 · 53 data fields", substring = true)
        composeRule.onNodeWithText("Active Game Use (Auto-Qualified)", useUnmergedTree = true).assertIsDisplayed()

        composeRule.onNodeWithTag("history_screen").performScrollToNode(hasTestTag("session_card_${sB.session_id}"))
        composeRule.onNodeWithTag("session_id_suffix_${sB.session_id}", useUnmergedTree = true)
            .assertTextContains("…7999735117", substring = true)
        composeRule.onNodeWithTag("session_format_${sB.session_id}", useUnmergedTree = true)
            .assertTextContains("Legacy (v3.2.2) · 38 data fields", substring = true)

        composeRule.onNodeWithTag("history_screen").performScrollToNode(hasTestTag("session_card_${sA.session_id}"))
        composeRule.onNodeWithTag("session_id_suffix_${sA.session_id}", useUnmergedTree = true)
            .assertTextContains("…7777276400", substring = true)
        composeRule.onNodeWithTag("session_format_${sA.session_id}", useUnmergedTree = true)
            .assertTextContains("Legacy · 20 data fields", substring = true)

        composeRule.onNodeWithTag("history_screen").performScrollToNode(hasTestTag("btn_load_more_sessions"))
        composeRule.onNodeWithTag("btn_load_more_sessions").assertIsDisplayed()
    }

    @Test
    fun detailScreenShowsFullIdFormatAndCopiesOnlySessionId() {
        val ctx = ApplicationProvider.getApplicationContext<Context>()
        val clipboard = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        val session = makeSession(
            id = "session_com_mobile_legends_1797999735117",
            startedMs = 1797999735117L,
            endedMs = 1798002565704L
        )
        val parsed = SessionCsvParser.parse(HEADER_38)
        composeRule.setContent {
            GarnetFasTheme {
                SessionDetailScreen(
                    session = session,
                    parsedCsv = parsed,
                    isLoading = false,
                    errorText = null,
                    onBack = {},
                    onShare = {},
                    onSave = {},
                    formatHint = "unknown:0"
                )
            }
        }
        composeRule.onNodeWithTag("detail_full_session_id")
            .assertIsDisplayed()
            .assertTextContains(session.session_id)
        composeRule.onNodeWithText("Legacy (v3.2.2) · 38 data fields").assertIsDisplayed()
        composeRule.onNodeWithTag("btn_copy_session_id").performClick()
        composeRule.onNodeWithTag("copy_id_confirmation").assertIsDisplayed()
        assertEquals(session.session_id, clipboard.primaryClip?.getItemAt(0)?.text?.toString())
    }
}
