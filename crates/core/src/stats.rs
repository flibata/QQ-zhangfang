//! stats.rs —— 汇总统计与每日新增（零多余克隆纯函数）

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::client::WalletResult;

fn int_of(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() { None } else { t.parse().ok().or_else(|| t.parse::<f64>().ok().map(|f| f as i64)) }
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Delta {
    pub base_date: Option<String>,
    pub today_qb: Option<i64>,
    pub today_score: Option<i64>,
    pub qb: Option<i64>,
    pub score: Option<i64>,
    pub has_base: bool,
    pub has_today: bool,
}

/// 单账号：今日快照 vs 之前最近的有效基准快照（自动跳过中间 null 记录）
pub fn account_delta(history_rows: &[Value], today: &str) -> Delta {
    let (mut today_row, mut prev_any, mut prev_qb, mut prev_score) = (None, None, None, None);
    for r in history_rows {
        let d = r.get("date").and_then(|v| v.as_str()).unwrap_or("");
        if d.is_empty() { continue; }
        if d < today {
            prev_any = Some(r);
            if let Some(v) = int_of(r.get("qb")) { prev_qb = Some((d, v)); }
            if let Some(v) = int_of(r.get("score")) { prev_score = Some(v); }
        } else if d == today {
            today_row = Some(r);
        }
    }
    let today_qb = today_row.and_then(|r| int_of(r.get("qb")));
    let today_score = today_row.and_then(|r| int_of(r.get("score")));
    let base_date = prev_qb.map(|(d, _)| d.to_string())
        .or_else(|| prev_any.and_then(|r| r.get("date")).and_then(|v| v.as_str()).map(str::to_string));

    Delta {
        base_date,
        today_qb,
        today_score,
        qb: today_qb.zip(prev_qb).map(|(t, (_, p))| t - p),
        score: today_score.zip(prev_score).map(|(t, p)| t - p),
        has_base: today_row.is_some() && (prev_qb.is_some() || prev_any.is_some()),
        has_today: today_row.is_some(),
    }
}

#[derive(Debug, Clone, Default)]
pub struct Summary {
    pub accounts: usize,
    pub have_qb: usize,
    pub have_score: usize,
    pub total_qb: i64,
    pub today_qb: i64,
    pub no_base: usize,
    pub failed: usize,
    pub partial: usize,
    pub avg_score: Option<i64>,
    pub max_score: Option<i64>,
    pub min_score: Option<i64>,
}

/// 汇总所有账号（无行级拷贝排序，直接线性累加）
pub fn summarize(
    results: &BTreeMap<String, WalletResult>,
    deltas: &BTreeMap<String, Delta>,
    total_accounts: usize,
    expired_uids: &BTreeSet<String>,
    _qq_of: &dyn Fn(&str) -> String,
) -> Summary {
    let accounts = total_accounts.max(results.len());
    let mut s = Summary { accounts, no_base: accounts.saturating_sub(results.len()), ..Default::default() };
    let (mut score_sum, mut score_min, mut score_max) = (0i64, i64::MAX, i64::MIN);
    let mut counted_failed = BTreeSet::new();

    for (uid, r) in results {
        if let Some(v) = r.qb { s.total_qb += v; s.have_qb += 1; }
        match deltas.get(uid).and_then(|d| d.qb) {
            Some(v) => s.today_qb += v,
            None => s.no_base += 1,
        }
        if let Some(v) = r.score {
            s.have_score += 1;
            score_sum += v;
            score_min = score_min.min(v);
            score_max = score_max.max(v);
        }
        if expired_uids.contains(uid) || !r.valid() {
            s.failed += 1;
            counted_failed.insert(uid.as_str());
        } else if !r.errors.is_empty() {
            s.partial += 1;
        }
    }
    s.failed += expired_uids.iter().filter(|u| !counted_failed.contains(u.as_str())).count();
    if s.have_score > 0 {
        s.avg_score = Some(score_sum / s.have_score as i64);
        s.max_score = Some(score_max);
        s.min_score = Some(score_min);
    }
    s
}

pub fn series(history_rows: &[Value], key: &str, limit: usize) -> Vec<(String, i64)> {
    let mut pts: Vec<(String, i64)> = history_rows.iter().filter_map(|r| {
        let v = int_of(r.get(key))?;
        let d = r.get("date").and_then(|d| d.as_str()).filter(|s| !s.is_empty())?;
        Some((d.to_string(), v))
    }).collect();
    if pts.len() > limit { pts.drain(0..pts.len() - limit); }
    pts
}
