use crate::config::{save_config_atomic, save_games_atomic, FasConfig, GamesConfig};
use crate::diagnostics::hardware_audit::HardwareCapabilitiesReport;
use crate::diagnostics::logger::RingLogger;
use crate::diagnostics::recorder::{
    check_storage_status, parse_csv_header_schema, validate_session_id, SessionRecorder,
    SessionScorecard, SessionSummary, MAX_SESSION_STORAGE_BYTES, MIN_FREE_STORAGE_BYTES,
};
use crate::ipc::protocol::{
    ActiveSessionStatus, IpcRequest, IpcResponse, SessionChunkPayload, PROTOCOL_VERSION,
};
use crate::types::{DaemonSnapshot, OperatingMode, SessionRecordingMode};
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const MAX_LINE_BYTES: usize = 65_536;
const MAX_CONCURRENT_IPC_CLIENTS: usize = 8;

/// RAII slot guard bounding active IPC worker threads.
struct ClientSlotGuard {
    active: Arc<AtomicUsize>,
}
impl Drop for ClientSlotGuard {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Validates that a TCP bind address resolves strictly to a loopback IP (`127.0.0.1` / `::1`).
pub fn is_loopback_bind(addr: &str) -> bool {
    addr.parse::<SocketAddr>()
        .map(|sa| sa.ip().is_loopback())
        .unwrap_or(false)
}

/// Generates a 256-bit cryptographically random hex token from `/dev/urandom`.
/// Fails closed with `Err` if `/dev/urandom` is unavailable or returns short read.
pub fn generate_random_token() -> Result<String, String> {
    let mut entropy = [0u8; 32];
    let mut f = fs::File::open("/dev/urandom")
        .map_err(|e| format!("Failed opening /dev/urandom for IPC token: {}", e))?;
    f.read_exact(&mut entropy)
        .map_err(|e| format!("Short read from /dev/urandom for IPC token: {}", e))?;
    let mut hex = String::with_capacity(5 + 64);
    hex.push_str("gfas_");
    for b in entropy {
        hex.push_str(&format!("{:02x}", b));
    }
    Ok(hex)
}

/// Reads a single LF-terminated line bounded strictly to `max_bytes` BEFORE string conversion.
/// Returns `Ok(None)` on EOF, `Ok(Some(line))` on valid line, or `Err(reason)` if oversized/invalid UTF-8.
pub fn read_bounded_line<R: Read>(
    reader: &mut BufReader<R>,
    max_bytes: usize,
) -> Result<Option<String>, &'static str> {
    let mut buf = Vec::with_capacity(max_bytes.min(4096));
    let mut limited = reader.take(max_bytes as u64 + 1);
    match limited.read_until(b'\n', &mut buf) {
        Ok(0) => Ok(None),
        Ok(n) if n > max_bytes => Err("frame_too_large"),
        Ok(_) => String::from_utf8(buf).map(Some).map_err(|_| "invalid_utf8"),
        Err(_) => Ok(None),
    }
}

/// Validates an Android package name for IPC mutations (rejects `,`, `/`, `..`, leading `-`).
pub fn validate_package_name(pkg: &str) -> Result<(), String> {
    if pkg.is_empty() || pkg.len() > 128 {
        return Err("Invalid package length".to_string());
    }
    if pkg.starts_with('-') || pkg.contains(',') || pkg.contains('/') || pkg.contains("..") {
        return Err("Invalid characters in package name".to_string());
    }
    if !pkg
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':'))
    {
        return Err("Package name must contain only ASCII [a-zA-Z0-9._:]".to_string());
    }
    Ok(())
}

pub struct SharedDaemonState {
    pub config: FasConfig,
    pub games: GamesConfig,
    pub config_path: PathBuf,
    pub games_path: PathBuf,
    pub snapshot: DaemonSnapshot,
    pub hardware: HardwareCapabilitiesReport,
    pub sessions: Vec<SessionSummary>,
    pub scorecards: Vec<SessionScorecard>,
    pub config_dirty: bool,
    pub pending_downscale_resets: Vec<String>,
    pub force_restore_overrides: bool,
    pub active_session: ActiveSessionStatus,
    pub pending_manual_start_pkg: Option<String>,
    pub pending_manual_stop_id: Option<Option<String>>,
}

const MAX_IPC_PAGE_LIMIT: usize = 50;
const MAX_IPC_CHUNK_BYTES: usize = 24 * 1024;

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = if chunk.len() > 1 { chunk[1] as usize } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as usize } else { 0 };
        out.push(TABLE[b0 >> 2] as char);
        out.push(TABLE[((b0 & 0x03) << 4) | (b1 >> 4)] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((b1 & 0x0f) << 2) | (b2 >> 6)] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[b2 & 0x3f] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn read_file_chunk_bounded(
    path: &Path,
    offset: u64,
    max_bytes: usize,
) -> Result<(u64, bool, Vec<u8>, Option<String>), (&'static str, String)> {
    let mut f = fs::File::open(path).map_err(|_| ("not_found", "Requested file not found".to_string()))?;
    let total = f
        .metadata()
        .map_err(|e| ("io_error", e.to_string()))?
        .len();
    if offset > total {
        return Err(("invalid_offset", "Offset exceeds file length".to_string()));
    }
    let csv_schema = if offset == 0 && path.extension().and_then(|e| e.to_str()) == Some("csv") {
        let mut rdr = BufReader::new(&f);
        let mut hdr = String::new();
        let _ = rdr.read_line(&mut hdr);
        let (label, cols) = parse_csv_header_schema(&hdr);
        Some(format!("{}:{}", label, cols))
    } else {
        None
    };
    f.seek(SeekFrom::Start(offset))
        .map_err(|e| ("io_error", e.to_string()))?;
    let want = max_bytes.clamp(1, MAX_IPC_CHUNK_BYTES);
    let mut buf = vec![0u8; want];
    let n = f.read(&mut buf).map_err(|e| ("io_error", e.to_string()))?;
    buf.truncate(n);
    let eof = offset.saturating_add(n as u64) >= total;
    Ok((total, eof, buf, csv_schema))
}

fn ok_response() -> IpcResponse {
    IpcResponse::Ok {
        protocol_version: PROTOCOL_VERSION,
        message: None,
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

pub fn generate_or_load_token(token_path: &Path) -> Result<String, String> {
    if let Some(parent) = token_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating token dir {}: {}", parent.display(), e))?;
    }
    let token = generate_random_token()?;
    fs::write(token_path, &token)
        .map_err(|e| format!("Failed writing IPC token {}: {}", token_path.display(), e))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(token_path, fs::Permissions::from_mode(0o600));
    }
    let _ = provision_app_token_if_present(&token);
    Ok(token)
}

#[cfg(unix)]
fn read_selinux_xattr(path: &Path) -> Option<Vec<u8>> {
    use std::ffi::CString;
    extern "C" {
        fn getxattr(
            path: *const std::ffi::c_char,
            name: *const std::ffi::c_char,
            value: *mut std::ffi::c_void,
            size: usize,
        ) -> isize;
    }
    let c_path = CString::new(path.to_string_lossy().as_bytes()).ok()?;
    let c_name = CString::new("security.selinux").ok()?;
    let len = unsafe { getxattr(c_path.as_ptr(), c_name.as_ptr(), std::ptr::null_mut(), 0) };
    if len <= 0 || len > 4096 {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    let got = unsafe {
        getxattr(
            c_path.as_ptr(),
            c_name.as_ptr(),
            buf.as_mut_ptr() as *mut std::ffi::c_void,
            buf.len(),
        )
    };
    if got <= 0 {
        return None;
    }
    buf.truncate(got as usize);
    Some(buf)
}

#[cfg(unix)]
fn write_selinux_xattr(path: &Path, label: &[u8]) -> bool {
    use std::ffi::CString;
    extern "C" {
        fn lsetxattr(
            path: *const std::ffi::c_char,
            name: *const std::ffi::c_char,
            value: *const std::ffi::c_void,
            size: usize,
            flags: i32,
        ) -> i32;
    }
    let Ok(c_path) = CString::new(path.to_string_lossy().as_bytes()) else {
        return false;
    };
    let Ok(c_name) = CString::new("security.selinux") else {
        return false;
    };
    let rc = unsafe {
        lsetxattr(
            c_path.as_ptr(),
            c_name.as_ptr(),
            label.as_ptr() as *const std::ffi::c_void,
            label.len(),
            0,
        )
    };
    rc == 0
}

#[cfg(unix)]
fn write_selinux_xattr_fd(fd: i32, label: &[u8]) -> bool {
    use std::ffi::CString;
    extern "C" {
        fn fsetxattr(
            fd: i32,
            name: *const std::ffi::c_char,
            value: *const std::ffi::c_void,
            size: usize,
            flags: i32,
        ) -> i32;
    }
    let Ok(c_name) = CString::new("security.selinux") else {
        return false;
    };
    let rc = unsafe {
        fsetxattr(
            fd,
            c_name.as_ptr(),
            label.as_ptr() as *const std::ffi::c_void,
            label.len(),
            0,
        )
    };
    rc == 0
}

#[cfg(unix)]
fn run_restorecon_fallback(path: &Path) {
    let _ = std::process::Command::new("restorecon")
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// Provisions the per-boot IPC handshake token directly into Garnet FAS Manager's private
/// sandbox directory (`0600`, owned by the app's UID, preserving parent SELinux MLS context)
/// so the Android app never needs `su`. Returns `true` when provisioned cleanly.
pub fn provision_app_token_if_present(token: &str) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        extern "C" {
            fn chown(path: *const std::ffi::c_char, owner: u32, group: u32) -> i32;
        }
        let candidates = [
            Path::new("/data/data/com.garnet.fas.manager"),
            Path::new("/data/user/0/com.garnet.fas.manager"),
        ];
        let mut provisioned = false;
        let mut seen_real = Vec::new();
        for pkg_dir in candidates {
            let Ok(meta) = fs::metadata(pkg_dir) else {
                continue;
            };
            let canonical = fs::canonicalize(pkg_dir).unwrap_or_else(|_| pkg_dir.to_path_buf());
            if seen_real.contains(&canonical) {
                continue;
            }
            seen_real.push(canonical);

            let app_uid = meta.uid();
            let app_gid = meta.gid();
            let files_dir = pkg_dir.join("files");
            if let Ok(lmeta) = fs::symlink_metadata(&files_dir) {
                if lmeta.file_type().is_symlink() {
                    continue;
                }
            }
            let created_files_dir = !files_dir.exists();
            if created_files_dir && fs::create_dir_all(&files_dir).is_err() {
                continue;
            }

            let desired_label = read_selinux_xattr(&files_dir)
                .filter(|b| b.contains(&b':') && b.windows(3).any(|w| w == b":c"))
                .or_else(|| read_selinux_xattr(pkg_dir))
                .or_else(|| read_selinux_xattr(&files_dir));

            if created_files_dir {
                let _ = fs::set_permissions(&files_dir, fs::Permissions::from_mode(0o700));
                if let Ok(c_files) = std::ffi::CString::new(files_dir.to_string_lossy().as_bytes())
                {
                    unsafe { chown(c_files.as_ptr(), app_uid, app_gid) };
                }
                if let Some(ref lbl) = desired_label {
                    if !write_selinux_xattr(&files_dir, lbl) {
                        run_restorecon_fallback(&files_dir);
                    }
                } else {
                    run_restorecon_fallback(&files_dir);
                }
            }

            let target = files_dir.join("ipc.token");
            if let Ok(lmeta) = fs::symlink_metadata(&target) {
                if lmeta.file_type().is_symlink() {
                    continue;
                }
            }
            let already_valid = if let Ok(tmeta) = fs::symlink_metadata(&target) {
                let content_ok = fs::read_to_string(&target)
                    .map(|s| s == token)
                    .unwrap_or(false);
                let owner_ok = tmeta.uid() == app_uid && tmeta.gid() == app_gid;
                let mode_ok = (tmeta.mode() & 0o777) == 0o600;
                let label_ok = match &desired_label {
                    Some(lbl) => read_selinux_xattr(&target).as_deref() == Some(lbl.as_slice()),
                    None => true,
                };
                content_ok && owner_ok && mode_ok && label_ok
            } else {
                false
            };
            if already_valid {
                provisioned = true;
                continue;
            }

            // Symlink-safe temp file creation using O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW
            // and FD-based fchmod / fchown / fsetxattr before atomic rename.
            let tmp_target = files_dir.join(format!("ipc.token.tmp.{}", std::process::id()));
            if let Ok(tmp_lmeta) = fs::symlink_metadata(&tmp_target) {
                if tmp_lmeta.file_type().is_symlink() {
                    continue;
                }
                let _ = fs::remove_file(&tmp_target);
            }
            let Ok(c_tmp) = std::ffi::CString::new(tmp_target.to_string_lossy().as_bytes()) else {
                continue;
            };
            #[cfg(target_arch = "aarch64")]
            const O_NOFOLLOW: i32 = 0o100000;
            #[cfg(all(unix, not(target_arch = "aarch64")))]
            const O_NOFOLLOW: i32 = 0o400000;
            const O_WRONLY: i32 = 1;
            const O_CREAT: i32 = 0o100;
            const O_EXCL: i32 = 0o200;
            const O_CLOEXEC: i32 = 0o2000000;
            extern "C" {
                fn open(path: *const std::ffi::c_char, oflag: i32, ...) -> i32;
                fn fchmod(fd: i32, mode: u32) -> i32;
                fn fchown(fd: i32, owner: u32, group: u32) -> i32;
                fn close(fd: i32) -> i32;
                fn write(fd: i32, buf: *const std::ffi::c_void, count: usize) -> isize;
            }
            let fd = unsafe {
                open(
                    c_tmp.as_ptr(),
                    O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC,
                    0o600u32,
                )
            };
            if fd < 0 {
                continue;
            }
            let bytes = token.as_bytes();
            let mut wrote = 0usize;
            let mut write_ok = true;
            while wrote < bytes.len() {
                let n = unsafe {
                    write(
                        fd,
                        bytes[wrote..].as_ptr() as *const std::ffi::c_void,
                        bytes.len() - wrote,
                    )
                };
                if n <= 0 {
                    write_ok = false;
                    break;
                }
                wrote += n as usize;
            }
            let mode_ok = unsafe { fchmod(fd, 0o600) } == 0;
            let own_ok = unsafe { fchown(fd, app_uid, app_gid) } == 0;
            let xattr_ok = desired_label
                .as_deref()
                .map(|lbl| write_selinux_xattr_fd(fd, lbl))
                .unwrap_or(false);
            unsafe { close(fd) };

            if write_ok && mode_ok && own_ok && fs::rename(&tmp_target, &target).is_ok() {
                if !xattr_ok {
                    run_restorecon_fallback(&target);
                }
                provisioned = true;
            } else {
                let _ = fs::remove_file(&tmp_target);
            }
        }
        provisioned
    }
    #[cfg(not(unix))]
    {
        let _ = token;
        false
    }
}

pub fn spawn_ipc_servers(
    state: Arc<Mutex<SharedDaemonState>>,
    logger: RingLogger,
    shutdown: Arc<AtomicBool>,
    tcp_bind: String,
    unix_path: String,
    auth_token: Option<String>,
) {
    let active_clients = Arc::new(AtomicUsize::new(0));

    // 1. Authenticated local loopback TCP server (fails closed if token missing or non-loopback bind)
    if let Some(tcp_token) = auth_token.clone() {
        if !is_loopback_bind(&tcp_bind) {
            logger.log(
                "WARN",
                "ipc",
                &format!(
                    "Refusing non-loopback TCP IPC bind '{}'; TCP IPC disabled",
                    tcp_bind
                ),
            );
        } else {
            let tcp_state = Arc::clone(&state);
            let tcp_logger = logger.clone();
            let tcp_shutdown = Arc::clone(&shutdown);
            let tcp_active = Arc::clone(&active_clients);
            thread::spawn(move || match TcpListener::bind(&tcp_bind) {
                Ok(listener) => {
                    let _ = listener.set_nonblocking(true);
                    tcp_logger.log("INFO", "ipc", &format!("TCP IPC listening on {}", tcp_bind));
                    while !tcp_shutdown.load(Ordering::Relaxed) {
                        match listener.accept() {
                            Ok((stream, _addr)) => {
                                let prev = tcp_active.fetch_add(1, Ordering::AcqRel);
                                if prev >= MAX_CONCURRENT_IPC_CLIENTS {
                                    tcp_active.fetch_sub(1, Ordering::AcqRel);
                                    drop(stream);
                                    continue;
                                }
                                let slot = ClientSlotGuard {
                                    active: Arc::clone(&tcp_active),
                                };
                                let st = Arc::clone(&tcp_state);
                                let lg = tcp_logger.clone();
                                let tk = tcp_token.clone();
                                thread::spawn(move || {
                                    let _slot = slot;
                                    handle_tcp_client(stream, st, lg, &tk);
                                });
                            }
                            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                thread::sleep(Duration::from_millis(50));
                            }
                            Err(_) => thread::sleep(Duration::from_millis(100)),
                        }
                    }
                }
                Err(e) => {
                    tcp_logger.log(
                        "WARN",
                        "ipc",
                        &format!("TCP IPC bind failed {}: {}", tcp_bind, e),
                    );
                }
            });
        }
    } else {
        logger.log(
            "WARN",
            "ipc",
            "No cryptographic IPC token available; TCP IPC disabled (fail-closed)",
        );
    }

    // 2. Local Unix Domain Socket server (peer UID verified via SO_PEERCRED)
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixListener;

        let u_state = Arc::clone(&state);
        let u_logger = logger;
        let u_shutdown = shutdown;
        let u_active = active_clients;
        thread::spawn(move || {
            let sock = Path::new(&unix_path);
            if let Some(parent) = sock.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if sock.exists() {
                let _ = fs::remove_file(sock);
            }
            match UnixListener::bind(sock) {
                Ok(listener) => {
                    let _ = fs::set_permissions(sock, fs::Permissions::from_mode(0o660));
                    let _ = listener.set_nonblocking(true);
                    u_logger.log(
                        "INFO",
                        "ipc",
                        &format!("Unix IPC listening on {}", unix_path),
                    );
                    while !u_shutdown.load(Ordering::Relaxed) {
                        match listener.accept() {
                            Ok((stream, _)) => {
                                let prev = u_active.fetch_add(1, Ordering::AcqRel);
                                if prev >= MAX_CONCURRENT_IPC_CLIENTS {
                                    u_active.fetch_sub(1, Ordering::AcqRel);
                                    drop(stream);
                                    continue;
                                }
                                let slot = ClientSlotGuard {
                                    active: Arc::clone(&u_active),
                                };
                                let st = Arc::clone(&u_state);
                                let lg = u_logger.clone();
                                let tk = auth_token.clone();
                                thread::spawn(move || {
                                    let _slot = slot;
                                    handle_unix_client(stream, st, lg, tk.as_deref());
                                });
                            }
                            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                thread::sleep(Duration::from_millis(50));
                            }
                            Err(_) => thread::sleep(Duration::from_millis(100)),
                        }
                    }
                }
                Err(e) => {
                    u_logger.log("WARN", "ipc", &format!("Unix IPC bind failed: {}", e));
                }
            }
        });
    }
    #[cfg(not(unix))]
    let _ = unix_path;
}

fn handle_tcp_client(
    stream: TcpStream,
    state: Arc<Mutex<SharedDaemonState>>,
    logger: RingLogger,
    expected_token: &str,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let Ok(writer) = stream.try_clone() else {
        return;
    };
    process_stream(
        BufReader::new(stream),
        writer,
        state,
        logger,
        expected_token,
        true,
    );
}

#[cfg(unix)]
fn unix_peer_uid(stream: &std::os::unix::net::UnixStream) -> Option<u32> {
    use std::os::unix::io::AsRawFd;
    #[repr(C)]
    struct UCred {
        pid: i32,
        uid: u32,
        gid: u32,
    }
    extern "C" {
        fn getsockopt(
            sockfd: i32,
            level: i32,
            optname: i32,
            optval: *mut std::ffi::c_void,
            optlen: *mut u32,
        ) -> i32;
    }
    const SOL_SOCKET: i32 = 1;
    const SO_PEERCRED: i32 = 17;
    let mut cred = UCred {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let mut len = std::mem::size_of::<UCred>() as u32;
    let rc = unsafe {
        getsockopt(
            stream.as_raw_fd(),
            SOL_SOCKET,
            SO_PEERCRED,
            &mut cred as *mut UCred as *mut std::ffi::c_void,
            &mut len,
        )
    };
    if rc == 0 {
        Some(cred.uid)
    } else {
        None
    }
}

#[cfg(unix)]
fn handle_unix_client(
    stream: std::os::unix::net::UnixStream,
    state: Arc<Mutex<SharedDaemonState>>,
    logger: RingLogger,
    expected_token: Option<&str>,
) {
    use std::os::unix::fs::MetadataExt;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let peer_uid = unix_peer_uid(&stream);
    let manager_uid = fs::metadata("/data/data/com.garnet.fas.manager")
        .ok()
        .map(|m| m.uid());
    let peer_trusted =
        matches!(peer_uid, Some(0)) || (peer_uid.is_some() && peer_uid == manager_uid);
    if !peer_trusted && expected_token.is_none() {
        return;
    }
    let Ok(writer) = stream.try_clone() else {
        return;
    };
    process_stream(
        BufReader::new(stream),
        writer,
        state,
        logger,
        expected_token.unwrap_or(""),
        !peer_trusted,
    );
}

fn process_stream<R: Read, W: Write>(
    mut reader: BufReader<R>,
    mut writer: W,
    state: Arc<Mutex<SharedDaemonState>>,
    logger: RingLogger,
    expected_token: &str,
    require_auth: bool,
) {
    let mut authed = !require_auth;
    let mut auth_failures: u32 = 0;

    loop {
        let line = match read_bounded_line(&mut reader, MAX_LINE_BYTES) {
            Ok(None) => break,
            Ok(Some(s)) => s,
            Err(_) => {
                let _ = write_resp(
                    &mut writer,
                    &IpcResponse::err("too_large", "Frame exceeded 64KB or invalid UTF-8"),
                );
                break;
            }
        };
        let req: IpcRequest = match serde_json::from_str(line.trim()) {
            Ok(r) => r,
            Err(e) => {
                let _ = write_resp(&mut writer, &IpcResponse::err("bad_json", &e.to_string()));
                continue;
            }
        };

        if let IpcRequest::Auth { token } = req {
            if !expected_token.is_empty()
                && constant_time_eq(token.as_bytes(), expected_token.as_bytes())
            {
                authed = true;
                let _ = write_resp(&mut writer, &IpcResponse::empty_ok("authenticated"));
            } else {
                thread::sleep(Duration::from_millis(150));
                let _ = write_resp(
                    &mut writer,
                    &IpcResponse::err("unauthorized", "Invalid IPC token"),
                );
                break;
            }
            continue;
        }

        if !authed {
            auth_failures = auth_failures.saturating_add(1);
            let _ = write_resp(
                &mut writer,
                &IpcResponse::err("auth_required", "Authenticate first"),
            );
            if auth_failures >= 3 {
                break;
            }
            continue;
        }

        let resp = dispatch_request(req, &state, &logger);
        if write_resp(&mut writer, &resp).is_err() {
            break;
        }
    }
}

fn write_resp<W: Write>(writer: &mut W, resp: &IpcResponse) -> std::io::Result<()> {
    let json = serde_json::to_string(resp).unwrap_or_else(|_| {
        "{\"status\":\"err\",\"code\":\"serialize\",\"message\":\"internal error\"}".to_string()
    });
    writeln!(writer, "{}", json)?;
    writer.flush()
}

pub fn dispatch_request(
    req: IpcRequest,
    state: &Arc<Mutex<SharedDaemonState>>,
    logger: &RingLogger,
) -> IpcResponse {
    let Ok(mut guard) = state.lock() else {
        return IpcResponse::err("lock_poisoned", "Daemon state unavailable");
    };

    match req {
        IpcRequest::Auth { .. } => IpcResponse::empty_ok("authenticated"),
        IpcRequest::Ping { client_protocol } => {
            if client_protocol != PROTOCOL_VERSION {
                IpcResponse::err(
                    "protocol_mismatch",
                    &format!(
                        "Daemon protocol {} != client {}",
                        PROTOCOL_VERSION, client_protocol
                    ),
                )
            } else {
                IpcResponse::empty_ok("pong")
            }
        }
        IpcRequest::GetSnapshot => IpcResponse::Ok {
            protocol_version: PROTOCOL_VERSION,
            message: None,
            snapshot: Some(guard.snapshot.clone()),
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
        },
        IpcRequest::GetConfig => IpcResponse::Ok {
            protocol_version: PROTOCOL_VERSION,
            message: None,
            snapshot: None,
            config: Some(guard.config.clone()),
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
        },
        IpcRequest::SetOperatingMode { mode } => {
            guard.config.general.operating_mode = mode;
            guard.config_dirty = true;
            if mode != OperatingMode::Adaptive {
                guard.force_restore_overrides = true;
            }
            if let Err(e) = save_config_atomic(&guard.config_path, &guard.config) {
                return IpcResponse::err("persist_failed", &e);
            }
            guard.snapshot.operating_mode = mode;
            logger.log("INFO", "ipc", &format!("Operating mode set to {:?}", mode));
            IpcResponse::empty_ok("operating_mode_updated")
        }
        IpcRequest::SetProfile { profile } => {
            guard.config.general.profile = profile;
            guard.config_dirty = true;
            if let Err(e) = save_config_atomic(&guard.config_path, &guard.config) {
                return IpcResponse::err("persist_failed", &e);
            }
            guard.snapshot.profile = profile;
            logger.log("INFO", "ipc", &format!("Profile set to {:?}", profile));
            IpcResponse::empty_ok("profile_updated")
        }
        IpcRequest::UpdateProfileTuning { profile, tuning } => {
            if !(30..=240).contains(&tuning.target_fps)
                || !tuning.sensitivity.is_finite()
                || !(0.05..=1.0).contains(&tuning.sensitivity)
                || tuning.max_uclamp_min > 1024
                || tuning.max_big_min_cpus > 4
                || tuning.cooldown_ms > 60_000
            {
                return IpcResponse::err("invalid_tuning", "Profile tuning values out of bounds");
            }
            *guard.config.profiles.for_profile_mut(profile) = tuning;
            guard.config_dirty = true;
            if let Err(e) = save_config_atomic(&guard.config_path, &guard.config) {
                return IpcResponse::err("persist_failed", &e);
            }
            logger.log("INFO", "ipc", &format!("Tuning updated for {:?}", profile));
            IpcResponse::empty_ok("tuning_updated")
        }
        IpcRequest::GetGames => IpcResponse::Ok {
            protocol_version: PROTOCOL_VERSION,
            message: None,
            snapshot: None,
            config: None,
            games: Some(guard.games.games.clone()),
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
        },
        IpcRequest::UpsertGame { game } => {
            if let Err(e) = validate_package_name(&game.package) {
                return IpcResponse::err("invalid_package", &e);
            }
            if !(30..=240).contains(&game.target_fps) {
                return IpcResponse::err("invalid_target_fps", "target_fps must be 30..=240");
            }
            if let Some(ds) = game.gamemanager_downscale {
                if !ds.is_finite() || !(0.3..=1.0).contains(&ds) {
                    return IpcResponse::err("invalid_downscale", "downscale must be 0.3..=1.0");
                }
            }
            if let Some(hz) = game.display_refresh_override_hz {
                if !(30..=240).contains(&hz) {
                    return IpcResponse::err(
                        "invalid_refresh",
                        "refresh override must be 30..=240",
                    );
                }
            }
            let reset_pkg = if game.gamemanager_downscale.is_none() {
                Some(game.package.clone())
            } else {
                None
            };
            // Persist candidate copy to disk FIRST so a write failure never mutates in-memory
            // state or queues a GameManager reset.
            let mut candidate_games = guard.games.clone();
            if let Some(existing) = candidate_games
                .games
                .iter_mut()
                .find(|g| g.package == game.package)
            {
                *existing = game;
            } else {
                candidate_games.games.push(game);
            }
            if let Err(e) = save_games_atomic(&guard.games_path, &candidate_games) {
                return IpcResponse::err("persist_failed", &e);
            }
            guard.games = candidate_games;
            guard.config_dirty = true;
            if let Some(pkg) = reset_pkg {
                if !guard.pending_downscale_resets.contains(&pkg) {
                    guard.pending_downscale_resets.push(pkg);
                }
            }
            logger.log("INFO", "ipc", "Game profile updated");
            IpcResponse::empty_ok("game_updated")
        }
        IpcRequest::GetLogs { limit } => IpcResponse::Ok {
            protocol_version: PROTOCOL_VERSION,
            message: None,
            snapshot: None,
            config: None,
            games: None,
            logs: Some(logger.tail(limit.min(300))),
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
        },
        IpcRequest::GetSessions { limit } => IpcResponse::Ok {
            protocol_version: PROTOCOL_VERSION,
            message: None,
            snapshot: None,
            config: None,
            games: None,
            logs: None,
            sessions: Some(guard.sessions.iter().take(limit.min(50)).cloned().collect()),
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
        },
        IpcRequest::GetSessionScorecards => IpcResponse::Ok {
            protocol_version: PROTOCOL_VERSION,
            message: None,
            snapshot: None,
            config: None,
            games: None,
            logs: None,
            sessions: None,
            scorecards: Some(guard.scorecards.clone()),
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
        },
        IpcRequest::SetControlMode { mode } => {
            guard.config.general.control_mode = mode;
            guard.config_dirty = true;
            if let Err(e) = save_config_atomic(&guard.config_path, &guard.config) {
                return IpcResponse::err("persist_failed", &e);
            }
            guard.snapshot.actuation.control_mode = mode;
            logger.log("INFO", "ipc", &format!("Control mode set to {:?}", mode));
            IpcResponse::empty_ok("control_mode_updated")
        }
        IpcRequest::SetEbpfEnabled { enabled } => {
            guard.config.observer.use_ebpf_uprobe = enabled;
            guard.config_dirty = true;
            if let Err(e) = save_config_atomic(&guard.config_path, &guard.config) {
                return IpcResponse::err("persist_failed", &e);
            }
            logger.log("INFO", "ipc", &format!("eBPF uprobe enabled={}", enabled));
            IpcResponse::empty_ok("ebpf_updated")
        }
        IpcRequest::SetActivationTier { tier } => {
            guard.config.general.activation_tier = tier;
            guard.config_dirty = true;
            // Never silently flip OperatingMode::Disabled -> Adaptive on tier change.
            if tier == crate::types::ActivationTier::MonitorOnly {
                if guard.config.general.operating_mode == OperatingMode::Adaptive {
                    guard.config.general.operating_mode = OperatingMode::MonitoringOnly;
                }
                guard.force_restore_overrides = true;
            } else if guard.config.general.operating_mode == OperatingMode::MonitoringOnly {
                guard.config.general.operating_mode = OperatingMode::Adaptive;
            }
            if let Err(e) = save_config_atomic(&guard.config_path, &guard.config) {
                return IpcResponse::err("persist_failed", &e);
            }
            guard.snapshot.activation_tier = tier;
            guard.snapshot.operating_mode = guard.config.general.operating_mode;
            logger.log("INFO", "ipc", &format!("ActivationTier set to {:?}", tier));
            IpcResponse::empty_ok("activation_tier_updated")
        }
        IpcRequest::SetSystemProfileMode { mode } => {
            // Strictly independent: NEVER mutates ActivationTier
            guard.config.general.system_profile_mode = mode;
            guard.config_dirty = true;
            if mode == crate::types::SystemProfileMode::Disabled {
                guard.force_restore_overrides = true;
            }
            if let Err(e) = save_config_atomic(&guard.config_path, &guard.config) {
                return IpcResponse::err("persist_failed", &e);
            }
            guard.snapshot.system_profile_mode = mode;
            guard.snapshot.active_system_profile = mode;
            logger.log(
                "INFO",
                "ipc",
                &format!("SystemProfileMode set to {:?}", mode),
            );
            IpcResponse::empty_ok("system_profile_mode_updated")
        }
        IpcRequest::SetDisableAllTweaks { disabled } => {
            guard.config.general.disable_all_tweaks = disabled;
            guard.config_dirty = true;
            if disabled {
                guard.force_restore_overrides = true;
            }
            if let Err(e) = save_config_atomic(&guard.config_path, &guard.config) {
                return IpcResponse::err("persist_failed", &e);
            }
            guard.snapshot.disable_all_tweaks = disabled;
            logger.log(
                "WARN",
                "safety",
                &format!("Master disable_all_tweaks set to {}", disabled),
            );
            IpcResponse::empty_ok("disable_all_tweaks_updated")
        }
        IpcRequest::SetMacroConfig { macro_orch } => {
            if !macro_orch.saturation_multiplier.is_finite()
                || !(0.5..=2.0).contains(&macro_orch.saturation_multiplier)
            {
                return IpcResponse::err(
                    "invalid_macro_config",
                    "saturation_multiplier must be finite in 0.5..=2.0",
                );
            }
            // Keep Smart Charge Guard and Display Saturation Override strictly locked
            let mut safe_macro = macro_orch;
            safe_macro.charge_hold_enabled = false;
            safe_macro.enable_saturation_override = false;
            safe_macro.saturation_multiplier = 1.0;
            guard.config.macro_orch = safe_macro;
            guard.config_dirty = true;
            if let Err(e) = save_config_atomic(&guard.config_path, &guard.config) {
                return IpcResponse::err("persist_failed", &e);
            }
            logger.log("INFO", "ipc", "Macro orchestration config updated");
            IpcResponse::empty_ok("macro_config_updated")
        }
        IpcRequest::GetJournalStatus => IpcResponse::Ok {
            protocol_version: PROTOCOL_VERSION,
            message: None,
            snapshot: None,
            config: None,
            games: None,
            logs: None,
            sessions: None,
            scorecards: None,
            hardware: None,
            journal_summary: Some(guard.snapshot.journal_summary.clone()),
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
        },
        IpcRequest::GetMacroCapabilities => IpcResponse::Ok {
            protocol_version: PROTOCOL_VERSION,
            message: None,
            snapshot: None,
            config: None,
            games: None,
            logs: None,
            sessions: None,
            scorecards: None,
            hardware: None,
            journal_summary: None,
            macro_caps: Some(guard.snapshot.macro_caps.clone()),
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
        },
        IpcRequest::GetHardwareReport => IpcResponse::Ok {
            protocol_version: PROTOCOL_VERSION,
            message: None,
            snapshot: None,
            config: None,
            games: None,
            logs: None,
            sessions: None,
            scorecards: None,
            hardware: Some(guard.hardware.clone()),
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
        },
        IpcRequest::ExportDiagnosticReport => {
            let report = serde_json::json!({
                "snapshot": guard.snapshot,
                "hardware": guard.hardware,
                "sessions": guard.sessions,
                "scorecards": guard.scorecards,
                "recent_logs": logger.tail(150),
            });
            let dir = PathBuf::from(&guard.config.general.diagnostics_dir);
            let ts = guard.snapshot.timestamp_ms;
            drop(guard);
            let json = serde_json::to_string_pretty(&report).unwrap_or_default();
            let _ = fs::create_dir_all(&dir);
            let out_path = dir.join(format!("garnet_fas_report_{}.json", ts));
            match fs::write(&out_path, &json) {
                Ok(_) => IpcResponse::Ok {
                    protocol_version: PROTOCOL_VERSION,
                    message: Some("diagnostic_exported".to_string()),
                    snapshot: None,
                    config: None,
                    games: None,
                    logs: None,
                    sessions: None,
                    scorecards: None,
                    hardware: None,
                    journal_summary: None,
                    macro_caps: None,
                    exported_path: Some(out_path.to_string_lossy().to_string()),
                    exported_json: Some(json),
                    total_sessions: None,
                    session_detail: None,
                    active_session: None,
                    chunk: None,
                    storage_status: None,
                    has_more: None,
                    snapshot_max_started_ms: None,
                    snapshot_max_session_id: None,
                },
                Err(e) => IpcResponse::err("export_failed", &e.to_string()),
            }
        }
        IpcRequest::SafeDisable => {
            guard.config.general.operating_mode = OperatingMode::Disabled;
            guard.snapshot.operating_mode = OperatingMode::Disabled;
            guard.config_dirty = true;
            guard.force_restore_overrides = true;
            let _ = save_config_atomic(&guard.config_path, &guard.config);
            logger.log(
                "WARN",
                "safety",
                "SafeDisable requested via IPC; releasing all overrides",
            );
            IpcResponse::empty_ok("safe_disabled")
        }
        IpcRequest::ListSessionsPaged {
            offset,
            limit,
            before_started_ms,
            before_session_id,
            snapshot_max_started_ms,
            snapshot_max_session_id,
        } => {
            if let Some(ref sid) = before_session_id {
                if !validate_session_id(sid) {
                    return IpcResponse::err("invalid_cursor", "Invalid before_session_id");
                }
            }
            if let Some(ref sid) = snapshot_max_session_id {
                if !validate_session_id(sid) {
                    return IpcResponse::err("invalid_cursor", "Invalid snapshot_max_session_id");
                }
            }
            let sessions_dir = PathBuf::from(&guard.config.general.diagnostics_dir).join("sessions");
            drop(guard);
            let before = match (before_started_ms, before_session_id.as_deref()) {
                (Some(ts), Some(sid)) => Some((ts, sid)),
                (None, None) => None,
                _ => {
                    return IpcResponse::err(
                        "invalid_cursor",
                        "before_started_ms and before_session_id must be provided together",
                    );
                }
            };
            let snap_max = match (snapshot_max_started_ms, snapshot_max_session_id.as_deref()) {
                (Some(ts), Some(sid)) => Some((ts, sid)),
                (None, None) => None,
                _ => {
                    return IpcResponse::err(
                        "invalid_cursor",
                        "snapshot_max_started_ms and snapshot_max_session_id must be provided together",
                    );
                }
            };
            let rec = SessionRecorder::new(sessions_dir);
            let (page, total, has_more_val, max_ts, max_sid) = rec.list_sessions_cursor(
                offset,
                limit.clamp(1, MAX_IPC_PAGE_LIMIT),
                snap_max,
                before,
            );
            let mut resp = ok_response();
            if let IpcResponse::Ok {
                ref mut sessions,
                ref mut total_sessions,
                ref mut has_more,
                ref mut snapshot_max_started_ms,
                ref mut snapshot_max_session_id,
                ..
            } = resp
            {
                *sessions = Some(page);
                *total_sessions = Some(total);
                *has_more = Some(has_more_val);
                *snapshot_max_started_ms = max_ts;
                *snapshot_max_session_id = max_sid;
            }
            resp
        }
        IpcRequest::GetActiveSession => {
            let mut resp = ok_response();
            if let IpcResponse::Ok {
                ref mut active_session,
                ..
            } = resp
            {
                *active_session = Some(guard.active_session.clone());
            }
            resp
        }
        IpcRequest::StartManualSession { package } => {
            if let Err(msg) = validate_package_name(&package) {
                return IpcResponse::err("invalid_package", &msg);
            }
            if !guard.games.games.iter().any(|g| g.enabled && g.package == package) {
                return IpcResponse::err(
                    "game_not_configured",
                    "Package is not an enabled configured game",
                );
            }
            if !guard.config.general.record_sessions
                || guard.config.general.session_recording_mode == SessionRecordingMode::Disabled
            {
                return IpcResponse::err(
                    "recording_disabled",
                    "Session recording is disabled in settings",
                );
            }
            if guard.active_session.session_id.is_some() {
                return IpcResponse::err(
                    "session_already_active",
                    "A recording session is already active",
                );
            }
            if guard.pending_manual_start_pkg.is_some() {
                return IpcResponse::err(
                    "start_already_pending",
                    "A manual recording start request is already pending",
                );
            }
            guard.pending_manual_start_pkg = Some(package.clone());
            guard.active_session.last_recording_error = None;
            logger.log(
                "INFO",
                "recorder",
                &format!("Manual match recording requested (pending) for {}", package),
            );
            IpcResponse::empty_ok("manual_start_pending")
        }
        IpcRequest::StopManualSession { session_id } => {
            if let Some(ref sid) = session_id {
                if !validate_session_id(sid) {
                    return IpcResponse::err("invalid_session_id", "Invalid session_id");
                }
            }
            if guard.pending_manual_stop_id.is_some() {
                return IpcResponse::empty_ok("already_stopping");
            }
            if guard.active_session.session_id.is_none() {
                return IpcResponse::empty_ok("already_stopped");
            }
            if guard.active_session.qualification_source.as_deref() != Some("user_declared_match")
            {
                return IpcResponse::err(
                    "not_manual_session",
                    "Active session is automatic; cannot stop with manual-only stop command",
                );
            }
            if let Some(ref req_sid) = session_id {
                if guard.active_session.session_id.as_deref() != Some(req_sid.as_str()) {
                    return IpcResponse::err(
                        "session_id_mismatch",
                        "Requested session_id does not match active manual session",
                    );
                }
            }
            guard.pending_manual_stop_id = Some(session_id);
            logger.log("INFO", "recorder", "Manual match recording stop pending");
            IpcResponse::empty_ok("manual_stop_pending")
        }
        IpcRequest::SetSessionRecordingMode {
            record_sessions,
            mode,
        } => {
            // Strictly independent: NEVER modifies operating_mode, activation_tier, or hardware permissions.
            guard.config.general.record_sessions = record_sessions;
            guard.config.general.session_recording_mode = mode;
            guard.config_dirty = true;
            if let Err(e) = save_config_atomic(&guard.config_path, &guard.config) {
                return IpcResponse::err("persist_failed", &e);
            }
            guard.snapshot.session_recording_mode = mode;
            guard.active_session.record_sessions = record_sessions;
            guard.active_session.recording_mode = mode;
            logger.log(
                "INFO",
                "recorder",
                &format!(
                    "Session recording settings updated: enabled={}, mode={:?}",
                    record_sessions, mode
                ),
            );
            IpcResponse::empty_ok("recording_mode_updated")
        }
        IpcRequest::GetSessionDetail { session_id } => {
            if !validate_session_id(&session_id) {
                return IpcResponse::err("invalid_session_id", "Invalid session_id");
            }
            let sessions_dir = PathBuf::from(&guard.config.general.diagnostics_dir).join("sessions");
            drop(guard);
            let rec = SessionRecorder::new(sessions_dir);
            let Some(detail) = rec.get_session_detail(&session_id) else {
                return IpcResponse::err("not_found", "Session not found");
            };
            let mut resp = ok_response();
            if let IpcResponse::Ok {
                ref mut session_detail,
                ..
            } = resp
            {
                *session_detail = Some(detail);
            }
            resp
        }
        IpcRequest::ReadSessionChunk {
            session_id,
            file_kind,
            offset,
            max_bytes,
        } => {
            if !validate_session_id(&session_id) {
                return IpcResponse::err("invalid_session_id", "Invalid session_id");
            }
            let sessions_dir = PathBuf::from(&guard.config.general.diagnostics_dir).join("sessions");
            drop(guard);
            let file_name = match file_kind.as_str() {
                "csv" => format!("{}.csv", session_id),
                "intervals" => format!("{}_intervals.csv", session_id),
                "json" => format!("{}.json", session_id),
                _ => {
                    return IpcResponse::err(
                        "invalid_file_kind",
                        "file_kind must be csv, intervals, or json",
                    );
                }
            };
            let target = sessions_dir.join(file_name);
            let (total_bytes, eof, data, csv_schema) =
                match read_file_chunk_bounded(&target, offset, max_bytes) {
                    Ok(v) => v,
                    Err((code, msg)) => return IpcResponse::err(code, &msg),
                };
            let mut resp = ok_response();
            if let IpcResponse::Ok { ref mut chunk, .. } = resp {
                *chunk = Some(SessionChunkPayload {
                    session_id,
                    file_kind,
                    offset,
                    total_bytes,
                    eof,
                    data_base64: base64_encode(&data),
                    csv_schema,
                });
            }
            resp
        }
        IpcRequest::ReadLogChunk { offset, max_bytes } => {
            let log_path = PathBuf::from(&guard.config.general.diagnostics_dir).join("garnet-fasd.log");
            drop(guard);
            let (total_bytes, eof, data, _) =
                match read_file_chunk_bounded(&log_path, offset, max_bytes) {
                    Ok(v) => v,
                    Err((code, msg)) => return IpcResponse::err(code, &msg),
                };
            let mut resp = ok_response();
            if let IpcResponse::Ok { ref mut chunk, .. } = resp {
                *chunk = Some(SessionChunkPayload {
                    session_id: "diagnostics".to_string(),
                    file_kind: "log".to_string(),
                    offset,
                    total_bytes,
                    eof,
                    data_base64: base64_encode(&data),
                    csv_schema: None,
                });
            }
            resp
        }
        IpcRequest::GetRecordingStorageStatus => {
            let sessions_dir = PathBuf::from(&guard.config.general.diagnostics_dir).join("sessions");
            drop(guard);
            let st = check_storage_status(
                &sessions_dir,
                MAX_SESSION_STORAGE_BYTES,
                MIN_FREE_STORAGE_BYTES,
                None,
            );
            let mut resp = ok_response();
            if let IpcResponse::Ok {
                ref mut storage_status,
                ..
            } = resp
            {
                *storage_status = Some(st);
            }
            resp
        }
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
