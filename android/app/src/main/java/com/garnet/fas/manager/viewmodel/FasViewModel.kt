package com.garnet.fas.manager.viewmodel

import android.app.Application
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.drawable.BitmapDrawable
import android.graphics.drawable.Drawable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.garnet.fas.manager.data.ActivationTier
import com.garnet.fas.manager.data.ActiveSessionStatus
import com.garnet.fas.manager.data.ConnectionState
import com.garnet.fas.manager.data.ControlLawMode
import com.garnet.fas.manager.data.DaemonSnapshot
import com.garnet.fas.manager.data.FasConfig
import com.garnet.fas.manager.data.FasProfile
import com.garnet.fas.manager.data.GameProfileEntry
import com.garnet.fas.manager.data.HardwareCapabilitiesReport
import com.garnet.fas.manager.data.IpcClient
import com.garnet.fas.manager.data.IpcFasRepository
import com.garnet.fas.manager.data.MacroConfig
import com.garnet.fas.manager.data.OperatingMode
import com.garnet.fas.manager.data.ProfileTuning
import com.garnet.fas.manager.data.RecordingStorageStatus
import com.garnet.fas.manager.data.SessionRecordingMode
import com.garnet.fas.manager.data.SessionScorecard
import com.garnet.fas.manager.data.SessionSummary
import com.garnet.fas.manager.data.SystemProfileMode
import com.garnet.fas.manager.export.ParsedSessionCsv
import com.garnet.fas.manager.export.SessionCsvParser
import com.garnet.fas.manager.export.SessionExporter
import kotlinx.coroutines.CoroutineDispatcher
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

@Immutable
data class InstalledGameCandidate(
    val packageName: String,
    val label: String
)

@Immutable
data class FasUiState(
    val liveTelemetry: LiveTelemetryState = LiveTelemetryState(),
    val persistedConfig: PersistedConfigState = PersistedConfigState(),
    val editDraft: EditDraftState = EditDraftState(),
    val mutation: MutationState = MutationState(),
    val installedCandidates: List<InstalledGameCandidate> = emptyList(),
    val appIcons: Map<String, ImageBitmap> = emptyMap(),
    val appLabels: Map<String, String> = emptyMap(),
    val logs: List<String> = emptyList(),
    val sessions: List<SessionSummary> = emptyList(),
    val scorecards: List<SessionScorecard> = emptyList(),
    val hardwareReport: HardwareCapabilitiesReport? = null,
    val statusBanner: String? = null,
    val errorBanner: String? = null,
    val exportedReportPath: String? = null,
    // v4.1.0 Session History, Recording & Export state
    val historySessions: List<SessionSummary> = emptyList(),
    val totalHistorySessions: Int = 0,
    val historyLoading: Boolean = false,
    val sessionFormats: Map<String, String> = emptyMap(),
    val activeSession: ActiveSessionStatus = ActiveSessionStatus(),
    val storageStatus: RecordingStorageStatus? = null,
    val selectedSession: SessionSummary? = null,
    val selectedSessionCsv: ParsedSessionCsv? = null,
    val selectedSessionLoading: Boolean = false,
    val selectedSessionError: String? = null,
    val exportProgress: String? = null,
    val readyShareZip: File? = null,
    val readySaveZip: File? = null
) {
    val connection: ConnectionState get() = liveTelemetry.connection
    val snapshot: DaemonSnapshot? get() = liveTelemetry.snapshot
    val config: FasConfig? get() = persistedConfig.config
    val games: List<GameProfileEntry> get() = persistedConfig.games
    val isBusy: Boolean get() = mutation.isPending

    fun effectiveTuneDraft(): TuneDraftState {
        editDraft.tuneDraft?.let { return it }
        val cfg = persistedConfig.config
        val snap = liveTelemetry.snapshot
        return TuneStateMapper.buildPersistedTuneDraft(
            operatingMode = cfg?.general?.operating_mode ?: snap?.operating_mode ?: OperatingMode.MONITORING_ONLY,
            activationTier = cfg?.general?.activation_tier ?: snap?.activation_tier ?: ActivationTier.MONITOR_ONLY,
            systemProfileMode = cfg?.general?.system_profile_mode ?: snap?.system_profile_mode ?: SystemProfileMode.AUTO,
            fasProfile = cfg?.general?.profile ?: snap?.profile ?: FasProfile.GAMING,
            customTuning = cfg?.profiles?.custom ?: ProfileTuning()
        )
    }
}

class FasStateController(
    private val repository: FasRepository,
    private val clockMs: () -> Long = { System.currentTimeMillis() },
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO
) {
    private val _uiState = MutableStateFlow(FasUiState())
    val uiState: StateFlow<FasUiState> = _uiState.asStateFlow()

    private val mutationEpoch = AtomicLong(0L)
    private val activeMutations = AtomicInteger(0)
    private val thermalDebouncer = ThermalStageDebouncer()

    suspend fun refreshSnapshotOnce(fetchSecondaryIfMissing: Boolean = true): Boolean {
        val reqEpoch = mutationEpoch.get()
        var needsSecondary = false
        val snapRes = repository.getSnapshot()
        snapRes.fold(
            onSuccess = { snap ->
                val isStale = mutationEpoch.get() != reqEpoch || activeMutations.get() > 0
                val now = clockMs()
                val displayedThermal = thermalDebouncer.update(snap.thermal.thermal_stage, now)
                _uiState.update { cur ->
                    needsSecondary = cur.persistedConfig.config == null || cur.hardwareReport == null
                    val nextLive = cur.liveTelemetry.copy(
                        connection = ConnectionState.Connected(snap.protocol_version),
                        snapshot = if (isStale) cur.liveTelemetry.snapshot else snap,
                        lastReceivedMs = now,
                        displayedThermalStage = if (isStale) cur.liveTelemetry.displayedThermalStage else displayedThermal
                    )
                    // Never overwrite a dirty editDraft on telemetry refresh!
                    cur.copy(
                        liveTelemetry = nextLive,
                        errorBanner = if (cur.liveTelemetry.connection is ConnectionState.Error) null else cur.errorBanner
                    )
                }
            },
            onFailure = { err ->
                _uiState.update { cur ->
                    cur.copy(
                        liveTelemetry = cur.liveTelemetry.copy(
                            connection = ConnectionState.Error(err.message ?: "Daemon unreachable")
                        )
                    )
                }
            }
        )
        return fetchSecondaryIfMissing && needsSecondary && activeMutations.get() == 0
    }

    suspend fun refreshSecondaryData() {
        val reqEpoch = mutationEpoch.get()
        val cfg = repository.getConfig().getOrNull()
        val gms = repository.getGames().getOrNull()
        val lgs = repository.getLogs(150).getOrNull()
        val ses = repository.getSessions(25).getOrNull()
        val cards = repository.getSessionScorecards().getOrNull()
        val hw = repository.getHardwareReport().getOrNull()
        val isStale = mutationEpoch.get() != reqEpoch || activeMutations.get() > 0
        _uiState.update { cur ->
            val nextPersisted = if (isStale) {
                cur.persistedConfig
            } else {
                cur.persistedConfig.copy(
                    config = cfg ?: cur.persistedConfig.config,
                    games = gms ?: cur.persistedConfig.games,
                    localConfirmedVersion = if (cfg != null || gms != null) {
                        cur.persistedConfig.localConfirmedVersion + 1L
                    } else {
                        cur.persistedConfig.localConfirmedVersion
                    }
                )
            }
            cur.copy(
                persistedConfig = nextPersisted,
                logs = lgs ?: cur.logs,
                sessions = ses ?: cur.sessions,
                scorecards = cards ?: cur.scorecards,
                hardwareReport = hw ?: cur.hardwareReport
            )
        }
    }

    fun updateTuneDraftCustom(tuning: ProfileTuning) {
        _uiState.update { cur ->
            val base = cur.effectiveTuneDraft().copy(customTuning = tuning)
            val persisted = cur.persistedConfig.config?.general
            val persistedCustom = cur.persistedConfig.config?.profiles?.custom ?: ProfileTuning()
            val dirty = if (persisted != null) {
                TuneStateMapper.evaluateTuneDirty(
                    draft = base,
                    persistedOperatingMode = persisted.operating_mode,
                    persistedTier = persisted.activation_tier,
                    persistedSystemMode = persisted.system_profile_mode,
                    persistedFasProfile = persisted.profile,
                    persistedCustom = persistedCustom
                )
            } else true
            cur.copy(editDraft = cur.editDraft.copy(tuneDraft = base.copy(isDirty = dirty)))
        }
    }

    fun resetTuneDraft() {
        _uiState.update { cur ->
            cur.copy(
                editDraft = cur.editDraft.copy(tuneDraft = null),
                mutation = cur.mutation.copy(lastResult = MutationResult.Idle),
                statusBanner = null,
                errorBanner = null
            )
        }
    }

    suspend fun selectBoostMode(choice: BoostModeChoice) {
        val cur = _uiState.value
        val persistedTier = cur.persistedConfig.config?.general?.activation_tier
            ?: cur.liveTelemetry.snapshot?.activation_tier
            ?: ActivationTier.MONITOR_ONLY
        val commands = TuneStateMapper.planBoostModeCommands(choice, persistedTier)
        executeSequentialCommands(
            label = "Boost Mode: ${choice.label}",
            commands = commands,
            successMsg = "Boost mode set to ${choice.label}"
        )
    }

    suspend fun selectPerformanceProfile(choice: PerformanceProfileChoice) {
        val cur = _uiState.value
        val persistedTier = cur.persistedConfig.config?.general?.activation_tier
            ?: cur.liveTelemetry.snapshot?.activation_tier
            ?: ActivationTier.MONITOR_ONLY
        val persistedMode = cur.persistedConfig.config?.general?.operating_mode
            ?: cur.liveTelemetry.snapshot?.operating_mode
            ?: OperatingMode.MONITORING_ONLY
        val commands = TuneStateMapper.planProfileCommands(choice, persistedTier, persistedMode)
        executeSequentialCommands(
            label = "Profile: ${choice.label}",
            commands = commands,
            successMsg = "Performance profile set to ${choice.label}"
        )
    }

    suspend fun setOperatingMode(mode: OperatingMode) {
        executeSingleCommand("Mode updated") { repository.setOperatingMode(mode) }
    }

    suspend fun setProfile(profile: FasProfile) {
        executeSingleCommand("Profile switched") { repository.setProfile(profile) }
    }

    suspend fun updateProfileTuning(profile: FasProfile, tuning: ProfileTuning) {
        val ok = executeSingleCommand("Saved $profile tuning") {
            repository.updateProfileTuning(profile, tuning)
        }
        if (ok) {
            _uiState.update { it.copy(editDraft = it.editDraft.copy(tuneDraft = null)) }
        }
    }

    suspend fun setControlMode(mode: ControlLawMode) {
        val label = if (mode == ControlLawMode.ADPF_PID) "Smart Boost (PID)" else "Simple Steps"
        executeSingleCommand("Boost style set to $label") { repository.setControlMode(mode) }
    }

    suspend fun setEbpfEnabled(enabled: Boolean) {
        val msg = if (enabled) "Fast frame sensor turned on" else "Using standard FPS reader"
        executeSingleCommand(msg) { repository.setEbpfEnabled(enabled) }
    }

    suspend fun setActivationTier(tier: ActivationTier) {
        val label = when (tier) {
            ActivationTier.MONITOR_ONLY -> "Monitor Only"
            ActivationTier.CONTROLLED -> "Manual (Fixed)"
            ActivationTier.AUTONOMOUS -> "Autonomous"
        }
        executeSingleCommand("Control tier set to $label") { repository.setActivationTier(tier) }
    }

    suspend fun setSystemProfileMode(mode: SystemProfileMode) {
        val label = mode.name.lowercase().replaceFirstChar { it.uppercase() }
        executeSingleCommand("Power profile set to $label") { repository.setSystemProfileMode(mode) }
    }

    suspend fun setDisableAllTweaks(disabled: Boolean) {
        val msg = if (disabled) "All tweaks paused and defaults restored" else "Pause turned off"
        executeSingleCommand(msg) { repository.setDisableAllTweaks(disabled) }
    }

    suspend fun setMacroConfig(macroOrch: MacroConfig) {
        executeSingleCommand("Advanced options saved") { repository.setMacroConfig(macroOrch) }
    }

    fun openGameDraft(entry: GameProfileEntry) {
        _uiState.update { cur ->
            cur.copy(editDraft = cur.editDraft.copy(gameDraft = GameDraftState(original = entry, draft = entry)))
        }
    }

    fun updateGameDraft(entry: GameProfileEntry) {
        _uiState.update { cur ->
            val current = cur.editDraft.gameDraft ?: GameDraftState(original = entry, draft = entry)
            cur.copy(editDraft = cur.editDraft.copy(gameDraft = current.copy(draft = entry)))
        }
    }

    fun clearGameDraft() {
        _uiState.update { cur ->
            cur.copy(editDraft = cur.editDraft.copy(gameDraft = null))
        }
    }

    suspend fun upsertGameProfile(entry: GameProfileEntry): Boolean {
        val ok = executeSingleCommand("Saved settings for ${entry.display_name}") {
            repository.upsertGame(entry)
        }
        if (ok) {
            _uiState.update { cur ->
                val clearDraft = cur.editDraft.gameDraft?.draft?.pkg == entry.pkg
                cur.copy(editDraft = if (clearDraft) cur.editDraft.copy(gameDraft = null) else cur.editDraft)
            }
        }
        return ok
    }

    suspend fun safeDisableDaemon(): Boolean =
        executeSingleCommand("Garnet FAS turned off and defaults restored") {
            repository.safeDisable()
        }

    suspend fun exportDiagnostics(externalFilesDir: File?) {
        _uiState.update {
            it.copy(
                mutation = it.mutation.copy(inFlightCount = it.mutation.inFlightCount + 1, lastResult = MutationResult.Pending("Exporting report")),
                errorBanner = null,
                statusBanner = null
            )
        }
        repository.exportDiagnosticReport().fold(
            onSuccess = { (daemonPath, jsonPayload) ->
                val localPath = withContext(ioDispatcher) {
                    val dir = externalFilesDir ?: return@withContext null
                    try {
                        val file = File(dir, "garnet_fas_diagnostic_${clockMs()}.json")
                        file.writeText(jsonPayload)
                        file.absolutePath
                    } catch (_: Exception) {
                        null
                    }
                }
                val msg = if (localPath != null) {
                    "Exported to $daemonPath (copy: $localPath)"
                } else {
                    "Exported to $daemonPath"
                }
                _uiState.update {
                    it.copy(
                        exportedReportPath = localPath ?: daemonPath,
                        statusBanner = msg,
                        mutation = it.mutation.copy(
                            inFlightCount = (it.mutation.inFlightCount - 1).coerceAtLeast(0),
                            lastResult = MutationResult.Succeeded(msg)
                        )
                    )
                }
            },
            onFailure = { err ->
                val msg = err.message ?: "Export failed"
                _uiState.update {
                    it.copy(
                        errorBanner = msg,
                        mutation = it.mutation.copy(
                            inFlightCount = (it.mutation.inFlightCount - 1).coerceAtLeast(0),
                            lastResult = MutationResult.Failed(msg)
                        )
                    )
                }
            }
        )
    }

    fun clearBanners() {
        _uiState.update { it.copy(statusBanner = null, errorBanner = null) }
    }

    fun clearExportTargets() {
        _uiState.update { it.copy(readyShareZip = null, readySaveZip = null, exportProgress = null) }
    }

    suspend fun refreshHistory(reset: Boolean = true, pageSize: Int = 20) {
        val curOffset = if (reset) 0 else _uiState.value.historySessions.size
        _uiState.update { it.copy(historyLoading = true) }
        val activeRes = repository.getActiveSession()
        val storageRes = repository.getRecordingStorageStatus()
        val pageRes = repository.listSessionsPaged(curOffset, pageSize)
        val mergedSessions = if (pageRes.isSuccess) {
            val p = pageRes.getOrThrow()
            if (reset) p.sessions else (_uiState.value.historySessions + p.sessions).distinctBy { it.session_id }
        } else {
            _uiState.value.historySessions
        }
        _uiState.update { cur ->
            cur.copy(
                historySessions = mergedSessions,
                totalHistorySessions = pageRes.getOrNull()?.totalSessions ?: cur.totalHistorySessions,
                historyLoading = false,
                activeSession = activeRes.getOrNull() ?: cur.activeSession,
                storageStatus = storageRes.getOrNull() ?: cur.storageStatus,
                errorBanner = pageRes.exceptionOrNull()?.message ?: cur.errorBanner
            )
        }
        // Populate CSV header schema metadata lazily via bounded 1-byte authenticated IPC reads
        // so History cards display honest format labels without reading entire CSV files.
        val missingFormatIds = mergedSessions
            .map { it.session_id }
            .filterNot { it in _uiState.value.sessionFormats }
        if (missingFormatIds.isNotEmpty()) {
            val resolved = withContext(ioDispatcher) {
                buildMap<String, String> {
                    for (sid in missingFormatIds) {
                        val schema = runCatching {
                            repository.readSessionChunk(sid, "csv", 0L, 1).getOrNull()?.csv_schema
                        }.getOrNull()
                        put(sid, schema?.takeIf { it.isNotBlank() } ?: "unknown:0")
                    }
                }
            }
            _uiState.update { cur ->
                cur.copy(sessionFormats = cur.sessionFormats + resolved)
            }
        }
    }

    suspend fun refreshActiveSession() {
        repository.getActiveSession().onSuccess { active ->
            _uiState.update { it.copy(activeSession = active) }
        }
    }

    suspend fun startManualSession(pkg: String): Boolean {
        _uiState.update {
            it.copy(
                statusBanner = "Request pending daemon confirmation...",
                errorBanner = null
            )
        }
        val reqRes = repository.startManualSession(pkg)
        if (reqRes.isFailure) {
            val msg = reqRes.exceptionOrNull()?.message ?: "Start request rejected"
            _uiState.update { it.copy(statusBanner = null, errorBanner = msg) }
            return false
        }
        // Poll authoritative daemon state briefly (up to ~3 s) until confirmed or rejected.
        var confirmed = false
        var rejectedError: String? = null
        for (attempt in 0..9) {
            val active = repository.getActiveSession().getOrNull()
            if (active != null) {
                _uiState.update { it.copy(activeSession = active) }
                if (active.isRecording && active.isManual) {
                    confirmed = true
                    break
                }
                if (!active.last_recording_error.isNullOrBlank()) {
                    rejectedError = active.last_recording_error
                    break
                }
            }
            if (attempt < 9) delay(300L)
        }
        refreshHistory(reset = true)
        return when {
            confirmed -> {
                _uiState.update { it.copy(statusBanner = "Manual match recording started", errorBanner = null) }
                true
            }
            rejectedError != null -> {
                _uiState.update { it.copy(statusBanner = null, errorBanner = "Recording rejected: $rejectedError") }
                false
            }
            else -> {
                _uiState.update {
                    it.copy(
                        statusBanner = "Start request sent — awaiting daemon confirmation",
                        errorBanner = null
                    )
                }
                false
            }
        }
    }

    suspend fun stopManualSession(sessionId: String? = null): Boolean {
        val stopRes = repository.stopManualSession(sessionId)
        if (stopRes.isFailure) {
            val msg = stopRes.exceptionOrNull()?.message ?: "Stop request rejected"
            _uiState.update { it.copy(statusBanner = null, errorBanner = msg) }
            return false
        }
        val reply = stopRes.getOrNull().orEmpty()
        val msg = when (reply) {
            "already_stopped" -> "No active manual session (already stopped)"
            "already_stopping" -> "Stop already in progress"
            else -> "Stop requested — finalizing session"
        }
        _uiState.update { it.copy(statusBanner = msg, errorBanner = null) }
        refreshActiveSession()
        refreshHistory(reset = true)
        return true
    }

    fun reportExportError(message: String) {
        _uiState.update { it.copy(exportProgress = null, statusBanner = null, errorBanner = message) }
    }

    fun reportExportSuccess(message: String) {
        _uiState.update { it.copy(exportProgress = null, statusBanner = message, errorBanner = null) }
    }

    suspend fun setSessionRecordingMode(recordSessions: Boolean, mode: SessionRecordingMode): Boolean {
        val label = when {
            !recordSessions || mode == SessionRecordingMode.DISABLED -> "Recording disabled"
            mode == SessionRecordingMode.AUTO_ACTIVE_GAME_USE -> "Auto Active Game Use enabled (opt-in)"
            else -> "Manual Match Recording selected"
        }
        val ok = executeSingleCommand(label) {
            repository.setSessionRecordingMode(recordSessions, mode)
        }
        refreshActiveSession()
        return ok
    }

    suspend fun openSessionDetail(summary: SessionSummary) {
        _uiState.update {
            it.copy(
                selectedSession = summary,
                selectedSessionCsv = null,
                selectedSessionLoading = true,
                selectedSessionError = null
            )
        }
        val freshSummary = repository.getSessionDetail(summary.session_id).getOrDefault(summary)
        val csvRes = withContext(ioDispatcher) {
            val baos = java.io.ByteArrayOutputStream()
            var offset = 0L
            while (true) {
                val chunk = repository.readSessionChunk(
                    summary.session_id,
                    "csv",
                    offset,
                    SessionExporter.CHUNK_RAW_BYTES
                ).getOrElse { return@withContext Result.failure(it) }
                val bytes = if (chunk.data_base64.isNotEmpty()) {
                    java.util.Base64.getDecoder().decode(chunk.data_base64)
                } else {
                    ByteArray(0)
                }
                if (bytes.isEmpty() && !chunk.eof) {
                    return@withContext Result.failure(IllegalStateException("Empty CSV chunk"))
                }
                baos.write(bytes)
                offset += bytes.size
                if (chunk.eof || offset >= chunk.total_bytes) break
            }
            Result.success(SessionCsvParser.parse(baos.toString(Charsets.UTF_8.name())))
        }
        _uiState.update { cur ->
            if (cur.selectedSession?.session_id != summary.session_id) return@update cur
            val parsed = csvRes.getOrNull()
            val updatedFormats = if (parsed != null && SessionCsvParser.hasValidHeaderColumns(parsed.columns)) {
                cur.sessionFormats + (summary.session_id to "${parsed.schema}:${parsed.columns.size}")
            } else {
                cur.sessionFormats
            }
            cur.copy(
                selectedSession = freshSummary,
                selectedSessionCsv = parsed,
                sessionFormats = updatedFormats,
                selectedSessionLoading = false,
                selectedSessionError = csvRes.exceptionOrNull()?.message
            )
        }
    }

    fun closeSessionDetail() {
        _uiState.update {
            it.copy(
                selectedSession = null,
                selectedSessionCsv = null,
                selectedSessionLoading = false,
                selectedSessionError = null
            )
        }
    }

    suspend fun exportSessionsToCache(
        cacheDir: File,
        sessions: List<SessionSummary>,
        includeLogs: Boolean,
        forShare: Boolean
    ) {
        _uiState.update {
            it.copy(exportProgress = "Preparing export...", readyShareZip = null, readySaveZip = null, errorBanner = null)
        }
        val res = SessionExporter.exportSessionsToZip(
            repository = repository,
            cacheDir = cacheDir,
            sessions = sessions,
            includeLogs = includeLogs,
            nowMs = clockMs(),
            onProgress = { msg -> _uiState.update { it.copy(exportProgress = msg) } }
        )
        res.fold(
            onSuccess = { exported ->
                _uiState.update {
                    it.copy(
                        exportProgress = null,
                        readyShareZip = if (forShare) exported.zipFile else null,
                        readySaveZip = if (!forShare) exported.zipFile else null,
                        statusBanner = "Export ready: ${sessions.size} session(s) (${exported.totalBytes / 1024} KiB)"
                    )
                }
            },
            onFailure = { err ->
                _uiState.update {
                    it.copy(
                        exportProgress = null,
                        errorBanner = err.message ?: "Export failed"
                    )
                }
            }
        )
    }

    suspend fun exportAllSessionsFromDaemon(cacheDir: File, forShare: Boolean) {
        _uiState.update {
            it.copy(
                exportProgress = "Loading full session index...",
                readyShareZip = null,
                readySaveZip = null,
                errorBanner = null
            )
        }
        val allRes = SessionExporter.fetchAllSessionsPaged(repository)
        val all = allRes.getOrElse { err ->
            _uiState.update {
                it.copy(
                    exportProgress = null,
                    errorBanner = "Export failed while loading session list: ${err.message}"
                )
            }
            return
        }
        if (all.isEmpty()) {
            _uiState.update {
                it.copy(exportProgress = null, errorBanner = "No sessions available to export.")
            }
            return
        }
        exportSessionsToCache(
            cacheDir = cacheDir,
            sessions = all,
            includeLogs = true,
            forShare = forShare
        )
    }

    suspend fun exportLogsOnlyToCache(cacheDir: File, forShare: Boolean) {
        _uiState.update {
            it.copy(exportProgress = "Exporting diagnostic log...", readyShareZip = null, readySaveZip = null, errorBanner = null)
        }
        val res = SessionExporter.exportLogsOnlyToZip(repository, cacheDir, nowMs = clockMs())
        res.fold(
            onSuccess = { exported ->
                _uiState.update {
                    it.copy(
                        exportProgress = null,
                        readyShareZip = if (forShare) exported.zipFile else null,
                        readySaveZip = if (!forShare) exported.zipFile else null,
                        statusBanner = "Log export ready (${exported.totalBytes / 1024} KiB)"
                    )
                }
            },
            onFailure = { err ->
                _uiState.update {
                    it.copy(
                        exportProgress = null,
                        errorBanner = err.message ?: "Log export failed"
                    )
                }
            }
        )
    }

    fun setInstalledMetadata(
        candidates: List<InstalledGameCandidate>,
        labels: Map<String, String>,
        icons: Map<String, ImageBitmap>
    ) {
        _uiState.update { cur ->
            cur.copy(
                installedCandidates = candidates,
                appLabels = cur.appLabels + labels,
                appIcons = cur.appIcons + icons
            )
        }
    }

    /**
     * Executes sequential IPC commands honestly without claiming atomicity.
     * Tracks every step, surfaces partial failures, and refreshes persisted config afterward.
     */
    private suspend fun executeSequentialCommands(
        label: String,
        commands: List<MutationCommand>,
        successMsg: String
    ): Boolean {
        if (commands.isEmpty()) return true
        val myEpoch = mutationEpoch.incrementAndGet()
        activeMutations.incrementAndGet()
        _uiState.update {
            it.copy(
                mutation = it.mutation.copy(
                    activeEpoch = myEpoch,
                    inFlightCount = activeMutations.get(),
                    lastResult = MutationResult.Pending(label)
                ),
                errorBanner = null,
                statusBanner = null
            )
        }

        val applied = mutableListOf<String>()
        val failed = mutableListOf<String>()
        var lastError: String? = null

        for (cmd in commands) {
            val (stepName, res) = when (cmd) {
                is MutationCommand.SetActivationTier ->
                    "tier=${cmd.tier.name.lowercase()}" to repository.setActivationTier(cmd.tier)
                is MutationCommand.SetOperatingMode ->
                    "mode=${cmd.mode.name.lowercase()}" to repository.setOperatingMode(cmd.mode)
                is MutationCommand.SetSystemProfileMode ->
                    "system_profile=${cmd.mode.name.lowercase()}" to repository.setSystemProfileMode(cmd.mode)
                is MutationCommand.SetProfile ->
                    "profile=${cmd.profile.name.lowercase()}" to repository.setProfile(cmd.profile)
            }
            res.fold(
                onSuccess = { applied.add(stepName) },
                onFailure = { err ->
                    failed.add(stepName)
                    lastError = err.message ?: "Command rejected"
                }
            )
            if (res.isFailure) break
        }

        val remaining = activeMutations.decrementAndGet()
        val isLatest = mutationEpoch.get() == myEpoch
        if (isLatest) {
            val resultState = when {
                failed.isEmpty() -> MutationResult.Succeeded(successMsg)
                applied.isNotEmpty() -> MutationResult.PartialFailure(
                    appliedSteps = applied.toList(),
                    failedSteps = failed.toList(),
                    message = "Applied ${applied.joinToString(", ")}; failed ${failed.joinToString(", ")}: $lastError"
                )
                else -> MutationResult.Failed(lastError ?: "Command rejected")
            }
            _uiState.update {
                it.copy(
                    mutation = it.mutation.copy(
                        inFlightCount = remaining,
                        lastResult = resultState
                    ),
                    statusBanner = if (failed.isEmpty()) successMsg else null,
                    errorBanner = when (resultState) {
                        is MutationResult.PartialFailure -> resultState.message
                        is MutationResult.Failed -> resultState.message
                        else -> null
                    }
                )
            }
        } else {
            _uiState.update {
                it.copy(mutation = it.mutation.copy(inFlightCount = remaining))
            }
        }

        if (remaining == 0) {
            refreshSnapshotOnce(fetchSecondaryIfMissing = false)
            refreshSecondaryData()
        }
        return failed.isEmpty()
    }

    private suspend fun executeSingleCommand(
        successMsg: String,
        block: suspend () -> Result<String>
    ): Boolean {
        val myEpoch = mutationEpoch.incrementAndGet()
        activeMutations.incrementAndGet()
        _uiState.update {
            it.copy(
                mutation = it.mutation.copy(
                    activeEpoch = myEpoch,
                    inFlightCount = activeMutations.get(),
                    lastResult = MutationResult.Pending(successMsg)
                ),
                errorBanner = null,
                statusBanner = null
            )
        }
        val res = block()
        val remaining = activeMutations.decrementAndGet()
        val isLatest = mutationEpoch.get() == myEpoch
        res.fold(
            onSuccess = {
                _uiState.update {
                    it.copy(
                        mutation = it.mutation.copy(
                            inFlightCount = remaining,
                            lastResult = if (isLatest) MutationResult.Succeeded(successMsg) else it.mutation.lastResult
                        ),
                        statusBanner = if (isLatest) successMsg else it.statusBanner
                    )
                }
            },
            onFailure = { err ->
                val msg = err.message ?: "Command rejected"
                _uiState.update {
                    it.copy(
                        mutation = it.mutation.copy(
                            inFlightCount = remaining,
                            lastResult = if (isLatest) MutationResult.Failed(msg) else it.mutation.lastResult
                        ),
                        errorBanner = if (isLatest) msg else it.errorBanner
                    )
                }
            }
        )
        if (remaining == 0) {
            refreshSnapshotOnce(fetchSecondaryIfMissing = false)
            refreshSecondaryData()
        }
        return res.isSuccess
    }
}

class FasViewModel(application: Application) : AndroidViewModel(application) {
    private val ipc = IpcClient(application.filesDir)
    private val controller = FasStateController(IpcFasRepository(ipc))
    val uiState: StateFlow<FasUiState> = controller.uiState

    private var pollingJob: Job? = null
    private var exportJob: Job? = null
    private var metadataLoaded = false
    private val iconCache = mutableMapOf<String, ImageBitmap>()
    private val labelCache = mutableMapOf<String, String>()

    init {
        SessionExporter.pruneOldExports(application.cacheDir)
        loadInstalledAppsOnce()
    }

    /** Single authoritative foreground-only polling owner. */
    fun onForegroundChanged(isForeground: Boolean) {
        if (isForeground) {
            if (pollingJob?.isActive == true) return
            pollingJob = viewModelScope.launch {
                val needSec = controller.refreshSnapshotOnce(fetchSecondaryIfMissing = true)
                if (needSec || controller.uiState.value.persistedConfig.config == null) {
                    controller.refreshSecondaryData()
                }
                delay(1000L)
                while (isActive) {
                    val fetchSec = controller.refreshSnapshotOnce(fetchSecondaryIfMissing = true)
                    if (fetchSec) {
                        controller.refreshSecondaryData()
                    }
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
            controller.refreshSnapshotOnce(fetchSecondaryIfMissing = false)
            controller.refreshSecondaryData()
        }
    }

    fun refreshSecondaryData() {
        viewModelScope.launch { controller.refreshSecondaryData() }
    }

    fun selectBoostMode(choice: BoostModeChoice) {
        viewModelScope.launch { controller.selectBoostMode(choice) }
    }

    fun selectPerformanceProfile(choice: PerformanceProfileChoice) {
        viewModelScope.launch { controller.selectPerformanceProfile(choice) }
    }

    fun updateTuneDraftCustom(tuning: ProfileTuning) {
        controller.updateTuneDraftCustom(tuning)
    }

    fun resetTuneDraft() {
        controller.resetTuneDraft()
    }

    fun setOperatingMode(mode: OperatingMode) {
        viewModelScope.launch { controller.setOperatingMode(mode) }
    }

    fun setProfile(profile: FasProfile) {
        viewModelScope.launch { controller.setProfile(profile) }
    }

    fun updateProfileTuning(profile: FasProfile, tuning: ProfileTuning) {
        viewModelScope.launch { controller.updateProfileTuning(profile, tuning) }
    }

    fun setControlMode(mode: ControlLawMode) {
        viewModelScope.launch { controller.setControlMode(mode) }
    }

    fun setEbpfEnabled(enabled: Boolean) {
        viewModelScope.launch { controller.setEbpfEnabled(enabled) }
    }

    fun setActivationTier(tier: ActivationTier) {
        viewModelScope.launch { controller.setActivationTier(tier) }
    }

    fun setSystemProfileMode(mode: SystemProfileMode) {
        viewModelScope.launch { controller.setSystemProfileMode(mode) }
    }

    fun setDisableAllTweaks(disabled: Boolean) {
        viewModelScope.launch { controller.setDisableAllTweaks(disabled) }
    }

    fun setMacroConfig(macroOrch: MacroConfig) {
        viewModelScope.launch { controller.setMacroConfig(macroOrch) }
    }

    fun openGameDraft(entry: GameProfileEntry) = controller.openGameDraft(entry)
    fun updateGameDraft(entry: GameProfileEntry) = controller.updateGameDraft(entry)
    fun clearGameDraft() = controller.clearGameDraft()

    fun upsertGameProfile(entry: GameProfileEntry) {
        viewModelScope.launch { controller.upsertGameProfile(entry) }
    }

    fun safeDisableDaemon() {
        viewModelScope.launch { controller.safeDisableDaemon() }
    }

    fun exportDiagnostics() {
        viewModelScope.launch {
            controller.exportDiagnostics(getApplication<Application>().getExternalFilesDir(null))
        }
    }

    fun clearBanners() = controller.clearBanners()

    fun refreshHistory(reset: Boolean = true) {
        viewModelScope.launch { controller.refreshHistory(reset = reset) }
    }

    fun startManualSession(pkg: String) {
        viewModelScope.launch { controller.startManualSession(pkg) }
    }

    fun stopManualSession(sessionId: String? = null) {
        viewModelScope.launch { controller.stopManualSession(sessionId) }
    }

    fun setSessionRecordingMode(recordSessions: Boolean, mode: SessionRecordingMode) {
        viewModelScope.launch { controller.setSessionRecordingMode(recordSessions, mode) }
    }

    fun openSessionDetail(summary: SessionSummary) {
        viewModelScope.launch { controller.openSessionDetail(summary) }
    }

    fun closeSessionDetail() = controller.closeSessionDetail()

    fun exportSessions(sessions: List<SessionSummary>, includeLogs: Boolean = true, forShare: Boolean = true) {
        exportJob?.cancel()
        exportJob = viewModelScope.launch {
            controller.exportSessionsToCache(
                cacheDir = getApplication<Application>().cacheDir,
                sessions = sessions,
                includeLogs = includeLogs,
                forShare = forShare
            )
        }
    }

    fun exportAllSessions(forShare: Boolean = false) {
        exportJob?.cancel()
        exportJob = viewModelScope.launch {
            controller.exportAllSessionsFromDaemon(
                cacheDir = getApplication<Application>().cacheDir,
                forShare = forShare
            )
        }
    }

    fun exportLogsOnly(forShare: Boolean = true) {
        exportJob?.cancel()
        exportJob = viewModelScope.launch {
            controller.exportLogsOnlyToCache(
                cacheDir = getApplication<Application>().cacheDir,
                forShare = forShare
            )
        }
    }

    fun cancelExport() {
        exportJob?.cancel()
        exportJob = null
        controller.clearExportTargets()
    }

    fun clearExportTargets() = controller.clearExportTargets()

    fun reportExportError(message: String) = controller.reportExportError(message)

    fun copyZipToUri(zipFile: File, uri: android.net.Uri) {
        viewModelScope.launch {
            val out = try {
                getApplication<Application>().contentResolver.openOutputStream(uri)
            } catch (e: Exception) {
                controller.clearExportTargets()
                controller.reportExportError("Destination unavailable: ${e.message ?: "permission denied"}")
                return@launch
            }
            if (out == null) {
                controller.clearExportTargets()
                controller.reportExportError("Destination unavailable: could not open output file.")
                return@launch
            }
            val res = SessionExporter.copyZipToUri(zipFile, out)
            controller.clearExportTargets()
            res.fold(
                onSuccess = {
                    controller.reportExportSuccess("Saved ZIP export (${zipFile.length() / 1024} KiB)")
                },
                onFailure = { e ->
                    controller.reportExportError("Failed saving export: ${e.message ?: "write error"}")
                }
            )
        }
    }

    fun loadIconForPackage(pkg: String) {
        if (iconCache.containsKey(pkg)) return
        viewModelScope.launch(Dispatchers.IO) {
            val pm = getApplication<Application>().packageManager
            try {
                val appInfo = pm.getApplicationInfo(pkg, 0)
                val label = pm.getApplicationLabel(appInfo).toString()
                val bmp = drawableToImageBitmap(pm.getApplicationIcon(appInfo), 96)
                synchronized(iconCache) {
                    labelCache[pkg] = label
                    iconCache[pkg] = bmp
                }
                controller.setInstalledMetadata(
                    candidates = controller.uiState.value.installedCandidates,
                    labels = mapOf(pkg to label),
                    icons = mapOf(pkg to bmp)
                )
            } catch (_: Exception) {
                // Package not installed or icon unavailable; UI falls back to monogram.
            }
        }
    }

    private fun loadInstalledAppsOnce() {
        if (metadataLoaded) return
        metadataLoaded = true
        viewModelScope.launch(Dispatchers.IO) {
            val pm = getApplication<Application>().packageManager
            val apps = pm.getInstalledApplications(PackageManager.GET_META_DATA)
            val labels = mutableMapOf<String, String>()
            val icons = mutableMapOf<String, ImageBitmap>()
            val candidates = apps
                .filter { (it.flags and ApplicationInfo.FLAG_SYSTEM) == 0 }
                .filter {
                    val cat = it.category
                    cat == ApplicationInfo.CATEGORY_GAME ||
                        it.packageName == "com.mobile.legends" ||
                        it.packageName.contains("game", ignoreCase = true)
                }
                .map { appInfo ->
                    val label = pm.getApplicationLabel(appInfo).toString()
                    labels[appInfo.packageName] = label
                    try {
                        icons[appInfo.packageName] = drawableToImageBitmap(pm.getApplicationIcon(appInfo), 96)
                    } catch (_: Exception) {
                        // Skip icon if unavailable
                    }
                    InstalledGameCandidate(packageName = appInfo.packageName, label = label)
                }
                .sortedBy { it.label.lowercase() }
            synchronized(iconCache) {
                labelCache.putAll(labels)
                iconCache.putAll(icons)
            }
            controller.setInstalledMetadata(candidates, labels, icons)
        }
    }

    override fun onCleared() {
        pollingJob?.cancel()
        ipc.close()
        super.onCleared()
    }

    private fun drawableToImageBitmap(drawable: Drawable, sizePx: Int): ImageBitmap {
        if (drawable is BitmapDrawable && drawable.bitmap != null) {
            return Bitmap.createScaledBitmap(drawable.bitmap, sizePx, sizePx, true).asImageBitmap()
        }
        val bitmap = Bitmap.createBitmap(sizePx, sizePx, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        drawable.setBounds(0, 0, canvas.width, canvas.height)
        drawable.draw(canvas)
        return bitmap.asImageBitmap()
    }
}
