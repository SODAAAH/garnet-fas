use crate::config::write_atomic;
use crate::types::JournalSummary;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

pub const DEFAULT_JOURNAL_PATH: &str = "/data/adb/garnet-fas/run/recovery_journal.json";
pub const LEGACY_BACKUP_PATH: &str = "/data/adb/garnet-fas/run/overrides_backup.json";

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
    pub original_value: String,
    #[serde(default)]
    pub confirmed_value: Option<String>,
    #[serde(default)]
    pub pending_write: Option<PendingWrite>,
    pub ownership_state: OwnershipState,
    #[serde(default)]
    pub thread_identity: Option<ThreadIdentity>,
    #[serde(default)]
    pub paired: Option<PairedTransaction>,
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
            schema_version: 3,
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

pub fn load_journal(path: &Path) -> Result<RecoveryJournal, String> {
    if !path.exists() {
        return Ok(RecoveryJournal::default());
    }
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed reading journal {}: {}", path.display(), e))?;
    serde_json::from_str::<RecoveryJournal>(&raw)
        .map_err(|e| format!("Malformed recovery journal {}: {}", path.display(), e))
}

pub fn summarize_journal(journal: &RecoveryJournal) -> JournalSummary {
    let mut owned_count = 0;
    let mut recovering_count = 0;
    let mut external_override_count = 0;
    let mut restored_count = 0;
    for entry in journal.entries.values() {
        match entry.ownership_state {
            OwnershipState::Owned => owned_count += 1,
            OwnershipState::Recovering => recovering_count += 1,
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

/// Manages crash-consistent two-phase write-ahead journaling for every controlled target.
pub struct JournalManager {
    path: PathBuf,
    pub journal: RecoveryJournal,
}

impl JournalManager {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, String> {
        let path = path.into();
        let journal = load_journal(&path)?;
        Ok(Self { path, journal })
    }

    pub fn open_or_safe_mode(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        match load_journal(&path) {
            Ok(journal) => Self { path, journal },
            Err(reason) => Self {
                path,
                journal: RecoveryJournal {
                    error_safe_mode: true,
                    error_safe_reason: Some(reason),
                    ..Default::default()
                },
            },
        }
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

    /// Restores a single journaled entry (or paired group) via compare-and-restore without
    /// touching unrelated entries. If an `EphemeralSysfs` node vanished (`is_missing`), marks
    /// `ExternalOverride` cleanly instead of entering `ErrorSafeMode`.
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
        let cur_val = match read_fn(&entry_clone, &entry_clone.target) {
            Ok(v) => v,
            Err(e) => {
                if entry_clone.kind == JournalKind::EphemeralSysfs
                    && (e.contains("No such file") || e.contains("ENOENT"))
                {
                    self.mark_external_override(key);
                    return Ok(false);
                }
                return Err(format!("restore read {}: {}", entry_clone.target, e));
            }
        };
        if cur_val == entry_clone.original_value {
            if let Some(e) = self.journal.entries.get_mut(key) {
                e.ownership_state = OwnershipState::Restored;
                e.pending_write = None;
            }
            let _ = self.save();
            return Ok(true);
        }
        let is_confirmed = entry_clone.confirmed_value.as_deref() == Some(cur_val.as_str());
        let is_pending = entry_clone
            .pending_write
            .as_ref()
            .is_some_and(|pw| cur_val == pw.previous_value || cur_val == pw.intended_value);
        if !is_confirmed && !is_pending {
            self.mark_external_override(key);
            return Ok(false);
        }
        let gen = self.journal.next_generation;
        self.journal.next_generation = gen.saturating_add(1);
        if let Some(e) = self.journal.entries.get_mut(key) {
            e.ownership_state = OwnershipState::Recovering;
            e.pending_write = Some(PendingWrite {
                previous_value: cur_val,
                intended_value: entry_clone.original_value.clone(),
                generation: gen,
            });
        }
        self.save()?;
        write_fn(
            &entry_clone,
            &entry_clone.target,
            &entry_clone.original_value,
        )?;
        if let Some(e) = self.journal.entries.get_mut(key) {
            e.ownership_state = OwnershipState::Restored;
            e.pending_write = None;
        }
        self.save()?;
        Ok(true)
    }

    /// Performs live system recovery across all journaled entries.
    pub fn recover_all_real(&mut self) -> RecoveryReport {
        let boot_id = read_current_boot_id();
        self.recover_all_with_ops(
            &boot_id,
            |entry, target| {
                if target.starts_with("gamemanager:") {
                    return Ok(entry
                        .confirmed_value
                        .clone()
                        .unwrap_or_else(|| entry.original_value.clone()));
                }
                read_real_target(entry.kind, target)
            },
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
            if existing.ownership_state == OwnershipState::Owned {
                let expected = existing
                    .confirmed_value
                    .as_deref()
                    .unwrap_or(&existing.original_value)
                    .to_string();
                if current != expected {
                    existing.ownership_state = OwnershipState::ExternalOverride;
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
                existing.boot_id = boot_id.clone();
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
                    original_value: current.clone(),
                    confirmed_value: None,
                    pending_write: None,
                    ownership_state: OwnershipState::Owned,
                    thread_identity,
                    paired: None,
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

        // Step 5: Perform target write
        write_fn(intended_value)?;

        // Step 6: Read back and verify written value
        let readback = read_fn()?;
        if readback != intended_value {
            return Err(format!(
                "Read-back mismatch on {} (intended '{}', actual '{}')",
                target, intended_value, readback
            ));
        }

        // Step 7: Promote intended -> confirmed, clear pending_write, persist/fsync
        if let Some(entry) = self.journal.entries.get_mut(target) {
            entry.confirmed_value = Some(intended_value.to_string());
            entry.pending_write = None;
            entry.ownership_state = OwnershipState::Owned;
        }
        self.save()?;
        Ok(())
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
                original_value: format!("{}||{}", orig_a, orig_b),
                confirmed_value: None,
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

            // Same-boot thread identity check prevents modifying reused TIDs
            if entry_clone.kind == JournalKind::EphemeralThread {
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
                    report
                        .errors
                        .push(format!("recover read {}: {}", entry_clone.target, e));
                    continue;
                }
            };

            if cur_val == entry_clone.original_value {
                if let Some(e) = self.journal.entries.get_mut(&key) {
                    e.ownership_state = OwnershipState::Restored;
                    e.pending_write = None;
                }
                let _ = self.save();
                report.restored += 1;
                continue;
            }

            let is_confirmed = entry_clone.confirmed_value.as_deref() == Some(cur_val.as_str());
            let is_pending = entry_clone
                .pending_write
                .as_ref()
                .is_some_and(|pw| cur_val == pw.previous_value || cur_val == pw.intended_value);

            if !is_confirmed && !is_pending {
                if let Some(e) = self.journal.entries.get_mut(&key) {
                    e.ownership_state = OwnershipState::ExternalOverride;
                    e.pending_write = None;
                }
                let _ = self.save();
                report.external_overrides += 1;
                continue;
            }

            // Journal recovery transition before writing original_value
            let gen = self.journal.next_generation;
            self.journal.next_generation = gen.saturating_add(1);
            if let Some(e) = self.journal.entries.get_mut(&key) {
                e.ownership_state = OwnershipState::Recovering;
                e.pending_write = Some(PendingWrite {
                    previous_value: cur_val,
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
            if target.starts_with("gamemanager:") {
                return Ok("__GAMEMANAGER_SNAP__".to_string());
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
                if let Ok(snap) = serde_json::from_str::<
                    crate::macro_orch::per_app::GameModeConfigSnapshot,
                >(value)
                {
                    return crate::macro_orch::per_app::restore_gamemanager_snapshot_real(
                        pkg, &snap,
                    );
                }
                return Ok(());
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
