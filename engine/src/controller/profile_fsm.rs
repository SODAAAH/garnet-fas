use crate::types::{ActivationTier, ScreenState, SystemProfileMode};

pub const SCREEN_OFF_IDLE_MS: u64 = 10_000;
pub const APP_SWITCH_GRACE_MS: u64 = 20_000;
pub const ECO_BATTERY_PCT: u32 = 20;

#[derive(Debug, Clone)]
pub struct AutoProfileFsm {
    active_profile: SystemProfileMode,
    screen_off_since_ms: Option<u64>,
    game_lost_since_ms: Option<u64>,
}

impl Default for AutoProfileFsm {
    fn default() -> Self {
        Self {
            active_profile: SystemProfileMode::Balanced,
            screen_off_since_ms: None,
            game_lost_since_ms: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedProfileState {
    pub actuation_allowed: bool,
    pub active_profile: SystemProfileMode,
    pub release_micro_boosts: bool,
    pub coupled_gpu_eligible: bool,
}

impl AutoProfileFsm {
    pub fn active_profile(&self) -> SystemProfileMode {
        self.active_profile
    }

    #[allow(clippy::too_many_arguments)]
    pub fn evaluate(
        &mut self,
        now_ms: u64,
        tier: ActivationTier,
        mode: SystemProfileMode,
        disable_all_tweaks: bool,
        game_confirmed: bool,
        screen_state: ScreenState,
        battery_pct: Option<u32>,
        is_charging: bool,
        battery_saver: bool,
    ) -> ResolvedProfileState {
        // Master kill switch or MonitorOnly strictly blocks all new actuation
        if disable_all_tweaks || tier == ActivationTier::MonitorOnly {
            self.screen_off_since_ms = None;
            self.game_lost_since_ms = None;
            return ResolvedProfileState {
                actuation_allowed: false,
                active_profile: mode,
                release_micro_boosts: true,
                coupled_gpu_eligible: false,
            };
        }

        // SystemProfileMode::Disabled stops profile-specific actuation without mutating ActivationTier
        if mode == SystemProfileMode::Disabled {
            return ResolvedProfileState {
                actuation_allowed: false,
                active_profile: SystemProfileMode::Disabled,
                release_micro_boosts: true,
                coupled_gpu_eligible: false,
            };
        }

        // Manual modes in Controlled or Autonomous
        if mode != SystemProfileMode::Auto {
            self.active_profile = mode;
            self.screen_off_since_ms = None;
            self.game_lost_since_ms = None;
            let release_micro = screen_state == ScreenState::Off || !game_confirmed;
            return ResolvedProfileState {
                actuation_allowed: true,
                active_profile: mode,
                release_micro_boosts: release_micro,
                coupled_gpu_eligible: tier == ActivationTier::Autonomous
                    && mode == SystemProfileMode::Gaming
                    && game_confirmed
                    && screen_state == ScreenState::On,
            };
        }

        // Controlled tier NEVER runs automatic context-driven AutoProfileFsm transitions
        if tier != ActivationTier::Autonomous {
            return ResolvedProfileState {
                actuation_allowed: false,
                active_profile: SystemProfileMode::Auto,
                release_micro_boosts: true,
                coupled_gpu_eligible: false,
            };
        }

        // Autonomous + Auto context-driven FSM
        // 1. Authoritative ScreenState::Off -> Idle after >= 10_000 ms (NEVER on ScreenState::Unknown)
        if screen_state == ScreenState::Off {
            let since = *self.screen_off_since_ms.get_or_insert(now_ms);
            if now_ms.saturating_sub(since) >= SCREEN_OFF_IDLE_MS {
                self.active_profile = SystemProfileMode::Disabled; // Idle macro state
                return ResolvedProfileState {
                    actuation_allowed: true,
                    active_profile: SystemProfileMode::Disabled,
                    release_micro_boosts: true,
                    coupled_gpu_eligible: false,
                };
            }
        } else {
            self.screen_off_since_ms = None;
        }

        // 2. Eco override on battery saver or discharging <= 20%
        let low_batt = !is_charging && battery_pct.is_some_and(|p| p <= ECO_BATTERY_PCT);
        if battery_saver || low_batt {
            self.active_profile = SystemProfileMode::Eco;
            return ResolvedProfileState {
                actuation_allowed: true,
                active_profile: SystemProfileMode::Eco,
                release_micro_boosts: !game_confirmed || screen_state == ScreenState::Off,
                coupled_gpu_eligible: false,
            };
        }

        // 3. Confirmed foreground game -> Gaming; focus loss -> immediate micro release + 20s macro grace
        if game_confirmed && screen_state == ScreenState::On {
            self.game_lost_since_ms = None;
            self.active_profile = SystemProfileMode::Gaming;
            return ResolvedProfileState {
                actuation_allowed: true,
                active_profile: SystemProfileMode::Gaming,
                release_micro_boosts: false,
                coupled_gpu_eligible: true,
            };
        }

        if self.active_profile == SystemProfileMode::Gaming {
            let lost_at = *self.game_lost_since_ms.get_or_insert(now_ms);
            if now_ms.saturating_sub(lost_at) < APP_SWITCH_GRACE_MS {
                // Keep macro Gaming profile during 20s app-switch grace, release micro boosts immediately
                return ResolvedProfileState {
                    actuation_allowed: true,
                    active_profile: SystemProfileMode::Gaming,
                    release_micro_boosts: true,
                    coupled_gpu_eligible: false,
                };
            }
        }
        self.game_lost_since_ms = None;
        self.active_profile = SystemProfileMode::Balanced;
        ResolvedProfileState {
            actuation_allowed: true,
            active_profile: SystemProfileMode::Balanced,
            release_micro_boosts: true,
            coupled_gpu_eligible: false,
        }
    }
}
