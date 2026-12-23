package com.garnet.fas.manager

import com.garnet.fas.manager.data.ActiveSessionStatus
import com.garnet.fas.manager.data.SessionChunkPayload
import com.garnet.fas.manager.data.SessionPageResult
import com.garnet.fas.manager.data.SessionRecordingMode
import com.garnet.fas.manager.data.SessionSummary
import com.garnet.fas.manager.export.ExportManifest
import com.garnet.fas.manager.export.SessionCsvParser
import com.garnet.fas.manager.export.SessionExporter
import com.garnet.fas.manager.viewmodel.FasRepository
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.security.MessageDigest
import java.util.Base64
import java.util.zip.ZipFile

private class ExportFakeRepo(
    private val files: Map<String, ByteArray>,
    private val logBytes: ByteArray = "2026-01-01 INFO daemon started\n".toByteArray(),
    private val slowDelayMs: Long = 0L
) : FasRepository {
    override suspend fun getSnapshot() = error("unused")
    override suspend fun getConfig() = error("unused")
    override suspend fun getGames() = error("unused")
    override suspend fun getLogs(limit: Int) = error("unused")
    override suspend fun getSessions(limit: Int) = error("unused")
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

    override suspend fun readSessionChunk(
        sessionId: String,
        fileKind: String,
        offset: Long,
        maxBytes: Int
    ): Result<SessionChunkPayload> {
        if (slowDelayMs > 0) delay(slowDelayMs)
        val key = "$sessionId:$fileKind"
        val data = files[key] ?: return Result.failure(NoSuchElementException("missing $key"))
        val start = offset.toInt().coerceAtMost(data.size)
        val end = (start + maxBytes).coerceAtMost(data.size)
        val slice = data.copyOfRange(start, end)
        return Result.success(
            SessionChunkPayload(
                session_id = sessionId,
                file_kind = fileKind,
                offset = start.toLong(),
                total_bytes = data.size.toLong(),
                eof = end >= data.size,
                data_base64 = Base64.getEncoder().encodeToString(slice),
                csv_schema = if (fileKind == "csv" && start == 0) "v4.1.0" else null
            )
        )
    }

    override suspend fun readLogChunk(offset: Long, maxBytes: Int): Result<SessionChunkPayload> {
        val start = offset.toInt().coerceAtMost(logBytes.size)
        val end = (start + maxBytes).coerceAtMost(logBytes.size)
        val slice = logBytes.copyOfRange(start, end)
        return Result.success(
            SessionChunkPayload(
                session_id = "diagnostics_log",
                file_kind = "log",
                offset = start.toLong(),
                total_bytes = logBytes.size.toLong(),
                eof = end >= logBytes.size,
                data_base64 = Base64.getEncoder().encodeToString(slice)
            )
        )
    }
}

class SessionHistoryAndExportTest {
    private val json = Json { ignoreUnknownKeys = true }

    @Test
    fun csvParserSupportsLegacy20AndMissingMetricsAreNull() {
        val hdr = (1..20).joinToString(",") { i ->
            when (i) {
                1 -> "timestamp_ms"
                2 -> "state"
                3 -> "bottleneck"
                4 -> "avg_fps"
                5 -> "low_1pct_fps"
                14 -> "cpu_temp_c"
                15 -> "gpu_temp_c"
                else -> "col_$i"
            }
        }
        val row = "1000,gaming,none,119.5,95.2,0,8.5,10.2,0,20,30,50,500,62.0,55.0,0,0,1000,40,1.0"
        val badRow = "corrupt"
        val parsed = SessionCsvParser.parse("$hdr\n$row\n$badRow\n")
        assertEquals("legacy_20", parsed.schema)
        assertEquals(20, parsed.columns.size)
        assertEquals(1, parsed.rows.size)
        assertEquals(1, parsed.malformedRows)
        assertEquals(119.5, parsed.rows[0].avgFps!!, 0.01)
        assertNull(parsed.rows[0].skinC)
        assertNull(parsed.rows[0].schedstatWaitRatio)
        assertNull(parsed.rows[0].batteryLevelPct)
        assertNull(parsed.rows[0].emergencyBrakeActive)
    }

    @Test
    fun csvParserSupports53ColV410WithQuotedCommasAndGaps() {
        val header = "timestamp_ms,state,bottleneck,avg_fps,low_1pct_fps,low_0_1pct_fps,p95_ms,p99_ms,missed_ratio,cpu_little_pct,cpu_big_pct,gpu_util_pct,gpu_freq_mhz,cpu_temp_c,gpu_temp_c,uclamp_min,big_min_cpus,daemon_rss_kb,max_big_core_pct,thermal_taper_scale,elapsed_realtime_ms,sample_dt_ms,skin_c,battery_c,thermal_throttling_active,cooling_reasons,gpu_thermal_pwrlevel,cpu_max_sensor,sensor_confidence,thermal_recovery_blockers,effective_uclamp_active,bottleneck_flags,battery_watts,battery_power_dir,battery_status,battery_current_ua,battery_voltage_uv,usb_online,thermal_zone,thermal_guard_blockers,vendor_cap_reasons,dropped_events_delta,batch_incomplete,scene_state,pressure_evidence_populated,schedstat_wait_ratio,psi_some_delta_us,supervisor_state,emergency_brake_active,applied_uclamp_min,clamped_tids_count,battery_level_pct,phase"
        val r1 = "1000,monitoring,none,120.0,100.0,90.0,9.0,11.0,0.0,15,25,60,550,65,58,0,0,1200,50,1.0,1000,1000,40.1,36.5,false,\"cpu,gpu\",0,65,fresh,none,false,none,3.1,discharging,discharging,800000,3900000,false,normal,none,none,2,false,active_gameplay,true,0.125,5000,normal,false,0,0,78,manual"
        val r2 = "6000,monitoring,none,118.0,99.0,88.0,9.5,12.0,0.0,16,26,61,550,66,59,0,0,1200,52,1.0,6000,1000,40.5,36.7,true,cpu,1,66,fresh,skin,false,none,3.2,discharging,discharging,820000,3890000,false,thermal_limited,none,vendor,3,true,active_gameplay,true,0.200,7000,emergency_brake,true,0,0,77,manual"
        val parsed = SessionCsvParser.parse("$header\n$r1\n$r2\n")
        assertEquals("v4.1.0", parsed.schema)
        assertEquals(53, parsed.columns.size)
        assertEquals(2, parsed.rows.size)
        assertEquals(1, parsed.gapsCount)
        assertEquals(5L, parsed.droppedEventTotal)
        assertEquals(1, parsed.emergencyBrakeSamples)
        assertEquals(2, parsed.pressurePopulatedSamples)
        assertEquals(1, parsed.batchIncompleteSamples)
        assertEquals("cpu,gpu", parsed.rows[0].coolingReasons)
        assertEquals(78, parsed.rows[0].batteryLevelPct)
    }

    @Test
    fun honestSessionBadgesNeverMislabelLegacyOrAuto() {
        // Exact daemon-emitted blank qualification_source legacy record
        val legacyBlank = SessionSummary(
            session_id = "session_1",
            pkg = "com.mobile.legends",
            display_name = "MLBB",
            started_ms = 1000,
            ended_ms = 61000,
            samples = 60,
            avg_fps = 120.0,
            low_1pct_fps = 90.0,
            p95_frame_time_ms = 9.0,
            p99_frame_time_ms = 11.0,
            max_cpu_c = 70.0,
            max_gpu_c = 62.0,
            mode = "monitoring_only",
            profile = "competitive",
            csv_path = "/tmp/s.csv"
        )
        assertTrue(legacyBlank.isLegacy)
        assertEquals("Legacy — foreground-triggered; gameplay not verified", legacyBlank.badgeLabel)

        // Exact daemon-emitted legacy_unverified payload (used for all 67 existing sessions!)
        val legacyDaemon = legacyBlank.copy(
            schema_version = 0,
            status = "legacy",
            qualification_source = "legacy_unverified"
        )
        assertTrue(legacyDaemon.isLegacy)
        assertEquals("Legacy — foreground-triggered; gameplay not verified", legacyDaemon.badgeLabel)

        // Exact Rust wire names for v4.1.0 manual & auto sessions
        val auto = legacyBlank.copy(
            schema_version = 410,
            status = "completed",
            qualification_source = "active_game_use_auto"
        )
        assertFalse(auto.isLegacy)
        assertEquals("Active Game Use (Auto-Qualified)", auto.badgeLabel)
        assertFalse(auto.badgeLabel.contains("Confirmed"))

        val manual = legacyBlank.copy(
            schema_version = 410,
            status = "completed",
            qualification_source = "user_declared_match"
        )
        assertFalse(manual.isLegacy)
        assertEquals("User-Declared Match", manual.badgeLabel)

        // Unknown future schema/source fails safely without mislabeling as Legacy or Confirmed
        val future = legacyBlank.copy(
            schema_version = 500,
            status = "completed",
            qualification_source = "future_verified_mode"
        )
        assertFalse(future.isLegacy)
        assertTrue(future.badgeLabel.contains("future_verified_mode"))
        assertFalse(future.badgeLabel.contains("Confirmed"))
    }

    @Test
    fun fetchAllSessionsPagedHandles67And105AndFailuresAndDupes() = runTest {
        fun mkList(n: Int): List<SessionSummary> = (1..n).map { i ->
            SessionSummary(
                session_id = "session_com_mobile_legends_${(1000 + i).toString().padStart(5, '0')}",
                pkg = "com.mobile.legends",
                display_name = "MLBB",
                started_ms = (1000 + i).toLong(),
                ended_ms = (2000 + i).toLong(),
                samples = 10,
                avg_fps = 120.0,
                low_1pct_fps = 95.0,
                p95_frame_time_ms = 9.0,
                p99_frame_time_ms = 11.0,
                max_cpu_c = 65.0,
                max_gpu_c = 58.0,
                mode = "monitoring_only",
                profile = "competitive",
                csv_path = "/tmp/s$i.csv",
                qualification_source = "legacy_unverified"
            )
        }

        class CursorFake(
            initialItems: List<SessionSummary>,
            private val failOnPageCall: Int? = null,
            private val prependBetweenPages: List<SessionSummary> = emptyList(),
            private val deleteBetweenPagesId: String? = null,
            private val duplicateFirstOnSecond: Boolean = false
        ) : FasRepository {
            private var live = initialItems.toMutableList()
            private var calls = 0
            override suspend fun getSnapshot() = error("unused")
            override suspend fun getConfig() = error("unused")
            override suspend fun getGames() = error("unused")
            override suspend fun getLogs(limit: Int) = error("unused")
            override suspend fun getSessions(limit: Int) = error("unused")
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
            override suspend fun listSessionsPaged(
                offset: Int,
                limit: Int,
                beforeStartedMs: Long?,
                beforeSessionId: String?,
                snapshotMaxStartedMs: Long?,
                snapshotMaxSessionId: String?
            ): Result<SessionPageResult> {
                calls += 1
                if (failOnPageCall != null && calls == failOnPageCall) {
                    return Result.failure(IllegalStateException("page $calls failed"))
                }
                if (calls == 2) {
                    if (prependBetweenPages.isNotEmpty()) live.addAll(0, prependBetweenPages)
                    if (deleteBetweenPagesId != null) live.removeAll { it.session_id == deleteBetweenPagesId }
                }
                val sorted = live.sortedWith(
                    compareByDescending<SessionSummary> { it.started_ms }
                        .thenByDescending { it.session_id }
                )
                val maxPair = if (snapshotMaxStartedMs != null && snapshotMaxSessionId != null) {
                    snapshotMaxStartedMs to snapshotMaxSessionId
                } else {
                    sorted.firstOrNull()?.let { it.started_ms to it.session_id }
                }
                val inSnap = if (maxPair != null) {
                    sorted.filter {
                        it.started_ms < maxPair.first ||
                            (it.started_ms == maxPair.first && it.session_id <= maxPair.second)
                    }
                } else emptyList()
                val filtered = if (beforeStartedMs != null && beforeSessionId != null) {
                    inSnap.filter {
                        it.started_ms < beforeStartedMs ||
                            (it.started_ms == beforeStartedMs && it.session_id < beforeSessionId)
                    }
                } else inSnap.drop(offset)
                val safeLimit = limit.coerceIn(1, 50)
                val slice = filtered.take(safeLimit).toMutableList()
                if (duplicateFirstOnSecond && calls == 2 && slice.isNotEmpty()) {
                    slice.add(0, sorted.first())
                }
                return Result.success(
                    SessionPageResult(
                        sessions = slice,
                        totalSessions = inSnap.size,
                        hasMore = filtered.size > safeLimit,
                        snapshotMaxStartedMs = maxPair?.first,
                        snapshotMaxSessionId = maxPair?.second
                    )
                )
            }
        }

        // 0, 1, 50, 67, 105 sessions
        for (n in listOf(0, 1, 50, 67, 105)) {
            val res = SessionExporter.fetchAllSessionsPaged(CursorFake(mkList(n)))
            assertTrue("Expected success for n=$n", res.isSuccess)
            assertEquals("Expected all $n unique sessions", n, res.getOrThrow().map { it.session_id }.distinct().size)
        }

        // CRITICAL: 67 original sessions + 2 NEW newest sessions PREPENDED at index 0 between pages!
        val orig67 = mkList(67)
        val origIds = orig67.map { it.session_id }.toSet()
        val newer1 = orig67.first().copy(session_id = "session_com_mobile_legends_99998", started_ms = 99_998)
        val newer2 = orig67.first().copy(session_id = "session_com_mobile_legends_99999", started_ms = 99_999)
        val prependRes = SessionExporter.fetchAllSessionsPaged(
            CursorFake(orig67, prependBetweenPages = listOf(newer2, newer1))
        )
        assertTrue(prependRes.isSuccess)
        val got = prependRes.getOrThrow()
        assertEquals(67, got.size)
        assertEquals(origIds, got.map { it.session_id }.toSet())
        assertFalse(got.any { it.session_id == newer1.session_id || it.session_id == newer2.session_id })

        // Existing session DELETED mid-export must fail visibly (never silently truncate)!
        val delRes = SessionExporter.fetchAllSessionsPaged(
            CursorFake(orig67, deleteBetweenPagesId = orig67.first().session_id)
        )
        assertTrue(delRes.isFailure)

        // Duplicate IDs returned by buggy daemon must fail visibly (not hidden by dedup)!
        val dupRes = SessionExporter.fetchAllSessionsPaged(
            CursorFake(orig67, duplicateFirstOnSecond = true)
        )
        assertTrue(dupRes.isFailure)

        // Failed 2nd page must fail visibly!
        val failRes = SessionExporter.fetchAllSessionsPaged(
            CursorFake(orig67, failOnPageCall = 2)
        )
        assertTrue(failRes.isFailure)
    }

    @Test
    fun logFilterIncludesOnlySessionWindowAndRedactsTokens() {
        val raw = """
            [1700000000][INFO][daemon] outside before
            [1700000010][INFO][recorder] inside start token gfas_0123456789abcdef0123456789abcdef
            [1700000020][WARN][thermal] inside event
            [1700000099][INFO][daemon] outside after
            malformed line no ts
        """.trimIndent()
        val filtered = SessionExporter.filterLogToSessionWindow(raw, 1_700_000_010_000L, 1_700_000_020_000L, slackMs = 2_000L)
        assertNotNull(filtered)
        assertTrue(filtered!!.contains("inside start"))
        assertTrue(filtered.contains("inside event"))
        assertTrue(filtered.contains("gfas_[REDACTED]"))
        assertFalse(filtered.contains("0123456789abcdef"))
        assertFalse(filtered.contains("outside before"))
        assertFalse(filtered.contains("outside after"))
        assertFalse(filtered.contains("malformed line"))

        // No reliable timestamps -> returns null (omitted from session ZIP)
        assertNull(SessionExporter.filterLogToSessionWindow("no timestamps at all\n", 1000L, 5000L))
    }

    @Test
    fun activeSessionStatusMapsAllCanonicalDaemonStates() {
        assertTrue(ActiveSessionStatus(state = "recording_manual").isRecording)
        assertTrue(ActiveSessionStatus(state = "recording_manual").isManual)
        assertEquals("Recording (Manual)", ActiveSessionStatus(state = "recording_manual").displayStateLabel)
        assertTrue(ActiveSessionStatus(state = "recording_auto").isRecording)
        assertFalse(ActiveSessionStatus(state = "recording_auto").isManual)
        assertEquals("Recording (Auto)", ActiveSessionStatus(state = "recording_auto").displayStateLabel)
        assertTrue(ActiveSessionStatus(state = "paused_manual").isPaused)
        assertTrue(ActiveSessionStatus(state = "paused_auto").isPaused)
        assertFalse(ActiveSessionStatus(state = "candidate").isRecording)
        assertFalse(ActiveSessionStatus(state = "idle").isRecording)
        assertEquals("Unknown (future_state)", ActiveSessionStatus(state = "future_state").displayStateLabel)
    }

    @Test
    fun dataQualityReportEscapesSpecialCharsAndCopyZipPropagatesErrors() = runTest {
        val dq = com.garnet.fas.manager.export.DataQualityReport(
            session_id = "session_quote_\"_\\_\u00E9",
            schema = "v4.1.0",
            rows = 1,
            malformed_rows = 0,
            gaps_gt_3500ms = 0,
            dropped_rows = 0,
            dropped_events_total = 0,
            pressure_populated_samples = 1,
            batch_incomplete_samples = 0,
            emergency_brake_samples = 0,
            is_legacy = false
        )
        val encoded = Json.encodeToString(com.garnet.fas.manager.export.DataQualityReport.serializer(), dq)
        val decoded = Json.decodeFromString(com.garnet.fas.manager.export.DataQualityReport.serializer(), encoded)
        assertEquals(dq.session_id, decoded.session_id)

        val tmp = kotlin.io.path.createTempFile("garnet_saf_err", ".zip").toFile()
        tmp.writeBytes(byteArrayOf(1, 2, 3))
        val badOut = object : java.io.OutputStream() {
            override fun write(b: Int) { throw java.io.IOException("disk full") }
        }
        val copyRes = SessionExporter.copyZipToUri(tmp, badOut)
        assertTrue(copyRes.isFailure)
        tmp.delete()
    }

    @Test
    fun exporterBuildsValidZipWithVerifiedManifestSha256() = runTest {
        val cache = kotlin.io.path.createTempDirectory("garnet_export_test").toFile()
        try {
            val csv = "timestamp_ms,state,bottleneck,avg_fps\n1000,monitoring,none,120.0\n".toByteArray()
            val intervals = "dt_ms\n8.33\n8.34\n".toByteArray()
            val summaryJson = """{"session_id":"session_42","package":"com.mobile.legends"}""".toByteArray()
            val repo = ExportFakeRepo(
                mapOf(
                    "session_42:csv" to csv,
                    "session_42:intervals" to intervals,
                    "session_42:json" to summaryJson
                ),
                logBytes = "[1700000002][INFO][recorder] in window\n".toByteArray()
            )
            val s = SessionSummary(
                session_id = "session_42",
                pkg = "com.mobile.legends",
                display_name = "MLBB",
                started_ms = 1_700_000_001_000L,
                ended_ms = 1_700_000_005_000L,
                samples = 1,
                avg_fps = 120.0,
                low_1pct_fps = 120.0,
                p95_frame_time_ms = 8.33,
                p99_frame_time_ms = 8.34,
                max_cpu_c = 60.0,
                max_gpu_c = 55.0,
                mode = "monitoring_only",
                profile = "competitive",
                csv_path = "/tmp/s.csv",
                schema_version = 410,
                qualification_source = "user_declared_match"
            )
            val res = SessionExporter.exportSessionsToZip(repo, cache, listOf(s), includeLogs = true, nowMs = 9999)
            assertTrue(res.isSuccess)
            val out = res.getOrThrow()
            assertTrue(out.zipFile.exists())

            ZipFile(out.zipFile).use { zf ->
                assertNotNull(zf.getEntry("manifest.json"))
                assertNotNull(zf.getEntry("telemetry.csv"))
                assertNotNull(zf.getEntry("intervals.csv"))
                assertNotNull(zf.getEntry("session-summary.json"))
                assertNotNull(zf.getEntry("session-events.log"))
                assertNull(zf.getEntry("diagnostics.log"))
                assertNotNull(zf.getEntry("metadata/schema-info.json"))
                assertNotNull(zf.getEntry("metadata/data-quality.json"))

                val manifestText = zf.getInputStream(zf.getEntry("manifest.json")).bufferedReader().readText()
                val manifest = json.decodeFromString<ExportManifest>(manifestText)
                manifest.files.forEach { entry ->
                    val data = zf.getInputStream(zf.getEntry(entry.path)).readBytes()
                    val digest = MessageDigest.getInstance("SHA-256").digest(data)
                        .joinToString("") { "%02x".format(it) }
                    assertEquals("SHA-256 mismatch for ${entry.path}", entry.sha256, digest)
                }
            }
        } finally {
            cache.deleteRecursively()
        }
    }

    @Test
    fun exporterCleansUpOnCancellation() = runTest {
        val cache = kotlin.io.path.createTempDirectory("garnet_export_cancel").toFile()
        try {
            val repo = ExportFakeRepo(
                mapOf("session_99:csv" to "a,b\n1,2\n".toByteArray()),
                slowDelayMs = 200L
            )
            val s = SessionSummary(
                session_id = "session_99",
                pkg = "com.mobile.legends",
                display_name = "MLBB",
                started_ms = 1,
                ended_ms = 2,
                samples = 1,
                avg_fps = 60.0,
                low_1pct_fps = 60.0,
                p95_frame_time_ms = 16.0,
                p99_frame_time_ms = 16.0,
                max_cpu_c = 50.0,
                max_gpu_c = 45.0,
                mode = "monitoring_only",
                profile = "gaming",
                csv_path = "/tmp/s.csv"
            )
            val job = async {
                SessionExporter.exportSessionsToZip(repo, cache, listOf(s), includeLogs = true)
            }
            delay(30L)
            job.cancel()
            var cancelled = false
            try {
                job.await()
            } catch (_: CancellationException) {
                cancelled = true
            }
            assertTrue(cancelled)
            val remaining = SessionExporter.exportsDir(cache).listFiles()?.filter { it.name.endsWith(".tmp") }.orEmpty()
            assertTrue("Expected no leftover .tmp files, found $remaining", remaining.isEmpty())
        } finally {
            cache.deleteRecursively()
        }
    }

    @Test
    fun recordingModeDefaultsToManualMatch() {
        val status = ActiveSessionStatus()
        assertEquals(SessionRecordingMode.MANUAL_MATCH, status.recording_mode)
        assertTrue(status.record_sessions)
    }
}
