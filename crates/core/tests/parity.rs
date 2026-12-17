//! parity.rs —— qqwallet-core 离线核心测试集（聚焦现行 play.qq.com 单码方案与 Q币记录正确性）

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::json;

use qqwallet_core::appauth as aa;
use qqwallet_core::client::{self, QErr, WalletResult};
use qqwallet_core::engine::Manager;
use qqwallet_core::net::{self, CookieJar, Session};
use qqwallet_core::stats;
use qqwallet_core::store::{self, Store};
use qqwallet_core::{fmt_qb, fmt_qb_delta};

fn tmp_dir(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "qqwallet_test_{}_{}",
        tag,
        chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).expect("create tmp dir");
    p
}

fn cleanup(p: &PathBuf) {
    let _ = std::fs::remove_dir_all(p);
}

#[test]
fn test_net_algorithms_and_cookie_jar() {
    assert_eq!(net::qq_from_uin("o10000001"), "10000001");
    assert_eq!(net::qq_from_uin("O0012345"), "0012345");
    assert_eq!(net::qq_from_uin("not_qq"), "");
    assert_eq!(aa::normalize_qq("o0010000001"), "10000001");

    assert_eq!(net::bkn("@IGmwz6IYe"), 1525725328);
    assert_eq!(net::hash33("abcdef"), net::hash33("abcdef"));
    assert_eq!(net::urlencode_plus("@abc 123"), "%40abc+123");
    assert_eq!(net::urlencode_component("a b"), "a%20b");

    // Cookie 安全编码与 Set-Cookie 先删后写
    let mut jar = CookieJar::new();
    jar.set_cookie_string("a=1; nick=你的电脑");
    let header = jar.cookie_string();
    assert!(header.is_ascii(), "Cookie 请求头必须纯 ASCII");
    assert_eq!(jar.get_fixed("nick"), "你的电脑");

    let mut s = Session::new(8, None).unwrap();
    let mut headers = BTreeMap::new();
    headers.insert(
        "set-cookie".to_string(),
        "p_skey=NEW_VAL; Domain=graph.qq.com\np_skey=; Domain=qq.com; Expires=Thu, 01 Jan 1970 00:00:00 GMT"
            .to_string(),
    );
    let resp = net::Response {
        status: 302,
        url: "https://graph.qq.com/".into(),
        headers,
        body: vec![],
        location: None,
    };
    s.absorb_cookies(&resp);
    assert_eq!(s.get_cookie("p_skey"), "NEW_VAL", "同响应删除不能覆盖新种下的值");
}

#[test]
fn test_jsonp_parsing() {
    let j1 = net::jsonp(r#"{"ret":0,"qqacct_balance":7300}"#, None).unwrap();
    assert_eq!(j1["qqacct_balance"].as_i64(), Some(7300));

    let j2 = net::jsonp(r#"_cb({"ret":0,"val":42});"#, Some("_cb")).unwrap();
    assert_eq!(j2["val"].as_i64(), Some(42));

    assert!(net::jsonp("", None).is_err());
    assert!(net::jsonp("not json", None).is_err());
}

#[test]
fn test_play_single_qr_auth_and_apis() {
    assert_eq!(aa::PLAY_APPID, "102044027");
    assert_eq!(aa::YUN_APPID, "101477677");

    // extract_code 支持正常回调且排除 # fragment
    assert_eq!(
        aa::extract_code("https://play.qq.com/qqauth-login.html?appid=102044027&code=ABC123#frag"),
        "ABC123"
    );
    assert_eq!(aa::extract_code("https://play.qq.com/?a=1"), "");

    let raw = json!({
        "ret": 0,
        "data": {
            "cw_key": {
                "appid": "102044027",
                "access_token": "2A6A947D_CW_TOKEN",
                "open_id": "CW_OPENID_123456"
            },
            "yun_key": {
                "appid": "101477677",
                "access_token": "5ADDAE87_YUN_TOKEN",
                "open_id": "BBE4_YUN_OPENID"
            }
        },
        "msg": "success"
    });
    let tokens = aa::parse_play_login_info(&raw).expect("解析 get-login-info");
    assert_eq!(tokens.cw_appid, "102044027");
    assert_eq!(tokens.yun_appid, "101477677");

    // 报错信息自动剔除内部 iwiki 链接
    let err_raw = json!({
        "ret": -10007,
        "msg": "type:business, code:151, msg:[oidb] error login sig,https://iwiki.woa.com/pages/viewpage.action?pageId=4011875093"
    });
    let err_msg = aa::parse_play_login_info(&err_raw).unwrap_err();
    assert!(!err_msg.contains("iwiki.woa.com"), "错误文案应去除内部链接");
    assert!(err_msg.contains("-10007"));

    // 干净落库 cookie 不含 graph.qq.com 临时字段
    let clean = aa::build_clean_account_cookie("10000001", &tokens);
    assert!(!clean.contains("p_skey"));
    assert_eq!(net::cookie_val(&clean, "uin"), "o10000001");

    let s = Session::new(8, Some(&clean)).unwrap();
    let cw = client::build_cw_auth(&s);
    assert!(cw.ok());
    let qb_url = client::build_qb_url(&cw);
    assert!(qb_url.contains("cmd=24"));
    assert!(qb_url.contains("pf=mds_qq_qb-__mds_sq_qb_-html5"));
    assert!(qb_url.contains("wxAppid2=wx951bdcac522929b6"));
    assert!(qb_url.contains("openid=CW_OPENID_123456"));
    assert!(qb_url.contains("openkey=2A6A947D_CW_TOKEN"));

    let (qb, limit_qb) = client::parse_qb_response(&json!({
        "ret": 0,
        "qqacct_balance": 7300,
        "limit_qqacct_balance": 500,
        "bind_qq": ""
    }))
    .unwrap();
    assert_eq!(qb, Some(7300));
    assert_eq!(limit_qb, Some(500));

    assert!(matches!(
        client::parse_qb_response(&json!({"ret": 1018, "msg": "登录校验失败"})),
        Err(QErr::NoPayAuth(_))
    ));

    let yun = client::build_yun_credit_auth(&s).expect("yun_key 信用分鉴权");
    assert_eq!(
        yun.cookie_header(),
        "appid=101477677;openid=BBE4_YUN_OPENID;access_token=5ADDAE87_YUN_TOKEN;"
    );
}

#[test]
fn test_score_level_and_fmt() {
    assert_eq!(client::score_level(Some(921)), "信用极高");
    assert_eq!(client::score_level(Some(850)), "信用优秀");
    assert_eq!(client::score_level(Some(703)), "信用良好");
    assert_eq!(client::score_level(Some(620)), "信用一般");
    assert_eq!(client::score_level(Some(450)), "信用偏低");
    assert_eq!(client::score_level(Some(300)), "信用较差");
    assert_eq!(client::score_level(None), "");

    assert_eq!(fmt_qb(Some(123456)), "1,234.56");
    assert_eq!(fmt_qb(Some(7300)), "73.00");
    assert_eq!(fmt_qb(None), "--");
    assert_eq!(fmt_qb_delta(Some(120)), "+1.20");
    assert_eq!(fmt_qb_delta(Some(-50)), "-0.50");
    assert_eq!(fmt_qb_delta(Some(0)), "持平");
}

#[test]
fn test_qb_history_concurrency_and_stats() {
    let tmp = tmp_dir("qb_history_all");
    let st = Arc::new(Store::new(Some(tmp.clone())));
    let today = store::today_str(None);

    // 1) 多线程并发写快照 + 批量 flush_all 不丢失任何账号记录
    std::thread::scope(|scope| {
        for i in 0..8 {
            let st_c = st.clone();
            let d = today.clone();
            scope.spawn(move || {
                let uid = format!("u_{}", i);
                st_c.record_snapshot_buffered(
                    &uid,
                    &d,
                    &json!({"ts": store::now_ts(), "qb": (i as i64 + 1) * 1000}),
                    false,
                );
            });
        }
    });
    st.flush_all();
    let st_reloaded = Store::new(Some(tmp.clone()));
    for i in 0..8 {
        let rows = st_reloaded.history_rows(&format!("u_{}", i));
        assert_eq!(rows.len(), 1, "并发写入 u_{} 不应丢失", i);
        assert_eq!(rows[0]["qb"].as_i64(), Some((i as i64 + 1) * 1000));
    }

    // 2) 当天多次查询：先失败(null)再成功(5300)不被锁死；二次充值(6300)实时更新并保留 first_qb
    assert!(st.record_snapshot("u_day", &today, &json!({"ts": 1, "qb": null, "score": 703})));
    assert!(!st.record_snapshot("u_day", &today, &json!({"ts": 2, "qb": 5300, "score": null})));
    assert!(!st.record_snapshot("u_day", &today, &json!({"ts": 3, "qb": 6300, "score": 705})));
    let rows = st.history_rows("u_day");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["qb"].as_i64(), Some(6300));
    assert_eq!(rows[0]["first_qb"].as_i64(), Some(5300));
    assert_eq!(rows[0]["score"].as_i64(), Some(705));

    // 3) 昨天 qb=null 自动跳过，回溯前天有效基准
    let d = stats::account_delta(
        &[
            json!({"date": "2026-09-15", "qb": 5000, "score": 700}),
            json!({"date": "2026-09-16", "qb": null, "score": 701}),
            json!({"date": "2026-09-17", "qb": 5300, "score": 703}),
        ],
        "2026-09-17",
    );
    assert_eq!(d.qb, Some(300));
    assert_eq!(d.base_date.as_deref(), Some("2026-09-15"));
    assert_eq!(d.score, Some(2));

    // 4) 同日期重复记录自动合并并保留历史扩展字段（in/out/items/n）
    st.save_history(&json!({
        "accounts": {
            "u_dup": [
                {"date": "2026-09-18", "in": 200, "out": 0, "n": 1, "items": [{"save": 200}], "qb": 3000},
                {"date": "2026-09-18", "qb": 3000, "score": 703, "ts": 1789786007}
            ]
        }
    }))
    .unwrap();
    let dup = st.history_rows("u_dup");
    assert_eq!(dup.len(), 1);
    assert_eq!(dup[0]["in"].as_i64(), Some(200));
    assert_eq!(dup[0]["score"].as_i64(), Some(703));

    // 5) 删除账号同步清理历史、last_results 与头像缓存；未查询账号正确计入 no_base
    let mgr = Manager::new(st.clone());
    let acct = mgr.add_account("uin=o123456", "123456", "测试号", "");
    let mut res = WalletResult::default();
    res.qq = "123456".into();
    res.nickname = "测试号".into();
    res.qb = Some(1200);
    res.score = Some(921);
    res.white_status = Some("white".into());
    res.ts = store::now_ts();
    res.pay_ok = true;
    res.credit_ok = true;
    mgr.apply_result(&acct.uid, &res);
    assert_eq!(mgr.get(&acct.uid).unwrap().result.unwrap().white_status.as_deref(), Some("white"));
    mgr.remove_account(&acct.uid);
    assert!(st.history_rows(&acct.uid).is_empty());
    assert!(!st.load_last_results().contains_key(&acct.uid));

    let s = stats::summarize(&BTreeMap::new(), &BTreeMap::new(), 5, &BTreeSet::new(), &|_| String::new());
    assert_eq!(s.accounts, 5);
    assert_eq!(s.no_base, 5);

    // 6) 瞬时失败不标登录失效
    let a2 = mgr.add_account("uin=o222", "222", "瞬时测试", "");
    mgr.mark_transient(&a2.uid, &QErr::Query("timeout".into()));
    let got = mgr.get(&a2.uid).unwrap();
    assert!(got.last_error.is_empty());
    assert_eq!(got.status().1, "warn");
    mgr.mark_error(&a2.uid, &QErr::NeedLogin("expired".into()));
    assert_eq!(mgr.get(&a2.uid).unwrap().status().0, "cookie 已过期");

    cleanup(&tmp);
}

#[test]
fn test_list_data_integrity_and_trends() {
    let tmp = tmp_dir("list_integrity");
    let st = Arc::new(Store::new(Some(tmp.clone())));
    let mgr = Manager::new(st.clone());

    let a1 = mgr.add_account("uin=o10001", "10001", "主号", "");
    let a2 = mgr.add_account("uin=o10002", "10002", "2号", "");
    let a3 = mgr.add_account("uin=o10003", "10003", "3号", "");

    // 1) a1 首次成功拿到 Q币=7300 + 信用分=921
    let mut r1 = WalletResult::default();
    r1.qq = "10001".into();
    r1.nickname = "主号".into();
    r1.qb = Some(7300);
    r1.score = Some(921);
    r1.level = client::score_level(r1.score);
    r1.pay_ok = true;
    r1.credit_ok = true;
    r1.ts = store::now_ts();
    mgr.apply_result(&a1.uid, &r1);

    // 2) a1 二次刷新时信用分偶发失败（score=None, credit_ok=false），不能抹掉已有 921 分，状态应为 warn
    let mut r1_partial = WalletResult::default();
    r1_partial.qq = "10001".into();
    r1_partial.qb = Some(7500);
    r1_partial.score = None;
    r1_partial.pay_ok = true;
    r1_partial.credit_ok = false;
    r1_partial.errors.insert("credit".into(), "timeout".into());
    r1_partial.ts = store::now_ts();
    mgr.apply_result(&a1.uid, &r1_partial);
    let a1_now = mgr.get(&a1.uid).unwrap();
    let a1_res = a1_now.result.as_ref().unwrap();
    assert_eq!(a1_res.qb, Some(7500), "Q币应更新为最新 7500");
    assert_eq!(a1_res.score, Some(921), "单侧偶发失败不应抹掉上次有效信用分 921");
    assert_eq!(a1_now.status().1, "warn", "单侧未取到应提示 warn");

    // 3) a2 有旧缓存数据但后续刷新标了 last_error → summary.failed 必须计入，与状态列一致
    let mut r2 = WalletResult::default();
    r2.qq = "10002".into();
    r2.qb = Some(2700);
    r2.score = Some(600);
    r2.level = client::score_level(r2.score);
    r2.pay_ok = true;
    r2.credit_ok = true;
    r2.ts = store::now_ts();
    mgr.apply_result(&a2.uid, &r2);
    mgr.mark_error(&a2.uid, &QErr::NeedLogin("cookie expired".into()));
    assert_eq!(mgr.get(&a2.uid).unwrap().status().1, "bad");

    let sum = mgr.summary();
    assert_eq!(sum.accounts, 3);
    assert_eq!(sum.have_qb, 2, "a1 和 a2 有缓存 Q币，a3 尚未查询");
    assert_eq!(sum.total_qb, 7500 + 2700);
    assert_eq!(sum.have_score, 2);
    assert_eq!(sum.avg_score, Some((921 + 600) / 2));
    assert_eq!(sum.max_score, Some(921));
    assert_eq!(sum.min_score, Some(600));
    assert_eq!(sum.failed, 1, "已标 last_error 的 a2 必须计入 failed");

    // 4) LOCF 总余额走势：09-18 两个号都查了（2800+2700=5500），09-19 只查了 a1（3500），
    //    总余额走势在 09-19 应为 3500+2700=6200（沿用 a2 余额，不会虚假跌到 3500）
    st.save_history(&json!({
        "accounts": {
            a1.uid.clone(): [
                {"date": "2026-09-18", "qb": 2800},
                {"date": "2026-09-19", "qb": 3500}
            ],
            a2.uid.clone(): [
                {"date": "2026-09-18", "qb": 2700}
            ],
            a3.uid.clone(): []
        }
    }))
    .unwrap();
    let total_curve = mgr.total_qb_series(30);
    assert_eq!(
        total_curve,
        vec![
            ("2026-09-18".to_string(), 5500),
            ("2026-09-19".to_string(), 6200),
        ],
        "LOCF 总余额曲线不应因个别账号当天未刷新而虚假腰斩"
    );
    let delta_curve = mgr.total_qb_daily_deltas(30);
    assert_eq!(
        delta_curve,
        vec![("2026-09-19".to_string(), 700)],
        "每日增量只统计可比账号 a1 的 +700"
    );

    cleanup(&tmp);
}

#[test]
fn test_check_white_rules_and_backup_import() {
    // 1) 查白 URL 与 Cookie 构造
    let cw = client::CwAuth {
        appid: "102044027".into(),
        openid: "CW_OID".into(),
        access_token: "CW_TK".into(),
    };
    let u = client::build_white_url("json17500761499543");
    assert!(u.contains("actid=10232238") && u.contains("game=ddz") && u.contains("g_tk=5831"));
    assert_eq!(
        client::build_white_cookie(&cw),
        "appid=102044027;_b=Gameapp;openid=CW_OID;access_token=CW_TK"
    );

    // 2) 黑盒实验全量判定规则
    assert_eq!(client::parse_white_status(&json!({"ret":0,"msg":"活动实在太火爆了，请稍后再试"})).0, "invalid");
    assert_eq!(client::parse_white_status(&json!({"ret":0,"msg":"你尚未参与该活动"})).0, "invalid");
    assert_eq!(client::parse_white_status(&json!({"ret":0,"msg":"系统异常，请稍后"})).0, "black");
    assert_eq!(client::parse_white_status(&json!({"ret":0,"msg":"恭喜您成功参与"})).0, "white");
    assert_eq!(client::parse_white_status(&json!({"ret":1,"msg":"你已经参与过该活动"})).0, "white");
    assert_eq!(client::parse_white_status(&json!({"ret":10002,"msg":"活动已经结束了哦~"})).0, "white");
    assert_eq!(client::parse_white_status(&json!({"ret":0,"msg":"您未获取资格"})).0, "white");

    // 3) 备份安全导入（自动 .bak + 按 QQ 合并 + 历史合并去重）
    let tmp = tmp_dir("backup_import");
    let st = Arc::new(Store::new(Some(tmp.clone())));
    let mgr = Manager::new(st.clone());
    let local_a = mgr.add_account("uin=o10001; cw_openid=OLD", "10001", "本地号", "主号");
    st.record_snapshot(&local_a.uid, "2026-09-18", &json!({"qb": 2800}));

    let backup = json!({
        "accounts": [
            {"uid": "imp_1", "qq": "10001", "nickname": "导出号", "cookie": "uin=o10001; cw_openid=NEW", "last_ts": 9999999999i64},
            {"uid": "imp_2", "qq": "20002", "nickname": "新增号", "cookie": "uin=o20002"}
        ],
        "history": {
            "accounts": {
                "imp_1": [
                    {"date": "2026-09-18", "qb": 2800},
                    {"date": "2026-09-19", "qb": 3600}
                ],
                "imp_2": [
                    {"date": "2026-09-19", "qb": 1500}
                ]
            }
        }
    });
    let (cnt, hrows) = st.import_backup(&backup).expect("导入备份");
    assert_eq!(cnt, 2);
    assert_eq!(hrows, 3);
    mgr.reload_from_store();
    assert_eq!(mgr.account_count(), 2, "同 QQ 账号应合并而非重复新建");
    let rows_a = st.history_rows(&local_a.uid);
    assert_eq!(rows_a.len(), 2, "09-18 自动去重，09-19 成功合并到原 uid");
    assert_eq!(rows_a[1]["qb"].as_i64(), Some(3600));

    // 4) 取消标志验证
    assert!(!mgr.is_cancelled());
    mgr.cancel_query();
    assert!(mgr.is_cancelled());

    cleanup(&tmp);
}
