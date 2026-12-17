//! engine.rs —— 多账号并发查询引擎（Condvar 零轮询取消 + 单遍图表扫描 + 批量落盘）

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Duration;

use serde_json::{json, Value};

use super::client::{self, QErr, WalletResult};
use super::net::Session;
use super::stats::{self, Delta, Summary};
use super::store::{new_uid, today_str, AccountData, Store};

fn read_ok<T>(l: &RwLock<T>) -> RwLockReadGuard<'_, T> { l.read().unwrap_or_else(|e| e.into_inner()) }
fn write_ok<T>(l: &RwLock<T>) -> RwLockWriteGuard<'_, T> { l.write().unwrap_or_else(|e| e.into_inner()) }
fn lock_ok<T>(l: &Mutex<T>) -> MutexGuard<'_, T> { l.lock().unwrap_or_else(|e| e.into_inner()) }

#[derive(Clone)]
pub struct Account {
    pub uid: String,
    pub cookie: String,
    pub qq: String,
    pub nickname: String,
    pub remark: String,
    pub last_ts: i64,
    pub last_error: String,
    pub last_note: String,
    pub extra: BTreeMap<String, Value>,
    pub result: Option<WalletResult>,
}

impl Account {
    pub fn from_data(d: &AccountData) -> Self {
        Self {
            uid: if d.uid.is_empty() { new_uid() } else { d.uid.clone() },
            cookie: d.cookie.clone(), qq: d.qq.clone(), nickname: d.nickname.clone(),
            remark: d.remark.clone(), last_ts: d.last_ts, last_error: d.last_error.clone(),
            last_note: d.last_note.clone(), extra: d.extra.clone(), result: None,
        }
    }
    pub fn to_data(&self) -> AccountData {
        AccountData {
            uid: self.uid.clone(), cookie: self.cookie.clone(), qq: self.qq.clone(),
            nickname: self.nickname.clone(), remark: self.remark.clone(), last_ts: self.last_ts,
            last_error: self.last_error.clone(), last_note: self.last_note.clone(), extra: self.extra.clone(),
        }
    }
    pub fn display_name(&self) -> String {
        if !self.remark.is_empty() { return self.remark.clone(); }
        if !self.nickname.is_empty() { return self.nickname.clone(); }
        if !self.qq.is_empty() { return format!("QQ {}", self.qq); }
        "新账号".into()
    }
    pub fn status(&self) -> (String, &'static str) {
        if !self.last_error.is_empty() { return ("cookie 已过期".into(), "bad"); }
        let Some(r) = &self.result else {
            return if !self.last_note.is_empty() { ("获取失败，稍后重试".into(), "warn") } else { ("尚未查询".into(), "idle") };
        };
        let auth_expired = r.errors.get("qb").is_some_and(|e| ["1018", "101", "过期", "凭据"].iter().any(|k| e.contains(k)));
        let exp = |t: &str| if auth_expired { "cookie 已过期" } else { t }.to_string();
        match (r.qb.is_none(), r.score.is_none()) {
            (true, true) => return (exp("Q币/信用分未取到"), "bad"),
            (true, false) => return (exp("Q币获取失败"), "bad"),
            (false, true) => return ("信用分待刷新".into(), "warn"),
            (false, false) => {}
        }
        if !r.pay_ok { return (exp("Q币本次未取到"), "warn"); }
        if !r.credit_ok { return ("信用分本次未取到".into(), "warn"); }
        if !self.last_note.is_empty() { return ("本次未取到，显示上次数据".into(), "warn"); }
        if !r.errors.is_empty() {
            let labs: Vec<&str> = r.errors.keys().map(|k| match k.as_str() { "credit" => "信用分", "qb" => "Q币", "qqinfo" => "QQ资料", _ => "接口" }).collect();
            return (format!("部分接口失败：{}", labs.join("/")), "warn");
        }
        ("全部正常".into(), "ok")
    }
}

#[derive(Clone)]
pub enum EngineEvent {
    OneDone { uid: String, result: Box<WalletResult> },
    OneError { uid: String, message: String },
    OneNote { uid: String, message: String },
    Progress { done: usize, total: usize },
    Finished { ok: usize, bad: usize },
}
pub type Emit<'a> = &'a (dyn Fn(EngineEvent) + Send + Sync);

pub struct Manager {
    pub store: Arc<Store>,
    cfg: RwLock<Arc<Value>>,
    accounts: RwLock<Vec<Account>>,
    sessions: Mutex<HashMap<String, (String, Session)>>,
    cancel_flag: AtomicBool,
    cancel_cv: (Mutex<bool>, Condvar),
}

fn load_accounts_with_last(store: &Store) -> Vec<Account> {
    let mut accounts: Vec<Account> = store.load_accounts().iter().map(Account::from_data).collect();
    let last = store.load_last_results();
    for a in &mut accounts {
        if let Some(v) = last.get(&a.uid) {
            if let Ok(r) = serde_json::from_value::<WalletResult>(v.clone()) {
                if r.ts > a.last_ts { a.last_ts = r.ts; }
                if a.nickname.is_empty() && !r.nickname.is_empty() { a.nickname = r.nickname.clone(); }
                if a.qq.is_empty() && !r.qq.is_empty() { a.qq = r.qq.clone(); }
                a.result = Some(r);
            }
        }
    }
    accounts
}

impl Manager {
    pub fn new(store: Arc<Store>) -> Self {
        let cfg = store.load_config();
        let mut merged: Vec<Account> = Vec::new();
        let mut idx: HashMap<String, usize> = HashMap::new();
        let mut deduped = false;
        for a in load_accounts_with_last(&store) {
            let key = crate::appauth::normalize_qq(&a.qq);
            if key.is_empty() { merged.push(a); continue; }
            match idx.get(&key).copied() {
                Some(i) => {
                    deduped = true;
                    merged[i].cookie = crate::appauth::union_cookie(&merged[i].cookie, &a.cookie);
                    if merged[i].nickname.is_empty() { merged[i].nickname = a.nickname; }
                    if merged[i].qq.is_empty() { merged[i].qq = a.qq; }
                    if a.last_ts > merged[i].last_ts { merged[i].last_ts = a.last_ts; }
                    if merged[i].result.is_none() { merged[i].result = a.result; }
                }
                None => { idx.insert(key, merged.len()); merged.push(a); }
            }
        }
        if deduped { let _ = store.save_accounts(&merged.iter().map(Account::to_data).collect::<Vec<_>>()); }
        Self {
            store, cfg: RwLock::new(Arc::new(cfg)), accounts: RwLock::new(merged),
            sessions: Mutex::new(HashMap::new()),
            cancel_flag: AtomicBool::new(false),
            cancel_cv: (Mutex::new(false), Condvar::new()),
        }
    }

    pub fn reload_from_store(&self) {
        *write_ok(&self.accounts) = load_accounts_with_last(&self.store);
        lock_ok(&self.sessions).clear();
    }

    pub fn cancel_query(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
        *lock_ok(&self.cancel_cv.0) = true;
        self.cancel_cv.1.notify_all();
    }

    pub fn is_cancelled(&self) -> bool { self.cancel_flag.load(Ordering::SeqCst) }

    /// 可中断睡眠：取消时 Condvar 立即唤醒，零轮询唤醒开销
    fn sleep_cancellable(&self, ms: u64) -> bool {
        if ms == 0 || self.is_cancelled() { return self.is_cancelled(); }
        let g = lock_ok(&self.cancel_cv.0);
        if *g { return true; }
        let (g2, _) = self.cancel_cv.1.wait_timeout(g, Duration::from_millis(ms)).unwrap_or_else(|e| e.into_inner());
        *g2 || self.is_cancelled()
    }

    pub fn issue_uids(&self) -> Vec<String> {
        read_ok(&self.accounts).iter().filter(|a| matches!(a.status().1, "bad" | "warn")).map(|a| a.uid.clone()).collect()
    }

    pub fn cfg_arc(&self) -> Arc<Value> { Arc::clone(&read_ok(&self.cfg)) }
    pub fn cfg(&self) -> Value { (*self.cfg_arc()).clone() }
    pub fn save_config(&self, cfg: Value) {
        if let Err(e) = self.store.save_config(&cfg) { crate::logger::error("engine", format!("save_config failed: {e}")); }
        *write_ok(&self.cfg) = Arc::new(cfg);
    }
    pub fn with_accounts<F: FnOnce(&[Account]) -> R, R>(&self, f: F) -> R { f(&read_ok(&self.accounts)) }
    pub fn accounts(&self) -> Vec<Account> { read_ok(&self.accounts).clone() }
    pub fn account_count(&self) -> usize { read_ok(&self.accounts).len() }
    pub fn get(&self, uid: &str) -> Option<Account> { read_ok(&self.accounts).iter().find(|a| a.uid == uid).cloned() }

    pub fn add_account(&self, cookie: &str, qq: &str, nickname: &str, remark: &str) -> Account {
        let a = Account {
            uid: new_uid(), cookie: cookie.into(), qq: qq.into(), nickname: nickname.into(), remark: remark.into(),
            last_ts: 0, last_error: String::new(), last_note: String::new(), extra: Default::default(), result: None,
        };
        write_ok(&self.accounts).push(a.clone());
        self.save();
        a
    }

    pub fn remove_account(&self, uid: &str) {
        write_ok(&self.accounts).retain(|a| a.uid != uid);
        lock_ok(&self.sessions).remove(uid);
        self.store.purge_account_data(uid);
        self.save();
    }

    pub fn update_account(&self, uid: &str, f: &dyn Fn(&mut Account)) {
        if let Some(a) = write_ok(&self.accounts).iter_mut().find(|a| a.uid == uid) { f(a); }
        lock_ok(&self.sessions).remove(uid);
        self.save();
    }

    pub fn save(&self) {
        let data: Vec<AccountData> = read_ok(&self.accounts).iter().map(Account::to_data).collect();
        if let Err(e) = self.store.save_accounts(&data) { crate::logger::error("engine", format!("save_accounts failed: {e}")); }
    }

    pub fn flush_all(&self) { self.store.flush_all(); self.save(); }

    pub fn session_for(&self, uid: &str, cookie: &str) -> Session {
        let timeout = self.cfg_arc().get("request_timeout").and_then(|v| v.as_u64()).unwrap_or(15).max(1);
        let mut cache = lock_ok(&self.sessions);
        if let Some((c, s)) = cache.get(uid) {
            if c == cookie { let mut cl = s.clone(); cl.timeout = timeout; return cl; }
        }
        let s = Session::new(timeout, Some(cookie)).expect("建立 HTTP 会话失败");
        cache.insert(uid.to_string(), (cookie.to_string(), s.clone()));
        s
    }

    pub fn query_one(&self, acct: &Account) -> Result<(WalletResult, Session), QErr> {
        let mut s = self.session_for(&acct.uid, &acct.cookie);
        let cached = self.store.load_profile(&acct.uid);
        let has_avatar = self.store.has_avatar(&acct.uid);
        let have_profile = has_avatar || ["nickname", "avatar_url"].iter().any(|k| !cached.get(*k).and_then(|v| v.as_str()).unwrap_or("").is_empty());
        let cfg = self.cfg_arc();
        let timeout = cfg.get("request_timeout").and_then(|v| v.as_u64()).unwrap_or(15);
        let skip = have_profile && cfg.get("cache_profile").and_then(|v| v.as_bool()).unwrap_or(true);
        let res = client::query_all(&mut s, Some(&acct.qq), timeout, skip, Some(&cached), has_avatar)?;
        Ok((res, s))
    }

    pub fn apply_result(&self, uid: &str, res: &WalletResult) { self.apply_result_ex(uid, res, true); }

    fn apply_result_ex(&self, uid: &str, res: &WalletResult, flush: bool) {
        let merged = {
            let mut list = write_ok(&self.accounts);
            let mut out = res.clone();
            if let Some(a) = list.iter_mut().find(|a| a.uid == uid) {
                if let Some(p) = &a.result {
                    if out.qb.is_none() { out.qb = p.qb; }
                    if out.limit_qb.is_none() { out.limit_qb = p.limit_qb; }
                    if out.score.is_none() {
                        out.score = p.score; out.stars = p.stars; out.rank = p.rank; out.credit_mtime = p.credit_mtime;
                        if out.level.is_empty() { out.level = p.level.clone(); }
                    }
                    if out.white_status.is_none() {
                        out.white_status = p.white_status.clone();
                        if out.white_msg.is_empty() { out.white_msg = p.white_msg.clone(); }
                    }
                    if out.nickname.is_empty() { out.nickname = p.nickname.clone(); }
                    if out.gender.is_empty() { out.gender = p.gender.clone(); }
                    if out.region.is_empty() { out.region = p.region.clone(); }
                }
                a.result = Some(out.clone());
                if !out.qq.is_empty() { a.qq = out.qq.clone(); }
                if !out.nickname.is_empty() { a.nickname = out.nickname.clone(); }
                a.last_ts = out.ts; a.last_error.clear(); a.last_note.clear();
            }
            out
        };
        self.store.save_last_result_buffered(uid, &merged, flush);
        if res.qb.is_some() || res.score.is_some() {
            self.store.record_snapshot_buffered(uid, &today_str(Some(res.ts)), &res.to_snapshot(), flush);
        }
        if let Some(bytes) = &res.avatar_bytes { let _ = self.store.save_avatar(uid, bytes, ".png"); }
        if !merged.nickname.is_empty() || !merged.avatar_url.is_empty() {
            self.store.save_profile_buffered(uid, &json!({
                "nickname": merged.nickname, "avatar_url": merged.avatar_url,
                "gender": merged.gender, "region": merged.region,
            }), flush);
        }
        if flush { self.save(); }
    }

    fn set_flag(&self, uid: &str, msg: &str, is_err: bool, flush: bool) {
        if let Some(a) = write_ok(&self.accounts).iter_mut().find(|a| a.uid == uid) {
            if is_err { a.last_error = msg.chars().take(300).collect(); }
            else { a.last_note = msg.chars().take(200).collect(); }
        }
        if flush { self.save(); }
    }
    pub fn mark_error(&self, uid: &str, err: &QErr) { self.set_flag(uid, err.message(), true, true); }
    pub fn mark_transient(&self, uid: &str, err: &QErr) { self.set_flag(uid, err.message(), false, true); }

    pub fn query_many(&self, uids: Option<&[String]>, emit: Emit, retry: usize) {
        self.cancel_flag.store(false, Ordering::SeqCst);
        *lock_ok(&self.cancel_cv.0) = false;
        let targets: Vec<Account> = read_ok(&self.accounts).iter()
            .filter(|a| uids.is_none_or(|u| u.iter().any(|x| x == &a.uid))).cloned().collect();
        let total = targets.len();
        if total == 0 { emit(EngineEvent::Finished { ok: 0, bad: 0 }); return; }
        let cfg = self.cfg_arc();
        let conc = cfg.get("concurrency").and_then(|v| v.as_u64()).unwrap_or(3).max(1) as usize;
        let gap = cfg.get("interval").and_then(|v| v.as_f64()).unwrap_or(1.2);
        let (next, done, ok, bad) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
        emit(EngineEvent::Progress { done: 0, total });

        std::thread::scope(|scope| {
            for _ in 0..conc.min(total) {
                scope.spawn(|| loop {
                    if self.is_cancelled() { break; }
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= total { break; }
                    let a = &targets[i];
                    let (mut last, mut success) = (None, false);

                    for attempt in 0..=retry {
                        if self.is_cancelled() { break; }
                        if gap > 0.0 && attempt == 0 && total > 1 {
                            let h = a.uid.bytes().fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u32));
                            if self.sleep_cancellable((gap * (h % 10) as f64 / 10.0 * 1000.0) as u64) { break; }
                        }
                        match self.query_one(a) {
                            Ok((res, s)) => {
                                self.apply_result_ex(&a.uid, &res, false);
                                lock_ok(&self.sessions).insert(a.uid.clone(), (a.cookie.clone(), s));
                                emit(EngineEvent::OneDone { uid: a.uid.clone(), result: Box::new(res) });
                                ok.fetch_add(1, Ordering::SeqCst);
                                success = true;
                                break;
                            }
                            Err(e) => {
                                let wait = if e.is_need_login() { 1000 } else { 600 };
                                last = Some(e);
                                if attempt < retry && !self.sleep_cancellable(wait) { continue; }
                            }
                        }
                    }
                    if !success && !self.is_cancelled() {
                        if let Some(e) = last {
                            let need = e.is_need_login();
                            self.set_flag(&a.uid, e.message(), need, false);
                            crate::logger::warn("engine", format!("{} {}: {e}", if need { "need_login" } else { "transient" }, a.qq));
                            if need {
                                emit(EngineEvent::OneError { uid: a.uid.clone(), message: e.message().into() });
                                bad.fetch_add(1, Ordering::SeqCst);
                            } else {
                                emit(EngineEvent::OneNote { uid: a.uid.clone(), message: e.message().into() });
                            }
                        }
                    }
                    emit(EngineEvent::Progress { done: done.fetch_add(1, Ordering::SeqCst) + 1, total });
                });
            }
        });
        self.flush_all();
        emit(EngineEvent::Finished { ok: ok.load(Ordering::SeqCst), bad: bad.load(Ordering::SeqCst) });
    }

    pub fn delta_for(&self, uid: &str) -> Delta {
        let today = today_str(None);
        self.store.with_history(|h| {
            h.get("accounts").and_then(|a| a.get(uid)).and_then(|v| v.as_array())
                .map(|r| stats::account_delta(r, &today)).unwrap_or_default()
        })
    }

    pub fn deltas_for_uids(&self, uids: &[String]) -> BTreeMap<String, Delta> {
        let today = today_str(None);
        self.store.with_history(|h| {
            let accts = h.get("accounts");
            uids.iter().map(|uid| {
                let d = accts.and_then(|a| a.get(uid)).and_then(|v| v.as_array())
                    .map(|r| stats::account_delta(r, &today)).unwrap_or_default();
                (uid.clone(), d)
            }).collect()
        })
    }

    /// 零克隆汇总：直接扫描 `&[Account]`，不复制任何 `WalletResult`
    pub fn summary_with_deltas(&self, snapshot: &[Account], deltas: &BTreeMap<String, Delta>) -> Summary {
        let mut s = Summary { accounts: snapshot.len(), ..Default::default() };
        let (mut score_sum, mut score_min, mut score_max) = (0i64, i64::MAX, i64::MIN);
        for a in snapshot {
            let expired = !a.last_error.is_empty();
            match &a.result {
                None => {
                    s.no_base += 1;
                    if expired { s.failed += 1; }
                }
                Some(r) => {
                    if let Some(v) = r.qb { s.total_qb += v; s.have_qb += 1; }
                    match deltas.get(&a.uid).and_then(|d| d.qb) {
                        Some(v) => s.today_qb += v,
                        None => s.no_base += 1,
                    }
                    if let Some(v) = r.score {
                        s.have_score += 1;
                        score_sum += v;
                        score_min = score_min.min(v);
                        score_max = score_max.max(v);
                    }
                    if expired || !r.valid() { s.failed += 1; }
                    else if !r.errors.is_empty() { s.partial += 1; }
                }
            }
        }
        if s.have_score > 0 {
            s.avg_score = Some(score_sum / s.have_score as i64);
            s.max_score = Some(score_max);
            s.min_score = Some(score_min);
        }
        s
    }

    pub fn summary(&self) -> Summary {
        self.with_accounts(|snap| {
            let uids: Vec<String> = snap.iter().map(|a| a.uid.clone()).collect();
            self.summary_with_deltas(snap, &self.deltas_for_uids(&uids))
        })
    }

    pub fn history_series(&self, uid: &str, key: &str, limit: usize) -> Vec<(String, i64)> {
        self.store.with_history(|h| {
            h.get("accounts").and_then(|a| a.get(uid)).and_then(|v| v.as_array())
                .map(|r| stats::series(r, key, limit)).unwrap_or_default()
        })
    }

    /// 单账号 `(每日新增曲线, 余额走势曲线)`（供单击选中账号查看专属走势）
    pub fn account_chart_series(&self, uid: &str, limit: usize) -> (Vec<(String, i64)>, Vec<(String, i64)>) {
        let mut totals = self.history_series(uid, "qb", limit + 1);
        let mut deltas: Vec<(String, i64)> = totals.windows(2).map(|w| (w[1].0.clone(), w[1].1 - w[0].1)).collect();
        if deltas.len() > limit { deltas.drain(0..deltas.len() - limit); }
        if totals.len() > limit { totals.drain(0..totals.len() - limit); }
        (deltas, totals)
    }

    /// 单遍扫描同时产出 `(每日新增曲线, LOCF 总余额曲线)`，避免 bootstrap 扫描两次 history
    pub fn chart_series(&self, limit: usize) -> (Vec<(String, i64)>, Vec<(String, i64)>) {
        let uids: Vec<String> = read_ok(&self.accounts).iter().map(|a| a.uid.clone()).collect();
        let per_uid: Vec<BTreeMap<String, i64>> = self.store.with_history(|h| {
            let accts = h.get("accounts");
            uids.iter().map(|uid| {
                accts.and_then(|a| a.get(uid)).and_then(|v| v.as_array())
                    .map(|r| stats::series(r, "qb", 365).into_iter().collect()).unwrap_or_default()
            }).collect()
        });
        let days: Vec<String> = per_uid.iter().flat_map(|m| m.keys().cloned()).collect::<BTreeSet<_>>().into_iter().collect();
        let mut deltas = Vec::new();
        let mut totals = Vec::new();
        let tot_start = days.len().saturating_sub(limit);
        for (idx, d) in days.iter().enumerate() {
            let (mut dsum, mut dn, mut tsum, mut tn) = (0i64, 0usize, 0i64, 0usize);
            for m in &per_uid {
                use std::ops::Bound::{Excluded, Included, Unbounded};
                if let Some(&cur) = m.get(d) {
                    if let Some((_, &prev)) = m.range::<str, _>((Unbounded, Excluded(d.as_str()))).next_back() { dsum += cur - prev; dn += 1; }
                }
                if idx >= tot_start {
                    if let Some((_, &v)) = m.range::<str, _>((Unbounded, Included(d.as_str()))).next_back() { tsum += v; tn += 1; }
                }
            }
            if dn > 0 { deltas.push((d.clone(), dsum)); }
            if tn > 0 { totals.push((d.clone(), tsum)); }
        }
        if deltas.len() > limit { deltas.drain(0..deltas.len() - limit); }
        (deltas, totals)
    }

    pub fn total_qb_daily_deltas(&self, limit: usize) -> Vec<(String, i64)> { self.chart_series(limit).0 }
    pub fn total_qb_series(&self, limit: usize) -> Vec<(String, i64)> { self.chart_series(limit).1 }
}
