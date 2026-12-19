use crate::config::{FasConfig, GameProfileEntry, MacroConfig, ProfileTuning};
use crate::diagnostics::hardware_audit::HardwareCapabilitiesReport;
use crate::diagnostics::recorder::{SessionScorecard, SessionSummary};
use crate::types::{
    ActivationTier, ControlLawMode, DaemonSnapshot, FasProfile, JournalSummary, MacroCapabilities,
    OperatingMode, SystemProfileMode,
};
use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;

fn default_true() -> bool {
    true
}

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
    SetAzenithRespect {
        respect_profile: bool,
        #[serde(default = "default_true")]
        respect_thermalcore: bool,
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
        }
    }

    pub fn err(code: &str, msg: &str) -> Self {
        Self::Err {
            code: code.to_string(),
            message: msg.to_string(),
        }
    }
}
