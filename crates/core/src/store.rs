//! store.rs —— 本地数据与配置（统一 JsonCache + 原子批量刷盘 + 内存头像缓存）

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use base64::Engine as _;
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const APP_NAME: &str = "Q账房";
pub const APP_NAME_TEST: &str = "Q账房-测试";

pub fn is_test_edition() -> bool {
    std::env::var("QQV_EDITION_TEST").is_ok()
        || std::env::current_exe().ok()
            .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().contains("测试")))
            .unwrap_or(false)
}

pub fn app_name() -> &'static str { if is_test_edition() { APP_NAME_TEST } else { APP_NAME } }
fn lock_ok<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
fn stat_lock() -> &'static Mutex<()> { static L: OnceLock<Mutex<()>> = OnceLock::new(); L.get_or_init(|| Mutex::new(())) }

pub fn data_dir() -> PathBuf {
    if let Ok(over) = std::env::var("QQWALLET_HOME") {
        let p = PathBuf::from(over);
        if !p.as_os_str().is_empty() && std::fs::create_dir_all(&p).is_ok() { return p; }
    }
    let name = app_name();
    let mut dirs: Vec<PathBuf> = ["APPDATA", "LOCALAPPDATA"].iter()
        .filter_map(|k| std::env::var(k).ok().map(|v| PathBuf::from(v).join(name))).collect();
    if let Ok(v) = std::env::var("USERPROFILE") { dirs.push(PathBuf::from(v).join(format!(".{name}"))); }
    dirs.push(std::env::temp_dir().join(name));
    for d in dirs {
        if std::fs::create_dir_all(&d).is_ok() {
            let probe = d.join(".write_test");
            if std::fs::write(&probe, b"ok").is_ok() { let _ = std::fs::remove_file(&probe); return d; }
        }
    }
    std::env::temp_dir()
}

pub fn atomic_write_json(path: &Path, obj: &Value) -> std::io::Result<()> {
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
    let tmp = path.with_extension(format!("tmp-{:08x}", rand::thread_rng().gen::<u32>()));
    {
        let mut f = std::fs::File::create(&tmp)?;
        let text = serde_json::to_string_pretty(obj).map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        f.write_all(text.as_bytes())?;
        f.flush()?;
        f.sync_all()?;
    }
    let mut last_err = None;
    for attempt in 0..4 {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                if attempt < 3 { std::thread::sleep(std::time::Duration::from_millis(20 * (attempt + 1))); }
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(last_err.unwrap_or_else(|| std::io::Error::new(std::io::ErrorKind::Other, "rename failed")))
}

pub fn load_json(path: &Path, default: Value) -> Value {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(default)
}

pub fn default_config() -> Value {
    json!({
        "concurrency": 3, "interval": 1.2, "auto_query_on_start": false, "keepalive_hours": 0,
        "cache_profile": true, "close_to_tray": true, "request_timeout": 15,
        "history_keep_days": 0, "palette": "navy"
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AccountData {
    pub uid: String,
    pub cookie: String,
    pub qq: String,
    pub nickname: String,
    pub remark: String,
    pub last_ts: i64,
    pub last_error: String,
    pub last_note: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

fn merge_snapshot_obj(dst: &mut serde_json::Map<String, Value>, src: &serde_json::Map<String, Value>) {
    if !dst.contains_key("first_qb") {
        if let Some(old) = dst.get("qb").filter(|v| !v.is_null()).cloned() {
            if src.get("qb").is_some_and(|v| !v.is_null()) { dst.insert("first_qb".into(), old); }
        }
    }
    for (k, v) in src {
        if v.is_null() || (k == "nickname" && v.as_str() == Some("")) || (k == "first_qb" && dst.contains_key("first_qb")) { continue; }
        dst.insert(k.clone(), v.clone());
    }
}

fn normalize_history_rows(rows: &mut Vec<Value>) {
    let mut by_date: BTreeMap<String, Value> = BTreeMap::new();
    for item in rows.drain(..) {
        let date = item.get("date").and_then(|d| d.as_str()).unwrap_or("").to_string();
        if date.is_empty() { continue; }
        match by_date.get_mut(&date) {
            Some(ex) => if let (Some(d), Some(s)) = (ex.as_object_mut(), item.as_object()) { merge_snapshot_obj(d, s); },
            None => { by_date.insert(date, item); }
        }
    }
    *rows = by_date.into_values().collect();
}

fn normalize_history_root(mut raw: Value) -> Value {
    let Some(accts) = raw.get_mut("accounts").and_then(|a| a.as_object_mut()) else { return json!({ "accounts": {} }); };
    for rows in accts.values_mut() {
        if let Some(arr) = rows.as_array_mut() { normalize_history_rows(arr); }
    }
    raw
}

/// 统一懒加载 + 脏标缓冲 JSON 缓存（避免 history / profile / last_results 三份重复样板）
struct JsonCache {
    path: PathBuf,
    data: Mutex<Option<Value>>,
    dirty: AtomicBool,
    norm: fn(Value) -> Value,
}

impl JsonCache {
    fn new(path: PathBuf, norm: fn(Value) -> Value) -> Self {
        Self { path, data: Mutex::new(None), dirty: AtomicBool::new(false), norm }
    }
    fn ensure<'a>(&self, g: &'a mut Option<Value>) -> &'a mut Value {
        if g.is_none() { *g = Some((self.norm)(load_json(&self.path, json!({})))); }
        g.as_mut().unwrap()
    }
    fn read<R>(&self, f: impl FnOnce(&Value) -> R) -> R {
        let mut g = lock_ok(&self.data);
        f(self.ensure(&mut g))
    }
    fn write<R>(&self, flush: bool, tag: &str, f: impl FnOnce(&mut Value) -> R) -> R {
        let _dg = if flush { Some(lock_ok(stat_lock())) } else { None };
        let mut g = lock_ok(&self.data);
        let v = self.ensure(&mut g);
        let out = f(v);
        if flush {
            if let Err(e) = atomic_write_json(&self.path, v) {
                crate::logger::error("store", format!("save {tag} failed: {e}"));
                self.dirty.store(true, Ordering::SeqCst);
            } else {
                self.dirty.store(false, Ordering::SeqCst);
            }
        } else {
            self.dirty.store(true, Ordering::SeqCst);
        }
        out
    }
    fn flush_locked(&self, tag: &str) {
        if !self.dirty.load(Ordering::SeqCst) { return; }
        let g = lock_ok(&self.data);
        if let Some(v) = g.as_ref() {
            match atomic_write_json(&self.path, v) {
                Ok(()) => self.dirty.store(false, Ordering::SeqCst),
                Err(e) => crate::logger::error("store", format!("flush {tag} failed: {e}")),
            }
        }
    }
    fn replace(&self, val: Value) -> std::io::Result<()> {
        let _dg = lock_ok(stat_lock());
        let norm = (self.norm)(val);
        atomic_write_json(&self.path, &norm)?;
        *lock_ok(&self.data) = Some(norm);
        self.dirty.store(false, Ordering::SeqCst);
        Ok(())
    }
    fn remove_key_locked(&self, nested: Option<&str>, key: &str) {
        let mut g = lock_ok(&self.data);
        let v = self.ensure(&mut g);
        let map = match nested {
            Some(sub) => v.get_mut(sub).and_then(|x| x.as_object_mut()),
            None => v.as_object_mut(),
        };
        if map.is_some_and(|m| m.remove(key).is_some()) {
            let _ = atomic_write_json(&self.path, v);
            self.dirty.store(false, Ordering::SeqCst);
        }
    }
}

fn ensure_obj(v: Value) -> Value { if v.is_object() { v } else { json!({}) } }

pub struct Store {
    pub base: PathBuf,
    pub config_file: PathBuf,
    pub accounts_file: PathBuf,
    pub history_file: PathBuf,
    pub cache_dir: PathBuf,
    pub avatar_dir: PathBuf,
    pub profile_file: PathBuf,
    config_cache: Mutex<Option<Value>>,
    history: JsonCache,
    profile: JsonCache,
    last_results: JsonCache,
    avatar_cache: Mutex<HashMap<String, String>>,
    avatar_gen: AtomicU64,
}

impl Store {
    pub fn new(base: Option<PathBuf>) -> Self {
        let base = base.unwrap_or_else(data_dir);
        let cache_dir = base.join("cache");
        let avatar_dir = cache_dir.join("avatars");
        let _ = std::fs::create_dir_all(&avatar_dir);
        crate::logger::init(cache_dir.join("app.log"));
        let history_file = base.join("history.json");
        let profile_file = cache_dir.join("profile.json");
        let last_file = cache_dir.join("last_results.json");
        Self {
            config_file: base.join("config.json"),
            accounts_file: base.join("accounts.json"),
            history: JsonCache::new(history_file.clone(), normalize_history_root),
            profile: JsonCache::new(profile_file.clone(), ensure_obj),
            last_results: JsonCache::new(last_file, ensure_obj),
            history_file, profile_file, cache_dir, avatar_dir, base,
            config_cache: Mutex::new(None),
            avatar_cache: Mutex::new(HashMap::new()),
            avatar_gen: AtomicU64::new(1),
        }
    }

    pub fn load_config(&self) -> Value {
        let mut g = lock_ok(&self.config_cache);
        if let Some(c) = g.as_ref() { return c.clone(); }
        let mut cfg = default_config();
        if let (Value::Object(dst), Value::Object(loaded)) = (&mut cfg, load_json(&self.config_file, json!({}))) {
            dst.extend(loaded);
        }
        *g = Some(cfg.clone());
        cfg
    }

    pub fn save_config(&self, cfg: &Value) -> std::io::Result<()> {
        let _g = lock_ok(stat_lock());
        atomic_write_json(&self.config_file, cfg)?;
        *lock_ok(&self.config_cache) = Some(cfg.clone());
        Ok(())
    }

    pub fn load_accounts(&self) -> Vec<AccountData> {
        load_json(&self.accounts_file, json!([])).as_array()
            .map(|a| a.iter().filter_map(|v| serde_json::from_value(v.clone()).ok()).collect())
            .unwrap_or_default()
    }

    pub fn save_accounts(&self, accounts: &[AccountData]) -> std::io::Result<()> {
        let _g = lock_ok(stat_lock());
        let v = serde_json::to_value(accounts).map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        atomic_write_json(&self.accounts_file, &v)
    }

    pub fn with_history<F: FnOnce(&Value) -> R, R>(&self, f: F) -> R { self.history.read(f) }
    pub fn load_history(&self) -> Value { self.history.read(Clone::clone) }
    pub fn save_history(&self, history: &Value) -> std::io::Result<()> { self.history.replace(history.clone()) }
    pub fn record_snapshot(&self, uid: &str, date_str: &str, snapshot: &Value) -> bool {
        self.record_snapshot_buffered(uid, date_str, snapshot, true)
    }

    pub fn record_snapshot_buffered(&self, uid: &str, date_str: &str, snapshot: &Value, flush: bool) -> bool {
        let keep = self.load_config().get("history_keep_days").and_then(|v| v.as_i64()).unwrap_or(0);
        self.history.write(flush, "history", |h| {
            let rows = h["accounts"].as_object_mut().unwrap()
                .entry(uid.to_string()).or_insert_with(|| json!([])).as_array_mut().unwrap();
            let mut snap = snapshot.clone();
            if let Value::Object(m) = &mut snap { m.insert("date".into(), json!(date_str)); }
            let mut first_today = true;
            match rows.iter().position(|r| r.get("date").and_then(|d| d.as_str()) == Some(date_str)) {
                None => {
                    if let Value::Object(m) = &mut snap {
                        if !m.contains_key("first_qb") {
                            if let Some(qb) = m.get("qb").filter(|v| !v.is_null()).cloned() { m.insert("first_qb".into(), qb); }
                        }
                    }
                    rows.push(snap);
                    rows.sort_by(|a, b| a.get("date").and_then(|d| d.as_str()).unwrap_or("").cmp(b.get("date").and_then(|d| d.as_str()).unwrap_or("")));
                }
                Some(i) => {
                    first_today = false;
                    if let (Some(d), Some(s)) = (rows[i].as_object_mut(), snap.as_object()) { merge_snapshot_obj(d, s); }
                }
            }
            if keep > 0 && rows.len() > keep as usize { rows.drain(0..rows.len() - keep as usize); }
            first_today
        })
    }

    pub fn history_rows(&self, uid: &str) -> Vec<Value> {
        self.with_history(|h| h.get("accounts").and_then(|a| a.get(uid)).and_then(|v| v.as_array()).cloned().unwrap_or_default())
    }

    pub fn load_profile(&self, uid: &str) -> Value {
        self.profile.read(|d| d.get(uid).cloned().unwrap_or_else(|| json!({})))
    }

    pub fn save_profile_buffered(&self, uid: &str, info: &Value, flush: bool) {
        self.profile.write(flush, "profile", |data| {
            let entry = data.as_object_mut().unwrap().entry(uid.to_string()).or_insert_with(|| json!({}));
            if let (Some(dst), Some(src)) = (entry.as_object_mut(), info.as_object()) {
                for (k, v) in src { if !v.is_null() && v.as_str() != Some("") { dst.insert(k.clone(), v.clone()); } }
                dst.insert("ts".into(), json!(now_ts()));
            }
        });
    }

    pub fn clear_profiles(&self) { let _ = self.profile.replace(json!({})); }

    pub fn save_last_result_buffered(&self, uid: &str, res: &crate::client::WalletResult, flush: bool) {
        if let Ok(entry) = serde_json::to_value(res) {
            self.last_results.write(flush, "last_results", |d| { d.as_object_mut().unwrap().insert(uid.to_string(), entry); });
        }
    }

    pub fn load_last_results(&self) -> BTreeMap<String, Value> {
        self.last_results.read(|d| d.as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default())
    }

    pub fn flush_all(&self) {
        let _g = lock_ok(stat_lock());
        self.history.flush_locked("history");
        self.last_results.flush_locked("last_results");
        self.profile.flush_locked("profile");
    }

    pub fn import_backup(&self, payload: &Value) -> Result<(usize, usize), String> {
        let imported: Vec<AccountData> = payload.get("accounts").and_then(|v| v.as_array())
            .ok_or("备份文件缺少 accounts 数组")?
            .iter().filter_map(|v| serde_json::from_value(v.clone()).ok()).collect();
        let _g = lock_ok(stat_lock());
        let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();
        for src in [&self.accounts_file, &self.history_file] {
            if src.exists() { let _ = std::fs::copy(src, src.with_extension(format!("json.bak-{stamp}"))); }
        }
        let mut current = self.load_accounts();
        let mut uid_map = HashMap::new();
        let mut merged = 0usize;
        for mut inc in imported {
            let inc_qq = crate::appauth::normalize_qq(&inc.qq);
            let pos = current.iter().position(|a| {
                (!inc_qq.is_empty() && crate::appauth::normalize_qq(&a.qq) == inc_qq)
                    || (!inc.uid.is_empty() && a.uid == inc.uid)
            });
            match pos {
                Some(i) => {
                    uid_map.insert(inc.uid.clone(), current[i].uid.clone());
                    if !inc.cookie.is_empty() && (current[i].cookie.is_empty() || inc.last_ts > current[i].last_ts) {
                        current[i].cookie = inc.cookie;
                    }
                    if current[i].nickname.is_empty() && !inc.nickname.is_empty() { current[i].nickname = inc.nickname; }
                    if current[i].remark.is_empty() && !inc.remark.is_empty() { current[i].remark = inc.remark; }
                }
                None => {
                    if inc.uid.is_empty() { inc.uid = new_uid(); }
                    uid_map.insert(inc.uid.clone(), inc.uid.clone());
                    current.push(inc);
                }
            }
            merged += 1;
        }
        atomic_write_json(&self.accounts_file, &serde_json::to_value(&current).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;

        let mut hrows = 0usize;
        if let Some(inc_hist) = payload.get("history").and_then(|h| h.get("accounts")).and_then(|a| a.as_object()) {
            let mut hc = lock_ok(&self.history.data);
            let h = self.history.ensure(&mut hc);
            if let Some(dst_accts) = h.get_mut("accounts").and_then(|a| a.as_object_mut()) {
                for (old_uid, rows_val) in inc_hist {
                    let Some(inc_rows) = rows_val.as_array() else { continue };
                    let target = uid_map.get(old_uid).cloned().unwrap_or_else(|| old_uid.clone());
                    let dst = dst_accts.entry(target).or_insert_with(|| json!([])).as_array_mut().unwrap();
                    hrows += inc_rows.len();
                    dst.extend(inc_rows.iter().cloned());
                    normalize_history_rows(dst);
                }
            }
            atomic_write_json(&self.history_file, h).map_err(|e| e.to_string())?;
            self.history.dirty.store(false, Ordering::SeqCst);
        }
        crate::logger::info("store", format!("import backup ok: accounts={merged}, history_rows={hrows}"));
        Ok((merged, hrows))
    }

    pub fn purge_account_data(&self, uid: &str) {
        let _g = lock_ok(stat_lock());
        self.history.remove_key_locked(Some("accounts"), uid);
        self.last_results.remove_key_locked(None, uid);
        self.profile.remove_key_locked(None, uid);
        let _ = std::fs::remove_file(self.avatar_path(uid, ".png"));
        if lock_ok(&self.avatar_cache).remove(uid).is_some() {
            self.avatar_gen.fetch_add(1, Ordering::SeqCst);
        }
    }

    pub fn avatar_gen(&self) -> u64 { self.avatar_gen.load(Ordering::SeqCst) }

    pub fn avatar_path(&self, uid: &str, ext: &str) -> PathBuf {
        let safe: String = uid.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
        self.avatar_dir.join(format!("{safe}{ext}"))
    }

    pub fn has_avatar(&self, uid: &str) -> bool {
        if let Some(url) = lock_ok(&self.avatar_cache).get(uid) { return !url.is_empty(); }
        self.avatar_path(uid, ".png").exists()
    }

    pub fn avatar_data_url(&self, uid: &str) -> String {
        if let Some(url) = lock_ok(&self.avatar_cache).get(uid) { return url.clone(); }
        let url = std::fs::read(self.avatar_path(uid, ".png")).ok()
            .map(|b| format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&b)))
            .unwrap_or_default();
        lock_ok(&self.avatar_cache).insert(uid.to_string(), url.clone());
        url
    }

    pub fn save_avatar(&self, uid: &str, data: &[u8], ext: &str) -> PathBuf {
        let p = self.avatar_path(uid, ext);
        if std::fs::write(&p, data).is_ok() {
            if ext == ".png" {
                let url = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(data));
                lock_ok(&self.avatar_cache).insert(uid.to_string(), url);
                self.avatar_gen.fetch_add(1, Ordering::SeqCst);
            }
            p
        } else { PathBuf::new() }
    }

    pub fn clear_avatars(&self) {
        let _ = std::fs::remove_dir_all(&self.avatar_dir);
        let _ = std::fs::create_dir_all(&self.avatar_dir);
        lock_ok(&self.avatar_cache).clear();
        self.avatar_gen.fetch_add(1, Ordering::SeqCst);
    }
}

pub fn now_ts() -> i64 { chrono::Local::now().timestamp() }

pub fn today_str(ts: Option<i64>) -> String {
    ts.and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%d").to_string())
}

pub fn new_uid() -> String {
    format!("acct_{}_{:06x}", chrono::Local::now().timestamp_millis(), rand::thread_rng().gen_range(0..0xFF_FFFFu32))
}
