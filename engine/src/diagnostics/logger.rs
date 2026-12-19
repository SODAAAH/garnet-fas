use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone)]
pub struct RingLogger {
    lines: Arc<Mutex<VecDeque<String>>>,
    file_path: Option<PathBuf>,
    max_lines: usize,
}

impl RingLogger {
    pub fn new(log_path: Option<PathBuf>, max_lines: usize) -> Self {
        if let Some(ref p) = log_path {
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
        }
        Self {
            lines: Arc::new(Mutex::new(VecDeque::with_capacity(max_lines))),
            file_path: log_path,
            max_lines,
        }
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
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) {
                let _ = writeln!(f, "{}", entry);
            }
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
