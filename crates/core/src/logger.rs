//! logger.rs —— 轻量本地滚动日志（<数据目录>/cache/app.log，上限 200KB）

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
static LOG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

pub fn init(log_file: PathBuf) {
    if let Some(dir) = log_file.parent() { let _ = fs::create_dir_all(dir); }
    let _ = LOG_PATH.set(log_file);
}

pub fn write_line(level: &str, module: &str, msg: &str) {
    let Some(path) = LOG_PATH.get() else { return };
    let _g = LOG_LOCK.get_or_init(|| Mutex::new(())).lock().unwrap_or_else(|e| e.into_inner());
    if fs::metadata(path).is_ok_and(|m| m.len() >= 200 * 1024) {
        let old = path.with_extension("log.old");
        let _ = fs::remove_file(&old);
        let _ = fs::rename(path, &old);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{}] [{}] [{}] {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), level, module, msg);
    }
}

pub fn info(m: &str, msg: impl AsRef<str>) { write_line("INFO", m, msg.as_ref()); }
pub fn warn(m: &str, msg: impl AsRef<str>) { write_line("WARN", m, msg.as_ref()); }
pub fn error(m: &str, msg: impl AsRef<str>) { write_line("ERROR", m, msg.as_ref()); }
