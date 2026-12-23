package com.garnet.fas.manager.data

import com.garnet.fas.manager.viewmodel.FasRepository

class IpcFasRepository(private val client: IpcClient) : FasRepository {
    override suspend fun getSnapshot(): Result<DaemonSnapshot> = client.getSnapshot()
    override suspend fun getConfig(): Result<FasConfig> = client.getConfig()
    override suspend fun getGames(): Result<List<GameProfileEntry>> = client.getGames()
    override suspend fun getLogs(limit: Int): Result<List<String>> = client.getLogs(limit)
    override suspend fun getSessions(limit: Int): Result<List<SessionSummary>> = client.getSessions(limit)
    override suspend fun getSessionScorecards(): Result<List<SessionScorecard>> = client.getSessionScorecards()
    override suspend fun getHardwareReport(): Result<HardwareCapabilitiesReport> = client.getHardwareReport()
    override suspend fun setOperatingMode(mode: OperatingMode): Result<String> = client.setOperatingMode(mode)
    override suspend fun setProfile(profile: FasProfile): Result<String> = client.setProfile(profile)
    override suspend fun updateProfileTuning(profile: FasProfile, tuning: ProfileTuning): Result<String> =
        client.updateProfileTuning(profile, tuning)
    override suspend fun setControlMode(mode: ControlLawMode): Result<String> = client.setControlMode(mode)
    override suspend fun setEbpfEnabled(enabled: Boolean): Result<String> = client.setEbpfEnabled(enabled)
    override suspend fun setActivationTier(tier: ActivationTier): Result<String> = client.setActivationTier(tier)
    override suspend fun setSystemProfileMode(mode: SystemProfileMode): Result<String> =
        client.setSystemProfileMode(mode)
    override suspend fun setDisableAllTweaks(disabled: Boolean): Result<String> =
        client.setDisableAllTweaks(disabled)
    override suspend fun setMacroConfig(macroOrch: MacroConfig): Result<String> = client.setMacroConfig(macroOrch)
    override suspend fun upsertGame(game: GameProfileEntry): Result<String> = client.upsertGame(game)
    override suspend fun exportDiagnosticReport(): Result<Pair<String, String>> = client.exportDiagnosticReport()
    override suspend fun safeDisable(): Result<String> = client.safeDisable()
    override suspend fun listSessionsPaged(
        offset: Int,
        limit: Int,
        beforeStartedMs: Long?,
        beforeSessionId: String?,
        snapshotMaxStartedMs: Long?,
        snapshotMaxSessionId: String?
    ): Result<SessionPageResult> = client.listSessionsPaged(
        offset = offset,
        limit = limit,
        beforeStartedMs = beforeStartedMs,
        beforeSessionId = beforeSessionId,
        snapshotMaxStartedMs = snapshotMaxStartedMs,
        snapshotMaxSessionId = snapshotMaxSessionId
    )
    override suspend fun getActiveSession(): Result<ActiveSessionStatus> = client.getActiveSession()
    override suspend fun startManualSession(pkg: String): Result<String> = client.startManualSession(pkg)
    override suspend fun stopManualSession(sessionId: String?): Result<String> = client.stopManualSession(sessionId)
    override suspend fun setSessionRecordingMode(
        recordSessions: Boolean,
        mode: SessionRecordingMode
    ): Result<String> = client.setSessionRecordingMode(recordSessions, mode)
    override suspend fun getSessionDetail(sessionId: String): Result<SessionSummary> =
        client.getSessionDetail(sessionId)
    override suspend fun readSessionChunk(
        sessionId: String,
        fileKind: String,
        offset: Long,
        maxBytes: Int
    ): Result<SessionChunkPayload> = client.readSessionChunk(sessionId, fileKind, offset, maxBytes)
    override suspend fun readLogChunk(offset: Long, maxBytes: Int): Result<SessionChunkPayload> =
        client.readLogChunk(offset, maxBytes)
    override suspend fun getRecordingStorageStatus(): Result<RecordingStorageStatus> =
        client.getRecordingStorageStatus()
}
