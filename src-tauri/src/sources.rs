use crate::analytics::{
    filter_and_flag_listings, matches_community, median_of, norm_name, round_digits,
};
use crate::anjuke::AnjukeCollector;
use crate::beike::{
    rent_verification_url, verification_list_url, BeikeCollector, BEIKE_CIRCUIT_OPEN, BEIKE_LOGIN_REQUIRED,
};
use crate::cities::{count_cities_for_source, resolve_city, CityInfo};
use crate::config::now_iso;
use crate::fang::FangCollector;
use crate::fc917::Fc917Collector;
use crate::five_i_five_j::FiveIFiveJCollector;
use crate::http_client::{
    is_legacy_beike_captcha, legacy_beike_verification_page, safe_beike_listing_url, HttpError,
    PoliteHttpClient,
};
use crate::lianjia::LianjiaCollector;
use crate::models::{BenchmarkInfo, Community, LianjiaSupplyInfo, ListingRecord};
use crate::wuba::WubaCollector;
use crate::xingfuli::XingfuliCollector;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const KNOWN_SOURCES: &[&str] = &[
    "beike",
    "xingfuli",
    "fang",
    "917fc",
    "5i5j",
    "anjuke",
    "wuba",
];
const CORE_SOURCES: &[&str] = &["beike", "xingfuli"];
const ALL_TRACKED_SOURCES: &[&str] = &[
    "beike",
    "xingfuli",
    "fang",
    "917fc",
    "5i5j",
    "anjuke",
    "wuba",
    "lianjia_beike",
];
const VALID_STRATEGIES: &[&str] = &[
    "core_first",
    "auto_fallback",
    "multi_merge",
    "beike",
    "xingfuli",
    "fang",
    "917fc",
    "5i5j",
    "anjuke",
    "wuba",
];

const BLOCKED_COOLDOWN_SECS: i64 = 1800;
const ERROR_COOLDOWN_SECS: i64 = 900;
const ERROR_BREAKER_THRESHOLD: u32 = 3;
const FIVE8_ANON_BATCH_BUDGET: usize = 6;
const FIVE8_AUTH_BATCH_BUDGET: usize = 18;
const MAX_ALERTS: usize = 40;

fn lock_or_recover<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceConfig {
    #[serde(default = "default_strategy")]
    pub strategy: String,
    #[serde(default = "default_priority")]
    pub priority: Vec<String>,
    #[serde(default = "default_enabled")]
    pub enabled_sources: Vec<String>,
    #[serde(default = "default_min_samples")]
    pub min_samples_before_fallback: usize,
}

fn default_strategy() -> String {
    "xingfuli".to_string()
}

fn default_priority() -> Vec<String> {
    KNOWN_SOURCES.iter().map(|s| s.to_string()).collect()
}

fn default_enabled() -> Vec<String> {
    KNOWN_SOURCES.iter().map(|s| s.to_string()).collect()
}

fn default_min_samples() -> usize {
    3
}

impl Default for SourceConfig {
    fn default() -> Self {
        Self {
            strategy: default_strategy(),
            priority: default_priority(),
            enabled_sources: default_enabled(),
            min_samples_before_fallback: default_min_samples(),
        }
    }
}

impl SourceConfig {
    pub fn normalized(mut self) -> Self {
        if !VALID_STRATEGIES.contains(&self.strategy.as_str()) {
            self.strategy = default_strategy();
        }
        let mut prio = Vec::new();
        for s in self.priority {
            if KNOWN_SOURCES.contains(&s.as_str()) && !prio.contains(&s) {
                prio.push(s);
            }
        }
        for &s in KNOWN_SOURCES {
            if !prio.iter().any(|x| x == s) {
                prio.push(s.to_string());
            }
        }
        self.priority = prio;

        let mut enabled = Vec::new();
        for s in self.enabled_sources {
            if KNOWN_SOURCES.contains(&s.as_str()) && !enabled.contains(&s) {
                enabled.push(s);
            }
        }
        if enabled.is_empty() {
            enabled.push("xingfuli".to_string());
        }
        self.enabled_sources = enabled;
        self.min_samples_before_fallback = self.min_samples_before_fallback.clamp(1, 20);
        self
    }

    fn is_enabled(&self, id: &str) -> bool {
        self.enabled_sources.iter().any(|s| s == id)
    }
}

fn source_display_name(id: &str) -> &'static str {
    match id {
        "fang" | "fang_esf" | "fang_zu" | "fang_zf" => "房天下",
        "xingfuli" | "xingfuli_esf" | "xingfuli_zu" => "幸福里",
        "917fc" | "917fc_esf" | "917fc_zu" => "917房产网",
        "5i5j" | "5i5j_esf" | "5i5j_zu" => "我爱我家",
        "beike" | "beike_esf" | "beike_zu" => "贝壳找房",
        "anjuke" | "anjuke_esf" | "anjuke_zu" => "安居客",
        "wuba" | "wuba_esf" | "wuba_zu" => "58同城",
        "lianjia" => "链家",
        "lianjia+beike" | "lianjia_beike" => "链家/贝壳",
        _ => "其他来源",
    }
}

pub(crate) fn canonical_source_id(raw_source: &str) -> &'static str {
    if raw_source.starts_with("fang") {
        "fang"
    } else if raw_source.starts_with("xingfuli") {
        "xingfuli"
    } else if raw_source.starts_with("917fc") {
        "917fc"
    } else if raw_source.starts_with("5i5j") {
        "5i5j"
    } else if raw_source.starts_with("beike") {
        "beike"
    } else if raw_source.starts_with("anjuke") {
        "anjuke"
    } else if raw_source.starts_with("wuba") {
        "wuba"
    } else if raw_source.starts_with("lianjia") {
        "lianjia_beike"
    } else {
        "other"
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SourceHealthEntry {
    source_id: String,
    #[serde(default = "default_health_state")]
    state: String,
    #[serde(default)]
    total_requests: u64,
    #[serde(default)]
    ok_count: u64,
    #[serde(default)]
    empty_count: u64,
    #[serde(default)]
    error_count: u64,
    #[serde(default)]
    blocked_count: u64,
    #[serde(default)]
    consecutive_errors: u32,
    #[serde(default)]
    consecutive_empty: u32,
    #[serde(default)]
    avg_latency_ms: u64,
    #[serde(default)]
    last_ok_at: String,
    #[serde(default)]
    last_error_at: String,
    #[serde(default)]
    last_error: String,
    #[serde(default)]
    verification_page: Option<String>,
    #[serde(default)]
    breaker_reason: String,
    #[serde(default)]
    cooldown_until_epoch: Option<i64>,
}

fn default_health_state() -> String {
    "healthy".to_string()
}

impl SourceHealthEntry {
    fn reset_breaker(&mut self) {
        self.state = "healthy".to_string();
        self.verification_page = None;
        self.consecutive_errors = 0;
        self.consecutive_empty = 0;
        self.cooldown_until_epoch = None;
        self.breaker_reason.clear();
    }

    fn new(source_id: &str) -> Self {
        Self {
            source_id: source_id.to_string(),
            state: "healthy".to_string(),
            total_requests: 0,
            ok_count: 0,
            empty_count: 0,
            error_count: 0,
            blocked_count: 0,
            consecutive_errors: 0,
            consecutive_empty: 0,
            avg_latency_ms: 0,
            last_ok_at: String::new(),
            last_error_at: String::new(),
            last_error: String::new(),
            verification_page: None,
            breaker_reason: String::new(),
            cooldown_until_epoch: None,
        }
    }

    fn effective_state(&self, now_epoch: i64) -> String {
        if self.state == "circuit_open" {
            if let Some(until) = self.cooldown_until_epoch {
                if now_epoch >= until {
                    return "half_open".to_string();
                }
            }
        }
        self.state.clone()
    }

    fn cooldown_remaining_secs(&self, now_epoch: i64) -> i64 {
        if self.state != "circuit_open" {
            return 0;
        }
        self.cooldown_until_epoch
            .map(|u| (u - now_epoch).max(0))
            .unwrap_or(0)
    }

    fn success_rate_pct(&self) -> Option<f64> {
        if self.total_requests == 0 {
            return None;
        }
        let non_err = self.ok_count + self.empty_count;
        Some(round_digits(
            (non_err as f64 / self.total_requests as f64) * 100.0,
            1,
        ))
    }

    fn to_json(&self, now_epoch: i64) -> Value {
        let eff_state = self.effective_state(now_epoch);
        let rem = self.cooldown_remaining_secs(now_epoch);
        let mut entry = json!({
            "source_id": self.source_id,
            "name": source_display_name(&self.source_id),
            "state": eff_state,
            "total_requests": self.total_requests,
            "ok_count": self.ok_count,
            "empty_count": self.empty_count,
            "error_count": self.error_count,
            "blocked_count": self.blocked_count,
            "consecutive_errors": self.consecutive_errors,
            "consecutive_empty": self.consecutive_empty,
            "success_rate_pct": self.success_rate_pct(),
            "avg_latency_ms": self.avg_latency_ms,
            "last_ok_at": self.last_ok_at,
            "last_error_at": self.last_error_at,
            "last_error": self.last_error,
            "breaker_reason": self.breaker_reason,
            "cooldown_until_epoch": self.cooldown_until_epoch,
            "cooldown_remaining_secs": rem,
        });
        if self.source_id == "beike" && matches!(eff_state.as_str(), "circuit_open" | "half_open") {
            if let Some(page) = &self.verification_page {
                entry["verification_page"] = json!(page);
            }
        }
        entry
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceAlert {
    pub timestamp: String,
    pub source_id: String,
    pub source_name: String,
    pub level: String,
    pub kind: String,
    pub message: String,
}

impl SourceAlert {
    fn blocked(source_id: &str, timestamp: &str) -> Self {
        Self {
            timestamp: timestamp.to_string(),
            source_id: source_id.to_string(),
            source_name: source_display_name(source_id).to_string(),
            level: "error".to_string(),
            kind: "blocked".to_string(),
            message: format!(
                "{} 触发风控/验证码已自动熔断（冷却 30 分钟），其余数据源不受影响",
                source_display_name(source_id)
            ),
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct TelemetryState {
    entries: BTreeMap<String, SourceHealthEntry>,
    alerts: VecDeque<SourceAlert>,
    updated_at: String,
}

pub struct SourceHealthRegistry {
    inner: Mutex<TelemetryState>,
}

impl Default for SourceHealthRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl SourceHealthRegistry {
    pub(crate) fn new() -> Self {
        let mut entries = BTreeMap::new();
        for &id in ALL_TRACKED_SOURCES {
            entries.insert(id.to_string(), SourceHealthEntry::new(id));
        }
        Self {
            inner: Mutex::new(TelemetryState {
                entries,
                alerts: VecDeque::new(),
                updated_at: String::new(),
            }),
        }
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, TelemetryState> {
        lock_or_recover(&self.inner)
    }

    fn push_alert_locked(st: &mut TelemetryState, alert: SourceAlert) {
        if let Some(last) = st.alerts.front() {
            if last.source_id == alert.source_id
                && last.kind == alert.kind
                && last.message == alert.message
            {
                return;
            }
        }
        st.alerts.push_front(alert);
        while st.alerts.len() > MAX_ALERTS {
            st.alerts.pop_back();
        }
    }

    pub fn can_attempt(&self, source_id: &str) -> Result<bool, String> {
        let mut st = self.lock_state();
        let entry = st
            .entries
            .entry(source_id.to_string())
            .or_insert_with(|| SourceHealthEntry::new(source_id));
        Self::begin_attempt(entry)
    }

    fn begin_attempt(entry: &mut SourceHealthEntry) -> Result<bool, String> {
        let now = now_epoch_secs();
        if entry.state == "circuit_open" {
            if let Some(until) = entry.cooldown_until_epoch {
                if now < until {
                    let rem_min = ((until - now) + 59) / 60;
                    let reason = if entry.breaker_reason.is_empty() {
                        "熔断冷却中"
                    } else {
                        entry.breaker_reason.as_str()
                    };
                    return Err(format!("{reason}（剩余约 {rem_min} 分钟）"));
                }
                entry.state = "half_open".to_string();
                return Ok(true);
            }
            return Err(format!(
                "{} 已熔断：{}",
                source_display_name(&entry.source_id),
                entry.breaker_reason
            ));
        }
        Ok(false)
    }

    pub fn record_success(&self, source_id: &str, matched_n: usize, elapsed_ms: u64) {
        Self::record_success_locked(&mut self.lock_state(), source_id, matched_n, elapsed_ms);
    }

    fn record_success_locked(st: &mut TelemetryState, source_id: &str, matched_n: usize, elapsed_ms: u64) {
        let ts = now_iso();
        let entry = st
            .entries
            .entry(source_id.to_string())
            .or_insert_with(|| SourceHealthEntry::new(source_id));

        let prev_state = entry.state.clone();
        entry.total_requests += 1;
        entry.avg_latency_ms = if entry.avg_latency_ms == 0 {
            elapsed_ms
        } else {
            (entry.avg_latency_ms * 3 + elapsed_ms) / 4
        };
        entry.consecutive_errors = 0;
        entry.verification_page = None;
        entry.last_ok_at = ts.clone();

        if matched_n > 0 {
            entry.ok_count += 1;
            entry.consecutive_empty = 0;
            entry.state = "healthy".to_string();
            entry.cooldown_until_epoch = None;
            entry.breaker_reason.clear();
            if prev_state != "healthy" {
                let alert = SourceAlert {
                    timestamp: ts.clone(),
                    source_id: source_id.to_string(),
                    source_name: source_display_name(source_id).to_string(),
                    level: "info".to_string(),
                    kind: "recovered".to_string(),
                    message: format!("{} 已恢复正常采集", source_display_name(source_id)),
                };
                Self::push_alert_locked(st, alert);
            }
        } else {
            entry.empty_count += 1;
            entry.consecutive_empty += 1;
            if prev_state == "half_open" || prev_state == "needs_cookie" {
                entry.state = "healthy".to_string();
                entry.cooldown_until_epoch = None;
                entry.breaker_reason.clear();
            } else if entry.consecutive_empty >= 10 && entry.ok_count == 0 {
                entry.state = "degraded".to_string();
                entry.breaker_reason = "连续 10 次返回空结果（请确认城市覆盖或页面结构变化）".to_string();
                let alert = SourceAlert {
                    timestamp: ts.clone(),
                    source_id: source_id.to_string(),
                    source_name: source_display_name(source_id).to_string(),
                    level: "warn".to_string(),
                    kind: "degraded".to_string(),
                    message: format!(
                        "{} 连续 {} 次空响应，建议点击探活核查",
                        source_display_name(source_id),
                        entry.consecutive_empty
                    ),
                };
                Self::push_alert_locked(st, alert);
            }
        }
        st.updated_at = ts;
    }

    pub fn record_error(
        &self,
        source_id: &str,
        err: &HttpError,
        elapsed_ms: u64,
    ) -> SourceAlert {
        Self::record_error_locked(&mut self.lock_state(), source_id, err, elapsed_ms)
    }

    fn record_error_locked(st: &mut TelemetryState, source_id: &str, err: &HttpError, elapsed_ms: u64) -> SourceAlert {
        let ts = now_iso();
        let now_ep = now_epoch_secs();
        let entry = st
            .entries
            .entry(source_id.to_string())
            .or_insert_with(|| SourceHealthEntry::new(source_id));

        let was_half_open = entry.state == "half_open";
        // A local short-circuit is the same incident, not a new HTTP response.
        if source_id == "beike"
            && (entry.state == "circuit_open" || was_half_open)
            && matches!(err, HttpError::Blocked(reason) if reason.as_str() == BEIKE_CIRCUIT_OPEN)
        {
            return SourceAlert::blocked(source_id, &entry.last_error_at);
        }
        entry.total_requests += 1;
        if elapsed_ms > 0 {
            entry.avg_latency_ms = if entry.avg_latency_ms == 0 {
                elapsed_ms
            } else {
                (entry.avg_latency_ms * 3 + elapsed_ms) / 4
            };
        }
        entry.last_error_at = ts.clone();
        entry.last_error = truncate_err(&err.to_string(), 220);
        entry.verification_page = if source_id == "beike" {
            err.beike_verification_page().map(str::to_owned)
        } else {
            None
        };

        let alert = match err {
            HttpError::AuthRequired(_) => {
                entry.state = "needs_cookie".to_string();
                entry.cooldown_until_epoch = None;
                entry.breaker_reason = "需要配置或更新本机浏览器登录 Cookie".to_string();
                SourceAlert {
                    timestamp: ts.clone(),
                    source_id: source_id.to_string(),
                    source_name: source_display_name(source_id).to_string(),
                    level: "warn".to_string(),
                    kind: "needs_cookie".to_string(),
                    message: format!(
                        "{} 需要有效登录 Cookie 或登录态已过期，请在「数据源与 Cookie」中更新",
                        source_display_name(source_id)
                    ),
                }
            }
            HttpError::Blocked(_) => {
                entry.blocked_count += 1;
                entry.consecutive_errors += 1;
                entry.state = "circuit_open".to_string();
                entry.cooldown_until_epoch = Some(now_ep + BLOCKED_COOLDOWN_SECS);
                entry.breaker_reason = "触发风控/验证码，已自动熔断并冷却 30 分钟".to_string();
                SourceAlert::blocked(source_id, &ts)
            }
            HttpError::Other(_) => {
                entry.error_count += 1;
                entry.consecutive_errors += 1;
                if was_half_open || entry.consecutive_errors >= ERROR_BREAKER_THRESHOLD {
                    entry.state = "circuit_open".to_string();
                    entry.cooldown_until_epoch = Some(now_ep + ERROR_COOLDOWN_SECS);
                    entry.breaker_reason = format!(
                        "连续 {} 次超时/服务端异常，已熔断冷却 15 分钟",
                        entry.consecutive_errors
                    );
                    SourceAlert {
                        timestamp: ts.clone(),
                        source_id: source_id.to_string(),
                        source_name: source_display_name(source_id).to_string(),
                        level: "error".to_string(),
                        kind: "error_breaker".to_string(),
                        message: format!(
                            "{} 连续 {} 次请求失败已自动熔断（冷却 15 分钟），由备源接管",
                            source_display_name(source_id),
                            entry.consecutive_errors
                        ),
                    }
                } else {
                    entry.state = "degraded".to_string();
                    entry.breaker_reason = format!("最近请求异常（连续 {} 次）", entry.consecutive_errors);
                    SourceAlert {
                        timestamp: ts.clone(),
                        source_id: source_id.to_string(),
                        source_name: source_display_name(source_id).to_string(),
                        level: "warn".to_string(),
                        kind: "degraded".to_string(),
                        message: format!(
                            "{} 单次请求异常（连续 {}/{} 次）：{}",
                            source_display_name(source_id),
                            entry.consecutive_errors,
                            ERROR_BREAKER_THRESHOLD,
                            truncate_err(&entry.last_error, 90)
                        ),
                    }
                }
            }
        };

        Self::push_alert_locked(st, alert.clone());
        st.updated_at = ts;
        alert
    }

    fn record_degraded(&self, source_id: &str, kind: &str, reason: &str) -> SourceAlert {
        let ts = now_iso();
        let mut st = self.lock_state();
        let entry = st
            .entries
            .entry(source_id.to_string())
            .or_insert_with(|| SourceHealthEntry::new(source_id));
        if entry.state == "healthy" {
            entry.state = "degraded".to_string();
        }
        entry.verification_page = None;
        entry.breaker_reason = reason.to_string();
        let alert = SourceAlert {
            timestamp: ts.clone(),
            source_id: source_id.to_string(),
            source_name: source_display_name(source_id).to_string(),
            level: "warn".to_string(),
            kind: kind.to_string(),
            message: format!("{}：{}", source_display_name(source_id), reason),
        };
        Self::push_alert_locked(&mut st, alert.clone());
        st.updated_at = ts;
        alert
    }

    pub(crate) fn reset_source_state(&self, source_id: &str) {
        let ts = now_iso();
        let mut st = self.lock_state();
        if let Some(entry) = st.entries.get_mut(source_id) {
            entry.reset_breaker();
        }
        st.updated_at = ts;
    }

    fn reset_all(&self, clear_stats: bool) {
        let ts = now_iso();
        let mut st = self.lock_state();
        if clear_stats {
            st.entries.clear();
            for &id in ALL_TRACKED_SOURCES {
                st.entries.insert(id.to_string(), SourceHealthEntry::new(id));
            }
            st.alerts.clear();
        } else {
            for entry in st.entries.values_mut() {
                entry.reset_breaker();
            }
        }
        st.updated_at = ts;
    }

    pub fn set_cooldown_for_test(&self, source_id: &str, cooldown_until_epoch: i64, reason: &str) {
        let mut st = self.lock_state();
        let entry = st
            .entries
            .entry(source_id.to_string())
            .or_insert_with(|| SourceHealthEntry::new(source_id));
        entry.state = "circuit_open".to_string();
        entry.cooldown_until_epoch = Some(cooldown_until_epoch);
        entry.breaker_reason = reason.to_string();
    }

    pub fn get_entry_json(&self, source_id: &str) -> Value {
        let now = now_epoch_secs();
        let st = self.lock_state();
        st.entries
            .get(source_id)
            .map(|e| e.to_json(now))
            .unwrap_or_else(|| SourceHealthEntry::new(source_id).to_json(now))
    }

    pub(crate) fn snapshot_summary_json(&self) -> Value {
        let now = now_epoch_secs();
        let st = self.lock_state();
        let mut by_source = Map::new();
        for &id in ALL_TRACKED_SOURCES {
            let e = st
                .entries
                .get(id)
                .cloned()
                .unwrap_or_else(|| SourceHealthEntry::new(id));
            by_source.insert(id.to_string(), e.to_json(now));
        }
        let alerts: Vec<SourceAlert> = st.alerts.iter().take(15).cloned().collect();
        json!({
            "updated_at": st.updated_at,
            "by_source": by_source,
            "alerts": alerts,
        })
    }

    pub fn recent_alerts(&self, limit: usize) -> Vec<SourceAlert> {
        let st = self.lock_state();
        st.alerts.iter().take(limit).cloned().collect()
    }

    pub(crate) fn export_json(&self) -> Value {
        let st = self.lock_state();
        serde_json::to_value(&*st).unwrap_or_else(|_| json!({}))
    }

    pub(crate) fn load_json(&self, val: &Value) {
        let mut saved = val.clone();
        if let Some(entries) = saved.get_mut("entries").and_then(Value::as_object_mut) {
            for (id, row) in entries {
                let Some(entry) = row.as_object_mut() else {
                    continue;
                };
                if id != "beike" || entry.get("source_id").and_then(Value::as_str) != Some("beike") {
                    entry.remove("verification_page");
                    continue;
                }
                let field = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default();
                let last_error = field("last_error");
                let page = if matches!(field("state"), "circuit_open" | "half_open") {
                    match entry.get("verification_page") {
                        Some(value) => value.as_str().and_then(safe_beike_listing_url),
                        None if field("last_ok_at").is_empty()
                            || field("last_ok_at") < field("last_error_at") => {
                            legacy_beike_verification_page(last_error)
                        }
                        None => None,
                    }
                } else {
                    None
                };
                if is_legacy_beike_captcha(last_error) {
                    entry.insert("last_error".into(), json!("SourceBlocked: 贝壳要求人工安全验证"));
                }
                entry.insert("verification_page".into(), json!(page));
            }
        }
        if let Ok(mut parsed) = serde_json::from_value::<TelemetryState>(saved) {
            for &id in ALL_TRACKED_SOURCES {
                parsed
                    .entries
                    .entry(id.to_string())
                    .or_insert_with(|| SourceHealthEntry::new(id));
            }
            let mut st = self.lock_state();
            *st = parsed;
        }
    }
}

fn truncate_err(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod verification_page_tests {
    use super::*;

    const LISTING: &str = "https://fz.ke.com/ershoufang/c123/";
    const OLD_ERROR: &str = "SourceBlocked: Source gated by anti-bot/CAPTCHA/rate-limit (status=200, url=https://hip.ke.com/captcha?ext=ignored&location=https%3A%2F%2Ffz.ke.com%2Fershoufang%2Fc123%2F)";

    fn no_request(_: &str) -> Result<usize, HttpError> {
        panic!("unexpected HTTP attempt")
    }

    #[test]
    fn manual_check_validates_target_and_preserves_prior_incident() {
        let sources = SourceManager::new(Arc::new(PoliteHttpClient::new()));
        for (target, city, status) in [
            ("last_blocked", "福州", "no_target"),
            ("https://example.org", "福州", "invalid_target"),
            ("rent", "unrecognized", "unsupported_city"),
        ] {
            let result = sources.verify_beike_access_with(target, city, "", no_request);
            assert_eq!(result["status"], status);
            assert_eq!(result["attempted"], false);
        }
        sources.telemetry.record_error("beike", &HttpError::beike_captcha(LISTING), 1);
        let incident = sources.telemetry.export_json();
        let mismatched = sources.verify_beike_access_with("rent", "厦门", "", no_request);
        assert_eq!(mismatched["status"], "invalid_target");
        assert_eq!(mismatched["page_url"], LISTING);
        let waiting = sources.verify_beike_access_with("last_blocked", "", "", no_request);
        assert_eq!(waiting["status"], "cooldown");
        assert_eq!(waiting["page_url"], LISTING);
        assert_eq!(sources.test_cookie("beike", "福州", "").unwrap()["attempted"], false);
        assert_eq!(sources.telemetry.export_json(), incident);

        sources.telemetry.set_cooldown_for_test("beike", 1, "已到期");
        let verified = sources.verify_beike_access_with("last_blocked", "https://example.org", "ignored", |url| {
            assert_eq!(url, LISTING);
            let duplicate = sources.verify_beike_access_with("last_blocked", "", "", no_request);
            assert_eq!(duplicate["status"], "busy");
            Ok(3)
        });
        assert_eq!(verified["ok"], true);
        assert_eq!(verified["fetched_count"], 3);
        assert_eq!(verified["attempted"], true);
        assert!(sources.telemetry.get_entry_json("beike")["verification_page"].is_null());

        let detail = "https://fz.ke.com/ershoufang/123.html";
        sources.telemetry.record_error("beike", &HttpError::beike_captcha(detail), 1);
        sources.telemetry.set_cooldown_for_test("beike", 1, "已到期");
        let before = sources.telemetry.export_json();
        let unsupported = sources.verify_beike_access_with("last_blocked", "", "", no_request);
        assert_eq!(unsupported["status"], "invalid_target");
        assert_eq!(unsupported["attempted"], false);
        assert_eq!(sources.telemetry.export_json(), before);
    }

    #[test]
    fn manual_rent_check_distinguishes_empty_captcha_and_login() {
        let sources = SourceManager::new(Arc::new(PoliteHttpClient::new()));
        let url = rent_verification_url("fz", "小区").unwrap();
        let empty = sources.verify_beike_access_with("rent", "福州", "小区", |page| {
            assert_eq!(page, url);
            Ok(0)
        });
        assert_eq!(empty["status"], "empty");
        assert_eq!(empty["ok"], true);

        let blocked = sources.verify_beike_access_with("rent", "福州", "小区", |page| Err(HttpError::beike_captcha(page)));
        assert_eq!(blocked["status"], "needs_verification");
        assert_eq!(blocked["page_url"], url);
        sources.telemetry.set_cooldown_for_test("beike", 1, "已到期");
        let login = sources.verify_beike_access_with("rent", "福州", "小区", |_| Err(HttpError::AuthRequired("401".into())));
        assert_eq!(login["status"], "needs_cookie");
        assert_eq!(login["attempted"], true);
        assert!(login["message"].as_str().unwrap().contains("访客会话"));
        let stored = sources.telemetry.export_json();
        let skipped = sources.verify_beike_access_with("rent", "福州", "", no_request);
        assert_eq!(skipped["status"], "needs_cookie");
        assert_eq!(skipped["attempted"], false);
        assert!(skipped["message"].as_str().unwrap().contains("上次"));
        assert_eq!(sources.telemetry.export_json(), stored);

        sources.telemetry.reset_source_state("beike");
        sources.http.set_platform_cookie("beike", "fixture=synthetic");
        let rejected = sources.verify_beike_access_with("rent", "福州", "", |_| Err(HttpError::AuthRequired("401".into())));
        assert!(rejected["message"].as_str().unwrap().contains("已配置的会话未获接受"));
    }

    #[test]
    fn successful_check_cannot_clear_a_different_concurrent_gate() {
        let sources = SourceManager::new(Arc::new(PoliteHttpClient::new()));
        sources.verify_beike_access_with("rent", "福州", "", |_| {
            sources.telemetry.record_error("beike", &HttpError::beike_captcha(LISTING), 1);
            Ok(2)
        });
        let info = sources.telemetry.get_entry_json("beike");
        assert_eq!(info["verification_page"], LISTING);
        assert_eq!(info["state"], "circuit_open");
    }

    #[test]
    fn captcha_link_survives_cooldown_and_reload_until_the_next_result() {
        let telemetry = SourceHealthRegistry::new();
        let captcha = HttpError::beike_captcha(LISTING);
        telemetry.record_error("beike", &captcha, 1);
        let initial = telemetry.get_entry_json("beike");
        assert_eq!(initial["verification_page"], LISTING);
        telemetry.record_error("beike", &HttpError::Blocked(BEIKE_CIRCUIT_OPEN.into()), 0);
        assert_eq!(telemetry.get_entry_json("beike"), initial);

        let restored = SourceHealthRegistry::new();
        restored.load_json(&telemetry.export_json());
        restored.set_cooldown_for_test("beike", 1, "过期");
        assert_eq!(restored.can_attempt("beike"), Ok(true));
        assert_eq!(restored.get_entry_json("beike")["verification_page"], LISTING);
        restored.record_success("beike", 0, 1);
        assert!(restored.get_entry_json("beike")["verification_page"].is_null());

        telemetry.record_error("beike", &HttpError::Blocked("HTTP 429".into()), 1);
        assert!(telemetry.get_entry_json("beike")["verification_page"].is_null());
        telemetry.record_error("beike", &captcha, 1);
        telemetry.reset_source_state("beike");
        assert!(telemetry.export_json()["entries"]["beike"]["verification_page"].is_null());
        telemetry.record_error("fang", &captcha, 1);
        assert!(telemetry.get_entry_json("fang")["verification_page"].is_null());
    }

    #[test]
    fn legacy_telemetry_load_validates_links_and_discards_stale_metadata() {
        let telemetry = SourceHealthRegistry::new();
        let mut saved = json!({
            "entries": {"beike": {"source_id":"beike", "state":"circuit_open", "last_error": OLD_ERROR}},
            "alerts": [],
            "updated_at": ""
        });
        telemetry.load_json(&saved);
        assert_eq!(telemetry.get_entry_json("beike")["verification_page"], LISTING);
        assert!(!telemetry.export_json().to_string().contains("ext=ignored"));
        saved["entries"]["beike"]["last_error_at"] = json!("2026-12-01T10:00:00");
        saved["entries"]["beike"]["last_ok_at"] = json!("2026-12-01T10:01:00");
        telemetry.load_json(&saved);
        assert!(telemetry.get_entry_json("beike")["verification_page"].is_null());
        for invalid in [json!("https://example.org/ershoufang/"), json!(123), Value::Null] {
            saved["entries"]["beike"]["verification_page"] = invalid;
            telemetry.load_json(&saved);
            let info = telemetry.get_entry_json("beike");
            assert_eq!(info["state"], "circuit_open");
            assert!(info["verification_page"].is_null());
        }
        saved["entries"]["beike"]["verification_page"] = json!(LISTING);
        saved["entries"]["beike"]["state"] = json!("healthy");
        telemetry.load_json(&saved);
        assert!(telemetry.get_entry_json("beike")["verification_page"].is_null());

        let truncated = "SourceBlocked: Source gated by anti-bot/CAPTCHA/rate-limit (status=200, url=https://hip.ke.com/captcha?ext=ignored…";
        saved["entries"]["beike"]["last_error"] = json!(truncated);
        saved["entries"]["fang"] = json!({"source_id": "fang", "state": "healthy", "last_error": "503"});
        telemetry.load_json(&saved);
        assert!(!telemetry.get_entry_json("beike")["last_error"].as_str().unwrap().contains("ext="));
        assert_eq!(telemetry.get_entry_json("fang")["last_error"], "503");
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct PlatformProgress {
    pub(crate) source_id: String,
    pub(crate) name: String,
    pub(crate) state: String,
    pub(crate) completed: usize,
    pub(crate) total: usize,
    pub(crate) ok: usize,
    pub(crate) errors: usize,
    pub(crate) current_item: String,
}

#[derive(Debug, Clone)]
pub struct SingleFetchRecord {
    pub listings: Vec<ListingRecord>,
    pub elapsed_ms: u64,
    pub raw_meta: Value,
    pub error: Option<String>,
    pub error_kind: Option<String>,
}

pub type SaleTaskKey = (String, String, String, String);
pub type RentTaskKey = (String, String, String);
type BenchmarkTaskKey = (String, String, String, String);
type LianjiaTaskKey = (String, String);

#[derive(Default)]
pub struct RawSourcePool {
    pub sales: HashMap<SaleTaskKey, SingleFetchRecord>,
    pub rents: HashMap<RentTaskKey, SingleFetchRecord>,
    benchmarks: HashMap<BenchmarkTaskKey, Option<BenchmarkInfo>>,
    lianjia: HashMap<LianjiaTaskKey, Option<LianjiaSupplyInfo>>,
}

#[derive(Clone)]
enum PlatformTask {
    Sale {
        key: SaleTaskKey,
        city_info: Option<CityInfo>,
        min_area: Option<f64>,
        max_area: Option<f64>,
        label: String,
    },
    Rent {
        key: RentTaskKey,
        city_info: Option<CityInfo>,
        label: String,
    },
    Benchmark {
        key: BenchmarkTaskKey,
        city_info: Option<CityInfo>,
        label: String,
    },
    Lianjia {
        key: LianjiaTaskKey,
        city_info: Option<CityInfo>,
        label: String,
    },
}

impl PlatformTask {
    fn label(&self) -> &str {
        match self {
            PlatformTask::Sale { label, .. }
            | PlatformTask::Rent { label, .. }
            | PlatformTask::Benchmark { label, .. }
            | PlatformTask::Lianjia { label, .. } => label,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SourcePlan {
    pub sources: Vec<String>,
    pub initial_wave_len: usize,
}

pub struct ChannelFetchOutcome {
    pub listings: Vec<ListingRecord>,
    pub sources_used: Vec<String>,
    pub errors: Vec<String>,
    pub meta: Value,
}

struct ChannelAssembleArgs<'a> {
    plan: &'a [String],
    initial_merge_n: usize,
    strategy: &'a str,
    target_min: usize,
    comm: &'a Community,
    listing_type: &'a str,
}

pub struct CommunityAssembledData {
    pub strategy: String,
    pub sale: ChannelFetchOutcome,
    pub rent: ChannelFetchOutcome,
    pub benchmark: Option<BenchmarkInfo>,
    pub lianjia: Option<LianjiaSupplyInfo>,
}

fn sale_area_key(src_id: &str, min_area: Option<f64>, max_area: Option<f64>) -> String {
    if src_id == "fang" {
        format!("{:?}_{:?}", min_area, max_area)
    } else {
        "all".to_string()
    }
}

fn count_matched_eligible(listings: &[ListingRecord], community: &Community, listing_type: &str) -> usize {
    let (_, clean, _) = filter_and_flag_listings(listings.to_vec(), community, listing_type);
    clean.len()
}

enum SkipKind {
    BudgetCapped,
    Cooldown,
}

fn record_skipped_task(
    local_pool: &mut RawSourcePool,
    pm: &Mutex<BTreeMap<String, PlatformProgress>>,
    src_id: &str,
    task: PlatformTask,
    kind: SkipKind,
    msg: String,
) {
    let (skip_kind, progress_state, count_error) = match kind {
        SkipKind::BudgetCapped => ("budget_capped", "degraded", false),
        SkipKind::Cooldown => ("cooldown", "circuit_open", true),
    };
    let make_rec = || SingleFetchRecord {
        listings: Vec::new(),
        elapsed_ms: 0,
        raw_meta: json!({"skipped": skip_kind}),
        error: Some(msg.clone()),
        error_kind: Some(skip_kind.to_string()),
    };
    match task {
        PlatformTask::Sale { key, .. } => {
            local_pool.sales.insert(key, make_rec());
        }
        PlatformTask::Rent { key, .. } => {
            local_pool.rents.insert(key, make_rec());
        }
        PlatformTask::Benchmark { key, .. } => {
            local_pool.benchmarks.insert(key, None);
        }
        PlatformTask::Lianjia { .. } => {}
    }
    let mut g = lock_or_recover(pm);
    if let Some(p) = g.get_mut(src_id) {
        p.completed += 1;
        if count_error {
            p.errors += 1;
        }
        p.state = progress_state.to_string();
    }
}

fn panic_payload_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

#[derive(Default)]
struct ChannelProbeStats {
    raw: usize,
    matched: usize,
    median: Option<f64>,
    error: String,
}

fn eval_probe_channel(
    res: &Result<(Vec<ListingRecord>, Value), HttpError>,
    probe_comm: &Community,
    is_sale: bool,
) -> ChannelProbeStats {
    match res {
        Ok((recs, _)) => {
            let vals: Vec<f64> = recs
                .iter()
                .filter(|x| matches_community(x, probe_comm))
                .filter_map(|x| if is_sale { x.unit_price_sqm } else { x.rent_per_sqm_month })
                .collect();
            ChannelProbeStats {
                raw: recs.len(),
                matched: vals.len(),
                median: median_of(&vals).map(|v| round_digits(v, if is_sale { 0 } else { 2 })),
                error: String::new(),
            }
        }
        Err(e) => ChannelProbeStats { error: e.to_string(), ..Default::default() },
    }
}

fn classify_probe_status(sale_m: usize, rent_m: usize, bm: Option<f64>, note: &str) -> &'static str {
    if note.contains("AuthRequired") {
        "needs_cookie"
    } else if sale_m > 0 || rent_m > 0 || bm.is_some() {
        "ok"
    } else if note.contains("SourceBlocked") {
        "blocked"
    } else if !note.is_empty() {
        "error"
    } else {
        "empty"
    }
}

fn build_probe_row(
    id: &str,
    name: &str,
    status: &str,
    latency_ms: u64,
    (sale, rent): (ChannelProbeStats, ChannelProbeStats),
    bm: Option<f64>,
    note: String,
) -> Value {
    json!({
        "id": id, "name": name, "supported_city": true, "status": status, "latency_ms": latency_ms,
        "sale_raw": sale.raw, "sale_matched": sale.matched, "sale_unit_median": sale.median,
        "rent_raw": rent.raw, "rent_matched": rent.matched, "rent_unit_median": rent.median,
        "benchmark_price_sqm": bm, "note": note,
    })
}

fn unsupported_probe_row(id: &str, name: &str, note: String) -> Value {
    json!({
        "id": id, "name": name, "supported_city": false,
        "status": "unsupported_city", "latency_ms": 0, "note": note,
    })
}

fn join_probe_row(id: &str, handle: std::thread::ScopedJoinHandle<'_, Value>) -> Value {
    handle.join().unwrap_or_else(|payload| {
        eprintln!("[sources] probe worker '{id}' panicked: {}", panic_payload_message(payload.as_ref()));
        json!({"id": id, "status": "error"})
    })
}

pub struct SourceManager {
    pub http: Arc<PoliteHttpClient>,
    pub(crate) fang: FangCollector,
    xingfuli: XingfuliCollector,
    fc917: Fc917Collector,
    wiwj: FiveIFiveJCollector,
    beike: BeikeCollector,
    anjuke: AnjukeCollector,
    wuba: WubaCollector,
    pub(crate) lianjia: LianjiaCollector,
    pub telemetry: SourceHealthRegistry,
    beike_manual_check: Mutex<()>,
}

enum BeikeCheckTarget {
    LastBlocked,
    Rent(String),
    SaleCookieTest,
}

fn beike_check_result(status: &str, message: &str, page: Option<&str>) -> Value {
    let mut result = json!({
        "source_id": "beike", "ok": matches!(status, "ok" | "empty"),
        "status": status, "message": message, "fetched_count": 0, "latency_ms": 0, "attempted": false,
    });
    if let Some(url) = page {
        result["page_url"] = json!(url);
    }
    result
}

fn local_beike_gate(error: &HttpError) -> bool {
    matches!(error, HttpError::Blocked(reason) if reason.as_str() == BEIKE_CIRCUIT_OPEN)
        || matches!(error, HttpError::AuthRequired(reason) if reason == BEIKE_LOGIN_REQUIRED)
}

impl SourceManager {
    pub(crate) fn beike_login_setting_changed(&self) {
        let mut state = self.telemetry.lock_state();
        if let Some(entry) = state.entries.get_mut("beike") {
            if matches!(entry.state.as_str(), "circuit_open" | "half_open") {
                return;
            }
            self.beike.clear_login_requirement();
            if entry.state == "needs_cookie" && !self.beike.is_blocked() {
                entry.reset_breaker();
                state.updated_at = now_iso();
            }
        }
    }

    pub(crate) fn new(http: Arc<PoliteHttpClient>) -> Self {
        Self {
            fang: FangCollector::new(Arc::clone(&http)),
            xingfuli: XingfuliCollector::new(Arc::clone(&http)),
            fc917: Fc917Collector::new(Arc::clone(&http)),
            wiwj: FiveIFiveJCollector::new(Arc::clone(&http)),
            beike: BeikeCollector::new(Arc::clone(&http)),
            anjuke: AnjukeCollector::new(Arc::clone(&http)),
            wuba: WubaCollector::new(Arc::clone(&http)),
            lianjia: LianjiaCollector::new(Arc::clone(&http)),
            http,
            telemetry: SourceHealthRegistry::new(),
            beike_manual_check: Mutex::new(()),
        }
    }

    pub(crate) fn reset_collector_breaker(&self, src_id: &str) {
        match src_id {
            "fang" => self.fang.reset_breakers(),
            "xingfuli" => self.xingfuli.reset_breakers(),
            "917fc" => self.fc917.reset_breakers(),
            "5i5j" => self.wiwj.reset_breakers(),
            "beike" => self.beike.reset_breakers(),
            "anjuke" => self.anjuke.reset_breakers(),
            "wuba" => self.wuba.reset_breakers(),
            _ => {}
        }
    }

    pub(crate) fn reset_all_breakers(&self, clear_stats: bool) {
        self.fang.reset_breakers();
        self.xingfuli.reset_breakers();
        self.fc917.reset_breakers();
        self.wiwj.reset_breakers();
        self.beike.reset_breakers();
        self.anjuke.reset_breakers();
        self.wuba.reset_breakers();
        self.telemetry.reset_all(clear_stats);
    }

    pub(crate) fn catalog(&self, cfg: &SourceConfig) -> Vec<Value> {
        let build_item = |id: &str,
                          name: &str,
                          short_name: &str,
                          channels: Vec<&str>,
                          cookie_supported: bool,
                          login_url: &str,
                          default_note: &str,
                          description: &str|
         -> Value {
            let t = self.telemetry.get_entry_json(id);
            let t_state = t.get("state").and_then(|v| v.as_str()).unwrap_or("healthy");
            let (cookie_configured, cookie_preview, cookie_len) =
                self.http.platform_cookie_meta(id);
            let collector_open = match id {
                "fang" => self.fang.is_mobile_blocked(),
                "xingfuli" => self.xingfuli.is_blocked(),
                "917fc" => self.fc917.is_blocked(),
                "5i5j" => self.wiwj.is_blocked(),
                "beike" => self.beike.is_blocked(),
                "anjuke" => self.anjuke.is_blocked(),
                "wuba" => self.wuba.is_blocked(),
                _ => false,
            };
            let health = if t_state == "needs_cookie" {
                "needs_cookie"
            } else if t_state == "circuit_open" || (collector_open && t_state != "half_open") {
                "circuit_open"
            } else if t_state == "half_open" {
                "half_open"
            } else if t_state == "degraded"
                || (id == "fang" && self.fang.is_zu_pc_blocked())
                || (id == "anjuke" && (self.anjuke.is_sale_blocked() ^ self.anjuke.is_rent_blocked()))
                || (id == "wuba" && (self.wuba.is_sale_blocked() ^ self.wuba.is_rent_blocked()))
            {
                "degraded"
            } else {
                "ready"
            };
            let breaker_reason = t
                .get("breaker_reason")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let rem_secs = t
                .get("cooldown_remaining_secs")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            let health_note = if health == "needs_cookie" {
                if !cookie_configured {
                    "平台要求登录，请在「数据源与 Cookie」中配置有效会话".to_string()
                } else {
                    "已配置的 Cookie 可能已过期，请在浏览器重新登录后更新".to_string()
                }
            } else if health == "circuit_open" {
                if rem_secs > 0 {
                    format!(
                        "{}（剩余约 {} 分钟自动试探恢复，或可手动重置）",
                        if breaker_reason.is_empty() { "已触发熔断" } else { breaker_reason },
                        (rem_secs + 59) / 60
                    )
                } else if !breaker_reason.is_empty() {
                    breaker_reason.to_string()
                } else {
                    "已熔断，点击重置可恢复".to_string()
                }
            } else if health == "half_open" {
                "熔断冷却已结束，下次采集将自动单次试探恢复".to_string()
            } else if health == "degraded" {
                if !breaker_reason.is_empty() {
                    breaker_reason.to_string()
                } else if id == "fang" && self.fang.is_zu_pc_blocked() {
                    "PC租房已自动切换移动端降级采集".to_string()
                } else {
                    "近期出现部分请求异常".to_string()
                }
            } else {
                default_note.to_string()
            };

            json!({
                "id": id,
                "name": name,
                "short_name": short_name,
                "tier": if CORE_SOURCES.contains(&id) { "core" } else { "supplement" },
                "channels": channels,
                "city_count": count_cities_for_source(id),
                "enabled": cfg.is_enabled(id),
                "health": health,
                "health_note": health_note,
                "description": description,
                "cookie_supported": cookie_supported,
                "cookie_required": false,
                "cookie_configured": cookie_configured,
                "cookie_preview": cookie_preview,
                "cookie_len": cookie_len,
                "login_url": login_url,
                "telemetry": t,
            })
        };

        let mut items = vec![
            build_item(
                "fang",
                "房天下 (Fang.com)",
                "房天下",
                vec!["sale", "rent", "benchmark", "search", "hot_districts"],
                true,
                "https://m.fang.com/",
                "移动/PC 双端正常 · 单线程抖动限速",
                "全国 623 城二手房、整租及小区参考均价主力数据源，支持区域热门楼盘自动发现。",
            ),
            build_item(
                "xingfuli",
                "幸福里 (m.xflapp.com)",
                "幸福里",
                vec!["sale", "rent", "benchmark", "search"],
                true,
                "https://m.xflapp.com/",
                "零验证码纯 JSON 直连 · 1.0~1.3s 礼貌抖动",
                "字节跳动旗下房产平台，全国公开 JSON 接口直连，支持按小区 ID 精准拉取二手房、整租与近 6 月综合参考均价。",
            ),
            build_item(
                "917fc",
                "917房产网 (917fc.com)",
                "917房产网",
                vec!["sale", "rent", "benchmark", "search"],
                false,
                "https://fz.917fc.com/",
                "零验证码直连 · 1.5~2.0s 礼貌抖动",
                "覆盖全国 252 城（福州/厦门/泉州等海西城市极强，含麦田房产与个人房东挂牌），支持二手房、整租与小区基准价。",
            ),
            build_item(
                "5i5j",
                "我爱我家 (m.5i5j.com)",
                "我爱我家",
                vec!["sale", "rent", "benchmark", "search"],
                false,
                "https://m.5i5j.com/",
                "零验证码直连 · 0.9~1.1s 礼貌抖动",
                "覆盖北京、上海、杭州、南京、苏州、天津、太原、无锡、南昌、常州 10 座核心一二线城市，直营经纪+相寓高真房源。",
            ),
            build_item(
                "beike",
                "贝壳找房 (ke.com)",
                "贝壳找房",
                vec!["sale", "rent", "benchmark", "search"],
                true,
                "https://fz.ke.com/",
                "公开挂牌可直接查询，遇到登录要求时提示",
                "支持二手房、整租和小区参考均价。应用在本次运行中接收贝壳下发的 Cookie 更新。",
            ),
            build_item(
                "anjuke",
                "安居客移动 (m.anjuke.com)",
                "安居客",
                vec!["sale", "rent", "benchmark", "search"],
                true,
                "https://m.anjuke.com/",
                "替补补充源 · 售/租全支持 · 58系共享 4.4~5.5s 抖动",
                "全国主流城市二手房、整租与小区均价替补补充源（支持粘贴本机登录 Cookie 提升稳定度，内置单批限额与遇风控即熔断）。",
            ),
            build_item(
                "wuba",
                "58同城移动 (m.58.com)",
                "58同城",
                vec!["sale", "rent", "benchmark", "search"],
                true,
                "https://m.58.com/",
                "替补补充源 · 售/租全支持 · 58系共享 4.4~5.5s 抖动",
                "全国主流城市二手房、整租与小区均价替补源（与安居客同属 58 系，共享礼貌限速防撞风控，跨源去重绝不重复计数）。",
            ),
        ];

        items.sort_by_key(|v| {
            let id = v.get("id").and_then(|s| s.as_str()).unwrap_or("");
            cfg.priority.iter().position(|p| p == id).unwrap_or(99)
        });
        items
    }

    fn effective_strategy(&self, global: &SourceConfig, comm_pref: &str) -> String {
        let p = comm_pref.trim();
        if !p.is_empty() && VALID_STRATEGIES.contains(&p) {
            p.to_string()
        } else {
            global.strategy.clone()
        }
    }

    pub fn plan_sources(
        &self,
        cfg: &SourceConfig,
        strategy: &str,
        city_info: Option<&CityInfo>,
    ) -> SourcePlan {
        let supports_city = |src: &str| -> bool {
            match city_info {
                Some(ci) => ci.supports_source(src),
                None => matches!(src, "fang" | "xingfuli" | "anjuke" | "wuba"),
            }
        };
        let ordered_enabled: Vec<String> = cfg
            .priority
            .iter()
            .filter(|s| cfg.is_enabled(s) && supports_city(s))
            .cloned()
            .collect();

        match strategy {
            "core_first" => {
                let mut core: Vec<String> = ordered_enabled
                    .iter()
                    .filter(|s| CORE_SOURCES.contains(&s.as_str()))
                    .cloned()
                    .collect();
                let supp: Vec<String> = ordered_enabled
                    .iter()
                    .filter(|s| !CORE_SOURCES.contains(&s.as_str()))
                    .cloned()
                    .collect();
                let core_n = core.len();
                core.extend(supp);
                let initial_wave_len = if core_n > 0 { core_n } else { core.len().min(1) };
                SourcePlan {
                    sources: core,
                    initial_wave_len,
                }
            }
            "multi_merge" => {
                let initial_wave_len = ordered_enabled.len();
                SourcePlan {
                    sources: ordered_enabled,
                    initial_wave_len,
                }
            }
            "auto_fallback" => {
                let initial_wave_len = ordered_enabled.len().min(1);
                SourcePlan {
                    sources: ordered_enabled,
                    initial_wave_len,
                }
            }
            explicit if KNOWN_SOURCES.contains(&explicit) && supports_city(explicit) => SourcePlan {
                sources: vec![explicit.to_string()],
                initial_wave_len: 1,
            },
            _ => {
                let initial_wave_len = ordered_enabled.len().min(1);
                SourcePlan {
                    sources: ordered_enabled,
                    initial_wave_len,
                }
            }
        }
    }

    fn record_listing_fetch_outcome(
        &self,
        src_id: &str,
        res: Result<(Vec<ListingRecord>, Value), HttpError>,
        ms: u64,
        partial_58_msg: &str,
        pm: &Mutex<BTreeMap<String, PlatformProgress>>,
    ) -> SingleFetchRecord {
        match res {
            Ok((recs, raw_meta)) => {
                self.telemetry.record_success(src_id, recs.len(), ms);
                let mut g = lock_or_recover(pm);
                if let Some(p) = g.get_mut(src_id) {
                    p.completed += 1;
                    p.ok += 1;
                }
                SingleFetchRecord {
                    listings: recs,
                    elapsed_ms: ms,
                    raw_meta,
                    error: None,
                    error_kind: None,
                }
            }
            Err(e) => {
                let kind = match &e {
                    HttpError::Blocked(_) => "blocked",
                    HttpError::AuthRequired(_) => "needs_cookie",
                    HttpError::Other(_) => "error",
                };
                let partial_58_block = matches!(&e, HttpError::Blocked(_))
                    && ((src_id == "anjuke" && !self.anjuke.is_blocked())
                        || (src_id == "wuba" && !self.wuba.is_blocked()));
                let alert = if partial_58_block {
                    self.telemetry
                        .record_degraded(src_id, "degraded", partial_58_msg)
                } else {
                    self.telemetry.record_error(src_id, &e, ms)
                };
                let mut g = lock_or_recover(pm);
                if let Some(p) = g.get_mut(src_id) {
                    p.completed += 1;
                    p.errors += 1;
                    p.state = match alert.kind.as_str() {
                        "blocked" | "error_breaker" => "circuit_open",
                        "needs_cookie" => "needs_cookie",
                        _ => "degraded",
                    }
                    .to_string();
                }
                SingleFetchRecord {
                    listings: Vec::new(),
                    elapsed_ms: ms,
                    raw_meta: json!({}),
                    error: Some(e.to_string()),
                    error_kind: Some(kind.to_string()),
                }
            }
        }
    }

    fn run_platform_wave<F>(
        &self,
        wave_label: &str,
        queues: BTreeMap<String, Vec<PlatformTask>>,
        pool: &mut RawSourcePool,
        five8_budget_used: &mut usize,
        on_progress: &F,
    ) where
        F: Fn(&str, Vec<PlatformProgress>, Vec<SourceAlert>) + Send + Sync,
    {
        if queues.is_empty() {
            return;
        }

        let initial_progress: BTreeMap<String, PlatformProgress> = queues
            .iter()
            .map(|(src_id, tasks)| {
                (
                    src_id.clone(),
                    PlatformProgress {
                        source_id: src_id.clone(),
                        name: source_display_name(src_id).to_string(),
                        state: "queued".to_string(),
                        completed: 0,
                        total: tasks.len(),
                        ok: 0,
                        errors: 0,
                        current_item: String::new(),
                    },
                )
            })
            .collect();

        let progress_map = Arc::new(Mutex::new(initial_progress));
        let emit_progress = |pm: &Arc<Mutex<BTreeMap<String, PlatformProgress>>>| {
            let snap: Vec<PlatformProgress> = lock_or_recover(pm).values().cloned().collect();
            on_progress(wave_label, snap, self.telemetry.recent_alerts(12));
        };
        emit_progress(&progress_map);

        let five8_limit = if self.http.has_platform_cookie("anjuke")
            || self.http.has_platform_cookie("wuba")
        {
            FIVE8_AUTH_BATCH_BUDGET
        } else {
            FIVE8_ANON_BATCH_BUDGET
        };
        let five8_counter = Arc::new(Mutex::new(*five8_budget_used));

        let lane_outputs: Vec<RawSourcePool> = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for (src_id, tasks) in queues {
                let pm = Arc::clone(&progress_map);
                let f8_cnt = Arc::clone(&five8_counter);
                let src_for_join = src_id.clone();
                let handle = scope.spawn(move || {
                    let mut local_pool = RawSourcePool::default();
                    let mut fang_zu_degraded_noted = false;

                    for task in tasks {
                        let item_label = task.label().to_string();
                        {
                            let mut g = lock_or_recover(&pm);
                            if let Some(p) = g.get_mut(&src_id) {
                                p.state = "running".to_string();
                                p.current_item = item_label.clone();
                            }
                        }
                        emit_progress(&pm);

                        if src_id == "lianjia_beike" {
                            if let PlatformTask::Lianjia { key, city_info, .. } = task {
                                let t0 = Instant::now();
                                let res = self
                                    .lianjia
                                    .fetch_supply_info(city_info.as_ref(), &key.1);
                                let ms = t0.elapsed().as_millis() as u64;
                                self.telemetry
                                    .record_success("lianjia_beike", usize::from(res.is_some()), ms);
                                let ok_inc = usize::from(res.is_some());
                                local_pool.lianjia.insert(key, res);
                                let mut g = lock_or_recover(&pm);
                                if let Some(p) = g.get_mut(&src_id) {
                                    p.completed += 1;
                                    p.ok += ok_inc;
                                }
                            }
                            emit_progress(&pm);
                            continue;
                        }

                        if src_id == "anjuke" || src_id == "wuba" {
                            let used_now = *lock_or_recover(&f8_cnt);
                            if used_now >= five8_limit {
                                let msg = format!(
                                    "58/安居客共享单批礼貌限额已满（{} 次），自动跳过防频控",
                                    five8_limit
                                );
                                self.telemetry
                                    .record_degraded(&src_id, "budget_capped", &msg);
                                record_skipped_task(
                                    &mut local_pool,
                                    &pm,
                                    &src_id,
                                    task,
                                    SkipKind::BudgetCapped,
                                    msg,
                                );
                                emit_progress(&pm);
                                continue;
                            }
                        }

                        match self.telemetry.can_attempt(&src_id) {
                            Err(cd_msg) => {
                                record_skipped_task(
                                    &mut local_pool,
                                    &pm,
                                    &src_id,
                                    task,
                                    SkipKind::Cooldown,
                                    cd_msg,
                                );
                                emit_progress(&pm);
                                continue;
                            }
                            Ok(true) => {
                                self.reset_collector_breaker(&src_id);
                            }
                            Ok(false) => {}
                        }

                        if src_id == "anjuke" || src_id == "wuba" {
                            *lock_or_recover(&f8_cnt) += 1;
                        }

                        let t0 = Instant::now();
                        match task {
                            PlatformTask::Sale {
                                key,
                                city_info,
                                min_area,
                                max_area,
                                ..
                            } => {
                                let res = match src_id.as_str() {
                                    "fang" => self.fang.fetch_sale_listings(
                                        &key.1, &key.2, min_area, max_area,
                                    ),
                                    "xingfuli" => self.xingfuli.fetch_sale_listings(&key.1, &key.2),
                                    "917fc" => match city_info.as_ref().and_then(|c| c.fc917_code.as_deref()) {
                                        Some(code) => self.fc917.fetch_sale_listings(code, &key.2),
                                        None => Ok((Vec::new(), json!({"skipped": "unsupported_city"}))),
                                    },
                                    "5i5j" => match city_info.as_ref().and_then(|c| c.code_5i5j.as_deref()) {
                                        Some(code) => self.wiwj.fetch_sale_listings(code, &key.2),
                                        None => Ok((Vec::new(), json!({"skipped": "unsupported_city"}))),
                                    },
                                    "beike" => match city_info.as_ref() {
                                        Some(ci) => self.beike.fetch_sale_listings(ci, &key.2),
                                        None => Ok((Vec::new(), json!({"skipped": "unsupported_city"}))),
                                    },
                                    "anjuke" => {
                                        let acode = city_info
                                            .as_ref()
                                            .map(|c| c.effective_anjuke_code())
                                            .unwrap_or(&key.1);
                                        self.anjuke.fetch_sale_listings(acode, &key.2)
                                    }
                                    "wuba" => self.wuba.fetch_sale_listings(&key.1, &key.2),
                                    _ => Ok((Vec::new(), json!({}))),
                                };
                                let ms = t0.elapsed().as_millis() as u64;
                                let rec = self.record_listing_fetch_outcome(
                                    &src_id,
                                    res,
                                    ms,
                                    "售房端触发人机验证已自动隔离，租房端继续正常采集（配置本机 Cookie 可提升售房通过率）",
                                    &pm,
                                );
                                local_pool.sales.insert(key, rec);
                            }
                            PlatformTask::Rent { key, city_info, .. } => {
                                let res = match src_id.as_str() {
                                    "fang" => self.fang.fetch_rent_listings(&key.1, &key.2),
                                    "xingfuli" => self.xingfuli.fetch_rent_listings(&key.1, &key.2),
                                    "917fc" => match city_info.as_ref().and_then(|c| c.fc917_code.as_deref()) {
                                        Some(code) => self.fc917.fetch_rent_listings(code, &key.2),
                                        None => Ok((Vec::new(), json!({"skipped": "unsupported_city"}))),
                                    },
                                    "5i5j" => match city_info.as_ref().and_then(|c| c.code_5i5j.as_deref()) {
                                        Some(code) => self.wiwj.fetch_rent_listings(code, &key.2),
                                        None => Ok((Vec::new(), json!({"skipped": "unsupported_city"}))),
                                    },
                                    "beike" => match city_info.as_ref() {
                                        Some(ci) => self.beike.fetch_rent_listings(ci, &key.2),
                                        None => Ok((Vec::new(), json!({"skipped": "unsupported_city"}))),
                                    },
                                    "anjuke" => {
                                        let acode = city_info
                                            .as_ref()
                                            .map(|c| c.effective_anjuke_code())
                                            .unwrap_or(&key.1);
                                        self.anjuke.fetch_rent_listings(acode, &key.2)
                                    }
                                    "wuba" => self.wuba.fetch_rent_listings(&key.1, &key.2),
                                    _ => Ok((Vec::new(), json!({}))),
                                };
                                let ms = t0.elapsed().as_millis() as u64;
                                if src_id == "fang"
                                    && self.fang.is_zu_pc_blocked()
                                    && !fang_zu_degraded_noted
                                {
                                    fang_zu_degraded_noted = true;
                                    self.telemetry.record_degraded(
                                        "fang",
                                        "degraded",
                                        "PC 租房端限流，已自动降级移动端 m.fang.com/zf 采集",
                                    );
                                }
                                let rec = self.record_listing_fetch_outcome(
                                    &src_id,
                                    res,
                                    ms,
                                    "租房端触发人机验证已自动隔离，二手房端继续正常采集（配置本机 Cookie 可提升通过率）",
                                    &pm,
                                );
                                local_pool.rents.insert(key, rec);
                            }
                            PlatformTask::Benchmark { key, city_info, .. } => {
                                let res = match src_id.as_str() {
                                    "fang" => self.fang.fetch_benchmark(&key.1, &key.2),
                                    "xingfuli" => self.xingfuli.fetch_benchmark(&key.1, &key.3),
                                    "917fc" => match city_info.as_ref().and_then(|c| c.fc917_code.as_deref()) {
                                        Some(code) => self.fc917.fetch_benchmark(code, &key.3),
                                        None => Ok(None),
                                    },
                                    "5i5j" => match city_info.as_ref().and_then(|c| c.code_5i5j.as_deref()) {
                                        Some(code) => self.wiwj.fetch_benchmark(code, &key.3),
                                        None => Ok(None),
                                    },
                                    "beike" => match city_info.as_ref() {
                                        Some(ci) => self.beike.fetch_benchmark(ci, &key.3),
                                        None => Ok(None),
                                    },
                                    "anjuke" => {
                                        let acode = city_info
                                            .as_ref()
                                            .map(|c| c.effective_anjuke_code())
                                            .unwrap_or(&key.1);
                                        self.anjuke.fetch_benchmark(acode, &key.3)
                                    }
                                    "wuba" => self.wuba.fetch_benchmark(&key.1, &key.3),
                                    _ => Ok(None),
                                };
                                let ms = t0.elapsed().as_millis() as u64;
                                match res {
                                    Ok(bm) => {
                                        let has_val = bm
                                            .as_ref()
                                            .map(|b| {
                                                b.benchmark_price_sqm.is_some()
                                                    || !b.community_name.is_empty()
                                            })
                                            .unwrap_or(false);
                                        self.telemetry.record_success(
                                            &src_id,
                                            usize::from(has_val),
                                            ms,
                                        );
                                        local_pool.benchmarks.insert(key, bm);
                                        let mut g = lock_or_recover(&pm);
                                        if let Some(p) = g.get_mut(&src_id) {
                                            p.completed += 1;
                                            p.ok += 1;
                                        }
                                    }
                                    Err(e) => {
                                        let alert = self.telemetry.record_error(&src_id, &e, ms);
                                        local_pool.benchmarks.insert(key, None);
                                        let mut g = lock_or_recover(&pm);
                                        if let Some(p) = g.get_mut(&src_id) {
                                            p.completed += 1;
                                            p.errors += 1;
                                            if alert.kind == "blocked"
                                                || alert.kind == "error_breaker"
                                            {
                                                p.state = "circuit_open".to_string();
                                            } else if alert.kind == "needs_cookie" {
                                                p.state = "needs_cookie".to_string();
                                            }
                                        }
                                    }
                                }
                            }
                            PlatformTask::Lianjia { .. } => {}
                        }
                        emit_progress(&pm);
                    }

                    {
                        let mut g = lock_or_recover(&pm);
                        if let Some(p) = g.get_mut(&src_id) {
                            p.current_item.clear();
                            if p.state == "running" || p.state == "queued" {
                                p.state = "done".to_string();
                            }
                        }
                    }
                    emit_progress(&pm);
                    local_pool
                });
                handles.push((src_for_join, handle));
            }

            handles
                .into_iter()
                .filter_map(|(src_id, h)| match h.join() {
                    Ok(lp) => Some(lp),
                    Err(payload) => {
                        let detail = panic_payload_message(payload.as_ref());
                        eprintln!("[sources] platform worker '{src_id}' panicked: {detail}");
                        self.telemetry.record_degraded(
                            &src_id,
                            "worker_panic",
                            &format!("平台采集线程异常中断：{detail}"),
                        );
                        {
                            let mut g = lock_or_recover(&progress_map);
                            if let Some(p) = g.get_mut(&src_id) {
                                p.current_item.clear();
                                p.errors += 1;
                                p.state = "degraded".to_string();
                            }
                        }
                        emit_progress(&progress_map);
                        None
                    }
                })
                .collect()
        });

        *five8_budget_used = *lock_or_recover(&five8_counter);
        for lp in lane_outputs {
            pool.sales.extend(lp.sales);
            pool.rents.extend(lp.rents);
            pool.benchmarks.extend(lp.benchmarks);
            pool.lianjia.extend(lp.lianjia);
        }
    }

    pub(crate) fn fetch_batch_separated_with_budget<F>(
        &self,
        communities: &[Community],
        global_cfg: &SourceConfig,
        five8_budget_used: &mut usize,
        on_progress: F,
    ) -> RawSourcePool
    where
        F: Fn(&str, Vec<PlatformProgress>, Vec<SourceAlert>) + Send + Sync,
    {
        let mut pool = RawSourcePool::default();
        if communities.is_empty() {
            return pool;
        }

        struct CommPlan {
            city_info: Option<CityInfo>,
            strategy: String,
            plan: Vec<String>,
            wave0_n: usize,
        }

        let plans: Vec<CommPlan> = communities
            .iter()
            .map(|c| {
                let ci = resolve_city(&c.city).or_else(|| resolve_city(&c.city_code));
                let strategy = self.effective_strategy(global_cfg, &c.source_preference);
                let source_plan = self.plan_sources(global_cfg, &strategy, ci.as_ref());
                CommPlan {
                    city_info: ci,
                    strategy,
                    plan: source_plan.sources,
                    wave0_n: source_plan.initial_wave_len,
                }
            })
            .collect();

        {
            let mut queues: BTreeMap<String, Vec<PlatformTask>> = BTreeMap::new();
            let mut seen_sale: HashSet<SaleTaskKey> = HashSet::new();
            let mut seen_rent: HashSet<RentTaskKey> = HashSet::new();
            let mut seen_bm: HashSet<BenchmarkTaskKey> = HashSet::new();
            let mut seen_lj: HashSet<LianjiaTaskKey> = HashSet::new();

            for (comm, cp) in communities.iter().zip(plans.iter()) {
                let wave0_srcs: &[String] = &cp.plan[..cp.plan.len().min(cp.wave0_n)];
                for src_id in wave0_srcs {
                    let key = (
                        src_id.clone(),
                        comm.city_code.clone(),
                        comm.search_keyword.clone(),
                        sale_area_key(src_id, comm.min_area, comm.max_area),
                    );
                    if seen_sale.insert(key.clone()) {
                        queues
                            .entry(src_id.clone())
                            .or_default()
                            .push(PlatformTask::Sale {
                                key,
                                city_info: cp.city_info.clone(),
                                min_area: comm.min_area,
                                max_area: comm.max_area,
                                label: format!("售 · {}", comm.display_name),
                            });
                    }
                }

                for src_id in wave0_srcs {
                    let key = (
                        src_id.clone(),
                        comm.city_code.clone(),
                        comm.search_keyword.clone(),
                    );
                    if seen_rent.insert(key.clone()) {
                        queues
                            .entry(src_id.clone())
                            .or_default()
                            .push(PlatformTask::Rent {
                                key,
                                city_info: cp.city_info.clone(),
                                label: format!("租 · {}", comm.display_name),
                            });
                    }
                }

                if let Some(bm_src) = cp.plan.first() {
                    if !(bm_src == "fang" && comm.fang_newcode.is_empty()) {
                        let key = (
                            bm_src.clone(),
                            comm.city_code.clone(),
                            comm.fang_newcode.clone(),
                            comm.search_keyword.clone(),
                        );
                        if seen_bm.insert(key.clone()) {
                            queues
                                .entry(bm_src.clone())
                                .or_default()
                                .push(PlatformTask::Benchmark {
                                    key,
                                    city_info: cp.city_info.clone(),
                                    label: format!("基准 · {}", comm.display_name),
                                });
                        }
                    }
                }

                let lj_key = (comm.city_code.clone(), comm.search_keyword.clone());
                if cp
                    .city_info
                    .as_ref()
                    .and_then(|c| c.lianjia_code.as_ref())
                    .is_some()
                    && seen_lj.insert(lj_key.clone())
                {
                    queues
                        .entry("lianjia_beike".to_string())
                        .or_default()
                        .push(PlatformTask::Lianjia {
                            key: lj_key,
                            city_info: cp.city_info.clone(),
                            label: format!("体量 · {}", comm.display_name),
                        });
                }
            }

            let wave_title = if plans.iter().any(|p| p.strategy == "multi_merge") {
                "分平台独立串行采集中（全源融合 · 零同站并发）"
            } else if plans.iter().any(|p| p.strategy == "core_first") {
                "第 1 轮：核心源（贝壳/幸福里）分平台串行采集中"
            } else {
                "第 1 轮：主源分平台串行采集中"
            };
            self.run_platform_wave(
                wave_title,
                queues,
                &mut pool,
                five8_budget_used,
                &on_progress,
            );
        }

        let target_min = global_cfg.min_samples_before_fallback;
        for wave_idx in 1..KNOWN_SOURCES.len() {
            let mut queues: BTreeMap<String, Vec<PlatformTask>> = BTreeMap::new();
            let mut seen_sale: HashSet<SaleTaskKey> = HashSet::new();
            let mut seen_rent: HashSet<RentTaskKey> = HashSet::new();
            let mut seen_bm: HashSet<BenchmarkTaskKey> = HashSet::new();

            for (comm, cp) in communities.iter().zip(plans.iter()) {
                if wave_idx >= cp.plan.len() {
                    continue;
                }

                if wave_idx >= cp.wave0_n {
                    let mut acc: Vec<ListingRecord> = Vec::new();
                    let mut seen_ids = HashSet::new();
                    for prev_src in &cp.plan[..wave_idx] {
                        let k = (
                            prev_src.clone(),
                            comm.city_code.clone(),
                            comm.search_keyword.clone(),
                            sale_area_key(prev_src, comm.min_area, comm.max_area),
                        );
                        if let Some(rec) = pool.sales.get(&k) {
                            for l in &rec.listings {
                                if seen_ids.insert(l.source_listing_id.clone()) {
                                    acc.push(l.clone());
                                }
                            }
                        }
                    }
                    if count_matched_eligible(&acc, comm, "sale") < target_min {
                        let next_src = &cp.plan[wave_idx];
                        let key = (
                            next_src.clone(),
                            comm.city_code.clone(),
                            comm.search_keyword.clone(),
                            sale_area_key(next_src, comm.min_area, comm.max_area),
                        );
                        if !pool.sales.contains_key(&key) && seen_sale.insert(key.clone()) {
                            queues
                                .entry(next_src.clone())
                                .or_default()
                                .push(PlatformTask::Sale {
                                    key,
                                    city_info: cp.city_info.clone(),
                                    min_area: comm.min_area,
                                    max_area: comm.max_area,
                                    label: format!("辅源售 · {}", comm.display_name),
                                });
                        }
                    }

                    let mut acc: Vec<ListingRecord> = Vec::new();
                    let mut seen_ids = HashSet::new();
                    for prev_src in &cp.plan[..wave_idx] {
                        let k = (
                            prev_src.clone(),
                            comm.city_code.clone(),
                            comm.search_keyword.clone(),
                        );
                        if let Some(rec) = pool.rents.get(&k) {
                            for l in &rec.listings {
                                if seen_ids.insert(l.source_listing_id.clone()) {
                                    acc.push(l.clone());
                                }
                            }
                        }
                    }
                    if count_matched_eligible(&acc, comm, "rent") < target_min {
                        let next_src = &cp.plan[wave_idx];
                        let key = (
                            next_src.clone(),
                            comm.city_code.clone(),
                            comm.search_keyword.clone(),
                        );
                        if !pool.rents.contains_key(&key) && seen_rent.insert(key.clone()) {
                            queues
                                .entry(next_src.clone())
                                .or_default()
                                .push(PlatformTask::Rent {
                                    key,
                                    city_info: cp.city_info.clone(),
                                    label: format!("辅源租 · {}", comm.display_name),
                                });
                        }
                    }
                }

                let has_bm = cp.plan[..wave_idx].iter().any(|prev_src| {
                    let k = (
                        prev_src.clone(),
                        comm.city_code.clone(),
                        comm.fang_newcode.clone(),
                        comm.search_keyword.clone(),
                    );
                    pool.benchmarks
                        .get(&k)
                        .and_then(|o| o.as_ref())
                        .map(|b| {
                            b.benchmark_price_sqm.is_some()
                                || b.weekly_price_sqm.is_some()
                                || !b.community_name.is_empty()
                        })
                        .unwrap_or(false)
                });
                if !has_bm {
                    let next_src = &cp.plan[wave_idx];
                    if !(next_src == "fang" && comm.fang_newcode.is_empty()) {
                        let key = (
                            next_src.clone(),
                            comm.city_code.clone(),
                            comm.fang_newcode.clone(),
                            comm.search_keyword.clone(),
                        );
                        if !pool.benchmarks.contains_key(&key) && seen_bm.insert(key.clone()) {
                            queues
                                .entry(next_src.clone())
                                .or_default()
                                .push(PlatformTask::Benchmark {
                                    key,
                                    city_info: cp.city_info.clone(),
                                    label: format!("辅源基准 · {}", comm.display_name),
                                });
                        }
                    }
                }
            }

            if queues.is_empty() {
                break;
            }
            let wave_title = format!("第 {} 轮：辅助源缺口自动补采中", wave_idx + 1);
            self.run_platform_wave(
                &wave_title,
                queues,
                &mut pool,
                five8_budget_used,
                &on_progress,
            );
        }

        pool
    }

    pub fn assemble_for_community(
        &self,
        pool: &RawSourcePool,
        comm: &Community,
        global_cfg: &SourceConfig,
    ) -> CommunityAssembledData {
        let city_info = resolve_city(&comm.city).or_else(|| resolve_city(&comm.city_code));
        let strategy = self.effective_strategy(global_cfg, &comm.source_preference);
        let target_min = global_cfg.min_samples_before_fallback;
        let source_plan = self.plan_sources(global_cfg, &strategy, city_info.as_ref());
        let plan = source_plan.sources;
        let wave0_n = source_plan.initial_wave_len;

        let sale = self.assemble_channel(
            ChannelAssembleArgs {
                plan: &plan,
                initial_merge_n: wave0_n,
                strategy: &strategy,
                target_min,
                comm,
                listing_type: "sale",
            },
            |src_id| {
                let k = (
                    src_id.to_string(),
                    comm.city_code.clone(),
                    comm.search_keyword.clone(),
                    sale_area_key(src_id, comm.min_area, comm.max_area),
                );
                pool.sales.get(&k)
            },
        );

        let rent = self.assemble_channel(
            ChannelAssembleArgs {
                plan: &plan,
                initial_merge_n: wave0_n,
                strategy: &strategy,
                target_min,
                comm,
                listing_type: "rent",
            },
            |src_id| {
                let k = (
                    src_id.to_string(),
                    comm.city_code.clone(),
                    comm.search_keyword.clone(),
                );
                pool.rents.get(&k)
            },
        );

        let mut benchmark: Option<BenchmarkInfo> = None;
        for src_id in &plan {
            let k = (
                src_id.clone(),
                comm.city_code.clone(),
                comm.fang_newcode.clone(),
                comm.search_keyword.clone(),
            );
            if let Some(Some(bm)) = pool.benchmarks.get(&k) {
                if bm.benchmark_price_sqm.is_some()
                    || bm.weekly_price_sqm.is_some()
                    || !bm.community_name.is_empty()
                {
                    benchmark = Some(bm.clone());
                    break;
                }
            }
        }

        let lj_key = (comm.city_code.clone(), comm.search_keyword.clone());
        let lianjia = pool.lianjia.get(&lj_key).cloned().flatten();

        CommunityAssembledData {
            strategy,
            sale,
            rent,
            benchmark,
            lianjia,
        }
    }

    fn assemble_channel<'a, G>(
        &self,
        args: ChannelAssembleArgs<'_>,
        lookup: G,
    ) -> ChannelFetchOutcome
    where
        G: Fn(&str) -> Option<&'a SingleFetchRecord>,
    {
        let ChannelAssembleArgs {
            plan,
            initial_merge_n,
            strategy,
            target_min,
            comm,
            listing_type,
        } = args;
        let mut all_listings: Vec<ListingRecord> = Vec::new();
        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut sources_used: Vec<String> = Vec::new();
        let mut attempts: Vec<Value> = Vec::new();
        let mut errors: Vec<String> = Vec::new();
        let ch_cn = if listing_type == "sale" { "二手房" } else { "租房" };
        let merge_all = strategy == "multi_merge";

        for (idx, src_id) in plan.iter().enumerate() {
            let tier = if CORE_SOURCES.contains(&src_id.as_str()) {
                "core"
            } else {
                "supplement"
            };
            let Some(rec) = lookup(src_id) else {
                continue;
            };
            if let Some(ref err_msg) = rec.error {
                let kind = rec.error_kind.as_deref().unwrap_or("error");
                errors.push(format!("[{}] {ch_cn}异常: {err_msg}", source_display_name(src_id)));
                attempts.push(json!({
                    "source": src_id,
                    "source_label": source_display_name(src_id),
                    "tier": tier,
                    "status": kind,
                    "raw_count": 0,
                    "matched_valid": 0,
                    "elapsed_ms": rec.elapsed_ms,
                    "error": err_msg,
                }));
                continue;
            }

            let raw_n = rec.listings.len();
            let matched_n = count_matched_eligible(&rec.listings, comm, listing_type);
            let mut added = 0usize;
            for r in &rec.listings {
                if seen_ids.insert(r.source_listing_id.clone()) {
                    all_listings.push(r.clone());
                    added += 1;
                }
            }
            if added > 0 && matched_n > 0 && !sources_used.contains(src_id) {
                sources_used.push(src_id.clone());
            }
            attempts.push(json!({
                "source": src_id,
                "source_label": source_display_name(src_id),
                "tier": tier,
                "status": if matched_n > 0 { "ok" } else { "empty" },
                "raw_count": raw_n,
                "matched_valid": matched_n,
                "elapsed_ms": rec.elapsed_ms,
                "detail": rec.raw_meta,
            }));

            if !merge_all && (idx + 1) >= initial_merge_n {
                let total_matched = count_matched_eligible(&all_listings, comm, listing_type);
                if KNOWN_SOURCES.contains(&strategy) || total_matched >= target_min {
                    break;
                }
            }
        }

        let primary_label = sources_used
            .iter()
            .map(|s| source_display_name(s))
            .collect::<Vec<_>>()
            .join(" + ");

        let meta = json!({
            "strategy": strategy,
            "sources_used": sources_used,
            "source_label": if primary_label.is_empty() { "无有效源".to_string() } else { primary_label },
            "unique_fetched": all_listings.len(),
            "attempts": attempts,
        });

        ChannelFetchOutcome {
            listings: all_listings,
            sources_used,
            errors,
            meta,
        }
    }

    pub(crate) fn search_communities(
        &self,
        city_info: &CityInfo,
        keyword: &str,
        source_filter: Option<&str>,
        global_cfg: &SourceConfig,
    ) -> (Vec<Value>, Vec<String>) {
        let sf = source_filter.unwrap_or("auto").trim();
        let sources_to_try: Vec<String> = match sf {
            s if KNOWN_SOURCES.contains(&s) => vec![s.to_string()],
            _ => global_cfg
                .priority
                .iter()
                .filter(|s| global_cfg.is_enabled(s) && city_info.supports_source(s))
                .cloned()
                .collect(),
        };

        let mut merged: Vec<Value> = Vec::new();
        let mut seen_keys: HashSet<(String, String)> = HashSet::new();
        let mut sources_queried: Vec<String> = Vec::new();

        for src_id in sources_to_try {
            match self.telemetry.can_attempt(&src_id) {
                Err(_) => continue,
                Ok(true) => self.reset_collector_breaker(&src_id),
                Ok(false) => {}
            }
            let t0 = Instant::now();
            let items_res = match src_id.as_str() {
                "fang" => self
                    .fang
                    .search_communities(&city_info.fang_code, keyword)
                    .map(|mut list| {
                        for it in &mut list {
                            if let Some(o) = it.as_object_mut() {
                                o.insert("source".into(), json!("fang"));
                                o.insert("source_label".into(), json!("房天下"));
                            }
                        }
                        list
                    }),
                "xingfuli" => self.xingfuli.search_communities(&city_info.fang_code, keyword),
                "917fc" => match city_info.fc917_code.as_deref() {
                    Some(code) => self.fc917.search_communities(code, keyword).map(|mut list| {
                        for it in &mut list {
                            if let Some(o) = it.as_object_mut() {
                                o.insert("source".into(), json!("917fc"));
                                o.insert("source_label".into(), json!("917房产网"));
                                o.insert("matched_query".into(), json!(keyword));
                            }
                        }
                        list
                    }),
                    None => continue,
                },
                "5i5j" => match city_info.code_5i5j.as_deref() {
                    Some(code) => self.wiwj.search_communities(code, keyword).map(|mut list| {
                        for it in &mut list {
                            if let Some(o) = it.as_object_mut() {
                                o.insert("source".into(), json!("5i5j"));
                                o.insert("source_label".into(), json!("我爱我家"));
                                o.insert("matched_query".into(), json!(keyword));
                            }
                        }
                        list
                    }),
                    None => continue,
                },
                "beike" => self.beike.search_communities(city_info, keyword),
                "anjuke" => self
                    .anjuke
                    .search_communities(city_info.effective_anjuke_code(), keyword)
                    .map(|mut list| {
                        for it in &mut list {
                            if let Some(o) = it.as_object_mut() {
                                o.insert("source".into(), json!("anjuke"));
                                o.insert("source_label".into(), json!("安居客"));
                                o.insert("matched_query".into(), json!(keyword));
                            }
                        }
                        list
                    }),
                "wuba" => self.wuba.search_communities(&city_info.fang_code, keyword),
                _ => continue,
            };
            let ms = t0.elapsed().as_millis() as u64;

            sources_queried.push(src_id.clone());
            match items_res {
                Ok(items) => {
                    self.telemetry.record_success(&src_id, items.len(), ms);
                    for item in items {
                        let name = item
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        if name.is_empty() {
                            continue;
                        }
                        let norm = norm_name(&name);
                        let dedup_k = if sf == "all" || sf == "multi_merge" {
                            (norm, src_id.clone())
                        } else {
                            (norm, String::new())
                        };
                        if seen_keys.insert(dedup_k) {
                            merged.push(item);
                        }
                    }
                    if sf == "auto" && merged.len() >= 4 {
                        break;
                    }
                }
                Err(e) => {
                    self.telemetry.record_error(&src_id, &e, ms);
                }
            }
        }

        (merged, sources_queried)
    }

    pub(crate) fn verify_beike_access(&self, target: &str, city: &str, keyword: &str) -> Value {
        self.verify_beike_access_with(target, city, keyword, |page| self.beike.verify_public_page(page))
    }

    fn verify_beike_access_with(
        &self,
        target: &str,
        city: &str,
        keyword: &str,
        check: impl FnOnce(&str) -> Result<usize, HttpError>,
    ) -> Value {
        let target = match target {
            "last_blocked" => BeikeCheckTarget::LastBlocked,
            "rent" => {
                let Some(code) = resolve_city(city).and_then(|c| c.lianjia_code) else {
                    return beike_check_result("unsupported_city", "该城市没有可用的贝壳租房入口", None);
                };
                let Some(page) = rent_verification_url(&code, keyword) else {
                    return beike_check_result("invalid_target", "无法为该关键词生成贝壳租房列表页", None);
                };
                BeikeCheckTarget::Rent(page)
            }
            _ => return beike_check_result("invalid_target", "请选择上次受限页面或指定城市租房页", None),
        };
        let (_guard, page) = match self.begin_beike_check(target) {
            Ok(permit) => permit,
            Err(response) => return response,
        };
        let Some(page) = page else {
            return beike_check_result("no_target", "没有可核验的房源页面", None);
        };
        let start = Instant::now();
        let outcome = check(&page);
        let ms = start.elapsed().as_millis() as u64;
        let attempted = !outcome.as_ref().is_err_and(local_beike_gate);
        if attempted {
            self.record_beike_check(Some(&page), outcome.as_ref().copied(), ms);
        }
        let mut result = match outcome {
            Ok(0) => beike_check_result("empty", "已读取贝壳页面，页面显示没有匹配结果", Some(&page)),
            Ok(count) => {
                let message = format!("已读取贝壳页面，解析到 {count} 条记录");
                let mut result = beike_check_result("ok", &message, Some(&page));
                result["fetched_count"] = json!(count);
                result
            }
            Err(error) => {
                let status = match &error {
                    HttpError::Blocked(_) if error.beike_verification_page().is_some() => "needs_verification",
                    HttpError::Blocked(_) => "blocked",
                    HttpError::AuthRequired(_) => "needs_cookie",
                    HttpError::Other(_) => "error",
                };
                let message = if status == "needs_cookie" {
                    self.beike_login_message(attempted)
                } else {
                    error.to_string()
                };
                beike_check_result(status, &message, Some(&page))
            }
        };
        result["attempted"] = json!(attempted);
        result["latency_ms"] = json!(ms);
        result
    }

    fn begin_beike_check(&self, target: BeikeCheckTarget) -> Result<(MutexGuard<'_, ()>, Option<String>), Value> {
        let guard = match self.beike_manual_check.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(err)) => err.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(beike_check_result("busy", "贝壳页面核验正在进行", None)),
        };
        let mut state = self.telemetry.lock_state();
        let entry = state.entries.entry("beike".into()).or_insert_with(|| SourceHealthEntry::new("beike"));
        let saved = if matches!(entry.state.as_str(), "circuit_open" | "half_open") {
            entry.verification_page.as_deref().and_then(safe_beike_listing_url)
        } else {
            None
        };
        let page = match target {
            BeikeCheckTarget::LastBlocked => {
                let Some(page) = saved.as_deref() else {
                    return Err(beike_check_result("no_target", "没有记录可核验的贝壳受限房源页", None));
                };
                if verification_list_url(page).is_none() {
                    return Err(beike_check_result(
                        "invalid_target", "上次受限的页面不是房源列表，请在贝壳官网查看", Some(page),
                    ));
                }
                Some(page.to_owned())
            }
            BeikeCheckTarget::Rent(page) => Some(page),
            BeikeCheckTarget::SaleCookieTest => None,
        };
        if saved.is_some() && saved != page {
            return Err(beike_check_result("invalid_target", "请先核验上次受限的房源页", saved.as_deref()));
        }
        if entry.state == "needs_cookie" || self.beike.needs_login() {
            return Err(beike_check_result("needs_cookie", &self.beike_login_message(false), page.as_deref()));
        }
        match SourceHealthRegistry::begin_attempt(entry) {
            Err(reason) => return Err(beike_check_result("cooldown", &reason, page.as_deref())),
            Ok(true) => self.beike.reset_breakers(),
            Ok(false) if self.beike.is_blocked() => {
                return Err(beike_check_result("blocked", "贝壳访问当前受限", page.as_deref()));
            }
            Ok(false) => {}
        }
        Ok((guard, page))
    }

    fn beike_login_message(&self, attempted: bool) -> String {
        let request = if attempted {
            "贝壳对应用本次请求返回了登录要求"
        } else {
            "应用上次访问贝壳时遇到登录要求，本次未发送请求"
        };
        let session = match (self.http.has_platform_cookie("beike"), attempted) {
            (true, true) => "应用已配置的会话未获接受，请在「数据源与 Cookie」中更新会话后再核验",
            (true, false) => "应用当前已配置会话，请在「数据源与 Cookie」中确认并更新登录会话后再核验",
            (false, _) => "应用当前使用访客会话。浏览器登录后，可在「数据源与 Cookie」中配置应用的贝壳会话",
        };
        format!("{request}。{session}")
    }

    fn record_beike_check(&self, page: Option<&str>, outcome: Result<usize, &HttpError>, ms: u64) {
        let mut st = self.telemetry.lock_state();
        // A background collection can encounter a different gate while the check is in flight.
        if let Some(entry) = st.entries.get("beike") {
            let other_page = entry.verification_page.as_deref().is_some_and(|url| Some(url) != page);
            if entry.state == "needs_cookie" || other_page {
                return;
            }
        }
        match outcome {
            Ok(count) => SourceHealthRegistry::record_success_locked(&mut st, "beike", count, ms),
            Err(err) => {
                SourceHealthRegistry::record_error_locked(&mut st, "beike", err, ms);
            }
        }
    }

    pub(crate) fn test_cookie(
        &self,
        source_id: &str,
        city_query: &str,
        keyword: &str,
    ) -> Result<Value, String> {
        let city = match resolve_city(city_query) {
            Some(city) => city,
            None if source_id == "beike" => return Ok(beike_check_result("unsupported_city", "无法识别贝壳查询城市", None)),
            None => return Err(format!("无法识别城市 '{city_query}'")),
        };
        let kw = keyword.trim();
        let kw = if source_id != "beike" && kw.is_empty() { "中海寰宇" } else { kw };

        if source_id == "beike" && !city.supports_source("beike") {
            return Ok(beike_check_result("unsupported_city", &format!("贝壳找房暂未覆盖「{}」", city.name), None));
        }

        let _beike_guard = if source_id == "beike" {
            match self.begin_beike_check(BeikeCheckTarget::SaleCookieTest) {
                Ok((guard, _)) => Some(guard),
                Err(mut response) => {
                    if matches!(response["status"].as_str(), Some("cooldown" | "invalid_target" | "busy")) {
                        response["status"] = json!("blocked");
                    }
                    return Ok(response);
                }
            }
        } else {
            self.reset_collector_breaker(source_id);
            self.telemetry.reset_source_state(source_id);
            None
        };

        let t0 = Instant::now();
        let res = match source_id {
            "beike" => self.beike.fetch_sale_listings(&city, kw),
            "xingfuli" => self.xingfuli.fetch_sale_listings(&city.fang_code, kw),
            "anjuke" => self
                .anjuke
                .fetch_sale_listings(city.effective_anjuke_code(), kw),
            "wuba" => self.wuba.fetch_sale_listings(&city.fang_code, kw),
            "fang" => self
                .fang
                .fetch_sale_listings(&city.fang_code, kw, None, None),
            other => return Err(format!("不支持对该源执行 Cookie 验证: {other}")),
        };
        let ms = t0.elapsed().as_millis() as u64;

        match res {
            Ok((recs, _)) => {
                if source_id == "beike" {
                    self.record_beike_check(None, Ok(recs.len()), ms);
                } else {
                    self.telemetry.record_success(source_id, recs.len(), ms);
                }
                let mut result = json!({
                    "ok": true,
                    "source_id": source_id,
                    "status": if recs.is_empty() { "empty" } else { "ok" },
                    "latency_ms": ms,
                    "fetched_count": recs.len(),
                });
                if source_id == "beike" {
                    result["attempted"] = json!(true);
                    let area = if kw.is_empty() { "全市" } else { kw };
                    let mut message = format!("已读取「{} · {}」二手房挂牌 {} 条", city.name, area, recs.len());
                    if let Some(first) = recs.first() {
                        message.push_str(&format!("。首条为「{}」", first.title));
                        if let Some(price) = first.total_price_wan {
                            message.push_str(&format!("，挂牌价 {price} 万元"));
                        }
                    }
                    result["message"] = json!(message);
                    result["listings"] = json!(recs);
                } else {
                    result["message"] = json!(format!(
                        "{} 验证通过：在「{} · {}」获取到 {} 条挂牌（耗时 {:.2}s）",
                        source_display_name(source_id),
                        city.name,
                        kw,
                        recs.len(),
                        ms as f64 / 1000.0
                    ));
                }
                Ok(result)
            }
            Err(e) => {
                let attempted = source_id != "beike" || !local_beike_gate(&e);
                if source_id == "beike" {
                    if attempted {
                        self.record_beike_check(None, Err(&e), ms);
                    }
                } else {
                    self.telemetry.record_error(source_id, &e, ms);
                }
                let st = match &e {
                    HttpError::AuthRequired(_) => "needs_cookie",
                    HttpError::Blocked(_) => "blocked",
                    HttpError::Other(_) => "error",
                };
                let mut result = json!({
                    "ok": false,
                    "source_id": source_id,
                    "status": st,
                    "latency_ms": ms,
                    "fetched_count": 0,
                    "message": if source_id == "beike" && st == "needs_cookie" {
                        self.beike_login_message(attempted)
                    } else {
                        format!("{} 验证未通过：{}", source_display_name(source_id), e)
                    },
                });
                if source_id == "beike" {
                    result["attempted"] = json!(attempted);
                }
                Ok(result)
            }
        }
    }

    fn eval_probe_pair<F>(
        &self,
        id: &str,
        name: &str,
        probe_comm: &Community,
        five8_blocked_msgs: Option<(&str, &str, bool)>,
        fetch: F,
    ) -> Value
    where
        F: FnOnce() -> (
            Result<(Vec<ListingRecord>, Value), HttpError>,
            Result<(Vec<ListingRecord>, Value), HttpError>,
            Option<f64>,
        ),
    {
        let t0 = Instant::now();
        let (sr, rr, bm) = fetch();
        let ms = t0.elapsed().as_millis() as u64;
        let sale = eval_probe_channel(&sr, probe_comm, true);
        let rent = eval_probe_channel(&rr, probe_comm, false);

        if let Some((sale_msg, rent_msg, rent_first)) = five8_blocked_msgs {
            if sr.is_ok() || rr.is_ok() {
                self.telemetry.record_success(id, sale.matched + rent.matched, ms);
                let checks = if rent_first { [(&rr, rent_msg), (&sr, sale_msg)] } else { [(&sr, sale_msg), (&rr, rent_msg)] };
                for (res, msg) in checks {
                    if let Err(HttpError::Blocked(_)) = res {
                        self.telemetry.record_degraded(id, "degraded", msg);
                        break;
                    }
                }
            } else if let Err(e) = &sr {
                self.telemetry.record_error(id, e, ms);
            }
        } else {
            if let Err(e) = &sr { self.telemetry.record_error(id, e, ms); }
            if let Err(e) = &rr { self.telemetry.record_error(id, e, ms); }
            if sr.is_ok() || rr.is_ok() {
                self.telemetry.record_success(id, sale.matched + rent.matched, ms);
            }
        }

        let note = [&sale.error, &rent.error]
            .into_iter()
            .filter(|s| !s.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("；");
        let status = classify_probe_status(sale.matched, rent.matched, bm, &note);
        build_probe_row(id, name, status, ms, (sale, rent), bm, note)
    }

    pub(crate) fn probe_all(&self, city_query: &str, keyword: &str) -> Result<Value, String> {
        let city = resolve_city(city_query)
            .ok_or_else(|| format!("无法识别城市 '{city_query}'"))?;
        let kw = keyword.trim();
        if kw.is_empty() {
            return Err("请输入测试小区关键词".to_string());
        }

        let probe_comm = Community {
            id: None,
            display_name: kw.to_string(),
            province: city.province.clone(),
            city: city.name.clone(),
            city_code: city.fang_code.clone(),
            district: String::new(),
            search_keyword: kw.to_string(),
            fang_newcode: String::new(),
            source_preference: String::new(),
            match_keywords: vec![kw.to_string()],
            exclude_keywords: vec![],
            property_segment: "all".to_string(),
            min_area: None,
            max_area: None,
            room_counts: vec![],
            title_include_keywords: vec![],
            title_exclude_keywords: vec![],
            dedup_similar: true,
            sale_discount_pct: 5.0,
            vacancy_months: 0.5,
            annual_holding_cost_sqm: 12.0,
            tx_cost_pct: 3.0,
            enabled: true,
            notes: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
        };

        let results: Vec<Value> = std::thread::scope(|scope| {
            let h_fang = scope.spawn(|| {
                self.eval_probe_pair("fang", "房天下", &probe_comm, None, || {
                    let sr = self.fang.fetch_sale_listings(&city.fang_code, kw, None, None);
                    let rr = self.fang.fetch_rent_listings(&city.fang_code, kw);
                    let bm = self.fang.search_communities(&city.fang_code, kw).ok().and_then(|v| {
                        v.first().and_then(|x| x.get("benchmark_price_sqm")).and_then(|x| x.as_f64())
                    });
                    (sr, rr, bm)
                })
            });

            let h_xfl = scope.spawn(|| {
                self.eval_probe_pair("xingfuli", "幸福里", &probe_comm, None, || {
                    let sr = self.xingfuli.fetch_sale_listings(&city.fang_code, kw);
                    let rr = self.xingfuli.fetch_rent_listings(&city.fang_code, kw);
                    let bm = self.xingfuli.fetch_benchmark(&city.fang_code, kw).ok().flatten().and_then(|b| b.benchmark_price_sqm);
                    (sr, rr, bm)
                })
            });

            let h_917 = scope.spawn(|| {
                let Some(code) = city.fc917_code.as_deref() else {
                    return unsupported_probe_row("917fc", "917房产网", format!("当前城市「{}」暂无 917房产网 独立分站", city.name));
                };
                self.eval_probe_pair("917fc", "917房产网", &probe_comm, None, || {
                    let sr = self.fc917.fetch_sale_listings(code, kw);
                    let rr = self.fc917.fetch_rent_listings(code, kw);
                    let bm = self.fc917.fetch_benchmark(code, kw).ok().flatten().and_then(|b| b.benchmark_price_sqm);
                    (sr, rr, bm)
                })
            });

            let h_5i5j = scope.spawn(|| {
                let Some(code) = city.code_5i5j.as_deref() else {
                    return unsupported_probe_row("5i5j", "我爱我家", format!("仅覆盖京沪杭宁苏津太锡昌常 10 城，不含「{}」", city.name));
                };
                self.eval_probe_pair("5i5j", "我爱我家", &probe_comm, None, || {
                    let sr = self.wiwj.fetch_sale_listings(code, kw);
                    let rr = self.wiwj.fetch_rent_listings(code, kw);
                    let bm = self.wiwj.fetch_benchmark(code, kw).ok().flatten().and_then(|b| b.benchmark_price_sqm);
                    (sr, rr, bm)
                })
            });

            let h_beike = scope.spawn(|| {
                if city.lianjia_code.is_none() {
                    return unsupported_probe_row("beike", "贝壳找房", format!("城市「{}」暂未配置贝壳编码", city.name));
                }
                match self.telemetry.can_attempt("beike") {
                    Err(reason) => return json!({
                        "id": "beike", "name": "贝壳找房", "supported_city": true,
                        "status": "blocked", "latency_ms": 0, "note": reason,
                    }),
                    Ok(true) => self.beike.reset_breakers(),
                    Ok(false) => {}
                }
                let t0 = Instant::now();
                let can_continue = || !self.beike.is_blocked() && !self.beike.needs_login();
                let sr = self.beike.fetch_sale_listings(&city, kw);
                let rr = can_continue().then(|| self.beike.fetch_rent_listings(&city, kw));
                let br = can_continue().then(|| self.beike.fetch_benchmark(&city, kw));
                let ms = t0.elapsed().as_millis() as u64;
                if let Err(e) = &sr { self.telemetry.record_error("beike", e, ms); }
                if let Some(Err(e)) = &rr { self.telemetry.record_error("beike", e, ms); }
                let sale = eval_probe_channel(&sr, &probe_comm, true);
                let rent = rr.as_ref().map(|r| eval_probe_channel(r, &probe_comm, false)).unwrap_or_default();
                let (bm, berr) = match br {
                    Some(Ok(info)) => (info.and_then(|b| b.benchmark_price_sqm), String::new()),
                    Some(Err(e)) => {
                        self.telemetry.record_error("beike", &e, ms);
                        (None, e.to_string())
                    }
                    None => (None, String::new()),
                };
                if sale.error.is_empty() && rent.error.is_empty() && berr.is_empty() {
                    self.telemetry.record_success("beike", sale.matched + rent.matched, ms);
                }
                let note = [sale.error.clone(), rent.error.clone(), berr]
                    .into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("；");
                let st = if self.beike.needs_login() {
                    "needs_cookie"
                } else if self.beike.is_blocked() {
                    "blocked"
                } else {
                    classify_probe_status(sale.matched, rent.matched, bm, &note)
                };
                build_probe_row("beike", "贝壳找房", st, ms, (sale, rent), bm, note)
            });

            // 58 & Anjuke share one polite pacing group; run Anjuke then 58 sequentially in one lane
            // so we NEVER hit 58 Group's shared anti-bot backend concurrently during probe!
            let h_58_group = scope.spawn(|| {
                let acode = city.effective_anjuke_code();
                let row_ajk = self.eval_probe_pair(
                    "anjuke", "安居客移动", &probe_comm,
                    Some(("售房端遇验证码已隔离，租房端可用", "租房端遇验证码已隔离，售房端可用", false)),
                    || (self.anjuke.fetch_sale_listings(acode, kw), self.anjuke.fetch_rent_listings(acode, kw), None),
                );
                let row_wuba = self.eval_probe_pair(
                    "wuba", "58同城移动", &probe_comm,
                    Some(("售房端遇风控已隔离，租房端可用", "租房端遇风控已隔离，二手房端可用", true)),
                    || (self.wuba.fetch_sale_listings(&city.fang_code, kw), self.wuba.fetch_rent_listings(&city.fang_code, kw), None),
                );
                (row_ajk, row_wuba)
            });

            let h_lj = scope.spawn(|| {
                let t0 = Instant::now();
                let lj = self.lianjia.fetch_supply_info(Some(&city), kw);
                let ms = t0.elapsed().as_millis() as u64;
                self.telemetry
                    .record_success("lianjia_beike", usize::from(lj.is_some()), ms);
                match lj {
                    Some(info) => json!({
                        "id": "lianjia_beike",
                        "name": format!("{} 公开体量", source_display_name(&info.provider)),
                        "supported_city": true,
                        "status": "ok",
                        "latency_ms": ms,
                        "sale_matched": info.sale_count,
                        "rent_matched": info.rent_count,
                        "note": format!("历史成交 {} 套 · {}", info.deal_count.map(|x| x.to_string()).unwrap_or_else(|| "—".into()), info.title),
                    }),
                    None => json!({
                        "id": "lianjia_beike",
                        "name": "链家 / 贝壳公开体量",
                        "supported_city": city.lianjia_code.is_some(),
                        "status": if city.lianjia_code.is_some() { "empty" } else { "unsupported_city" },
                        "latency_ms": ms,
                        "note": if city.lianjia_code.is_some() { "未匹配到该小区" } else { "城市暂未配置链家/贝壳编码" },
                    }),
                }
            });

            let (row_ajk, row_wuba) = h_58_group.join().unwrap_or_else(|payload| {
                let detail = panic_payload_message(payload.as_ref());
                eprintln!("[sources] probe worker 'anjuke/wuba' panicked: {detail}");
                (
                    json!({"id": "anjuke", "status": "error"}),
                    json!({"id": "wuba", "status": "error"}),
                )
            });
            vec![
                join_probe_row("beike", h_beike),
                join_probe_row("xingfuli", h_xfl),
                join_probe_row("fang", h_fang),
                join_probe_row("917fc", h_917),
                join_probe_row("5i5j", h_5i5j),
                row_ajk,
                row_wuba,
                join_probe_row("lianjia_beike", h_lj),
            ]
        });

        Ok(json!({
            "city": city,
            "keyword": kw,
            "results": results,
            "telemetry": self.telemetry.snapshot_summary_json(),
        }))
    }
}

pub fn compute_source_breakdown(listings: &[ListingRecord]) -> Value {
    let mut sale_by_src: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut rent_by_src: BTreeMap<String, Vec<f64>> = BTreeMap::new();

    for r in listings {
        if !r.excluded_reason.is_empty() || r.is_outlier {
            continue;
        }
        let sid = canonical_source_id(&r.source).to_string();
        if r.listing_type == "sale" {
            if let Some(u) = r.unit_price_sqm {
                sale_by_src.entry(sid).or_default().push(u);
            }
        } else if r.listing_type == "rent" {
            if let Some(u) = r.rent_per_sqm_month {
                rent_by_src.entry(sid).or_default().push(u);
            }
        }
    }

    let mut all_ids: HashSet<String> = HashSet::new();
    all_ids.extend(sale_by_src.keys().cloned());
    all_ids.extend(rent_by_src.keys().cloned());

    let mut map = Map::new();
    for sid in all_ids {
        let s_vals = sale_by_src.get(&sid);
        let r_vals = rent_by_src.get(&sid);
        map.insert(
            sid.clone(),
            json!({
                "label": source_display_name(&sid),
                "sale_valid": s_vals.map(|v| v.len()).unwrap_or(0),
                "sale_unit_median": s_vals.and_then(|v| median_of(v)).map(|x| round_digits(x, 1)),
                "rent_valid": r_vals.map(|v| v.len()).unwrap_or(0),
                "rent_unit_median": r_vals.and_then(|v| median_of(v)).map(|x| round_digits(x, 2)),
            }),
        );
    }
    Value::Object(map)
}
