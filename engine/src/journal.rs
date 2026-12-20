use crate::config::write_atomic;
use crate::types::JournalSummary;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

pub const DEFAULT_JOURNAL_PATH: &str = "/data/adb/garnet-fas/run/recovery_journal.json";
pub const LEGACY_BACKUP_PATH: &str = "/data/adb/garnet-fas/run/overrides_backup.json";
pub const JOURNAL_SCHEMA_VERSION: u32 = 4;
pub const JOURNAL_V3_BACKUP_FILENAME: &str = "recovery_journal.v3.bak";

/// Typed semantic state for `gamemanager:<pkg>` journal entries (`schema_version = 4`).
/// Replaces fragile JSON-vs-`"downscale:<ratio>"` string comparisons.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameManagerJournalState {
    pub original: crate::macro_orch::per_app::GameModeConfigSnapshot,
    pub applied: crate::macro_orch::per_app::GameModeConfigSnapshot,
    /// Exact integer ratio in hundredths (e.g., `90` for `0.90`) so `Eq`/`PartialEq` stay exact.
    pub requested_ratio_hundredths: u32,
}

// ============================================================================
// MANDATORY v3.2.2 -> v3.3.0 REBASE INVARIANTS (DO NOT REGRESS)
// 1. Keep `schema_version = 4` typed GameManager semantic snapshot comparison
//    (atomic `v3` migration with preserved `recovery_journal.v3.bak`, fail-closed
//    on unknown future versions `> 4`, no JSON-vs-`"downscale:<ratio>"` compare).
//    Older binaries (`<= v3.2.1`) do not understand `schema_version = 4` and must
//    not rewrite it; downgrade requires restoring owned settings under `v3.2.2`
//    (or `--restore-backup`) first.
// 2. Never re-introduce `"__GAMEMANAGER_SNAP__"` or faked `confirmed_value`
//    read-back sentinels in `read_real_target()` or `recover_all_real()`.
// 3. Preserve the single-daemon-lifetime `EphemeralThread` contract using
//    `boot_id` + `daemon_instance_id`; restrict startup pruning strictly to
//    `EphemeralThread` with explicit retired-entry diagnostics.
// 4. Maintain separate Apply vs. Restore transactional read-back classification
//    (preserve recorded intermediate transaction-progress states as `RestorePending`,
//    never clear `pending_write` while leaving a stale `Owned` marker, and never
//    misclassify a failed restore as `ExternalOverride`).
// 5. Partial-restore failures must retain in-memory snapshots and transition to
//    `RestorePending` rather than leaving stale `Owned` boost markers that trigger
//    self-inflicted `ExternalOverride`.
// ============================================================================

/// Exact value representation distinguishing absent keys from present empty strings
/// and present non-empty strings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "value", rename_all = "snake_case")]
pub enum JournalValue {
    Absent,
    Present(String),
}

impl JournalValue {
    pub fn from_option(opt: Option<String>) -> Self {
        match opt {
            None => JournalValue::Absent,
            Some(s) => JournalValue::Present(s),
        }
    }

    pub fn is_absent(&self) -> bool {
        matches!(self, JournalValue::Absent)
    }

    pub fn is_present_empty(&self) -> bool {
        matches!(self, JournalValue::Present(s) if s.is_empty())
    }

    /// Encodes `JournalValue` losslessly into an internal sentinel-free form only for
    /// interfaces that support exact absence (`settings delete` / `"null"` output).
    pub fn parse_android_setting_output(raw: &str) -> Self {
        let trimmed = raw.trim_end_matches(&['\r', '\n'][..]);
        if trimmed == "null" {
            JournalValue::Absent
        } else {
            JournalValue::Present(trimmed.to_string())
        }
    }

    /// Standard Android `setprop` cannot delete a property once set; `getprop` also collapses
    /// absent and empty-string properties into `""`.
    pub const fn android_prop_supports_exact_absence() -> bool {
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalKind {
    EphemeralSysfs,
    /// Single-daemon-lifetime thread scheduling priority entry (`nice` / `ioprio`).
    /// Cross-restart restoration is neither attempted nor claimed: on startup or recovery,
    /// entries from a prior `boot_id` or prior `daemon_instance_id` are retired without writes.
    /// If `garnet-fasd` crashes mid-session, scheduling modifications on surviving game threads
    /// may persist until those threads exit.
    EphemeralThread,
    EphemeralProp,
    PersistentProp,
    PersistentAndroidSetting,
    PairedAndroidSetting,
}

impl JournalKind {
    pub fn is_persistent(self) -> bool {
        matches!(
            self,
            JournalKind::PersistentProp
                | JournalKind::PersistentAndroidSetting
                | JournalKind::PairedAndroidSetting
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnershipState {
    Owned,
    ExternalOverride,
    Restored,
    Recovering,
    /// Partial or failed restore retained for safe retry without leaving a stale `Owned` boost
    /// marker or misclassifying FAS's own partial restore as `ExternalOverride`.
    RestorePending,
    /// Live state could not be read or parsed reliably; kept distinct from `ExternalOverride`
    /// so unreadable ROM output is never treated as user modification or silent success.
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadIdentity {
    pub pid: u32,
    pub tid: i32,
    pub proc_start_ticks: u64,
    pub tid_start_ticks: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingWrite {
    pub previous_value: String,
    pub intended_value: String,
    pub generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedTransaction {
    pub target_a: String,
    pub target_b: String,
    pub orig_a: String,
    pub orig_b: String,
    #[serde(default)]
    pub confirmed_a: Option<String>,
    #[serde(default)]
    pub confirmed_b: Option<String>,
    #[serde(default)]
    pub intended_a: Option<String>,
    #[serde(default)]
    pub intended_b: Option<String>,
    #[serde(default)]
    pub valid_intermediates: Vec<(String, String)>,
    #[serde(default)]
    pub pending_gen: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEntry {
    pub target: String,
    pub kind: JournalKind,
    pub boot_id: String,
    #[serde(default)]
    pub daemon_instance_id: Option<String>,
    pub original_value: String,
    #[serde(default)]
    pub confirmed_value: Option<String>,
    #[serde(default)]
    pub last_live_value: Option<String>,
    #[serde(default)]
    pub pending_write: Option<PendingWrite>,
    pub ownership_state: OwnershipState,
    #[serde(default)]
    pub thread_identity: Option<ThreadIdentity>,
    #[serde(default)]
    pub paired: Option<PairedTransaction>,
    #[serde(default)]
    pub gamemanager: Option<GameManagerJournalState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryJournal {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub boot_id: String,
    #[serde(default)]
    pub next_generation: u64,
    #[serde(default)]
    pub error_safe_mode: bool,
    #[serde(default)]
    pub error_safe_reason: Option<String>,
    #[serde(default)]
    pub entries: BTreeMap<String, JournalEntry>,
}

fn default_schema_version() -> u32 {
    3
}

impl Default for RecoveryJournal {
    fn default() -> Self {
        Self {
            schema_version: JOURNAL_SCHEMA_VERSION,
            boot_id: read_current_boot_id(),
            next_generation: 1,
            error_safe_mode: false,
            error_safe_reason: None,
            entries: BTreeMap::new(),
        }
    }
}

pub fn read_current_boot_id() -> String {
    fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "host-nonlinux-boot".to_string())
}

pub fn generate_daemon_instance_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("pid{}-{}-{}", std::process::id(), ns, seq)
}

#[derive(Debug, Clone, Default)]
pub struct RecoveryReport {
    pub restored: usize,
    pub discarded_ephemeral: usize,
    pub external_overrides: usize,
    pub errors: Vec<String>,
}

impl RecoveryReport {
    pub fn is_ok(&self) -> bool {
        self.errors.is_empty()
    }
}

/// Apply-operation read-back classification (strictly distinct from Restore).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyReadbackOutcome {
    RevertedToOriginal,
    ConfirmedApplied,
    ExternalOverride,
    Unresolved,
}

/// Restore-operation read-back classification (strictly distinct from Apply).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreReadbackOutcome {
    RestoredToOriginal,
    RestorePending,
    ExternalOverride,
    Unresolved,
}

pub fn classify_apply_readback(
    readback: Result<&str, &str>,
    original_value: &str,
    intended_value: &str,
    apply_intermediates: &[&str],
) -> ApplyReadbackOutcome {
    let Ok(live) = readback else {
        return ApplyReadbackOutcome::Unresolved;
    };
    if live == intended_value {
        ApplyReadbackOutcome::ConfirmedApplied
    } else if live == original_value {
        ApplyReadbackOutcome::RevertedToOriginal
    } else if apply_intermediates.contains(&live) {
        ApplyReadbackOutcome::Unresolved
    } else {
        ApplyReadbackOutcome::ExternalOverride
    }
}

pub fn classify_restore_readback(
    readback: Result<&str, &str>,
    original_value: &str,
    confirmed_value: Option<&str>,
    recorded_intermediates: &[&str],
) -> RestoreReadbackOutcome {
    let Ok(live) = readback else {
        return RestoreReadbackOutcome::Unresolved;
    };
    if live == original_value {
        RestoreReadbackOutcome::RestoredToOriginal
    } else if confirmed_value == Some(live) || recorded_intermediates.contains(&live) {
        RestoreReadbackOutcome::RestorePending
    } else {
        RestoreReadbackOutcome::ExternalOverride
    }
}

fn validate_live_value_for_target(target: &str, raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if target == "global:zen_mode" && !crate::macro_orch::per_app::is_valid_zen_mode(trimmed) {
        return Err(format!("invalid global:zen_mode value '{}'", raw));
    }
    Ok(trimmed.to_string())
}

fn collect_restore_intermediates(entry: &JournalEntry) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(ref live) = entry.last_live_value {
        if !out.contains(live) {
            out.push(live.clone());
        }
    }
    if let Some(ref pw) = entry.pending_write {
        if !out.contains(&pw.previous_value) {
            out.push(pw.previous_value.clone());
        }
        if !out.contains(&pw.intended_value) {
            out.push(pw.intended_value.clone());
        }
    }
    out
}

/// Persists journal atomically (`*.tmp` -> `sync_all` -> `rename`) and fsyncs parent directory.
pub fn persist_journal_atomic(path: &Path, journal: &RecoveryJournal) -> Result<(), String> {
    let serialized = serde_json::to_vec_pretty(journal)
        .map_err(|e| format!("Failed serializing recovery journal: {}", e))?;
    write_atomic(path, &serialized)?;
    fsync_parent_dir(path)?;
    Ok(())
}

/// Explicitly fsyncs the parent directory of `path` (Step 4 of the 7-step WAL protocol).
pub fn fsync_parent_dir(path: &Path) -> Result<(), String> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    if !parent.exists() {
        return Ok(());
    }
    #[cfg(unix)]
    {
        let dir = File::open(parent)
            .map_err(|e| format!("Failed opening journal dir {}: {}", parent.display(), e))?;
        dir.sync_all()
            .map_err(|e| format!("Failed fsyncing journal dir {}: {}", parent.display(), e))?;
    }
    #[cfg(not(unix))]
    {
        // Best-effort validation that parent exists on non-Unix dev host
        let _ = File::open(parent);
    }
    Ok(())
}

fn migrate_legacy_gamemanager_entry(entry: &mut JournalEntry) {
    if !entry.target.starts_with("gamemanager:") || entry.gamemanager.is_some() {
        return;
    }
    let Ok(original) = serde_json::from_str::<crate::macro_orch::per_app::GameModeConfigSnapshot>(
        &entry.original_value,
    ) else {
        return;
    };
    let ratio = entry
        .confirmed_value
        .as_deref()
        .and_then(crate::macro_orch::per_app::parse_legacy_downscale_marker)
        .or_else(|| {
            entry.pending_write.as_ref().and_then(|pw| {
                crate::macro_orch::per_app::parse_legacy_downscale_marker(&pw.intended_value)
            })
        });
    if let Some(r) = ratio {
        let applied = original.with_downscale_applied(r);
        entry.gamemanager = Some(GameManagerJournalState {
            original,
            applied,
            requested_ratio_hundredths: (r * 100.0).round() as u32,
        });
    }
}

pub fn load_journal(path: &Path) -> Result<RecoveryJournal, String> {
    if !path.exists() {
        return Ok(RecoveryJournal::default());
    }
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed reading journal {}: {}", path.display(), e))?;
    let val: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| format!("Malformed recovery journal {}: {}", path.display(), e))?;
    let disk_version = val
        .get("schema_version")
        .and_then(|v| v.as_u64())
        .unwrap_or(3) as u32;
    if disk_version > JOURNAL_SCHEMA_VERSION {
        return Err(format!(
            "Unsupported future recovery journal schema_version {} (max supported: {}) in {}",
            disk_version,
            JOURNAL_SCHEMA_VERSION,
            path.display()
        ));
    }
    let mut journal: RecoveryJournal = serde_json::from_value(val)
        .map_err(|e| format!("Malformed recovery journal {}: {}", path.display(), e))?;

    if disk_version < JOURNAL_SCHEMA_VERSION {
        // Preserve a validated backup of the original v3 file BEFORE atomic migration.
        let bak_path = path.with_file_name(JOURNAL_V3_BACKUP_FILENAME);
        let bak_valid = bak_path.exists()
            && fs::read_to_string(&bak_path)
                .ok()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .is_some();
        if !bak_valid {
            write_atomic(&bak_path, raw.as_bytes()).map_err(|e| {
                format!(
                    "Failed writing journal v{} backup {}: {}",
                    disk_version,
                    bak_path.display(),
                    e
                )
            })?;
            fsync_parent_dir(&bak_path)?;
        }
        for entry in journal.entries.values_mut() {
            migrate_legacy_gamemanager_entry(entry);
        }
        journal.schema_version = JOURNAL_SCHEMA_VERSION;
        persist_journal_atomic(path, &journal)?;
    } else {
        // Ensure any v4 gamemanager entry missing typed state migrates safely in-memory.
        for entry in journal.entries.values_mut() {
            migrate_legacy_gamemanager_entry(entry);
        }
    }
    Ok(journal)
}

pub fn summarize_journal(journal: &RecoveryJournal) -> JournalSummary {
    let mut owned_count = 0;
    let mut recovering_count = 0;
    let mut external_override_count = 0;
    let mut restored_count = 0;
    for entry in journal.entries.values() {
        match entry.ownership_state {
            OwnershipState::Owned => owned_count += 1,
            OwnershipState::Recovering
            | OwnershipState::RestorePending
            | OwnershipState::Unresolved => recovering_count += 1,
            OwnershipState::ExternalOverride => external_override_count += 1,
            OwnershipState::Restored => restored_count += 1,
        }
    }
    JournalSummary {
        total_entries: journal.entries.len(),
        owned_count,
        recovering_count,
        external_override_count,
        restored_count,
        error_safe_mode: journal.error_safe_mode,
        error_safe_reason: journal.error_safe_reason.clone(),
        boot_id: journal.boot_id.clone(),
    }
}

/// Manages two-phase write-ahead journaling for controlled targets.
/// Note: `EphemeralThread` guarantees are strictly scoped to a single daemon lifetime
/// (`boot_id` + `daemon_instance_id`). Cross-restart thread restoration is not attempted.
pub struct JournalManager {
    path: PathBuf,
    pub journal: RecoveryJournal,
    daemon_instance_id: String,
    pub retired_ephemeral_threads: usize,
}

impl JournalManager {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, String> {
        let path = path.into();
        let journal = load_journal(&path)?;
        Ok(Self {
            path,
            journal,
            daemon_instance_id: generate_daemon_instance_id(),
            retired_ephemeral_threads: 0,
        })
    }

    pub fn open_with_instance_id(
        path: impl Into<PathBuf>,
        current_boot_id: &str,
        daemon_instance_id: impl Into<String>,
    ) -> Result<Self, String> {
        let path = path.into();
        let journal = load_journal(&path)?;
        let mut mgr = Self {
            path,
            journal,
            daemon_instance_id: daemon_instance_id.into(),
            retired_ephemeral_threads: 0,
        };
        mgr.retire_stale_ephemeral_threads(current_boot_id);
        Ok(mgr)
    }

    pub fn open_or_safe_mode(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let daemon_instance_id = generate_daemon_instance_id();
        match load_journal(&path) {
            Ok(journal) => {
                let mut mgr = Self {
                    path,
                    journal,
                    daemon_instance_id,
                    retired_ephemeral_threads: 0,
                };
                let boot_id = read_current_boot_id();
                mgr.retire_stale_ephemeral_threads(&boot_id);
                mgr
            }
            Err(reason) => Self {
                path,
                journal: RecoveryJournal {
                    error_safe_mode: true,
                    error_safe_reason: Some(reason),
                    ..Default::default()
                },
                daemon_instance_id,
                retired_ephemeral_threads: 0,
            },
        }
    }

    pub fn daemon_instance_id(&self) -> &str {
        &self.daemon_instance_id
    }

    /// Retires **only** `JournalKind::EphemeralThread` entries from a prior `boot_id` or a prior
    /// `daemon_instance_id` (including legacy `v3` entries without `daemon_instance_id`) without
    /// issuing any `setpriority()` or `ioprio_set()` calls. Persistent and `gamemanager:*`
    /// entries are never pruned here.
    pub fn retire_stale_ephemeral_threads(&mut self, current_boot_id: &str) -> usize {
        let inst = self.daemon_instance_id.clone();
        let stale_keys: Vec<String> = self
            .journal
            .entries
            .iter()
            .filter(|(_, e)| {
                e.kind == JournalKind::EphemeralThread
                    && (e.boot_id != current_boot_id
                        || e.daemon_instance_id.as_deref() != Some(inst.as_str()))
            })
            .map(|(k, _)| k.clone())
            .collect();
        let count = stale_keys.len();
        if count > 0 {
            for k in stale_keys {
                self.journal.entries.remove(&k);
            }
            let _ = self.save();
        }
        self.retired_ephemeral_threads = self.retired_ephemeral_threads.saturating_add(count);
        count
    }

    /// Retires a single `EphemeralThread` entry (e.g. dead or reused TID verified via start ticks)
    /// without writing to the thread or falsely marking `ExternalOverride`.
    pub fn retire_ephemeral_entry(&mut self, target: &str) -> bool {
        let is_eph = self
            .journal
            .entries
            .get(target)
            .is_some_and(|e| e.kind == JournalKind::EphemeralThread);
        if is_eph {
            self.journal.entries.remove(target);
            let _ = self.save();
            self.retired_ephemeral_threads = self.retired_ephemeral_threads.saturating_add(1);
            true
        } else {
            false
        }
    }

    /// Records a partial or failed restore explicitly as `RestorePending` with the observed live
    /// value, clearing `pending_write` and removing stale `Owned` state so subsequent ticks retry
    /// restore instead of mislabeling FAS's own partial restore as `ExternalOverride`.
    pub fn record_partial_restore(&mut self, target: &str, live_value: Option<&str>) {
        if let Some(entry) = self.journal.entries.get_mut(target) {
            if matches!(
                entry.ownership_state,
                OwnershipState::Owned | OwnershipState::Recovering | OwnershipState::RestorePending
            ) {
                entry.ownership_state = OwnershipState::RestorePending;
                entry.pending_write = None;
                if let Some(live) = live_value {
                    entry.last_live_value = Some(live.to_string());
                }
                let _ = self.save();
            }
        }
    }

    /// Marks an `EphemeralThread` entry `Restored` after live read-back verification succeeds.
    pub fn mark_entry_restored(&mut self, target: &str) {
        if let Some(entry) = self.journal.entries.get_mut(target) {
            entry.ownership_state = OwnershipState::Restored;
            entry.pending_write = None;
            entry.last_live_value = None;
            let _ = self.save();
        }
    }

    pub fn entry_ownership_state(&self, target: &str) -> Option<OwnershipState> {
        self.journal.entries.get(target).map(|e| e.ownership_state)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn summary(&self) -> JournalSummary {
        summarize_journal(&self.journal)
    }

    pub fn save(&self) -> Result<(), String> {
        persist_journal_atomic(&self.path, &self.journal)
    }

    pub fn set_error_safe_mode(&mut self, active: bool, reason: Option<String>) {
        self.journal.error_safe_mode = active;
        self.journal.error_safe_reason = reason;
        let _ = self.save();
    }

    /// Marks an owned entry as `ExternalOverride` (e.g., when a `walt/*` node vanishes with
    /// `ENOENT` after an external governor change) without triggering `ErrorSafeMode`.
    pub fn mark_external_override(&mut self, target: &str) {
        if let Some(entry) = self.journal.entries.get_mut(target) {
            if entry.ownership_state == OwnershipState::Owned {
                entry.ownership_state = OwnershipState::ExternalOverride;
                entry.pending_write = None;
                let _ = self.save();
            }
        }
    }

    /// Restores a single journaled entry (or paired group) via compare-and-restore using the
    /// dedicated Restore read-back decision table.
    /// - Matches `original_value` -> `Restored` (no write)
    /// - Matches `confirmed_value` or recorded transaction intermediate -> execute restore, verify
    ///   read-back; on failure/partial state transition to `RestorePending` (never `ExternalOverride`)
    /// - Unexplained third value -> `ExternalOverride` (fail-closed, no write)
    /// - Unreadable/invalid -> `Unresolved` (retains recoverable state)
    pub fn restore_entry_with_ops<FRead, FWrite>(
        &mut self,
        key: &str,
        mut read_fn: FRead,
        mut write_fn: FWrite,
    ) -> Result<bool, String>
    where
        FRead: FnMut(&JournalEntry, &str) -> Result<String, String>,
        FWrite: FnMut(&JournalEntry, &str, &str) -> Result<(), String>,
    {
        let Some(entry_clone) = self.journal.entries.get(key).cloned() else {
            return Ok(false);
        };
        if entry_clone.ownership_state == OwnershipState::Restored
            || entry_clone.ownership_state == OwnershipState::ExternalOverride
        {
            return Ok(false);
        }
        let mut report = RecoveryReport::default();
        if entry_clone.kind == JournalKind::PairedAndroidSetting {
            self.recover_paired_entry(key, &entry_clone, &mut read_fn, &mut write_fn, &mut report);
            if !report.errors.is_empty() {
                return Err(report.errors.join("; "));
            }
            return Ok(report.restored > 0);
        }
        let intermediates = collect_restore_intermediates(&entry_clone);
        let inter_refs: Vec<&str> = intermediates.iter().map(String::as_str).collect();
        let raw_read = read_fn(&entry_clone, &entry_clone.target)
            .and_then(|v| validate_live_value_for_target(&entry_clone.target, &v));
        let cur_val = match raw_read {
            Ok(v) => v,
            Err(e) => {
                if entry_clone.kind == JournalKind::EphemeralSysfs
                    && (e.contains("No such file") || e.contains("ENOENT"))
                {
                    self.mark_external_override(key);
                    return Ok(false);
                }
                if let Some(ent) = self.journal.entries.get_mut(key) {
                    ent.ownership_state = OwnershipState::Unresolved;
                    ent.pending_write = None;
                }
                let _ = self.save();
                return Err(format!("restore read {}: {}", entry_clone.target, e));
            }
        };

        match classify_restore_readback(
            Ok(&cur_val),
            &entry_clone.original_value,
            entry_clone.confirmed_value.as_deref(),
            &inter_refs,
        ) {
            RestoreReadbackOutcome::RestoredToOriginal => {
                if let Some(e) = self.journal.entries.get_mut(key) {
                    e.ownership_state = OwnershipState::Restored;
                    e.pending_write = None;
                    e.last_live_value = None;
                }
                let _ = self.save();
                return Ok(true);
            }
            RestoreReadbackOutcome::ExternalOverride => {
                if let Some(e) = self.journal.entries.get_mut(key) {
                    e.ownership_state = OwnershipState::ExternalOverride;
                    e.last_live_value = Some(cur_val);
                    e.pending_write = None;
                }
                let _ = self.save();
                return Ok(false);
            }
            RestoreReadbackOutcome::Unresolved => {
                if let Some(e) = self.journal.entries.get_mut(key) {
                    e.ownership_state = OwnershipState::Unresolved;
                    e.pending_write = None;
                }
                let _ = self.save();
                return Err(format!("restore unresolved on {}", entry_clone.target));
            }
            RestoreReadbackOutcome::RestorePending => {}
        }

        let gen = self.journal.next_generation;
        self.journal.next_generation = gen.saturating_add(1);
        if let Some(e) = self.journal.entries.get_mut(key) {
            e.ownership_state = OwnershipState::Recovering;
            e.pending_write = Some(PendingWrite {
                previous_value: cur_val.clone(),
                intended_value: entry_clone.original_value.clone(),
                generation: gen,
            });
        }
        self.save()?;

        let write_res = write_fn(
            &entry_clone,
            &entry_clone.target,
            &entry_clone.original_value,
        );
        let post_read = read_fn(&entry_clone, &entry_clone.target)
            .and_then(|v| validate_live_value_for_target(&entry_clone.target, &v));
        let post_outcome = classify_restore_readback(
            post_read.as_deref().map_err(String::as_str),
            &entry_clone.original_value,
            entry_clone.confirmed_value.as_deref(),
            &inter_refs,
        );

        match (write_res, post_outcome) {
            (Ok(()), RestoreReadbackOutcome::RestoredToOriginal)
            | (Err(_), RestoreReadbackOutcome::RestoredToOriginal) => {
                if let Some(e) = self.journal.entries.get_mut(key) {
                    e.ownership_state = OwnershipState::Restored;
                    e.pending_write = None;
                    e.last_live_value = None;
                }
                let _ = self.save();
                Ok(true)
            }
            (write_res, RestoreReadbackOutcome::RestorePending) => {
                let live = post_read.ok();
                self.record_partial_restore(key, live.as_deref());
                match write_res {
                    Err(e) => Err(format!("restore write {}: {}", entry_clone.target, e)),
                    Ok(()) => Err(format!(
                        "restore read-back mismatch on {} (expected '{}', actual '{}')",
                        entry_clone.target,
                        entry_clone.original_value,
                        live.unwrap_or_default()
                    )),
                }
            }
            (write_res, RestoreReadbackOutcome::ExternalOverride) => {
                let live = post_read.ok();
                if let Some(e) = self.journal.entries.get_mut(key) {
                    e.ownership_state = OwnershipState::ExternalOverride;
                    e.pending_write = None;
                    e.last_live_value = live;
                }
                let _ = self.save();
                match write_res {
                    Err(e) => Err(format!(
                        "restore write {} failed and live state diverged: {}",
                        entry_clone.target, e
                    )),
                    Ok(()) => Ok(false),
                }
            }
            (write_res, RestoreReadbackOutcome::Unresolved) => {
                if let Some(e) = self.journal.entries.get_mut(key) {
                    e.ownership_state = OwnershipState::Unresolved;
                    e.pending_write = None;
                }
                let _ = self.save();
                match write_res {
                    Err(e) => Err(format!("restore write {}: {}", entry_clone.target, e)),
                    Ok(()) => Err(format!(
                        "restore post-write read-back unresolved on {}",
                        entry_clone.target
                    )),
                }
            }
        }
    }

    /// Returns the typed `GameManagerJournalState` for a `gamemanager:<pkg>` entry if present
    /// (or derivable from legacy `v3` `original_value` JSON + `"downscale:<ratio>"` marker).
    pub fn gamemanager_state(&self, target: &str) -> Option<GameManagerJournalState> {
        let entry = self.journal.entries.get(target)?;
        if let Some(ref gm) = entry.gamemanager {
            return Some(gm.clone());
        }
        let mut clone = entry.clone();
        migrate_legacy_gamemanager_entry(&mut clone);
        clone.gamemanager
    }

    /// Applies a GameManager downscale using typed semantic snapshot comparison (`original` vs
    /// `applied`) and real post-write read-back. Never compares serialized JSON to `"downscale:*"`.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_gamemanager_with_ops<FRead, FExec>(
        &mut self,
        target: &str,
        live_snap: &crate::macro_orch::per_app::GameModeConfigSnapshot,
        expected_applied: &crate::macro_orch::per_app::GameModeConfigSnapshot,
        ratio_hundredths: u32,
        marker: &str,
        mut read_snap_fn: FRead,
        mut exec_fn: FExec,
    ) -> Result<crate::macro_orch::per_app::GameModeConfigSnapshot, String>
    where
        FRead: FnMut() -> Result<crate::macro_orch::per_app::GameModeConfigSnapshot, String>,
        FExec: FnMut() -> Result<(), String>,
    {
        if self.journal.error_safe_mode {
            return Err("Journal is in ErrorSafeMode; refusing new writes".to_string());
        }
        let boot_id = self.journal.boot_id.clone();
        let orig_for_cycle = if let Some(existing) = self.journal.entries.get(target).cloned() {
            match existing.ownership_state {
                OwnershipState::ExternalOverride => {
                    return Err(format!(
                        "Target {} relinquished due to ExternalOverride",
                        target
                    ));
                }
                OwnershipState::Recovering | OwnershipState::RestorePending => {
                    return Err(format!(
                        "Target {} is in {:?} state; retry restore before re-applying",
                        target, existing.ownership_state
                    ));
                }
                OwnershipState::Owned | OwnershipState::Unresolved => {
                    if let Some(gm) = self.gamemanager_state(target) {
                        if live_snap.semantic_eq(&gm.applied) {
                            if gm.requested_ratio_hundredths == ratio_hundredths {
                                if let Some(e) = self.journal.entries.get_mut(target) {
                                    e.ownership_state = OwnershipState::Owned;
                                    e.gamemanager = Some(gm.clone());
                                    e.confirmed_value = Some(marker.to_string());
                                    e.last_live_value = None;
                                    e.pending_write = None;
                                }
                                let _ = self.save();
                                return Ok(gm.original);
                            }
                            gm.original
                        } else if live_snap.semantic_eq(&gm.original) {
                            live_snap.clone()
                        } else {
                            let obs = serde_json::to_string(&live_snap.normalized())
                                .unwrap_or_else(|_| "unserializable".to_string());
                            if let Some(e) = self.journal.entries.get_mut(target) {
                                e.ownership_state = OwnershipState::ExternalOverride;
                                e.last_live_value = Some(obs.clone());
                                e.pending_write = None;
                            }
                            let _ = self.save();
                            return Err(format!(
                                "ExternalOverride detected on {} (live state differs from original and FAS-applied)",
                                target
                            ));
                        }
                    } else {
                        live_snap.clone()
                    }
                }
                OwnershipState::Restored => live_snap.clone(),
            }
        } else {
            live_snap.clone()
        };

        let orig_json = serde_json::to_string(&orig_for_cycle.normalized())
            .map_err(|e| format!("serialize GameManager original snapshot: {}", e))?;
        let new_gm = GameManagerJournalState {
            original: orig_for_cycle.normalized(),
            applied: expected_applied.normalized(),
            requested_ratio_hundredths: ratio_hundredths,
        };
        let generation = self.journal.next_generation;
        self.journal.next_generation = generation.saturating_add(1);

        let entry = JournalEntry {
            target: target.to_string(),
            kind: JournalKind::PersistentAndroidSetting,
            boot_id,
            daemon_instance_id: None,
            original_value: orig_json.clone(),
            confirmed_value: Some(marker.to_string()),
            last_live_value: None,
            pending_write: Some(PendingWrite {
                previous_value: orig_json,
                intended_value: marker.to_string(),
                generation,
            }),
            ownership_state: OwnershipState::Owned,
            thread_identity: None,
            paired: None,
            gamemanager: Some(new_gm.clone()),
        };
        self.journal.entries.insert(target.to_string(), entry);
        self.save()?;

        if let Err(err) = exec_fn() {
            // Write failed before applying: verify live state via Apply decision table.
            match read_snap_fn() {
                Ok(post) if post.semantic_eq(&new_gm.original) => {
                    if let Some(e) = self.journal.entries.get_mut(target) {
                        e.ownership_state = OwnershipState::Restored;
                        e.pending_write = None;
                        e.last_live_value = None;
                    }
                    let _ = self.save();
                }
                Ok(post) if post.semantic_eq(&new_gm.applied) => {
                    if let Some(e) = self.journal.entries.get_mut(target) {
                        e.ownership_state = OwnershipState::Owned;
                        e.pending_write = None;
                        e.last_live_value = None;
                    }
                    let _ = self.save();
                }
                Ok(post) => {
                    let obs = serde_json::to_string(&post.normalized()).ok();
                    if let Some(e) = self.journal.entries.get_mut(target) {
                        e.ownership_state = OwnershipState::ExternalOverride;
                        e.pending_write = None;
                        e.last_live_value = obs;
                    }
                    let _ = self.save();
                }
                Err(_) => {
                    if let Some(e) = self.journal.entries.get_mut(target) {
                        e.ownership_state = OwnershipState::Unresolved;
                        e.pending_write = None;
                    }
                    let _ = self.save();
                }
            }
            return Err(err);
        }

        // Read back & classify with Apply decision table.
        match read_snap_fn() {
            Ok(post) if post.semantic_eq(&new_gm.applied) => {
                if let Some(e) = self.journal.entries.get_mut(target) {
                    e.ownership_state = OwnershipState::Owned;
                    e.confirmed_value = Some(marker.to_string());
                    e.pending_write = None;
                    e.last_live_value = None;
                }
                self.save()?;
                Ok(new_gm.original)
            }
            Ok(post) if post.semantic_eq(&new_gm.original) => {
                if let Some(e) = self.journal.entries.get_mut(target) {
                    e.ownership_state = OwnershipState::Restored;
                    e.pending_write = None;
                    e.last_live_value = None;
                }
                let _ = self.save();
                Err(format!(
                    "Read-back mismatch on {}: live state remained at original after apply",
                    target
                ))
            }
            Ok(post) => {
                let obs = serde_json::to_string(&post.normalized()).ok();
                if let Some(e) = self.journal.entries.get_mut(target) {
                    e.ownership_state = OwnershipState::ExternalOverride;
                    e.pending_write = None;
                    e.last_live_value = obs;
                }
                let _ = self.save();
                Err(format!(
                    "Read-back mismatch on {}: live state matched neither original nor applied",
                    target
                ))
            }
            Err(re) => {
                if let Some(e) = self.journal.entries.get_mut(target) {
                    e.ownership_state = OwnershipState::Unresolved;
                    e.pending_write = None;
                }
                let _ = self.save();
                Err(format!("Read-back failed on {}: {}", target, re))
            }
        }
    }

    /// Single journal-controlled GameManager restore path using typed semantic snapshot comparison.
    /// Four live-state branches:
    /// - equals `original` -> `Restored` (zero writes)
    /// - equals `applied` -> restore `original` and verify (`Restored` on match, `RestorePending` on failure/stuck)
    /// - differs from both -> `ExternalOverride` (fail-closed, zero writes)
    /// - unreadable/unparseable -> `Unresolved` (never misclassified as `ExternalOverride` or success)
    pub fn restore_gamemanager_entry_with_ops<FList, FExec>(
        &mut self,
        target: &str,
        mut list_fn: FList,
        mut exec_cmd_fn: FExec,
    ) -> Result<bool, String>
    where
        FList: FnMut(&str) -> Result<(String, String), String>,
        FExec: FnMut(&[String]) -> Result<(), String>,
    {
        let Some(entry_clone) = self.journal.entries.get(target).cloned() else {
            return Ok(false);
        };
        if entry_clone.ownership_state == OwnershipState::Restored
            || entry_clone.ownership_state == OwnershipState::ExternalOverride
        {
            return Ok(false);
        }
        let Some(gm) = self.gamemanager_state(target) else {
            if let Some(e) = self.journal.entries.get_mut(target) {
                e.ownership_state = OwnershipState::Unresolved;
                e.pending_write = None;
            }
            let _ = self.save();
            return Err(format!(
                "GameManager entry {} missing typed snapshot metadata",
                target
            ));
        };
        let pkg = target.strip_prefix("gamemanager:").unwrap_or(target);
        let live_snap = match list_fn(pkg)
            .and_then(|(m, c)| crate::macro_orch::per_app::parse_gamemanager_snapshot(&m, &c))
        {
            Ok(s) => s,
            Err(err) => {
                if let Some(e) = self.journal.entries.get_mut(target) {
                    e.ownership_state = OwnershipState::Unresolved;
                    e.pending_write = None;
                }
                let _ = self.save();
                return Err(format!(
                    "GameManager read-back unresolved on {}: {}",
                    target, err
                ));
            }
        };

        if live_snap.semantic_eq(&gm.original) {
            if let Some(e) = self.journal.entries.get_mut(target) {
                e.ownership_state = OwnershipState::Restored;
                e.pending_write = None;
                e.last_live_value = None;
            }
            let _ = self.save();
            return Ok(true);
        }

        if !live_snap.semantic_eq(&gm.applied) {
            let obs = serde_json::to_string(&live_snap.normalized()).ok();
            if let Some(e) = self.journal.entries.get_mut(target) {
                e.ownership_state = OwnershipState::ExternalOverride;
                e.pending_write = None;
                e.last_live_value = obs;
            }
            let _ = self.save();
            return Ok(false);
        }

        let gen = self.journal.next_generation;
        self.journal.next_generation = gen.saturating_add(1);
        let orig_json = serde_json::to_string(&gm.original).unwrap_or_default();
        let live_json = serde_json::to_string(&live_snap.normalized()).unwrap_or_default();
        if let Some(e) = self.journal.entries.get_mut(target) {
            e.ownership_state = OwnershipState::Recovering;
            e.gamemanager = Some(gm.clone());
            e.pending_write = Some(PendingWrite {
                previous_value: live_json.clone(),
                intended_value: orig_json,
                generation: gen,
            });
        }
        self.save()?;

        if let Err(err) = crate::macro_orch::per_app::restore_gamemanager_snapshot_with_ops(
            pkg,
            &gm.original,
            &mut exec_cmd_fn,
        ) {
            self.record_partial_restore(target, Some(&live_json));
            return Err(format!("GameManager restore failed on {}: {}", target, err));
        }

        match list_fn(pkg)
            .and_then(|(m, c)| crate::macro_orch::per_app::parse_gamemanager_snapshot(&m, &c))
        {
            Ok(post) if post.semantic_eq(&gm.original) => {
                if let Some(e) = self.journal.entries.get_mut(target) {
                    e.ownership_state = OwnershipState::Restored;
                    e.pending_write = None;
                    e.last_live_value = None;
                }
                self.save()?;
                Ok(true)
            }
            Ok(post) if post.semantic_eq(&gm.applied) => {
                let obs = serde_json::to_string(&post.normalized()).ok();
                self.record_partial_restore(target, obs.as_deref());
                Err(format!(
                    "GameManager restore read-back still at applied state on {}",
                    target
                ))
            }
            Ok(post) => {
                let obs = serde_json::to_string(&post.normalized()).ok();
                if let Some(e) = self.journal.entries.get_mut(target) {
                    e.ownership_state = OwnershipState::ExternalOverride;
                    e.pending_write = None;
                    e.last_live_value = obs;
                }
                let _ = self.save();
                Ok(false)
            }
            Err(re) => {
                if let Some(e) = self.journal.entries.get_mut(target) {
                    e.ownership_state = OwnershipState::Unresolved;
                    e.pending_write = None;
                }
                let _ = self.save();
                Err(format!(
                    "GameManager post-restore read-back unresolved on {}: {}",
                    target, re
                ))
            }
        }
    }

    /// Performs live system recovery across all journaled entries using real read-back
    /// (no faked `gamemanager:` `confirmed_value` reads or `"__GAMEMANAGER_SNAP__"` sentinels).
    pub fn recover_all_real(&mut self) -> RecoveryReport {
        let boot_id = read_current_boot_id();
        self.recover_all_with_ops(
            &boot_id,
            |entry, target| read_real_target(entry.kind, target),
            |entry, target, val| write_real_target(entry.kind, target, val),
            verify_real_thread_identity,
        )
    }

    /// Executes the mandatory 7-step write-ahead protocol:
    /// 1. Read live current value
    /// 2. Verify FAS ownership (else mark ExternalOverride, abort)
    /// 3. Persist pending_write atomically
    /// 4. fsync journal parent dir
    /// 5. Perform target write
    /// 6. Read back & verify written value
    /// 7. Promote intended -> confirmed, clear pending_write, persist/fsync
    pub fn write_controlled_with_ops<FRead, FWrite>(
        &mut self,
        target: &str,
        kind: JournalKind,
        intended_value: &str,
        thread_identity: Option<ThreadIdentity>,
        mut read_fn: FRead,
        mut write_fn: FWrite,
    ) -> Result<(), String>
    where
        FRead: FnMut() -> Result<String, String>,
        FWrite: FnMut(&str) -> Result<(), String>,
    {
        if self.journal.error_safe_mode {
            return Err("Journal is in ErrorSafeMode; refusing new writes".to_string());
        }
        // Step 1: Read live current value
        let current = read_fn()?;
        let boot_id = self.journal.boot_id.clone();

        // Step 2: Verify FAS still owns current value
        if let Some(existing) = self.journal.entries.get_mut(target) {
            if existing.ownership_state == OwnershipState::ExternalOverride {
                return Err(format!(
                    "Target {} relinquished due to ExternalOverride",
                    target
                ));
            }
            if existing.ownership_state == OwnershipState::Recovering {
                return Err(format!(
                    "Target {} is in Recovering state; refusing new write until recovery completes",
                    target
                ));
            }
            if existing.ownership_state == OwnershipState::RestorePending {
                return Err(format!(
                    "Target {} is in RestorePending state; retry restore before re-applying",
                    target
                ));
            }
            if existing.ownership_state == OwnershipState::Owned {
                let expected = existing
                    .confirmed_value
                    .as_deref()
                    .unwrap_or(&existing.original_value)
                    .to_string();
                if current != expected {
                    existing.ownership_state = OwnershipState::ExternalOverride;
                    existing.last_live_value = Some(current.clone());
                    existing.pending_write = None;
                    let _ = self.save();
                    return Err(format!(
                        "ExternalOverride detected on {} (expected '{}', live '{}')",
                        target, expected, current
                    ));
                }
                if current == intended_value {
                    return Ok(());
                }
            } else if existing.ownership_state == OwnershipState::Restored {
                // Fresh ownership cycle from live baseline
                existing.kind = kind;
                existing.original_value = current.clone();
                existing.confirmed_value = None;
                existing.last_live_value = None;
                existing.boot_id = boot_id.clone();
                existing.daemon_instance_id = if kind == JournalKind::EphemeralThread {
                    Some(self.daemon_instance_id.clone())
                } else {
                    None
                };
                existing.ownership_state = OwnershipState::Owned;
                existing.thread_identity = thread_identity.clone();
                if current == intended_value {
                    return Ok(());
                }
            }
        } else {
            if current == intended_value {
                return Ok(());
            }
            self.journal.entries.insert(
                target.to_string(),
                JournalEntry {
                    target: target.to_string(),
                    kind,
                    boot_id,
                    daemon_instance_id: if kind == JournalKind::EphemeralThread {
                        Some(self.daemon_instance_id.clone())
                    } else {
                        None
                    },
                    original_value: current.clone(),
                    confirmed_value: None,
                    last_live_value: None,
                    pending_write: None,
                    ownership_state: OwnershipState::Owned,
                    thread_identity,
                    paired: None,
                    gamemanager: None,
                },
            );
        }

        // Steps 3 & 4: Persist pending_write atomically + fsync parent dir
        let generation = self.journal.next_generation;
        self.journal.next_generation = generation.saturating_add(1);
        if let Some(entry) = self.journal.entries.get_mut(target) {
            entry.pending_write = Some(PendingWrite {
                previous_value: current,
                intended_value: intended_value.to_string(),
                generation,
            });
        }
        self.save()?;

        // Step 5: Perform target write (handle errors via Apply decision table; never leave dangling pending_write)
        let write_err = write_fn(intended_value).err();

        // Step 6: Read back and classify strictly via Apply decision table
        let readback_res = read_fn();
        let orig_for_apply = self
            .journal
            .entries
            .get(target)
            .map(|e| e.original_value.clone())
            .unwrap_or_default();
        let outcome = classify_apply_readback(
            readback_res.as_deref().map_err(String::as_str),
            &orig_for_apply,
            intended_value,
            &[],
        );

        match outcome {
            ApplyReadbackOutcome::ConfirmedApplied => {
                if let Some(entry) = self.journal.entries.get_mut(target) {
                    entry.confirmed_value = Some(intended_value.to_string());
                    entry.pending_write = None;
                    entry.last_live_value = None;
                    entry.ownership_state = OwnershipState::Owned;
                }
                self.save()?;
                if let Some(e) = write_err {
                    Err(e)
                } else {
                    Ok(())
                }
            }
            ApplyReadbackOutcome::RevertedToOriginal => {
                if let Some(entry) = self.journal.entries.get_mut(target) {
                    entry.ownership_state = OwnershipState::Restored;
                    entry.pending_write = None;
                    entry.last_live_value = None;
                }
                let _ = self.save();
                if let Some(e) = write_err {
                    Err(e)
                } else {
                    Err(format!(
                        "Read-back mismatch on {} (intended '{}', actual '{}')",
                        target,
                        intended_value,
                        readback_res.unwrap_or_default()
                    ))
                }
            }
            ApplyReadbackOutcome::ExternalOverride => {
                let actual = readback_res.unwrap_or_default();
                if let Some(entry) = self.journal.entries.get_mut(target) {
                    entry.ownership_state = OwnershipState::ExternalOverride;
                    entry.pending_write = None;
                    entry.last_live_value = Some(actual.clone());
                }
                let _ = self.save();
                if let Some(e) = write_err {
                    Err(e)
                } else {
                    Err(format!(
                        "Read-back mismatch on {} (intended '{}', actual '{}'); marked ExternalOverride",
                        target, intended_value, actual
                    ))
                }
            }
            ApplyReadbackOutcome::Unresolved => {
                if let Some(entry) = self.journal.entries.get_mut(target) {
                    entry.ownership_state = OwnershipState::Unresolved;
                    entry.pending_write = None;
                }
                let _ = self.save();
                if let Some(e) = write_err {
                    Err(e)
                } else {
                    Err(format!(
                        "Read-back failed on {}: {}",
                        target,
                        readback_res.err().unwrap_or_default()
                    ))
                }
            }
        }
    }

    /// Executes a group-level `PairedAndroidSetting` two-phase transaction (for ANGLE pkgs/values).
    /// Records every known valid intermediate pair state so a crash between setting A and B is
    /// recognized as an interrupted FAS-owned transaction rather than an `ExternalOverride`.
    #[allow(clippy::too_many_arguments)]
    pub fn write_paired_with_ops<FRead, FWrite>(
        &mut self,
        group_key: &str,
        target_a: &str,
        target_b: &str,
        intended_a: &str,
        intended_b: &str,
        mut read_fn: FRead,
        mut write_fn: FWrite,
    ) -> Result<(), String>
    where
        FRead: FnMut(&str) -> Result<String, String>,
        FWrite: FnMut(&str, &str) -> Result<(), String>,
    {
        if self.journal.error_safe_mode {
            return Err("Journal is in ErrorSafeMode; refusing paired writes".to_string());
        }
        let cur_a = read_fn(target_a)?;
        let cur_b = read_fn(target_b)?;
        let boot_id = self.journal.boot_id.clone();

        if let Some(existing) = self.journal.entries.get_mut(group_key) {
            if existing.ownership_state == OwnershipState::ExternalOverride {
                return Err(format!(
                    "Paired group {} relinquished due to ExternalOverride",
                    group_key
                ));
            }
            if existing.ownership_state == OwnershipState::Owned {
                let (exp_a, exp_b) = match &existing.paired {
                    Some(p) => (
                        p.confirmed_a.as_deref().unwrap_or(&p.orig_a).to_string(),
                        p.confirmed_b.as_deref().unwrap_or(&p.orig_b).to_string(),
                    ),
                    None => (existing.original_value.clone(), String::new()),
                };
                if cur_a != exp_a || cur_b != exp_b {
                    existing.ownership_state = OwnershipState::ExternalOverride;
                    existing.pending_write = None;
                    let _ = self.save();
                    return Err(format!(
                        "ExternalOverride detected on paired group {} (live=({}, {}), expected=({}, {}))",
                        group_key, cur_a, cur_b, exp_a, exp_b
                    ));
                }
                if cur_a == intended_a && cur_b == intended_b {
                    return Ok(());
                }
            }
        }

        let generation = self.journal.next_generation;
        self.journal.next_generation = generation.saturating_add(1);
        let intermediates = vec![
            (intended_a.to_string(), cur_b.clone()),
            (cur_a.clone(), intended_b.to_string()),
            (intended_a.to_string(), intended_b.to_string()),
        ];

        let (orig_a, orig_b) = self
            .journal
            .entries
            .get(group_key)
            .filter(|e| e.ownership_state == OwnershipState::Owned)
            .and_then(|e| e.paired.as_ref())
            .map(|p| (p.orig_a.clone(), p.orig_b.clone()))
            .unwrap_or_else(|| (cur_a.clone(), cur_b.clone()));

        self.journal.entries.insert(
            group_key.to_string(),
            JournalEntry {
                target: group_key.to_string(),
                kind: JournalKind::PairedAndroidSetting,
                boot_id,
                daemon_instance_id: None,
                original_value: format!("{}||{}", orig_a, orig_b),
                confirmed_value: None,
                last_live_value: None,
                pending_write: Some(PendingWrite {
                    previous_value: format!("{}||{}", cur_a, cur_b),
                    intended_value: format!("{}||{}", intended_a, intended_b),
                    generation,
                }),
                ownership_state: OwnershipState::Owned,
                thread_identity: None,
                paired: Some(PairedTransaction {
                    target_a: target_a.to_string(),
                    target_b: target_b.to_string(),
                    orig_a,
                    orig_b,
                    confirmed_a: None,
                    confirmed_b: None,
                    intended_a: Some(intended_a.to_string()),
                    intended_b: Some(intended_b.to_string()),
                    valid_intermediates: intermediates,
                    pending_gen: Some(generation),
                }),
                gamemanager: None,
            },
        );
        self.save()?;

        write_fn(target_a, intended_a)?;
        write_fn(target_b, intended_b)?;

        let rb_a = read_fn(target_a)?;
        let rb_b = read_fn(target_b)?;
        if rb_a != intended_a || rb_b != intended_b {
            return Err(format!(
                "Paired read-back mismatch on {}: actual=({}, {}), intended=({}, {})",
                group_key, rb_a, rb_b, intended_a, intended_b
            ));
        }

        if let Some(entry) = self.journal.entries.get_mut(group_key) {
            entry.confirmed_value = Some(format!("{}||{}", intended_a, intended_b));
            entry.pending_write = None;
            entry.ownership_state = OwnershipState::Owned;
            if let Some(ref mut p) = entry.paired {
                p.confirmed_a = Some(intended_a.to_string());
                p.confirmed_b = Some(intended_b.to_string());
                p.intended_a = None;
                p.intended_b = None;
                p.valid_intermediates.clear();
                p.pending_gen = None;
            }
        }
        self.save()?;
        Ok(())
    }

    /// Idempotent crash-consistent compare-and-restore across all journaled entries.
    /// - Cross-boot (`entry.boot_id != current_boot_id`): restores `PersistentProp`,
    ///   `PersistentAndroidSetting`, and `PairedAndroidSetting`; discards ephemeral entries.
    /// - Same-boot: validates `ThreadIdentity` before touching any thread.
    /// - Journals recovery transitions (`Recovering` -> `Restored` / `ExternalOverride`).
    pub fn recover_all_with_ops<FRead, FWrite, FVerifyThread>(
        &mut self,
        current_boot_id: &str,
        mut read_fn: FRead,
        mut write_fn: FWrite,
        mut verify_thread: FVerifyThread,
    ) -> RecoveryReport
    where
        FRead: FnMut(&JournalEntry, &str) -> Result<String, String>,
        FWrite: FnMut(&JournalEntry, &str, &str) -> Result<(), String>,
        FVerifyThread: FnMut(&ThreadIdentity) -> bool,
    {
        let mut report = RecoveryReport::default();
        let keys: Vec<String> = self.journal.entries.keys().cloned().collect();
        let mut to_discard = Vec::new();

        for key in keys {
            let Some(entry_clone) = self.journal.entries.get(&key).cloned() else {
                continue;
            };
            if entry_clone.ownership_state == OwnershipState::Restored {
                continue;
            }
            if entry_clone.ownership_state == OwnershipState::ExternalOverride {
                report.external_overrides += 1;
                continue;
            }

            let cross_boot = entry_clone.boot_id != current_boot_id;
            if cross_boot && !entry_clone.kind.is_persistent() {
                to_discard.push(key);
                report.discarded_ephemeral += 1;
                continue;
            }

            // Single-daemon-lifetime EphemeralThread contract: retire entries from prior boot
            // or prior daemon instance without issuing any setpriority/ioprio_set calls.
            if entry_clone.kind == JournalKind::EphemeralThread {
                let stale_instance = cross_boot
                    || entry_clone.daemon_instance_id.as_deref()
                        != Some(self.daemon_instance_id.as_str());
                if stale_instance {
                    to_discard.push(key);
                    report.discarded_ephemeral += 1;
                    continue;
                }
                if let Some(ref ident) = entry_clone.thread_identity {
                    if !verify_thread(ident) {
                        to_discard.push(key);
                        report.discarded_ephemeral += 1;
                        continue;
                    }
                }
            }

            if entry_clone.kind == JournalKind::PairedAndroidSetting {
                self.recover_paired_entry(
                    &key,
                    &entry_clone,
                    &mut read_fn,
                    &mut write_fn,
                    &mut report,
                );
                continue;
            }

            let cur_val = match read_fn(&entry_clone, &entry_clone.target) {
                Ok(v) => v,
                Err(e) => {
                    if entry_clone.kind == JournalKind::EphemeralSysfs
                        && (e.contains("No such file")
                            || e.contains("ENOENT")
                            || e.contains("not found"))
                    {
                        if let Some(ent) = self.journal.entries.get_mut(&key) {
                            ent.ownership_state = OwnershipState::ExternalOverride;
                            ent.pending_write = None;
                        }
                        let _ = self.save();
                        report.external_overrides += 1;
                        continue;
                    }
                    if entry_clone.target.starts_with("gamemanager:") {
                        if let Some(ent) = self.journal.entries.get_mut(&key) {
                            ent.ownership_state = OwnershipState::Unresolved;
                            ent.pending_write = None;
                        }
                        let _ = self.save();
                    }
                    report
                        .errors
                        .push(format!("recover read {}: {}", entry_clone.target, e));
                    continue;
                }
            };

            // Typed semantic comparison for gamemanager:* entries (never compare JSON to "downscale:<ratio>")
            if entry_clone.target.starts_with("gamemanager:") {
                let Some(gm) = self.gamemanager_state(&key) else {
                    if let Some(ent) = self.journal.entries.get_mut(&key) {
                        ent.ownership_state = OwnershipState::Unresolved;
                        ent.pending_write = None;
                    }
                    let _ = self.save();
                    report.errors.push(format!(
                        "recover {}: missing typed GameManager snapshot metadata",
                        entry_clone.target
                    ));
                    continue;
                };
                let Ok(live_snap) = serde_json::from_str::<
                    crate::macro_orch::per_app::GameModeConfigSnapshot,
                >(&cur_val) else {
                    if let Some(ent) = self.journal.entries.get_mut(&key) {
                        ent.ownership_state = OwnershipState::Unresolved;
                        ent.pending_write = None;
                    }
                    let _ = self.save();
                    report.errors.push(format!(
                        "recover read {}: unparseable GameManager snapshot",
                        entry_clone.target
                    ));
                    continue;
                };
                if live_snap.semantic_eq(&gm.original) {
                    if let Some(e) = self.journal.entries.get_mut(&key) {
                        e.ownership_state = OwnershipState::Restored;
                        e.pending_write = None;
                        e.last_live_value = None;
                    }
                    let _ = self.save();
                    report.restored += 1;
                    continue;
                }
                if !live_snap.semantic_eq(&gm.applied) {
                    let obs = serde_json::to_string(&live_snap.normalized()).ok();
                    if let Some(e) = self.journal.entries.get_mut(&key) {
                        e.ownership_state = OwnershipState::ExternalOverride;
                        e.pending_write = None;
                        e.last_live_value = obs;
                    }
                    let _ = self.save();
                    report.external_overrides += 1;
                    continue;
                }
                // Live matches FAS-applied semantic state -> restore original snapshot
                let orig_json = serde_json::to_string(&gm.original).unwrap_or_default();
                let gen = self.journal.next_generation;
                self.journal.next_generation = gen.saturating_add(1);
                if let Some(e) = self.journal.entries.get_mut(&key) {
                    e.ownership_state = OwnershipState::Recovering;
                    e.gamemanager = Some(gm.clone());
                    e.pending_write = Some(PendingWrite {
                        previous_value: cur_val.clone(),
                        intended_value: orig_json.clone(),
                        generation: gen,
                    });
                }
                if let Err(e) = self.save() {
                    report.errors.push(e);
                    continue;
                }
                if let Err(e) = write_fn(&entry_clone, &entry_clone.target, &orig_json) {
                    self.record_partial_restore(&key, Some(&cur_val));
                    report
                        .errors
                        .push(format!("recover write {}: {}", entry_clone.target, e));
                    continue;
                }
                if let Some(e) = self.journal.entries.get_mut(&key) {
                    e.ownership_state = OwnershipState::Restored;
                    e.pending_write = None;
                    e.last_live_value = None;
                }
                if let Err(e) = self.save() {
                    report.errors.push(e);
                    continue;
                }
                report.restored += 1;
                continue;
            }

            let intermediates = collect_restore_intermediates(&entry_clone);
            let inter_refs: Vec<&str> = intermediates.iter().map(String::as_str).collect();
            let validated_val = match validate_live_value_for_target(&entry_clone.target, &cur_val)
            {
                Ok(v) => v,
                Err(e) => {
                    if let Some(ent) = self.journal.entries.get_mut(&key) {
                        ent.ownership_state = OwnershipState::Unresolved;
                        ent.pending_write = None;
                    }
                    let _ = self.save();
                    report
                        .errors
                        .push(format!("recover read {}: {}", entry_clone.target, e));
                    continue;
                }
            };
            match classify_restore_readback(
                Ok(&validated_val),
                &entry_clone.original_value,
                entry_clone.confirmed_value.as_deref(),
                &inter_refs,
            ) {
                RestoreReadbackOutcome::RestoredToOriginal => {
                    if let Some(e) = self.journal.entries.get_mut(&key) {
                        e.ownership_state = OwnershipState::Restored;
                        e.pending_write = None;
                        e.last_live_value = None;
                    }
                    let _ = self.save();
                    report.restored += 1;
                    continue;
                }
                RestoreReadbackOutcome::ExternalOverride => {
                    if let Some(e) = self.journal.entries.get_mut(&key) {
                        e.ownership_state = OwnershipState::ExternalOverride;
                        e.last_live_value = Some(validated_val);
                        e.pending_write = None;
                    }
                    let _ = self.save();
                    report.external_overrides += 1;
                    continue;
                }
                RestoreReadbackOutcome::Unresolved => {
                    if let Some(e) = self.journal.entries.get_mut(&key) {
                        e.ownership_state = OwnershipState::Unresolved;
                        e.pending_write = None;
                    }
                    let _ = self.save();
                    report
                        .errors
                        .push(format!("recover unresolved on {}", entry_clone.target));
                    continue;
                }
                RestoreReadbackOutcome::RestorePending => {}
            }

            // Journal recovery transition before writing original_value
            let gen = self.journal.next_generation;
            self.journal.next_generation = gen.saturating_add(1);
            if let Some(e) = self.journal.entries.get_mut(&key) {
                e.ownership_state = OwnershipState::Recovering;
                e.pending_write = Some(PendingWrite {
                    previous_value: validated_val.clone(),
                    intended_value: entry_clone.original_value.clone(),
                    generation: gen,
                });
            }
            if let Err(e) = self.save() {
                report.errors.push(e);
                continue;
            }

            if let Err(e) = write_fn(
                &entry_clone,
                &entry_clone.target,
                &entry_clone.original_value,
            ) {
                self.record_partial_restore(&key, Some(&validated_val));
                report.errors.push(format!(
                    "recover write {}={}: {}",
                    entry_clone.target, entry_clone.original_value, e
                ));
                continue;
            }

            if let Some(e) = self.journal.entries.get_mut(&key) {
                e.ownership_state = OwnershipState::Restored;
                e.pending_write = None;
            }
            if let Err(e) = self.save() {
                report.errors.push(e);
                continue;
            }
            report.restored += 1;
        }

        for k in to_discard {
            self.journal.entries.remove(&k);
        }
        self.journal.boot_id = current_boot_id.to_string();
        if report.errors.is_empty() {
            self.journal.error_safe_mode = false;
            self.journal.error_safe_reason = None;
        } else {
            self.journal.error_safe_mode = true;
            self.journal.error_safe_reason = Some(report.errors.join("; "));
        }
        if let Err(e) = self.save() {
            report.errors.push(e);
        }
        report
    }

    fn recover_paired_entry<FRead, FWrite>(
        &mut self,
        key: &str,
        entry_clone: &JournalEntry,
        read_fn: &mut FRead,
        write_fn: &mut FWrite,
        report: &mut RecoveryReport,
    ) where
        FRead: FnMut(&JournalEntry, &str) -> Result<String, String>,
        FWrite: FnMut(&JournalEntry, &str, &str) -> Result<(), String>,
    {
        let Some(ref p) = entry_clone.paired else {
            report
                .errors
                .push(format!("Paired entry {} missing metadata", key));
            return;
        };
        let cur_a = match read_fn(entry_clone, &p.target_a) {
            Ok(v) => v,
            Err(e) => {
                report
                    .errors
                    .push(format!("recover read {}: {}", p.target_a, e));
                return;
            }
        };
        let cur_b = match read_fn(entry_clone, &p.target_b) {
            Ok(v) => v,
            Err(e) => {
                report
                    .errors
                    .push(format!("recover read {}: {}", p.target_b, e));
                return;
            }
        };

        if cur_a == p.orig_a && cur_b == p.orig_b {
            if let Some(e) = self.journal.entries.get_mut(key) {
                e.ownership_state = OwnershipState::Restored;
                e.pending_write = None;
            }
            let _ = self.save();
            report.restored += 1;
            return;
        }

        let matches_confirmed = p.confirmed_a.as_deref() == Some(cur_a.as_str())
            && p.confirmed_b.as_deref() == Some(cur_b.as_str());
        let matches_intermediate = p
            .valid_intermediates
            .iter()
            .any(|(ia, ib)| *ia == cur_a && *ib == cur_b);
        let matches_orig_pair_side = (cur_a == p.orig_a && p.intended_b.as_deref() == Some(&cur_b))
            || (p.intended_a.as_deref() == Some(&cur_a) && cur_b == p.orig_b);
        // Accept mid-restore intermediates of a confirmed pair so a crash between restoring
        // orig_a and orig_b never falsely marks ExternalOverride and strands orig_b.
        let matches_recovery_intermediate = (cur_a == p.orig_a
            && p.confirmed_b.as_deref() == Some(cur_b.as_str()))
            || (p.confirmed_a.as_deref() == Some(cur_a.as_str()) && cur_b == p.orig_b);

        if !matches_confirmed
            && !matches_intermediate
            && !matches_orig_pair_side
            && !matches_recovery_intermediate
        {
            if let Some(e) = self.journal.entries.get_mut(key) {
                e.ownership_state = OwnershipState::ExternalOverride;
                e.pending_write = None;
            }
            let _ = self.save();
            report.external_overrides += 1;
            return;
        }

        let gen = self.journal.next_generation;
        self.journal.next_generation = gen.saturating_add(1);
        if let Some(e) = self.journal.entries.get_mut(key) {
            e.ownership_state = OwnershipState::Recovering;
            e.pending_write = Some(PendingWrite {
                previous_value: format!("{}||{}", cur_a, cur_b),
                intended_value: format!("{}||{}", p.orig_a, p.orig_b),
                generation: gen,
            });
        }
        if let Err(e) = self.save() {
            report.errors.push(e);
            return;
        }

        if let Err(e) = write_fn(entry_clone, &p.target_a, &p.orig_a) {
            report
                .errors
                .push(format!("recover paired {}: {}", p.target_a, e));
            return;
        }
        if let Err(e) = write_fn(entry_clone, &p.target_b, &p.orig_b) {
            report
                .errors
                .push(format!("recover paired {}: {}", p.target_b, e));
            return;
        }

        if let Some(e) = self.journal.entries.get_mut(key) {
            e.ownership_state = OwnershipState::Restored;
            e.pending_write = None;
        }
        if let Err(e) = self.save() {
            report.errors.push(e);
            return;
        }
        report.restored += 1;
    }
}

/// Cleans up legacy v2.0.0 `overrides_backup.json` cleanly after migration/recovery.
pub fn cleanup_legacy_backup(path: &Path) {
    if path.exists() {
        let _ = fs::remove_file(path);
    }
}

/// Performs real system recovery on a journal file for `--restore-backup`.
pub fn recover_journal_file(path: &Path) -> RecoveryReport {
    let mut mgr = match JournalManager::open(path) {
        Ok(m) => m,
        Err(e) => {
            return RecoveryReport {
                errors: vec![e],
                ..Default::default()
            }
        }
    };
    let boot_id = read_current_boot_id();
    let report = mgr.recover_all_with_ops(
        &boot_id,
        |entry, target| read_real_target(entry.kind, target),
        |entry, target, val| write_real_target(entry.kind, target, val),
        verify_real_thread_identity,
    );
    cleanup_legacy_backup(Path::new(LEGACY_BACKUP_PATH));
    report
}

/// Locates KernelSU/system `resetprop` binary if available for genuine property deletion.
pub fn find_resetprop_binary() -> Option<String> {
    for candidate in [
        "/data/adb/ksu/bin/resetprop",
        "/data/adb/magisk/resetprop",
        "/system/bin/resetprop",
    ] {
        if Path::new(candidate).is_file() {
            return Some(candidate.to_string());
        }
    }
    if let Ok(out) = std::process::Command::new("which")
        .arg("resetprop")
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() && Path::new(&p).is_file() {
                return Some(p);
            }
        }
    }
    None
}

pub fn read_real_target(kind: JournalKind, target: &str) -> Result<String, String> {
    match kind {
        JournalKind::EphemeralSysfs => fs::read_to_string(target)
            .map(|s| s.trim().to_string())
            .map_err(|e| format!("read {}: {}", target, e)),
        JournalKind::EphemeralProp | JournalKind::PersistentProp => {
            let out = std::process::Command::new("getprop")
                .arg(target)
                .output()
                .map_err(|e| format!("getprop {}: {}", target, e))?;
            if !out.status.success() {
                return Err(format!("getprop {} exited with {}", target, out.status));
            }
            let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if val.is_empty() {
                Ok("__UNSET__".to_string())
            } else {
                Ok(val)
            }
        }
        JournalKind::PersistentAndroidSetting | JournalKind::PairedAndroidSetting => {
            if let Some(pkg) = target.strip_prefix("gamemanager:") {
                let snap = crate::macro_orch::per_app::read_gamemanager_snapshot_real(pkg)?;
                return serde_json::to_string(&snap.normalized())
                    .map_err(|e| format!("serialize live GameManager snapshot {}: {}", pkg, e));
            }
            let (ns, key) = target.split_once(':').unwrap_or(("global", target));
            let out = std::process::Command::new("settings")
                .args(["get", ns, key])
                .output()
                .map_err(|e| format!("settings get {} {}: {}", ns, key, e))?;
            if !out.status.success() {
                return Err(format!(
                    "settings get {} {} exited with {}",
                    ns, key, out.status
                ));
            }
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        }
        JournalKind::EphemeralThread => Ok("0".to_string()),
    }
}

pub fn write_real_target(kind: JournalKind, target: &str, value: &str) -> Result<(), String> {
    match kind {
        JournalKind::EphemeralSysfs => {
            if !Path::new(target).exists() {
                return Ok(());
            }
            fs::write(target, value).map_err(|e| format!("write {}: {}", target, e))
        }
        JournalKind::EphemeralProp | JournalKind::PersistentProp => {
            if value == "__UNSET__" {
                let Some(rp) = find_resetprop_binary() else {
                    return Err(format!(
                        "Exact absence restoration unsupported for Android property {} (resetprop unavailable)",
                        target
                    ));
                };
                let out = std::process::Command::new(rp)
                    .args(["--delete", target])
                    .output()
                    .map_err(|e| format!("resetprop --delete {}: {}", target, e))?;
                if out.status.success() {
                    return Ok(());
                }
                return Err(format!("resetprop --delete {} failed", target));
            }
            let out = std::process::Command::new("setprop")
                .args([target, value])
                .output()
                .map_err(|e| format!("setprop {}: {}", target, e))?;
            if out.status.success() {
                Ok(())
            } else {
                Err(format!("setprop {} failed", target))
            }
        }
        JournalKind::PersistentAndroidSetting | JournalKind::PairedAndroidSetting => {
            if let Some(pkg) = target.strip_prefix("gamemanager:") {
                let snap =
                    serde_json::from_str::<crate::macro_orch::per_app::GameModeConfigSnapshot>(
                        value,
                    )
                    .map_err(|e| format!("invalid GameManager snapshot JSON for {}: {}", pkg, e))?;
                return crate::macro_orch::per_app::restore_gamemanager_snapshot_real(pkg, &snap);
            }
            if target == "global:zen_mode" {
                return crate::macro_orch::per_app::write_dnd_mode_real(value);
            }
            let (ns, key) = target.split_once(':').unwrap_or(("global", target));
            let jval = JournalValue::parse_android_setting_output(value);
            let out = match jval {
                JournalValue::Absent => std::process::Command::new("settings")
                    .args(["delete", ns, key])
                    .output(),
                JournalValue::Present(ref s) if s == "__UNSET__" => {
                    std::process::Command::new("settings")
                        .args(["delete", ns, key])
                        .output()
                }
                JournalValue::Present(ref s) => std::process::Command::new("settings")
                    .args(["put", ns, key, s])
                    .output(),
            }
            .map_err(|e| format!("settings write {} {}: {}", ns, key, e))?;
            if out.status.success() {
                Ok(())
            } else {
                Err(format!("settings write {} {} failed", ns, key))
            }
        }
        JournalKind::EphemeralThread => Ok(()),
    }
}

fn verify_real_thread_identity(ident: &ThreadIdentity) -> bool {
    let p_stat_path = format!("/proc/{}/stat", ident.pid);
    let t_stat_path = format!("/proc/{}/task/{}/stat", ident.pid, ident.tid);
    let Ok(p_raw) = fs::read_to_string(p_stat_path) else {
        return false;
    };
    let Ok(t_raw) = fs::read_to_string(t_stat_path) else {
        return false;
    };
    let p_ok = crate::cpu::uclamp::parse_proc_stat_str(&p_raw)
        .is_some_and(|s| s.start_ticks == ident.proc_start_ticks);
    let t_ok = crate::cpu::uclamp::parse_proc_stat_str(&t_raw)
        .is_some_and(|s| s.start_ticks == ident.tid_start_ticks);
    p_ok && t_ok
}
