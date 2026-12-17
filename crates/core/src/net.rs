//! net.rs —— 轻量 HTTP 会话（共享连接池 + 零正则 JSONP + 精确 Cookie/UA 覆写）

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::OnceLock;
use std::time::Duration;

use serde_json::Value;

pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
pub const MOBILE_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 11_0 like Mac OS X) AppleWebKit/604.1.38 (KHTML, like Gecko) Version/11.0 Mobile/15A372 Safari/604.1";

#[derive(Debug)]
pub struct HttpError(pub String);
impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.0) }
}
impl std::error::Error for HttpError {}
pub type Result<T> = std::result::Result<T, HttpError>;

fn shared_client(follow: bool) -> Result<reqwest::blocking::Client> {
    static FOLLOW: OnceLock<std::result::Result<reqwest::blocking::Client, String>> = OnceLock::new();
    static NOREDIR: OnceLock<std::result::Result<reqwest::blocking::Client, String>> = OnceLock::new();
    let slot = if follow { &FOLLOW } else { &NOREDIR };
    slot.get_or_init(|| {
        let policy = if follow { reqwest::redirect::Policy::limited(10) } else { reqwest::redirect::Policy::none() };
        reqwest::blocking::Client::builder()
            .user_agent(UA)
            .pool_max_idle_per_host(8)
            .connect_timeout(Duration::from_secs(10))
            .redirect(policy)
            .build()
            .map_err(|e| e.to_string())
    })
    .as_ref()
    .cloned()
    .map_err(|e| HttpError(e.clone()))
}

pub fn ascii_safe(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if (0x20..=0x7E).contains(&(ch as u32)) {
            out.push(ch);
        } else {
            let mut buf = [0u8; 4];
            for b in ch.encode_utf8(&mut buf).as_bytes() { let _ = write!(out, "%{b:02X}"); }
        }
    }
    out
}

fn percent_encode(s: &str, space_plus: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' if space_plus => out.push('+'),
            _ => { let _ = write!(out, "%{b:02X}"); }
        }
    }
    out
}

pub fn urlencode_component(s: &str) -> String { percent_encode(s, false) }
pub fn urlencode_plus(s: &str) -> String { percent_encode(s, true) }

pub fn urlencode_pairs(pairs: &[(String, String)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", urlencode_plus(k), urlencode_plus(v))).collect::<Vec<_>>().join("&")
}

pub fn cookie_val(cookie_str: &str, key: &str) -> String {
    cookie_str.split(';')
        .filter_map(|p| p.trim().split_once('='))
        .find(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim().to_string())
        .unwrap_or_default()
}

pub fn is_set_cookie_delete(header_value: &str) -> bool {
    let val = header_value.split(';').next().unwrap_or("").split_once('=').map_or("", |(_, v)| v.trim());
    let low = header_value.to_ascii_lowercase();
    val.is_empty() || low.contains("max-age=0") || low.contains("max-age=-") || low.contains("expires=thu, 01 jan 1970")
}

#[derive(Debug, Default, Clone)]
pub struct CookieJar { items: Vec<(String, String)> }

impl CookieJar {
    pub fn new() -> Self { Self::default() }
    pub fn is_empty(&self) -> bool { self.items.is_empty() }
    pub fn remove(&mut self, name: &str) { self.items.retain(|(n, _)| n != name); }

    pub fn set(&mut self, name: &str, value: &str) {
        if name.is_empty() { return; }
        if let Some(slot) = self.items.iter_mut().find(|(n, _)| n == name) {
            slot.1 = value.to_string();
        } else {
            self.items.push((name.to_string(), value.to_string()));
        }
    }

    pub fn set_cookie_string(&mut self, text: &str) {
        for part in text.split([';', '\n']) {
            if let Some((k, v)) = part.trim().split_once('=') {
                self.set(k.trim(), v.trim());
            }
        }
    }

    pub fn get(&self, name: &str) -> String {
        self.items.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()).unwrap_or_default()
    }

    pub fn get_fixed(&self, name: &str) -> String {
        let v = self.get(name);
        if v.is_ascii() || v.chars().any(|c| c as u32 > 0xFF) { return v; }
        let bytes: Vec<u8> = v.chars().map(|c| c as u8).collect();
        String::from_utf8(bytes).unwrap_or(v)
    }

    pub fn cookie_string(&self) -> String {
        self.items.iter().map(|(n, v)| {
            if v.is_ascii() { format!("{n}={v}") } else { format!("{n}={}", ascii_safe(v)) }
        }).collect::<Vec<_>>().join("; ")
    }

    pub fn apply_set_cookie(&mut self, header_value: &str) {
        let Some((name, val)) = header_value.split(';').next().unwrap_or("").trim().split_once('=') else { return };
        if is_set_cookie_delete(header_value) { self.remove(name.trim()); } else { self.set(name.trim(), val.trim()); }
    }
}

pub struct Response {
    pub status: u16,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
    pub location: Option<String>,
}

impl Response {
    pub fn text(&self) -> String {
        let ctype = self.headers.get("content-type").map_or("", |s| s.as_str()).to_ascii_lowercase();
        if ctype.contains("gbk") || ctype.contains("gb2312") {
            std::str::from_utf8(&self.body).map_or_else(|_| self.body.iter().map(|&b| b as char).collect(), str::to_string)
        } else {
            String::from_utf8_lossy(&self.body).into_owned()
        }
    }
    pub fn json(&self) -> Result<Value> {
        serde_json::from_str(&self.text()).map_err(|e| HttpError(format!("JSON 解析失败: {e}")))
    }
}

fn maybe_gunzip(raw: Vec<u8>) -> Vec<u8> {
    if raw.len() > 2 && raw[0] == 0x1f && raw[1] == 0x8b {
        use std::io::Read;
        let mut out = Vec::new();
        if flate2::read::GzDecoder::new(std::io::Cursor::new(&raw)).read_to_end(&mut out).is_ok() && !out.is_empty() {
            return out;
        }
    }
    raw
}

enum RequestBody<'a> { None, Form(&'a [(String, String)]), Json(&'a Value) }

#[derive(Clone)]
pub struct Session {
    pub jar: CookieJar,
    pub timeout: u64,
    client: reqwest::blocking::Client,
    client_noredirect: reqwest::blocking::Client,
}

impl Session {
    pub fn new(timeout: u64, cookie_string: Option<&str>) -> Result<Self> {
        let mut s = Self {
            jar: CookieJar::new(),
            timeout: timeout.max(1),
            client: shared_client(true)?,
            client_noredirect: shared_client(false)?,
        };
        if let Some(c) = cookie_string { s.jar.set_cookie_string(c); }
        Ok(s)
    }

    pub fn get_cookie(&self, name: &str) -> String { self.jar.get(name) }

    fn send(&self, url: &str, body: RequestBody<'_>, headers: Option<&BTreeMap<String, String>>, timeout: Option<u64>, follow: bool, send_cookies: bool) -> Result<Response> {
        let cli = if follow { &self.client } else { &self.client_noredirect };
        let mut rb = match body {
            RequestBody::None => cli.get(url),
            RequestBody::Form(d) => cli.post(url).form(d),
            RequestBody::Json(v) => cli.post(url).json(v),
        };
        let mut custom_cookie = false;
        if let Some(h) = headers {
            for (k, v) in h {
                if k.eq_ignore_ascii_case("cookie") { custom_cookie = true; }
                rb = rb.header(k.as_str(), v.as_str());
            }
        }
        if send_cookies && !custom_cookie && !self.jar.is_empty() {
            if let Ok(u) = reqwest::Url::parse(url) {
                if u.host_str().is_some_and(|h| { let l = h.to_ascii_lowercase(); l == "qq.com" || l.ends_with(".qq.com") }) {
                    rb = rb.header("Cookie", self.jar.cookie_string());
                }
            }
        }
        let resp = rb.timeout(Duration::from_secs(timeout.unwrap_or(self.timeout).max(1))).send().map_err(|e| HttpError(e.to_string()))?;
        let status = resp.status().as_u16();
        let final_url = resp.url().to_string();
        let mut headers_map = BTreeMap::new();
        for (k, v) in resp.headers() {
            let val = v.to_str().unwrap_or("").to_string();
            headers_map.entry(k.as_str().to_ascii_lowercase())
                .and_modify(|old: &mut String| { old.push('\n'); old.push_str(&val); })
                .or_insert(val);
        }
        let location = headers_map.get("location").cloned();
        let body = maybe_gunzip(resp.bytes().map_err(|e| HttpError(e.to_string()))?.to_vec());
        Ok(Response { status, url: final_url, headers: headers_map, body, location })
    }

    pub fn request(&self, url: &str, data: Option<&[(String, String)]>, headers: Option<&BTreeMap<String, String>>, timeout: Option<u64>, follow: bool) -> Result<Response> {
        self.send(url, data.map_or(RequestBody::None, RequestBody::Form), headers, timeout, follow, true)
    }

    pub fn post_json_clean(&self, url: &str, payload: &Value, headers: Option<&BTreeMap<String, String>>, timeout: Option<u64>) -> Result<Response> {
        self.send(url, RequestBody::Json(payload), headers, timeout, true, false)
    }

    /// 先处理删除指令再写入新值，防止同响应旧域删除覆盖新 Cookie
    pub fn absorb_cookies(&mut self, resp: &Response) {
        if let Some(v) = resp.headers.get("set-cookie") {
            let lines: Vec<&str> = v.split('\n').collect();
            for l in lines.iter().filter(|l| is_set_cookie_delete(l)) { self.jar.apply_set_cookie(l); }
            for l in lines.iter().filter(|l| !is_set_cookie_delete(l)) { self.jar.apply_set_cookie(l); }
        }
    }

    pub fn get_timed(&mut self, url: &str, headers: Option<&BTreeMap<String, String>>, timeout: u64) -> Result<Response> {
        let r = self.request(url, None, headers, Some(timeout), true)?;
        self.absorb_cookies(&r);
        Ok(r)
    }

    pub fn follow(&mut self, url: &str, referer: Option<&str>, timeout: Option<u64>, max_hops: usize) -> Result<Option<Response>> {
        let mut cur = url.to_string();
        let mut last = None;
        let mut h = BTreeMap::new();
        if let Some(r) = referer { h.insert("Referer".into(), r.into()); }
        for _ in 0..max_hops {
            let r = self.request(&cur, None, Some(&h), timeout, false)?;
            self.absorb_cookies(&r);
            let next = if matches!(r.status, 301 | 302 | 303 | 307 | 308) { r.location.clone() } else { None };
            last = Some(r);
            match next {
                Some(loc) => cur = reqwest::Url::parse(&cur).and_then(|b| b.join(&loc)).map_err(|e| HttpError(e.to_string()))?.to_string(),
                None => break,
            }
        }
        Ok(last)
    }
}

pub fn jsonp(text: &str, callback: Option<&str>) -> Result<Value> {
    let t = text.trim();
    if t.is_empty() { return Err(HttpError("空响应".into())); }
    if let Ok(v) = serde_json::from_str::<Value>(t) { return Ok(v); }
    if let Some(cb) = callback {
        if let Some(pos) = t.find(cb) {
            if let Some(inner) = t[pos + cb.len()..].trim_start().strip_prefix('(') {
                if let Some(body) = inner.trim_end().trim_end_matches(';').trim_end().strip_suffix(')') {
                    if let Ok(v) = serde_json::from_str::<Value>(body.trim()) { return Ok(v); }
                }
            }
        }
    }
    if let (Some(l), Some(r)) = (t.find(['{', '[']), t.rfind(['}', ']'])) {
        if l < r {
            if let Ok(v) = serde_json::from_str::<Value>(&t[l..=r]) { return Ok(v); }
        }
    }
    Err(HttpError(format!("无法解析为 JSON: {}", t.chars().take(160).collect::<String>())))
}

pub fn qq_from_uin(uin: &str) -> String {
    let v = uin.trim().strip_prefix(['o', 'O']).unwrap_or(uin.trim());
    if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) { v.to_string() } else { String::new() }
}

pub fn bkn(skey: &str) -> u64 {
    skey.chars().fold(5381u64, |h, ch| h.wrapping_add((h << 5).wrapping_add(ch as u64)) & 0x7FFF_FFFF)
}

pub fn hash33(text: &str) -> u32 {
    text.chars().fold(0u32, |e, ch| (e << 5).wrapping_add(e).wrapping_add(ch as u32)) & 0x7FFF_FFFF
}
