//! appauth.rs —— 统一单码应用授权登录（play.qq.com，一次扫码同时获取 cw_key + yun_key）

use std::collections::BTreeMap;

use rand::Rng;
use serde_json::{json, Value};

use crate::net::{self, Session};

pub const PLAY_APPID: &str = "102044027";
pub const PLAY_REDIRECT: &str = "https://play.qq.com/qqauth-login.html?appid=102044027";
pub const PLAY_LOGIN_INFO_URL: &str = "https://play.qq.com/cgi-bin/v2/common/get-login-info";
pub const YUN_APPID: &str = "101477677";

const PT_ORIGIN: &str = "https://ssl.ptlogin2.qq.com";
const PT_APPID: &str = "716027609";
const PT_DAID: &str = "383";
const LOGIN_JUMP: &str = "https://graph.qq.com/oauth2.0/login_jump";

/// 解析 `ptuiCB('code','...','url','...','msg','nick')` 里的单引号字段（零正则）
fn parse_ptui_cb(text: &str) -> Option<Vec<&str>> {
    let start = text.find("ptuiCB(")?;
    let mut rest = &text[start + 7..];
    let mut out = Vec::with_capacity(6);
    while let Some(q1) = rest.find('\'') {
        let after = &rest[q1 + 1..];
        let q2 = after.find('\'')?;
        out.push(&after[..q2]);
        rest = &after[q2 + 1..];
        if rest.trim_start().starts_with(')') { break; }
    }
    (out.len() >= 5).then_some(out)
}

fn guid() -> String {
    let mut rng = rand::thread_rng();
    format!(
        "{:08X}-{:04X}-{:04X}-{:04X}-{:012X}",
        rng.gen::<u32>(), rng.gen::<u16>(), (rng.gen::<u16>() & 0x0FFF) | 0x4000,
        (rng.gen::<u16>() & 0x3FFF) | 0x8000, rng.gen::<u64>() & 0xFFFF_FFFF_FFFF
    )
}

fn sanitize_err_msg(msg: &str) -> String {
    match msg.find("http://").or_else(|| msg.find("https://")) {
        Some(i) => msg[..i].trim_end_matches([',', ' ', '，', ';']).to_string(),
        None => msg.trim().to_string(),
    }
}

pub fn extract_code(text_or_url: &str) -> String {
    let bytes = text_or_url.as_bytes();
    let mut i = 0;
    while i + 6 <= bytes.len() {
        if (bytes[i] == b'?' || bytes[i] == b'&') && text_or_url[i + 1..].starts_with("code=") {
            let val: String = text_or_url[i + 6..]
                .chars()
                .take_while(|c| !matches!(c, '&' | '"' | '\'' | '\\' | '#') && !c.is_whitespace())
                .collect();
            if !val.is_empty() { return val; }
        }
        i += 1;
    }
    String::new()
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayTokens {
    pub cw_appid: String,
    pub cw_openid: String,
    pub cw_access_token: String,
    pub yun_appid: String,
    pub yun_openid: String,
    pub yun_access_token: String,
}

pub fn parse_play_login_info(v: &Value) -> Result<PlayTokens, String> {
    let ret = v.get("ret").and_then(|x| x.as_i64()).unwrap_or(-1);
    if ret != 0 {
        let msg = sanitize_err_msg(v.get("msg").and_then(|x| x.as_str()).unwrap_or(""));
        return Err(format!("换票接口错误 ret={ret} {msg}"));
    }
    let data = v.get("data").ok_or("get-login-info 缺少 data 字段")?;
    let cw = data.get("cw_key").ok_or("get-login-info 缺少 cw_key")?;
    let yun = data.get("yun_key").ok_or("get-login-info 缺少 yun_key")?;
    let get = |obj: &Value, k: &str| obj.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();

    let (cw_openid, cw_access_token) = (get(cw, "open_id"), get(cw, "access_token"));
    let (yun_openid, yun_access_token) = (get(yun, "open_id"), get(yun, "access_token"));
    if cw_openid.is_empty() || cw_access_token.is_empty() { return Err("get-login-info 未返回有效的 cw_key".into()); }
    if yun_openid.is_empty() || yun_access_token.is_empty() { return Err("get-login-info 未返回有效的 yun_key".into()); }

    let pick = |s: String, def: &str| if s.is_empty() { def.to_string() } else { s };
    Ok(PlayTokens {
        cw_appid: pick(get(cw, "appid"), PLAY_APPID),
        cw_openid, cw_access_token,
        yun_appid: pick(get(yun, "appid"), YUN_APPID),
        yun_openid, yun_access_token,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum AppStatus { Wait, Scanned, Ok, Expired, Cancel }

pub struct AppAuth {
    pub s: Session,
    pub qq: String,
    pub nickname: String,
    pub done: bool,
}

impl AppAuth {
    pub fn new() -> Result<Self, String> {
        Ok(Self { s: Session::new(15, None).map_err(|e| e.to_string())?, qq: String::new(), nickname: String::new(), done: false })
    }

    pub fn start(&mut self) -> Result<Vec<u8>, String> {
        let h = BTreeMap::from([("Referer".into(), "https://graph.qq.com/".into())]);
        let t: f64 = rand::thread_rng().gen();
        let q = format!(
            "{PT_ORIGIN}/ptqrshow?appid={PT_APPID}&e=2&l=M&s=3&d=72&v=4&t={t:.14}&daid={PT_DAID}&pt_3rd_aid={PLAY_APPID}&u1={}",
            net::urlencode_component(LOGIN_JUMP)
        );
        let r = self.s.get_timed(&q, Some(&h), 15).map_err(|e| e.to_string())?;
        if !r.body.starts_with(b"\x89PNG") { return Err(format!("出码失败：未拿到图片（{} 字节）", r.body.len())); }
        Ok(r.body)
    }

    pub fn poll(&mut self) -> (AppStatus, String) {
        let qrsig = self.s.get_cookie("qrsig");
        if qrsig.is_empty() { return (AppStatus::Wait, String::new()); }
        let h = BTreeMap::from([("Referer".into(), format!("{PT_ORIGIN}/"))]);
        let url = format!(
            "{PT_ORIGIN}/ptqrlogin?u1={}&ptqrtoken={}&ptredirect=0&h=1&t=1&g=1&from_ui=1&ptlang=2052&action=0-0-{}&js_ver=23111510&js_type=1&login_sig={}&pt_uistyle=40&aid={PT_APPID}&daid={PT_DAID}&pt_3rd_aid={PLAY_APPID}&&o1vId=&pt_js_version=v1.48.1",
            net::urlencode_component(LOGIN_JUMP), net::hash33(&qrsig),
            chrono::Local::now().timestamp_millis(), net::urlencode_component(&self.s.get_cookie("pt_login_sig"))
        );
        let Ok(r) = self.s.get_timed(&url, Some(&h), 10) else { return (AppStatus::Wait, String::new()); };
        let text = r.text();
        let Some(fields) = parse_ptui_cb(&text) else { return (AppStatus::Wait, String::new()); };
        if let Some(n) = fields.get(5).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            self.nickname = n.to_string();
        }
        match fields[0] {
            "0" => (AppStatus::Ok, fields[2].to_string()),
            "67" => (AppStatus::Scanned, String::new()),
            "65" | "68" => (AppStatus::Expired, String::new()),
            "53" | "54" => (AppStatus::Cancel, String::new()),
            _ => (AppStatus::Wait, String::new()),
        }
    }

    pub fn finish(&mut self, check_url: &str) -> Result<(), String> {
        let _ = self.s.follow(check_url, Some("https://ssl.ptlogin2.qq.com/"), Some(15), 8);
        let uin = { let u = self.s.get_cookie("uin"); if u.is_empty() { self.s.get_cookie("p_uin") } else { u } };
        let mut qq = net::qq_from_uin(&uin);
        if qq.is_empty() {
            if let Some(pos) = check_url.find("uin=") {
                let digits: String = check_url[pos + 4..].chars().take_while(|c| c.is_ascii_digit()).collect();
                if (5..=12).contains(&digits.len()) { qq = digits; }
            }
        }
        if qq.is_empty() { return Err("登录已确认，但未获取到 QQ 号".into()); }
        self.qq = qq;
        self.s.jar.set("ui", &guid());
        self.done = true;
        Ok(())
    }

    fn post_authorize(&mut self, extra: &[(&str, String)]) -> Result<(u16, String, Option<String>), String> {
        let p_skey = { let a = self.s.get_cookie("p_skey"); if a.is_empty() { self.s.get_cookie("skey") } else { a } };
        let hh = BTreeMap::from([
            ("Referer".into(), format!("https://graph.qq.com/oauth2.0/show?which=Login&display=pc&response_type=code&client_id={PLAY_APPID}")),
            ("Origin".into(), "https://graph.qq.com".into()),
            ("Content-Type".into(), "application/x-www-form-urlencoded".into()),
        ]);
        let mut data: Vec<(String, String)> = [
            ("response_type", "code"), ("client_id", PLAY_APPID), ("redirect_uri", PLAY_REDIRECT),
            ("scope", "all"), ("state", ""), ("switch", ""), ("from_ptlogin", "1"),
            ("src", "1"), ("update_auth", "1"), ("openapi", "1010"),
        ].iter().map(|(k, v)| ((*k).into(), (*v).into())).collect();
        data.push(("g_tk".into(), net::bkn(&p_skey).to_string()));
        for (k, v) in extra { data.push(((*k).into(), v.clone())); }

        let r = self.s.request("https://graph.qq.com/oauth2.0/authorize", Some(&data), Some(&hh), Some(15), false).map_err(|e| e.to_string())?;
        self.s.absorb_cookies(&r);
        let loc = r.location.clone().unwrap_or_default();
        let code = [&loc, &r.text()].iter().map(|s| extract_code(s)).find(|c| !c.is_empty());
        Ok((r.status, loc, code))
    }

    pub fn code(&mut self) -> Result<String, String> {
        if let Ok((_, _, Some(c))) = self.post_authorize(&[]) { return Ok(c); }
        let gurl = format!(
            "https://graph.qq.com/oauth2.0/authorize?response_type=code&client_id={PLAY_APPID}&scope=all&state=&redirect_uri={}",
            net::urlencode_component(PLAY_REDIRECT)
        );
        let _ = self.s.follow(&gurl, Some("https://graph.qq.com/"), Some(15), 6);
        let extra = [
            ("auth_time", chrono::Local::now().timestamp_millis().to_string()),
            ("ui", self.s.get_cookie("ui")),
        ];
        let (status, loc, code) = self.post_authorize(&extra)?;
        if let Some(c) = code { return Ok(c); }
        if let Some(pos) = loc.find("error=") {
            let err: String = loc[pos + 6..].chars().take_while(|c| c.is_ascii_digit()).collect();
            if !err.is_empty() { return Err(format!("authorize 被拒：error={err}")); }
        }
        Err(format!("authorize 未返回 code（status={status}）"))
    }

    /// 零 Cookie 干净请求换票，防止 graph.qq.com 的 p_skey 污染 oidb 验签
    pub fn fetch_play_tokens(&mut self, code: &str) -> Result<PlayTokens, String> {
        let h = BTreeMap::from([("Referer".into(), PLAY_REDIRECT.into()), ("Origin".into(), "https://play.qq.com".into())]);
        let r = self.s.post_json_clean(PLAY_LOGIN_INFO_URL, &json!({ "code": code }), Some(&h), Some(15)).map_err(|e| e.to_string())?;
        parse_play_login_info(&r.json().map_err(|e| format!("get-login-info 返回非 JSON（{e}）"))?)
    }
}

pub fn normalize_qq(q: &str) -> String {
    q.trim().trim_start_matches(['o', 'O']).trim_start_matches('0').to_string()
}

pub fn union_cookie(base: &str, other: &str) -> String {
    let mut out = base.trim().to_string();
    for t in other.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((k, _)) = t.split_once('=') {
            let key = format!("{}=", k.trim());
            if !out.split(';').any(|x| x.trim().starts_with(&key)) {
                out = if out.is_empty() { t.to_string() } else { format!("{out}; {t}") };
            }
        }
    }
    out
}

pub fn build_clean_account_cookie(qq: &str, t: &PlayTokens) -> String {
    let mut p = Vec::with_capacity(7);
    if !qq.is_empty() { p.push(format!("uin=o{}", normalize_qq(qq))); }
    p.push(format!("cw_appid={}", t.cw_appid));
    p.push(format!("cw_openid={}", t.cw_openid));
    p.push(format!("cw_access_token={}", t.cw_access_token));
    p.push(format!("yun_appid={}", t.yun_appid));
    p.push(format!("yun_openid={}", t.yun_openid));
    p.push(format!("yun_access_token={}", t.yun_access_token));
    p.join("; ")
}
