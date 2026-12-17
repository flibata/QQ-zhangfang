//! commands.rs —— 全部 Tauri IPC 命令（单遍图表统计 + 单码扫码登录 + 取消刷新 + 导入导出）

use std::collections::HashSet;
use std::sync::atomic::Ordering;

use base64::Engine as _;
use qqwallet_core::appauth as aa;
use qqwallet_core::logger;
use qqwallet_core::store::today_str;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, State};

use crate::state::{
    run_query, AccountDetailDto, AccountDto, AppState, BootstrapDto, ChartPointDto,
    RecentHistoryDto, SummaryDto,
};

fn b64_png(bytes: &[u8]) -> String {
    format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))
}

#[tauri::command]
pub fn bootstrap(
    state: State<'_, AppState>,
    known_avatar_gen: Option<u64>,
    known_avatar_uids: Option<Vec<String>>,
) -> BootstrapDto {
    let mgr = &state.mgr;
    let cur_gen = mgr.store.avatar_gen();
    let skip_set: Option<HashSet<String>> = if known_avatar_gen == Some(cur_gen) {
        known_avatar_uids.map(|v| v.into_iter().collect())
    } else {
        None
    };

    let (accounts, summary) = mgr.with_accounts(|snapshot| {
        let uids: Vec<String> = snapshot.iter().map(|a| a.uid.clone()).collect();
        let deltas = mgr.deltas_for_uids(&uids);
        let s = mgr.summary_with_deltas(snapshot, &deltas);
        let (mut expired, mut warn) = (0usize, 0usize);
        let accounts: Vec<AccountDto> = snapshot.iter().map(|a| {
            let dto = AccountDto::from_account(a, mgr, deltas.get(&a.uid).cloned().unwrap_or_default(), skip_set.as_ref());
            match dto.status_level { "bad" => expired += 1, "warn" => warn += 1, _ => {} }
            dto
        }).collect();
        let summary = SummaryDto {
            accounts: s.accounts, have_qb: s.have_qb, have_score: s.have_score,
            total_qb: s.total_qb, today_qb: s.today_qb, no_base: s.no_base,
            failed: s.failed, expired, warn, partial: s.partial,
            avg_score: s.avg_score, max_score: s.max_score, min_score: s.min_score,
        };
        (accounts, summary)
    });

    let (c_delta, c_total) = mgr.chart_series(30);
    let to_pts = |v: Vec<(String, i64)>| v.into_iter().map(|(date, value)| ChartPointDto { date, value }).collect();

    BootstrapDto {
        accounts,
        summary,
        chart: to_pts(c_delta),
        chart_total: to_pts(c_total),
        config: mgr.cfg(),
        data_dir: mgr.store.base.to_string_lossy().to_string(),
        today: today_str(None),
        avatar_gen: cur_gen,
    }
}

#[tauri::command]
pub fn account_detail(state: State<'_, AppState>, uid: String) -> Value {
    let mgr = &state.mgr;
    let Some(a) = mgr.get(&uid) else { return json!({ "ok": false }) };
    let rows = mgr.store.history_rows(&uid);
    let date_of = |r: Option<&Value>| r.and_then(|x| x.get("date")).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let recent_history = mgr.history_series(&uid, "qb", 7).into_iter().map(|(date, qb)| RecentHistoryDto { date, qb }).collect();
    let res = a.result.as_ref();

    let dto = AccountDetailDto {
        ok: true,
        base: AccountDto::from_account(&a, mgr, mgr.delta_for(&uid), None),
        gender: res.map(|r| r.gender.clone()).unwrap_or_default(),
        region: res.map(|r| r.region.clone()).unwrap_or_default(),
        credit_mtime: res.and_then(|r| r.credit_mtime),
        pay_ok: res.is_some_and(|r| r.pay_ok),
        credit_ok: res.is_some_and(|r| r.credit_ok),
        snapshot_days: rows.len(),
        first_date: date_of(rows.first()),
        last_date: date_of(rows.last()),
        recent_history,
    };
    serde_json::to_value(dto).unwrap_or_else(|_| json!({ "ok": false }))
}

#[tauri::command]
pub fn account_chart(state: State<'_, AppState>, uid: String) -> Value {
    let (c_delta, c_total) = state.mgr.account_chart_series(&uid, 30);
    let to_pts = |v: Vec<(String, i64)>| v.into_iter().map(|(date, value)| ChartPointDto { date, value }).collect::<Vec<_>>();
    json!({ "ok": true, "chart": to_pts(c_delta), "chartTotal": to_pts(c_total) })
}

#[tauri::command]
pub fn query_all(app: AppHandle, state: State<'_, AppState>) -> Value {
    run_query(app, state.mgr.clone(), state.query_running.clone(), None, false)
}

#[tauri::command]
pub fn query_one(app: AppHandle, state: State<'_, AppState>, uid: String) -> Value {
    run_query(app, state.mgr.clone(), state.query_running.clone(), Some(vec![uid]), false)
}

#[tauri::command]
pub fn query_issues(app: AppHandle, state: State<'_, AppState>) -> Value {
    let uids = state.mgr.issue_uids();
    if uids.is_empty() { return json!({ "ok": false, "empty": true }); }
    let count = uids.len();
    let mut r = run_query(app, state.mgr.clone(), state.query_running.clone(), Some(uids), false);
    if let Value::Object(m) = &mut r { m.insert("count".into(), json!(count)); }
    r
}

#[tauri::command]
pub fn cancel_query(state: State<'_, AppState>) -> Value { state.mgr.cancel_query(); json!({ "ok": true }) }

#[tauri::command]
pub fn remove_account(state: State<'_, AppState>, uid: String) -> Value { state.mgr.remove_account(&uid); json!({ "ok": true }) }

#[tauri::command]
pub fn update_account(state: State<'_, AppState>, uid: String, remark: Option<String>) -> Value {
    state.mgr.update_account(&uid, &|a| { if let Some(r) = &remark { a.remark = r.trim().to_string(); } });
    json!({ "ok": true })
}

#[tauri::command]
pub fn save_config(state: State<'_, AppState>, config: Value) -> Value {
    state.mgr.save_config(config);
    state.notify_keepalive();
    json!({ "ok": true })
}

#[tauri::command]
pub fn open_data_dir(state: State<'_, AppState>) -> Value {
    let _ = std::process::Command::new("explorer").arg(state.mgr.store.base.as_os_str()).spawn();
    json!({ "ok": true })
}

#[tauri::command]
pub fn clear_cache(state: State<'_, AppState>) -> Value {
    state.mgr.store.clear_avatars();
    state.mgr.store.clear_profiles();
    json!({ "ok": true })
}

#[tauri::command]
pub async fn export_data(state: State<'_, AppState>) -> Result<Value, String> {
    let mgr = state.mgr.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let payload = json!({
            "exported_at": chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            "accounts": mgr.store.load_accounts(),
            "history": mgr.store.load_history(),
        });
        let name = format!("Q账房数据_{}.json", chrono::Local::now().format("%Y%m%d_%H%M"));
        match rfd::FileDialog::new().set_file_name(&name).add_filter("JSON", &["json"]).save_file() {
            Some(p) => match std::fs::write(&p, serde_json::to_string_pretty(&payload).unwrap_or_default()) {
                Ok(()) => json!({ "ok": true, "path": p.to_string_lossy() }),
                Err(e) => json!({ "ok": false, "error": e.to_string() }),
            },
            None => json!({ "ok": false, "cancelled": true }),
        }
    }).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn import_data(state: State<'_, AppState>) -> Result<Value, String> {
    let mgr = state.mgr.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(p) = rfd::FileDialog::new().add_filter("JSON 备份", &["json"]).pick_file() else {
            return json!({ "ok": false, "cancelled": true });
        };
        let text = match std::fs::read_to_string(&p) {
            Ok(t) => t,
            Err(e) => return json!({ "ok": false, "error": format!("读取文件失败：{e}") }),
        };
        let payload: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => return json!({ "ok": false, "error": format!("不是合法 JSON 文件：{e}") }),
        };
        match mgr.store.import_backup(&payload) {
            Ok((accounts, history_rows)) => {
                mgr.reload_from_store();
                json!({ "ok": true, "accounts": accounts, "historyRows": history_rows, "path": p.to_string_lossy() })
            }
            Err(e) => json!({ "ok": false, "error": e }),
        }
    }).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub fn start_qr_login(app: AppHandle, state: State<'_, AppState>) -> Value {
    let my_gen = state.login_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let (gen, mgr) = (state.login_gen.clone(), state.mgr.clone());

    std::thread::spawn(move || {
        let stale = || gen.load(Ordering::SeqCst) != my_gen;
        let emit = |evt: &str, mut p: Value| {
            if !stale() {
                if let Value::Object(m) = &mut p { m.insert("gen".into(), json!(my_gen)); }
                let _ = app.emit(evt, p);
            }
        };
        let mut auth = match aa::AppAuth::new() { Ok(a) => a, Err(e) => { emit("login:failed", json!({ "message": e })); return; } };
        if stale() { return; }
        match auth.start() {
            Ok(png) => emit("login:qr", json!({ "image": b64_png(&png) })),
            Err(e) => { emit("login:failed", json!({ "message": e })); return; }
        }
        let (started, mut qr_at, mut last_st) = (std::time::Instant::now(), std::time::Instant::now(), String::new());
        let check_url = loop {
            if stale() { return; }
            if started.elapsed().as_secs() > 600 { emit("login:expired", json!({})); return; }
            if qr_at.elapsed().as_secs() >= 100 {
                if let Ok(png) = auth.start() {
                    emit("login:qr", json!({ "image": b64_png(&png) }));
                    qr_at = std::time::Instant::now(); last_st.clear();
                }
            }
            let (st, url) = auth.poll();
            if stale() { return; }
            match st {
                aa::AppStatus::Ok => break url,
                aa::AppStatus::Cancel => { emit("login:failed", json!({ "message": "你在手机上取消了登录" })); return; }
                aa::AppStatus::Expired => if let Ok(png) = auth.start() {
                    emit("login:qr", json!({ "image": b64_png(&png) }));
                    qr_at = std::time::Instant::now(); last_st.clear();
                },
                _ => {
                    let tag = format!("{st:?}").to_lowercase();
                    if tag != last_st { emit("login:status", json!({ "status": tag })); last_st = tag; }
                }
            }
            for _ in 0..4 { if stale() { return; } std::thread::sleep(std::time::Duration::from_millis(400)); }
        };
        if check_url.is_empty() || stale() { return; }
        emit("login:status", json!({ "status": "exchanging" }));
        let tokens = match auth.finish(&check_url)
            .and_then(|()| auth.code().map_err(|e| format!("授权失败：{e}")))
            .and_then(|c| auth.fetch_play_tokens(&c).map_err(|e| format!("换取登录凭证失败：{e}")))
        {
            Ok(t) => t,
            Err(e) => { logger::error("login", &e); emit("login:failed", json!({ "message": e })); return; }
        };
        if stale() { return; }

        let clean = aa::build_clean_account_cookie(&auth.qq, &tokens);
        let existing = mgr.accounts().into_iter().find(|a| aa::normalize_qq(&a.qq) == aa::normalize_qq(&auth.qq));
        let uid = match existing {
            Some(a) => {
                let (ck, nk) = (clean.clone(), auth.nickname.clone());
                mgr.update_account(&a.uid, &|x| {
                    x.cookie = ck.clone(); x.last_error.clear();
                    if x.nickname.is_empty() && !nk.is_empty() { x.nickname = nk.clone(); }
                });
                a.uid
            }
            None => mgr.add_account(&clean, &auth.qq, &auth.nickname, "").uid,
        };
        let (mut pay_ok, mut credit_ok, mut nick) = (false, false, auth.nickname.clone());
        if let Some(acct) = mgr.get(&uid) {
            if let Ok((res, _)) = mgr.query_one(&acct) {
                pay_ok = res.pay_ok; credit_ok = res.credit_ok;
                if !res.nickname.is_empty() { nick = res.nickname.clone(); }
                mgr.apply_result(&uid, &res);
            }
        }
        logger::info("login", format!("login success qq={} pay_ok={} credit_ok={}", auth.qq, pay_ok, credit_ok));
        emit("login:done", json!({ "uid": uid, "qq": auth.qq, "nickname": nick, "payOk": pay_ok, "creditOk": credit_ok, "note": "Q币、信用分与黑白号已全部就绪" }));
    });
    json!({ "ok": true, "gen": my_gen })
}

#[tauri::command]
pub fn cancel_qr_login(state: State<'_, AppState>) -> Value { state.login_gen.fetch_add(1, Ordering::SeqCst); json!({ "ok": true }) }
