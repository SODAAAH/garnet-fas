package com.garnet.fas.manager.export

import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.core.content.FileProvider
import com.garnet.fas.manager.BuildConfig
import com.garnet.fas.manager.data.SessionSummary
import com.garnet.fas.manager.viewmodel.FasRepository
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import java.io.BufferedOutputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.io.OutputStream
import java.security.MessageDigest
import java.util.Base64
import java.util.zip.ZipEntry
import java.util.zip.ZipFile
import java.util.zip.ZipOutputStream

@Serializable
data class ExportManifestFileEntry(
    val path: String,
    val bytes: Long,
    val sha256: String,
    val schema: String? = null
)

@Serializable
data class DataQualityReport(
    val session_id: String,
    val schema: String,
    val rows: Int,
    val malformed_rows: Int,
    val gaps_gt_3500ms: Int,
    val dropped_rows: Long,
    val dropped_events_total: Long,
    val pressure_populated_samples: Int,
    val batch_incomplete_samples: Int,
    val emergency_brake_samples: Int,
    val is_legacy: Boolean
)

@Serializable
data class ExportManifest(
    val export_format_version: Int = 1,
    val manager_version: String = BuildConfig.VERSION_NAME,
    val exported_at_ms: Long,
    val export_kind: String,
    val session_ids: List<String>,
    val files: List<ExportManifestFileEntry>,
    val missing_files: List<String> = emptyList(),
    val warnings: List<String> = emptyList(),
    val disclosure: String? = null
)

data class ExportResult(
    val zipFile: File,
    val manifest: ExportManifest,
    val totalBytes: Long
)

/**
 * Bounded, streaming ZIP exporter for single/multiple/all sessions and diagnostic logs.
 * Fetches files from the daemon over authenticated IPC in <=24 KiB raw chunks and writes
 * strictly into app cache (`exports/`) for FileProvider sharing or SAF CopyToUri.
 */
object SessionExporter {
    const val CHUNK_RAW_BYTES = 24 * 1024
    const val MAX_PAGE_SIZE = 50
    const val GLOBAL_LOG_DISCLOSURE =
        "Daemon-wide global diagnostic log (garnet-fasd.log). Not filtered to a single game session. Authentication tokens are redacted if encountered."
    private const val EXPORT_SUBDIR = "exports"
    private const val MAX_DIAG_LOG_BYTES = 2L * 1024L * 1024L
    private val LOG_LINE_TS_REGEX = Regex("^\\[(\\d{9,13})\\]\\[")
    private val TOKEN_REDACT_REGEX = Regex("gfas_[0-9a-fA-F]{16,}")
    private val VALID_SESSION_ID_REGEX = Regex("^session_[A-Za-z0-9_-]{1,88}$")

    private val json = Json {
        prettyPrint = true
        encodeDefaults = true
        ignoreUnknownKeys = true
    }

    /**
     * Fetches ALL sessions belonging to the snapshot established on page 1 using stable
     * keyset cursor pagination (`started_ms DESC, session_id DESC`).
     * Newer sessions inserted after page 1 are excluded by the snapshot boundary;
     * duplicates or incomplete counts fail visibly instead of silently truncating.
     */
    suspend fun fetchAllSessionsPaged(
        repository: FasRepository,
        pageSize: Int = MAX_PAGE_SIZE
    ): Result<List<SessionSummary>> {
        val safeLimit = pageSize.coerceIn(1, MAX_PAGE_SIZE)
        val seen = LinkedHashMap<String, SessionSummary>()
        var expectedTotal: Int? = null
        var snapMaxTs: Long? = null
        var snapMaxId: String? = null
        var beforeTs: Long? = null
        var beforeId: String? = null

        while (true) {
            currentCoroutineContext().ensureActive()
            val page = repository.listSessionsPaged(
                offset = 0,
                limit = safeLimit,
                beforeStartedMs = beforeTs,
                beforeSessionId = beforeId,
                snapshotMaxStartedMs = snapMaxTs,
                snapshotMaxSessionId = snapMaxId
            ).getOrElse { return Result.failure(it) }

            if (expectedTotal == null) {
                expectedTotal = page.totalSessions
                if (page.sessions.isEmpty()) {
                    if (expectedTotal > 0) {
                        return Result.failure(
                            IllegalStateException("Incomplete export snapshot: expected $expectedTotal session(s), received 0")
                        )
                    }
                    break
                }
                val first = page.sessions.first()
                snapMaxTs = page.snapshotMaxStartedMs ?: first.started_ms
                snapMaxId = page.snapshotMaxSessionId ?: first.session_id
            } else if (page.sessions.isEmpty()) {
                break
            }

            var pageAdded = 0
            for (s in page.sessions) {
                if (!VALID_SESSION_ID_REGEX.matches(s.session_id)) {
                    return Result.failure(
                        IllegalStateException("Invalid session_id in export response: ${s.session_id}")
                    )
                }
                // Defense-in-depth: exclude anything strictly newer than the snapshot boundary.
                val maxTs = snapMaxTs
                val maxId = snapMaxId
                if (maxTs != null && maxId != null) {
                    val isNewer = s.started_ms > maxTs || (s.started_ms == maxTs && s.session_id > maxId)
                    if (isNewer) continue
                }
                if (seen.putIfAbsent(s.session_id, s) != null) {
                    return Result.failure(
                        IllegalStateException("Duplicate session_id detected during cursor pagination: ${s.session_id}")
                    )
                }
                pageAdded += 1
            }

            val last = page.sessions.last()
            val nextTs = last.started_ms
            val nextId = last.session_id
            val cursorDidNotAdvance = beforeTs == nextTs && beforeId == nextId
            if (cursorDidNotAdvance) {
                return Result.failure(
                    IllegalStateException("Export cursor failed to advance at ($nextTs, $nextId)")
                )
            }
            beforeTs = nextTs
            beforeId = nextId

            val hasMore = page.hasMore ?: (page.sessions.size >= safeLimit && seen.size < expectedTotal)
            if (!hasMore) {
                break
            }
            if (pageAdded == 0) {
                return Result.failure(
                    IllegalStateException("Export pagination made no progress after ${seen.size}/$expectedTotal sessions")
                )
            }
        }

        val targetTotal = expectedTotal ?: 0
        if (seen.size != targetTotal) {
            return Result.failure(
                IllegalStateException(
                    "Incomplete export snapshot: expected $targetTotal session(s) but retrieved ${seen.size} (concurrent deletion or missing session)"
                )
            )
        }
        return Result.success(seen.values.toList())
    }

    /** Redacts any token-like substring defensively. */
    fun redactSensitiveText(raw: String): String =
        TOKEN_REDACT_REGEX.replace(raw, "gfas_[REDACTED]")

    /**
     * Filters `[<epoch_secs>][LEVEL][tag] ...` log lines strictly to `[startMs - slackMs, endMs + slackMs]`.
     * Returns null when no reliable timestamp correlation exists so global logs are omitted rather
     * than mislabeled as session-specific.
     */
    fun filterLogToSessionWindow(
        rawLog: String,
        startMs: Long,
        endMs: Long,
        slackMs: Long = 5_000L
    ): String? {
        if (startMs <= 0L || endMs <= 0L || endMs < startMs) return null
        val minSec = (startMs - slackMs).coerceAtLeast(0L) / 1000L
        val maxSec = (endMs + slackMs) / 1000L
        val matched = ArrayList<String>()
        var parsedAnyTs = false
        for (line in rawLog.lineSequence()) {
            val m = LOG_LINE_TS_REGEX.find(line) ?: continue
            val tsSec = m.groupValues[1].toLongOrNull() ?: continue
            val normalizedSec = if (tsSec > 99_999_999_999L) tsSec / 1000L else tsSec
            parsedAnyTs = true
            if (normalizedSec in minSec..maxSec) {
                matched.add(redactSensitiveText(line))
            }
        }
        if (!parsedAnyTs || matched.isEmpty()) return null
        return matched.joinToString("\n") + "\n"
    }

    fun exportsDir(cacheDir: File): File = File(cacheDir, EXPORT_SUBDIR).apply { mkdirs() }

    /** Removes stale export files older than 24h (and stale .tmp files older than 10 min). */
    fun pruneOldExports(
        cacheDir: File,
        maxAgeMs: Long = 24L * 60L * 60L * 1000L,
        nowMs: Long = System.currentTimeMillis()
    ) {
        val dir = File(cacheDir, EXPORT_SUBDIR)
        if (!dir.exists()) return
        val staleTmpMs = 10L * 60L * 1000L
        dir.listFiles()?.forEach { f ->
            if (!f.isFile) return@forEach
            val ageMs = nowMs - f.lastModified()
            val shouldDelete = if (f.name.endsWith(".tmp")) {
                ageMs > staleTmpMs
            } else {
                ageMs > maxAgeMs
            }
            if (shouldDelete) {
                f.delete()
            }
        }
    }

    suspend fun exportSessionsToZip(
        repository: FasRepository,
        cacheDir: File,
        sessions: List<SessionSummary>,
        includeLogs: Boolean = true,
        nowMs: Long = System.currentTimeMillis(),
        onProgress: (String) -> Unit = {}
    ): Result<ExportResult> = withContext(Dispatchers.IO) {
        if (sessions.isEmpty()) {
            return@withContext Result.failure(IllegalArgumentException("No sessions selected for export."))
        }
        val outDir = exportsDir(cacheDir)
        val stem = if (sessions.size == 1) {
            "garnet_${sanitizeFileSegment(sessions.first().session_id)}"
        } else {
            "garnet_sessions_${sessions.size}_$nowMs"
        }
        val tmpZip = File(outDir, "$stem.zip.tmp")
        val finalZip = File(outDir, "$stem.zip")
        val manifestEntries = mutableListOf<ExportManifestFileEntry>()
        val missing = mutableListOf<String>()
        val warnings = mutableListOf<String>()

        try {
            ZipOutputStream(BufferedOutputStream(FileOutputStream(tmpZip))).use { zos ->
                sessions.forEachIndexed { idx, summary ->
                    currentCoroutineContext().ensureActive()
                    onProgress("Exporting ${idx + 1}/${sessions.size}: ${summary.session_id}")
                    val prefix = if (sessions.size == 1) "" else "${sanitizeFileSegment(summary.session_id)}/"

                    // 1. Summary JSON
                    val jsonBytes = fetchChunkedFile(repository, summary.session_id, "json").getOrNull()?.first
                        ?: json.encodeToString(summary).toByteArray(Charsets.UTF_8).also {
                            warnings.add("${summary.session_id}: used cached summary JSON (daemon JSON unavailable)")
                        }
                    writeZipEntry(zos, "${prefix}session-summary.json", jsonBytes, null, manifestEntries)

                    // 2. Telemetry CSV
                    val csvRes = fetchChunkedFile(repository, summary.session_id, "csv")
                    if (csvRes.isSuccess) {
                        val (csvBytes, csvSchema) = csvRes.getOrThrow()
                        val parsed = SessionCsvParser.parse(csvBytes.toString(Charsets.UTF_8))
                        writeZipEntry(zos, "${prefix}telemetry.csv", csvBytes, parsed.schema.ifBlank { csvSchema }, manifestEntries)
                        writeZipEntry(
                            zos,
                            "${prefix}metadata/schema-info.json",
                            SessionCsvParser.schemaInfoJson(parsed).toByteArray(Charsets.UTF_8),
                            null,
                            manifestEntries
                        )
                        val dqReport = DataQualityReport(
                            session_id = summary.session_id,
                            schema = parsed.schema,
                            rows = parsed.rows.size,
                            malformed_rows = parsed.malformedRows,
                            gaps_gt_3500ms = parsed.gapsCount,
                            dropped_rows = summary.dropped_rows,
                            dropped_events_total = parsed.droppedEventTotal,
                            pressure_populated_samples = parsed.pressurePopulatedSamples,
                            batch_incomplete_samples = parsed.batchIncompleteSamples,
                            emergency_brake_samples = parsed.emergencyBrakeSamples,
                            is_legacy = summary.isLegacy
                        )
                        writeZipEntry(
                            zos,
                            "${prefix}metadata/data-quality.json",
                            json.encodeToString(dqReport).toByteArray(Charsets.UTF_8),
                            null,
                            manifestEntries
                        )
                    } else {
                        missing.add("${prefix}telemetry.csv")
                    }

                    // 3. Intervals CSV (optional on legacy/interrupted sessions)
                    val intRes = fetchChunkedFile(repository, summary.session_id, "intervals")
                    if (intRes.isSuccess) {
                        writeZipEntry(zos, "${prefix}intervals.csv", intRes.getOrThrow().first, null, manifestEntries)
                    } else {
                        missing.add("${prefix}intervals.csv")
                    }
                }

                if (includeLogs) {
                    currentCoroutineContext().ensureActive()
                    onProgress("Filtering session-window diagnostics...")
                    val logRes = fetchLogChunked(repository)
                    if (logRes.isSuccess) {
                        val rawLog = logRes.getOrThrow().toString(Charsets.UTF_8)
                        val minStart = sessions.filter { it.started_ms > 0L }.minOfOrNull { it.started_ms } ?: 0L
                        val maxEnd = sessions.filter { it.ended_ms > 0L }.maxOfOrNull { it.ended_ms } ?: 0L
                        val filtered = filterLogToSessionWindow(rawLog, minStart, maxEnd)
                        if (filtered != null) {
                            writeZipEntry(
                                zos,
                                "session-events.log",
                                filtered.toByteArray(Charsets.UTF_8),
                                null,
                                manifestEntries
                            )
                        } else {
                            missing.add("session-events.log")
                            warnings.add("Global daemon log omitted: no reliably correlated timestamped events inside the session window. Use Share Log for daemon-wide diagnostics.")
                        }
                    } else {
                        missing.add("session-events.log")
                        warnings.add("Diagnostic log unavailable: ${logRes.exceptionOrNull()?.message}")
                    }
                }

                val manifest = ExportManifest(
                    exported_at_ms = nowMs,
                    export_kind = if (sessions.size == 1) "single_session" else "multi_session",
                    session_ids = sessions.map { it.session_id },
                    files = manifestEntries,
                    missing_files = missing,
                    warnings = warnings
                )
                writeZipEntryDirect(zos, "manifest.json", json.encodeToString(manifest).toByteArray(Charsets.UTF_8))

                zos.finish()
            }

            if (finalZip.exists()) finalZip.delete()
            if (!tmpZip.renameTo(finalZip)) {
                tmpZip.copyTo(finalZip, overwrite = true)
                tmpZip.delete()
            }
            verifyZipReadable(finalZip)

            val manifest = ExportManifest(
                exported_at_ms = nowMs,
                export_kind = if (sessions.size == 1) "single_session" else "multi_session",
                session_ids = sessions.map { it.session_id },
                files = manifestEntries,
                missing_files = missing,
                warnings = warnings
            )
            Result.success(ExportResult(finalZip, manifest, finalZip.length()))
        } catch (ce: CancellationException) {
            tmpZip.delete()
            finalZip.delete()
            throw ce
        } catch (e: Exception) {
            tmpZip.delete()
            Result.failure(e)
        }
    }

    suspend fun exportLogsOnlyToZip(
        repository: FasRepository,
        cacheDir: File,
        nowMs: Long = System.currentTimeMillis()
    ): Result<ExportResult> = withContext(Dispatchers.IO) {
        val outDir = exportsDir(cacheDir)
        val tmpZip = File(outDir, "garnet_logs_$nowMs.zip.tmp")
        val finalZip = File(outDir, "garnet_logs_$nowMs.zip")
        val manifestEntries = mutableListOf<ExportManifestFileEntry>()
        try {
            val rawLogBytes = fetchLogChunked(repository).getOrThrow()
            val logBytes = redactSensitiveText(rawLogBytes.toString(Charsets.UTF_8)).toByteArray(Charsets.UTF_8)
            ZipOutputStream(BufferedOutputStream(FileOutputStream(tmpZip))).use { zos ->
                writeZipEntry(zos, "diagnostics.log", logBytes, null, manifestEntries)
                val manifest = ExportManifest(
                    exported_at_ms = nowMs,
                    export_kind = "diagnostic_log",
                    session_ids = emptyList(),
                    files = manifestEntries,
                    disclosure = GLOBAL_LOG_DISCLOSURE
                )
                writeZipEntryDirect(zos, "manifest.json", json.encodeToString(manifest).toByteArray(Charsets.UTF_8))
                zos.finish()
            }
            if (finalZip.exists()) finalZip.delete()
            if (!tmpZip.renameTo(finalZip)) {
                tmpZip.copyTo(finalZip, overwrite = true)
                tmpZip.delete()
            }
            verifyZipReadable(finalZip)
            val manifest = ExportManifest(
                exported_at_ms = nowMs,
                export_kind = "diagnostic_log",
                session_ids = emptyList(),
                files = manifestEntries,
                disclosure = GLOBAL_LOG_DISCLOSURE
            )
            Result.success(ExportResult(finalZip, manifest, finalZip.length()))
        } catch (ce: CancellationException) {
            tmpZip.delete()
            finalZip.delete()
            throw ce
        } catch (e: Exception) {
            tmpZip.delete()
            Result.failure(e)
        }
    }

    suspend fun copyZipToUri(zipFile: File, outputStream: OutputStream): Result<Unit> = withContext(Dispatchers.IO) {
        try {
            zipFile.inputStream().use { input ->
                outputStream.use { out ->
                    input.copyTo(out)
                    out.flush()
                }
            }
            Result.success(Unit)
        } catch (e: Exception) {
            Result.failure(e)
        }
    }

    /**
     * Validates that a generated export ZIP exists, is a regular readable file, and is non-empty.
     */
    fun validateShareableZip(zipFile: File): Result<File> = when {
        !zipFile.exists() -> Result.failure(IllegalStateException("Export ZIP file does not exist: ${zipFile.name}"))
        !zipFile.isFile -> Result.failure(IllegalStateException("Export path is not a regular file: ${zipFile.name}"))
        !zipFile.canRead() -> Result.failure(IllegalStateException("Export ZIP file is not readable: ${zipFile.name}"))
        zipFile.length() <= 0L -> Result.failure(IllegalStateException("Export ZIP file is empty: ${zipFile.name}"))
        else -> Result.success(zipFile)
    }

    /**
     * Builds an Android 10-16 / HyperOS-compatible ACTION_SEND intent carrying both EXTRA_STREAM
     * and ClipData plus FLAG_GRANT_READ_URI_PERMISSION so read grants propagate reliably through
     * chooser sheets to receiving apps.
     */
    fun buildShareIntent(
        context: Context,
        zipFile: File,
        subject: String,
        uriResolver: (Context, File) -> Uri = { ctx, file ->
            FileProvider.getUriForFile(ctx, "${ctx.packageName}.fileprovider", file)
        }
    ): Intent {
        validateShareableZip(zipFile).getOrThrow()
        val uri: Uri = uriResolver(context, zipFile)
        return Intent(Intent.ACTION_SEND).apply {
            type = "application/zip"
            putExtra(Intent.EXTRA_STREAM, uri)
            putExtra(Intent.EXTRA_SUBJECT, subject)
            clipData = ClipData.newRawUri(subject, uri)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
    }

    /**
     * Wraps [buildShareIntent] in a chooser that preserves ClipData and FLAG_GRANT_READ_URI_PERMISSION
     * across Android 16 / Xiaomi HyperOS share sheets. Never deletes [zipFile].
     */
    fun buildShareChooserIntent(
        context: Context,
        zipFile: File,
        subject: String,
        chooserTitle: String = "Share session export",
        uriResolver: (Context, File) -> Uri = { ctx, file ->
            FileProvider.getUriForFile(ctx, "${ctx.packageName}.fileprovider", file)
        }
    ): Result<Intent> = runCatching {
        val sendIntent = buildShareIntent(context, zipFile, subject, uriResolver)
        val uri = sendIntent.clipData?.getItemAt(0)?.uri
            ?: error("Share intent missing ClipData URI")
        Intent.createChooser(sendIntent, chooserTitle).apply {
            clipData = ClipData.newRawUri(subject, uri)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
    }

    private suspend fun fetchChunkedFile(
        repository: FasRepository,
        sessionId: String,
        fileKind: String
    ): Result<Pair<ByteArray, String?>> {
        val baos = ByteArrayOutputStream()
        var offset = 0L
        var csvSchema: String? = null
        while (true) {
            currentCoroutineContext().ensureActive()
            val chunk = repository.readSessionChunk(sessionId, fileKind, offset, CHUNK_RAW_BYTES)
                .getOrElse { return Result.failure(it) }
            if (offset == 0L && chunk.csv_schema != null) {
                csvSchema = chunk.csv_schema
            }
            val bytes = if (chunk.data_base64.isNotEmpty()) {
                Base64.getDecoder().decode(chunk.data_base64)
            } else {
                ByteArray(0)
            }
            if (bytes.isEmpty() && !chunk.eof) {
                return Result.failure(IllegalStateException("Empty non-EOF chunk for $sessionId/$fileKind"))
            }
            baos.write(bytes)
            offset += bytes.size
            if (chunk.eof || offset >= chunk.total_bytes) {
                break
            }
        }
        return Result.success(Pair(baos.toByteArray(), csvSchema))
    }

    private suspend fun fetchLogChunked(repository: FasRepository): Result<ByteArray> {
        val baos = ByteArrayOutputStream()
        var offset = 0L
        while (offset < MAX_DIAG_LOG_BYTES) {
            currentCoroutineContext().ensureActive()
            val chunk = repository.readLogChunk(offset, CHUNK_RAW_BYTES)
                .getOrElse { return Result.failure(it) }
            val bytes = if (chunk.data_base64.isNotEmpty()) {
                Base64.getDecoder().decode(chunk.data_base64)
            } else {
                ByteArray(0)
            }
            if (bytes.isEmpty() && !chunk.eof) {
                break
            }
            baos.write(bytes)
            offset += bytes.size
            if (chunk.eof || offset >= chunk.total_bytes) {
                break
            }
        }
        return Result.success(baos.toByteArray())
    }

    private fun writeZipEntry(
        zos: ZipOutputStream,
        entryName: String,
        bytes: ByteArray,
        schema: String?,
        entries: MutableList<ExportManifestFileEntry>
    ) {
        writeZipEntryDirect(zos, entryName, bytes)
        entries.add(
            ExportManifestFileEntry(
                path = entryName,
                bytes = bytes.size.toLong(),
                sha256 = sha256Hex(bytes),
                schema = schema
            )
        )
    }

    private fun writeZipEntryDirect(zos: ZipOutputStream, entryName: String, bytes: ByteArray) {
        val entry = ZipEntry(entryName)
        entry.size = bytes.size.toLong()
        zos.putNextEntry(entry)
        zos.write(bytes)
        zos.closeEntry()
    }

    private fun verifyZipReadable(zipFile: File) {
        ZipFile(zipFile).use { zf ->
            val hasManifest = zf.getEntry("manifest.json") != null
            if (!hasManifest) {
                error("Exported ZIP missing manifest.json")
            }
            val entries = zf.entries()
            while (entries.hasMoreElements()) {
                val e = entries.nextElement()
                zf.getInputStream(e).use { it.readBytes() }
            }
        }
    }

    private fun sha256Hex(bytes: ByteArray): String {
        val md = MessageDigest.getInstance("SHA-256")
        val digest = md.digest(bytes)
        return digest.joinToString("") { "%02x".format(it) }
    }

    private fun sanitizeFileSegment(raw: String): String =
        raw.replace(Regex("[^A-Za-z0-9_.-]"), "_").take(80).ifBlank { "session" }
}
