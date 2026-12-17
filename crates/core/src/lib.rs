//! lib.rs —— 核心逻辑层（与 Tauri 无关，可独立测试）

pub mod appauth;
pub mod client;
pub mod engine;
pub mod logger;
pub mod net;
pub mod stats;
pub mod store;

fn group_thousands(s: &str) -> String {
    let (sign, rest) = s.strip_prefix('-').map_or(("", s), |r| ("-", r));
    let (ip, dp) = rest.split_once('.').map_or((rest, None), |(i, d)| (i, Some(d)));
    let mut g = String::with_capacity(ip.len() + ip.len() / 3);
    for (i, ch) in ip.chars().enumerate() {
        if i > 0 && (ip.len() - i) % 3 == 0 { g.push(','); }
        g.push(ch);
    }
    dp.map_or_else(|| format!("{sign}{g}"), |d| format!("{sign}{g}.{d}"))
}

pub fn fmt_qb(raw: Option<i64>) -> String {
    raw.map_or_else(|| "--".into(), |v| group_thousands(&format!("{:.2}", v as f64 / 100.0)))
}

pub fn fmt_qb_delta(raw: Option<i64>) -> String {
    match raw {
        None => String::new(),
        Some(v) if v > 0 => format!("+{}", group_thousands(&format!("{:.2}", v as f64 / 100.0))),
        Some(v) if v < 0 => format!("-{}", group_thousands(&format!("{:.2}", (v as f64 / 100.0).abs()))),
        Some(_) => "持平".into(),
    }
}
