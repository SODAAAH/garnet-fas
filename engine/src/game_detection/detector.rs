use crate::config::{GameProfileEntry, GamesConfig};
use crate::types::{AzState, CgroupMountInfo, CgroupVersion, ScreenState};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Parses `/proc/self/mountinfo` to discover cgroup v1 (`cpuset`, `cpu`) and cgroup v2 (`cgroup2`)
/// mount points and roots dynamically.
pub fn parse_mountinfo_cgroups(mountinfo: &str) -> CgroupMountInfo {
    let mut cpuset_mount: Option<String> = None;
    let mut cpu_mount: Option<String> = None;
    let mut unified_mount: Option<String> = None;
    let mut mount_root = String::from("/");
    let mut v1_root: Option<String> = None;
    let mut v2_root: Option<String> = None;

    for line in mountinfo.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let lfields: Vec<&str> = left.split_whitespace().collect();
        let rfields: Vec<&str> = right.split_whitespace().collect();
        if lfields.len() < 5 || rfields.is_empty() {
            continue;
        }
        let root = lfields[3];
        let mount_point = lfields[4];
        let fstype = rfields[0];
        let super_opts = rfields.get(2).copied().unwrap_or("");

        if fstype == "cgroup2" && unified_mount.is_none() {
            unified_mount = Some(mount_point.to_string());
            v2_root = Some(root.to_string());
        } else if fstype == "cgroup" {
            let opts: Vec<&str> = super_opts.split(',').collect();
            if opts.contains(&"cpuset") && cpuset_mount.is_none() {
                cpuset_mount = Some(mount_point.to_string());
                v1_root = Some(root.to_string());
            }
            if opts.contains(&"cpu") && cpu_mount.is_none() {
                cpu_mount = Some(mount_point.to_string());
            }
        }
    }

    let version = if unified_mount.is_some() && cpu_mount.is_none() {
        if let Some(r) = v2_root {
            mount_root = r;
        }
        CgroupVersion::V2
    } else if cpu_mount.is_some() || cpuset_mount.is_some() {
        if let Some(r) = v1_root {
            mount_root = r;
        }
        CgroupVersion::V1
    } else {
        CgroupVersion::Unknown
    };

    CgroupMountInfo {
        version,
        cpuset_mount,
        cpu_mount,
        unified_mount,
        mount_root,
        bg_cgroup_file: None,
    }
}

pub fn discover_cgroup_mounts() -> CgroupMountInfo {
    let raw = fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let mut info = parse_mountinfo_cgroups(&raw);
    info.bg_cgroup_file = discover_bg_cgroup_weight_file(&info);
    info
}

/// Resolves a process's relative cgroup path from `/proc/<pid>/cgroup` against discovered mounts.
pub fn resolve_process_cgroup_path(
    proc_cgroup_raw: &str,
    info: &CgroupMountInfo,
    controller: &str,
) -> Option<PathBuf> {
    for line in proc_cgroup_raw.lines() {
        let mut parts = line.splitn(3, ':');
        let (_id, ctrls, raw_rel) = (parts.next()?, parts.next()?, parts.next()?.trim());
        let matches_v2 = ctrls.is_empty() && info.unified_mount.is_some();
        let matches_v1 = ctrls.split(',').any(|c| c == controller);
        if matches_v1 || matches_v2 {
            let mount = if matches_v1 {
                match controller {
                    "cpuset" => info.cpuset_mount.as_deref()?,
                    "cpu" => info.cpu_mount.as_deref()?,
                    _ => return None,
                }
            } else {
                info.unified_mount.as_deref()?
            };
            let rel = raw_rel.strip_prefix(&info.mount_root).unwrap_or(raw_rel);
            let rel_trimmed = rel.trim_start_matches('/');
            return Some(if rel_trimmed.is_empty() {
                PathBuf::from(mount)
            } else {
                Path::new(mount).join(rel_trimmed)
            });
        }
    }
    None
}

fn discover_bg_cgroup_weight_file(info: &CgroupMountInfo) -> Option<String> {
    let candidates = [
        info.cpu_mount
            .as_deref()
            .map(|m| format!("{}/background/cpu.shares", m)),
        info.cpu_mount
            .as_deref()
            .map(|m| format!("{}/system-background/cpu.shares", m)),
        info.unified_mount
            .as_deref()
            .map(|m| format!("{}/background/cpu.weight", m)),
        info.unified_mount
            .as_deref()
            .map(|m| format!("{}/system-background/cpu.weight", m)),
    ];
    candidates
        .into_iter()
        .flatten()
        .find(|c| Path::new(c).exists())
}

/// Parses authoritative Android `dumpsys power` or `dumpsys display` output into `ScreenState`.
/// Never treats backlight brightness `0` as definitive screen-off proof.
pub fn parse_authoritative_screen_state(dumpsys_text: &str) -> ScreenState {
    for line in dumpsys_text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("mWakefulness=") {
            let val = rest.trim();
            if val.eq_ignore_ascii_case("Awake") || val.eq_ignore_ascii_case("Dreaming") {
                return ScreenState::On;
            }
            if val.eq_ignore_ascii_case("Asleep") || val.eq_ignore_ascii_case("Dozing") {
                return ScreenState::Off;
            }
        }
        if let Some(idx) = t.find("Display Power: state=") {
            let val = t[idx + "Display Power: state=".len()..]
                .split_whitespace()
                .next()
                .unwrap_or("");
            if val.eq_ignore_ascii_case("ON") {
                return ScreenState::On;
            }
            if val.eq_ignore_ascii_case("OFF") || val.eq_ignore_ascii_case("DOZE") {
                return ScreenState::Off;
            }
        }
        if let Some(rest) = t.strip_prefix("mScreenState=") {
            let val = rest.trim();
            if val.eq_ignore_ascii_case("ON") {
                return ScreenState::On;
            }
            if val.eq_ignore_ascii_case("OFF") || val.eq_ignore_ascii_case("DOZE") {
                return ScreenState::Off;
            }
        }
        if let Some(rest) = t.strip_prefix("mState=") {
            let val = rest.trim();
            if val.eq_ignore_ascii_case("ON") {
                return ScreenState::On;
            }
            if val.eq_ignore_ascii_case("OFF") || val.eq_ignore_ascii_case("DOZE") {
                return ScreenState::Off;
            }
        }
    }
    ScreenState::Unknown
}

/// Authoritative screen-state detector with caching and secondary backlight-hint transition trigger.
#[derive(Debug, Default)]
pub struct DisplayStateMonitor {
    cached_state: ScreenState,
    last_query_ms: u64,
    last_backlight_hint: Option<u32>,
}

impl DisplayStateMonitor {
    pub fn query(&mut self, now_ms: u64) -> ScreenState {
        let hint = read_backlight_hint();
        let hint_changed = hint != self.last_backlight_hint;
        self.last_backlight_hint = hint;

        let due = self.last_query_ms == 0
            || hint_changed
            || now_ms.saturating_sub(self.last_query_ms) >= 5_000;
        if due {
            self.last_query_ms = now_ms;
            self.cached_state = query_authoritative_screen_state();
        }
        self.cached_state
    }
}

/// Low-cadence cached reader for Android Battery Saver (`settings get global low_power`),
/// polling at most every `10_000 ms` and failing closed to `false` on error.
#[derive(Debug, Default)]
pub struct BatterySaverMonitor {
    cached_active: bool,
    last_query_ms: Option<u64>,
}

impl BatterySaverMonitor {
    pub const POLL_INTERVAL_MS: u64 = 10_000;

    pub fn parse_low_power_output(raw: &str) -> bool {
        raw.trim() == "1"
    }

    pub fn query_with_fn<F>(&mut self, now_ms: u64, mut fetch: F) -> bool
    where
        F: FnMut() -> Option<String>,
    {
        let due = self
            .last_query_ms
            .is_none_or(|prev| now_ms.saturating_sub(prev) >= Self::POLL_INTERVAL_MS);
        if due {
            self.last_query_ms = Some(now_ms);
            self.cached_active = fetch()
                .map(|s| Self::parse_low_power_output(&s))
                .unwrap_or(false);
        }
        self.cached_active
    }

    pub fn query(&mut self, now_ms: u64) -> bool {
        self.query_with_fn(now_ms, || {
            Command::new("settings")
                .args(["get", "global", "low_power"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        })
    }
}

fn read_backlight_hint() -> Option<u32> {
    for p in [
        "/sys/class/backlight/panel0-backlight/brightness",
        "/sys/class/leds/lcd-backlight/brightness",
    ] {
        if let Ok(raw) = fs::read_to_string(p) {
            if let Ok(v) = raw.trim().parse::<u32>() {
                return Some(v);
            }
        }
    }
    None
}

fn query_authoritative_screen_state() -> ScreenState {
    if let Ok(out) = Command::new("dumpsys").arg("power").output() {
        if out.status.success() {
            let s = parse_authoritative_screen_state(&String::from_utf8_lossy(&out.stdout));
            if s != ScreenState::Unknown {
                return s;
            }
        }
    }
    if let Ok(out) = Command::new("dumpsys").arg("display").output() {
        if out.status.success() {
            return parse_authoritative_screen_state(&String::from_utf8_lossy(&out.stdout));
        }
    }
    ScreenState::Unknown
}

#[derive(Debug, Clone)]
pub struct DetectedGame {
    pub package: String,
    pub pid: u32,
    pub profile_entry: GameProfileEntry,
}

pub fn detect_active_game(
    games: &GamesConfig,
    azenith: &AzState,
    fallback_poll: bool,
) -> Option<DetectedGame> {
    detect_active_game_with_az_dir(games, azenith, fallback_poll, "/data/adb/.config/AZenith")
}

pub fn detect_active_game_with_az_dir(
    games: &GamesConfig,
    azenith: &AzState,
    fallback_poll: bool,
    az_config_dir: &str,
) -> Option<DetectedGame> {
    // 1. Prefer verified AZenith gameinfo when available (zero extra polling overhead)
    if let (Some(pkg), Some(pid)) = (&azenith.active_game_pkg, azenith.active_game_pid) {
        if let Some(entry) = games.games.iter().find(|g| g.enabled && g.package == *pkg) {
            if is_pid_alive(pid) {
                return Some(DetectedGame {
                    package: pkg.clone(),
                    pid,
                    profile_entry: entry.clone(),
                });
            }
        }
    }

    if !fallback_poll {
        return None;
    }

    // 2. Fallback: read AZenith app_status focused_app from configured az_config_dir if present
    let status_path = format!("{}/app_status", az_config_dir.trim_end_matches('/'));
    if let Ok(app_status) = fs::read_to_string(&status_path) {
        for line in app_status.lines() {
            if let Some(rest) = line.strip_prefix("focused_app ") {
                let mut parts = rest.split_whitespace();
                if let (Some(pkg), Some(pid_s)) = (parts.next(), parts.next()) {
                    if let Ok(pid) = pid_s.parse::<u32>() {
                        if let Some(entry) =
                            games.games.iter().find(|g| g.enabled && g.package == pkg)
                        {
                            if is_pid_alive(pid) {
                                return Some(DetectedGame {
                                    package: pkg.to_string(),
                                    pid,
                                    profile_entry: entry.clone(),
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    // 3. Passive zero-IPC probe via discovered cgroup top-app (`cgroup.procs` or legacy `tasks`)
    let cg_info = discover_cgroup_mounts();
    let mut cgroup_candidates: Vec<PathBuf> = Vec::new();
    if let Some(ref m) = cg_info.cpuset_mount {
        cgroup_candidates.push(Path::new(m).join("top-app/cgroup.procs"));
        cgroup_candidates.push(Path::new(m).join("top-app/tasks"));
    }
    if let Some(ref m) = cg_info.unified_mount {
        cgroup_candidates.push(Path::new(m).join("top-app/cgroup.procs"));
    }
    cgroup_candidates.push(PathBuf::from("/dev/cpuset/top-app/cgroup.procs"));
    for cand in cgroup_candidates {
        if cand.exists() {
            if let Some(detected) = detect_from_top_app_cgroup(games, &cand, Path::new("/proc")) {
                return Some(detected);
            }
        }
    }

    // 4. Direct lightweight dumpsys check only when AZenith is unavailable/stopped
    if !azenith.running {
        if let Some(focused_pkg) = query_focused_window_package() {
            if let Some(entry) = games
                .games
                .iter()
                .find(|g| g.enabled && g.package == focused_pkg)
            {
                if let Some(pid) = pidof_package(&focused_pkg) {
                    return Some(DetectedGame {
                        package: focused_pkg,
                        pid,
                        profile_entry: entry.clone(),
                    });
                }
            }
        }
    }

    None
}

/// Passive foreground game detector backed by `/dev/cpuset/top-app/cgroup.procs`,
/// avoiding `dumpsys window displays` WindowManagerGlobalLock binder contention.
pub fn detect_from_top_app_cgroup(
    games: &GamesConfig,
    cgroup_procs_path: &Path,
    proc_root: &Path,
) -> Option<DetectedGame> {
    let raw_procs = fs::read_to_string(cgroup_procs_path).ok()?;
    let mut best_subproc: Option<DetectedGame> = None;

    for line in raw_procs.lines() {
        let Ok(pid) = line.trim().parse::<u32>() else {
            continue;
        };
        let pid_dir = proc_root.join(pid.to_string());
        if let Ok(adj_raw) = fs::read_to_string(pid_dir.join("oom_score_adj")) {
            if let Ok(adj) = adj_raw.trim().parse::<i32>() {
                if adj > 0 {
                    continue;
                }
            }
        }
        let Ok(cmd_bytes) = fs::read(pid_dir.join("cmdline")) else {
            continue;
        };
        let cmd = String::from_utf8_lossy(&cmd_bytes);
        let argv0 = cmd.split('\0').next().unwrap_or("").trim();
        if argv0.is_empty() {
            continue;
        }
        let base_pkg = argv0.split(':').next().unwrap_or("").trim();
        let Some(entry) = games
            .games
            .iter()
            .find(|g| g.enabled && g.package == base_pkg)
        else {
            continue;
        };
        let detected = DetectedGame {
            package: base_pkg.to_string(),
            pid,
            profile_entry: entry.clone(),
        };
        // Prefer the main package process (without `:subprocess`) over auxiliary processes
        if argv0 == base_pkg {
            return Some(detected);
        }
        if best_subproc.is_none() {
            best_subproc = Some(detected);
        }
    }

    best_subproc
}

pub fn parse_dumpsys_focus_output(text: &str) -> Option<String> {
    for line in text.lines() {
        if line.contains("mCurrentFocus=")
            || line.contains("mFocusedApp=")
            || line.contains("mResumedActivity")
            || line.contains("topResumedActivity")
        {
            for token in line.split_whitespace() {
                if let Some(slash_idx) = token.find('/') {
                    let candidate = token[..slash_idx].trim_start_matches('{').trim();
                    if candidate.contains('.') && !candidate.contains(':') {
                        return Some(candidate.to_string());
                    }
                }
            }
        }
    }
    None
}

fn is_pid_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{}", pid)).exists()
}

fn pidof_package(pkg: &str) -> Option<u32> {
    let out = Command::new("pidof").arg(pkg).output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<u32>().ok())
}

fn query_focused_window_package() -> Option<String> {
    if let Ok(out) = Command::new("dumpsys")
        .args(["activity", "activities"])
        .output()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        if let Some(pkg) = parse_dumpsys_focus_output(&text) {
            return Some(pkg);
        }
    }
    let out = Command::new("dumpsys")
        .args(["window", "displays"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    parse_dumpsys_focus_output(&text)
}
