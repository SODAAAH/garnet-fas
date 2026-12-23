package com.garnet.fas.manager.data

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.put
import java.io.BufferedReader
import java.io.BufferedWriter
import java.io.EOFException
import java.io.File
import java.io.IOException
import java.io.InputStreamReader
import java.io.OutputStreamWriter
import java.net.InetSocketAddress
import java.net.Socket

sealed class ConnectionState {
    data object Disconnected : ConnectionState()
    data object Connecting : ConnectionState()
    data class Connected(val protocolVersion: Int) : ConnectionState()
    data class Error(val reason: String) : ConnectionState()
}

class IpcClient(
    private val filesDir: File,
    private val host: String = "127.0.0.1",
    private val port: Int = 47621
) : java.io.Closeable {
    private val json = Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
        encodeDefaults = true
    }

    private val mutex = Mutex()
    private var socket: Socket? = null
    private var reader: BufferedReader? = null
    private var writer: BufferedWriter? = null
    private var cachedToken: String? = null

    suspend fun ensureConnected(forceReloadToken: Boolean = false): Result<Int> = withContext(Dispatchers.IO) {
        mutex.withLock {
            ensureConnectedLocked(forceReloadToken = forceReloadToken)
        }
    }

    private fun ensureConnectedLocked(forceReloadToken: Boolean = false): Result<Int> {
        val alive = socket?.let { s ->
            s.isConnected && !s.isClosed && !s.isInputShutdown && !s.isOutputShutdown
        } == true
        if (alive && !forceReloadToken) {
            return Result.success(1)
        }
        closeLocked()
        if (forceReloadToken) {
            cachedToken = null
        }

        val token = readIpcToken(forceReload = forceReloadToken).getOrElse {
            return Result.failure(it)
        }

        return try {
            val s = Socket()
            s.connect(InetSocketAddress(host, port), 2000)
            s.soTimeout = 3000
            val w = BufferedWriter(OutputStreamWriter(s.getOutputStream(), Charsets.UTF_8))
            val r = BufferedReader(InputStreamReader(s.getInputStream(), Charsets.UTF_8))

            socket = s
            writer = w
            reader = r

            val authReq = buildJsonObject {
                put("cmd", "auth")
                put("token", token)
            }
            val authResp = sendRawLocked(authReq)
            if (authResp.status != "ok") {
                cachedToken = null
                closeLocked()
                return Result.failure(
                    AuthRejectedException(authResp.message ?: "IPC authentication rejected")
                )
            }

            val pingReq = buildJsonObject {
                put("cmd", "ping")
                put("client_protocol", 1)
            }
            val pingResp = sendRawLocked(pingReq)
            if (pingResp.status != "ok") {
                closeLocked()
                return Result.failure(
                    IllegalStateException(pingResp.message ?: "IPC protocol mismatch")
                )
            }

            Result.success(pingResp.protocol_version)
        } catch (e: Exception) {
            closeLocked()
            Result.failure(
                IllegalStateException("Daemon unavailable on $host:$port (${e.message})", e)
            )
        }
    }

    private class AuthRejectedException(message: String) : IllegalStateException(message)

    suspend fun getSnapshot(): Result<DaemonSnapshot> = request(
        buildJsonObject { put("cmd", "get_snapshot") }
    ).mapCatching { it.snapshot ?: error("Missing snapshot payload") }

    suspend fun getConfig(): Result<FasConfig> = request(
        buildJsonObject { put("cmd", "get_config") }
    ).mapCatching { it.config ?: error("Missing config payload") }

    suspend fun setOperatingMode(mode: OperatingMode): Result<String> = request(
        buildJsonObject {
            put("cmd", "set_operating_mode")
            put("mode", json.encodeToJsonElement(mode))
        }
    ).map { it.message ?: "updated" }

    suspend fun setProfile(profile: FasProfile): Result<String> = request(
        buildJsonObject {
            put("cmd", "set_profile")
            put("profile", json.encodeToJsonElement(profile))
        }
    ).map { it.message ?: "updated" }

    suspend fun updateProfileTuning(profile: FasProfile, tuning: ProfileTuning): Result<String> = request(
        buildJsonObject {
            put("cmd", "update_profile_tuning")
            put("profile", json.encodeToJsonElement(profile))
            put("tuning", json.encodeToJsonElement(tuning))
        }
    ).map { it.message ?: "updated" }

    suspend fun setControlMode(mode: ControlLawMode): Result<String> = request(
        buildJsonObject {
            put("cmd", "set_control_mode")
            put("mode", json.encodeToJsonElement(mode))
        }
    ).map { it.message ?: "updated" }

    suspend fun setEbpfEnabled(enabled: Boolean): Result<String> = request(
        buildJsonObject {
            put("cmd", "set_ebpf_enabled")
            put("enabled", enabled)
        }
    ).map { it.message ?: "updated" }

    suspend fun getSessionScorecards(): Result<List<SessionScorecard>> = request(
        buildJsonObject { put("cmd", "get_session_scorecards") }
    ).map { it.scorecards ?: emptyList() }

    suspend fun setActivationTier(tier: ActivationTier): Result<String> = request(
        buildJsonObject {
            put("cmd", "set_activation_tier")
            put("tier", json.encodeToJsonElement(tier))
        }
    ).map { it.message ?: "updated" }

    suspend fun setSystemProfileMode(mode: SystemProfileMode): Result<String> = request(
        buildJsonObject {
            put("cmd", "set_system_profile_mode")
            put("mode", json.encodeToJsonElement(mode))
        }
    ).map { it.message ?: "updated" }

    suspend fun setDisableAllTweaks(disabled: Boolean): Result<String> = request(
        buildJsonObject {
            put("cmd", "set_disable_all_tweaks")
            put("disabled", disabled)
        }
    ).map { it.message ?: "updated" }

    suspend fun setMacroConfig(macroOrch: MacroConfig): Result<String> = request(
        buildJsonObject {
            put("cmd", "set_macro_config")
            put("macro_orch", json.encodeToJsonElement(macroOrch))
        }
    ).map { it.message ?: "updated" }

    suspend fun getGames(): Result<List<GameProfileEntry>> = request(
        buildJsonObject { put("cmd", "get_games") }
    ).map { it.games ?: emptyList() }

    suspend fun upsertGame(game: GameProfileEntry): Result<String> = request(
        buildJsonObject {
            put("cmd", "upsert_game")
            put("game", json.encodeToJsonElement(game))
        }
    ).map { it.message ?: "updated" }

    suspend fun getLogs(limit: Int = 150): Result<List<String>> = request(
        buildJsonObject {
            put("cmd", "get_logs")
            put("limit", limit)
        }
    ).map { it.logs ?: emptyList() }

    suspend fun getSessions(limit: Int = 25): Result<List<SessionSummary>> = request(
        buildJsonObject {
            put("cmd", "get_sessions")
            put("limit", limit)
        }
    ).map { it.sessions ?: emptyList() }

    suspend fun getHardwareReport(): Result<HardwareCapabilitiesReport> = request(
        buildJsonObject { put("cmd", "get_hardware_report") }
    ).mapCatching { it.hardware ?: error("Missing hardware report") }

    suspend fun exportDiagnosticReport(): Result<Pair<String, String>> = request(
        buildJsonObject { put("cmd", "export_diagnostic_report") }
    ).mapCatching {
        Pair(it.exported_path ?: "", it.exported_json ?: "")
    }

    suspend fun safeDisable(): Result<String> = request(
        buildJsonObject { put("cmd", "safe_disable") }
    ).map { it.message ?: "disabled" }

    // Additive v4.1.0 authenticated session history, recording control & bounded chunked export IPC.
    suspend fun listSessionsPaged(
        offset: Int = 0,
        limit: Int = 20,
        beforeStartedMs: Long? = null,
        beforeSessionId: String? = null,
        snapshotMaxStartedMs: Long? = null,
        snapshotMaxSessionId: String? = null
    ): Result<SessionPageResult> = request(
        buildJsonObject {
            put("cmd", "list_sessions_paged")
            put("offset", offset)
            put("limit", limit)
            if (beforeStartedMs != null) put("before_started_ms", beforeStartedMs)
            if (beforeSessionId != null) put("before_session_id", beforeSessionId)
            if (snapshotMaxStartedMs != null) put("snapshot_max_started_ms", snapshotMaxStartedMs)
            if (snapshotMaxSessionId != null) put("snapshot_max_session_id", snapshotMaxSessionId)
        }
    ).map { resp ->
        val list = resp.sessions ?: emptyList()
        SessionPageResult(
            sessions = list,
            totalSessions = resp.total_sessions ?: list.size,
            hasMore = resp.has_more,
            snapshotMaxStartedMs = resp.snapshot_max_started_ms,
            snapshotMaxSessionId = resp.snapshot_max_session_id
        )
    }

    suspend fun getActiveSession(): Result<ActiveSessionStatus> = request(
        buildJsonObject { put("cmd", "get_active_session") }
    ).map { it.active_session ?: ActiveSessionStatus() }

    suspend fun startManualSession(pkg: String): Result<String> = request(
        buildJsonObject {
            put("cmd", "start_manual_session")
            put("package", pkg)
        }
    ).map { it.message ?: "manual recording requested" }

    suspend fun stopManualSession(sessionId: String? = null): Result<String> = request(
        buildJsonObject {
            put("cmd", "stop_manual_session")
            if (sessionId != null) put("session_id", sessionId)
        }
    ).map { it.message ?: "manual recording stop requested" }

    suspend fun setSessionRecordingMode(
        recordSessions: Boolean,
        mode: SessionRecordingMode
    ): Result<String> = request(
        buildJsonObject {
            put("cmd", "set_session_recording_mode")
            put("record_sessions", recordSessions)
            put("mode", json.encodeToJsonElement(mode))
        }
    ).map { it.message ?: "recording mode updated" }

    suspend fun getSessionDetail(sessionId: String): Result<SessionSummary> = request(
        buildJsonObject {
            put("cmd", "get_session_detail")
            put("session_id", sessionId)
        }
    ).mapCatching { it.session_detail ?: error("Missing session detail payload") }

    suspend fun readSessionChunk(
        sessionId: String,
        fileKind: String,
        offset: Long,
        maxBytes: Int = 24 * 1024
    ): Result<SessionChunkPayload> = request(
        buildJsonObject {
            put("cmd", "read_session_chunk")
            put("session_id", sessionId)
            put("file_kind", fileKind)
            put("offset", offset)
            put("max_bytes", maxBytes)
        }
    ).mapCatching { it.chunk ?: error("Missing session chunk payload") }

    suspend fun readLogChunk(offset: Long, maxBytes: Int = 24 * 1024): Result<SessionChunkPayload> = request(
        buildJsonObject {
            put("cmd", "read_log_chunk")
            put("offset", offset)
            put("max_bytes", maxBytes)
        }
    ).mapCatching { it.chunk ?: error("Missing log chunk payload") }

    suspend fun getRecordingStorageStatus(): Result<RecordingStorageStatus> = request(
        buildJsonObject { put("cmd", "get_recording_storage_status") }
    ).map { it.storage_status ?: RecordingStorageStatus() }

    private suspend fun request(payload: JsonObject): Result<IpcResponse> = withContext(Dispatchers.IO) {
        mutex.withLock {
            // Bounded 1-shot retry: on IO/EOF/broken-pipe or auth rejection, drop the stale socket,
            // reload files/ipc.token fresh from disk, reconnect, re-authenticate, and retry once.
            var lastError: Throwable? = null
            for (attempt in 0..1) {
                val forceReload = attempt == 1
                val connRes = ensureConnectedLocked(forceReloadToken = forceReload)
                if (connRes.isFailure) {
                    val err = connRes.exceptionOrNull()!!
                    lastError = err
                    closeLocked()
                    cachedToken = null
                    if (attempt == 0 && (err is AuthRejectedException || err.cause is IOException || err is IOException)) {
                        continue
                    }
                    return@withLock Result.failure(err)
                }

                try {
                    val resp = sendRawLocked(payload)
                    if (resp.status == "ok") {
                        return@withLock Result.success(resp)
                    }
                    if (attempt == 0 && (resp.code == "unauthorized" || resp.code == "auth_required")) {
                        closeLocked()
                        cachedToken = null
                        lastError = IllegalStateException("${resp.code}: ${resp.message}")
                        continue
                    }
                    return@withLock Result.failure(IllegalStateException("${resp.code}: ${resp.message}"))
                } catch (e: IOException) {
                    closeLocked()
                    cachedToken = null
                    lastError = e
                    if (attempt == 0) {
                        continue
                    }
                } catch (e: Exception) {
                    closeLocked()
                    return@withLock Result.failure(e)
                }
            }
            Result.failure(lastError ?: IllegalStateException("Daemon unreachable"))
        }
    }

    private fun sendRawLocked(payload: JsonObject): IpcResponse {
        val w = writer ?: throw IOException("IPC writer closed")
        val r = reader ?: throw IOException("IPC reader closed")
        w.write(payload.toString())
        w.newLine()
        w.flush()
        val line = r.readLine() ?: throw EOFException("Daemon closed IPC connection")
        return json.decodeFromString(IpcResponse.serializer(), line)
    }

    private fun readIpcToken(forceReload: Boolean = false): Result<String> {
        if (!forceReload) {
            cachedToken?.let { return Result.success(it) }
        }
        val file = File(filesDir, "ipc.token")
        if (file.canRead()) {
            val t = file.readText().trim()
            if (t.startsWith("gfas_")) {
                cachedToken = t
                return Result.success(t)
            }
        }
        return Result.failure(
            IllegalStateException(
                "Connection key not ready yet. Make sure the Garnet FAS module is enabled."
            )
        )
    }

    override fun close() {
        synchronized(this) { closeLocked() }
    }

    private fun closeLocked() {
        try { reader?.close() } catch (_: Exception) {}
        try { writer?.close() } catch (_: Exception) {}
        try { socket?.close() } catch (_: Exception) {}
        reader = null
        writer = null
        socket = null
    }
}
