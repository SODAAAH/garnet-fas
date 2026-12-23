use crate::types::SessionRecordingMode;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const DEFAULT_INTERACTION_STALE_MS: u64 = 10_000;
pub const DEFAULT_QUALIFY_DURATION_MS: u64 = 15_000;
pub const DEFAULT_QUALIFY_MIN_ADVANCES: u32 = 2;
pub const DEFAULT_CANDIDATE_TIMEOUT_MS: u64 = 45_000;
pub const DEFAULT_AUTO_INACTIVITY_GRACE_MS: u64 = 15_000;
pub const DEFAULT_MANUAL_BG_GRACE_MS: u64 = 5_000;
pub const DEFAULT_RECOVERY_WINDOW_MS: u64 = 120_000;
pub const DEFAULT_PREROLL_MAX_ROWS: usize = 30;
pub const DEFAULT_PREROLL_MAX_BYTES: usize = 64 * 1024;
pub const POWER_POLL_INTERVAL_MS: u64 = 2_000;
pub const WINDOW_POLL_INTERVAL_MS: u64 = 4_000;
pub const DEFAULT_COMMAND_TIMEOUT_MS: u64 = 2_000;
pub const DEFAULT_OBSERVER_JOIN_TIMEOUT_MS: u64 = 3_000;
pub const MAX_DUMPSYS_OUTPUT_BYTES: usize = 256 * 1024;

/// Runs a subprocess with a hard execution timeout, shutdown cancellation, bounded stdout
/// capture, and owned process-group/tree termination so grandchildren inheriting stdout can
/// never cause an indefinite reader-thread hang.
///
/// - Unix (Linux/Android): spawns child in its own private process group (`process_group(0)`),
///   reads stdout inline with `O_NONBLOCK` (ZERO reader thread), kills `-pgid` with `SIGKILL` on
///   timeout/stop, reaps the direct child, and caps trailing drain to `50 ms`.
/// - Windows (host tests): kills the owned child tree via `taskkill /T /F /PID` + `child.kill()`
///   + `child.wait()`, and bounds reader wait via `mpsc::sync_channel::recv_timeout(250 ms)`.
pub fn run_command_bounded(
    program: &str,
    args: &[&str],
    timeout: Duration,
    max_bytes: usize,
    stop: &AtomicBool,
) -> Result<String, &'static str> {
    if stop.load(Ordering::Relaxed) {
        return Err("stopped");
    }
    #[cfg(unix)]
    {
        run_command_bounded_unix(program, args, timeout, max_bytes, stop)
    }
    #[cfg(not(unix))]
    {
        run_command_bounded_non_unix(program, args, timeout, max_bytes, stop)
    }
}

/// Platform-independent nonblocking flag configuration helper (unit-testable on all hosts).
/// Checks both `F_GETFL` and `F_SETFL` return codes strictly and preserves existing flags.
pub fn configure_nonblocking_with<G, S>(
    nonblock_bit: i32,
    mut get_flags: G,
    mut set_flags: S,
) -> Result<(), &'static str>
where
    G: FnMut() -> i32,
    S: FnMut(i32) -> i32,
{
    let flags = get_flags();
    if flags < 0 {
        return Err("fcntl_getfl_failed");
    }
    let next = flags | nonblock_bit;
    if set_flags(next) < 0 {
        return Err("fcntl_setfl_failed");
    }
    Ok(())
}

/// Platform-independent exit/group-cleanup state machine used by `run_command_bounded_unix()`.
/// Guarantees:
/// 1. Group cleanup (`kill_group`) executes strictly BEFORE `reap` (while the leader zombie
///    keeps its PID/PGID pinned against kernel reuse).
/// 2. Direct child is reaped EXACTLY ONCE.
/// 3. If `setup_nonblock` fails, ZERO reads are performed; group is killed and child reaped.
pub fn run_bounded_unix_loop<NB, DR, PW, KG, KC, RP>(
    timeout: Duration,
    stop: &AtomicBool,
    mut setup_nonblock: NB,
    mut drain: DR,
    mut poll_wait_nowait: PW,
    mut kill_group: KG,
    mut kill_child: KC,
    mut reap_child_success: RP,
) -> Result<(), &'static str>
where
    NB: FnMut() -> Result<(), &'static str>,
    DR: FnMut(),
    PW: FnMut() -> Result<bool, ()>,
    KG: FnMut(),
    KC: FnMut(),
    RP: FnMut() -> Result<bool, ()>,
{
    if let Err(code) = setup_nonblock() {
        // Fail closed immediately: never perform blocking reads.
        kill_group();
        kill_child();
        let _ = reap_child_success();
        return Err(code);
    }

    let start = Instant::now();
    loop {
        drain();
        if stop.load(Ordering::Relaxed) {
            kill_group();
            kill_child();
            let _ = reap_child_success();
            return Err("stopped");
        }
        match poll_wait_nowait() {
            Ok(true) => {
                // Direct child has exited but remains UNREAPED (WNOWAIT), so its PGID cannot
                // have been recycled. Drain trailing buffered bytes, terminate any remaining
                // owned descendants in the private group, then reap the leader exactly once.
                drain();
                kill_group();
                return match reap_child_success() {
                    Ok(true) => Ok(()),
                    Ok(false) => Err("nonzero_exit"),
                    Err(()) => Err("wait_failed"),
                };
            }
            Ok(false) => {
                if start.elapsed() >= timeout {
                    kill_group();
                    kill_child();
                    let _ = reap_child_success();
                    return Err("timeout");
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(()) => {
                kill_group();
                kill_child();
                let _ = reap_child_success();
                return Err("wait_failed");
            }
        }
    }
}

#[cfg(unix)]
fn set_nonblocking_fd(fd: std::os::unix::io::RawFd) -> Result<(), &'static str> {
    extern "C" {
        fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    }
    const F_GETFL: i32 = 3;
    const F_SETFL: i32 = 4;
    const O_NONBLOCK: i32 = 0o4000;
    configure_nonblocking_with(
        O_NONBLOCK,
        || unsafe { fcntl(fd, F_GETFL) },
        |next| unsafe { fcntl(fd, F_SETFL, next) },
    )
}

#[cfg(unix)]
fn poll_child_exited_nowait(pid: u32) -> Result<bool, ()> {
    if pid == 0 || pid > i32::MAX as u32 {
        return Err(());
    }
    // Linux/Android LP64 siginfo_t layout: 128 bytes total, 8-byte aligned, si_pid at offset 16.
    #[repr(C, align(8))]
    struct SigInfo {
        si_signo: i32,
        si_errno: i32,
        si_code: i32,
        _pad: i32,
        si_pid: i32,
        _rest: [u8; 108],
    }
    const _: () = assert!(std::mem::size_of::<SigInfo>() == 128);
    const _: () = assert!(std::mem::align_of::<SigInfo>() == 8);
    const _: () = assert!(std::mem::offset_of!(SigInfo, si_signo) == 0);
    const _: () = assert!(std::mem::offset_of!(SigInfo, si_errno) == 4);
    const _: () = assert!(std::mem::offset_of!(SigInfo, si_code) == 8);
    const _: () = assert!(std::mem::offset_of!(SigInfo, si_pid) == 16);
    extern "C" {
        fn waitid(idtype: i32, id: u32, infop: *mut SigInfo, options: i32) -> i32;
    }
    const P_PID: i32 = 1;
    const WNOHANG: i32 = 1;
    const WEXITED: i32 = 4;
    const WNOWAIT: i32 = 0x0100_0000;
    const EINTR: i32 = 4;

    let mut info = unsafe { std::mem::zeroed::<SigInfo>() };
    let rc = unsafe { waitid(P_PID, pid, &mut info, WEXITED | WNOHANG | WNOWAIT) };
    if rc == 0 {
        return Ok(info.si_pid == pid as i32);
    }
    if std::io::Error::last_os_error().raw_os_error() == Some(EINTR) {
        return Ok(false);
    }
    Err(())
}

#[cfg(unix)]
fn kill_owned_process_group(pgid: u32) {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const SIGKILL: i32 = 9;
    if pgid > 0 && pgid <= i32::MAX as u32 {
        unsafe {
            let _ = kill(-(pgid as i32), SIGKILL);
        }
    }
}

#[cfg(unix)]
fn kill_owned_pid(pid: u32) {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const SIGKILL: i32 = 9;
    if pid > 0 && pid <= i32::MAX as u32 {
        unsafe {
            let _ = kill(pid as i32, SIGKILL);
        }
    }
}

#[cfg(unix)]
fn drain_nonblocking(
    out: &mut std::process::ChildStdout,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) {
    let mut tmp = [0u8; 4096];
    for _ in 0..64 {
        match out.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                if buf.len() < max_bytes {
                    let take = (max_bytes - buf.len()).min(n);
                    buf.extend_from_slice(&tmp[..take]);
                }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(_) => break,
        }
    }
}

#[cfg(unix)]
fn run_command_bounded_unix(
    program: &str,
    args: &[&str],
    timeout: Duration,
    max_bytes: usize,
    stop: &AtomicBool,
) -> Result<String, &'static str> {
    use std::os::unix::io::AsRawFd;
    use std::os::unix::process::CommandExt;

    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|_| "spawn_failed")?;
    let pgid = child.id();
    let mut stdout = child.stdout.take();
    let stdout_fd = stdout.as_ref().map(|out| out.as_raw_fd());
    let mut buf = Vec::with_capacity(max_bytes.min(8192));

    let exit_res = run_bounded_unix_loop(
        timeout,
        stop,
        || match stdout_fd {
            Some(fd) => set_nonblocking_fd(fd),
            None => Err("stdout_missing"),
        },
        || {
            if let Some(ref mut out) = stdout {
                drain_nonblocking(out, &mut buf, max_bytes);
            }
        },
        || poll_child_exited_nowait(pgid),
        || kill_owned_process_group(pgid),
        || kill_owned_pid(pgid),
        || child.wait().map(|s| s.success()).map_err(|_| ()),
    );
    drop(stdout);
    exit_res.map(|()| String::from_utf8_lossy(&buf).into_owned())
}

#[cfg(not(unix))]
fn terminate_child_tree(pid: u32) {
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = pid;
}

#[cfg(not(unix))]
fn run_command_bounded_non_unix(
    program: &str,
    args: &[&str],
    timeout: Duration,
    max_bytes: usize,
    stop: &AtomicBool,
) -> Result<String, &'static str> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "spawn_failed")?;
    let pid = child.id();
    let stdout = child.stdout.take();
    let (done_tx, done_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(1);
    let reader_handle = stdout.map(|mut out| {
        thread::spawn(move || {
            let mut buf = Vec::with_capacity(max_bytes.min(8192));
            let mut tmp = [0u8; 4096];
            loop {
                match out.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => {
                        if buf.len() < max_bytes {
                            let take = (max_bytes - buf.len()).min(n);
                            buf.extend_from_slice(&tmp[..take]);
                        }
                    }
                    Err(_) => break,
                }
            }
            let _ = done_tx.try_send(buf);
        })
    });

    let start = Instant::now();
    let exit_res = loop {
        if stop.load(Ordering::Relaxed) {
            terminate_child_tree(pid);
            let _ = child.kill();
            let _ = child.wait();
            break Err("stopped");
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    break Ok(());
                } else {
                    break Err("nonzero_exit");
                }
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    terminate_child_tree(pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err("timeout");
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                terminate_child_tree(pid);
                let _ = child.kill();
                let _ = child.wait();
                break Err("wait_failed");
            }
        }
    };

    // Bounded reader wait: after tree termination pipe handles close promptly.
    // Never join unconditionally if a detached descendant survived outside our control.
    let bytes = if let Some(h) = reader_handle {
        match done_rx.recv_timeout(Duration::from_millis(250)) {
            Ok(data) => {
                let _ = h.join();
                data
            }
            Err(_) => Vec::new(),
        }
    } else {
        Vec::new()
    };
    exit_res.map(|()| String::from_utf8_lossy(&bytes).into_owned())
}

/// Snapshot produced by the non-blocking background interaction/focus observer.
/// Tracks ONLY timestamp/state metadata — never coordinates, keycodes, text, or screenshots.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractionSnapshot {
    pub observed_at_mono_ms: u64,
    pub power_observed_at_mono_ms: u64,
    pub window_observed_at_mono_ms: u64,
    /// Preferred Android `dumpsys power` field: `lastUserActivityTime` (uptimeMillis).
    /// Deliberately excludes `mLastUserActivityTime(excludingAttention)` which bumped on
    /// power-button screen lock during real-device testing on `garnet` Android 16.
    pub last_user_activity_ms: Option<u64>,
    pub wakefulness_awake: Option<bool>,
    pub keyguard_showing: Option<bool>,
    pub focused_pkg: Option<String>,
    pub focused_window: Option<String>,
    /// Incremented whenever `last_user_activity_ms` regresses so the FSM invalidates
    /// its previous baseline cleanly and recovers automatically once fresh advancing
    /// timestamps arrive (never latches permanently).
    #[serde(default)]
    pub clock_reset_epoch: u64,
    pub clock_reset_detected: bool,
    #[serde(default)]
    pub last_error: Option<String>,
}

impl InteractionSnapshot {
    pub fn is_power_fresh(&self, now_mono_ms: u64, stale_ms: u64) -> bool {
        self.power_observed_at_mono_ms > 0
            && now_mono_ms.saturating_sub(self.power_observed_at_mono_ms) <= stale_ms
    }

    pub fn is_window_fresh(&self, now_mono_ms: u64, stale_ms: u64) -> bool {
        self.window_observed_at_mono_ms > 0
            && now_mono_ms.saturating_sub(self.window_observed_at_mono_ms) <= stale_ms
    }
}

/// Parses `lastUserActivityTime=<ms>` and `mWakefulness=<state>` from `dumpsys power`.
/// Never falls back to `mLastUserActivityTime(excludingAttention)` (known lock-bump quirk).
pub fn parse_dumpsys_power_activity(raw: &str) -> (Option<u64>, Option<bool>) {
    let mut last_ua: Option<u64> = None;
    let mut awake: Option<bool> = None;
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("lastUserActivityTime=") {
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(v) = digits.parse::<u64>() {
                last_ua = Some(v);
            }
        } else if let Some(rest) = trimmed.strip_prefix("mWakefulness=") {
            if rest.starts_with("Awake") {
                awake = Some(true);
            } else if rest.starts_with("Dozing")
                || rest.starts_with("Asleep")
                || rest.starts_with("Dreaming")
            {
                awake = Some(false);
            }
        }
    }
    (last_ua, awake)
}

/// Parses `showing=(true|false)` from `dumpsys window policy`.
pub fn parse_dumpsys_window_keyguard(raw: &str) -> Option<bool> {
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("showing=") {
            if rest.starts_with("true") {
                return Some(true);
            }
            if rest.starts_with("false") {
                return Some(false);
            }
        }
    }
    None
}

/// Parses `mCurrentFocus=Window{... <window>}` from `dumpsys window displays`.
/// Returns `(focused_pkg, focused_window)` where `focused_pkg` is `None` for system overlays
/// such as `NotificationShade`, `StatusBar`, or bare window names without a package prefix.
pub fn parse_dumpsys_current_focus(raw: &str) -> (Option<String>, Option<String>) {
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(idx) = trimmed.find("mCurrentFocus=Window{") {
            let inner = &trimmed[idx + "mCurrentFocus=Window{".len()..];
            let end = inner.find('}').unwrap_or(inner.len());
            let body = inner[..end].trim();
            if body.eq_ignore_ascii_case("null") || body.is_empty() {
                return (None, None);
            }
            let Some(win) = body.split_whitespace().last() else {
                return (None, None);
            };
            let pkg = win
                .split('/')
                .next()
                .filter(|p| p.contains('.') && !p.contains(':'))
                .map(|p| p.to_string());
            return (pkg, Some(win.to_string()));
        }
    }
    (None, None)
}

/// Non-blocking background worker polling `dumpsys power` and `dumpsys window` off the
/// latency-sensitive control loop thread with hard subprocess timeouts and bounded shutdown.
pub struct InteractionObserver {
    snapshot: Arc<Mutex<InteractionSnapshot>>,
    shutdown: Arc<AtomicBool>,
    done: Arc<(Mutex<bool>, Condvar)>,
    handle: Option<thread::JoinHandle<()>>,
}

pub type ObserverCommandRunner =
    Box<dyn Fn(&str, &[&str], &AtomicBool) -> Result<String, &'static str> + Send + 'static>;

impl InteractionObserver {
    pub fn spawn() -> Self {
        let timeout = Duration::from_millis(DEFAULT_COMMAND_TIMEOUT_MS);
        Self::spawn_with_runner(
            Box::new(move |prog, args, stop| {
                run_command_bounded(prog, args, timeout, MAX_DUMPSYS_OUTPUT_BYTES, stop)
            }),
            Duration::from_millis(POWER_POLL_INTERVAL_MS),
            Duration::from_millis(WINDOW_POLL_INTERVAL_MS),
        )
    }

    pub fn spawn_with_runner(
        runner: ObserverCommandRunner,
        power_interval: Duration,
        window_interval: Duration,
    ) -> Self {
        let snapshot = Arc::new(Mutex::new(InteractionSnapshot::default()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        let snap_bg = Arc::clone(&snapshot);
        let stop_bg = Arc::clone(&shutdown);
        let done_bg = Arc::clone(&done);
        let handle = thread::Builder::new()
            .name("garnet-interact-obs".to_string())
            .spawn(move || {
                let mut last_window_ms: u64 = 0;
                let mut prev_ua: Option<u64> = None;
                let mut reset_epoch: u64 = 0;
                while !stop_bg.load(Ordering::Relaxed) {
                    let now = crate::monotonic_ms();
                    match runner("dumpsys", &["power"], &stop_bg) {
                        Ok(txt) => {
                            let (ua, awake) = parse_dumpsys_power_activity(&txt);
                            let regressed = matches!((prev_ua, ua), (Some(p), Some(c)) if c < p);
                            if regressed {
                                reset_epoch = reset_epoch.saturating_add(1);
                            }
                            if ua.is_some() {
                                prev_ua = ua;
                            }
                            if let Ok(mut g) = snap_bg.lock() {
                                g.observed_at_mono_ms = now;
                                g.power_observed_at_mono_ms = now;
                                g.last_user_activity_ms = ua;
                                g.wakefulness_awake = awake;
                                g.clock_reset_epoch = reset_epoch;
                                g.clock_reset_detected = regressed;
                                g.last_error = None;
                            }
                        }
                        Err(reason) => {
                            if let Ok(mut g) = snap_bg.lock() {
                                // Mark power reading stale/unavailable on observer failure.
                                g.power_observed_at_mono_ms = 0;
                                g.last_user_activity_ms = None;
                                g.wakefulness_awake = None;
                                g.last_error = Some(reason.to_string());
                            }
                        }
                    }

                    if stop_bg.load(Ordering::Relaxed) {
                        break;
                    }

                    if last_window_ms == 0
                        || now.saturating_sub(last_window_ms) >= window_interval.as_millis() as u64
                    {
                        last_window_ms = now;
                        let kg_res = runner("dumpsys", &["window", "policy"], &stop_bg);
                        let disp_res = if stop_bg.load(Ordering::Relaxed) {
                            Err("stopped")
                        } else {
                            runner("dumpsys", &["window", "displays"], &stop_bg)
                        };
                        if let Ok(mut g) = snap_bg.lock() {
                            if kg_res.is_ok() && disp_res.is_ok() {
                                let kg = kg_res
                                    .ok()
                                    .and_then(|s| parse_dumpsys_window_keyguard(&s));
                                let (foc_pkg, foc_win) = disp_res
                                    .ok()
                                    .map(|s| parse_dumpsys_current_focus(&s))
                                    .unwrap_or((None, None));
                                g.observed_at_mono_ms = now;
                                g.window_observed_at_mono_ms = now;
                                g.keyguard_showing = kg;
                                g.focused_pkg = foc_pkg;
                                g.focused_window = foc_win;
                            } else {
                                g.window_observed_at_mono_ms = 0;
                                g.keyguard_showing = None;
                                g.focused_pkg = None;
                                g.focused_window = None;
                                g.last_error = kg_res
                                    .err()
                                    .or(disp_res.err())
                                    .map(|s| s.to_string());
                            }
                        }
                    }

                    let slice = Duration::from_millis(50);
                    let mut slept = Duration::ZERO;
                    while slept < power_interval && !stop_bg.load(Ordering::Relaxed) {
                        let rem = power_interval.saturating_sub(slept).min(slice);
                        thread::sleep(rem);
                        slept = slept.saturating_add(rem);
                    }
                }
                let (lock, cv) = &*done_bg;
                if let Ok(mut finished) = lock.lock() {
                    *finished = true;
                    cv.notify_all();
                }
            })
            .ok();
        Self {
            snapshot,
            shutdown,
            done,
            handle,
        }
    }

    /// Requests cooperative stop and interrupts any in-flight bounded subprocess.
    pub fn signal_stop(&self) {
        self.shutdown.store(true, Ordering::Relaxed);
    }

    /// Non-blocking snapshot read; returns cached previous state if lock is contended.
    pub fn try_read(&self) -> Option<InteractionSnapshot> {
        self.snapshot.try_lock().ok().map(|g| g.clone())
    }

    /// Signals stop and waits up to `timeout` for the worker thread to exit cleanly.
    /// Returns `true` if joined within timeout, `false` if bounded wait expired.
    pub fn join_bounded(mut self, timeout: Duration) -> bool {
        self.shutdown.store(true, Ordering::Relaxed);
        self.wait_and_join(timeout)
    }

    fn wait_and_join(&mut self, timeout: Duration) -> bool {
        let Some(h) = self.handle.take() else {
            return true;
        };
        let (lock, cv) = &*self.done;
        let finished = if let Ok(guard) = lock.lock() {
            if *guard {
                true
            } else {
                cv.wait_timeout_while(guard, timeout, |done| !*done)
                    .map(|(g, _)| *g)
                    .unwrap_or(false)
            }
        } else {
            false
        };
        if finished {
            let _ = h.join();
            true
        } else {
            // Do not block daemon shutdown forever if an external test hook stalled.
            false
        }
    }
}

impl Drop for InteractionObserver {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        let _ = self.wait_and_join(Duration::from_millis(DEFAULT_OBSERVER_JOIN_TIMEOUT_MS));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum QualificationState {
    #[default]
    NoGame,
    Candidate,
    QualifiedActive,
    TemporarilyInactive,
    Finalized,
    Discarded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualificationSource {
    UserDeclaredMatch,
    AutoActiveGameUse,
    LegacyUnverified,
}

impl QualificationSource {
    pub fn wire(self) -> &'static str {
        match self {
            Self::UserDeclaredMatch => "user_declared_match",
            Self::AutoActiveGameUse => "active_game_use_auto",
            Self::LegacyUnverified => "legacy_unverified",
        }
    }
}

#[derive(Debug, Clone)]
pub struct QualificationConfig {
    pub stale_ms: u64,
    pub qualify_duration_ms: u64,
    pub qualify_min_advances: u32,
    pub candidate_timeout_ms: u64,
    pub auto_inactivity_grace_ms: u64,
    pub manual_bg_grace_ms: u64,
    pub recovery_window_ms: u64,
    pub preroll_max_rows: usize,
    pub preroll_max_bytes: usize,
}

impl Default for QualificationConfig {
    fn default() -> Self {
        Self {
            stale_ms: DEFAULT_INTERACTION_STALE_MS,
            qualify_duration_ms: DEFAULT_QUALIFY_DURATION_MS,
            qualify_min_advances: DEFAULT_QUALIFY_MIN_ADVANCES,
            candidate_timeout_ms: DEFAULT_CANDIDATE_TIMEOUT_MS,
            auto_inactivity_grace_ms: DEFAULT_AUTO_INACTIVITY_GRACE_MS,
            manual_bg_grace_ms: DEFAULT_MANUAL_BG_GRACE_MS,
            recovery_window_ms: DEFAULT_RECOVERY_WINDOW_MS,
            preroll_max_rows: DEFAULT_PREROLL_MAX_ROWS,
            preroll_max_bytes: DEFAULT_PREROLL_MAX_BYTES,
        }
    }
}

#[derive(Debug, Clone)]
pub struct QualificationInput<'a> {
    pub now_mono_ms: u64,
    pub recording_enabled: bool,
    pub mode: SessionRecordingMode,
    pub game_pkg: Option<&'a str>,
    pub game_display_name: Option<&'a str>,
    pub game_pid_verified: bool,
    pub rendering_measured: bool,
    pub frame_sample_count: usize,
    pub cpu_runtime_delta_ticks: u64,
    pub interaction: Option<&'a InteractionSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QualificationAction {
    None,
    BufferCandidate,
    DiscardCandidate { reason: &'static str },
    StartAutoSession { package: String, display_name: String },
    RecordActive,
    PauseInactive { reason: &'static str },
    ResumeActive,
    Finalize { reason: &'static str },
}

/// Pure, bounded RAM pre-roll buffer for unqualified automatic candidates.
/// Never touches disk.
#[derive(Debug)]
pub struct CandidatePreRoll<T> {
    items: VecDeque<(T, usize)>,
    total_bytes: usize,
}

impl<T> Default for CandidatePreRoll<T> {
    fn default() -> Self {
        Self {
            items: VecDeque::new(),
            total_bytes: 0,
        }
    }
}

impl<T> CandidatePreRoll<T> {
    pub fn push(&mut self, item: T, approx_bytes: usize, max_rows: usize, max_bytes: usize) {
        if approx_bytes > max_bytes || max_rows == 0 {
            return;
        }
        while self.items.len() >= max_rows || self.total_bytes + approx_bytes > max_bytes {
            if let Some((_, sz)) = self.items.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(sz);
            } else {
                break;
            }
        }
        self.total_bytes = self.total_bytes.saturating_add(approx_bytes);
        self.items.push_back((item, approx_bytes));
    }

    pub fn drain_all(&mut self) -> Vec<T> {
        self.total_bytes = 0;
        self.items.drain(..).map(|(v, _)| v).collect()
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.total_bytes = 0;
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn approx_bytes(&self) -> usize {
        self.total_bytes
    }
}

/// Observational session qualification state machine (separate from hardware control).
/// Auto mode NEVER labels a session as confirmed match gameplay — only `ActiveGameUse`.
/// Manual mode NEVER ends or pauses a session purely because touchscreen input is quiet.
#[derive(Debug, Clone)]
pub struct QualificationFsm {
    cfg: QualificationConfig,
    state: QualificationState,
    source: Option<QualificationSource>,
    active_pkg: Option<String>,
    active_display_name: Option<String>,
    candidate_started_ms: Option<u64>,
    last_seen_ua_ms: Option<u64>,
    last_ua_advance_mono_ms: Option<u64>,
    ua_advance_count: u32,
    seen_clock_reset_epoch: u64,
    inactive_since_ms: Option<u64>,
    bg_since_ms: Option<u64>,
    last_discard_reason: Option<&'static str>,
}

impl Default for QualificationFsm {
    fn default() -> Self {
        Self::new(QualificationConfig::default())
    }
}

impl QualificationFsm {
    pub fn new(cfg: QualificationConfig) -> Self {
        Self {
            cfg,
            state: QualificationState::NoGame,
            source: None,
            active_pkg: None,
            active_display_name: None,
            candidate_started_ms: None,
            last_seen_ua_ms: None,
            last_ua_advance_mono_ms: None,
            ua_advance_count: 0,
            seen_clock_reset_epoch: 0,
            inactive_since_ms: None,
            bg_since_ms: None,
            last_discard_reason: None,
        }
    }

    pub fn state(&self) -> QualificationState {
        self.state
    }

    pub fn source(&self) -> Option<QualificationSource> {
        self.source
    }

    pub fn active_package(&self) -> Option<&str> {
        self.active_pkg.as_deref()
    }

    pub fn last_discard_reason(&self) -> Option<&'static str> {
        self.last_discard_reason
    }

    pub fn ua_advance_count(&self) -> u32 {
        self.ua_advance_count
    }

    /// Validates preconditions for an explicit user-declared Manual Match Recording start.
    pub fn start_manual(
        &mut self,
        package: &str,
        display_name: &str,
        now_mono_ms: u64,
        game_pid_verified: bool,
        fg_matches: bool,
        interaction: Option<&InteractionSnapshot>,
    ) -> Result<(), &'static str> {
        if matches!(
            self.state,
            QualificationState::QualifiedActive | QualificationState::TemporarilyInactive
        ) {
            return Err("session_already_active");
        }
        if !game_pid_verified {
            return Err("game_process_not_verified");
        }
        if !fg_matches {
            return Err("game_not_foreground");
        }
        if let Some(snap) = interaction {
            if snap.is_power_fresh(now_mono_ms, self.cfg.stale_ms)
                && snap.wakefulness_awake == Some(false)
            {
                return Err("screen_not_awake");
            }
            if snap.is_window_fresh(now_mono_ms, self.cfg.stale_ms) {
                if snap.keyguard_showing == Some(true) {
                    return Err("device_locked");
                }
                if let Some(ref foc) = snap.focused_pkg {
                    if foc != package {
                        return Err("game_window_not_focused");
                    }
                }
            }
        }
        self.state = QualificationState::QualifiedActive;
        self.source = Some(QualificationSource::UserDeclaredMatch);
        self.active_pkg = Some(package.to_string());
        self.active_display_name = Some(display_name.to_string());
        self.candidate_started_ms = None;
        self.inactive_since_ms = None;
        self.bg_since_ms = None;
        self.last_discard_reason = None;
        Ok(())
    }

    pub fn stop_manual(&mut self) -> bool {
        if self.source == Some(QualificationSource::UserDeclaredMatch)
            && matches!(
                self.state,
                QualificationState::QualifiedActive | QualificationState::TemporarilyInactive
            )
        {
            self.reset_to_no_game();
            return true;
        }
        false
    }

    pub fn force_finalize(&mut self) {
        self.reset_to_no_game();
    }

    fn reset_to_no_game(&mut self) {
        self.state = QualificationState::NoGame;
        self.source = None;
        self.active_pkg = None;
        self.active_display_name = None;
        self.candidate_started_ms = None;
        self.inactive_since_ms = None;
        self.bg_since_ms = None;
        self.ua_advance_count = 0;
        self.last_ua_advance_mono_ms = None;
    }

    fn observe_ua(&mut self, input: &QualificationInput<'_>) -> (bool, bool) {
        let Some(snap) = input.interaction else {
            return (false, false);
        };
        if !snap.is_power_fresh(input.now_mono_ms, self.cfg.stale_ms) {
            return (false, false);
        }
        let Some(ua) = snap.last_user_activity_ms else {
            return (false, false);
        };
        if snap.clock_reset_epoch > self.seen_clock_reset_epoch
            || self.last_seen_ua_ms.is_some_and(|prev| ua < prev)
        {
            // Recoverable re-baseline: invalidate prior count and baseline, never count the
            // reset itself as an advance, then allow fresh advancing timestamps to qualify again.
            self.seen_clock_reset_epoch = self.seen_clock_reset_epoch.max(snap.clock_reset_epoch);
            self.last_seen_ua_ms = Some(ua);
            self.ua_advance_count = 0;
            self.last_ua_advance_mono_ms = None;
            return (true, false);
        }
        if snap.clock_reset_detected && snap.clock_reset_epoch == 0 {
            self.last_seen_ua_ms = Some(ua);
            self.ua_advance_count = 0;
            self.last_ua_advance_mono_ms = None;
            return (true, false);
        }
        let advanced = match self.last_seen_ua_ms {
            Some(prev) if ua > prev => {
                self.last_seen_ua_ms = Some(ua);
                self.last_ua_advance_mono_ms = Some(input.now_mono_ms);
                self.ua_advance_count = self.ua_advance_count.saturating_add(1);
                true
            }
            None => {
                self.last_seen_ua_ms = Some(ua);
                false
            }
            _ => false,
        };
        (true, advanced)
    }

    pub fn step(&mut self, input: &QualificationInput<'_>) -> QualificationAction {
        if !input.recording_enabled || input.mode == SessionRecordingMode::Disabled {
            return match self.state {
                QualificationState::Candidate => {
                    self.reset_to_no_game();
                    self.last_discard_reason = Some("recording_disabled");
                    QualificationAction::DiscardCandidate {
                        reason: "recording_disabled",
                    }
                }
                QualificationState::QualifiedActive | QualificationState::TemporarilyInactive => {
                    self.reset_to_no_game();
                    QualificationAction::Finalize {
                        reason: "recording_disabled",
                    }
                }
                _ => {
                    self.reset_to_no_game();
                    QualificationAction::None
                }
            };
        }

        // Manual Match Recording lifecycle: NEVER auto-start, NEVER pause/stop on quiet touch.
        if self.source == Some(QualificationSource::UserDeclaredMatch) {
            return self.step_manual(input);
        }
        if input.mode == SessionRecordingMode::ManualMatch {
            if self.state == QualificationState::Candidate {
                self.reset_to_no_game();
                self.last_discard_reason = Some("switched_to_manual");
                return QualificationAction::DiscardCandidate {
                    reason: "switched_to_manual",
                };
            }
            if matches!(
                self.state,
                QualificationState::QualifiedActive | QualificationState::TemporarilyInactive
            ) {
                self.reset_to_no_game();
                return QualificationAction::Finalize {
                    reason: "mode_changed",
                };
            }
            return QualificationAction::None;
        }

        // AutoActiveGameUse lifecycle: strict multi-signal corroboration (fail closed).
        self.step_auto(input)
    }

    fn step_manual(&mut self, input: &QualificationInput<'_>) -> QualificationAction {
        let same_game = input.game_pkg.is_some()
            && input.game_pkg == self.active_pkg.as_deref()
            && input.game_pid_verified;
        let screen_off = input
            .interaction
            .filter(|s| s.is_power_fresh(input.now_mono_ms, self.cfg.stale_ms))
            .and_then(|s| s.wakefulness_awake)
            == Some(false);
        let locked = input
            .interaction
            .filter(|s| s.is_window_fresh(input.now_mono_ms, self.cfg.stale_ms))
            .and_then(|s| s.keyguard_showing)
            == Some(true);
        let focus_lost = input
            .interaction
            .filter(|s| s.is_window_fresh(input.now_mono_ms, self.cfg.stale_ms))
            .and_then(|s| s.focused_pkg.as_deref())
            .is_some_and(|foc| Some(foc) != self.active_pkg.as_deref());

        let paused_reason = if screen_off {
            Some("screen_off")
        } else if locked {
            Some("device_locked")
        } else if !same_game {
            let since = *self.bg_since_ms.get_or_insert(input.now_mono_ms);
            if input.now_mono_ms.saturating_sub(since) >= self.cfg.manual_bg_grace_ms {
                Some("game_backgrounded")
            } else {
                None
            }
        } else if focus_lost {
            let since = *self.bg_since_ms.get_or_insert(input.now_mono_ms);
            if input.now_mono_ms.saturating_sub(since) >= self.cfg.manual_bg_grace_ms {
                Some("focus_lost")
            } else {
                None
            }
        } else {
            self.bg_since_ms = None;
            None
        };

        match self.state {
            QualificationState::QualifiedActive => {
                if let Some(reason) = paused_reason {
                    self.state = QualificationState::TemporarilyInactive;
                    self.inactive_since_ms = Some(input.now_mono_ms);
                    QualificationAction::PauseInactive { reason }
                } else {
                    QualificationAction::RecordActive
                }
            }
            QualificationState::TemporarilyInactive => {
                if paused_reason.is_none() && same_game {
                    self.state = QualificationState::QualifiedActive;
                    self.inactive_since_ms = None;
                    self.bg_since_ms = None;
                    return QualificationAction::ResumeActive;
                }
                let idle_ms = self
                    .inactive_since_ms
                    .map(|s| input.now_mono_ms.saturating_sub(s))
                    .unwrap_or(0);
                if idle_ms >= self.cfg.recovery_window_ms {
                    self.reset_to_no_game();
                    QualificationAction::Finalize {
                        reason: if !same_game {
                            "game_exited"
                        } else {
                            "recovery_timeout"
                        },
                    }
                } else {
                    QualificationAction::None
                }
            }
            _ => QualificationAction::None,
        }
    }

    fn step_auto(&mut self, input: &QualificationInput<'_>) -> QualificationAction {
        let (power_fresh, _ua_adv) = self.observe_ua(input);
        let snap = input.interaction;
        let window_fresh = snap.is_some_and(|s| s.is_window_fresh(input.now_mono_ms, self.cfg.stale_ms));
        let awake = power_fresh && snap.and_then(|s| s.wakefulness_awake) == Some(true);
        let unlocked = window_fresh && snap.and_then(|s| s.keyguard_showing) == Some(false);
        let focused_game = window_fresh
            && input.game_pkg.is_some()
            && snap.and_then(|s| s.focused_pkg.as_deref()) == input.game_pkg;
        let rendering_ok = input.rendering_measured && input.frame_sample_count >= 8;
        let cpu_ok = input.cpu_runtime_delta_ticks > 0;
        let recent_ua = self
            .last_ua_advance_mono_ms
            .is_some_and(|t| input.now_mono_ms.saturating_sub(t) <= self.cfg.auto_inactivity_grace_ms);

        let all_auto_signals_ok = input.game_pkg.is_some()
            && input.game_pid_verified
            && awake
            && unlocked
            && focused_game
            && rendering_ok
            && cpu_ok;

        match self.state {
            QualificationState::NoGame
            | QualificationState::Discarded
            | QualificationState::Finalized => {
                if input.game_pkg.is_some() && input.game_pid_verified && awake && unlocked {
                    self.state = QualificationState::Candidate;
                    self.source = Some(QualificationSource::AutoActiveGameUse);
                    self.active_pkg = input.game_pkg.map(|s| s.to_string());
                    self.active_display_name = input
                        .game_display_name
                        .or(input.game_pkg)
                        .map(|s| s.to_string());
                    self.candidate_started_ms = Some(input.now_mono_ms);
                    self.ua_advance_count = 0;
                    self.last_ua_advance_mono_ms = None;
                    self.last_discard_reason = None;
                    QualificationAction::BufferCandidate
                } else {
                    self.state = QualificationState::NoGame;
                    QualificationAction::None
                }
            }
            QualificationState::Candidate => {
                if input.game_pkg.is_none()
                    || input.game_pkg != self.active_pkg.as_deref()
                    || !input.game_pid_verified
                    || !awake
                    || !unlocked
                {
                    let reason = if !awake || !unlocked {
                        "screen_or_lock_lost"
                    } else {
                        "game_left_foreground"
                    };
                    self.reset_to_no_game();
                    self.state = QualificationState::Discarded;
                    self.last_discard_reason = Some(reason);
                    return QualificationAction::DiscardCandidate { reason };
                }
                let elapsed = self
                    .candidate_started_ms
                    .map(|s| input.now_mono_ms.saturating_sub(s))
                    .unwrap_or(0);
                // Strictly require focused game window (excludes NotificationShade) + rendering +
                // Tier-1 CPU + >= 2 distinct lastUserActivityTime advances + sustained window.
                if all_auto_signals_ok
                    && recent_ua
                    && self.ua_advance_count >= self.cfg.qualify_min_advances
                    && elapsed >= self.cfg.qualify_duration_ms
                {
                    self.state = QualificationState::QualifiedActive;
                    self.inactive_since_ms = None;
                    return QualificationAction::StartAutoSession {
                        package: self.active_pkg.clone().unwrap_or_default(),
                        display_name: self.active_display_name.clone().unwrap_or_default(),
                    };
                }
                if elapsed >= self.cfg.candidate_timeout_ms {
                    self.reset_to_no_game();
                    self.state = QualificationState::Discarded;
                    self.last_discard_reason = Some("qualification_timeout");
                    return QualificationAction::DiscardCandidate {
                        reason: "qualification_timeout",
                    };
                }
                QualificationAction::BufferCandidate
            }
            QualificationState::QualifiedActive => {
                if !all_auto_signals_ok || !recent_ua {
                    let reason = if !awake {
                        "screen_off"
                    } else if !unlocked {
                        "device_locked"
                    } else if !focused_game {
                        "focus_lost"
                    } else if !recent_ua {
                        "user_inactive"
                    } else if !rendering_ok {
                        "observer_unavailable"
                    } else {
                        "game_inactive"
                    };
                    self.state = QualificationState::TemporarilyInactive;
                    self.inactive_since_ms = Some(input.now_mono_ms);
                    QualificationAction::PauseInactive { reason }
                } else {
                    QualificationAction::RecordActive
                }
            }
            QualificationState::TemporarilyInactive => {
                if all_auto_signals_ok
                    && recent_ua
                    && input.game_pkg == self.active_pkg.as_deref()
                {
                    self.state = QualificationState::QualifiedActive;
                    self.inactive_since_ms = None;
                    return QualificationAction::ResumeActive;
                }
                let idle_ms = self
                    .inactive_since_ms
                    .map(|s| input.now_mono_ms.saturating_sub(s))
                    .unwrap_or(0);
                if idle_ms >= self.cfg.recovery_window_ms {
                    let reason = if input.game_pkg != self.active_pkg.as_deref() {
                        "game_exited"
                    } else {
                        "inactivity_timeout"
                    };
                    self.reset_to_no_game();
                    self.state = QualificationState::Finalized;
                    QualificationAction::Finalize { reason }
                } else {
                    QualificationAction::None
                }
            }
        }
    }
}
