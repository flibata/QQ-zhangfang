//! state.rs —— 共享状态、强类型 DTO、防重入查询执行器、系统托盘与后台保活

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use qqwallet_core::engine::{Account, EngineEvent, Manager};
use qqwallet_core::logger;
use qqwallet_core::stats::Delta;
use serde::Serialize;
use serde_json::{json, Value};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager as TauriManager, State, WindowEvent};

pub struct AppState {
    pub mgr: Arc<Manager>,
    pub quit_flag: Arc<AtomicBool>,
    pub login_gen: Arc<AtomicU64>,
    pub query_running: Arc<AtomicBool>,
    pub last_keepalive_ts: Arc<AtomicI64>,
    pub keepalive_cv: Arc<(Mutex<u64>, Condvar)>,
}

impl AppState {
    pub fn notify_keepalive(&self) {
        let mut g = self.keepalive_cv.0.lock().unwrap_or_else(|e| e.into_inner());
        *g = g.wrapping_add(1);
        self.keepalive_cv.1.notify_all();
    }
}

struct ResetBoolGuard(Arc<AtomicBool>);
impl Drop for ResetBoolGuard {
    fn drop(&mut self) { self.0.store(false, Ordering::SeqCst); }
}

pub fn state_of(app: &AppHandle) -> State<'_, AppState> { app.state::<AppState>() }

// ---------------- 强类型 DTO ----------------
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartPointDto { pub date: String, pub value: i64 }

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentHistoryDto { pub date: String, pub qb: i64 }

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountDto {
    pub uid: String, pub qq: String, pub display_name: String, pub nickname: String,
    pub remark: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    pub last_ts: i64, pub status: String,
    pub status_level: &'static str, pub qb: Option<i64>, pub limit_qb: Option<i64>,
    pub score: Option<i64>, pub stars: Option<i64>, pub level: String,
    pub white_status: Option<String>, pub white_msg: String, pub delta_qb: Option<i64>,
    pub base_date: Option<String>, pub has_base: bool, pub errors: BTreeMap<String, String>,
}

impl AccountDto {
    pub fn from_account(a: &Account, mgr: &Manager, d: Delta, skip_avatars: Option<&HashSet<String>>) -> Self {
        let (status, status_level) = a.status();
        let res = a.result.as_ref();
        let avatar = if skip_avatars.is_some_and(|s| s.contains(&a.uid)) {
            None
        } else {
            Some(mgr.store.avatar_data_url(&a.uid))
        };
        Self {
            uid: a.uid.clone(), qq: a.qq.clone(), display_name: a.display_name(),
            nickname: a.nickname.clone(), remark: a.remark.clone(),
            avatar, last_ts: a.last_ts, status, status_level,
            qb: res.and_then(|r| r.qb), limit_qb: res.and_then(|r| r.limit_qb),
            score: res.and_then(|r| r.score), stars: res.and_then(|r| r.stars),
            level: res.map(|r| r.level.clone()).unwrap_or_default(),
            white_status: res.and_then(|r| r.white_status.clone()),
            white_msg: res.map(|r| r.white_msg.clone()).unwrap_or_default(),
            delta_qb: d.qb, base_date: d.base_date, has_base: d.has_base,
            errors: res.map(|r| r.errors.clone()).unwrap_or_default(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryDto {
    pub accounts: usize, pub have_qb: usize, pub have_score: usize, pub total_qb: i64,
    pub today_qb: i64, pub no_base: usize, pub failed: usize, pub expired: usize,
    pub warn: usize, pub partial: usize, pub avg_score: Option<i64>,
    pub max_score: Option<i64>, pub min_score: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapDto {
    pub accounts: Vec<AccountDto>, pub summary: SummaryDto,
    pub chart: Vec<ChartPointDto>, pub chart_total: Vec<ChartPointDto>,
    pub config: Value, pub data_dir: String, pub today: String, pub avatar_gen: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountDetailDto {
    pub ok: bool,
    #[serde(flatten)]
    pub base: AccountDto,
    pub gender: String, pub region: String, pub credit_mtime: Option<i64>,
    pub pay_ok: bool, pub credit_ok: bool, pub snapshot_days: usize,
    pub first_date: String, pub last_date: String, pub recent_history: Vec<RecentHistoryDto>,
}

// ---------------- 查询调度与保活 ----------------
pub fn run_query(app: AppHandle, mgr: Arc<Manager>, running: Arc<AtomicBool>, uids: Option<Vec<String>>, silent: bool) -> Value {
    if running.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return json!({ "ok": false, "busy": true });
    }
    std::thread::spawn(move || {
        let _guard = ResetBoolGuard(running);
        let mgr_cb = mgr.clone();
        let cb = move |ev: EngineEvent| {
            let payload = match ev {
                EngineEvent::OneDone { uid, result } => {
                    let acct = mgr_cb.get(&uid);
                    let (status, status_level) = acct.as_ref().map(Account::status).unwrap_or(("全部正常".into(), "ok"));
                    let mr = acct.as_ref().and_then(|a| a.result.as_ref());
                    let d = mgr_cb.delta_for(&uid);
                    json!({
                        "kind": "one_done", "uid": uid, "silent": silent,
                        "qb": mr.and_then(|r| r.qb).or(result.qb),
                        "score": mr.and_then(|r| r.score).or(result.score),
                        "stars": mr.and_then(|r| r.stars).or(result.stars),
                        "level": mr.map(|r| r.level.clone()).unwrap_or(result.level),
                        "whiteStatus": mr.and_then(|r| r.white_status.clone()).or(result.white_status),
                        "whiteMsg": mr.map(|r| r.white_msg.clone()).unwrap_or(result.white_msg),
                        "nickname": result.nickname, "deltaQb": d.qb, "baseDate": d.base_date,
                        "status": status, "statusLevel": status_level, "lastTs": result.ts,
                        "payOk": result.pay_ok, "creditOk": result.credit_ok,
                    })
                }
                EngineEvent::OneError { uid, message } => {
                    let (status, sl) = mgr_cb.get(&uid).map(|a| a.status()).unwrap_or(("cookie 已过期".into(), "bad"));
                    json!({ "kind": "one_error", "uid": uid, "message": message, "status": status, "statusLevel": sl, "silent": silent })
                }
                EngineEvent::OneNote { uid, message } => {
                    let (status, sl) = mgr_cb.get(&uid).map(|a| a.status()).unwrap_or(("获取失败，稍后重试".into(), "warn"));
                    json!({ "kind": "one_note", "uid": uid, "message": message, "status": status, "statusLevel": sl, "silent": silent })
                }
                EngineEvent::Progress { done, total } => json!({ "kind": "progress", "done": done, "total": total, "silent": silent }),
                EngineEvent::Finished { ok, bad } => json!({ "kind": "finished", "ok": ok, "bad": bad, "cancelled": mgr_cb.is_cancelled(), "silent": silent }),
            };
            let _ = app.emit("query:event", payload);
        };
        mgr.query_many(uids.as_deref(), &cb, 1);
    });
    json!({ "ok": true })
}

/// 零空转唤醒保活线程：关闭保活时完全阻塞在 Condvar 上（0 唤醒/0 CPU），
/// 开启后按最短到期时间精确休眠，配置变更或退出时即时唤醒。
pub fn spawn_keepalive_loop(app: AppHandle) {
    let cv = state_of(&app).keepalive_cv.clone();
    std::thread::spawn(move || {
        let mut g = cv.0.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let st = state_of(&app);
            if st.quit_flag.load(Ordering::SeqCst) { break; }
            let hours = st.mgr.cfg_arc().get("keepalive_hours").and_then(|v| v.as_i64()).unwrap_or(0);
            if hours <= 0 {
                g = cv.1.wait(g).unwrap_or_else(|e| e.into_inner());
                continue;
            }
            let interval = hours * 3600;
            let now = chrono::Local::now().timestamp();
            let last = st.last_keepalive_ts.load(Ordering::SeqCst);
            let mut wait_secs = if last > 0 && now - last < interval {
                (interval - (now - last)).max(60)
            } else if st.query_running.load(Ordering::SeqCst) {
                300
            } else {
                let (due, min_rem) = st.mgr.with_accounts(|accts| {
                    let mut due = Vec::new();
                    let mut min_rem = interval;
                    for a in accts {
                        if !a.last_error.is_empty() { continue; }
                        let age = now - a.last_ts;
                        if age >= interval { due.push(a.uid.clone()); }
                        else { min_rem = min_rem.min(interval - age); }
                    }
                    (due, min_rem)
                });
                if !due.is_empty() {
                    st.last_keepalive_ts.store(now, Ordering::SeqCst);
                    logger::info("keepalive", format!("后台保活刷新：{} 个账号（{}h）", due.len(), hours));
                    let _ = run_query(app.clone(), st.mgr.clone(), st.query_running.clone(), Some(due), true);
                    interval
                } else {
                    min_rem.max(60)
                }
            };
            wait_secs = wait_secs.clamp(60, interval.max(60));
            let (ng, _) = cv.1.wait_timeout(g, Duration::from_secs(wait_secs as u64)).unwrap_or_else(|e| e.into_inner());
            g = ng;
        }
    });
}

// ---------------- 托盘与窗口关闭 ----------------
fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") { let _ = w.show(); let _ = w.unminimize(); let _ = w.set_focus(); }
}

pub fn setup_tray(app: AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(&app, "show", "显示主窗口", true, None::<&str>)?;
    let refresh = MenuItem::with_id(&app, "refresh", "刷新全部", true, None::<&str>)?;
    let quit = MenuItem::with_id(&app, "quit", "退出", true, None::<&str>)?;
    let (s1, s2) = (PredefinedMenuItem::separator(&app)?, PredefinedMenuItem::separator(&app)?);
    let menu = Menu::with_items(&app, &[&show, &s1, &refresh, &s2, &quit])?;
    let (am, ac) = (app.clone(), app.clone());
    let mut b = TrayIconBuilder::with_id("main-tray").tooltip("Q账房").menu(&menu).show_menu_on_left_click(false);
    if let Some(icon) = app.default_window_icon().cloned() { b = b.icon(icon); }
    let _tray = b
        .on_menu_event(move |_, ev| match ev.id().as_ref() {
            "show" => show_main(&am),
            "refresh" => { let st = state_of(&am); run_query(am.clone(), st.mgr.clone(), st.query_running.clone(), None, false); }
            "quit" => { let st = state_of(&am); st.quit_flag.store(true, Ordering::SeqCst); st.notify_keepalive(); am.exit(0); }
            _ => {}
        })
        .on_tray_icon_event(move |_, ev| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                if let Some(w) = ac.get_webview_window("main") {
                    if w.is_visible().unwrap_or(false) { let _ = w.hide(); } else { show_main(&ac); }
                }
            }
        })
        .build(&app)?;
    Ok(())
}

pub fn setup_window_close(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let a2 = app.clone();
        w.on_window_event(move |ev| {
            if let WindowEvent::CloseRequested { api, .. } = ev {
                let st = state_of(&a2);
                if st.quit_flag.load(Ordering::SeqCst) { return; }
                if st.mgr.cfg_arc().get("close_to_tray").and_then(|v| v.as_bool()).unwrap_or(true) {
                    api.prevent_close();
                    if let Some(win) = a2.get_webview_window("main") { let _ = win.hide(); }
                }
            }
        });
    }
}
