use crate::config::{FasConfig, GameProfileEntry, MacroConfig, ProfileTuning};
use crate::diagnostics::hardware_audit::HardwareCapabilitiesReport;
use crate::diagnostics::recorder::{RecordingStorageStatus, SessionScorecard, SessionSummary};
use crate::types::{
    ActivationTier, ControlLawMode, DaemonSnapshot, FasProfile, JournalSummary, MacroCapabilities,
    OperatingMode, SessionRecordingMode, SystemProfileMode,
};
use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcRequest {
    Auth {
        token: String,
    },
    Ping {
        client_protocol: u32,
    },
    GetSnapshot,
    GetConfig,
    SetOperatingMode {
        mode: OperatingMode,
    },
    SetProfile {
        profile: FasProfile,
    },
    UpdateProfileTuning {
        profile: FasProfile,
        tuning: ProfileTuning,
    },
    GetGames,
    UpsertGame {
        game: GameProfileEntry,
    },
    GetLogs {
        limit: usize,
    },
    GetSessions {
        limit: usize,
    },
    GetSessionScorecards,
    SetControlMode {
        mode: ControlLawMode,
    },
    SetEbpfEnabled {
        enabled: bool,
    },
    SetActivationTier {
        tier: ActivationTier,
    },
    SetSystemProfileMode {
        mode: SystemProfileMode,
    },
    SetDisableAllTweaks {
        disabled: bool,
    },
    SetMacroConfig {
        macro_orch: MacroConfig,
    },
    GetJournalStatus,
    GetMacroCapabilities,
    GetHardwareReport,
    ExportDiagnosticReport,
    SafeDisable,
    // Additive v4.1.0 authenticated session history, recording control & bounded export APIs.
    ListSessionsPaged {
        #[serde(default)]
        offset: usize,
        limit: usize,
        #[serde(default)]
        before_started_ms: Option<u64>,
        #[serde(default)]
        before_session_id: Option<String>,
        #[serde(default)]
        snapshot_max_started_ms: Option<u64>,
        #[serde(default)]
        snapshot_max_session_id: Option<String>,
    },
    GetActiveSession,
    StartManualSession {
        package: String,
    },
    StopManualSession {
        #[serde(default)]
        session_id: Option<String>,
    },
    SetSessionRecordingMode {
        record_sessions: bool,
        mode: SessionRecordingMode,
    },
    GetSessionDetail {
        session_id: String,
    },
    ReadSessionChunk {
        session_id: String,
        file_kind: String,
        offset: u64,
        max_bytes: usize,
    },
    ReadLogChunk {
        offset: u64,
        max_bytes: usize,
    },
    GetRecordingStorageStatus,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ActiveSessionStatus {
    pub state: String,
    pub recording_mode: SessionRecordingMode,
    pub record_sessions: bool,
    pub qualification_source: Option<String>,
    pub session_id: Option<String>,
    pub package: Option<String>,
    pub display_name: Option<String>,
    pub started_ms: u64,
    pub active_duration_s: f64,
    pub inactive_duration_s: f64,
    pub samples: usize,
    pub dropped_rows: u64,
    pub paused: bool,
    pub last_discard_reason: Option<String>,
    pub last_recording_error: Option<String>,
    pub focused_pkg: Option<String>,
    pub wakefulness_awake: Option<bool>,
    pub keyguard_showing: Option<bool>,
    pub ua_advance_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionChunkPayload {
    pub session_id: String,
    pub file_kind: String,
    pub offset: u64,
    pub total_bytes: u64,
    pub eof: bool,
    pub data_base64: String,
    #[serde(default)]
    pub csv_schema: Option<String>,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IpcResponse {
    Ok {
        protocol_version: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        snapshot: Option<DaemonSnapshot>,
        #[serde(skip_serializing_if = "Option::is_none")]
        config: Option<FasConfig>,
        #[serde(skip_serializing_if = "Option::is_none")]
        games: Option<Vec<GameProfileEntry>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        logs: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        sessions: Option<Vec<SessionSummary>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        scorecards: Option<Vec<SessionScorecard>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        hardware: Option<HardwareCapabilitiesReport>,
        #[serde(skip_serializing_if = "Option::is_none")]
        journal_summary: Option<JournalSummary>,
        #[serde(skip_serializing_if = "Option::is_none")]
        macro_caps: Option<MacroCapabilities>,
        #[serde(skip_serializing_if = "Option::is_none")]
        exported_path: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        exported_json: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        total_sessions: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        session_detail: Option<SessionSummary>,
        #[serde(skip_serializing_if = "Option::is_none")]
        active_session: Option<ActiveSessionStatus>,
        #[serde(skip_serializing_if = "Option::is_none")]
        chunk: Option<SessionChunkPayload>,
        #[serde(skip_serializing_if = "Option::is_none")]
        storage_status: Option<RecordingStorageStatus>,
        #[serde(skip_serializing_if = "Option::is_none")]
        has_more: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        snapshot_max_started_ms: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        snapshot_max_session_id: Option<String>,
    },
    Err {
        code: String,
        message: String,
    },
}

impl IpcResponse {
    pub fn empty_ok(msg: &str) -> Self {
        Self::Ok {
            protocol_version: PROTOCOL_VERSION,
            message: Some(msg.to_string()),
            snapshot: None,
            config: None,
            games: None,
            logs: None,
            sessions: None,
            scorecards: None,
            hardware: None,
            journal_summary: None,
            macro_caps: None,
            exported_path: None,
            exported_json: None,
            total_sessions: None,
            session_detail: None,
            active_session: None,
            chunk: None,
            storage_status: None,
            has_more: None,
            snapshot_max_started_ms: None,
            snapshot_max_session_id: None,
        }
    }

    pub fn err(code: &str, msg: &str) -> Self {
        Self::Err {
            code: code.to_string(),
            message: msg.to_string(),
        }
    }
}
