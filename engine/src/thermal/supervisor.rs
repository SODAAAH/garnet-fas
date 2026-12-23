use crate::config::ThermalConfig;
use crate::types::{
    DomainFreshnessTelemetry, SensorFreshnessState, ThermalSupervisorState,
};

/// Startup grace period after monitor creation during which missing first samples
/// remain `Observing` (no actuation, no Emergency Brake from absence alone).
pub const STARTUP_GRACE_MS: u64 = 3_000;
/// Maximum read age for `Fresh` / `Estimated` bands.
pub const FRESH_MAX_AGE_MS: u64 = 3_000;
/// Maximum read age for `Stale` band; older readings become `Unavailable`.
pub const STALE_MAX_AGE_MS: u64 = 5_000;
/// Consecutive mandatory-domain read failures that force `Unavailable`.
pub const UNAVAILABLE_FAILURE_THRESHOLD: u32 = 3;
/// Unchanged-value duration reported strictly as diagnostic `Estimated` (never `Stale`/Emergency).
pub const UNCHANGED_DIAGNOSTIC_MS: u64 = 120_000;
/// Independent CPU/GPU temperature-only critical persistence requirements.
pub const CRIT_PERSIST_MIN_POLLS: u32 = 3;
pub const CRIT_PERSIST_MIN_MS: u64 = 1_500;
/// Emergency Brake release dwell requirements.
pub const RELEASE_DWELL_MIN_POLLS: u32 = 3;
pub const RELEASE_DWELL_MIN_MS: u64 = 3_000;

#[derive(Debug, Clone)]
pub struct DomainTracker {
    pub name: &'static str,
    pub last_valid_ms: Option<u64>,
    pub consecutive_failures: u32,
    pub last_value_c: Option<f64>,
    pub unchanged_since_ms: Option<u64>,
    pub crit_streak_polls: u32,
    pub crit_streak_start_ms: Option<u64>,
}

impl DomainTracker {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            last_valid_ms: None,
            consecutive_failures: 0,
            last_value_c: None,
            unchanged_since_ms: None,
            crit_streak_polls: 0,
            crit_streak_start_ms: None,
        }
    }

    pub fn record(&mut self, valid: bool, temp_c: f64, now_ms: u64) {
        if valid && temp_c.is_finite() {
            if let Some(prev) = self.last_value_c {
                if (temp_c - prev).abs() >= 1e-4 {
                    self.unchanged_since_ms = Some(now_ms);
                } else if self.unchanged_since_ms.is_none() {
                    self.unchanged_since_ms = self.last_valid_ms.or(Some(now_ms));
                }
            } else {
                self.unchanged_since_ms = Some(now_ms);
            }
            self.last_valid_ms = Some(now_ms);
            self.last_value_c = Some(temp_c);
            self.consecutive_failures = 0;
        } else {
            self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        }
    }

    pub fn classify_freshness(
        &self,
        now_ms: u64,
        in_startup_grace: bool,
    ) -> DomainFreshnessTelemetry {
        let age_ms = self.last_valid_ms.map(|ts| now_ms.saturating_sub(ts));
        let unchanged_120s_diagnostic = self
            .unchanged_since_ms
            .map(|since| now_ms.saturating_sub(since) >= UNCHANGED_DIAGNOSTIC_MS)
            .unwrap_or(false);

        let state = match self.last_valid_ms {
            None => {
                if in_startup_grace {
                    SensorFreshnessState::Observing
                } else {
                    SensorFreshnessState::Unavailable
                }
            }
            Some(_) => {
                let age = age_ms.unwrap_or(u64::MAX);
                if self.consecutive_failures >= UNAVAILABLE_FAILURE_THRESHOLD
                    || age > STALE_MAX_AGE_MS
                {
                    SensorFreshnessState::Unavailable
                } else if age > FRESH_MAX_AGE_MS {
                    SensorFreshnessState::Stale
                } else if self.consecutive_failures == 0 {
                    SensorFreshnessState::Fresh
                } else {
                    SensorFreshnessState::Estimated
                }
            }
        };

        DomainFreshnessTelemetry {
            domain: self.name.to_string(),
            last_valid_ms: self.last_valid_ms,
            age_ms,
            consecutive_failures: self.consecutive_failures,
            state,
            unchanged_120s_diagnostic,
        }
    }

    /// Updates independent temperature-only critical persistence streak (`>= 3` consecutive valid
    /// slow-poll observations AND `>= 1500 ms` continuously at/above `critical_c`).
    pub fn update_crit_persistence(
        &mut self,
        valid_now: bool,
        temp_c: f64,
        critical_c: f64,
        now_ms: u64,
    ) -> bool {
        if valid_now && temp_c.is_finite() && temp_c >= critical_c {
            match self.crit_streak_start_ms {
                None => {
                    self.crit_streak_start_ms = Some(now_ms);
                    self.crit_streak_polls = 1;
                }
                Some(_) => {
                    self.crit_streak_polls = self.crit_streak_polls.saturating_add(1);
                }
            }
            let elapsed = self
                .crit_streak_start_ms
                .map(|s| now_ms.saturating_sub(s))
                .unwrap_or(0);
            self.crit_streak_polls >= CRIT_PERSIST_MIN_POLLS && elapsed >= CRIT_PERSIST_MIN_MS
        } else {
            self.crit_streak_polls = 0;
            self.crit_streak_start_ms = None;
            false
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SupervisorInput {
    pub now_ms: u64,
    pub cpu_valid: bool,
    pub cpu_c: f64,
    pub gpu_valid: bool,
    pub gpu_c: f64,
    pub skin_valid: bool,
    pub skin_c: f64,
    pub battery_valid: bool,
    pub battery_c: f64,
    /// Strictly filtered by compute cooling-device allowlist.
    pub compute_cooling_active: bool,
    pub gpu_thermal_pwrlevel: u32,
}

#[derive(Debug, Clone, Default)]
pub struct SupervisorDecision {
    pub supervisor_state: ThermalSupervisorState,
    pub startup_grace_active: bool,
    pub emergency_brake_active: bool,
    pub emergency_reasons: Vec<String>,
    pub warning_domains: Vec<String>,
    pub stale_domains: Vec<String>,
    pub unavailable_domains: Vec<String>,
    pub release_blockers: Vec<String>,
    pub domain_freshness: Vec<DomainFreshnessTelemetry>,
    pub optional_dplus_blocked: bool,
    pub boost_escalation_frozen: bool,
    pub unchanged_diagnostic_count: u32,
}

/// Independent Thermal & Restoration Supervisor with final authority over thermal safety,
/// freshness degradation, Emergency Brake, and release dwell.
#[derive(Debug, Clone)]
pub struct ThermalSupervisor {
    started_at_ms: Option<u64>,
    pub cpu: DomainTracker,
    pub gpu: DomainTracker,
    pub skin: DomainTracker,
    pub battery: DomainTracker,
    emergency_active: bool,
    clear_polls: u32,
    clear_since_ms: Option<u64>,
}

impl Default for ThermalSupervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl ThermalSupervisor {
    pub fn new() -> Self {
        Self {
            started_at_ms: None,
            cpu: DomainTracker::new("cpu"),
            gpu: DomainTracker::new("gpu"),
            skin: DomainTracker::new("skin"),
            battery: DomainTracker::new("battery"),
            emergency_active: false,
            clear_polls: 0,
            clear_since_ms: None,
        }
    }

    pub fn is_emergency_active(&self) -> bool {
        self.emergency_active
    }

    pub fn evaluate(&mut self, input: SupervisorInput, cfg: &ThermalConfig) -> SupervisorDecision {
        let started = *self.started_at_ms.get_or_insert(input.now_ms);
        let in_startup_grace = input.now_ms.saturating_sub(started) < STARTUP_GRACE_MS;

        // 1. Update mandatory domain trackers (monotonic timestamps preserved across failures).
        self.cpu.record(input.cpu_valid, input.cpu_c, input.now_ms);
        self.gpu.record(input.gpu_valid, input.gpu_c, input.now_ms);
        self.skin
            .record(input.skin_valid, input.skin_c, input.now_ms);
        self.battery
            .record(input.battery_valid, input.battery_c, input.now_ms);

        // 2. Classify freshness for all 4 mandatory domains.
        let freshness = vec![
            self.cpu.classify_freshness(input.now_ms, in_startup_grace),
            self.gpu.classify_freshness(input.now_ms, in_startup_grace),
            self.skin.classify_freshness(input.now_ms, in_startup_grace),
            self.battery
                .classify_freshness(input.now_ms, in_startup_grace),
        ];

        let mut stale_domains = Vec::new();
        let mut unavailable_domains = Vec::new();
        let mut unchanged_diagnostic_count = 0u32;
        for f in &freshness {
            if f.unchanged_120s_diagnostic {
                unchanged_diagnostic_count = unchanged_diagnostic_count.saturating_add(1);
            }
            match f.state {
                SensorFreshnessState::Stale => stale_domains.push(f.domain.clone()),
                SensorFreshnessState::Unavailable => unavailable_domains.push(f.domain.clone()),
                SensorFreshnessState::Observing
                | SensorFreshnessState::Fresh
                | SensorFreshnessState::Estimated => {}
            }
        }

        // 3. Five immediate undebounced Emergency Brake triggers (active even during startup grace).
        let mut emergency_reasons = Vec::new();
        if input.compute_cooling_active {
            emergency_reasons.push("compute_cooling_active".to_string());
        }
        if input.gpu_thermal_pwrlevel > 0 {
            emergency_reasons.push(format!("gpu_thermal_pwrlevel={}", input.gpu_thermal_pwrlevel));
        }
        for dom in &unavailable_domains {
            emergency_reasons.push(format!("mandatory_sensor_unavailable:{}", dom));
        }
        if input.skin_valid && input.skin_c >= cfg.skin_critical_temp_c {
            emergency_reasons.push(format!(
                "skin_critical:{:.1}C>={:.1}C",
                input.skin_c, cfg.skin_critical_temp_c
            ));
        }
        if input.battery_valid && input.battery_c >= cfg.battery_critical_temp_c {
            emergency_reasons.push(format!(
                "battery_critical:{:.1}C>={:.1}C",
                input.battery_c, cfg.battery_critical_temp_c
            ));
        }

        // 4. Independent CPU/GPU temperature-only critical persistence (>= 3 polls AND >= 1500 ms).
        let cpu_crit_persisted = self.cpu.update_crit_persistence(
            input.cpu_valid,
            input.cpu_c,
            cfg.cpu_critical_temp_c,
            input.now_ms,
        );
        let gpu_crit_persisted = self.gpu.update_crit_persistence(
            input.gpu_valid,
            input.gpu_c,
            cfg.gpu_critical_temp_c,
            input.now_ms,
        );
        if cpu_crit_persisted {
            emergency_reasons.push(format!(
                "cpu_critical_persisted:{:.1}C>={:.1}C",
                input.cpu_c, cfg.cpu_critical_temp_c
            ));
        }
        if gpu_crit_persisted {
            emergency_reasons.push(format!(
                "gpu_critical_persisted:{:.1}C>={:.1}C",
                input.gpu_c, cfg.gpu_critical_temp_c
            ));
        }

        // 5. Emergency Brake entry / release dwell (>= 3 valid polls AND >= 3000 ms clear).
        let mut release_blockers = Vec::new();
        if !emergency_reasons.is_empty() {
            self.emergency_active = true;
            self.clear_polls = 0;
            self.clear_since_ms = None;
            release_blockers = emergency_reasons.clone();
        } else if self.emergency_active {
            // Every mandatory domain must be Fresh or Estimated (never Observing/Stale/Unavailable).
            for f in &freshness {
                if !matches!(
                    f.state,
                    SensorFreshnessState::Fresh | SensorFreshnessState::Estimated
                ) {
                    release_blockers.push(format!("freshness:{}:{:?}", f.domain, f.state));
                }
            }
            let cpu_rel = cfg.cpu_critical_temp_c - cfg.silicon_critical_hysteresis_c;
            let gpu_rel = cfg.gpu_critical_temp_c - cfg.silicon_critical_hysteresis_c;
            let skin_rel = cfg.skin_critical_temp_c - cfg.chassis_critical_hysteresis_c;
            let batt_rel = cfg.battery_critical_temp_c - cfg.chassis_critical_hysteresis_c;

            let check_rel = |tracker: &DomainTracker,
                             valid_now: bool,
                             cur_c: f64,
                             rel_c: f64,
                             blockers: &mut Vec<String>| {
                let effective_c = if valid_now {
                    Some(cur_c)
                } else {
                    tracker.last_value_c
                };
                match effective_c {
                    Some(v) if v <= rel_c => {}
                    Some(v) => blockers.push(format!("{}={:.1}C>{:.1}C", tracker.name, v, rel_c)),
                    None => blockers.push(format!("{}_no_valid_sample", tracker.name)),
                }
            };
            check_rel(
                &self.cpu,
                input.cpu_valid,
                input.cpu_c,
                cpu_rel,
                &mut release_blockers,
            );
            check_rel(
                &self.gpu,
                input.gpu_valid,
                input.gpu_c,
                gpu_rel,
                &mut release_blockers,
            );
            check_rel(
                &self.skin,
                input.skin_valid,
                input.skin_c,
                skin_rel,
                &mut release_blockers,
            );
            check_rel(
                &self.battery,
                input.battery_valid,
                input.battery_c,
                batt_rel,
                &mut release_blockers,
            );

            if release_blockers.is_empty() {
                match self.clear_since_ms {
                    None => {
                        self.clear_since_ms = Some(input.now_ms);
                        self.clear_polls = 1;
                    }
                    Some(_) => {
                        self.clear_polls = self.clear_polls.saturating_add(1);
                    }
                }
                let dwell_ms = self
                    .clear_since_ms
                    .map(|s| input.now_ms.saturating_sub(s))
                    .unwrap_or(0);
                if self.clear_polls >= RELEASE_DWELL_MIN_POLLS && dwell_ms >= RELEASE_DWELL_MIN_MS {
                    self.emergency_active = false;
                    self.clear_polls = 0;
                    self.clear_since_ms = None;
                } else {
                    release_blockers.push(format!(
                        "release_dwell:polls={}/{}:ms={}/{}",
                        self.clear_polls, RELEASE_DWELL_MIN_POLLS, dwell_ms, RELEASE_DWELL_MIN_MS
                    ));
                }
            } else {
                self.clear_polls = 0;
                self.clear_since_ms = None;
            }
        }

        // 6. Warning domains (diagnostic only; block optional D+ escalation; never reduce Condition C).
        let mut warning_domains = Vec::new();
        for (tracker, warn_c) in [
            (&self.cpu, cfg.cpu_warn_temp_c),
            (&self.gpu, cfg.gpu_warn_temp_c),
            (&self.skin, cfg.skin_warn_temp_c),
            (&self.battery, cfg.battery_warn_temp_c),
        ] {
            if let Some(v) = tracker.last_value_c {
                if v >= warn_c {
                    warning_domains.push(tracker.name.to_string());
                }
            }
        }

        let supervisor_state = if self.emergency_active {
            ThermalSupervisorState::EmergencyBrake
        } else if in_startup_grace {
            ThermalSupervisorState::Observing
        } else if !stale_domains.is_empty() {
            ThermalSupervisorState::StaleHold
        } else if !warning_domains.is_empty() {
            ThermalSupervisorState::Warning
        } else {
            ThermalSupervisorState::Normal
        };

        let optional_dplus_blocked = self.emergency_active
            || in_startup_grace
            || !stale_domains.is_empty()
            || !warning_domains.is_empty();
        let boost_escalation_frozen =
            self.emergency_active || in_startup_grace || !stale_domains.is_empty();

        SupervisorDecision {
            supervisor_state,
            startup_grace_active: in_startup_grace,
            emergency_brake_active: self.emergency_active,
            emergency_reasons,
            warning_domains,
            stale_domains,
            unavailable_domains,
            release_blockers,
            domain_freshness: freshness,
            optional_dplus_blocked,
            boost_escalation_frozen,
            unchanged_diagnostic_count,
        }
    }
}
