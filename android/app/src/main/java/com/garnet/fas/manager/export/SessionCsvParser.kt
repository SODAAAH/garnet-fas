package com.garnet.fas.manager.export

import kotlinx.serialization.Serializable

@Serializable
data class ParsedTelemetryRow(
    val timestampMs: Long? = null,
    val state: String? = null,
    val bottleneck: String? = null,
    val avgFps: Double? = null,
    val low1PctFps: Double? = null,
    val low01PctFps: Double? = null,
    val p95Ms: Double? = null,
    val p99Ms: Double? = null,
    val missedRatio: Double? = null,
    val cpuLittlePct: Double? = null,
    val cpuBigPct: Double? = null,
    val gpuUtilPct: Double? = null,
    val gpuFreqMhz: Double? = null,
    val cpuTempC: Double? = null,
    val gpuTempC: Double? = null,
    val uclampMin: Int? = null,
    val bigMinCpus: Int? = null,
    val daemonRssKb: Long? = null,
    val maxBigCorePct: Double? = null,
    val thermalTaperScale: Double? = null,
    val elapsedRealtimeMs: Long? = null,
    val sampleDtMs: Long? = null,
    val skinC: Double? = null,
    val batteryC: Double? = null,
    val thermalThrottlingActive: Boolean? = null,
    val coolingReasons: String? = null,
    val gpuThermalPwrlevel: Int? = null,
    val sensorConfidence: String? = null,
    val thermalRecoveryBlockers: String? = null,
    val effectiveUclampActive: Boolean? = null,
    val bottleneckFlags: String? = null,
    val batteryWatts: Double? = null,
    val batteryPowerDir: String? = null,
    val batteryStatus: String? = null,
    val batteryCurrentUa: Long? = null,
    val batteryVoltageUv: Long? = null,
    val usbOnline: Boolean? = null,
    val thermalZone: String? = null,
    val thermalGuardBlockers: String? = null,
    val vendorCapReasons: String? = null,
    val droppedEventsDelta: Long? = null,
    val batchIncomplete: Boolean? = null,
    val sceneState: String? = null,
    val pressureEvidencePopulated: Boolean? = null,
    val schedstatWaitRatio: Double? = null,
    val psiSomeDeltaUs: Long? = null,
    val supervisorState: String? = null,
    val emergencyBrakeActive: Boolean? = null,
    val appliedUclampMin: Int? = null,
    val clampedTidsCount: Int? = null,
    val batteryLevelPct: Int? = null,
    val phase: String? = null
)

data class ParsedSessionCsv(
    val schema: String,
    val columns: List<String>,
    val rows: List<ParsedTelemetryRow>,
    val malformedRows: Int,
    val gapsCount: Int,
    val emergencyBrakeSamples: Int,
    val droppedEventTotal: Long,
    val pressurePopulatedSamples: Int,
    val batchIncompleteSamples: Int
)

/**
 * Pure header-driven CSV parser supporting 20-col legacy, 38-col v3.2.2,
 * 41-col v4.0.0, and 53-col v4.1.0 session telemetry CSVs.
 * Never infers schema from filename and never fabricates 0.0 for missing columns.
 */
object SessionCsvParser {
    private const val GAP_THRESHOLD_MS = 3_500L

    fun identifySchema(headerColumns: List<String>): String = when (headerColumns.size) {
        20 -> "legacy_20"
        38 -> "v3.2.2"
        41 -> "v4.0.0"
        53 -> "v4.1.0"
        0 -> "empty"
        else -> if (headerColumns.size > 53) "v4.1.0_extended" else "unknown_${headerColumns.size}"
    }

    /**
     * Validates that a parsed CSV header looks structurally valid (non-blank column names and
     * includes the mandatory `timestamp_ms` column) before reporting a known format label.
     */
    fun hasValidHeaderColumns(headerColumns: List<String>): Boolean =
        headerColumns.isNotEmpty() &&
            headerColumns.all { it.isNotBlank() } &&
            headerColumns.contains("timestamp_ms")

    /**
     * Formats a daemon-provided `csv_schema` string (`"label:cols"`, e.g. `"v3.2.2:38"` or
     * `"legacy_20:20"`, or legacy bare `"v4.1.0"`) into an honest human-readable label.
     * Never infers format from filename, timestamp, or game name; returns `"Unknown"` on
     * missing, unknown, or mismatched values.
     */
    fun formatDisplayLabelFromSchema(rawSchema: String?): String {
        val trimmed = rawSchema?.trim().orEmpty()
        if (trimmed.isEmpty()) return "Unknown"
        val parts = trimmed.split(":")
        if (parts.size > 2) return "Unknown"
        val label = parts[0].trim()
        val colCount = if (parts.size == 2) parts[1].trim().toIntOrNull() ?: return "Unknown" else null
        return when (label) {
            "legacy_20" -> if (colCount == null || colCount == 20) "Legacy · 20 data fields" else "Unknown"
            "v3.2.2" -> if (colCount == null || colCount == 38) "Legacy (v3.2.2) · 38 data fields" else "Unknown"
            "v4.0.0" -> if (colCount == null || colCount == 41) "v4.0.0 · 41 data fields" else "Unknown"
            "v4.1.0" -> if (colCount == null || colCount == 53) "v4.1.0 · 53 data fields" else "Unknown"
            "v4.1.0_extended" -> if (colCount != null && colCount > 53) "v4.1.0 extended · $colCount data fields" else "Unknown"
            else -> "Unknown"
        }
    }

    /**
     * Returns the display-ready format label derived strictly from the parsed CSV header (when
     * available) or the daemon's header-derived `csv_schema` metadata. Always returns `"Unknown"`
     * when unavailable or malformed.
     */
    fun formatDisplayLabel(parsedCsv: ParsedSessionCsv?, serverCsvSchema: String? = null): String {
        if (parsedCsv != null) {
            if (!hasValidHeaderColumns(parsedCsv.columns)) return "Unknown"
            return when (parsedCsv.schema) {
                "legacy_20" -> if (parsedCsv.columns.size == 20) "Legacy · 20 data fields" else "Unknown"
                "v3.2.2" -> if (parsedCsv.columns.size == 38) "Legacy (v3.2.2) · 38 data fields" else "Unknown"
                "v4.0.0" -> if (parsedCsv.columns.size == 41) "v4.0.0 · 41 data fields" else "Unknown"
                "v4.1.0" -> if (parsedCsv.columns.size == 53) "v4.1.0 · 53 data fields" else "Unknown"
                "v4.1.0_extended" -> if (parsedCsv.columns.size > 53) "v4.1.0 extended · ${parsedCsv.columns.size} data fields" else "Unknown"
                else -> "Unknown"
            }
        }
        return formatDisplayLabelFromSchema(serverCsvSchema)
    }

    fun parse(csvText: String): ParsedSessionCsv {
        val lines = csvText.lineSequence().filter { it.isNotBlank() }.toList()
        if (lines.isEmpty()) {
            return ParsedSessionCsv("empty", emptyList(), emptyList(), 0, 0, 0, 0L, 0, 0)
        }
        val header = splitCsvLine(lines.first()).map { it.trim() }
        val indexByName = header.withIndex().associate { (i, name) -> name to i }
        val schema = identifySchema(header)

        val rows = ArrayList<ParsedTelemetryRow>(lines.size - 1)
        var malformed = 0
        var gaps = 0
        var brakeSamples = 0
        var droppedSum = 0L
        var pressurePopulated = 0
        var incomplete = 0
        var prevTs: Long? = null

        for (i in 1 until lines.size) {
            val fields = splitCsvLine(lines[i])
            if (fields.size < minOf(header.size, 2)) {
                malformed += 1
                continue
            }
            fun raw(name: String): String? {
                val idx = indexByName[name] ?: return null
                return fields.getOrNull(idx)?.trim()?.takeIf { it.isNotEmpty() && !it.equals("na", true) && !it.equals("unavailable", true) }
            }
            fun dbl(name: String): Double? = raw(name)?.toDoubleOrNull()?.takeIf { it.isFinite() }
            fun lng(name: String): Long? = raw(name)?.toLongOrNull()
            fun intv(name: String): Int? = raw(name)?.toIntOrNull()
            fun boolv(name: String): Boolean? = when (raw(name)?.lowercase()) {
                "true", "1", "yes" -> true
                "false", "0", "no" -> false
                else -> null
            }

            val ts = lng("timestamp_ms")
            if (ts != null && prevTs != null && (ts - prevTs) > GAP_THRESHOLD_MS) {
                gaps += 1
            }
            if (ts != null) prevTs = ts

            val brake = boolv("emergency_brake_active")
            if (brake == true) brakeSamples += 1
            val dropped = lng("dropped_events_delta")
            if (dropped != null && dropped > 0L) droppedSum += dropped
            if (boolv("pressure_evidence_populated") == true) pressurePopulated += 1
            if (boolv("batch_incomplete") == true) incomplete += 1

            rows.add(
                ParsedTelemetryRow(
                    timestampMs = ts,
                    state = raw("state"),
                    bottleneck = raw("bottleneck"),
                    avgFps = dbl("avg_fps"),
                    low1PctFps = dbl("low_1pct_fps"),
                    low01PctFps = dbl("low_0_1pct_fps"),
                    p95Ms = dbl("p95_ms"),
                    p99Ms = dbl("p99_ms"),
                    missedRatio = dbl("missed_ratio"),
                    cpuLittlePct = dbl("cpu_little_pct"),
                    cpuBigPct = dbl("cpu_big_pct"),
                    gpuUtilPct = dbl("gpu_util_pct"),
                    gpuFreqMhz = dbl("gpu_freq_mhz"),
                    cpuTempC = dbl("cpu_temp_c"),
                    gpuTempC = dbl("gpu_temp_c"),
                    uclampMin = intv("uclamp_min"),
                    bigMinCpus = intv("big_min_cpus"),
                    daemonRssKb = lng("daemon_rss_kb"),
                    maxBigCorePct = dbl("max_big_core_pct"),
                    thermalTaperScale = dbl("thermal_taper_scale"),
                    elapsedRealtimeMs = lng("elapsed_realtime_ms"),
                    sampleDtMs = lng("sample_dt_ms"),
                    skinC = dbl("skin_c"),
                    batteryC = dbl("battery_c"),
                    thermalThrottlingActive = boolv("thermal_throttling_active"),
                    coolingReasons = raw("cooling_reasons"),
                    gpuThermalPwrlevel = intv("gpu_thermal_pwrlevel"),
                    sensorConfidence = raw("sensor_confidence"),
                    thermalRecoveryBlockers = raw("thermal_recovery_blockers"),
                    effectiveUclampActive = boolv("effective_uclamp_active"),
                    bottleneckFlags = raw("bottleneck_flags"),
                    batteryWatts = dbl("battery_watts"),
                    batteryPowerDir = raw("battery_power_dir"),
                    batteryStatus = raw("battery_status"),
                    batteryCurrentUa = lng("battery_current_ua"),
                    batteryVoltageUv = lng("battery_voltage_uv"),
                    usbOnline = boolv("usb_online"),
                    thermalZone = raw("thermal_zone"),
                    thermalGuardBlockers = raw("thermal_guard_blockers"),
                    vendorCapReasons = raw("vendor_cap_reasons"),
                    droppedEventsDelta = dropped,
                    batchIncomplete = boolv("batch_incomplete"),
                    sceneState = raw("scene_state"),
                    pressureEvidencePopulated = boolv("pressure_evidence_populated"),
                    schedstatWaitRatio = dbl("schedstat_wait_ratio"),
                    psiSomeDeltaUs = lng("psi_some_delta_us"),
                    supervisorState = raw("supervisor_state"),
                    emergencyBrakeActive = brake,
                    appliedUclampMin = intv("applied_uclamp_min"),
                    clampedTidsCount = intv("clamped_tids_count"),
                    batteryLevelPct = intv("battery_level_pct"),
                    phase = raw("phase")
                )
            )
        }

        return ParsedSessionCsv(
            schema = schema,
            columns = header,
            rows = rows,
            malformedRows = malformed,
            gapsCount = gaps,
            emergencyBrakeSamples = brakeSamples,
            droppedEventTotal = droppedSum,
            pressurePopulatedSamples = pressurePopulated,
            batchIncompleteSamples = incomplete
        )
    }

    /** RFC-4180 aware single-line CSV splitter handling quoted commas and escaped quotes. */
    fun splitCsvLine(line: String): List<String> {
        val out = ArrayList<String>()
        val sb = StringBuilder()
        var inQuotes = false
        var i = 0
        while (i < line.length) {
            val ch = line[i]
            when {
                ch == '"' && inQuotes && i + 1 < line.length && line[i + 1] == '"' -> {
                    sb.append('"')
                    i += 1
                }
                ch == '"' -> inQuotes = !inQuotes
                ch == ',' && !inQuotes -> {
                    out.add(sb.toString())
                    sb.setLength(0)
                }
                else -> sb.append(ch)
            }
            i += 1
        }
        out.add(sb.toString())
        return out
    }

    fun schemaInfoJson(parsed: ParsedSessionCsv): String = buildString {
        append("{\"schema\":\"")
        append(parsed.schema)
        append("\",\"column_count\":")
        append(parsed.columns.size)
        append(",\"row_count\":")
        append(parsed.rows.size)
        append(",\"malformed_rows\":")
        append(parsed.malformedRows)
        append(",\"columns\":[")
        parsed.columns.forEachIndexed { idx, col ->
            if (idx > 0) append(',')
            append('"')
            append(col.replace("\"", "\\\""))
            append('"')
        }
        append("]}")
    }
}
