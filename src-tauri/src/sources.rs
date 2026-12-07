use crate::analytics::{filter_and_flag_listings, matches_community, median_of, round_digits};
use crate::anjuke::AnjukeCollector;
use crate::beike::BeikeCollector;
use crate::cities::{count_cities_for_source, resolve_city, CityInfo};
use crate::config::now_iso;
use crate::fang::FangCollector;
use crate::fc917::Fc917Collector;
use crate::five_i_five_j::FiveIFiveJCollector;
use crate::http_client::{HttpError, PoliteHttpClient};
use crate::lianjia::LianjiaCollector;
use crate::models::{BenchmarkInfo, Community, LianjiaSupplyInfo, ListingRecord};
use crate::wuba::WubaCollector;
use crate::xingfuli::XingfuliCollector;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const KNOWN_SOURCES: &[&str] = &[
    "beike",
    "xingfuli",
    "fang",
    "917fc",
    "5i5j",
    "anjuke",
    "wuba",
];
pub const CORE_SOURCES: &[&str] = &["beike", "xingfuli"];
pub const ALL_TRACKED_SOURCES: &[&str] = &[
    "beike",
    "xingfuli",
    "fang",
    "917fc",
    "5i5j",
    "anjuke",
    "wuba",
    "lianjia_beike",
];
pub const VALID_STRATEGIES: &[&str] = &[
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

/// Cooldown after CAPTCHA / 429 / WAF anti-bot block (30 min, zero bypass).
pub const BLOCKED_COOLDOWN_SECS: i64 = 1800;
/// Cooldown after consecutive transient 5xx/timeout errors (15 min).
pub const ERROR_COOLDOWN_SECS: i64 = 900;
/// Number of consecutive network/5xx errors that trips a short-term breaker.
pub const ERROR_BREAKER_THRESHOLD: u32 = 3;
/// Polite per-batch HTTP fetch budget for 58/Anjuke group when anonymous (prevents IP flagging).
pub const FIVE8_ANON_BATCH_BUDGET: usize = 6;
/// Higher polite per-batch budget when user configured their own logged-in Cookie.
pub const FIVE8_AUTH_BATCH_BUDGET: usize = 18;
const MAX_ALERTS: usize = 40;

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
    "core_first".to_string()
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

    pub fn is_enabled(&self, id: &str) -> bool {
        self.enabled_sources.iter().any(|s| s == id)
    }
}

pub fn source_display_name(id: &str) -> &'static str {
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

pub fn canonical_source_id(raw_source: &str) -> &'static str {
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

/* ============================================================================
   Persistent Source Health Telemetry, Cooldown Half-Open Breakers & Alerts
   ============================================================================ */

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceHealthEntry {
    pub source_id: String,
    #[serde(default = "default_health_state")]
    pub state: String, // "healthy" | "degraded" | "half_open" | "circuit_open" | "needs_cookie"
    #[serde(default)]
    pub total_requests: u64,
    #[serde(default)]
    pub ok_count: u64,
    #[serde(default)]
    pub empty_count: u64,
    #[serde(default)]
    pub error_count: u64,
    #[serde(default)]
    pub blocked_count: u64,
    #[serde(default)]
    pub consecutive_errors: u32,
    #[serde(default)]
    pub consecutive_empty: u32,
    #[serde(default)]
    pub avg_latency_ms: u64,
    #[serde(default)]
    pub last_ok_at: String,
    #[serde(default)]
    pub last_error_at: String,
    #[serde(default)]
    pub last_error: String,
    #[serde(default)]
    pub breaker_reason: String,
    #[serde(default)]
    pub cooldown_until_epoch: Option<i64>,
}

fn default_health_state() -> String {
    "healthy".to_string()
}

impl SourceHealthEntry {
    pub fn new(source_id: &str) -> Self {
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
            breaker_reason: String::new(),
            cooldown_until_epoch: None,
        }
    }

    pub fn effective_state(&self, now_epoch: i64) -> String {
        if self.state == "circuit_open" {
            if let Some(until) = self.cooldown_until_epoch {
                if now_epoch >= until {
                    return "half_open".to_string();
                }
            }
        }
        self.state.clone()
    }

    pub fn cooldown_remaining_secs(&self, now_epoch: i64) -> i64 {
        if self.state != "circuit_open" {
            return 0;
        }
        self.cooldown_until_epoch
            .map(|u| (u - now_epoch).max(0))
            .unwrap_or(0)
    }

    pub fn success_rate_pct(&self) -> Option<f64> {
        if self.total_requests == 0 {
            return None;
        }
        let non_err = self.ok_count + self.empty_count;
        Some(round_digits(
            (non_err as f64 / self.total_requests as f64) * 100.0,
            1,
        ))
    }

    pub fn to_json(&self, now_epoch: i64) -> Value {
        let eff_state = self.effective_state(now_epoch);
        let rem = self.cooldown_remaining_secs(now_epoch);
        json!({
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
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceAlert {
    pub timestamp: String,
    pub source_id: String,
    pub source_name: String,
    pub level: String, // "info" | "warn" | "error"
    pub kind: String,  // "blocked" | "error_breaker" | "degraded" | "needs_cookie" | "budget_capped" | "recovered"
    pub message: String,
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
    pub fn new() -> Self {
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
        let now = now_epoch_secs();
        let mut st = self.inner.lock().unwrap();
        let entry = st
            .entries
            .entry(source_id.to_string())
            .or_insert_with(|| SourceHealthEntry::new(source_id));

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
                source_display_name(source_id),
                entry.breaker_reason
            ));
        }
        Ok(false)
    }

    pub fn record_success(&self, source_id: &str, matched_n: usize, elapsed_ms: u64) {
        let ts = now_iso();
        let mut st = self.inner.lock().unwrap();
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
                Self::push_alert_locked(&mut st, alert);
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
                Self::push_alert_locked(&mut st, alert);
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
        let ts = now_iso();
        let now_ep = now_epoch_secs();
        let mut st = self.inner.lock().unwrap();
        let entry = st
            .entries
            .entry(source_id.to_string())
            .or_insert_with(|| SourceHealthEntry::new(source_id));

        let was_half_open = entry.state == "half_open";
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
                SourceAlert {
                    timestamp: ts.clone(),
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

        Self::push_alert_locked(&mut st, alert.clone());
        st.updated_at = ts;
        alert
    }

    pub fn record_degraded(&self, source_id: &str, kind: &str, reason: &str) -> SourceAlert {
        let ts = now_iso();
        let mut st = self.inner.lock().unwrap();
        let entry = st
            .entries
            .entry(source_id.to_string())
            .or_insert_with(|| SourceHealthEntry::new(source_id));
        if entry.state == "healthy" {
            entry.state = "degraded".to_string();
        }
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

    pub fn reset_source_state(&self, source_id: &str) {
        let ts = now_iso();
        let mut st = self.inner.lock().unwrap();
        if let Some(entry) = st.entries.get_mut(source_id) {
            entry.state = "healthy".to_string();
            entry.consecutive_errors = 0;
            entry.consecutive_empty = 0;
            entry.cooldown_until_epoch = None;
            entry.breaker_reason.clear();
        }
        st.updated_at = ts;
    }

    pub fn reset_all(&self, clear_stats: bool) {
        let ts = now_iso();
        let mut st = self.inner.lock().unwrap();
        if clear_stats {
            st.entries.clear();
            for &id in ALL_TRACKED_SOURCES {
                st.entries.insert(id.to_string(), SourceHealthEntry::new(id));
            }
            st.alerts.clear();
        } else {
            for entry in st.entries.values_mut() {
                entry.state = "healthy".to_string();
                entry.consecutive_errors = 0;
                entry.consecutive_empty = 0;
                entry.cooldown_until_epoch = None;
                entry.breaker_reason.clear();
            }
        }
        st.updated_at = ts;
    }

    pub fn set_cooldown_for_test(&self, source_id: &str, cooldown_until_epoch: i64, reason: &str) {
        let mut st = self.inner.lock().unwrap();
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
        let st = self.inner.lock().unwrap();
        st.entries
            .get(source_id)
            .map(|e| e.to_json(now))
            .unwrap_or_else(|| SourceHealthEntry::new(source_id).to_json(now))
    }

    pub fn snapshot_summary_json(&self) -> Value {
        let now = now_epoch_secs();
        let st = self.inner.lock().unwrap();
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
        let st = self.inner.lock().unwrap();
        st.alerts.iter().take(limit).cloned().collect()
    }

    pub fn export_json(&self) -> Value {
        let st = self.inner.lock().unwrap();
        serde_json::to_value(&*st).unwrap_or_else(|_| json!({}))
    }

    pub fn load_json(&self, val: &Value) {
        if let Ok(mut parsed) = serde_json::from_value::<TelemetryState>(val.clone()) {
            for &id in ALL_TRACKED_SOURCES {
                parsed
                    .entries
                    .entry(id.to_string())
                    .or_insert_with(|| SourceHealthEntry::new(id));
            }
            let mut st = self.inner.lock().unwrap();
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

/* ============================================================================
   Per-Platform Separated Sequential Execution Pool & Live Progress
   ============================================================================ */

#[derive(Debug, Clone, Serialize)]
pub struct PlatformProgress {
    pub source_id: String,
    pub name: String,
    pub state: String, // "queued" | "running" | "done" | "circuit_open" | "degraded" | "needs_cookie"
    pub completed: usize,
    pub total: usize,
    pub ok: usize,
    pub errors: usize,
    pub current_item: String,
}

#[derive(Debug, Clone)]
pub struct SingleFetchRecord {
    pub listings: Vec<ListingRecord>,
    pub elapsed_ms: u64,
    pub raw_meta: Value,
    pub error: Option<String>,
    pub error_kind: Option<String>, // "blocked" | "needs_cookie" | "error" | "cooldown" | "budget_capped"
}

pub type SaleTaskKey = (String, String, String, String);
pub type RentTaskKey = (String, String, String);
pub type BenchmarkTaskKey = (String, String, String, String);
pub type LianjiaTaskKey = (String, String);

#[derive(Default)]
pub struct RawSourcePool {
    pub sales: HashMap<SaleTaskKey, SingleFetchRecord>,
    pub rents: HashMap<RentTaskKey, SingleFetchRecord>,
    pub benchmarks: HashMap<BenchmarkTaskKey, Option<BenchmarkInfo>>,
    pub lianjia: HashMap<LianjiaTaskKey, Option<LianjiaSupplyInfo>>,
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

pub struct ChannelFetchOutcome {
    pub listings: Vec<ListingRecord>,
    pub sources_used: Vec<String>,
    pub attempts: Vec<Value>,
    pub errors: Vec<String>,
    pub meta: Value,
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

pub struct SourceManager {
    pub http: Arc<PoliteHttpClient>,
    pub fang: FangCollector,
    pub xingfuli: XingfuliCollector,
    pub fc917: Fc917Collector,
    pub wiwj: FiveIFiveJCollector,
    pub beike: BeikeCollector,
    pub anjuke: AnjukeCollector,
    pub wuba: WubaCollector,
    pub lianjia: LianjiaCollector,
    pub telemetry: SourceHealthRegistry,
}

impl SourceManager {
    pub fn new(http: Arc<PoliteHttpClient>) -> Self {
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
        }
    }

    pub fn reset_collector_breaker(&self, src_id: &str) {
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

    pub fn reset_all_breakers(&self, clear_stats: bool) {
        self.fang.reset_breakers();
        self.xingfuli.reset_breakers();
        self.fc917.reset_breakers();
        self.wiwj.reset_breakers();
        self.beike.reset_breakers();
        self.anjuke.reset_breakers();
        self.wuba.reset_breakers();
        self.telemetry.reset_all(clear_stats);
    }

    pub fn catalog(&self, cfg: &SourceConfig) -> Vec<Value> {
        let build_item = |id: &str,
                          name: &str,
                          short_name: &str,
                          channels: Vec<&str>,
                          cookie_supported: bool,
                          cookie_required: bool,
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
            let health = if cookie_required && !cookie_configured {
                "needs_cookie"
            } else if t_state == "needs_cookie" {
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
                "cookie_required": cookie_required,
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
                false,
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
                false,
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
                false,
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
                false,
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
                false,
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

    pub fn effective_strategy(&self, global: &SourceConfig, comm_pref: &str) -> String {
        let p = comm_pref.trim();
        if !p.is_empty() && VALID_STRATEGIES.contains(&p) {
            p.to_string()
        } else {
            global.strategy.clone()
        }
    }

    /// Plan ordered sources for one channel plus `wave0_merge_n` — the number of leading
    /// sources fetched and merged together in Wave 0 before deficit-based fallback activates.
    ///
    /// - `core_first`: Beike + Xingfuli form the core tier (fetched & merged together in Wave 0);
    ///   other enabled sources (`fang`, `917fc`, `5i5j`, `anjuke`, `wuba`) only act as supplemental
    ///   fallback when core valid samples < `min_samples_before_fallback`.
    /// - `auto_fallback`: top-1 enabled source in priority order, deficit fallback to subsequent ones.
    /// - `multi_merge`: all ready enabled sources merged in Wave 0.
    /// - explicit single source: only that source (falls back to ordered_enabled if city unsupported).
    pub fn plan_sources_for_channel(
        &self,
        cfg: &SourceConfig,
        strategy: &str,
        city_info: Option<&CityInfo>,
        _channel: &str,
    ) -> (Vec<String>, usize /* wave0_merge_n */) {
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
                let wave0_n = if core_n > 0 { core_n } else { core.len().min(1) };
                (core, wave0_n)
            }
            "multi_merge" => {
                let n = ordered_enabled.len();
                (ordered_enabled, n)
            }
            "auto_fallback" => {
                let n = ordered_enabled.len().min(1);
                (ordered_enabled, n)
            }
            explicit if KNOWN_SOURCES.contains(&explicit) => {
                if supports_city(explicit) {
                    (vec![explicit.to_string()], 1)
                } else {
                    let n = ordered_enabled.len().min(1);
                    (ordered_enabled, n)
                }
            }
            _ => {
                let n = ordered_enabled.len().min(1);
                (ordered_enabled, n)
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
            let snap: Vec<PlatformProgress> = pm.lock().unwrap().values().cloned().collect();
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
                let handle = scope.spawn(move || {
                    let mut local_pool = RawSourcePool::default();
                    let mut fang_zu_degraded_noted = false;

                    for task in tasks {
                        let item_label = task.label().to_string();
                        {
                            let mut g = pm.lock().unwrap();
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
                                let mut g = pm.lock().unwrap();
                                if let Some(p) = g.get_mut(&src_id) {
                                    p.completed += 1;
                                    p.ok += ok_inc;
                                }
                            }
                            emit_progress(&pm);
                            continue;
                        }

                        // Shared polite batch budget for 58 & Anjuke group
                        if src_id == "anjuke" || src_id == "wuba" {
                            let used_now = *f8_cnt.lock().unwrap();
                            if used_now >= five8_limit {
                                let msg = format!(
                                    "58/安居客共享单批礼貌限额已满（{} 次），自动跳过防频控",
                                    five8_limit
                                );
                                self.telemetry
                                    .record_degraded(&src_id, "budget_capped", &msg);
                                match task {
                                    PlatformTask::Sale { key, .. } => {
                                        local_pool.sales.insert(
                                            key,
                                            SingleFetchRecord {
                                                listings: Vec::new(),
                                                elapsed_ms: 0,
                                                raw_meta: json!({"skipped": "budget_capped"}),
                                                error: Some(msg),
                                                error_kind: Some("budget_capped".to_string()),
                                            },
                                        );
                                    }
                                    PlatformTask::Rent { key, .. } => {
                                        local_pool.rents.insert(
                                            key,
                                            SingleFetchRecord {
                                                listings: Vec::new(),
                                                elapsed_ms: 0,
                                                raw_meta: json!({"skipped": "budget_capped"}),
                                                error: Some(msg),
                                                error_kind: Some("budget_capped".to_string()),
                                            },
                                        );
                                    }
                                    PlatformTask::Benchmark { key, .. } => {
                                        local_pool.benchmarks.insert(key, None);
                                    }
                                    PlatformTask::Lianjia { .. } => {}
                                }
                                let mut g = pm.lock().unwrap();
                                if let Some(p) = g.get_mut(&src_id) {
                                    p.completed += 1;
                                    p.state = "degraded".to_string();
                                }
                                drop(g);
                                emit_progress(&pm);
                                continue;
                            }
                        }

                        match self.telemetry.can_attempt(&src_id) {
                            Err(cd_msg) => {
                                match task {
                                    PlatformTask::Sale { key, .. } => {
                                        local_pool.sales.insert(
                                            key,
                                            SingleFetchRecord {
                                                listings: Vec::new(),
                                                elapsed_ms: 0,
                                                raw_meta: json!({"skipped": "cooldown"}),
                                                error: Some(cd_msg),
                                                error_kind: Some("cooldown".to_string()),
                                            },
                                        );
                                    }
                                    PlatformTask::Rent { key, .. } => {
                                        local_pool.rents.insert(
                                            key,
                                            SingleFetchRecord {
                                                listings: Vec::new(),
                                                elapsed_ms: 0,
                                                raw_meta: json!({"skipped": "cooldown"}),
                                                error: Some(cd_msg),
                                                error_kind: Some("cooldown".to_string()),
                                            },
                                        );
                                    }
                                    PlatformTask::Benchmark { key, .. } => {
                                        local_pool.benchmarks.insert(key, None);
                                    }
                                    PlatformTask::Lianjia { .. } => {}
                                }
                                let mut g = pm.lock().unwrap();
                                if let Some(p) = g.get_mut(&src_id) {
                                    p.completed += 1;
                                    p.errors += 1;
                                    p.state = "circuit_open".to_string();
                                }
                                drop(g);
                                emit_progress(&pm);
                                continue;
                            }
                            Ok(true) => {
                                self.reset_collector_breaker(&src_id);
                            }
                            Ok(false) => {}
                        }

                        if src_id == "anjuke" || src_id == "wuba" {
                            *f8_cnt.lock().unwrap() += 1;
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
                                match res {
                                    Ok((recs, raw_meta)) => {
                                        self.telemetry.record_success(&src_id, recs.len(), ms);
                                        local_pool.sales.insert(
                                            key,
                                            SingleFetchRecord {
                                                listings: recs,
                                                elapsed_ms: ms,
                                                raw_meta,
                                                error: None,
                                                error_kind: None,
                                            },
                                        );
                                        let mut g = pm.lock().unwrap();
                                        if let Some(p) = g.get_mut(&src_id) {
                                            p.completed += 1;
                                            p.ok += 1;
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
                                            self.telemetry.record_degraded(
                                                &src_id,
                                                "degraded",
                                                "售房端触发人机验证已自动隔离，租房端继续正常采集（配置本机 Cookie 可提升售房通过率）",
                                            )
                                        } else {
                                            self.telemetry.record_error(&src_id, &e, ms)
                                        };
                                        local_pool.sales.insert(
                                            key,
                                            SingleFetchRecord {
                                                listings: Vec::new(),
                                                elapsed_ms: ms,
                                                raw_meta: json!({}),
                                                error: Some(e.to_string()),
                                                error_kind: Some(kind.to_string()),
                                            },
                                        );
                                        let mut g = pm.lock().unwrap();
                                        if let Some(p) = g.get_mut(&src_id) {
                                            p.completed += 1;
                                            p.errors += 1;
                                            p.state = match alert.kind.as_str() {
                                                "blocked" | "error_breaker" => "circuit_open",
                                                "needs_cookie" => "needs_cookie",
                                                _ => "degraded",
                                            }
                                            .to_string();
                                        }
                                    }
                                }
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
                                match res {
                                    Ok((recs, raw_meta)) => {
                                        self.telemetry.record_success(&src_id, recs.len(), ms);
                                        local_pool.rents.insert(
                                            key,
                                            SingleFetchRecord {
                                                listings: recs,
                                                elapsed_ms: ms,
                                                raw_meta,
                                                error: None,
                                                error_kind: None,
                                            },
                                        );
                                        let mut g = pm.lock().unwrap();
                                        if let Some(p) = g.get_mut(&src_id) {
                                            p.completed += 1;
                                            p.ok += 1;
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
                                            self.telemetry.record_degraded(
                                                &src_id,
                                                "degraded",
                                                "租房端触发人机验证已自动隔离，二手房端继续正常采集（配置本机 Cookie 可提升通过率）",
                                            )
                                        } else {
                                            self.telemetry.record_error(&src_id, &e, ms)
                                        };
                                        local_pool.rents.insert(
                                            key,
                                            SingleFetchRecord {
                                                listings: Vec::new(),
                                                elapsed_ms: ms,
                                                raw_meta: json!({}),
                                                error: Some(e.to_string()),
                                                error_kind: Some(kind.to_string()),
                                            },
                                        );
                                        let mut g = pm.lock().unwrap();
                                        if let Some(p) = g.get_mut(&src_id) {
                                            p.completed += 1;
                                            p.errors += 1;
                                            p.state = match alert.kind.as_str() {
                                                "blocked" | "error_breaker" => "circuit_open",
                                                "needs_cookie" => "needs_cookie",
                                                _ => "degraded",
                                            }
                                            .to_string();
                                        }
                                    }
                                }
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
                                        let mut g = pm.lock().unwrap();
                                        if let Some(p) = g.get_mut(&src_id) {
                                            p.completed += 1;
                                            p.ok += 1;
                                        }
                                    }
                                    Err(e) => {
                                        let alert = self.telemetry.record_error(&src_id, &e, ms);
                                        local_pool.benchmarks.insert(key, None);
                                        let mut g = pm.lock().unwrap();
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
                        let mut g = pm.lock().unwrap();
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
                handles.push(handle);
            }

            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });

        *five8_budget_used = *five8_counter.lock().unwrap();
        for lp in lane_outputs {
            pool.sales.extend(lp.sales);
            pool.rents.extend(lp.rents);
            pool.benchmarks.extend(lp.benchmarks);
            pool.lianjia.extend(lp.lianjia);
        }
    }

    pub fn fetch_batch_separated<F>(
        &self,
        communities: &[Community],
        global_cfg: &SourceConfig,
        on_progress: F,
    ) -> RawSourcePool
    where
        F: Fn(&str, Vec<PlatformProgress>, Vec<SourceAlert>) + Send + Sync,
    {
        let mut pool = RawSourcePool::default();
        if communities.is_empty() {
            return pool;
        }

        let mut five8_budget_used = 0usize;

        struct CommPlan {
            city_info: Option<CityInfo>,
            strategy: String,
            sale_plan: Vec<String>,
            sale_wave0_n: usize,
            rent_plan: Vec<String>,
            rent_wave0_n: usize,
            bm_plan: Vec<String>,
        }

        let plans: Vec<CommPlan> = communities
            .iter()
            .map(|c| {
                let ci = resolve_city(&c.city).or_else(|| resolve_city(&c.city_code));
                let strategy = self.effective_strategy(global_cfg, &c.source_preference);
                let (sale_plan, sale_wave0_n) =
                    self.plan_sources_for_channel(global_cfg, &strategy, ci.as_ref(), "sale");
                let (rent_plan, rent_wave0_n) =
                    self.plan_sources_for_channel(global_cfg, &strategy, ci.as_ref(), "rent");
                let (bm_plan, _) =
                    self.plan_sources_for_channel(global_cfg, &strategy, ci.as_ref(), "benchmark");
                CommPlan {
                    city_info: ci,
                    strategy,
                    sale_plan,
                    sale_wave0_n,
                    rent_plan,
                    rent_wave0_n,
                    bm_plan,
                }
            })
            .collect();

        // Wave 0 (Core tier for `core_first`, primary for `auto_fallback`, or all for `multi_merge`)
        {
            let mut queues: BTreeMap<String, Vec<PlatformTask>> = BTreeMap::new();
            let mut seen_sale: HashSet<SaleTaskKey> = HashSet::new();
            let mut seen_rent: HashSet<RentTaskKey> = HashSet::new();
            let mut seen_bm: HashSet<BenchmarkTaskKey> = HashSet::new();
            let mut seen_lj: HashSet<LianjiaTaskKey> = HashSet::new();

            for (comm, cp) in communities.iter().zip(plans.iter()) {
                let sale_srcs: &[String] =
                    &cp.sale_plan[..cp.sale_plan.len().min(cp.sale_wave0_n)];
                for src_id in sale_srcs {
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

                let rent_srcs: &[String] =
                    &cp.rent_plan[..cp.rent_plan.len().min(cp.rent_wave0_n)];
                for src_id in rent_srcs {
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

                if let Some(bm_src) = cp.bm_plan.first() {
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
                &mut five8_budget_used,
                &on_progress,
            );
        }

        // Deficit-only Supplemental Fallback Waves 1..KNOWN_SOURCES.len()
        let target_min = global_cfg.min_samples_before_fallback;
        for wave_idx in 1..KNOWN_SOURCES.len() {
            let mut queues: BTreeMap<String, Vec<PlatformTask>> = BTreeMap::new();
            let mut seen_sale: HashSet<SaleTaskKey> = HashSet::new();
            let mut seen_rent: HashSet<RentTaskKey> = HashSet::new();
            let mut seen_bm: HashSet<BenchmarkTaskKey> = HashSet::new();

            for (comm, cp) in communities.iter().zip(plans.iter()) {
                if cp.sale_wave0_n >= cp.sale_plan.len()
                    && cp.rent_wave0_n >= cp.rent_plan.len()
                    && wave_idx >= cp.bm_plan.len()
                {
                    continue;
                }
                if KNOWN_SOURCES.contains(&cp.strategy.as_str()) {
                    if cp.sale_plan.len() <= 1 && cp.rent_plan.len() <= 1 && cp.bm_plan.len() <= 1 {
                        continue;
                    }
                }

                if wave_idx >= cp.sale_wave0_n && wave_idx < cp.sale_plan.len() {
                    let mut acc: Vec<ListingRecord> = Vec::new();
                    let mut seen_ids = HashSet::new();
                    for prev_src in &cp.sale_plan[..wave_idx] {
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
                        let next_src = &cp.sale_plan[wave_idx];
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
                }

                if wave_idx >= cp.rent_wave0_n && wave_idx < cp.rent_plan.len() {
                    let mut acc: Vec<ListingRecord> = Vec::new();
                    let mut seen_ids = HashSet::new();
                    for prev_src in &cp.rent_plan[..wave_idx] {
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
                        let next_src = &cp.rent_plan[wave_idx];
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

                if wave_idx < cp.bm_plan.len() {
                    let has_bm = cp.bm_plan[..wave_idx].iter().any(|prev_src| {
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
                        let next_src = &cp.bm_plan[wave_idx];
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
            }

            if queues.is_empty() {
                break;
            }
            let wave_title = format!("第 {} 轮：辅助源缺口自动补采中", wave_idx + 1);
            self.run_platform_wave(
                &wave_title,
                queues,
                &mut pool,
                &mut five8_budget_used,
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

        let (sale_plan, sale_wave0_n) =
            self.plan_sources_for_channel(global_cfg, &strategy, city_info.as_ref(), "sale");
        let sale = self.assemble_channel(
            &sale_plan,
            sale_wave0_n,
            &strategy,
            target_min,
            comm,
            "sale",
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

        let (rent_plan, rent_wave0_n) =
            self.plan_sources_for_channel(global_cfg, &strategy, city_info.as_ref(), "rent");
        let rent = self.assemble_channel(
            &rent_plan,
            rent_wave0_n,
            &strategy,
            target_min,
            comm,
            "rent",
            |src_id| {
                let k = (
                    src_id.to_string(),
                    comm.city_code.clone(),
                    comm.search_keyword.clone(),
                );
                pool.rents.get(&k)
            },
        );

        let (bm_plan, _) =
            self.plan_sources_for_channel(global_cfg, &strategy, city_info.as_ref(), "benchmark");
        let mut benchmark: Option<BenchmarkInfo> = None;
        for src_id in &bm_plan {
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
        plan: &[String],
        initial_merge_n: usize,
        strategy: &str,
        target_min: usize,
        comm: &Community,
        listing_type: &str,
        lookup: G,
    ) -> ChannelFetchOutcome
    where
        G: Fn(&str) -> Option<&'a SingleFetchRecord>,
    {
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
            attempts,
            errors,
            meta,
        }
    }

    pub fn search_communities(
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
                        let norm = name.replace(['·', '•', ' '], "").to_lowercase();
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

    /// Quick 1-shot Cookie / connectivity check for a single platform.
    pub fn test_cookie(
        &self,
        source_id: &str,
        city_query: &str,
        keyword: &str,
    ) -> Result<Value, String> {
        let city = resolve_city(city_query)
            .ok_or_else(|| format!("无法识别城市 '{city_query}'"))?;
        let kw = keyword.trim();
        let kw = if source_id != "beike" && kw.is_empty() { "中海寰宇" } else { kw };

        if source_id == "beike" && !city.supports_source("beike") {
            return Ok(json!({
                "ok": false, "source_id": source_id, "status": "unsupported_city",
                "fetched_count": 0, "latency_ms": 0,
                "message": format!("贝壳找房暂未覆盖「{}」", city.name),
            }));
        }

        self.reset_collector_breaker(source_id);
        self.telemetry.reset_source_state(source_id);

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
                self.telemetry.record_success(source_id, recs.len(), ms);
                let mut result = json!({
                    "ok": true,
                    "source_id": source_id,
                    "status": if recs.is_empty() { "empty" } else { "ok" },
                    "latency_ms": ms,
                    "fetched_count": recs.len(),
                });
                if source_id == "beike" {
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
                self.telemetry.record_error(source_id, &e, ms);
                let st = match &e {
                    HttpError::AuthRequired(_) => "needs_cookie",
                    HttpError::Blocked(_) => "blocked",
                    HttpError::Other(_) => "error",
                };
                Ok(json!({
                    "ok": false,
                    "source_id": source_id,
                    "status": st,
                    "latency_ms": ms,
                    "fetched_count": 0,
                    "message": format!("{} 验证未通过：{}", source_display_name(source_id), e),
                }))
            }
        }
    }

    /// Live diagnostic probe across all 7 listing platforms + Lianjia/Beike supply
    /// in separate per-platform sequential lanes (zero same-platform concurrency).
    pub fn probe_all(&self, city_query: &str, keyword: &str) -> Result<Value, String> {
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

        let eval_sale = |r: &Result<(Vec<ListingRecord>, Value), HttpError>,
                         src: &str,
                         ms: u64|
         -> (usize, usize, Option<f64>, String) {
            match r {
                Ok((recs, _)) => {
                    let matched: Vec<_> = recs
                        .iter()
                        .filter(|x| matches_community(x, &probe_comm) && x.unit_price_sqm.is_some())
                        .collect();
                    let vals: Vec<f64> = matched.iter().filter_map(|x| x.unit_price_sqm).collect();
                    (
                        recs.len(),
                        matched.len(),
                        median_of(&vals).map(|v| round_digits(v, 0)),
                        String::new(),
                    )
                }
                Err(e) => {
                    self.telemetry.record_error(src, e, ms);
                    (0, 0, None, e.to_string())
                }
            }
        };
        let eval_rent = |r: &Result<(Vec<ListingRecord>, Value), HttpError>,
                         src: &str,
                         ms: u64|
         -> (usize, usize, Option<f64>, String) {
            match r {
                Ok((recs, _)) => {
                    let matched: Vec<_> = recs
                        .iter()
                        .filter(|x| {
                            matches_community(x, &probe_comm) && x.rent_per_sqm_month.is_some()
                        })
                        .collect();
                    let vals: Vec<f64> =
                        matched.iter().filter_map(|x| x.rent_per_sqm_month).collect();
                    (
                        recs.len(),
                        matched.len(),
                        median_of(&vals).map(|v| round_digits(v, 2)),
                        String::new(),
                    )
                }
                Err(e) => {
                    self.telemetry.record_error(src, e, ms);
                    (0, 0, None, e.to_string())
                }
            }
        };
        let classify = |sale_m: usize, rent_m: usize, bm: Option<f64>, se: &str, re: &str| -> &'static str {
            if se.contains("AuthRequired") || re.contains("AuthRequired") {
                "needs_cookie"
            } else if sale_m > 0 || rent_m > 0 || bm.is_some() {
                "ok"
            } else if se.contains("SourceBlocked") || re.contains("SourceBlocked") {
                "blocked"
            } else if !se.is_empty() || !re.is_empty() {
                "error"
            } else {
                "empty"
            }
        };

        let results: Vec<Value> = std::thread::scope(|scope| {
            let h_fang = scope.spawn(|| {
                let t0 = Instant::now();
                let sr = self.fang.fetch_sale_listings(&city.fang_code, kw, None, None);
                let rr = self.fang.fetch_rent_listings(&city.fang_code, kw);
                let xr = self.fang.search_communities(&city.fang_code, kw);
                let ms = t0.elapsed().as_millis() as u64;
                let (sraw, sm, smed, serr) = eval_sale(&sr, "fang", ms);
                let (rraw, rm, rmed, rerr) = eval_rent(&rr, "fang", ms);
                if sr.is_ok() || rr.is_ok() {
                    self.telemetry.record_success("fang", sm + rm, ms);
                }
                let bm = xr
                    .ok()
                    .and_then(|v| v.first().and_then(|x| x.get("benchmark_price_sqm")).and_then(|x| x.as_f64()));
                let st = classify(sm, rm, bm, &serr, &rerr);
                json!({
                    "id": "fang", "name": "房天下", "supported_city": true, "status": st,
                    "latency_ms": ms, "sale_raw": sraw, "sale_matched": sm, "sale_unit_median": smed,
                    "rent_raw": rraw, "rent_matched": rm, "rent_unit_median": rmed,
                    "benchmark_price_sqm": bm,
                    "note": ([serr, rerr].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("；")),
                })
            });

            let h_xfl = scope.spawn(|| {
                let t0 = Instant::now();
                let sr = self.xingfuli.fetch_sale_listings(&city.fang_code, kw);
                let rr = self.xingfuli.fetch_rent_listings(&city.fang_code, kw);
                let br = self.xingfuli.fetch_benchmark(&city.fang_code, kw);
                let ms = t0.elapsed().as_millis() as u64;
                let (sraw, sm, smed, serr) = eval_sale(&sr, "xingfuli", ms);
                let (rraw, rm, rmed, rerr) = eval_rent(&rr, "xingfuli", ms);
                if sr.is_ok() || rr.is_ok() {
                    self.telemetry.record_success("xingfuli", sm + rm, ms);
                }
                let bm = br.ok().flatten().and_then(|b| b.benchmark_price_sqm);
                let st = classify(sm, rm, bm, &serr, &rerr);
                json!({
                    "id": "xingfuli", "name": "幸福里", "supported_city": true, "status": st,
                    "latency_ms": ms, "sale_raw": sraw, "sale_matched": sm, "sale_unit_median": smed,
                    "rent_raw": rraw, "rent_matched": rm, "rent_unit_median": rmed,
                    "benchmark_price_sqm": bm,
                    "note": ([serr, rerr].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("；")),
                })
            });

            let h_917 = scope.spawn(|| {
                let Some(code) = city.fc917_code.as_deref() else {
                    return json!({
                        "id": "917fc", "name": "917房产网", "supported_city": false,
                        "status": "unsupported_city", "latency_ms": 0,
                        "note": format!("当前城市「{}」暂无 917房产网 独立分站", city.name),
                    });
                };
                let t0 = Instant::now();
                let sr = self.fc917.fetch_sale_listings(code, kw);
                let rr = self.fc917.fetch_rent_listings(code, kw);
                let br = self.fc917.fetch_benchmark(code, kw);
                let ms = t0.elapsed().as_millis() as u64;
                let (sraw, sm, smed, serr) = eval_sale(&sr, "917fc", ms);
                let (rraw, rm, rmed, rerr) = eval_rent(&rr, "917fc", ms);
                if sr.is_ok() || rr.is_ok() {
                    self.telemetry.record_success("917fc", sm + rm, ms);
                }
                let bm = br.ok().flatten().and_then(|b| b.benchmark_price_sqm);
                let st = classify(sm, rm, bm, &serr, &rerr);
                json!({
                    "id": "917fc", "name": "917房产网", "supported_city": true, "status": st,
                    "latency_ms": ms, "sale_raw": sraw, "sale_matched": sm, "sale_unit_median": smed,
                    "rent_raw": rraw, "rent_matched": rm, "rent_unit_median": rmed,
                    "benchmark_price_sqm": bm,
                    "note": ([serr, rerr].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("；")),
                })
            });

            let h_5i5j = scope.spawn(|| {
                let Some(code) = city.code_5i5j.as_deref() else {
                    return json!({
                        "id": "5i5j", "name": "我爱我家", "supported_city": false,
                        "status": "unsupported_city", "latency_ms": 0,
                        "note": format!("仅覆盖京沪杭宁苏津太锡昌常 10 城，不含「{}」", city.name),
                    });
                };
                let t0 = Instant::now();
                let sr = self.wiwj.fetch_sale_listings(code, kw);
                let rr = self.wiwj.fetch_rent_listings(code, kw);
                let br = self.wiwj.fetch_benchmark(code, kw);
                let ms = t0.elapsed().as_millis() as u64;
                let (sraw, sm, smed, serr) = eval_sale(&sr, "5i5j", ms);
                let (rraw, rm, rmed, rerr) = eval_rent(&rr, "5i5j", ms);
                if sr.is_ok() || rr.is_ok() {
                    self.telemetry.record_success("5i5j", sm + rm, ms);
                }
                let bm = br.ok().flatten().and_then(|b| b.benchmark_price_sqm);
                let st = classify(sm, rm, bm, &serr, &rerr);
                json!({
                    "id": "5i5j", "name": "我爱我家", "supported_city": true, "status": st,
                    "latency_ms": ms, "sale_raw": sraw, "sale_matched": sm, "sale_unit_median": smed,
                    "rent_raw": rraw, "rent_matched": rm, "rent_unit_median": rmed,
                    "benchmark_price_sqm": bm,
                    "note": ([serr, rerr].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("；")),
                })
            });

            let h_beike = scope.spawn(|| {
                if city.lianjia_code.is_none() {
                    return json!({
                        "id": "beike", "name": "贝壳找房", "supported_city": false,
                        "status": "unsupported_city", "latency_ms": 0,
                        "note": format!("城市「{}」暂未配置贝壳编码", city.name),
                    });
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
                let (sraw, sm, smed, serr) = eval_sale(&sr, "beike", ms);
                let (rraw, rm, rmed, rerr) = rr.as_ref()
                    .map(|r| eval_rent(r, "beike", ms))
                    .unwrap_or_default();
                let (bm, berr) = match br {
                    Some(Ok(info)) => (info.and_then(|b| b.benchmark_price_sqm), String::new()),
                    Some(Err(e)) => {
                        self.telemetry.record_error("beike", &e, ms);
                        (None, e.to_string())
                    }
                    None => (None, String::new()),
                };
                if serr.is_empty() && rerr.is_empty() && berr.is_empty() {
                    self.telemetry.record_success("beike", sm + rm, ms);
                }
                let note = [serr, rerr, berr].into_iter()
                    .filter(|s| !s.is_empty()).collect::<Vec<_>>().join("；");
                let st = if self.beike.needs_login() {
                    "needs_cookie"
                } else if self.beike.is_blocked() {
                    "blocked"
                } else {
                    classify(sm, rm, bm, &note, "")
                };
                json!({
                    "id": "beike", "name": "贝壳找房", "supported_city": true, "status": st,
                    "latency_ms": ms, "sale_raw": sraw, "sale_matched": sm, "sale_unit_median": smed,
                    "rent_raw": rraw, "rent_matched": rm, "rent_unit_median": rmed,
                    "benchmark_price_sqm": bm,
                    "note": note,
                })
            });

            // 58 & Anjuke share one polite pacing group; run Anjuke then 58 sequentially in one lane
            // so we NEVER hit 58 Group's shared anti-bot backend concurrently during probe!
            let h_58_group = scope.spawn(|| {
                let acode = city.effective_anjuke_code();
                let t0 = Instant::now();
                let sr_a = self.anjuke.fetch_sale_listings(acode, kw);
                let rr_a = self.anjuke.fetch_rent_listings(acode, kw);
                let ms_a = t0.elapsed().as_millis() as u64;
                let (sraw_a, sm_a, smed_a, serr_a) = match &sr_a {
                    Ok((recs, _)) => {
                        let matched: Vec<_> = recs
                            .iter()
                            .filter(|x| matches_community(x, &probe_comm) && x.unit_price_sqm.is_some())
                            .collect();
                        let vals: Vec<f64> = matched.iter().filter_map(|x| x.unit_price_sqm).collect();
                        (recs.len(), matched.len(), median_of(&vals).map(|v| round_digits(v, 0)), String::new())
                    }
                    Err(e) => (0, 0, None, e.to_string()),
                };
                let (rraw_a, rm_a, rmed_a, rerr_a) = match &rr_a {
                    Ok((recs, _)) => {
                        let matched: Vec<_> = recs
                            .iter()
                            .filter(|x| matches_community(x, &probe_comm) && x.rent_per_sqm_month.is_some())
                            .collect();
                        let vals: Vec<f64> = matched.iter().filter_map(|x| x.rent_per_sqm_month).collect();
                        (recs.len(), matched.len(), median_of(&vals).map(|v| round_digits(v, 2)), String::new())
                    }
                    Err(e) => (0, 0, None, e.to_string()),
                };
                if sr_a.is_ok() || rr_a.is_ok() {
                    self.telemetry.record_success("anjuke", sm_a + rm_a, ms_a);
                    if let Err(HttpError::Blocked(_)) = &sr_a {
                        self.telemetry.record_degraded("anjuke", "degraded", "售房端遇验证码已隔离，租房端可用");
                    } else if let Err(HttpError::Blocked(_)) = &rr_a {
                        self.telemetry.record_degraded("anjuke", "degraded", "租房端遇验证码已隔离，售房端可用");
                    }
                } else if let Err(e) = &sr_a {
                    self.telemetry.record_error("anjuke", e, ms_a);
                } else if let Err(e) = &rr_a {
                    self.telemetry.record_error("anjuke", e, ms_a);
                }
                let st_a = classify(sm_a, rm_a, None, &serr_a, &rerr_a);
                let row_ajk = json!({
                    "id": "anjuke", "name": "安居客移动", "supported_city": true, "status": st_a,
                    "latency_ms": ms_a, "sale_raw": sraw_a, "sale_matched": sm_a, "sale_unit_median": smed_a,
                    "rent_raw": rraw_a, "rent_matched": rm_a, "rent_unit_median": rmed_a,
                    "benchmark_price_sqm": Value::Null,
                    "note": ([serr_a, rerr_a].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("；")),
                });

                let t1 = Instant::now();
                let sr_w = self.wuba.fetch_sale_listings(&city.fang_code, kw);
                let rr_w = self.wuba.fetch_rent_listings(&city.fang_code, kw);
                let ms_w = t1.elapsed().as_millis() as u64;
                let (sraw_w, sm_w, smed_w, serr_w) = match &sr_w {
                    Ok((recs, _)) => {
                        let matched: Vec<_> = recs
                            .iter()
                            .filter(|x| matches_community(x, &probe_comm) && x.unit_price_sqm.is_some())
                            .collect();
                        let vals: Vec<f64> = matched.iter().filter_map(|x| x.unit_price_sqm).collect();
                        (recs.len(), matched.len(), median_of(&vals).map(|v| round_digits(v, 0)), String::new())
                    }
                    Err(e) => (0, 0, None, e.to_string()),
                };
                let (rraw_w, rm_w, rmed_w, rerr_w) = match &rr_w {
                    Ok((recs, _)) => {
                        let matched: Vec<_> = recs
                            .iter()
                            .filter(|x| matches_community(x, &probe_comm) && x.rent_per_sqm_month.is_some())
                            .collect();
                        let vals: Vec<f64> = matched.iter().filter_map(|x| x.rent_per_sqm_month).collect();
                        (recs.len(), matched.len(), median_of(&vals).map(|v| round_digits(v, 2)), String::new())
                    }
                    Err(e) => (0, 0, None, e.to_string()),
                };
                if sr_w.is_ok() || rr_w.is_ok() {
                    self.telemetry.record_success("wuba", sm_w + rm_w, ms_w);
                    if let Err(HttpError::Blocked(_)) = &rr_w {
                        self.telemetry.record_degraded("wuba", "degraded", "租房端遇风控已隔离，二手房端可用");
                    } else if let Err(HttpError::Blocked(_)) = &sr_w {
                        self.telemetry.record_degraded("wuba", "degraded", "售房端遇风控已隔离，租房端可用");
                    }
                } else if let Err(e) = &sr_w {
                    self.telemetry.record_error("wuba", e, ms_w);
                } else if let Err(e) = &rr_w {
                    self.telemetry.record_error("wuba", e, ms_w);
                }
                let st_w = classify(sm_w, rm_w, None, &serr_w, &rerr_w);
                let row_wuba = json!({
                    "id": "wuba", "name": "58同城移动", "supported_city": true, "status": st_w,
                    "latency_ms": ms_w, "sale_raw": sraw_w, "sale_matched": sm_w, "sale_unit_median": smed_w,
                    "rent_raw": rraw_w, "rent_matched": rm_w, "rent_unit_median": rmed_w,
                    "benchmark_price_sqm": Value::Null,
                    "note": ([serr_w, rerr_w].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("；")),
                });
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

            let (row_ajk, row_wuba) = h_58_group
                .join()
                .unwrap_or_else(|_| (json!({"id":"anjuke","status":"error"}), json!({"id":"wuba","status":"error"})));
            vec![
                h_beike.join().unwrap_or_else(|_| json!({"id": "beike", "status": "error"})),
                h_xfl.join().unwrap_or_else(|_| json!({"id": "xingfuli", "status": "error"})),
                h_fang.join().unwrap_or_else(|_| json!({"id": "fang", "status": "error"})),
                h_917.join().unwrap_or_else(|_| json!({"id": "917fc", "status": "error"})),
                h_5i5j.join().unwrap_or_else(|_| json!({"id": "5i5j", "status": "error"})),
                row_ajk,
                row_wuba,
                h_lj.join().unwrap_or_else(|_| json!({"id": "lianjia_beike", "status": "error"})),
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
