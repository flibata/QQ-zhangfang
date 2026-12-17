//! client.rs —— 查询接口（Q币 / 信用分 / 资料头像 / 黑白号，基于 cw_key + yun_key）

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::appauth::{PLAY_APPID, YUN_APPID};
use super::net::{self, Session};

pub const PAY_ORIGIN: &str = "https://api.unipay.qq.com";
pub const PAY_APPID: &str = "1450000186";
pub const OPENMOBILE_ORIGIN: &str = "https://openmobile.qq.com";
pub const AVATAR_ORIGIN: &str = "https://thirdqq.qlogo.cn";
pub const PAY_REFERER: &str = "https://my.pay.qq.com/";
pub const CREDIT_QQC_URL: &str = "https://gamecredit.qq.com/api/qqc/proxy/query_common_credit?auth_type=qqc";
pub const PLAY_WX_APPID2: &str = "wx951bdcac522929b6";
pub const PLAY_AMS_URL: &str = "https://play.qq.com/ams3.0.php";
pub const QQPLAY_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) qqplay/1.0.46 Chrome/114.0.5735.289 Electron/25.8.1 Safari/537.36";
pub const RET_QB_NO_AUTH: [i64; 2] = [1018, 101];

#[derive(Debug, Clone, PartialEq)]
pub enum QErr { Query(String), NeedLogin(String), NoPayAuth(String) }

impl QErr {
    pub fn message(&self) -> &str { match self { QErr::Query(m) | QErr::NeedLogin(m) | QErr::NoPayAuth(m) => m } }
    pub fn is_need_login(&self) -> bool { matches!(self, QErr::NeedLogin(_)) }
}
impl std::fmt::Display for QErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.message()) }
}
impl std::error::Error for QErr {}
pub type QResult<T> = std::result::Result<T, QErr>;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WalletResult {
    pub qq: String,
    pub nickname: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub avatar_url: String,
    #[serde(skip)]
    pub avatar_bytes: Option<Vec<u8>>,
    pub qb: Option<i64>,
    pub limit_qb: Option<i64>,
    pub score: Option<i64>,
    pub stars: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rank: Option<f64>,
    pub credit_mtime: Option<i64>,
    pub level: String,
    pub white_status: Option<String>,
    pub white_msg: String,
    pub errors: BTreeMap<String, String>,
    pub credit_ok: bool,
    pub pay_ok: bool,
    pub gender: String,
    pub region: String,
    pub ts: i64,
}

impl WalletResult {
    pub fn valid(&self) -> bool { self.pay_ok || self.credit_ok }
    pub fn to_snapshot(&self) -> Value {
        json!({ "ts": self.ts, "qb": self.qb, "score": self.score, "stars": self.stars,
                "nickname": self.nickname, "latest": { "qb": self.qb, "score": self.score } })
    }
}

pub fn score_level(score: Option<i64>) -> String {
    match score {
        None => "",
        Some(v) if v >= 900 => "信用极高",
        Some(v) if v >= 800 => "信用优秀",
        Some(v) if v >= 700 => "信用良好",
        Some(v) if v >= 600 => "信用一般",
        Some(v) if v >= 400 => "信用偏低",
        Some(_) => "信用较差",
    }.into()
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CwAuth { pub appid: String, pub openid: String, pub access_token: String }
impl CwAuth { pub fn ok(&self) -> bool { !self.openid.is_empty() && !self.access_token.is_empty() } }

pub fn build_cw_auth(s: &Session) -> CwAuth {
    let (mut openid, mut access_token, mut appid) = (s.get_cookie("cw_openid"), s.get_cookie("cw_access_token"), s.get_cookie("cw_appid"));
    if openid.is_empty() || access_token.is_empty() {
        let p_appid = s.get_cookie("pay_qq_appid");
        if s.get_cookie("pay_auth_ver") == "play_v2" || p_appid == PLAY_APPID {
            openid = s.get_cookie("pay_openid");
            access_token = s.get_cookie("pay_openkey");
            appid = p_appid;
        }
    }
    if appid.is_empty() { appid = PLAY_APPID.into(); }
    CwAuth { appid, openid, access_token }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct YunCreditAuth { pub appid: String, pub openid: String, pub access_token: String }
impl YunCreditAuth {
    pub fn cookie_header(&self) -> String { format!("appid={};openid={};access_token={};", self.appid, self.openid, self.access_token) }
}

pub fn build_yun_credit_auth(s: &Session) -> Option<YunCreditAuth> {
    let (openid, access_token) = (s.get_cookie("yun_openid"), s.get_cookie("yun_access_token"));
    if openid.is_empty() || access_token.is_empty() { return None; }
    let a = s.get_cookie("yun_appid");
    Some(YunCreditAuth { appid: if a.is_empty() { YUN_APPID.into() } else { a }, openid, access_token })
}

fn hdr(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect()
}

pub fn build_qb_url(auth: &CwAuth) -> String {
    let params: Vec<(String, String)> = [
        ("cmd", "24"), ("pf", "mds_qq_qb-__mds_sq_qb_-html5"), ("openid", &auth.openid),
        ("openkey", &auth.access_token), ("session_id", "openid"), ("session_type", "kp_accesstoken"),
        ("wxAppid2", PLAY_WX_APPID2), ("qq_appid", ""), ("offerId", PAY_APPID),
    ].iter().map(|(k, v)| ((*k).into(), (*v).into())).collect();
    format!("{PAY_ORIGIN}/v1/r/{PAY_APPID}/wechat_query?{}", net::urlencode_pairs(&params))
}

pub fn parse_qb_response(data: &Value) -> QResult<(Option<i64>, Option<i64>)> {
    let ret = data.get("ret").and_then(|v| v.as_i64()).unwrap_or(-1);
    let msg = data.get("msg").and_then(|v| v.as_str()).unwrap_or("");
    if RET_QB_NO_AUTH.contains(&ret) { return Err(QErr::NoPayAuth(format!("Q币接口 ret={ret} {msg}"))); }
    if ret != 0 { return Err(QErr::Query(format!("Q币接口返回 ret={ret} msg={msg}"))); }
    let qb = data.get("qqacct_balance").or_else(|| data.get("qb_balance")).and_then(|v| v.as_i64());
    Ok((qb, data.get("limit_qqacct_balance").and_then(|v| v.as_i64())))
}

pub fn query_qb(session: &mut Session, auth: &CwAuth, timeout: u64) -> QResult<(Option<i64>, Option<i64>)> {
    if !auth.ok() { return Err(QErr::NoPayAuth("缺少 Q币凭据，请重新扫码登录".into())); }
    let r = session.get_timed(&build_qb_url(auth), Some(&hdr(&[("Referer", PAY_REFERER)])), timeout).map_err(|e| QErr::Query(e.to_string()))?;
    parse_qb_response(&net::jsonp(&r.text(), None).map_err(|e| QErr::Query(e.to_string()))?)
}

pub fn query_credit(session: &mut Session, yun: &YunCreditAuth, timeout: u64) -> QResult<(Option<i64>, Option<i64>, Option<f64>, Option<i64>)> {
    let ck = yun.cookie_header();
    let h = hdr(&[("Cookie", &ck), ("Referer", CREDIT_QQC_URL), ("User-Agent", net::MOBILE_UA), ("Accept", "application/json, text/plain, */*")]);
    let r = session.request(CREDIT_QQC_URL, None, Some(&h), Some(timeout), true).map_err(|e| QErr::Query(e.to_string()))?;
    let data = r.json().map_err(|_| QErr::Query(format!("信用接口返回非 JSON: {}", r.text().chars().take(120).collect::<String>())))?;
    let err = data.get("err").and_then(|v| v.as_i64()).unwrap_or(-1);
    if err != 0 {
        return Err(QErr::NeedLogin(format!("信用接口 err={err} errmsg={}", data.get("errmsg").and_then(|v| v.as_str()).unwrap_or(""))));
    }
    let d = data.get("data").unwrap_or(&Value::Null);
    Ok((
        d.get("score").and_then(|v| v.as_i64()),
        d.get("stars").and_then(|v| v.as_i64()),
        d.get("rank").and_then(|v| v.as_f64()),
        d.get("mtime").and_then(|v| v.as_i64()).filter(|&v| v != 0),
    ))
}

pub fn query_userinfo(session: &mut Session, auth: &CwAuth, timeout: u64) -> QResult<Value> {
    if !auth.ok() { return Err(QErr::NoPayAuth("缺少 cw_key，无法获取 QQ 资料".into())); }
    let url = format!(
        "{OPENMOBILE_ORIGIN}/user/get_simple_userinfo?access_token={}&sdkp=a&openid={}&pf=openmobile_android&format=json&oauth_consumer_key={}",
        net::urlencode_plus(&auth.access_token), net::urlencode_plus(&auth.openid), net::urlencode_plus(&auth.appid),
    );
    let r = session.get_timed(&url, Some(&hdr(&[("Referer", "https://play.qq.com/")])), timeout).map_err(|e| QErr::Query(e.to_string()))?;
    let data = r.json().map_err(|e| QErr::Query(e.to_string()))?;
    let ret = data.get("ret").and_then(|v| v.as_i64()).unwrap_or(-1);
    if ret != 0 { return Err(QErr::Query(format!("QQ 资料接口 ret={ret} msg={}", data.get("msg").and_then(|v| v.as_str()).unwrap_or("")))); }
    let figureurl = ["figureurl_qq_2", "figureurl_qq_1", "figureurl_2", "figureurl"].iter()
        .find_map(|k| data.get(*k).and_then(|v| v.as_str()).filter(|s| !s.is_empty())).unwrap_or("");
    let s = |k: &str| data.get(k).and_then(|v| v.as_str()).unwrap_or("");
    Ok(json!({ "nickname": s("nickname").trim(), "figureurl": figureurl, "gender": s("gender"), "province": s("province"), "city": s("city") }))
}

fn rewrite_qlogo_size(mut u: String, size: u32) -> String {
    if let Some(i) = u.find("&s=") {
        let end = u[i + 3..].find(|c: char| !c.is_ascii_digit()).map_or(u.len(), |n| i + 3 + n);
        u.replace_range(i..end, &format!("&s={size}"));
    } else if let Some(slash) = u.trim_end_matches('/').rfind('/') {
        let trimmed = u.trim_end_matches('/');
        if !trimmed[slash + 1..].is_empty() && trimmed[slash + 1..].bytes().all(|b| b.is_ascii_digit()) {
            u = format!("{}/{size}", &trimmed[..slash]);
        }
    }
    u
}

pub fn download_avatar(session: &mut Session, url: &str, size: u32, timeout: u64) -> Option<Vec<u8>> {
    if url.is_empty() { return None; }
    let mut u = if url.starts_with("//") { format!("https:{url}") }
        else if let Some(rest) = url.strip_prefix("http://") { format!("https://{rest}") }
        else { url.to_string() };
    if u.contains("qlogo.cn") { u = rewrite_qlogo_size(u, size); }
    match session.get_timed(&u, Some(&hdr(&[("Referer", "https://play.qq.com/")])), timeout) {
        Ok(r) if r.status == 200 && r.body.len() > 64 => Some(r.body),
        _ => None,
    }
}

pub fn build_white_url(callback: &str) -> String {
    format!("{PLAY_AMS_URL}?actid=10232238&game=ddz&autosvr=true&serverList=&checkInstall=false&sid=&platid=1&area=2&roleid=1&plat=2&tt=1&_c=page&g_tk=5831&p_tk=&pvsrc=&s_p=1%7Chttp%7C&s_v=0&ozid=&vipid=&callback={callback}&cache=0")
}

pub fn build_white_cookie(cw: &CwAuth) -> String {
    format!("appid={};_b=Gameapp;openid={};access_token={}", cw.appid, cw.openid, cw.access_token)
}

pub fn parse_white_status(data: &Value) -> (String, String) {
    let msg = data.get("msg").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let status = if msg.contains("火爆") || msg.contains("未参与") { "invalid" }
        else if msg.contains("异常") { "black" }
        else { "white" };
    (status.into(), msg)
}

pub fn query_white_status(session: &mut Session, cw: &CwAuth, timeout: u64) -> Option<(String, String)> {
    if !cw.ok() { return None; }
    let cb = format!("json{}", chrono::Local::now().timestamp_millis());
    let ck = build_white_cookie(cw);
    let h = hdr(&[("Cookie", &ck), ("Referer", "https://play.qq.com"), ("User-Agent", QQPLAY_UA)]);
    let r = session.request(&build_white_url(&cb), None, Some(&h), Some(timeout), true).ok()?;
    Some(parse_white_status(&net::jsonp(&r.text(), Some(&cb)).ok()?))
}

pub fn query_all(
    session: &mut Session,
    qq: Option<&str>,
    timeout: u64,
    skip_profile: bool,
    cached_profile: Option<&Value>,
    has_avatar: bool,
) -> QResult<WalletResult> {
    let mut res = WalletResult { ts: chrono::Local::now().timestamp(), ..Default::default() };
    let cw = build_cw_auth(session);
    let yun = build_yun_credit_auth(session);
    res.qq = qq.filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| net::qq_from_uin(&session.get_cookie("uin")));

    // 1) 游戏信用分（yun_key）
    match &yun {
        Some(y) => match query_credit(session, y, timeout) {
            Ok((score, stars, rank, mtime)) => {
                res.score = score; res.stars = stars; res.rank = rank; res.credit_mtime = mtime;
                res.level = score_level(score); res.credit_ok = true;
            }
            Err(e) => { res.errors.insert("credit".into(), e.message().into()); }
        },
        None => { res.errors.insert("credit".into(), "缺少信用分凭据，请重新扫码登录".into()); }
    }

    // 2) 昵称与头像（命中缓存时完全零读盘、零重编码）
    let cached = cached_profile.unwrap_or(&Value::Null);
    let cstr = |k: &str| cached.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let cached_nick = cstr("nickname");
    if skip_profile && (!cached_nick.is_empty() || has_avatar) {
        res.nickname = cached_nick;
        res.avatar_url = cstr("avatar_url");
        res.gender = cstr("gender");
        res.region = cstr("region");
    } else {
        if cw.ok() {
            match query_userinfo(session, &cw, timeout) {
                Ok(info) => {
                    let s = |k: &str| info.get(k).and_then(|v| v.as_str()).unwrap_or("");
                    if !s("nickname").is_empty() { res.nickname = s("nickname").into(); }
                    if !s("figureurl").is_empty() { res.avatar_url = s("figureurl").into(); }
                    res.gender = s("gender").into();
                    res.region = [s("province"), s("city")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
                }
                Err(e) => { res.errors.insert("qqinfo".into(), e.message().into()); }
            }
        }
        if res.avatar_url.is_empty() && !res.qq.is_empty() {
            res.avatar_url = format!("{AVATAR_ORIGIN}/g?b=qq&nk={}&s=100", res.qq);
        }
        if !has_avatar {
            res.avatar_bytes = download_avatar(session, &res.avatar_url.clone(), 100, timeout);
        }
    }

    // 3) Q币余额（cw_key）
    match query_qb(session, &cw, timeout) {
        Ok((qb, limit_qb)) => { res.qb = qb; res.limit_qb = limit_qb; res.pay_ok = qb.is_some(); }
        Err(e) => { res.pay_ok = false; res.errors.insert("qb".into(), e.message().into()); }
    }

    // 4) 黑白号状态
    if cw.ok() && res.pay_ok {
        if let Some((st, msg)) = query_white_status(session, &cw, timeout) {
            res.white_status = Some(st);
            res.white_msg = msg;
        }
    }

    if !res.valid() {
        let msg = res.errors.get("qb").or_else(|| res.errors.get("credit")).cloned()
            .unwrap_or_else(|| "登录态已失效，请重新扫码登录".into());
        return Err(QErr::NeedLogin(msg));
    }
    Ok(res)
}
