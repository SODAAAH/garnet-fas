use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// Default rotation cap (`2 MiB`). Existing logs are preserved intact until growth crosses
/// this threshold; rotation renames active log to `.log.1` instead of truncating in place.
pub const DEFAULT_LOG_MAX_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Clone)]
pub struct RingLogger {
    lines: Arc<Mutex<VecDeque<String>>>,
    file_path: Option<PathBuf>,
    max_lines: usize,
    max_file_bytes: u64,
}

impl RingLogger {
    pub fn new(log_path: Option<PathBuf>, max_lines: usize) -> Self {
        Self::with_max_bytes(log_path, max_lines, DEFAULT_LOG_MAX_BYTES)
    }

    pub fn with_max_bytes(log_path: Option<PathBuf>, max_lines: usize, max_file_bytes: u64) -> Self {
        if let Some(ref p) = log_path {
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
        }
        Self {
            lines: Arc::new(Mutex::new(VecDeque::with_capacity(max_lines))),
            file_path: log_path,
            max_lines,
            max_file_bytes,
        }
    }

    pub fn file_path(&self) -> Option<&Path> {
        self.file_path.as_deref()
    }

    pub fn log(&self, level: &str, tag: &str, msg: &str) {
        let ts = now_secs();
        let entry = format!("[{}][{}][{}] {}", ts, level, tag, msg);
        if let Ok(mut guard) = self.lines.lock() {
            if guard.len() >= self.max_lines {
                guard.pop_front();
            }
            guard.push_back(entry.clone());
        }
        if let Some(ref p) = self.file_path {
            self.rotate_if_needed(p, entry.len() as u64 + 1);
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) {
                let _ = writeln!(f, "{}", entry);
            }
        }
    }

    fn rotate_if_needed(&self, path: &Path, incoming_bytes: u64) {
        if self.max_file_bytes == 0 {
            return;
        }
        let Ok(meta) = fs::metadata(path) else {
            return;
        };
        if meta.len().saturating_add(incoming_bytes) > self.max_file_bytes {
            let rotated = path.with_extension("log.1");
            let _ = fs::rename(path, rotated);
        }
    }

    pub fn tail(&self, count: usize) -> Vec<String> {
        let Ok(guard) = self.lines.lock() else {
            return Vec::new();
        };
        let n = count.min(guard.len());
        guard.iter().skip(guard.len() - n).cloned().collect()
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
